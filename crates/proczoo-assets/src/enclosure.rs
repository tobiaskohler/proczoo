//! The enclosure: sky, clouds, far and near hills, a fence and the ground,
//! as parallax layers. Everything is whole pixels and palette colours; night
//! and heat are palette swaps applied when presenting, never a different
//! drawing.

use proczoo_render::Framebuffer;

use crate::landscape::{Hills, Landscape, MEADOW};
use crate::{Assets, shade};

/// Layout of an enclosure of a given size, and the landscape painted on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Enclosure {
    pub width: usize,
    pub height: usize,
    /// First row of the ground (about 70 % of the height).
    pub ground: i32,
    pub landscape: &'static Landscape,
    /// This world's arrangement within its landscape (plants, hills,
    /// landmark). 0 is the classic arrangement of the meadow.
    pub variety: u32,
}

/// Deterministic integer hash for scenery placement.
fn hash(x: i32, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B9) ^ seed.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h
}

/// A gentle hill line: piecewise-linear bumps, in whole pixels.
fn hill_height(x: i32, period: i32, amp: i32, seed: u32) -> i32 {
    let cell = x.div_euclid(period);
    let t = x.rem_euclid(period);
    let a = (hash(cell, seed) % (amp as u32 + 1)) as i32;
    let b = (hash(cell + 1, seed) % (amp as u32 + 1)) as i32;
    // Smoothstep in integers: ease between the two bump heights.
    let s = t * t * (3 * period - 2 * t);
    let p3 = period * period * period;
    a + (b - a) * s / p3
}

/// Flat-topped mesas: plateaus of a few heights with steep sides.
fn mesa_height(x: i32, amp: i32, seed: u32) -> i32 {
    let cell = x.div_euclid(23);
    let t = x.rem_euclid(23);
    let level = |c: i32| (hash(c, 31 ^ seed) % 4) as i32 * amp / 3;
    let (a, b) = (level(cell), level(cell + 1));
    // Two-pixel steps down a steep face at the end of each plateau.
    let edge = 23 - t;
    if a > b && edge <= (a - b) / 2 {
        b + edge * 2
    } else {
        a
    }
}

/// Pointed mountains: one peak per cell, slopes of one pixel per pixel.
fn peak_height(x: i32, amp: i32, seed: u32) -> i32 {
    let cell = x.div_euclid(31);
    let peak = |c: i32| {
        let r = hash(c, 47 ^ seed);
        (
            c * 31 + 8 + (r % 15) as i32,
            amp / 2 + (r >> 8) as i32 % (amp / 2 + 1),
        )
    };
    (cell - 1..=cell + 1)
        .map(|c| {
            let (px, ph) = peak(c);
            ph - (x - px).abs() * 2 / 3
        })
        .max()
        .unwrap_or(0)
        .max(0)
}

impl Enclosure {
    /// The classic meadow.
    pub fn new(width: usize, height: usize) -> Self {
        Self::with(width, height, &MEADOW)
    }

    /// Any landscape. The geometry is the same in all of them.
    pub fn with(width: usize, height: usize, landscape: &'static Landscape) -> Self {
        Enclosure {
            width,
            height,
            ground: ((height * 7 + 5) / 10) as i32,
            landscape,
            variety: 0,
        }
    }

    /// The same landscape arranged by `variety` (usually the zoo seed).
    pub fn varied(mut self, variety: u32) -> Self {
        self.variety = variety;
        self
    }

    /// The classic meadow arrangement (the demo, the hero film, the tests).
    fn classic(&self) -> bool {
        self.variety == 0 && self.landscape.id == MEADOW.id
    }

    /// Lowest and highest row a creature's feet may stand on.
    pub fn walk_band(&self) -> (i32, i32) {
        (self.ground + 2, self.height as i32 - 2)
    }

