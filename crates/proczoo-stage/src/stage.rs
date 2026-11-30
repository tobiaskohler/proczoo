//! Composes one frame of the zoo: enclosure plus creatures, as a
//! palette-indexed framebuffer.

use proczoo_assets::{Assets, Enclosure, SizeClass};
use proczoo_core::ProcId;
use proczoo_motion::live::{Effect, LivePlacement};
use proczoo_motion::{Pose, frame_index};
use proczoo_render::Framebuffer;
use proczoo_zoo::Mood;

/// How many size ranks every creature shrinks on a stage of this height.
/// Size classes are ranks, so a small stage shows the same zoo a few whole
/// steps smaller (never scaled); the big monsters stay the biggest.
pub fn step_down(stage_height: usize) -> usize {
    match stage_height {
        h if h >= 76 => 0,
        h if h >= 56 => 1,
        h if h >= 30 => 2,
        _ => 3,
    }
}

fn shrink(size: SizeClass, steps: usize) -> SizeClass {
    (0..steps).fold(size, |s, _| s.smaller())
}

fn size_from_code(code: &str) -> SizeClass {
    match code {
        "M" => SizeClass::M,
        "L" => SizeClass::L,
        "XL" => SizeClass::XL,
        "K" => SizeClass::Kaiju,
        _ => SizeClass::S,
    }
}

/// Clouds drift one pixel every 2 seconds.
pub fn cloud_drift(tick: u32) -> i32 {
    (tick / 40) as i32
}

/// The enclosure alone (changes only when the clouds move; cache it).
pub fn render_background(assets: &Assets, enc: &Enclosure, drift: i32) -> Framebuffer {
    let mut fb = Framebuffer::new(enc.width, enc.height);
    enc.draw(&mut fb, assets, 0, drift);
    fb
}

/// Draws poses (back to front) onto a copy of the background. The one
/// drawing path for demo and live zoo.
pub fn draw_poses<'a>(
    assets: &Assets,
    enc: &Enclosure,
    poses: impl IntoIterator<Item = Pose<'a>>,
    background: Framebuffer,
) -> Framebuffer {
    let mut fb = background;
    let steps = step_down(enc.height);
    for p in poses {
        draw_pose(&mut fb, assets, &p, steps);
    }
    fb
}

/// The sprite frame a pose shows and where its top-left corner goes, or
/// `None` for an unknown species or animation.
pub fn pose_frame<'s>(
    assets: &'s Assets,
    p: &Pose,
    steps: usize,
) -> Option<(&'s Framebuffer, i32, i32)> {
    let species = assets.species.get(p.species)?;
    let wanted = shrink(size_from_code(p.size), steps);
    let sprite = species.sprite_at_most(wanted);
    let anim = sprite.animations.get(p.anim)?;
    let frames = if p.facing_left {
        &anim.left
    } else {
        &anim.right
    };
    let frame = &frames[frame_index(p.anim_ticks, anim.fps, frames.len())];
    let (ax, ay) = sprite.anchor(p.facing_left);
    Some((frame, p.x - ax, p.feet_y - ay))
}

fn draw_pose(fb: &mut Framebuffer, assets: &Assets, p: &Pose, steps: usize) {
    if let Some((frame, x, y)) = pose_frame(assets, p, steps) {
        fb.blit(frame, x, y);
    }
}

/// Where a live creature ended up on the stage (pixels).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drawn {
    pub id: Option<ProcId>,
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

fn ink(assets: &Assets, ch: char) -> u8 {
    assets.palette.index(ch).unwrap_or(1)
}

