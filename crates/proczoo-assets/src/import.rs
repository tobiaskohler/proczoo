//! Imports finished pixel art (e.g. from a pixel artist) from PNG into `.pxl`.
//!
//! Every opaque pixel must be exactly one of the palette colours; anything
//! else is an error listing the offending pixels. Pixels with alpha < 128
//! become transparent. A horizontal strip is split into frames of equal width.
//! Imported art is already lit, so its `anim.json` uses `"shading": "none"`.

use anyhow::{Context, Result, bail, ensure};
use proczoo_render::{Framebuffer, Rgb};

use crate::palette::PaletteDef;
use crate::pxl::Frames;

/// Decodes a PNG and converts it to palette indices.
pub fn png_to_frames(
    bytes: &[u8],
    palette: &PaletteDef,
    anim: &str,
    frame_width: Option<usize>,
) -> Result<Frames> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().context("not a PNG")?;
    let mut buf = vec![0; reader.output_buffer_size().context("PNG too large")?];
    let info = reader.next_frame(&mut buf)?;
    let (w, h) = (info.width as usize, info.height as usize);
    let channels = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1,
        png::ColorType::Indexed => bail!("indexed PNG was not expanded"),
    };
    let mut full = Framebuffer::new(w, h);
    let mut foreign = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let p = &buf[(y * w + x) * channels..(y * w + x + 1) * channels];
            let (rgb, alpha) = match channels {
                4 => (Rgb(p[0], p[1], p[2]), p[3]),
                3 => (Rgb(p[0], p[1], p[2]), 255),
                2 => (Rgb(p[0], p[0], p[0]), p[1]),
                _ => (Rgb(p[0], p[0], p[0]), 255),
            };
            if alpha < 128 {
                continue;
            }
            match palette.colors().iter().position(|c| c.rgb == rgb) {
                Some(i) => full.set(x, y, (i + 1) as u8),
                None => foreign.push((x, y, rgb)),
            }
        }
    }
    if !foreign.is_empty() {
        let list: Vec<String> = foreign
            .iter()
            .take(8)
            .map(|(x, y, Rgb(r, g, b))| format!("({x}, {y}) #{r:02x}{g:02x}{b:02x}"))
            .collect();
        bail!(
            "{} pixel(s) use colours outside the palette, e.g. {}",
            foreign.len(),
            list.join(", ")
        );
    }
    let fw = frame_width.unwrap_or(w);
    ensure!(
        fw > 0 && w % fw == 0,
        "image width {w} is not a multiple of the frame width {fw}"
    );
    let mut frames = Vec::new();
    for i in 0..w / fw {
        let mut f = Framebuffer::new(fw, h);
        for y in 0..h {
            for x in 0..fw {
                f.set(x, y, full.get(i * fw + x, y));
            }
        }
        frames.push(f);
    }
    let mut out = Frames::new();
    out.insert(anim.to_string(), frames);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Assets;

    #[test]
    fn png_round_trip_and_rejects_foreign_colours() {
        let assets = Assets::load().unwrap();
        let palette = &assets.palette;
        let sprite = &assets.species["robot"].sprites[&crate::SizeClass::S];
        let frames = &sprite.animations["walk"].right;
        // Build a strip of all walk frames and export it as PNG.
        let fw = frames[0].width();
        let mut strip = Framebuffer::new(fw * frames.len(), frames[0].height());
        for (i, f) in frames.iter().enumerate() {
            strip.blit(f, (i * fw) as i32, 0);
        }
        let png = proczoo_render::png_out::encode(
            &strip,
            &palette.render_palette(None).unwrap(),
            1,
            None,
        )
        .unwrap();
        let back = png_to_frames(&png, palette, "walk", Some(fw)).unwrap();
        assert_eq!(&back["walk"], frames);

        let alien = proczoo_render::Palette::new(vec![Rgb(1, 2, 3)]);
        let mut one = Framebuffer::new(2, 2);
        one.set(0, 0, 1);
        let bad = proczoo_render::png_out::encode(&one, &alien, 1, None).unwrap();
        let err = png_to_frames(&bad, palette, "idle", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("outside the palette"), "{err}");
    }
}
