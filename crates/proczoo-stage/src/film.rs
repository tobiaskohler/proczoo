//! A film: a source of readings (the demo story, the hero scene) played
//! through the real zoo, scene and drawing, frame by frame. The GIF export
//! and the census card are made from films, so they look exactly like the
//! live zoo.

use proczoo_assets::landscape::Landscape;
use proczoo_assets::{Assets, Enclosure};
use proczoo_core::{Event, ProcessSnapshot};
use proczoo_motion::TICK_HZ;
use proczoo_motion::live::LiveScene;
use proczoo_render::Framebuffer;
use proczoo_zoo::{Rules, Zoo, ZooState};

use crate::stage;
use crate::widget::rank_widths;

/// Where a film's readings come from: reading `n` is second `n`.
pub type Source = Box<dyn FnMut(u32) -> (ProcessSnapshot, Vec<Event>)>;

/// The hero stage: wide enough for the cast to stand apart, ×4 = 768×432, the widget's stage.
pub const HERO_W: usize = 192;
pub const HERO_H: usize = 108;

/// The hero scene's choreography seed (the same on every computer).
pub const HERO_SEED: u32 = 12;

/// A film in progress.
pub struct Film {
    pub enc: Enclosure,
    pub zoo: Zoo,
    pub scene: LiveScene,
    pub state: ZooState,
    source: Source,
    tick: u32,
    max_visible: usize,
}

impl Film {
    pub fn new(mut source: Source, seed: u32, w: usize, h: usize, max_visible: usize) -> Self {
        let enc = Enclosure::new(w, h);
        let mut zoo = Zoo::new(Rules::builtin());
        zoo.set_stage(w as u32, rank_widths(h));
        let mut scene = LiveScene::new(seed, w, enc.walk_band());
        let (snap, ev) = source(0);
        let state = zoo.update(&snap, &ev, max_visible);
        scene.sync(&state);
        Film {
            enc,
            zoo,
            scene,
            state,
            source,
            tick: 0,
            max_visible,
        }
    }

    /// The demo story (the made-up computer of `proczoo --demo`).
    pub fn story(seed: u32, w: usize, h: usize) -> Self {
        Film::new(
            Box::new(crate::story::reading),
            seed,
            w,
            h,
            (w / 22).clamp(3, 30),
        )
    }

    /// The hero scene, pre-rolled to the first frame worth showing.
    pub fn hero(seed: u32) -> Self {
        let mut f = Film::new(
            Box::new(crate::story::hero::reading),
            seed,
            HERO_W,
            HERO_H,
            8,
        );
        for _ in 0..crate::story::hero::PREROLL_SECS * TICK_HZ {
            f.step();
        }
        f
    }

    /// The same film in another landscape, arranged by `variety` (the
    /// stage's geometry is the same everywhere, so nothing else changes).
    pub fn in_landscape(mut self, landscape: &'static Landscape, variety: u32) -> Self {
        self.enc = Enclosure::with(self.enc.width, self.enc.height, landscape).varied(variety);
        self
    }

    /// One tick; a new reading every second.
    pub fn step(&mut self) {
        self.scene.step();
        self.tick += 1;
        if self.tick.is_multiple_of(TICK_HZ) {
            let (snap, ev) = (self.source)(self.tick / TICK_HZ);
            self.state = self.zoo.update(&snap, &ev, self.max_visible);
            self.scene.sync(&self.state);
        }
    }

    /// The picture now.
    pub fn frame(&self, assets: &Assets) -> Framebuffer {
        let bg = stage::render_background(assets, &self.enc, stage::cloud_drift(self.scene.tick()));
        let (fb, _) = stage::draw_live(
            assets,
            &self.enc,
            &self.scene.placements(),
            None,
            self.scene.tick(),
            bg,
        );
        stage::shaken(&fb, self.scene.shake())
    }

    /// Species on stage right now (for checks).
    pub fn on_stage(&self) -> Vec<String> {
        self.scene
            .placements()
            .into_iter()
            .filter(|p| p.sprite)
            .map(|p| p.species)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// §13: Kaiju, Hydra and a zombie with the Reaper, all in frame within
    /// the first five seconds of the hero GIF.
    #[test]
    fn hero_shows_the_stars_early() {
        let mut f = Film::hero(HERO_SEED);
        let mut seen = std::collections::BTreeSet::new();
        let mut reaper_in_frame = false;
        let mut quake = false;
        for _ in 0..5 * TICK_HZ {
            quake |= f.scene.shake() != (0, 0);
            for p in f.scene.placements() {
                if p.sprite && p.x > 0 && p.x < f.enc.width as i32 {
                    seen.insert(p.species.clone());
                    reaper_in_frame |= p.species == "reaper";
                }
            }
            f.step();
        }
        for s in ["kaiju", "hydra", "zombie", "robot"] {
            assert!(seen.contains(s), "{s} missing in the first 5 s: {seen:?}");
        }
        assert!(reaper_in_frame, "the Reaper is in frame: {seen:?}");
        assert!(quake, "the Kaiju wakes up and the ground shakes");
        assert!(
            f.scene.placements().iter().all(|p| !p.shiny),
            "nothing shines by chance in the hero film"
        );
    }
}
