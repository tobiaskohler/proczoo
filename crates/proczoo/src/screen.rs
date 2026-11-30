//! proczoo's one terminal writer.
//!
//! Every frame is a grid of small `Copy` cells: the pixel stage (one cell =
//! two stacked pixels, by the shared halfblock cell rule) with the UI on top
//! (status line, labels, popups), which ratatui lays out into off-screen
//! buffers. The writer compares the grid with the previous one and emits
//! only the cells that changed. Cost follows what moved, not the window size.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::io::{self, Write};

use proczoo_render::Framebuffer;
use proczoo_render::halfblock::{TermColor, cell_rule};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use ratatui::widgets::{StatefulWidget, Widget};
use unicode_width::UnicodeWidthStr;

/// One terminal cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    /// Display width: 1, 2 for a wide character, 0 for the cell a wide
    /// character spills into.
    pub width: u8,
    pub fg: Color,
    pub bg: Color,
    pub bold: bool,
    pub italic: bool,
}

impl Cell {
    pub const BLANK: Cell = Cell {
        ch: ' ',
        width: 1,
        fg: Color::Reset,
        bg: Color::Reset,
        bold: false,
        italic: false,
    };
}

fn term_color(c: Option<TermColor>) -> Color {
    match c {
        None => Color::Reset,
        Some(TermColor::True(rgb)) => Color::Rgb(rgb.0, rgb.1, rgb.2),
        Some(TermColor::Indexed(n)) => Color::Indexed(n),
    }
}

/// A frame being composed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grid {
    pub cols: u16,
    pub rows: u16,
    pub cells: Vec<Cell>,
}

impl Grid {
    pub fn new(cols: u16, rows: u16) -> Self {
        Grid {
            cols,
            rows,
            cells: vec![Cell::BLANK; usize::from(cols) * usize::from(rows)],
        }
    }

    /// Paints the framebuffer into the top `rows` rows (two pixels per cell).
    pub fn paint_pixels(&mut self, fb: &Framebuffer, colors: &[Option<TermColor>], rows: u16) {
        // Palette index → terminal colour, once per frame instead of per pixel.
        let mut table = [Color::Reset; 256];
        for (i, c) in colors.iter().take(256).enumerate() {
            table[i] = term_color(*c);
        }
        let cols = usize::from(self.cols);
        let (fw, fh) = (fb.width(), fb.height());
        let px = fb.pixels();
        let at = |x: usize, y: usize| if y < fh { px[y * fw + x] } else { 0 };
        for row in 0..usize::from(rows.min(self.rows)) {
            let line = &mut self.cells[row * cols..(row + 1) * cols];
            for (x, cell) in line.iter_mut().enumerate() {
                let (t, b) = if x < fw {
                    (at(x, row * 2), at(x, row * 2 + 1))
                } else {
                    (0, 0)
                };
                let opaque = |i: u8| (table[usize::from(i)] != Color::Reset).then_some(i);
                let (ch, fg, bg) = cell_rule(opaque(t), opaque(b));
                *cell = Cell {
                    ch,
                    width: 1,
                    fg: fg.map_or(Color::Reset, |i| table[usize::from(i)]),
                    bg: bg.map_or(Color::Reset, |i| table[usize::from(i)]),
                    bold: false,
                    italic: false,
                };
            }
        }
    }

    /// Copies a ratatui buffer (a status line, a label, a popup) over the
    /// grid at its area.
    pub fn overlay(&mut self, buf: &Buffer) {
        let a = buf.area;
        for y in a.y..(a.y + a.height).min(self.rows) {
            let mut x = a.x;
            while x < (a.x + a.width).min(self.cols) {
                let Some(src) = buf.cell((x, y)) else { break };
                let sym = src.symbol();
                let width = sym.width().clamp(1, 2) as u8;
                let i = usize::from(y) * usize::from(self.cols) + usize::from(x);
                let width = if width == 2 && x + 1 >= self.cols {
                    1
                } else {
                    width
                };
                self.cells[i] = Cell {
                    ch: if width == 2 || sym.width() == 1 {
                        sym.chars().next().unwrap_or(' ')
                    } else {
                        ' '
                    },
                    width,
                    fg: src.fg,
                    bg: src.bg,
                    bold: src.modifier.contains(Modifier::BOLD),
                    italic: src.modifier.contains(Modifier::ITALIC),
                };
                if width == 2 {
                    self.cells[i + 1] = Cell {
                        ch: ' ',
                        width: 0,
                        ..self.cells[i]
                    };
                    x += 2;
                } else {
                    x += 1;
                }
            }
        }
        // A wide character cut in half by the overlay's left edge.
        for y in a.y..(a.y + a.height).min(self.rows) {
            let row = usize::from(y) * usize::from(self.cols);
            if a.x > 0 && usize::from(a.x) < usize::from(self.cols) {
                let left = &mut self.cells[row + usize::from(a.x) - 1];
                if left.width == 2 {
                    *left = Cell {
                        ch: ' ',
                        width: 1,
                        ..*left
                    };
                }
            }
        }
    }
}

