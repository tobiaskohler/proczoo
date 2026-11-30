//! Species metadata (`assets/creatures/<species>/anim.json`) and the loaded,
//! shaded sprites.
//!
//! Pixels live in `.pxl` files, metadata in `anim.json`, so an artist's PNG
//! (imported to `.pxl`) never has to touch the metadata, and the widget can
//! read the same JSON.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail, ensure};
use proczoo_render::Framebuffer;
use serde::{Deserialize, Serialize};

use crate::palette::PaletteDef;
use crate::{pxl, shade};

/// Size classes are ranks with a nominal height. Which rank is drawn depends
/// on the stage: a small terminal shows every creature a rank or two smaller,
/// in whole steps only (never scaled).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum SizeClass {
    S,
    M,
    L,
    XL,
    #[serde(rename = "K")]
    Kaiju,
}

impl SizeClass {
    pub const ALL: [SizeClass; 5] = [
        SizeClass::S,
        SizeClass::M,
        SizeClass::L,
        SizeClass::XL,
        SizeClass::Kaiju,
    ];

    /// Nominal frame height in pixels.
    pub fn height(self) -> usize {
        match self {
            SizeClass::S => 16,
            SizeClass::M => 24,
            SizeClass::L => 32,
            SizeClass::XL => 48,
            SizeClass::Kaiju => 64,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            SizeClass::S => "S",
            SizeClass::M => "M",
            SizeClass::L => "L",
            SizeClass::XL => "XL",
            SizeClass::Kaiju => "K",
        }
    }

    /// One rank smaller (S stays S).
    pub fn smaller(self) -> SizeClass {
        match self {
            SizeClass::S | SizeClass::M => SizeClass::S,
            SizeClass::L => SizeClass::M,
            SizeClass::XL => SizeClass::L,
            SizeClass::Kaiju => SizeClass::XL,
        }
    }
}

/// How the pixels in the `.pxl` files are meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shading {
    /// Flat shapes; outline and light are computed (default).
    Auto,
    /// Already finished pixel art (e.g. imported from an artist's PNG).
    /// Left-facing frames are mirrored.
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SizeMeta {
    /// `.pxl` file next to `anim.json`.
    pub file: String,
    /// Ground contact point inside the frame (x, y), usually bottom centre.
    pub anchor: [u32; 2],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnimMeta {
    /// Frames per second.
    pub fps: u32,
}

/// Contents of one `anim.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeciesMeta {
    /// Stable id, equal to the directory name.
    pub species: String,
    /// Display name.
    pub name: String,
    /// Who designed it (shown in the Zoodex).
    pub credit: String,
    #[serde(default = "default_shading")]
    pub shading: Shading,
    pub sizes: BTreeMap<SizeClass, SizeMeta>,
    pub animations: BTreeMap<String, AnimMeta>,
}

fn default_shading() -> Shading {
    Shading::Auto
}

/// Allowed frame counts per animation (art direction), others 1..=12.
fn frame_range(anim: &str) -> std::ops::RangeInclusive<usize> {
    match anim {
        "idle" => 2..=4,
        "walk" => 4..=6,
        _ => 1..=12,
    }
}

/// One animation, ready to draw in both facings.
#[derive(Debug, Clone)]
pub struct Animation {
    pub fps: u32,
    pub right: Vec<Framebuffer>,
    pub left: Vec<Framebuffer>,
}

/// One species at one size class.
#[derive(Debug, Clone)]
pub struct Sprite {
    pub size: SizeClass,
    pub width: usize,
    pub height: usize,
    /// Anchor for the right-facing frames. x is an *edge* coordinate (between
    /// pixels x-1 and x), so mirroring is `width - x` and turning around
    /// never makes the creature hop.
    pub anchor: (i32, i32),
    pub animations: BTreeMap<String, Animation>,
}

impl Sprite {
    /// Anchor for a facing.
    pub fn anchor(&self, facing_left: bool) -> (i32, i32) {
        if facing_left {
            (self.width as i32 - self.anchor.0, self.anchor.1)
        } else {
            self.anchor
        }
    }
}

/// A fully loaded species.
#[derive(Debug, Clone)]
pub struct Species {
    pub meta: SpeciesMeta,
    pub sprites: BTreeMap<SizeClass, Sprite>,
}

impl Species {
    /// The best sprite not larger than `max` (falls back to the smallest).
    pub fn sprite_at_most(&self, max: SizeClass) -> &Sprite {
        self.sprites
            .range(..=max)
            .next_back()
            .or_else(|| self.sprites.iter().next())
            .map(|(_, s)| s)
            .expect("validated: every species has at least the S sprite")
    }
}