    /// Draws all background layers. `scroll` pans the scene horizontally;
    /// each layer moves by an integer fraction of it (parallax). `drift`
    /// moves only the clouds (pixels), for a living sky on a still stage.
    pub fn draw(&self, fb: &mut Framebuffer, assets: &Assets, scroll: i32, drift: i32) {
        let p = &assets.palette;
        let ix = |c: char| p.index(c).unwrap_or(p.outline);
        let (w, g) = (self.width as i32, self.ground);

        // Sky: one flat colour, no gradients.
        fb.fill_rect(0, 0, self.width, g as usize, ix(self.landscape.sky));

        // Clouds drift slowest.
        if let Some(clouds) = assets.props.get("cloud").filter(|_| self.landscape.clouds) {
            let small = assets.props.get("cloud_small").unwrap_or(clouds);
            let span = w + 60;
            for (sprite, x0, y) in self.clouds(scroll) {
                let fbx = shade::shade(if sprite == 0 { clouds } else { small }, p);
                let x = (x0 + drift).rem_euclid(span) - 30;
                fb.blit(&fbx, x, y);
            }
        }
        self.draw_scenery(fb, assets, scroll);
    }

    /// Where the clouds are before drifting: (0 = big / 1 = small, x, y).
    /// They wrap around a span of `width + 60` and are drawn 30 px left of x.
    pub fn clouds(&self, scroll: i32) -> Vec<(usize, i32, i32)> {
        let (w, g) = (self.width as i32, self.ground);
        let horizon = g - g / 3;
        (0..(w / 40 + 2))
            .map(|i| {
                let y = 2 + (hash(i, 7) % (horizon.max(12) as u32 / 3).max(1)) as i32;
                (usize::from(i % 2 != 0), i * 47 - scroll / 8, y)
            })
            .collect()
    }

