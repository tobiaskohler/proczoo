//! The census picture card: 1200×630 (the size link previews use), the
//! zoo's stage on the left, the census on the right, all in the zoo's
//! palette with an 8×8 pixel font.

use font8x8::legacy::{BASIC_LEGACY, LATIN_LEGACY};
use proczoo_assets::Assets;
use proczoo_render::Framebuffer;

pub const W: usize = 1200;
pub const H: usize = 630;

/// What goes on the card.
pub struct Card<'a> {
    /// The stage picture (192×108 is drawn ×4).
    pub stage: &'a Framebuffer,
    pub date: &'a str,
    /// The census lines (no emoji), each with its look.
    pub lines: &'a [(Look, String)],
    /// A narrator line under the stage.
    pub caption: Option<&'a str>,
    /// Zoodex progress: species found, species there are.
    pub zoodex: Option<(usize, usize)>,
    pub footer: &'a str,
}

/// How a census line looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// The headline (gold).
    Head,
    /// A fact (white).
    Fact,
    /// Detail under the fact above (grey, close to it).
    Detail,
    /// Another fact in the same group (white, close to the one above).
    More,
}

/// The glyph for a character: ASCII and Latin-1 have their own, anything
/// else (other scripts, emoji) a small box, so a strange name never breaks
/// the card.
fn glyph(c: char) -> [u8; 8] {
    let c = match c {
        '…' => return [0, 0, 0, 0, 0, 0, 0x49, 0],
        '—' | '–' => '-',
        '×' => 'x',
        _ => c,
    };
    let u = c as u32;
    match u {
        0x20..0x7f => BASIC_LEGACY[u as usize],
        0xa0..=0xff => LATIN_LEGACY[(u - 0xa0) as usize],
        _ => [0, 0x3e, 0x22, 0x22, 0x22, 0x3e, 0, 0],
    }
}

/// Draws `text` at (x, y), each font pixel `scale`×`scale`. Returns the x
/// after the last character.
pub fn text(fb: &mut Framebuffer, x: i32, y: i32, s: &str, scale: usize, color: u8) -> i32 {
    let mut cx = x;
    for c in s.chars() {
        for (row, bits) in glyph(c).iter().enumerate() {
            for col in 0..8 {
                if bits >> col & 1 == 1 {
                    fb.fill_rect(
                        cx + (col * scale) as i32,
                        y + (row * scale) as i32,
                        scale,
                        scale,
                        color,
                    );
                }
            }
        }
        cx += (8 * scale) as i32;
    }
    cx
}

/// Splits `s` into lines of at most `width` characters, at spaces where
/// possible.
pub fn wrap(s: &str, width: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in s.split(' ') {
        let mut word = word.to_string();
        loop {
            let need = line.chars().count() + usize::from(!line.is_empty()) + word.chars().count();
            if need <= width {
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(&word);
                break;
            }
            if line.is_empty() {
                // A word longer than a line: cut it.
                let head: String = word.chars().take(width).collect();
                word = word.chars().skip(width).collect();
                out.push(head);
                if word.is_empty() {
                    break;
                }
            } else {
                out.push(std::mem::take(&mut line));
            }
        }
    }
    if !line.is_empty() {
        out.push(line);
    }
    out
}

pub fn render(assets: &Assets, card: &Card) -> Framebuffer {
    let ix = |c: char| assets.palette.index(c).unwrap_or(1);
    let (ink, navy, slate, grey, white, gold, green) = (
        ix('K'),
        ix('D'),
        ix('d'),
        ix('g'),
        ix('W'),
        ix('Y'),
        ix('L'),
    );
    let mut fb = Framebuffer::new(W, H);
    fb.clear(ink);

    // The stage, ×4, in a frame.
    let (sx, sy) = (32, 40);
    let big = card.stage.scaled(4);
    fb.fill_rect(sx - 6, sy - 6, big.width() + 12, big.height() + 12, slate);
    fb.blit(&big, sx, sy);

    // The census.
    let x = (sx as usize + big.width() + 40) as i32;
    let cols = (W - x as usize - 24) / 16;
    text(&mut fb, x, sy, "proczoo", 4, gold);
    text(&mut fb, x, sy + 44, card.date, 2, grey);
    let mut y = sy + 80;
    for (look, l) in card.lines {
        let color = match look {
            Look::Head => gold,
            Look::Fact | Look::More => white,
            Look::Detail => grey,
        };
        if matches!(look, Look::Head | Look::Fact) {
            y += 10;
        }
        for part in wrap(l, cols) {
            text(&mut fb, x, y, &part, 2, color);
            y += 20;
        }
    }

    // Zoodex progress, under the census.
    if let Some((found, all)) = card.zoodex {
        let y = (sy as usize + big.height() - 40) as i32;
        text(&mut fb, x, y, &format!("Zoodex {found}/{all}"), 2, white);
        let bar_w = W - x as usize - 32;
        fb.fill_rect(x, y + 24, bar_w, 12, navy);
        fb.fill_rect(x, y + 24, bar_w * found.min(all) / all.max(1), 12, green);
    }

    // The narrator, under the stage.
    let mut cy = (sy as usize + big.height() + 26) as i32;
    if let Some(c) = card.caption {
        for part in wrap(c, (W - 2 * sx as usize) / 16).into_iter().take(2) {
            text(&mut fb, sx, cy, &part, 2, white);
            cy += 22;
        }
    }

    // Footer.
    let fy = (H - 40) as i32;
    text(&mut fb, sx, fy, card.footer, 2, slate);
    fb
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_at_spaces_and_cuts_long_words() {
        assert_eq!(
            wrap("Hydra: Google Chrome (5 heads)", 14),
            ["Hydra: Google", "Chrome (5", "heads)"]
        );
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
    }

    #[test]
    fn unknown_characters_get_a_box_not_a_panic() {
        let mut fb = Framebuffer::new(64, 8);
        let end = text(&mut fb, 0, 0, "a🦁漢…", 1, 3);
        assert_eq!(end, 32);
        assert!(fb.pixels().contains(&3));
    }
}