/// Loads and validates one species. `read` returns a file next to `anim.json`.
pub fn load(
    dir: &str,
    meta_text: &str,
    read: &dyn Fn(&str) -> Option<&'static str>,
    palette: &PaletteDef,
) -> Result<Species> {
    let meta: SpeciesMeta =
        serde_json::from_str(meta_text).with_context(|| format!("{dir}/anim.json"))?;
    ensure!(
        meta.species == dir,
        "{dir}/anim.json: species id {:?} must equal the directory name",
        meta.species
    );
    ensure!(
        meta.species
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
        "{dir}: species id must be lowercase ascii"
    );
    ensure!(
        meta.sizes.contains_key(&SizeClass::S),
        "{dir}: every species needs an S (16 px) sprite (silhouette test, herds)"
    );
    for required in ["idle", "walk"] {
        ensure!(
            meta.animations.contains_key(required),
            "{dir}: missing animation {required:?}"
        );
    }
    for (name, a) in &meta.animations {
        ensure!((1..=30).contains(&a.fps), "{dir}: {name}.fps must be 1–30");
    }

    let mut sprites = BTreeMap::new();
    for (&size, sm) in &meta.sizes {
        let ctx = format!("{dir}/{}", sm.file);
        let text = read(&sm.file).with_context(|| format!("{ctx}: file not found"))?;
        let frames = pxl::parse(text, palette).with_context(|| ctx.clone())?;
        let first = frames
            .values()
            .next()
            .and_then(|f| f.first())
            .context("no frames")?;
        let (width, height) = (first.width(), first.height());
        ensure!(
            height == size.height(),
            "{ctx}: frames are {height} px high, size {} needs {}",
            size.code(),
            size.height()
        );
        ensure!(
            (8..=2 * height).contains(&width),
            "{ctx}: frame width {width} out of range 8..={}",
            2 * height
        );
        let [ax, ay] = sm.anchor;
        ensure!(
            (ax as usize) <= width && (ay as usize) < height,
            "{ctx}: anchor ({ax}, {ay}) outside the {width}×{height} frame"
        );
        for name in frames.keys() {
            ensure!(
                meta.animations.contains_key(name),
                "{ctx}: animation {name:?} is not declared in anim.json"
            );
        }
        let mut animations = BTreeMap::new();
        for (name, am) in &meta.animations {
            let list = frames
                .get(name)
                .with_context(|| format!("{ctx}: missing animation {name:?}"))?;
            let range = frame_range(name);
            ensure!(
                range.contains(&list.len()),
                "{ctx}: {name} has {} frames, needs {}–{}",
                list.len(),
                range.start(),
                range.end()
            );
            for (i, fb) in list.iter().enumerate() {
                ensure!(
                    (fb.width(), fb.height()) == (width, height),
                    "{ctx}: {name} {i} is {}×{}, expected {width}×{height}",
                    fb.width(),
                    fb.height()
                );
                if meta.shading == Shading::Auto {
                    ensure!(
                        shade::has_margin(fb),
                        "{ctx}: {name} {i} needs a 1 px transparent margin for the outline"
                    );
                }
            }
            let (right, left) = match meta.shading {
                Shading::Auto => (
                    list.iter().map(|f| shade::shade(f, palette)).collect(),
                    list.iter()
                        .map(|f| shade::shade(&shade::flip(f), palette))
                        .collect(),
                ),
                Shading::None => (list.clone(), list.iter().map(shade::flip).collect()),
            };
            animations.insert(
                name.clone(),
                Animation {
                    fps: am.fps,
                    right,
                    left,
                },
            );
        }
        // The anchor row is where the creature touches the ground: the lowest
        // drawn row (outline included) over all frames. Otherwise creatures
        // float or sink by a pixel.
        let lowest = animations
            .values()
            .flat_map(|a| a.right.iter())
            .filter_map(|fb| {
                (0..fb.height())
                    .rev()
                    .find(|&y| (0..fb.width()).any(|x| fb.get(x, y) != 0))
            })
            .max()
            .unwrap_or(0);
        ensure!(
            lowest == ay as usize,
            "{ctx}: anchor y is {ay}, but the feet (lowest drawn row) are on row {lowest}"
        );
        sprites.insert(
            size,
            Sprite {
                size,
                width,
                height,
                anchor: (ax as i32, ay as i32),
                animations,
            },
        );
    }
    if sprites.is_empty() {
        bail!("{dir}: no sprites");
    }
    Ok(Species { meta, sprites })
}