/// Lets ratatui widgets draw onto a grid, each into its own off-screen
/// buffer that is then laid over the grid (the same calls as a ratatui
/// `Frame`).
pub struct Canvas<'g> {
    pub grid: &'g mut Grid,
}

impl Canvas<'_> {
    pub fn area(&self) -> Rect {
        Rect::new(0, 0, self.grid.cols, self.grid.rows)
    }

    pub fn render_widget(&mut self, widget: impl Widget, rect: Rect) {
        let rect = rect.intersection(self.area());
        if rect.is_empty() {
            return;
        }
        let mut buf = Buffer::empty(rect);
        widget.render(rect, &mut buf);
        self.grid.overlay(&buf);
    }

    pub fn render_stateful_widget<W: StatefulWidget>(
        &mut self,
        widget: W,
        rect: Rect,
        state: &mut W::State,
    ) {
        let rect = rect.intersection(self.area());
        if rect.is_empty() {
            return;
        }
        let mut buf = Buffer::empty(rect);
        widget.render(rect, &mut buf, state);
        self.grid.overlay(&buf);
    }
}

/// The screen as the terminal shows it, and how to bring it up to date.
#[derive(Debug, Default)]
pub struct Screen {
    shown: Option<Grid>,
    /// Colour sequences, built once (a frame uses only a few dozen colours).
    sgr: HashMap<(Color, bool), Box<[u8]>, BuildHasherDefault<Fnv>>,
}

/// Unchanged cells shorter than this between two changes are rewritten
/// rather than jumped over (a cursor jump costs more bytes).
const MERGE_GAP: usize = 4;

fn push_color(out: &mut Vec<u8>, c: Color, fg: bool) {
    let base = if fg { 38 } else { 48 };
    let _ = match c {
        Color::Reset => write!(out, "\x1b[{}m", if fg { 39 } else { 49 }),
        Color::Rgb(r, g, b) => write!(out, "\x1b[{base};2;{r};{g};{b}m"),
        Color::Indexed(n) => write!(out, "\x1b[{base};5;{n}m"),
        named => {
            let n = match named {
                Color::Black => 0,
                Color::Red => 1,
                Color::Green => 2,
                Color::Yellow => 3,
                Color::Blue => 4,
                Color::Magenta => 5,
                Color::Cyan => 6,
                Color::Gray => 7,
                Color::DarkGray => 8,
                Color::LightRed => 9,
                Color::LightGreen => 10,
                Color::LightYellow => 11,
                Color::LightBlue => 12,
                Color::LightMagenta => 13,
                Color::LightCyan => 14,
                _ => 15,
            };
            write!(out, "\x1b[{base};5;{n}m")
        }
    };
}

/// A tiny FNV-1a hasher for the colour cache (std's default is built to
/// resist attacks, which costs time we spend per cell here).
#[derive(Debug, Default)]
struct Fnv(u64);

impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        let mut h = if self.0 == 0 {
            0xcbf2_9ce4_8422_2325
        } else {
            self.0
        };
        for &b in bytes {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
        self.0 = h;
    }
}

fn push_num(out: &mut Vec<u8>, n: usize) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    let mut n = n;
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    out.extend_from_slice(&buf[i..]);
}

fn sgr(
    cache: &mut HashMap<(Color, bool), Box<[u8]>, BuildHasherDefault<Fnv>>,
    c: Color,
    fg: bool,
) -> &[u8] {
    cache.entry((c, fg)).or_insert_with(|| {
        let mut v = Vec::with_capacity(20);
        push_color(&mut v, c, fg);
        v.into_boxed_slice()
    })
}

impl Screen {
    /// Forgets what the terminal shows: the next frame is drawn in full.
    pub fn invalidate(&mut self) {
        self.shown = None;
    }

