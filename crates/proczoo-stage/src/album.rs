//! The Zoodex album picture: every species, in colour once seen on this
//! computer, a dark silhouette until then.

use proczoo_assets::{Assets, SizeClass};
use proczoo_render::Framebuffer;

/// The species in album order.
pub const SPECIES: [&str; 14] = [
    "critter", "daemon", "oma_init", "hydra", "robot", "snake", "raccoon", "crab", "mammoth",
    "whale", "elephant", "zombie", "reaper", "kaiju",
];

const ROW_H: usize = 20;
const GAP: usize = 4;
const PER_ROW: usize = 3;

/// Rows of three (fits an 80-column terminal as half blocks).
pub fn render(assets: &Assets, seen: impl Fn(&str) -> bool) -> Framebuffer {
    let ix = |c: char| assets.palette.index(c).unwrap_or(1);
    let (bg, shadow, outline) = (ix('D'), ix('d'), ix('s'));
    // The built-in species in album order, then contributed ones.
    let extra = assets
        .species
        .keys()
        .map(String::as_str)
        .filter(|k| !SPECIES.contains(k));
    let order: Vec<&str> = SPECIES.iter().copied().chain(extra).collect();
    let frames: Vec<(&str, &Framebuffer)> = order
        .iter()
        .filter_map(|sp| {
            let sprite = assets.species.get(*sp)?.sprite_at_most(SizeClass::S);
            let anim = sprite
                .animations
                .get("idle")
                .or_else(|| sprite.animations.values().next())?;
            Some((*sp, &anim.right[0]))
        })
        .collect();
    let rows: Vec<&[(&str, &Framebuffer)]> = frames.chunks(PER_ROW).collect();
    let row_w =
        |r: &[(&str, &Framebuffer)]| r.iter().map(|(_, f)| f.width() + GAP).sum::<usize>() + GAP;
    let width = rows.iter().map(|r| row_w(r)).max().unwrap_or(0);
    let mut fb = Framebuffer::new(width, ROW_H * rows.len());
    fb.clear(bg);
    for (ri, row) in rows.iter().enumerate() {
        let mut x = (GAP + (width - row_w(row)) / 2) as i32;
        for (sp, frame) in row.iter() {
            let (sp, frame) = (*sp, *frame);
            let y = ((ri + 1) * ROW_H - 2 - frame.height().min(ROW_H - 2)) as i32;
            draw(&mut fb, frame, x, y, seen(sp), shadow, outline);
            x += (frame.width() + GAP) as i32;
        }
    }
    fb
}

/// A species' portrait for web pages: its idle pose at large size (or the
/// biggest it has below that), transparent around it.
pub fn icon(assets: &Assets, species: &str) -> Option<Framebuffer> {
    let sprite = assets.species.get(species)?.sprite_at_most(SizeClass::L);
    let anim = sprite
        .animations
        .get("idle")
        .or_else(|| sprite.animations.values().next())?;
    Some(anim.right[0].clone())
}

fn draw(
    fb: &mut Framebuffer,
    frame: &Framebuffer,
    x: i32,
    y: i32,
    seen: bool,
    shadow: u8,
    outline: u8,
) {
    {
        if seen {
            fb.blit(frame, x, y);
        } else {
            // A silhouette: the outline in slate, the body darker.
            let mut s = frame.clone();
            for py in 0..s.height() {
                for px in 0..s.width() {
                    let p = s.get(px, py);
                    if p != 0 {
                        let edge =
                            [(0i32, -1i32), (0, 1), (-1, 0), (1, 0)]
                                .iter()
                                .any(|(dx, dy)| {
                                    let (nx, ny) = (px as i32 + dx, py as i32 + dy);
                                    nx < 0
                                        || ny < 0
                                        || nx >= s.width() as i32
                                        || ny >= s.height() as i32
                                        || frame.get(nx as usize, ny as usize) == 0
                                });
                        s.set(px, py, if edge { outline } else { shadow });
                    }
                }
            }
            fb.blit(&s, x, y);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proczoo_render::png_out;

    /// The leaderboard page shows these portraits (`media/icons/`, copied
    /// to the page by the leaderboard workflow). Regenerate with
    /// `PROCZOO_REGENERATE=1 cargo test -p proczoo-stage icons_are_current`.
    #[test]
    fn icons_are_current() {
        let assets = Assets::load().unwrap();
        let palette = assets.palette.render_palette(None).unwrap();
        let dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../media/icons"));
        let regenerate = std::env::var_os("PROCZOO_REGENERATE").is_some();
        for sp in SPECIES {
            let png = png_out::encode(&icon(&assets, sp).unwrap(), &palette, 3, None).unwrap();
            let path = dir.join(format!("{sp}.png"));
            if regenerate {
                std::fs::create_dir_all(dir).unwrap();
                std::fs::write(&path, &png).unwrap();
            }
            assert!(
                std::fs::read(&path).ok() == Some(png),
                "{} is out of date",
                path.display()
            );
        }
    }
}