/// Draws the live scene with its mood overlays (sleep z, ice block, mud)
/// and a marker above the selected creature. Returns where each creature
/// was drawn, back to front.
pub fn draw_live(
    assets: &Assets,
    enc: &Enclosure,
    placements: &[LivePlacement],
    selected: Option<ProcId>,
    tick: u32,
    background: Framebuffer,
) -> (Framebuffer, Vec<Drawn>) {
    let mut fb = background;
    let steps = step_down(enc.height);
    let mut drawn = Vec::with_capacity(placements.len());
    for p in placements {
        let pose = p.pose();
        let Some((frame, x, y)) = pose_frame(assets, &pose, steps) else {
            continue;
        };
        let (w, h) = (frame.width() as i32, frame.height() as i32);
        let salt = p.id.map_or(0, |id| id.pid);
        match p.effect {
            Effect::Egg { age } => draw_egg(&mut fb, assets, x + w / 2, p.feet_y, age),
            Effect::Puff { age } => draw_puff(&mut fb, assets, x + w / 2, y + h / 2, h, age),
            _ => {}
        }
        if !p.sprite {
            continue;
        }
        if p.mood == Mood::Frozen {
            blit_iced(&mut fb, assets, frame, x, y);
        } else if p.shiny {
            blit_shiny(&mut fb, assets, frame, x, y);
        } else if p.species == "critter" && p.variant % CRITTER_COATS.len() as u32 != 0 {
            let coat = CRITTER_COATS[(p.variant % CRITTER_COATS.len() as u32) as usize];
            blit_recoloured(&mut fb, assets, frame, x, y, coat);
        } else {
            fb.blit(frame, x, y);
        }
        match p.mood {
            Mood::Asleep => draw_sleep(&mut fb, assets, x + w * 2 / 3, y, tick, salt),
            Mood::Stuck => draw_mud(&mut fb, assets, x, p.feet_y, w),
            Mood::Awake if p.cpu > 100 => draw_steam(&mut fb, assets, x + w / 2, y, tick, salt),
            Mood::Awake if p.cpu > 80 => draw_sweat(&mut fb, assets, x, y, w, tick, salt),
            _ => {}
        }
        if p.shiny && p.mood != Mood::Frozen {
            draw_glint(&mut fb, assets, x, y, w, h, tick, salt);
        }
        if let Effect::Sparkle { age } = p.effect {
            draw_sparkle(&mut fb, assets, x + w / 2, y + h / 2, w.max(h), age);
        }
        if p.id.is_some() && p.id == selected {
            draw_marker(&mut fb, assets, x + w / 2, y - 2, tick);
        }
        drawn.push(Drawn {
            id: p.id,
            left: x,
            top: y,
            width: w,
            height: h,
        });
    }
    (fb, drawn)
}

/// The whole picture moved by a few pixels (the Kaiju quake); the edge that
/// opens up repeats the neighbouring pixels.
pub fn shaken(fb: &Framebuffer, (dx, dy): (i32, i32)) -> Framebuffer {
    if (dx, dy) == (0, 0) {
        return fb.clone();
    }
    let (w, h) = (fb.width() as i32, fb.height() as i32);
    let mut out = Framebuffer::new(fb.width(), fb.height());
    for y in 0..h {
        for x in 0..w {
            let (sx, sy) = ((x - dx).clamp(0, w - 1), (y - dy).clamp(0, h - 1));
            out.set(x as usize, y as usize, fb.get(sx as usize, sy as usize));
        }
    }
    out
}

/// Rain: short slanted streaks falling over the whole stage.
pub fn draw_rain(fb: &mut Framebuffer, assets: &Assets, tick: u32) {
    let (streak, splash) = (ink(assets, 'C'), ink(assets, 'S'));
    let (w, h) = (fb.width() as i32, fb.height() as i32);
    let drops = (w * h / 180).max(8);
    for k in 0..drops {
        let seed = (k as u32).wrapping_mul(0x9E37_79B9) ^ 0x5bd1_e995;
        let x0 = (seed % w as u32) as i32;
        let speed = 3 + (seed >> 8) as i32 % 2;
        let y = ((seed >> 12) as i32 + tick as i32 * speed).rem_euclid(h + 6) - 6;
        let x = (x0 - y / 4).rem_euclid(w);
        for t in 0..3 {
            set(fb, x - t / 4, y + t, streak);
        }
        if y + 3 >= h - 2 {
            set(fb, x - 1, h - 1, splash);
            set(fb, x + 1, h - 1, splash);
        }
    }
}