    /// The bytes that turn the shown screen into `next`.
    pub fn diff(&mut self, next: &Grid) -> Vec<u8> {
        let prev = self
            .shown
            .as_ref()
            .filter(|p| p.cols == next.cols && p.rows == next.rows);
        let cols = usize::from(next.cols);
        let mut out = Vec::new();
        for row in 0..usize::from(next.rows) {
            let line = &next.cells[row * cols..(row + 1) * cols];
            let old = prev.map(|p| &p.cells[row * cols..(row + 1) * cols]);
            let mut changed: Vec<bool> = match old {
                None => vec![true; cols],
                Some(o) => line.iter().zip(o).map(|(a, b)| a != b).collect(),
            };
            // A changed spill-over cell means its wide character is redrawn.
            for x in 1..cols {
                if changed[x] && line[x].width == 0 {
                    changed[x - 1] = true;
                }
            }
            let mut x = 0;
            while x < cols {
                if !changed[x] {
                    x += 1;
                    continue;
                }
                let start = x;
                let mut end = x + 1;
                let mut probe = end;
                let mut gap = 0;
                while probe < cols {
                    if changed[probe] {
                        end = probe + 1;
                        gap = 0;
                    } else {
                        gap += 1;
                        if gap > MERGE_GAP {
                            break;
                        }
                    }
                    probe += 1;
                }
                out.extend_from_slice(b"\x1b[");
                push_num(&mut out, row + 1);
                out.push(b';');
                push_num(&mut out, start + 1);
                out.extend_from_slice(b"H\x1b[0m");
                let mut cur = Cell::BLANK;
                for c in &line[start..end] {
                    if c.width == 0 {
                        continue;
                    }
                    if c.bold != cur.bold || c.italic != cur.italic {
                        out.extend_from_slice(b"\x1b[0m");
                        if c.bold {
                            out.extend_from_slice(b"\x1b[1m");
                        }
                        if c.italic {
                            out.extend_from_slice(b"\x1b[3m");
                        }
                        cur = Cell {
                            bold: c.bold,
                            italic: c.italic,
                            ..Cell::BLANK
                        };
                    }
                    // A blank shows no foreground: keep whatever is current.
                    if c.fg != cur.fg && c.ch != ' ' {
                        out.extend_from_slice(sgr(&mut self.sgr, c.fg, true));
                        cur.fg = c.fg;
                    }
                    if c.bg != cur.bg {
                        out.extend_from_slice(sgr(&mut self.sgr, c.bg, false));
                        cur.bg = c.bg;
                    }
                    let mut tmp = [0u8; 4];
                    out.extend_from_slice(c.ch.encode_utf8(&mut tmp).as_bytes());
                }
                out.extend_from_slice(b"\x1b[0m");
                x = end;
            }
        }
        self.shown = Some(next.clone());
        out
    }

