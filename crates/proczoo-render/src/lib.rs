//! Rendering for proczoo.
//!
//! **One render contract:** everything is drawn into a palette-indexed
//! [`Framebuffer`]. Each output (halfblock ANSI, Kitty graphics, PNG, and the
//! widget canvas in TypeScript) is a thin encoder of that framebuffer. Index
//! `0` is always transparent, so no colour outside the palette can ever reach
//! the screen, and night/heat variants are plain palette swaps.

pub mod gif_out;
pub mod halfblock;
pub mod kitty;
pub mod png_out;
pub mod sprite;
pub mod tiny;

/// An sRGB colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// Parses `#rrggbb` or `rrggbb`.
    pub fn from_hex(s: &str) -> Option<Self> {
        let s = s.strip_prefix('#').unwrap_or(s);
        if s.len() != 6 || !s.is_ascii() {
            return None;
        }
        let v = u32::from_str_radix(s, 16).ok()?;
        Some(Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
    }
}

/// A fixed palette. Entry `0` is reserved for transparency; colours are
/// addressed by `1..=len`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    colors: Vec<Rgb>,
}

impl Palette {
    /// Builds a palette from opaque colours. They get indices `1..=colors.len()`.
    ///
    /// # Panics
    /// Panics if more than 255 colours are given.
    pub fn new(colors: Vec<Rgb>) -> Self {
        assert!(colors.len() <= 255, "palette holds at most 255 colours");
        Palette { colors }
    }

    /// Colour for an index, `None` for transparent (0) or out of range.
    pub fn get(&self, index: u8) -> Option<Rgb> {
        if index == 0 {
            None
        } else {
            self.colors.get(usize::from(index) - 1).copied()
        }
    }

    pub fn len(&self) -> usize {
        self.colors.len()
    }

    pub fn is_empty(&self) -> bool {
        self.colors.is_empty()
    }

    pub fn colors(&self) -> &[Rgb] {
        &self.colors
    }
}

/// A rectangle of palette indices. `0` means transparent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Framebuffer {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Framebuffer {
    pub fn new(width: usize, height: usize) -> Self {
        Framebuffer {
            width,
            height,
            pixels: vec![0; width * height],
        }
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Index at `(x, y)`, transparent outside the buffer.
    pub fn get(&self, x: usize, y: usize) -> u8 {
        if x < self.width && y < self.height {
            self.pixels[y * self.width + x]
        } else {
            0
        }
    }

    pub fn set(&mut self, x: usize, y: usize, index: u8) {
        if x < self.width && y < self.height {
            self.pixels[y * self.width + x] = index;
        }
    }

    /// Fills the whole buffer with one index.
    pub fn clear(&mut self, index: u8) {
        self.pixels.fill(index);
    }

    /// Fills an axis-aligned rectangle, clipped to the buffer.
    pub fn fill_rect(&mut self, x: i32, y: i32, w: usize, h: usize, index: u8) {
        for dy in 0..h as i32 {
            for dx in 0..w as i32 {
                let (px, py) = (x + dx, y + dy);
                if px >= 0 && py >= 0 {
                    self.set(px as usize, py as usize, index);
                }
            }
        }
    }

    /// Draws `src` with its top-left corner at `(x, y)` (whole pixels only),
    /// skipping transparent pixels and clipping at the edges.
    pub fn blit(&mut self, src: &Framebuffer, x: i32, y: i32) {
        for sy in 0..src.height {
            for sx in 0..src.width {
                let index = src.get(sx, sy);
                if index == 0 {
                    continue;
                }
                let (px, py) = (x + sx as i32, y + sy as i32);
                if px >= 0 && py >= 0 {
                    self.set(px as usize, py as usize, index);
                }
            }
        }
    }

    /// Nearest-neighbour upscale by an integer factor. Integer factors are
    /// the only scaling proczoo ever does, which keeps every pixel crisp.
    ///
    /// # Panics
    /// Panics if `factor` is 0.
    pub fn scaled(&self, factor: usize) -> Framebuffer {
        assert!(factor > 0, "scale factor must be at least 1");
        let mut out = Framebuffer::new(self.width * factor, self.height * factor);
        for y in 0..out.height {
            for x in 0..out.width {
                out.pixels[y * out.width + x] = self.pixels[(y / factor) * self.width + x / factor];
            }
        }
        out
    }

    /// Converts to straight RGBA8. Transparent pixels get `background` if
    /// given, otherwise alpha 0.
    pub fn to_rgba(&self, palette: &Palette, background: Option<Rgb>) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pixels.len() * 4);
        for &index in &self.pixels {
            match palette.get(index).or(background) {
                Some(Rgb(r, g, b)) => out.extend_from_slice(&[r, g, b, 255]),
                None => out.extend_from_slice(&[0, 0, 0, 0]),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_parsing() {
        assert_eq!(Rgb::from_hex("#1a1c2c"), Some(Rgb(0x1a, 0x1c, 0x2c)));
        assert_eq!(Rgb::from_hex("fff"), None);
        assert_eq!(Rgb::from_hex("#zzzzzz"), None);
    }

    #[test]
    fn index_zero_is_transparent() {
        let p = Palette::new(vec![Rgb(1, 2, 3)]);
        assert_eq!(p.get(0), None);
        assert_eq!(p.get(1), Some(Rgb(1, 2, 3)));
        assert_eq!(p.get(2), None);
    }

    #[test]
    fn integer_scaling_replicates_pixels() {
        let mut fb = Framebuffer::new(2, 1);
        fb.set(1, 0, 5);
        let s = fb.scaled(3);
        assert_eq!((s.width(), s.height()), (6, 3));
        for y in 0..3 {
            assert_eq!(&s.pixels()[y * 6..y * 6 + 6], &[0, 0, 0, 5, 5, 5]);
        }
    }

    #[test]
    fn blit_skips_transparent_and_clips() {
        let mut dst = Framebuffer::new(3, 3);
        dst.clear(1);
        let mut src = Framebuffer::new(2, 2);
        src.set(0, 0, 2);
        dst.blit(&src, 2, 2);
        dst.blit(&src, -1, -1);
        assert_eq!(dst.get(2, 2), 2);
        assert_eq!(dst.get(0, 0), 1);
        assert_eq!(dst.get(1, 1), 1);
    }
}
