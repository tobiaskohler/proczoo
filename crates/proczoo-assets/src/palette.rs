//! The palette definition (`assets/palette.toml`): colours, one-character
//! codes, shading ramps and palette swaps.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail, ensure};
use proczoo_render::{Palette, Rgb};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
struct RawColor {
    ch: String,
    hex: String,
    name: String,
    hi: String,
    lo: String,
}

#[derive(Debug, Clone, Deserialize)]
struct RawPalette {
    name: String,
    outline: String,
    outline_lit: String,
    colors: Vec<RawColor>,
    #[serde(default)]
    swaps: BTreeMap<String, BTreeMap<String, String>>,
}

/// One palette colour. Palette indices are 1-based (0 is transparent).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorDef {
    pub ch: char,
    pub rgb: Rgb,
    pub name: String,
    /// Index of the lit-side neighbour.
    pub hi: u8,
    /// Index of the shadow-side neighbour.
    pub lo: u8,
}

/// The parsed, validated palette.
#[derive(Debug, Clone)]
pub struct PaletteDef {
    pub name: String,
    pub outline: u8,
    /// Brightest colour allowed for the lit-side outline.
    pub outline_lit: u8,
    colors: Vec<ColorDef>,
    /// Swap name → table mapping every index (0..=len) to its replacement.
    swaps: BTreeMap<String, Vec<u8>>,
}

fn single_char(s: &str, what: &str) -> Result<char> {
    let mut it = s.chars();
    match (it.next(), it.next()) {
        (Some(c), None) if c != '.' && !c.is_whitespace() => Ok(c),
        _ => bail!("{what}: expected one non-space character other than '.', got {s:?}"),
    }
}

/// Relative luminance (0..=1) of an sRGB colour, as defined by WCAG.
pub fn luminance(c: Rgb) -> f32 {
    let lin = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.0) + 0.7152 * lin(c.1) + 0.0722 * lin(c.2)
}

impl PaletteDef {
    /// Parses and validates `palette.toml`.
    pub fn parse(text: &str) -> Result<Self> {
        let raw: RawPalette = toml::from_str(text).context("palette.toml")?;
        ensure!(
            (24..=32).contains(&raw.colors.len()),
            "palette must have 24–32 colours, has {}",
            raw.colors.len()
        );
        let mut by_char = BTreeMap::new();
        for (i, c) in raw.colors.iter().enumerate() {
            let ch = single_char(&c.ch, "colour code")?;
            ensure!(
                by_char.insert(ch, (i + 1) as u8).is_none(),
                "duplicate colour code {ch:?}"
            );
        }
        let lookup = |s: &str, what: &str| -> Result<u8> {
            let ch = single_char(s, what)?;
            by_char
                .get(&ch)
                .copied()
                .with_context(|| format!("{what}: unknown colour code {ch:?}"))
        };
        let mut colors = Vec::new();
        for c in &raw.colors {
            colors.push(ColorDef {
                ch: single_char(&c.ch, "colour code")?,
                rgb: Rgb::from_hex(&c.hex).with_context(|| format!("bad hex {:?}", c.hex))?,
                name: c.name.clone(),
                hi: lookup(&c.hi, &format!("{}.hi", c.name))?,
                lo: lookup(&c.lo, &format!("{}.lo", c.name))?,
            });
        }
        let mut seen_rgb = BTreeMap::new();
        for c in &colors {
            let key = (c.rgb.0, c.rgb.1, c.rgb.2);
            ensure!(
                seen_rgb.insert(key, c.ch).is_none(),
                "duplicate colour value for {:?}",
                c.ch
            );
        }
        let mut swaps = BTreeMap::new();
        for (name, table) in &raw.swaps {
            let mut map: Vec<u8> = (0..=colors.len() as u8).collect();
            for (from, to) in table {
                let f = lookup(from, &format!("swap {name}"))?;
                let t = lookup(to, &format!("swap {name}"))?;
                map[usize::from(f)] = t;
            }
            swaps.insert(name.clone(), map);
        }
        Ok(PaletteDef {
            name: raw.name,
            outline: lookup(&raw.outline, "outline")?,
            outline_lit: lookup(&raw.outline_lit, "outline_lit")?,
            colors,
            swaps,
        })
    }

    pub fn colors(&self) -> &[ColorDef] {
        &self.colors
    }

    /// Palette index for a colour code.
    pub fn index(&self, ch: char) -> Option<u8> {
        self.colors
            .iter()
            .position(|c| c.ch == ch)
            .map(|i| (i + 1) as u8)
    }

    /// Colour code for a palette index (`.` for transparent).
    pub fn code(&self, index: u8) -> char {
        if index == 0 {
            '.'
        } else {
            self.colors
                .get(usize::from(index) - 1)
                .map_or('?', |c| c.ch)
        }
    }

    pub fn color(&self, index: u8) -> Option<&ColorDef> {
        if index == 0 {
            None
        } else {
            self.colors.get(usize::from(index) - 1)
        }
    }

    /// Legend for text sprites: (code, index) for every colour.
    pub fn legend(&self) -> Vec<(char, u8)> {
        self.colors
            .iter()
            .enumerate()
            .map(|(i, c)| (c.ch, (i + 1) as u8))
            .collect()
    }

    /// Luminance of a palette index (0 for transparent).
    pub fn luma(&self, index: u8) -> f32 {
        self.color(index).map_or(0.0, |c| luminance(c.rgb))
    }

    /// Index after applying a named swap (identity for unknown swaps).
    pub fn swapped(&self, swap: &str, index: u8) -> u8 {
        self.swaps
            .get(swap)
            .and_then(|t| t.get(usize::from(index)).copied())
            .unwrap_or(index)
    }

    pub fn swap_names(&self) -> impl Iterator<Item = &str> {
        self.swaps.keys().map(String::as_str)
    }

    /// The renderable palette, optionally with a swap applied. A swap is just
    /// a different colour table for the same indices, never a filter.
    pub fn render_palette(&self, swap: Option<&str>) -> Result<Palette> {
        let table = match swap {
            None => None,
            Some(name) => Some(
                self.swaps
                    .get(name)
                    .with_context(|| format!("unknown palette swap {name:?}"))?,
            ),
        };
        let colors = (1..=self.colors.len() as u8)
            .map(|i| {
                let j = table.map_or(i, |t| t[usize::from(i)]);
                self.colors[usize::from(j) - 1].rgb
            })
            .collect();
        Ok(Palette::new(colors))
    }
}
