//! The `.pxl` text format: one character per pixel.
//!
//! ```text
//! # comments start with '#'
//! @idle 0
//! ..KK..
//! .KggK.
//! @idle 1
//! ...
//! ```
//!
//! `@<animation> <frame>` starts a frame; frames of one animation are numbered
//! from 0 without gaps. `.` is transparent; every other character is a colour
//! code from `palette.toml`. Blank lines are ignored.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail, ensure};
use proczoo_render::Framebuffer;

use crate::palette::PaletteDef;

/// All frames of one `.pxl` file, by animation name, in order.
pub type Frames = BTreeMap<String, Vec<Framebuffer>>;

/// Parses a `.pxl` file into palette-indexed frames.
pub fn parse(text: &str, palette: &PaletteDef) -> Result<Frames> {
    let mut frames: Frames = BTreeMap::new();
    let mut current: Option<(String, usize, Vec<String>)> = None;

    let finish = |cur: Option<(String, usize, Vec<String>)>, frames: &mut Frames| -> Result<()> {
        let Some((anim, index, rows)) = cur else {
            return Ok(());
        };
        ensure!(!rows.is_empty(), "frame {anim} {index} is empty");
        let width = rows[0].chars().count();
        let mut fb = Framebuffer::new(width, rows.len());
        for (y, row) in rows.iter().enumerate() {
            ensure!(
                row.chars().count() == width,
                "frame {anim} {index}: row {y} has {} pixels, expected {width}",
                row.chars().count()
            );
            for (x, ch) in row.chars().enumerate() {
                if ch == '.' {
                    continue;
                }
                let i = palette.index(ch).with_context(|| {
                    format!(
                        "frame {anim} {index}: colour {ch:?} at ({x}, {y}) is not in the palette"
                    )
                })?;
                fb.set(x, y, i);
            }
        }
        let list = frames.entry(anim.clone()).or_default();
        ensure!(
            list.len() == index,
            "frame {anim} {index}: expected frame number {}",
            list.len()
        );
        list.push(fb);
        Ok(())
    };

    for (lineno, line) in text.lines().enumerate() {
        let line = line.trim_end();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(header) = line.strip_prefix('@') {
            finish(current.take(), &mut frames)?;
            let mut parts = header.split_whitespace();
            let (Some(anim), Some(index), None) = (parts.next(), parts.next(), parts.next()) else {
                bail!("line {}: expected '@<animation> <frame>'", lineno + 1);
            };
            let index: usize = index
                .parse()
                .with_context(|| format!("line {}: bad frame number", lineno + 1))?;
            current = Some((anim.to_string(), index, Vec::new()));
        } else {
            match current.as_mut() {
                Some((_, _, rows)) => rows.push(line.to_string()),
                None => bail!("line {}: pixels before the first '@' header", lineno + 1),
            }
        }
    }
    finish(current.take(), &mut frames)?;
    ensure!(!frames.is_empty(), "no frames");
    Ok(frames)
}

/// Writes frames back as `.pxl` text (used by the PNG importer).
pub fn write(frames: &Frames, palette: &PaletteDef) -> String {
    let mut out = String::new();
    for (anim, list) in frames {
        for (i, fb) in list.iter().enumerate() {
            out.push_str(&format!("@{anim} {i}\n"));
            for y in 0..fb.height() {
                for x in 0..fb.width() {
                    out.push(palette.code(fb.get(x, y)));
                }
                out.push('\n');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette() -> PaletteDef {
        crate::Assets::embedded_palette().unwrap()
    }

    #[test]
    fn round_trip() {
        let p = palette();
        let text = "# test\n@idle 0\n.K.\nKgK\n\n@idle 1\nK.K\n.g.\n@walk 0\nggg\nggg\n";
        let frames = parse(text, &p).unwrap();
        assert_eq!(frames["idle"].len(), 2);
        assert_eq!(frames["walk"].len(), 1);
        let again = parse(&write(&frames, &p), &p).unwrap();
        assert_eq!(frames, again);
    }

    #[test]
    fn rejects_bad_input() {
        let p = palette();
        assert!(parse("@idle 0\nKK\nK\n", &p).is_err(), "ragged");
        assert!(parse("@idle 0\nK?\n", &p).is_err(), "unknown colour");
        assert!(parse("@idle 1\nK\n", &p).is_err(), "gap in numbering");
        assert!(parse("KK\n", &p).is_err(), "no header");
        assert!(parse("# nothing\n", &p).is_err(), "empty");
    }
}