    /// Writes the changes to the terminal.
    pub fn present(&mut self, next: &Grid, out: &mut impl Write) -> io::Result<()> {
        let bytes = self.diff(next);
        if !bytes.is_empty() {
            out.write_all(&bytes)?;
            out.flush()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proczoo_assets::Assets;
    use proczoo_render::halfblock::{ColorMode, color_table};
    use ratatui::style::{Style, Stylize};
    use ratatui::widgets::{Block, Clear, Paragraph};

    /// A virtual terminal for exactly the sequences the writer emits:
    /// cursor positioning, SGR (reset, bold, italic, colours) and text,
    /// with wide characters taking two columns.
    /// (glyph, foreground, background, bold, italic) as the terminal shows it.
    type Shown = (char, String, String, bool, bool);

    struct VirtualTerm {
        cols: usize,
        cells: Vec<Vec<Shown>>,
    }

    impl VirtualTerm {
        fn new(cols: usize, rows: usize) -> Self {
            let blank = (' ', "d".to_string(), "d".to_string(), false, false);
            VirtualTerm {
                cols,
                cells: vec![vec![blank; cols]; rows],
            }
        }

        fn apply(&mut self, bytes: &[u8]) {
            let stream = std::str::from_utf8(bytes).unwrap();
            let (mut row, mut col) = (0usize, 0usize);
            let (mut fg, mut bg, mut bold, mut italic) =
                ("d".to_string(), "d".to_string(), false, false);
            let mut chars = stream.chars().peekable();
            while let Some(c) = chars.next() {
                if c == '\x1b' {
                    assert_eq!(chars.next(), Some('['));
                    let mut params = String::new();
                    let fin = loop {
                        let c = chars.next().expect("unterminated CSI");
                        if c.is_ascii_alphabetic() {
                            break c;
                        }
                        params.push(c);
                    };
                    match fin {
                        'H' => {
                            let (r, c) = params.split_once(';').unwrap();
                            row = r.parse::<usize>().unwrap() - 1;
                            col = c.parse::<usize>().unwrap() - 1;
                        }
                        'm' => match params.as_str() {
                            "0" => (fg, bg, bold, italic) = ("d".into(), "d".into(), false, false),
                            "1" => bold = true,
                            "3" => italic = true,
                            "39" => fg = "d".into(),
                            "49" => bg = "d".into(),
                            p if p.starts_with("38;") => fg = p[3..].to_string(),
                            p if p.starts_with("48;") => bg = p[3..].to_string(),
                            other => panic!("unexpected SGR {other}"),
                        },
                        other => panic!("unexpected CSI {other}"),
                    }
                } else {
                    let w = c.to_string().width();
                    self.cells[row][col] = (c, fg.clone(), bg.clone(), bold, italic);
                    if w == 2 && col + 1 < self.cols {
                        self.cells[row][col + 1] = ('\0', fg.clone(), bg.clone(), bold, italic);
                    }
                    col += w.max(1);
                }
            }
        }

        /// What a person sees: blanks show only their background.
        fn visible(&self) -> Vec<Vec<Shown>> {
            self.cells
                .iter()
                .map(|r| {
                    r.iter()
                        .map(|(c, f, b, bo, it)| match c {
                            ' ' => (' ', String::new(), b.clone(), false, false),
                            _ => (*c, f.clone(), b.clone(), *bo, *it),
                        })
                        .collect()
                })
                .collect()
        }
    }

    fn sgr_name(c: Color) -> String {
        let mut v = Vec::new();
        push_color(&mut v, c, true);
        let s = String::from_utf8(v).unwrap();
        let p = &s[2..s.len() - 1];
        if p == "39" {
            "d".into()
        } else {
            p[3..].to_string()
        }
    }

    /// What the grid is meant to look like on a terminal.
    fn intended(grid: &Grid) -> VirtualTerm {
        let mut t = VirtualTerm::new(grid.cols.into(), grid.rows.into());
        for (i, c) in grid.cells.iter().enumerate() {
            let (row, col) = (i / usize::from(grid.cols), i % usize::from(grid.cols));
            let ch = if c.width == 0 { '\0' } else { c.ch };
            t.cells[row][col] = (ch, sgr_name(c.fg), sgr_name(c.bg), c.bold, c.italic);
        }
        t
    }

    fn popup(grid: &mut Grid, label: &str, at: (u16, u16)) {
        let rect = Rect::new(at.0, at.1, 24, 5);
        let mut buf = Buffer::empty(rect);
        Clear.render(rect, &mut buf);
        Paragraph::new(vec![label.bold().into(), "state    asleep".italic().into()])
            .block(Block::bordered())
            .style(Style::new().fg(Color::Gray))
            .render(rect, &mut buf);
        grid.overlay(&buf);
    }

    /// Frame after frame of changes ends in exactly what a fresh terminal
    /// shows for the last frame, with popups (and a wide-character name)
    /// opening and closing on the way.
    #[test]
    fn incremental_output_matches_a_fresh_draw() {
        let assets = Assets::load().unwrap();
        let palette = assets.palette.render_palette(None).unwrap();
        let (cols, rows) = (96u16, 26u16);
        for mode in [ColorMode::TrueColor, ColorMode::Ansi256] {
            let colors = color_table(&palette, mode);
            let mut film = proczoo_stage::film::Film::story(9, 96, 52);
            let mut screen = Screen::default();
            let mut term = VirtualTerm::new(cols.into(), rows.into());
            let mut last = Grid::new(cols, rows);
            for t in 0..240 {
                film.step();
                let fb = film.frame(&assets);
                let mut grid = Grid::new(cols, rows);
                grid.paint_pixels(&fb, &colors, rows);
                if (40..90).contains(&t) {
                    popup(&mut grid, "Firefox — Hydra", (10, 4));
                }
                if (70..130).contains(&t) {
                    // Overlaps the first popup, moves, and cuts wide characters.
                    popup(&mut grid, "微信 WeChat — 怪獣", (21 + (t % 7) as u16, 6));
                }
                term.apply(&screen.diff(&grid));
                assert!(
                    term.visible() == intended(&grid).visible(),
                    "screen differs from the grid at tick {t} in {mode:?}"
                );
                last = grid;
            }
            let mut fresh_screen = Screen::default();
            let mut fresh = VirtualTerm::new(cols.into(), rows.into());
            fresh.apply(&fresh_screen.diff(&last));
            assert!(
                term.visible() == fresh.visible(),
                "diff output diverged in {mode:?}"
            );
        }
    }

    #[test]
    fn both_opaque_cells_use_the_lower_block() {
        assert_eq!(cell_rule(Some(1), Some(2)), ('▄', Some(2), Some(1)));
        assert_eq!(cell_rule(Some(1), None::<u8>), ('▀', Some(1), None));
        assert_eq!(cell_rule(None, Some(2)), ('▄', Some(2), None));
        assert_eq!(cell_rule(None::<u8>, None), (' ', None, None));
    }

    #[test]
    fn no_change_no_bytes() {
        let mut g = Grid::new(10, 3);
        g.cells[4].ch = '▄';
        let mut s = Screen::default();
        assert!(!s.diff(&g).is_empty());
        assert!(s.diff(&g).is_empty());
        g.cells[7].bg = Color::Indexed(33);
        let d = String::from_utf8(s.diff(&g)).unwrap();
        assert!(d.starts_with("\x1b[1;8H"), "{d:?}");
    }
}
