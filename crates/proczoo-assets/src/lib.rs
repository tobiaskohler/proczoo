//! proczoo's sprite pipeline.
//!
//! One source (`assets/` at the repository root) feeds every stage:
//! `palette.toml` (colours, shading ramps, night/heat swaps),
//! `creatures/<species>/anim.json` (metadata) and `creatures/<species>/<size>.pxl`
//! (pixels). Everything is embedded at build time and validated by the test
//! suite, so a broken contribution fails CI instead of the user's terminal.

pub mod enclosure;
pub mod import;
pub mod landscape;
pub mod palette;
pub mod pxl;
pub mod shade;
pub mod species;

use std::collections::BTreeMap;

use anyhow::{Context, Result};

pub use enclosure::Enclosure;
pub use palette::PaletteDef;
pub use species::{Animation, SizeClass, Species, Sprite};

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/embedded.rs"));
}

/// All assets, loaded and validated.
#[derive(Debug, Clone)]
pub struct Assets {
    pub palette: PaletteDef,
    pub species: BTreeMap<String, Species>,
    /// Enclosure pieces (`assets/enclosure/*.pxl`), flat (first frame).
    pub props: BTreeMap<String, proczoo_render::Framebuffer>,
}

fn embedded_file(path: &str) -> Option<&'static str> {
    embedded::FILES
        .iter()
        .find(|(p, _)| *p == path)
        .map(|(_, text)| *text)
}

impl Assets {
    /// Just the palette (cheap; used by tests and tools).
    pub fn embedded_palette() -> Result<PaletteDef> {
        PaletteDef::parse(embedded_file("palette.toml").context("assets/palette.toml missing")?)
    }

    /// Loads and validates everything that is embedded in the binary.
    pub fn load() -> Result<Self> {
        let palette = Self::embedded_palette()?;
        let mut species = BTreeMap::new();
        let mut props = BTreeMap::new();
        for (path, text) in embedded::FILES {
            if let Some(rest) = path.strip_prefix("creatures/") {
                if let Some(dir) = rest.strip_suffix("/anim.json") {
                    let read = |file: &str| embedded_file(&format!("creatures/{dir}/{file}"));
                    let s = species::load(dir, text, &read, &palette)?;
                    species.insert(dir.to_string(), s);
                }
            } else if let Some(name) = path
                .strip_prefix("enclosure/")
                .and_then(|p| p.strip_suffix(".pxl"))
            {
                let frames = pxl::parse(text, &palette).with_context(|| path.to_string())?;
                let first = frames
                    .into_values()
                    .next()
                    .and_then(|f| f.into_iter().next())
                    .with_context(|| format!("{path}: no frames"))?;
                anyhow::ensure!(
                    shade::has_margin(&first),
                    "{path}: needs a 1 px transparent margin"
                );
                props.insert(name.to_string(), first);
            }
        }
        Ok(Assets {
            palette,
            species,
            props,
        })
    }

    /// Paths of all embedded files (for diagnostics).
    pub fn files() -> impl Iterator<Item = &'static str> {
        embedded::FILES.iter().map(|(p, _)| *p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_is_valid() {
        let p = Assets::embedded_palette().unwrap();
        assert_eq!(p.colors().len(), 32);
        assert!(p.swap_names().any(|s| s == "night"));
        assert!(p.swap_names().any(|s| s == "heat"));
        for swap in [None, Some("night"), Some("heat")] {
            assert_eq!(p.render_palette(swap).unwrap().len(), 32);
        }
    }

    /// Shading needs hi ≥ base ≥ lo in brightness, in every palette swap too.
    #[test]
    fn ramps_are_monotonic_in_all_swaps() {
        let p = Assets::embedded_palette().unwrap();
        let swaps: Vec<Option<&str>> = std::iter::once(None)
            .chain(p.swap_names().map(Some))
            .collect();
        for swap in swaps {
            let m = |i: u8| swap.map_or(i, |s| p.swapped(s, i));
            for (k, c) in p.colors().iter().enumerate() {
                let i = (k + 1) as u8;
                let (hi, base, lo) = (p.luma(m(c.hi)), p.luma(m(i)), p.luma(m(c.lo)));
                assert!(
                    hi >= base && base >= lo,
                    "{:?} in {:?}: hi {hi:.3} base {base:.3} lo {lo:.3}",
                    c.ch,
                    swap.unwrap_or("base")
                );
            }
        }
    }

    /// In Terminal.app (xterm-256) the shading ramps must stay ordered, or
    /// highlights turn into shadows.
    #[test]
    fn ramps_stay_ordered_in_xterm_256() {
        use proczoo_render::halfblock::{ansi256_map, xterm256_rgb};
        let p = Assets::embedded_palette().unwrap();
        let map = ansi256_map(&p.render_palette(None).unwrap());
        let l = |i: u8| palette::luminance(xterm256_rgb(map[usize::from(i) - 1]));
        for (k, c) in p.colors().iter().enumerate() {
            let i = (k + 1) as u8;
            assert!(
                l(c.hi) >= l(i) && l(i) >= l(c.lo),
                "{:?}: hi {:.3} base {:.3} lo {:.3}",
                c.ch,
                l(c.hi),
                l(i),
                l(c.lo)
            );
        }
    }

    /// Turning around must not move the creature: the occupied columns of
    /// both facings mirror around the anchor.
    #[test]
    fn turning_around_does_not_hop() {
        let assets = Assets::load().unwrap();
        for (id, s) in &assets.species {
            for sprite in s.sprites.values() {
                let anim = &sprite.animations["idle"];
                let cols = |fb: &proczoo_render::Framebuffer, ax: i32| -> Vec<i32> {
                    (0..fb.width())
                        .filter(|&x| (0..fb.height()).any(|y| fb.get(x, y) != 0))
                        .map(|x| x as i32 - ax)
                        .collect()
                };
                let r = cols(&anim.right[0], sprite.anchor(false).0);
                let l = cols(&anim.left[0], sprite.anchor(true).0);
                let mirrored: Vec<i32> = r.iter().rev().map(|x| -x - 1).collect();
                assert_eq!(l, mirrored, "{id} {}", sprite.size.code());
            }
        }
    }

    /// The gate for every contributed species: if this fails, the asset is broken.
    #[test]
    fn all_assets_load_and_validate() {
        let assets = Assets::load().unwrap_or_else(|e| panic!("{e:#}"));
        for (id, s) in &assets.species {
            assert!(s.sprites.contains_key(&SizeClass::S), "{id}");
            for sprite in s.sprites.values() {
                for (name, anim) in &sprite.animations {
                    assert_eq!(anim.right.len(), anim.left.len(), "{id} {name}");
                    for fb in anim.right.iter().chain(&anim.left) {
                        assert!(
                            fb.pixels().iter().all(|&i| usize::from(i) <= 32),
                            "{id}: colour outside the palette"
                        );
                    }
                }
            }
        }
    }
}