    /// Everything in front of the sky and the clouds: stars and things in
    /// the sky, hills, a landmark, fence, plants, ground and what lies on
    /// it. Transparent where the sky shows.
    pub fn draw_scenery(&self, fb: &mut Framebuffer, assets: &Assets, scroll: i32) {
        let p = &assets.palette;
        let ix = |c: char| p.index(c).unwrap_or(p.outline);
        let (w, h, g) = (self.width as i32, self.height as i32, self.ground);
        let land = self.landscape;
        let classic = self.classic();
        let v = self.variety;

        // Stars: fixed in the sky.
        if let Some(star) = land.stars.map(ix) {
            for y in 0..g - 8 {
                for x in 0..w {
                    let r = hash((x + scroll / 8) * 977 + y, v ^ 0x5717);
                    if r.is_multiple_of(149) {
                        fb.set(x as usize, y as usize, star);
                    }
                }
            }
        }
        // Something in the sky (a balloon, a planet), in some worlds.
        if !classic && !land.sky_props.is_empty() && hash(1, v ^ 0x51c7) % 100 < 55 {
            let name = land.sky_props[(hash(2, v ^ 0x51c7) as usize) % land.sky_props.len()];
            if let Some(prop) = assets.props.get(name) {
                let x = 8 + (hash(3, v ^ 0x51c7) % 170) as i32 - scroll / 8;
                let y = 2 + (hash(4, v ^ 0x51c7) % (g / 4).max(1) as u32) as i32;
                fb.blit(&shade::shade(prop, p), x, y);
            }
        }

        // Far hills: hazy, no outline.
        let (period, seed) = if classic {
            (29, 11)
        } else {
            (25 + (v % 9) as i32, 11 ^ v)
        };
        for x in 0..w {
            let wx = x + scroll / 4;
            let hh = match land.far_shape {
                Hills::Rolling => 2 + hill_height(wx, period, (g / 4).max(2), seed),
                Hills::Mesas => mesa_height(wx, (g / 3).max(3), seed),
                Hills::Peaks => peak_height(wx, (g / 3).max(4), seed),
                Hills::Sea => 5,
            };
            fb.fill_rect(x, g - hh - 6, 1, (hh + 6) as usize, ix(land.far));
        }
        if land.far_shape == Hills::Sea {
            // Glints on the water.
            for x in 0..w {
                if hash(x + scroll / 4, v ^ 0x5ea).is_multiple_of(9) {
                    fb.set(
                        x as usize,
                        (g - 7 + (hash(x, v) % 3) as i32) as usize,
                        ix('S'),
                    );
                }
            }
        }
        // Near hills.
        let near_seed = if classic { 23 } else { 23 ^ v.rotate_left(7) };
        // By the sea the dunes stay low, so the water shows.
        let near_amp = if land.far_shape == Hills::Sea {
            1
        } else {
            (g / 6).max(2)
        };
        for x in 0..w {
            let hh = hill_height(x + scroll / 2, 19, near_amp, near_seed)
                + if land.far_shape == Hills::Sea { 0 } else { 2 };
            fb.fill_rect(x, g - hh - 3, 1, (hh + 3) as usize, ix(land.near));
        }

        // A landmark on the horizon, in most worlds.
        let landmark = (!classic && !land.landmarks.is_empty() && hash(5, v ^ 0x1a4d) % 100 < 80)
            .then(|| land.landmarks[(hash(6, v ^ 0x1a4d) as usize) % land.landmarks.len()])
            .and_then(|name| assets.props.get(name))
            .map(|prop| (prop, 10 + (hash(7, v ^ 0x1a4d) % 150) as i32 - scroll / 2));
        if let Some((prop, x)) = landmark {
            fb.blit(&shade::shade(prop, p), x, g - prop.height() as i32 + 1);
        }

        // Fence and plants, drawn flat into their own layer and shaded like creatures.
        let mut near = Framebuffer::new(self.width + 2, (g + 2) as usize);
        if let Some(wood) = land.fence.map(ix) {
            let offset = (scroll * 3 / 4).rem_euclid(16);
            for x in 0..w + 2 {
                let wx = x + offset;
                if wx % 16 < 2 {
                    near.fill_rect(x, g - 9, 1, 9, wood);
                }
            }
            near.fill_rect(0, g - 7, self.width + 2, 1, wood);
            near.fill_rect(0, g - 4, self.width + 2, 1, wood);
        }
        // The classic meadow piles off-screen pixels into column 0 (kept, so
        // the classic picture never changes); every other world clips them.
        let stamp = |near: &mut Framebuffer, b: &Framebuffer, x: i32| {
            for by in 0..b.height() {
                for bx in 0..b.width() {
                    let c = b.get(bx, by);
                    let (px, py) = (x + bx as i32, g - b.height() as i32 + by as i32 + 1);
                    if c != 0 && (classic || (px >= 0 && py >= 0)) {
                        near.set(px.max(0) as usize, py.max(0) as usize, c);
                    }
                }
            }
        };
        if classic {
            if let Some(bush) = assets.props.get(land.shrubs[0]) {
                for i in 0..(w / 37 + 2) {
                    let x = (i * 37 + 11 - scroll * 3 / 4).rem_euclid(w + 30) - 15;
                    stamp(&mut near, bush, x);
                }
            }
        } else {
            // Plants in cells of 22 px of the world: most cells have one,
            // at its own place, of its own kind; none in front of the landmark.
            let shift = scroll * 3 / 4;
            let busy = landmark.map(|(prop, x)| (x - 6, x + prop.width() as i32 + 6));
            for cell in (shift.div_euclid(22) - 1)..=((shift + w).div_euclid(22) + 1) {
                let r = hash(cell, v ^ 0x5b5b);
                if r % 100 >= 62 {
                    continue;
                }
                let name = land.shrubs[((r >> 8) as usize) % land.shrubs.len()];
                let Some(b) = assets.props.get(name) else {
                    continue;
                };
                let x = cell * 22 + ((r >> 16) % 10) as i32 - shift;
                if busy.is_some_and(|(a, z)| x + b.width() as i32 > a && x < z) {
                    continue;
                }
                stamp(&mut near, b, x);
            }
        }
        let near = shade::shade(&near, p);
        fb.blit(&near, -1, 0);

        // Ground: lit grass edge, body, texture; no outline.
        fb.fill_rect(0, g, self.width, (h - g) as usize, ix(land.ground));
        fb.fill_rect(0, g, self.width, 1, ix(land.ground_edge));
        for y in g + 2..h {
            for x in 0..w {
                let wx = x + scroll;
                let r = hash(wx * 131 + y, 5) % 97;
                if r == 0 {
                    fb.set(x as usize, y as usize, ix(land.speck_light));
                    if y > g + 2 {
                        fb.set(x as usize, (y - 1) as usize, ix(land.speck_light));
                    }
                } else if r < 3 {
                    fb.set(x as usize, y as usize, ix(land.speck_dark));
                }
            }
        }
        if classic {
            if let Some(flower) = assets.props.get(land.ground_props[0]) {
                for i in 0..(w / 29 + 1) {
                    let x = (i * 29 + 7 - scroll).rem_euclid(w + 10) - 5;
                    let y = g + 3 + (hash(i, 3) % ((h - g - 8).max(1) as u32)) as i32;
                    fb.blit(&shade::shade(flower, p), x, y);
                }
            }
        } else {
            for cell in (scroll.div_euclid(26) - 1)..=((scroll + w).div_euclid(26) + 1) {
                let r = hash(cell, v ^ 0x6f6f);
                if r % 100 >= 70 {
                    continue;
                }
                let name = land.ground_props[((r >> 8) as usize) % land.ground_props.len()];
                if let Some(prop) = assets.props.get(name) {
                    let x = cell * 26 + ((r >> 14) % 14) as i32 - scroll;
                    let y = g + 3 + ((r >> 20) % ((h - g - 8).max(1) as u32)) as i32;
                    fb.blit(&shade::shade(prop, p), x, y);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::landscape::LANDSCAPES;

    fn fnv(px: &[u8]) -> u32 {
        px.iter().fold(0x811c_9dc5u32, |h, &b| {
            (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
        })
    }

    /// Every landscape draws at any size and arrangement and fills the frame.
    #[test]
    fn every_landscape_draws_at_every_size() {
        let assets = Assets::load().unwrap();
        for land in LANDSCAPES {
            for variety in [1, 99, 123_456, u32::MAX] {
                for (w, h) in [(32, 24), (80, 44), (192, 108), (300, 120)] {
                    let enc = Enclosure::with(w, h, land).varied(variety);
                    let mut fb = Framebuffer::new(w, h);
                    enc.draw(&mut fb, &assets, 0, 17);
                    assert!(
                        fb.pixels().iter().all(|&p| p != 0),
                        "{} {variety} {w}x{h}",
                        land.id
                    );
                }
            }
        }
    }

    /// A world never changes once released: these pictures are frozen. If
    /// this fails, a landscape's lists or drawing changed and every user of
    /// that landscape would see their zoo move. Only update before a release.
    #[test]
    fn released_worlds_stay_the_same() {
        let assets = Assets::load().unwrap();
        let sums: Vec<(&str, u32)> = LANDSCAPES
            .iter()
            .map(|land| {
                let enc = Enclosure::with(192, 108, land).varied(4242);
                let mut fb = Framebuffer::new(192, 108);
                enc.draw(&mut fb, &assets, 0, 0);
                (land.id, fnv(fb.pixels()))
            })
            .collect();
        let frozen: &[(&str, u32)] = &[
            ("meadow", 0x211fefbc),
            ("desert", 0xa96d8d91),
            ("snow", 0x6ea37c88),
            ("beach", 0xc522d02e),
            ("jungle", 0xf353dc22),
            ("autumn", 0xaabaf0d1),
            ("moon", 0x7cbb859c),
            ("sakura", 0xa5e06d47),
        ];
        if frozen.is_empty() || std::env::var_os("PROCZOO_PRINT").is_some() {
            println!("{sums:x?}");
        }
        for (id, sum) in frozen {
            assert_eq!(
                sums.iter().find(|(i, _)| i == id).map(|s| s.1),
                Some(*sum),
                "{id}"
            );
        }
    }
}
