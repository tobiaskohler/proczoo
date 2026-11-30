//! Halfblock encoder: one terminal cell shows two vertically stacked pixels
//! using `▄` (lower half block) with foreground = bottom pixel and
//! background = top pixel. Transparent pixels use the terminal's default
//! background.
//!
//! Why the lower block: macOS Terminal.app draws block glyphs from the font,
//! and its `▀` leaves visible seams at colour edges; `▄` measured almost
//! seamless there (testcard on a real Mac). Terminals that draw blocks
//! themselves show both identically.

use std::fmt::Write as _;

use crate::{Framebuffer, Palette, Rgb};

/// How colours are written to the terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    /// 24-bit `38;2;r;g;b` sequences.
    TrueColor,
    /// xterm 256-colour `38;5;n` sequences (nearest match per palette entry).
    Ansi256,
}

const UPPER: char = '▀';
const LOWER: char = '▄';

/// The one cell rule, shared by every halfblock stage (raw ANSI here, the
/// ratatui widget in the app): which glyph a cell shows and which colours it
/// needs for its `top` and `bottom` pixels (`None` = transparent, i.e. the
/// terminal's default background). Returns (glyph, foreground, background).
pub fn cell_rule<C: Copy>(top: Option<C>, bottom: Option<C>) -> (char, Option<C>, Option<C>) {
    match (top, bottom) {
        (None, None) => (' ', None, None),
        (Some(t), None) => (UPPER, Some(t), None),
        (None, Some(b)) => (LOWER, Some(b), None),
        (Some(t), Some(b)) => (LOWER, Some(b), Some(t)),
    }
}

/// A resolved terminal colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermColor {
    True(Rgb),
    Indexed(u8),
}