/// An egg that wobbles more and more, then cracks.
fn draw_egg(fb: &mut Framebuffer, assets: &Assets, cx: i32, feet: i32, age: u32) {
    const EGG: [&str; 9] = [
        "..###..", ".#####.", ".##o##.", "#######", "##o####", "#####o#", "#######", ".#####.",
        "..###..",
    ];
    let (shell, spot, edge, crack) = (
        ink(assets, 'e'),
        ink(assets, 't'),
        ink(assets, 'u'),
        ink(assets, 'n'),
    );
    // Wobble: still at first, then side to side, faster towards the end.
    let period = if age < 12 {
        0
    } else if age < 28 {
        8
    } else {
        4
    };
    let tilt = if period == 0 {
        0
    } else if (age / (period / 2)).is_multiple_of(2) {
        -1
    } else {
        1
    };
    let top = feet - EGG.len() as i32 + 1;
    for (dy, row) in EGG.iter().enumerate() {
        // Tilting: the top rows lean further than the bottom ones.
        let lean = tilt * (EGG.len() as i32 - dy as i32) / 6;
        for (dx, ch) in row.chars().enumerate() {
            let c = match ch {
                '#' => shell,
                'o' => spot,
                _ => continue,
            };
            let (x, y) = (cx - 3 + dx as i32 + lean, top + dy as i32);
            let outline = row.chars().nth(dx.wrapping_sub(1)).is_none_or(|c| c == '.')
                || row.chars().nth(dx + 1).is_none_or(|c| c == '.');
            set(fb, x, y, if outline { edge } else { c });
        }
    }
    if age >= 30 {
        // A zigzag crack across the middle.
        for (k, dy) in [0, -1, 0, -1, 0].iter().enumerate() {
            set(fb, cx - 2 + k as i32, top + 4 + dy, crack);
        }
    }
}

/// A sparkle burst: eight rays that grow, then thin out.
fn draw_sparkle(fb: &mut Framebuffer, assets: &Assets, cx: i32, cy: i32, size: i32, age: u32) {
    let (bright, warm) = (ink(assets, 'W'), ink(assets, 'y'));
    let r = size / 2 + age as i32 / 2;
    const DIRS: [(i32, i32); 8] = [
        (1, 0),
        (1, 1),
        (0, 1),
        (-1, 1),
        (-1, 0),
        (-1, -1),
        (0, -1),
        (1, -1),
    ];
    for (k, (dx, dy)) in DIRS.iter().enumerate() {
        if (k as u32 + age).is_multiple_of(3) {
            continue; // twinkle
        }
        let (x, y) = (cx + dx * r, cy + dy * r * 2 / 3);
        set(fb, x, y, bright);
        if age < 8 {
            set(fb, x + 1, y, warm);
            set(fb, x - 1, y, warm);
            set(fb, x, y + 1, warm);
            set(fb, x, y - 1, warm);
        }
    }
}

/// A puff of smoke: round blobs that grow and drift up, then fade to
/// scattered specks.
fn draw_puff(fb: &mut Framebuffer, assets: &Assets, cx: i32, cy: i32, size: i32, age: u32) {
    let (light, mid, dark) = (ink(assets, 'w'), ink(assets, 'g'), ink(assets, 's'));
    let grow = age as i32;
    let blobs = [(-4, 0, 3), (3, -1, 4), (0, -4, 3), (-1, 3, 2), (5, 3, 2)];
    let scale = (size / 12).max(1);
    for (k, &(bx, by, br)) in blobs.iter().enumerate() {
        let r = br * scale + grow / 4;
        let (ox, oy) = (
            cx + bx * scale + bx.signum() * grow / 3,
            cy + by * scale - grow / 2,
        );
        for y in -r..=r {
            for x in -r..=r {
                let d = x * x + y * y;
                if d > r * r {
                    continue;
                }
                // Fading: drop more and more pixels in a fixed pattern.
                if age > 10 && (x + y + k as i32 + age as i32).rem_euclid(3) == 0 {
                    continue;
                }
                if age > 15 && (x * 3 + y).rem_euclid(2) == 0 {
                    continue;
                }
                let c = if d > (r - 1) * (r - 1) {
                    dark
                } else if y < -r / 3 {
                    light
                } else {
                    mid
                };
                set(fb, ox + x, oy + y, c);
            }
        }
    }
}

