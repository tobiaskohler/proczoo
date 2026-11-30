//! `proczoo zoodex`: the album. Species seen on this computer in colour,
//! the rest as silhouettes, then every entry with its rarity: found ones
//! say how, the others give a hint.

use std::path::Path;

use anyhow::Result;
use proczoo_assets::Assets;
use proczoo_core::data_dir;
use proczoo_render::halfblock::{self, ColorMode};
use proczoo_render::png_out;
use proczoo_stage::album;
use proczoo_zoo::zoodex::{ENTRIES, Zoodex};

/// `demo`: a full album (every entry found), for pictures.
pub fn show(assets: &Assets, mode: ColorMode, png: Option<&Path>, demo: bool) -> Result<()> {
    let mut dex = Zoodex::load(data_dir().map(|d| Zoodex::file(&d)).filter(|_| !demo));
    if demo {
        for e in ENTRIES {
            dex.found.insert(e.id.into(), 1_764_000_000);
        }
    }
    crate::census::say(page(assets, &dex, mode)?.trim_end());
    if let Some(path) = png {
        let fb = album::render(assets, |sp| seen(&dex, sp));
        let palette = assets.palette.render_palette(None)?;
        std::fs::write(path, png_out::encode(&fb, &palette, 6, None)?)?;
        crate::census::say(&format!("wrote {}", path.display()));
    }
    Ok(())
}

fn seen(dex: &Zoodex, sp: &str) -> bool {
    ENTRIES
        .iter()
        .any(|e| e.species == sp && dex.found.contains_key(e.id))
}

/// The whole album as text (half-block picture plus the list).
pub fn page(assets: &Assets, dex: &Zoodex, mode: ColorMode) -> Result<String> {
    let palette = assets.palette.render_palette(None)?;
    let fb = album::render(assets, |sp| seen(dex, sp));
    let (found, all) = dex.progress();
    let mut out = format!("\n  📖 Zoodex · {found} of {all} found\n\n");
    for line in halfblock::encode(&fb, &palette, mode) {
        out.push_str("  ");
        out.push_str(&line);
        out.push('\n');
    }
    out.push('\n');
    let mut tier = None;
    for e in ENTRIES {
        if tier != Some(e.tier) {
            tier = Some(e.tier);
            out.push_str(&format!("  {}\n", e.tier.name()));
        }
        match dex.found.get(e.id) {
            Some(&t) => {
                let day = jiff::Timestamp::from_second(t as i64)
                    .map(|ts| {
                        ts.to_zoned_datetime(jiff::tz::TimeZone::system())
                            .date()
                            .to_string()
                    })
                    .unwrap_or_default();
                // Contributed species carry their discoverer's name.
                let by = assets
                    .species
                    .get(e.species)
                    .map(|sp| sp.meta.credit.as_str())
                    .filter(|c| !c.is_empty() && *c != "proczoo")
                    .map(|c| format!(" · discovered by {c}"))
                    .unwrap_or_default();
                out.push_str(&format!("    ✓ {:<16} {}  ({day}){by}\n", e.title, e.how));
            }
            None => out.push_str(&format!("    · {:<16} {}\n", "???", e.hint)),
        }
    }
    out.push_str("\n  Kept on this computer only: which entries, and when. Never sent anywhere.\n");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unfound_entries_show_hints_not_titles() {
        let assets = Assets::load().unwrap();
        let mut dex = Zoodex::default();
        dex.found.insert("kaiju".into(), 1_700_000_000);
        let page = page(&assets, &dex, ColorMode::TrueColor).unwrap();
        assert!(page.contains("1 of"));
        assert!(page.contains("✓ Kaiju"));
        assert!(!page.contains("Robot Army"), "unfound titles stay secret");
        assert!(page.contains("Ten is an army."));
    }
}