/// Terminal colour for every palette index in this mode (`None` for the
/// transparent index 0 and unknown indices).
pub fn color_table(palette: &Palette, mode: ColorMode) -> Vec<Option<TermColor>> {
    let map = ColorMap::new(palette, mode);
    (0..=u8::MAX)
        .map(|i| match map.get(palette, i) {
            Color::Default => None,
            Color::True(rgb) => Some(TermColor::True(rgb)),
            Color::Indexed(n) => Some(TermColor::Indexed(n)),
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Color {
    Default,
    True(Rgb),
    Indexed(u8),
}

/// Resolves palette indices to terminal colours for one mode.
struct ColorMap {
    mode: ColorMode,
    table: Vec<u8>,
}

impl ColorMap {
    fn new(palette: &Palette, mode: ColorMode) -> Self {
        let table = match mode {
            ColorMode::Ansi256 => ansi256_map(palette),
            ColorMode::TrueColor => Vec::new(),
        };
        ColorMap { mode, table }
    }

    fn get(&self, palette: &Palette, index: u8) -> Color {
        match (palette.get(index), self.mode) {
            (None, _) => Color::Default,
            (Some(rgb), ColorMode::TrueColor) => Color::True(rgb),
            (Some(_), ColorMode::Ansi256) => Color::Indexed(self.table[usize::from(index) - 1]),
        }
    }
}

/// Writes the cells `x0..x1` of cell row `row`, starting from an unknown SGR
/// state, and ends with a reset.
fn push_cells(
    out: &mut String,
    fb: &Framebuffer,
    palette: &Palette,
    map: &ColorMap,
    row: usize,
    x0: usize,
    x1: usize,
) {
    // `None` forces the first SGR of the run to be written.
    let (mut cur_fg, mut cur_bg): (Option<Color>, Option<Color>) = (None, None);
    for x in x0..x1 {
        let opaque = |c: Color| (c != Color::Default).then_some(c);
        let top = opaque(map.get(palette, fb.get(x, row * 2)));
        let bottom = opaque(map.get(palette, fb.get(x, row * 2 + 1)));
        let (ch, fg, bg) = cell_rule(top, bottom);
        let bg = bg.unwrap_or(Color::Default);
        // A blank cell shows no foreground: keep whatever is current.
        let fg = match (ch, fg) {
            (' ', _) => cur_fg.unwrap_or(Color::Default),
            (_, f) => f.unwrap_or(Color::Default),
        };
        if cur_fg != Some(fg) {
            push_sgr(out, fg, true);
            cur_fg = Some(fg);
        }
        if cur_bg != Some(bg) {
            push_sgr(out, bg, false);
            cur_bg = Some(bg);
        }
        out.push(ch);
    }
    out.push_str("\x1b[0m");
}

/// Encodes the framebuffer as terminal lines (without trailing newlines).
/// Every line ends with an SGR reset so nothing leaks into later output.
/// An odd height is padded with one transparent row.
pub fn encode(fb: &Framebuffer, palette: &Palette, mode: ColorMode) -> Vec<String> {
    let map = ColorMap::new(palette, mode);
    (0..fb.height().div_ceil(2))
        .map(|row| {
            let mut line = String::new();
            push_cells(&mut line, fb, palette, &map, row, 0, fb.width());
            line
        })
        .collect()
}

fn push_sgr(out: &mut String, color: Color, foreground: bool) {
    let _ = match (color, foreground) {
        (Color::Default, true) => write!(out, "\x1b[39m"),
        (Color::Default, false) => write!(out, "\x1b[49m"),
        (Color::True(Rgb(r, g, b)), true) => write!(out, "\x1b[38;2;{r};{g};{b}m"),
        (Color::True(Rgb(r, g, b)), false) => write!(out, "\x1b[48;2;{r};{g};{b}m"),
        (Color::Indexed(n), true) => write!(out, "\x1b[38;5;{n}m"),
        (Color::Indexed(n), false) => write!(out, "\x1b[48;5;{n}m"),
    };
}

/// RGB value of an xterm-256 colour index in the 16..=255 range.
pub fn xterm256_rgb(n: u8) -> Rgb {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    match n {
        16..=231 => {
            let i = n - 16;
            Rgb(
                LEVELS[usize::from(i / 36)],
                LEVELS[usize::from((i / 6) % 6)],
                LEVELS[usize::from(i % 6)],
            )
        }
        232..=255 => {
            let v = 8 + 10 * (n - 232);
            Rgb(v, v, v)
        }
        // The first 16 colours are user-themable, so they are never chosen.
        _ => Rgb(0, 0, 0),
    }
}

/// sRGB → OKLab (perceptual colour space; distances match what eyes see).
fn oklab(c: Rgb) -> [f32; 3] {
    let lin = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (lin(c.0), lin(c.1), lin(c.2));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

fn oklab_distance(a: Rgb, b: Rgb) -> f32 {
    let (a, b) = (oklab(a), oklab(b));
    // Hue and chroma matter more than in plain Euclidean distance, so a dark
    // navy stays blue instead of collapsing to grey.
    let dl = a[0] - b[0];
    let da = (a[1] - b[1]) * 2.5;
    let db = (a[2] - b[2]) * 2.5;
    dl * dl + da * da + db * db
}

/// Palette-aware xterm-256 mapping: every palette colour gets its own,
/// perceptually closest xterm colour (no two palette entries share one, so
/// shading ramps never collapse). Greedy matching over all pairs, closest first.
pub fn ansi256_map(palette: &Palette) -> Vec<u8> {
    let colors = palette.colors();
    let mut pairs: Vec<(f32, usize, u8)> = Vec::with_capacity(colors.len() * 240);
    for (i, &c) in colors.iter().enumerate() {
        for n in 16..=255u8 {
            pairs.push((oklab_distance(c, xterm256_rgb(n)), i, n));
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = vec![None; colors.len()];
    let mut used = [false; 256];
    for (_, i, n) in pairs {
        if out[i].is_none() && !used[usize::from(n)] {
            out[i] = Some(n);
            used[usize::from(n)] = true;
        }
    }
    out.into_iter().map(|n| n.unwrap_or(16)).collect()
}

/// Nearest xterm-256 colour (cube or grey ramp; never the themable 0–15).
pub fn nearest_xterm256(c: Rgb) -> u8 {
    let dist = |a: Rgb, b: Rgb| {
        // Weighted Euclidean distance, a cheap perceptual approximation.
        let dr = i32::from(a.0) - i32::from(b.0);
        let dg = i32::from(a.1) - i32::from(b.1);
        let db = i32::from(a.2) - i32::from(b.2);
        2 * dr * dr + 4 * dg * dg + 3 * db * db
    };
    (16..=255u8)
        .min_by_key(|&n| dist(c, xterm256_rgb(n)))
        .unwrap_or(16)
}

#[cfg(test)]
pub(crate) mod decode {
    //! A tiny terminal emulator for exactly the sequences [`encode`] emits.
    //! Used to prove that encoding round-trips to the same pixels.
    use super::*;

    /// A decoded pixel: `Some((is_truecolor, value))`, `None` = default colour.
    pub type Px = Option<(bool, u32)>;

    pub fn decode(lines: &[String], width: usize) -> Vec<Vec<Px>> {
        let mut pixels = Vec::new();
        for line in lines {
            let (mut fg, mut bg): (Px, Px) = (None, None);
            let mut top = Vec::new();
            let mut bottom = Vec::new();
            let mut chars = line.chars().peekable();
            while let Some(c) = chars.next() {
                if c == '\x1b' {
                    assert_eq!(chars.next(), Some('['));
                    let mut seq = String::new();
                    for c in chars.by_ref() {
                        if c == 'm' {
                            break;
                        }
                        seq.push(c);
                    }
                    let parts: Vec<u32> = seq.split(';').map(|p| p.parse().unwrap()).collect();
                    match parts.as_slice() {
                        [0] => (fg, bg) = (None, None),
                        [39] => fg = None,
                        [49] => bg = None,
                        [38, 2, r, g, b] => fg = Some((true, (r << 16) | (g << 8) | b)),
                        [48, 2, r, g, b] => bg = Some((true, (r << 16) | (g << 8) | b)),
                        [38, 5, n] => fg = Some((false, *n)),
                        [48, 5, n] => bg = Some((false, *n)),
                        other => panic!("unexpected SGR {other:?}"),
                    }
                } else {
                    let (t, b) = match c {
                        ' ' => (bg, bg),
                        UPPER => (fg, bg),
                        LOWER => (bg, fg),
                        other => panic!("unexpected char {other:?}"),
                    };
                    top.push(t);
                    bottom.push(b);
                }
            }
            assert_eq!(top.len(), width, "every line must cover the full width");
            pixels.push(top);
            pixels.push(bottom);
        }
        pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_fb() -> (Framebuffer, Palette) {
        let palette = Palette::new(vec![Rgb(255, 0, 0), Rgb(0, 0, 255), Rgb(26, 28, 44)]);
        let mut fb = Framebuffer::new(5, 3);
        // Mix of all four cell cases plus an odd height.
        fb.set(0, 0, 1); // top only
        fb.set(1, 1, 2); // bottom only
        fb.set(2, 0, 1);
        fb.set(2, 1, 2); // both
        fb.set(3, 0, 3);
        fb.set(3, 1, 3); // both, same colour
        fb.set(4, 2, 1); // odd last row
        (fb, palette)
    }

    #[test]
    fn truecolor_round_trips() {
        let (fb, palette) = test_fb();
        let lines = encode(&fb, &palette, ColorMode::TrueColor);
        assert_eq!(lines.len(), 2);
        let decoded = decode::decode(&lines, fb.width());
        for (y, row) in decoded.iter().take(fb.height()).enumerate() {
            for (x, px) in row.iter().enumerate() {
                let expected = palette.get(fb.get(x, y)).map(|Rgb(r, g, b)| {
                    (
                        true,
                        (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b),
                    )
                });
                assert_eq!(*px, expected, "pixel ({x}, {y})");
            }
        }
        // The padding row is transparent.
        assert!(decoded[3].iter().all(Option::is_none));
    }

    #[test]
    fn ansi256_round_trips_to_nearest() {
        let (fb, palette) = test_fb();
        let lines = encode(&fb, &palette, ColorMode::Ansi256);
        let decoded = decode::decode(&lines, fb.width());
        for (y, row) in decoded.iter().take(fb.height()).enumerate() {
            for (x, px) in row.iter().enumerate() {
                let i = fb.get(x, y);
                let expected = palette
                    .get(i)
                    .map(|_| (false, u32::from(ansi256_map(&palette)[usize::from(i) - 1])));
                assert_eq!(*px, expected, "pixel ({x}, {y})");
            }
        }
    }

    #[test]
    fn lines_always_end_with_reset() {
        let (fb, palette) = test_fb();
        for line in encode(&fb, &palette, ColorMode::TrueColor) {
            assert!(line.ends_with("\x1b[0m"));
        }
    }

    #[test]
    fn ansi256_map_is_injective_and_keeps_ramp_order() {
        // A dark ramp (ink < navy < dark slate) plus a near-duplicate of navy.
        let ramp = [
            Rgb(0x18, 0x14, 0x25),
            Rgb(0x26, 0x2b, 0x44),
            Rgb(0x3a, 0x44, 0x66),
        ];
        let mut colors = ramp.to_vec();
        colors.push(Rgb(0x26, 0x2b, 0x45));
        colors.push(Rgb(0x00, 0x99, 0xdb));
        let map = ansi256_map(&Palette::new(colors));
        let mut seen = map.clone();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), map.len(), "no shared xterm index");
        let light = |n: u8| oklab(xterm256_rgb(n))[0];
        assert!(
            light(map[0]) < light(map[1]) && light(map[1]) < light(map[2]),
            "ramp order kept"
        );
        let Rgb(r, _, b) = xterm256_rgb(map[4]);
        assert!(b > r, "sky stays blue");
    }

    #[test]
    fn xterm_cube_corners() {
        assert_eq!(xterm256_rgb(16), Rgb(0, 0, 0));
        assert_eq!(xterm256_rgb(231), Rgb(255, 255, 255));
        assert_eq!(nearest_xterm256(Rgb(255, 0, 0)), 196);
        assert_eq!(nearest_xterm256(Rgb(128, 128, 128)), 244);
    }
}
