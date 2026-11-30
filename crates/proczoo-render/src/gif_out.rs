//! GIF encoder for exports. The framebuffer is already indexed, so its
//! palette becomes the GIF's global palette as-is (index 0, transparent,
//! becomes `background`): no quantizing, no dithering, crisp pixels.
//! Each frame stores only the rectangle that changed since the one before.

use crate::{Framebuffer, Palette, Rgb};

/// Encodes `frames` (all the same size) scaled by `scale`, looping forever,
/// `delay_cs` hundredths of a second per frame; the last frame stays
/// `last_cs` (a pause before the loop starts again).
pub fn encode(
    frames: &[Framebuffer],
    palette: &Palette,
    scale: usize,
    background: Rgb,
    delay_cs: u16,
    last_cs: u16,
) -> Result<Vec<u8>, gif::EncodingError> {
    let scale = scale.max(1);
    let Some(first) = frames.first() else {
        return Ok(Vec::new());
    };
    let (w, h) = (first.width() * scale, first.height() * scale);
    let mut table = Vec::with_capacity(3 * 256);
    for i in 0..=palette.len() {
        let Rgb(r, g, b) = palette.get(i as u8).unwrap_or(background);
        table.extend([r, g, b]);
    }
    table.resize(3 * 256, 0);
    let mut out = Vec::new();
    {
        let mut enc = gif::Encoder::new(&mut out, w as u16, h as u16, &table)?;
        enc.set_repeat(gif::Repeat::Infinite)?;
        let mut prev: Option<Framebuffer> = None;
        for (i, fb) in frames.iter().enumerate() {
            let delay_cs = if i + 1 == frames.len() {
                last_cs
            } else {
                delay_cs
            };
            let big = fb.scaled(scale);
            let (x0, y0, x1, y1) = match &prev {
                None => (0, 0, w, h),
                Some(p) => changed(p, &big).unwrap_or((0, 0, 1, 1)),
            };
            let mut buf = Vec::with_capacity((x1 - x0) * (y1 - y0));
            for y in y0..y1 {
                buf.extend_from_slice(&big.pixels()[y * w + x0..y * w + x1]);
            }
            let frame = gif::Frame {
                left: x0 as u16,
                top: y0 as u16,
                width: (x1 - x0) as u16,
                height: (y1 - y0) as u16,
                buffer: buf.into(),
                delay: delay_cs,
                dispose: gif::DisposalMethod::Keep,
                ..gif::Frame::default()
            };
            enc.write_frame(&frame)?;
            prev = Some(big);
        }
    }
    Ok(out)
}

/// The smallest rectangle holding every pixel that differs, or `None`.
fn changed(a: &Framebuffer, b: &Framebuffer) -> Option<(usize, usize, usize, usize)> {
    let w = a.width();
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for (i, (p, q)) in a.pixels().iter().zip(b.pixels()).enumerate() {
        if p != q {
            let (x, y) = (i % w, i / w);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    (x1 > 0).then_some((x0, y0, x1, y1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_pixels_and_keeps_only_changes() {
        let palette = Palette::new(vec![Rgb(200, 10, 10), Rgb(10, 200, 10)]);
        let mut a = Framebuffer::new(4, 3);
        a.set(1, 1, 1);
        let mut b = a.clone();
        b.set(3, 2, 2);
        let bytes = encode(&[a, b.clone()], &palette, 2, Rgb(1, 2, 3), 5, 150).unwrap();
        let mut opts = gif::DecodeOptions::new();
        opts.set_color_output(gif::ColorOutput::Indexed);
        let mut dec = opts.read_info(std::io::Cursor::new(bytes)).unwrap();
        assert_eq!((dec.width(), dec.height()), (8, 6));
        let first = dec.read_next_frame().unwrap().unwrap().clone();
        assert_eq!((first.width, first.height, first.delay), (8, 6, 5));
        assert_eq!(first.buffer[2 * 8 + 2], 1);
        let second = dec.read_next_frame().unwrap().unwrap().clone();
        assert_eq!(
            (second.left, second.top, second.width, second.height),
            (6, 4, 2, 2)
        );
        assert!(second.buffer.iter().all(|&p| p == 2));
        assert_eq!(second.delay, 150, "the last frame holds");
        assert!(dec.read_next_frame().unwrap().is_none());
        let pal = dec.global_palette().unwrap();
        assert_eq!(&pal[0..3], &[1, 2, 3]);
        assert_eq!(&pal[3..6], &[200, 10, 10]);
    }
}