/// Sweat drops flying off a creature working hard (over 80 % CPU).
fn draw_sweat(
    fb: &mut Framebuffer,
    assets: &Assets,
    x: i32,
    top: i32,
    w: i32,
    tick: u32,
    salt: u32,
) {
    let (drop, shine) = (ink(assets, 'S'), ink(assets, 'C'));
    for k in 0..2u32 {
        let phase = ((tick / 3 + salt * 5 + k * 4) % 8) as i32;
        let side = if k == 0 { -1 } else { 1 };
        let (dx, dy) = (
            x + if side < 0 { 1 } else { w - 2 } + side * phase,
            top + 2 + phase * phase / 6,
        );
        set(fb, dx, dy, shine);
        set(fb, dx, dy + 1, drop);
    }
}

/// Steam rising from a creature over 100 % CPU (more than one core).
fn draw_steam(fb: &mut Framebuffer, assets: &Assets, cx: i32, top: i32, tick: u32, salt: u32) {
    let (light, mid) = (ink(assets, 'W'), ink(assets, 'w'));
    for k in 0..3u32 {
        let phase = ((tick / 4 + salt * 3 + k * 3) % 9) as i32;
        let x = cx - 3 + k as i32 * 3 + if phase % 4 < 2 { 0 } else { 1 };
        let y = top - 1 - phase;
        set(fb, x, y, if phase < 4 { light } else { mid });
        if phase < 6 {
            set(fb, x + 1, y, mid);
        }
    }
}

/// Shiny colours: every ramp of the palette swapped for another (greens
/// turn gold, blues magenta, greys icy, browns plum …). Outline, white and
/// glowing eyes stay.
pub const SHINY: [(char, char); 27] = [
    ('V', 'r'),
    ('F', 'O'),
    ('G', 'Y'),
    ('L', 'y'),
    ('D', 'P'),
    ('B', 'p'),
    ('S', 'k'),
    ('d', 'B'),
    ('s', 'S'),
    ('g', 'C'),
    ('w', 'W'),
    ('n', 'P'),
    ('m', 'p'),
    ('u', 'k'),
    ('t', 'h'),
    ('e', 'W'),
    ('R', 'Y'),
    ('E', 'y'),
    ('k', 'W'),
    ('r', 'B'),
    ('o', 'S'),
    ('O', 'S'),
    ('Y', 'C'),
    ('y', 'W'),
    ('P', 'B'),
    ('p', 'C'),
    ('H', 'g'),
];

/// The palette index map for shiny colours (index → index).
pub fn shiny_map(assets: &Assets) -> Vec<u8> {
    let n = assets.palette.colors().len() + 1;
    let mut map: Vec<u8> = (0..n as u16).map(|i| i as u8).collect();
    for (from, to) in SHINY {
        if let (Some(f), Some(t)) = (assets.palette.index(from), assets.palette.index(to)) {
            map[f as usize] = t;
        }
    }
    map
}

fn blit_shiny(fb: &mut Framebuffer, assets: &Assets, frame: &Framebuffer, x: i32, y: i32) {
    let map = shiny_map(assets);
    for fy in 0..frame.height() {
        for fx in 0..frame.width() {
            let i = frame.get(fx, fy);
            if i != 0 {
                set(fb, x + fx as i32, y + fy as i32, map[i as usize]);
            }
        }
    }
}

/// A little star that twinkles at a shiny creature's edge now and then.
#[allow(clippy::too_many_arguments)]
fn draw_glint(
    fb: &mut Framebuffer,
    assets: &Assets,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    tick: u32,
    salt: u32,
) {
    let phase = (tick + salt * 13) % 40;
    if phase >= 8 {
        return;
    }
    let spot = (tick + salt * 13) / 40 + salt;
    let (gx, gy) = match spot % 4 {
        0 => (x + 1, y + 1),
        1 => (x + w - 2, y + 2),
        2 => (x + w - 3, y + h / 2),
        _ => (x + 2, y + h / 2 - 1),
    };
    let (core, ray) = (ink(assets, 'W'), ink(assets, 'y'));
    set(fb, gx, gy, core);
    if (2..6).contains(&phase) {
        for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
            set(fb, gx + dx, gy + dy, ray);
        }
    }
}

