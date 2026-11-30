//! `motion`: data-driven movement and animation on top of the zoo state.
//!
//! The rules here are a portable specification: integer-only maths, a fixed
//! logic tick decoupled from the frame rate, and a small 32-bit PRNG, so the
//! TypeScript widget can implement the same rules and pass the same JSON
//! fixtures.

pub mod live;
pub mod rng;

/// How one creature is drawn this tick. Demo and live scenes both produce
/// poses, and every stage draws poses the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pose<'a> {
    pub species: &'a str,
    /// Preferred size class code ("S", "M", "L", "XL", "K").
    pub size: &'a str,
    pub anim: &'a str,
    /// Ticks since the animation started (for picking the frame).
    pub anim_ticks: u32,
    pub facing_left: bool,
    /// Anchor position in whole pixels.
    pub x: i32,
    pub feet_y: i32,
}

/// Logic ticks per second. Rendering may run at any rate; state only ever
/// advances in whole ticks.
pub const TICK_HZ: u32 = 20;

/// Which animation frame to show for an animation running at `fps`,
/// `ticks` after it started, with `frames` frames in total.
pub fn frame_index(ticks: u32, fps: u32, frames: usize) -> usize {
    if frames == 0 {
        return 0;
    }
    ((u64::from(ticks) * u64::from(fps) / u64::from(TICK_HZ)) % frames as u64) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_index_follows_fps() {
        // 4 fps at 20 Hz: one frame every 5 ticks.
        assert_eq!(frame_index(0, 4, 4), 0);
        assert_eq!(frame_index(4, 4, 4), 0);
        assert_eq!(frame_index(5, 4, 4), 1);
        assert_eq!(frame_index(20, 4, 4), 0);
        assert_eq!(frame_index(7, 4, 0), 0);
    }
}
