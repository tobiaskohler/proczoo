//! Automatic shading: turns a flat, unlit sprite into the proczoo look.
//!
//! * Light always comes from the top left, for **both** facings: a sprite is
//!   flipped while still flat and lit afterwards, so a left-facing creature
//!   is never lit from the wrong side.
//! * The top/left edge of the silhouette gets the colour's `hi` neighbour,
//!   the bottom/right edge its `lo` neighbour (one pixel, no pillow shading).
//! * A 1 px outline in the darkest colour surrounds the silhouette; on the
//!   lit side (above/left of the shape) it is lightened to a dark shade of
//!   the local colour ("selective outline").
//!
//! Colours whose `hi` and `lo` are themselves (eyes, glows) are left alone.
//! Ink (the outline colour) drawn inside a shape stays as it is and counts as
//! an edge, so authors can separate parts of one colour (necks, plates) and
//! each part gets its own light.

use proczoo_render::Framebuffer;

use crate::palette::PaletteDef;

/// Mirrors a frame horizontally.
pub fn flip(fb: &Framebuffer) -> Framebuffer {
    let mut out = Framebuffer::new(fb.width(), fb.height());
    for y in 0..fb.height() {
        for x in 0..fb.width() {
            out.set(fb.width() - 1 - x, y, fb.get(x, y));
        }
    }
    out
}

/// Applies lighting and the selective outline to a flat frame.
/// The frame must keep a 1 px transparent margin for the outline.
pub fn shade(flat: &Framebuffer, palette: &PaletteDef) -> Framebuffer {
    let (w, h) = (flat.width() as i32, flat.height() as i32);
    let at = |x: i32, y: i32| -> u8 {
        if x < 0 || y < 0 || x >= w || y >= h {
            0
        } else {
            flat.get(x as usize, y as usize)
        }
    };
    let ink = palette.outline;
    // Ink inside a shape counts as an edge, like transparency.
    let solid = |x: i32, y: i32| {
        let c = at(x, y);
        c != 0 && c != ink
    };
    let mut out = Framebuffer::new(flat.width(), flat.height());

    for y in 0..h {
        for x in 0..w {
            let c = at(x, y);
            if c == ink {
                out.set(x as usize, y as usize, ink);
                continue;
            }
            if c != 0 {
                let Some(def) = palette.color(c) else {
                    continue;
                };
                let (up, left) = (!solid(x, y - 1), !solid(x - 1, y));
                let (down, right) = (!solid(x, y + 1), !solid(x + 1, y));
                let shaded = if up || (left && !right) {
                    def.hi
                } else if down || (right && !left) {
                    def.lo
                } else {
                    c
                };
                out.set(x as usize, y as usize, shaded);
                continue;
            }
            // Transparent pixel: outline if it touches the shape (4-neighbourhood).
            let below = at(x, y + 1);
            let after = at(x + 1, y);
            let above = at(x, y - 1);
            let before = at(x - 1, y);
            if below == 0 && after == 0 && above == 0 && before == 0 {
                continue;
            }
            let lit_side = above == 0 && before == 0;
            let color = if lit_side {
                lit_outline(palette, if below != 0 { below } else { after })
            } else {
                ink
            };
            out.set(x as usize, y as usize, color);
        }
    }
    out
}

/// Lit-side outline next to `neighbour`: two steps down its ramp, capped so
/// it is never brighter than `outline_lit`.
pub fn lit_outline(palette: &PaletteDef, neighbour: u8) -> u8 {
    let candidate = palette
        .color(neighbour)
        .and_then(|d| palette.color(d.lo))
        .map_or(palette.outline, |d| d.lo);
    if palette.luma(candidate) <= palette.luma(palette.outline_lit) {
        candidate
    } else {
        palette.outline_lit
    }
}

/// True if the outermost row and column ring is fully transparent.
pub fn has_margin(fb: &Framebuffer) -> bool {
    let (w, h) = (fb.width(), fb.height());
    (0..w).all(|x| fb.get(x, 0) == 0 && fb.get(x, h - 1) == 0)
        && (0..h).all(|y| fb.get(0, y) == 0 && fb.get(w - 1, y) == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_surrounds_and_light_comes_from_top_left() {
        let p = crate::Assets::embedded_palette().unwrap();
        let g = p.index('g').unwrap();
        let mut flat = Framebuffer::new(6, 6);
        flat.fill_rect(1, 1, 4, 4, g);
        assert!(has_margin(&flat));
        let lit = shade(&flat, &p);
        let def = p.color(g).unwrap();
        assert_eq!(lit.get(1, 1), def.hi, "top-left corner is lit");
        assert_eq!(lit.get(4, 4), def.lo, "bottom-right corner is shadowed");
        assert_eq!(lit.get(2, 2), g, "interior keeps its colour");
        assert_eq!(lit.get(5, 2), p.outline, "shadow-side outline is ink");
        assert_ne!(lit.get(0, 2), 0, "lit-side outline exists");
        assert_eq!(lit.get(0, 0), 0, "no diagonal outline corners");
    }

    #[test]
    fn lit_outline_is_always_dark() {
        let p = crate::Assets::embedded_palette().unwrap();
        let cap = p.luma(p.outline_lit);
        for i in 1..=p.colors().len() as u8 {
            let o = lit_outline(&p, i);
            assert!(
                p.luma(o) <= cap,
                "lit outline next to {:?} is too bright",
                p.code(i)
            );
        }
    }

    #[test]
    fn ink_inside_separates_parts() {
        let p = crate::Assets::embedded_palette().unwrap();
        let g = p.index('g').unwrap();
        let mut flat = Framebuffer::new(9, 5);
        flat.fill_rect(1, 1, 7, 3, g);
        flat.fill_rect(4, 1, 1, 3, p.outline); // ink seam in the middle
        let lit = shade(&flat, &p);
        let def = p.color(g).unwrap();
        assert_eq!(lit.get(4, 2), p.outline, "seam stays ink");
        assert_eq!(lit.get(3, 2), def.lo, "left part is shadowed at the seam");
        assert_eq!(lit.get(5, 2), def.hi, "right part is lit at the seam");
    }

    #[test]
    fn flipping_before_shading_keeps_light_top_left() {
        let p = crate::Assets::embedded_palette().unwrap();
        let g = p.index('g').unwrap();
        let mut flat = Framebuffer::new(7, 5);
        flat.fill_rect(1, 1, 5, 3, g);
        flat.fill_rect(4, 1, 2, 1, 0); // asymmetric notch
        let right = shade(&flat, &p);
        let left = shade(&flip(&flat), &p);
        let hi = p.color(g).unwrap().hi;
        // In both facings the leftmost body column is lit.
        assert_eq!(right.get(1, 2), hi);
        assert_eq!(left.get(1, 2), hi);
        assert_ne!(left, flip(&right), "left facing is relit, not mirrored");
    }
}