/// Critter coats: the orange ramp (deepest, low, base, high) is swapped for
/// another ramp of the palette. The first entry is the drawn original.
pub const CRITTER_COATS: [[char; 4]; 7] = [
    ['m', 'r', 'O', 'Y'],
    ['d', 's', 'g', 'w'],
    ['K', 'D', 'd', 's'],
    ['n', 'm', 'u', 't'],
    ['R', 'E', 'k', 'h'],
    ['m', 'u', 't', 'e'],
    ['n', 'P', 'p', 'k'],
];

fn blit_recoloured(
    fb: &mut Framebuffer,
    assets: &Assets,
    frame: &Framebuffer,
    x: i32,
    y: i32,
    coat: [char; 4],
) {
    let from = CRITTER_COATS[0].map(|c| ink(assets, c));
    let to = coat.map(|c| ink(assets, c));
    for fy in 0..frame.height() {
        for fx in 0..frame.width() {
            let i = frame.get(fx, fy);
            if i == 0 {
                continue;
            }
            let c = from.iter().position(|&f| f == i).map_or(i, |k| to[k]);
            set(fb, x + fx as i32, y + fy as i32, c);
        }
    }
}

/// The sprite recoloured as ice, inside a block of ice.
fn blit_iced(fb: &mut Framebuffer, assets: &Assets, frame: &Framebuffer, x: i32, y: i32) {
    let (deep, mid, light, white) = (
        ink(assets, 'B'),
        ink(assets, 'S'),
        ink(assets, 'C'),
        ink(assets, 'W'),
    );
    let (w, h) = (frame.width() as i32, frame.height() as i32);
    // The block: a light rim with a bright top edge.
    for bx in -1..=w {
        set(fb, x + bx, y - 1, white);
        set(fb, x + bx, y + h - 1, light);
    }
    for by in 0..h {
        set(fb, x - 1, y + by, light);
        set(fb, x + w, y + by, light);
    }
    for fy in 0..h {
        for fx in 0..w {
            let i = frame.get(fx as usize, fy as usize);
            if i == 0 {
                continue;
            }
            let l = assets.palette.luma(i);
            let c = if l > 0.75 {
                white
            } else if l > 0.45 {
                light
            } else if l > 0.2 {
                mid
            } else {
                deep
            };
            set(fb, x + fx, y + fy, c);
        }
    }
    // A glint.
    set(fb, x + 1, y + 1, white);
    set(fb, x + 2, y + 1, white);
    set(fb, x + 1, y + 2, white);
}

fn set(fb: &mut Framebuffer, x: i32, y: i32, index: u8) {
    if x >= 0 && y >= 0 && (x as usize) < fb.width() && (y as usize) < fb.height() {
        fb.set(x as usize, y as usize, index);
    }
}

/// Two small z's drifting up from a sleeper's head.
fn draw_sleep(fb: &mut Framebuffer, assets: &Assets, x: i32, top: i32, tick: u32, salt: u32) {
    const Z: [&str; 4] = ["####", "..#.", ".#..", "####"];
    let c = ink(assets, 'w');
    for k in 0..2u32 {
        let phase = ((tick / 8 + salt * 7 + k * 5) % 10) as i32;
        let (zx, zy) = (x + phase / 3 + k as i32 * 3, top - 3 - phase);
        if phase > 8 {
            continue;
        }
        for (dy, row) in Z.iter().enumerate() {
            for (dx, ch) in row.chars().enumerate() {
                if ch == '#' {
                    set(fb, zx + dx as i32, zy + dy as i32, c);
                }
            }
        }
    }
}

