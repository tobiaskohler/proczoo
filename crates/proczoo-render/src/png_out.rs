//! PNG encoder (the rasterizer used for exports, census cards and review
//! sheets). Same framebuffer, integer scale only.

use crate::{Framebuffer, Palette, Rgb};

/// Encodes the framebuffer scaled by `scale` as an RGBA PNG. Transparent
/// pixels become `background` if given, otherwise stay transparent.
pub fn encode(
    fb: &Framebuffer,
    palette: &Palette,
    scale: usize,
    background: Option<Rgb>,
) -> Result<Vec<u8>, png::EncodingError> {
    let scaled = fb.scaled(scale.max(1));
    let rgba = scaled.to_rgba(palette, background);
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, scaled.width() as u32, scaled.height() as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header()?;
        writer.write_image_data(&rgba)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_valid_png_of_scaled_size() {
        let palette = Palette::new(vec![Rgb(10, 20, 30)]);
        let mut fb = Framebuffer::new(3, 2);
        fb.set(0, 0, 1);
        let bytes = encode(&fb, &palette, 4, None).unwrap();
        let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        let reader = decoder.read_info().unwrap();
        let info = reader.info();
        assert_eq!((info.width, info.height), (12, 8));
    }
}