/// Mud around the feet of a creature stuck waiting for I/O.
fn draw_mud(fb: &mut Framebuffer, assets: &Assets, x: i32, feet: i32, w: i32) {
    let (dark, mud, wet) = (ink(assets, 'n'), ink(assets, 'm'), ink(assets, 'u'));
    let inset = (w / 8).max(1);
    for mx in x - 1..x + w + 1 {
        set(fb, mx, feet, dark);
    }
    for mx in x + inset - 2..x + w - inset + 2 {
        set(fb, mx, feet - 1, mud);
    }
    for mx in x + inset..x + w - inset {
        set(fb, mx, feet - 2, mud);
    }
    for k in 0..3 {
        set(fb, x + inset + 1 + k * (w / 3).max(2), feet - 2, wet);
    }
}

/// A small bobbing arrow above the selected creature.
fn draw_marker(fb: &mut Framebuffer, assets: &Assets, cx: i32, above: i32, tick: u32) {
    let (fill, edge) = (ink(assets, 'y'), ink(assets, 'O'));
    let bob = ((tick / 6) % 2) as i32;
    let base = above - 3 - bob;
    for (dy, half) in [(0i32, 2i32), (1, 1), (2, 0)] {
        for dx in -half..=half {
            let c = if dx.abs() == half { edge } else { fill };
            set(fb, cx + dx, base + dy, c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checksum(fb: &Framebuffer) -> u64 {
        // FNV-1a over the palette indices.
        fb.pixels().iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
    }

    #[test]
    fn same_tick_same_frame() {
        let assets = Assets::load().unwrap();
        let (mut a, mut b) = (Film::story(42, 160, 90), Film::story(42, 160, 90));
        for _ in 0..321 {
            a.step();
            b.step();
        }
        assert_eq!(checksum(&a.frame(&assets)), checksum(&b.frame(&assets)));
    }

    use crate::film::Film;

    /// Golden frame: the demo at seed 42, tick 200, on a 160×90 stage.
    /// If you changed art or choreography on purpose, look at
    /// `proczoo --demo --snapshot out.png --tick 200 --size 160x90` and
    /// update the constant.
    #[test]
    fn golden_frame() {
        let assets = Assets::load().unwrap();
        let mut s = Film::story(42, 160, 90);
        for _ in 0..200 {
            s.step();
        }
        let fb = s.frame(&assets);
        assert_eq!(
            checksum(&fb),
            GOLDEN,
            "golden frame changed: {:#x}",
            checksum(&fb)
        );
    }

    const GOLDEN: u64 = 0x47ba_87d1_4b60_1807;

    #[test]
    fn small_stages_shrink_in_whole_ranks() {
        assert_eq!(step_down(90), 0);
        assert_eq!(step_down(46), 2);
        assert_eq!(shrink(SizeClass::Kaiju, step_down(46)), SizeClass::L);
        assert_eq!(shrink(SizeClass::L, step_down(46)), SizeClass::S);
    }
}

#[cfg(test)]
mod strip {
    use super::*;
    use proczoo_core::SafeName;
    use proczoo_motion::live::LiveScene;
    use proczoo_render::png_out;
    use proczoo_zoo::{Creature, ZooEvent, ZooState};

    fn c(pid: u32, species: &str, mood: Mood, rank: usize, cpu: f32) -> Creature {
        let id = ProcId { pid, start_time: 1 };
        Creature {
            id,
            species: species.into(),
            label: SafeName::new(species),
            rank,
            mood,
            heads: 1,
            helpers: 0,
            rss_bytes: 0,
            cpu_percent: cpu,
            own_user: true,
            members: vec![id],
            orphan: false,
            me: false,
            coat: None,
            shiny: false,
        }
    }

    /// Writes effects.png to the temp directory: frames of the event animations, for looking at.
    #[test]
    #[ignore]
    fn effects_strip() {
        let assets = Assets::load().unwrap();
        let palette = assets.palette.render_palette(None).unwrap();
        let enc = Enclosure::new(120, 76);
        let mut scene = LiveScene::new(3, enc.width, enc.walk_band());
        let base = vec![
            c(1, "robot", Mood::Asleep, 2, 0.0),
            c(3, "critter", Mood::Asleep, 0, 0.0),
            c(4, "critter", Mood::Awake, 1, 90.0),
            c(5, "critter", Mood::Awake, 0, 150.0),
        ];
        scene.sync(&ZooState {
            visible: base.clone(),
            ..Default::default()
        });
        let mut v = base.clone();
        v.push(c(2, "critter", Mood::Asleep, 0, 0.0));
        v.retain(|x| x.id.pid != 3);
        let events = vec![
            ZooEvent::Born {
                id: ProcId {
                    pid: 2,
                    start_time: 1,
                },
                species: "critter".into(),
                label: SafeName::new("zsh"),
                parent: Some(ProcId {
                    pid: 1,
                    start_time: 1,
                }),
                rss_bytes: 1,
            },
            ZooEvent::Died {
                id: ProcId {
                    pid: 3,
                    start_time: 1,
                },
                species: "critter".into(),
                label: SafeName::new("x"),
                was_zombie: false,
                age_secs: 1,
            },
        ];
        scene.sync(&ZooState {
            visible: v,
            events,
            ..Default::default()
        });
        let mut frames = Vec::new();
        for t in 0..60u32 {
            if [6, 20, 34, 42, 46, 52].contains(&t) {
                let bg = render_background(&assets, &enc, 0);
                let (mut fb, _) =
                    draw_live(&assets, &enc, &scene.placements(), None, scene.tick(), bg);
                if t >= 46 {
                    draw_rain(&mut fb, &assets, scene.tick());
                }
                frames.push(fb);
            }
            scene.step();
        }
        let mut sheet = Framebuffer::new(enc.width * 3, enc.height * 2);
        for (i, f) in frames.iter().enumerate() {
            sheet.blit(
                f,
                ((i % 3) * enc.width) as i32,
                ((i / 3) * enc.height) as i32,
            );
        }
        std::fs::write(
            "/tmp/effects.png",
            png_out::encode(&sheet, &palette, 3, None).unwrap(),
        )
        .unwrap();
    }
}

#[cfg(test)]
mod shiny_sheet {
    use super::*;
    use proczoo_assets::SizeClass;

    /// Review sheet: every species plain and shiny on meadow, snow, desert
    /// and moon ground, by day, night and heat.
    /// `cargo test -p proczoo-stage shiny_contact_sheet -- --ignored`
    #[test]
    #[ignore]
    fn shiny_contact_sheet() {
        let assets = Assets::load().unwrap();
        let grounds = ['G', 'W', 't', 'g'];
        let ids: Vec<&String> = assets.species.keys().collect();
        let cell = 30usize;
        let mut fb = Framebuffer::new(cell * ids.len() * 2, cell * grounds.len());
        for (gi, g) in grounds.iter().enumerate() {
            fb.fill_rect(0, (gi * cell) as i32, fb.width(), cell, ink(&assets, *g));
            for (si, id) in ids.iter().enumerate() {
                let sp = &assets.species[*id];
                let s = sp.sprite_at_most(SizeClass::M);
                let f = &s.animations["idle"].right[0];
                for k in 0..2 {
                    let x = ((si * 2 + k) * cell + 2) as i32;
                    let y = (gi * cell + cell - 2 - f.height().min(cell - 2)) as i32;
                    if k == 1 {
                        blit_shiny(&mut fb, &assets, f, x, y);
                        draw_glint(
                            &mut fb,
                            &assets,
                            x,
                            y,
                            f.width() as i32,
                            f.height() as i32,
                            3,
                            0,
                        );
                    } else {
                        fb.blit(f, x, y);
                    }
                }
            }
        }
        for swap in [None, Some("night"), Some("heat")] {
            let pal = assets.palette.render_palette(swap).unwrap();
            let png = proczoo_render::png_out::encode(&fb, &pal, 3, None).unwrap();
            std::fs::write(format!("/tmp/shiny-{}.png", swap.unwrap_or("day")), png).unwrap();
        }
    }
}
