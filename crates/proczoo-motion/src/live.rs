//! The live zoo: actors that follow real creatures.
//!
//! [`LiveScene::sync`] takes the latest [`ZooState`] (about once a second),
//! [`LiveScene::step`] advances the animation at [`crate::TICK_HZ`]. Every
//! creature keeps its actor (position, direction) for as long as it lives,
//! and a little longer: a creature whose process ended says goodbye in a
//! puff of smoke, one that is no longer shown walks off the stage, and a
//! reaped zombie waits for the Reaper. Newborns hatch from an egg next to
//! their parent. The Kaiju waking up shakes the ground and the small ones
//! run. All rules are integer-only and deterministic.

use std::collections::{HashMap, HashSet};

use proczoo_core::{ProcId, SafeName};
use proczoo_zoo::{Creature, Mood, RANKS, ZooEvent, ZooState};

use crate::rng::Rng;

/// How long an egg wobbles before it hatches (ticks).
pub const EGG_TICKS: u32 = 40;
/// How long the hatching sparkle lasts.
pub const SPARKLE_TICKS: u32 = 14;
/// A dying creature hops for this long, then turns into smoke.
const GOODBYE_TICKS: u32 = 16;
/// How long the smoke puff lasts.
pub const PUFF_TICKS: u32 = 20;
/// How long the ground shakes when the Kaiju wakes.
const SHAKE_TICKS: u32 = 30;
/// How long the small creatures run from the Kaiju.
const FLEE_TICKS: u32 = 70;
/// The Reaper tips his hat for this long after collecting a zombie.
const HAT_TICKS: u32 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Exit {
    /// The process ended: a little goodbye hop, then smoke.
    Goodbye,
    /// No longer among the shown: walks to the nearest edge.
    WalkOff,
    /// A zombie whose process is gone: waits for the Reaper.
    Reaped,
}

#[derive(Debug, Clone, PartialEq)]
struct Actor {
    id: ProcId,
    species: String,
    rank: usize,
    mood: Mood,
    label: SafeName,
    /// Colour variant, from the name and the zoo seed.
    variant: u32,
    shiny: bool,
    heads: u32,
    /// CPU percent, quantised at sync (motion rules are integer-only).
    cpu: u32,
    x16: i32,
    feet_y: i32,
    facing_left: bool,
    walking: bool,
    timer: u32,
    anim_start: u32,
    /// Tick it hatched from its egg at, if it was born on stage.
    born_at: Option<u32>,
    exit: Option<(Exit, u32)>,
    /// Running from the Kaiju until this tick.
    flee_until: u32,
    /// Grandma Init: the orphan she is fetching, and where her chair is.
    errand: Option<(ProcId, u32)>,
    home_x16: i32,
}

impl Actor {
    fn present(&self) -> bool {
        self.exit.is_none()
    }
}

/// The reaper's job: walk to a zombie, wait while it exists, collect it,
/// tip his hat, then leave.
#[derive(Debug, Clone, PartialEq)]
struct Reaper {
    x16: i32,
    feet_y: i32,
    target: Option<ProcId>,
    facing_left: bool,
    leaving: bool,
    anim_start: u32,
    walking: bool,
    hat_until: u32,
}

/// Short effects a stage draws around an actor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    None,
    /// An egg wobbling, `age` ticks old (the creature is not drawn yet).
    Egg {
        age: u32,
    },
    /// Sparkles around a creature that just hatched.
    Sparkle {
        age: u32,
    },
    /// A puff of smoke where the creature was (it is not drawn).
    Puff {
        age: u32,
    },
}

/// What a stage draws for one actor.
#[derive(Debug, Clone, PartialEq)]
pub struct LivePlacement {
    /// `None` for the reaper (not a process).
    pub id: Option<ProcId>,
    pub species: String,
    pub size: &'static str,
    pub anim: &'static str,
    pub anim_ticks: u32,
    pub facing_left: bool,
    pub x: i32,
    pub feet_y: i32,
    pub mood: Mood,
    pub label: SafeName,
    /// Colour variant (critters): the same name gets the same colour in one
    /// zoo, but zoos differ from machine to machine.
    pub variant: u32,
    /// A rare shiny one: other colours, a glint now and then.
    pub shiny: bool,
    pub heads: u32,
    /// CPU percent, whole numbers.
    pub cpu: u32,
    pub effect: Effect,
    /// False while the creature is still an egg or already smoke.
    pub sprite: bool,
}

impl LivePlacement {
    pub fn pose(&self) -> crate::Pose<'_> {
        crate::Pose {
            species: &self.species,
            size: self.size,
            anim: self.anim,
            anim_ticks: self.anim_ticks,
            facing_left: self.facing_left,
            x: self.x,
            feet_y: self.feet_y,
        }
    }
}

/// The live scene.
#[derive(Debug, Clone)]
pub struct LiveScene {
    width: i32,
    band: (i32, i32),
    seed: u32,
    actors: Vec<Actor>,
    reaper: Option<Reaper>,
    rng: Rng,
    tick: u32,
    shake_until: u32,
}

/// Mixes the seed and a process identity into a stable 32-bit value.
fn mix(seed: u32, id: ProcId) -> u32 {
    let mut h =
        seed ^ id.pid.wrapping_mul(0x9E37_79B9) ^ (id.start_time as u32).wrapping_mul(0x85EB_CA6B);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7FEB_352D);
    h ^= h >> 15;
    h
}

/// FNV-1a of a name, mixed with the zoo seed.
/// A creature's coat colour (critters), from the zoo seed and its name.
pub fn name_hash(seed: u32, name: &str) -> u32 {
    let mut h = 0x811c_9dc5u32 ^ seed;
    for b in name.bytes() {
        h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    }
    h ^ (h >> 16)
}

/// Half width (px) that keeps an actor on stage, by size rank.
fn half_width(rank: usize) -> i32 {
    [8, 12, 16, 26, 36][rank.min(4)]
}

impl LiveScene {
    pub fn new(seed: u32, width: usize, band: (i32, i32)) -> Self {
        LiveScene {
            width: width as i32,
            band,
            seed,
            actors: Vec::new(),
            reaper: None,
            rng: Rng::new(seed ^ 0x5EED),
            tick: 0,
            shake_until: 0,
        }
    }

    pub fn tick(&self) -> u32 {
        self.tick
    }

    /// How far the whole picture is moved this tick (the Kaiju quake), px.
    pub fn shake(&self) -> (i32, i32) {
        if self.tick >= self.shake_until {
            return (0, 0);
        }
        const PATTERN: [(i32, i32); 6] = [(1, 0), (-1, 1), (0, -1), (1, 1), (-1, 0), (0, 1)];
        PATTERN[(self.tick / 2) as usize % PATTERN.len()]
    }

    /// Takes the newest zoo state: adds, updates and retires actors, and
    /// starts the animations for its events.
    pub fn sync(&mut self, state: &ZooState) {
        let tick = self.tick;
        let died: HashMap<ProcId, bool> = state
            .events
            .iter()
            .filter_map(|e| match e {
                ZooEvent::Died { id, was_zombie, .. } => Some((*id, *was_zombie)),
                _ => None,
            })
            .collect();
        let born: HashMap<ProcId, Option<ProcId>> = state
            .events
            .iter()
            .filter_map(|e| match e {
                ZooEvent::Born { id, parent, .. } => Some((*id, *parent)),
                _ => None,
            })
            .collect();
        let visible: HashSet<ProcId> = state.visible.iter().map(|c| c.id).collect();

        // Known creatures keep their place; those leaving get an exit.
        let mut by_id: HashMap<ProcId, usize> = HashMap::new();
        for (i, a) in self.actors.iter_mut().enumerate() {
            by_id.insert(a.id, i);
            if a.exit.is_some() || visible.contains(&a.id) {
                continue;
            }
            let exit = match died.get(&a.id) {
                Some(true) if self.reaper.is_some() || a.mood == Mood::Zombie => Exit::Reaped,
                Some(_) => Exit::Goodbye,
                None => Exit::WalkOff,
            };
            a.exit = Some((exit, tick));
            a.anim_start = tick;
            if exit == Exit::WalkOff {
                a.walking = true;
                a.facing_left = a.x16 < self.width * 8;
            }
        }
        let mut newcomers = Vec::new();
        for c in &state.visible {
            match by_id.get(&c.id) {
                Some(&i) if self.actors[i].exit.is_none() => {
                    let a = &mut self.actors[i];
                    if a.mood != c.mood {
                        a.anim_start = tick;
                        a.walking = false;
                        a.timer = 0;
                    }
                    update(a, c);
                }
                // Back on stage while walking off: turn around.
                Some(&i) if self.actors[i].exit.map(|e| e.0) == Some(Exit::WalkOff) => {
                    let a = &mut self.actors[i];
                    a.exit = None;
                    update(a, c);
                }
                Some(_) => {}
                None => newcomers.push(c),
            }
        }
        // Newborns hatch next to their parent if it is on stage; everyone
        // else goes into the widest free stretch of the stage.
        for c in newcomers {
            let h = mix(self.seed, c.id);
            let mut a = Actor {
                id: c.id,
                species: String::new(),
                rank: 0,
                mood: c.mood,
                label: c.label.clone(),
                variant: c
                    .coat
                    .unwrap_or_else(|| name_hash(self.seed, c.label.as_str())),
                shiny: c.shiny,
                heads: c.heads,
                cpu: 0,
                x16: 0,
                feet_y: 0,
                facing_left: h & 1 == 0,
                walking: false,
                timer: h % 40,
                anim_start: tick,
                born_at: None,
                exit: None,
                flee_until: 0,
                errand: None,
                home_x16: 0,
            };
            update(&mut a, c);
            let hw = half_width(a.rank);
            let parent = born
                .get(&c.id)
                .copied()
                .flatten()
                .and_then(|p| self.actors.iter().find(|x| x.id == p && x.present()));
            let x = match (born.contains_key(&c.id), parent) {
                (true, Some(p)) => {
                    let side = if h & 2 == 0 { -1 } else { 1 };
                    p.x16 / 16 + side * (half_width(p.rank) + hw + 2)
                }
                _ => self.widest_gap() + (h % 9) as i32 - 4,
            };
            let x = x.clamp(hw, (self.width - hw).max(hw));
            if born.contains_key(&c.id) {
                a.born_at = Some(tick);
            }
            // Big creatures stand further back; zombies come to the front.
            let (lo, hi) = self.band;
            let depth = match (a.mood, a.rank) {
                (Mood::Zombie, _) => 80 + ((h >> 8) % 21) as i32,
                (_, 4) => 0,
                (_, 3) => 15,
                _ => 30 + ((h >> 8) % 71) as i32,
            };
            a.x16 = x * 16;
            a.home_x16 = a.x16;
            a.feet_y = match parent {
                Some(p) if a.born_at.is_some() => p.feet_y.max(lo + (hi - lo) * 30 / 100),
                _ => lo + (hi - lo).max(0) * depth / 100,
            };
            self.actors.push(a);
        }
        self.actors.sort_by_key(|a| (a.feet_y, a.id));

        for e in &state.events {
            match e {
                ZooEvent::Woke { id, species, .. } if species == "kaiju" => self.quake(*id),
                ZooEvent::Orphaned { id, .. } => {
                    let orphan_here = self.actors.iter().any(|a| a.id == *id && a.present());
                    if let Some(g) = self
                        .actors
                        .iter_mut()
                        .find(|a| a.species == "oma_init" && a.present())
                        && orphan_here
                    {
                        g.errand = Some((*id, tick));
                    }
                }
                _ => {}
            }
        }
        self.call_reaper();
    }

    /// The Kaiju woke: the ground shakes and the small ones run away.
    fn quake(&mut self, kaiju: ProcId) {
        let Some(kx) = self
            .actors
            .iter()
            .find(|a| a.id == kaiju && a.present())
            .map(|a| a.x16)
        else {
            return;
        };
        self.shake_until = self.tick + SHAKE_TICKS;
        for a in &mut self.actors {
            if a.present() && a.rank <= 1 && a.mood != Mood::Zombie && a.species != "oma_init" {
                a.flee_until = self.tick + FLEE_TICKS;
                a.facing_left = a.x16 < kx;
                a.anim_start = self.tick;
            }
        }
    }

    fn call_reaper(&mut self) {
        let zombie = self
            .actors
            .iter()
            .find(|a| a.mood == Mood::Zombie && matches!(a.exit, None | Some((Exit::Reaped, _))))
            .map(|a| (a.id, a.feet_y));
        let tick = self.tick;
        match (&mut self.reaper, zombie) {
            (None, Some((id, feet))) => {
                self.reaper = Some(Reaper {
                    x16: (self.width + 20) * 16,
                    feet_y: feet,
                    target: Some(id),
                    facing_left: true,
                    leaving: false,
                    anim_start: tick,
                    walking: true,
                    hat_until: 0,
                });
            }
            (Some(r), Some((id, feet))) if r.target != Some(id) => {
                r.target = Some(id);
                r.feet_y = feet;
                r.leaving = false;
            }
            (Some(r), None) if !r.leaving => {
                r.leaving = true;
                r.target = None;
            }
            _ => {}
        }
    }

    /// Centre of the widest stretch of stage not covered by any actor.
    fn widest_gap(&self) -> i32 {
        let mut spans: Vec<(i32, i32)> = self
            .actors
            .iter()
            .filter(|a| a.present())
            .map(|a| {
                let x = a.x16.div_euclid(16);
                let hw = half_width(a.rank);
                (x - hw, x + hw)
            })
            .collect();
        spans.sort_unstable();
        let (mut best, mut best_len) = (self.width / 2, -1);
        let mut edge = 0;
        for (l, r) in spans.into_iter().chain([(self.width, self.width)]) {
            if l - edge > best_len {
                best_len = l - edge;
                best = (edge + l) / 2;
            }
            edge = edge.max(r);
        }
        best
    }

    /// Advances the animation by one tick.
    pub fn step(&mut self) {
        self.tick += 1;
        let tick = self.tick;
        let width = self.width;
        // Where everyone stood at the start of the tick, for keeping apart.
        let spans: Vec<(ProcId, i32, i32, i32)> = self
            .actors
            .iter()
            .filter(|a| a.present() && a.born_at.is_none_or(|b| tick - b >= EGG_TICKS))
            .map(|a| (a.id, a.x16, half_width(a.rank) * 16, a.feet_y))
            .collect();
        let crowded = |id: ProcId, from: i32, to: i32, hw: i32, feet: i32| {
            // Moving to `to` brings it closer to a neighbour it overlaps.
            spans.iter().any(|&(other, ox, ohw, of)| {
                other != id
                    && (of - feet).abs() < 14
                    && (to - ox).abs() < hw + ohw - 4 * 16
                    && (to - ox).abs() < (from - ox).abs()
            })
        };
        let orphans: HashMap<ProcId, i32> = self.actors.iter().map(|a| (a.id, a.x16)).collect();
        for a in &mut self.actors {
            let hw = half_width(a.rank);
            if let Some((exit, _)) = a.exit {
                match exit {
                    Exit::WalkOff => {
                        let dir = if a.facing_left { -1 } else { 1 };
                        a.x16 += dir * 12;
                    }
                    Exit::Goodbye => a.walking = false,
                    Exit::Reaped => {
                        a.walking = true;
                        walk(&mut a.x16, &mut a.facing_left, 3, hw, width);
                    }
                }
                continue;
            }
            if a.born_at.is_some_and(|b| tick - b < EGG_TICKS) {
                continue;
            }
            if tick < a.flee_until {
                if !a.walking {
                    a.anim_start = tick;
                }
                a.walking = true;
                walk(&mut a.x16, &mut a.facing_left, 22, hw, width);
                continue;
            }
            if let Some((orphan, since)) = a.errand {
                // Grandma walks over, stays a moment, walks back to her chair.
                let target = orphans.get(&orphan).copied().filter(|_| tick - since < 400);
                let goal = match target {
                    Some(ox) if tick - since < 160 => {
                        ox + (hw + 10) * 16 * if ox > a.home_x16 { -1 } else { 1 }
                    }
                    _ => a.home_x16,
                };
                let d = goal - a.x16;
                let was = a.walking;
                a.walking = d.abs() > 16;
                if a.walking {
                    a.facing_left = d < 0;
                    a.x16 += d.signum() * 8;
                } else if goal == a.home_x16 && tick - since > 30 {
                    a.errand = None;
                    a.facing_left = false;
                }
                if a.walking != was {
                    a.anim_start = tick;
                }
                continue;
            }
            match a.mood {
                Mood::Awake => {
                    if a.timer == 0 {
                        a.walking = self.rng.range(1, 100) > 45;
                        a.timer = if a.walking {
                            self.rng.range(30, 110)
                        } else {
                            self.rng.range(20, 80)
                        };
                        if a.walking && self.rng.range(1, 3) == 1 {
                            a.facing_left = !a.facing_left;
                        }
                        a.anim_start = tick;
                    } else {
                        a.timer -= 1;
                    }
                    if a.walking {
                        // Busier creatures walk faster.
                        let speed = 6 + a.cpu.min(200) as i32 / 12;
                        let dir = if a.facing_left { -1 } else { 1 };
                        if crowded(a.id, a.x16, a.x16 + dir * speed, hw * 16, a.feet_y) {
                            a.facing_left = !a.facing_left;
                        } else {
                            walk(&mut a.x16, &mut a.facing_left, speed, hw, width);
                        }
                    }
                }
                Mood::Zombie => {
                    a.walking = true;
                    walk(&mut a.x16, &mut a.facing_left, 3, hw, width);
                }
                Mood::Asleep | Mood::Frozen | Mood::Stuck => {
                    a.walking = a.mood == Mood::Stuck;
                }
            }
        }
        // Retire actors whose exit is over.
        self.actors.retain(|a| match a.exit {
            Some((Exit::Goodbye, since)) => tick - since < GOODBYE_TICKS + PUFF_TICKS,
            Some((Exit::WalkOff, _)) => {
                let x = a.x16 / 16;
                x > -40 && x < width + 40
            }
            _ => true,
        });
        self.step_reaper();
    }

    fn step_reaper(&mut self) {
        let tick = self.tick;
        let width = self.width;
        let Some(r) = &mut self.reaper else { return };
        if tick < r.hat_until {
            return;
        }
        let target = r
            .target
            .and_then(|t| self.actors.iter().position(|a| a.id == t));
        let goal = match target {
            Some(i) => Some(self.actors[i].x16 + 20 * 16),
            None if r.leaving => Some((width + 40) * 16),
            None => None,
        };
        if let Some(goal) = goal {
            let d = goal - r.x16;
            let was = r.walking;
            r.walking = d.abs() > 16;
            if r.walking {
                r.facing_left = d < 0;
                r.x16 += d.signum() * 10;
            }
            if r.walking != was {
                r.anim_start = tick;
            }
            // Arrived at a zombie whose process is gone: collect it.
            if !r.walking
                && let Some(i) = target
                && matches!(self.actors[i].exit, Some((Exit::Reaped, _)))
            {
                // It vanishes in smoke right away.
                self.actors[i].exit = Some((Exit::Goodbye, tick.saturating_sub(GOODBYE_TICKS)));
                self.actors[i].mood = Mood::Asleep;
                r.hat_until = tick + HAT_TICKS;
                r.facing_left = true;
                r.target = None;
                r.anim_start = tick;
            }
        }
        if r.target.is_none() && tick >= r.hat_until && !r.leaving {
            // Next zombie, or home.
            self.call_reaper();
            if let Some(r) = &mut self.reaper
                && r.target.is_none()
            {
                r.leaving = true;
            }
        }
        if let Some(r) = &self.reaper
            && r.leaving
            && r.x16 > (width + 30) * 16
        {
            self.reaper = None;
        }
    }

    /// Everything to draw, back to front.
    pub fn placements(&self) -> Vec<LivePlacement> {
        let tick = self.tick;
        let mut out: Vec<LivePlacement> = self
            .actors
            .iter()
            .map(|a| {
                let (effect, sprite) = match (a.exit, a.born_at) {
                    (Some((Exit::Goodbye, since)), _) if tick - since >= GOODBYE_TICKS => (
                        Effect::Puff {
                            age: tick - since - GOODBYE_TICKS,
                        },
                        false,
                    ),
                    (_, Some(b)) if tick - b < EGG_TICKS => (Effect::Egg { age: tick - b }, false),
                    (_, Some(b)) if tick - b < EGG_TICKS + SPARKLE_TICKS => (
                        Effect::Sparkle {
                            age: tick - b - EGG_TICKS,
                        },
                        true,
                    ),
                    _ => (Effect::None, true),
                };
                // The goodbye: a few little hops on the spot.
                let hop = match a.exit {
                    Some((Exit::Goodbye, since)) if tick - since < GOODBYE_TICKS => {
                        i32::from((tick - since) % 8 < 4)
                    }
                    _ => 0,
                };
                LivePlacement {
                    id: Some(a.id),
                    species: if a.mood == Mood::Zombie {
                        "zombie".into()
                    } else {
                        a.species.clone()
                    },
                    size: RANKS[a.rank.min(4)],
                    anim: if a.walking { "walk" } else { "idle" },
                    anim_ticks: if a.mood == Mood::Frozen {
                        0
                    } else {
                        tick - a.anim_start
                    },
                    facing_left: a.facing_left,
                    x: a.x16.div_euclid(16),
                    feet_y: a.feet_y - hop,
                    mood: a.mood,
                    label: a.label.clone(),
                    variant: a.variant,
                    shiny: a.shiny,
                    heads: a.heads,
                    cpu: a.cpu,
                    effect,
                    sprite,
                }
            })
            .collect();
        if let Some(r) = &self.reaper {
            out.push(LivePlacement {
                id: None,
                species: "reaper".into(),
                size: "L",
                anim: if r.walking { "walk" } else { "idle" },
                anim_ticks: tick - r.anim_start,
                facing_left: r.facing_left,
                x: r.x16.div_euclid(16),
                // Tipping the hat: a little bow.
                feet_y: r.feet_y
                    + 1
                    + i32::from(tick < r.hat_until && (tick / 6).is_multiple_of(2)),
                mood: Mood::Awake,
                label: SafeName::new("the reaper"),
                variant: 0,
                shiny: false,
                heads: 1,
                cpu: 0,
                effect: Effect::None,
                sprite: true,
            });
        }
        out.sort_by_key(|p| p.feet_y);
        out
    }
}

fn update(a: &mut Actor, c: &Creature) {
    a.species = c.species.clone();
    // Zombies are drawn large, whatever they weigh: they are the stars.
    a.rank = if c.mood == Mood::Zombie {
        c.rank.max(2)
    } else {
        c.rank
    };
    a.mood = c.mood;
    a.shiny = c.shiny;
    a.label = c.label.clone();
    a.heads = c.heads;
    a.cpu = c.cpu_percent.clamp(0.0, 10_000.0).round() as u32;
}

fn walk(x16: &mut i32, facing_left: &mut bool, speed: i32, hw: i32, width: i32) {
    let dir = if *facing_left { -1 } else { 1 };
    *x16 += dir * speed;
    let (min, max) = (hw * 16, (width - hw).max(hw) * 16);
    if *x16 < min || *x16 > max {
        *x16 = (*x16).clamp(min, max);
        *facing_left = !*facing_left;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn creature(pid: u32, species: &str, mood: Mood, rank: usize) -> Creature {
        Creature {
            id: ProcId { pid, start_time: 1 },
            species: species.into(),
            label: SafeName::new(species),
            rank,
            mood,
            heads: 1,
            helpers: 0,
            rss_bytes: 0,
            cpu_percent: 20.0,
            own_user: true,
            members: vec![ProcId { pid, start_time: 1 }],
            orphan: false,
            me: false,
            coat: None,
            shiny: false,
        }
    }

    fn id(pid: u32) -> ProcId {
        ProcId { pid, start_time: 1 }
    }

    fn state(cs: Vec<Creature>) -> ZooState {
        ZooState {
            visible: cs,
            ..Default::default()
        }
    }

    fn with_events(cs: Vec<Creature>, events: Vec<ZooEvent>) -> ZooState {
        ZooState {
            visible: cs,
            events,
            ..Default::default()
        }
    }

    fn died(pid: u32, was_zombie: bool) -> ZooEvent {
        ZooEvent::Died {
            id: id(pid),
            species: "critter".into(),
            label: SafeName::new("x"),
            was_zombie,
            age_secs: 1,
        }
    }

    #[test]
    fn actors_keep_their_place_across_syncs() {
        let mut s = LiveScene::new(1, 160, (65, 88));
        s.sync(&state(vec![
            creature(5, "critter", Mood::Asleep, 0),
            creature(6, "kaiju", Mood::Asleep, 4),
        ]));
        let before = s.placements();
        for _ in 0..30 {
            s.step();
        }
        s.sync(&state(vec![
            creature(5, "critter", Mood::Asleep, 0),
            creature(6, "kaiju", Mood::Asleep, 4),
        ]));
        assert_eq!(
            before.iter().map(|p| p.x).collect::<Vec<_>>(),
            s.placements().iter().map(|p| p.x).collect::<Vec<_>>(),
            "sleepers do not move"
        );
        let kaiju = s
            .placements()
            .into_iter()
            .find(|p| p.species == "kaiju")
            .unwrap();
        assert_eq!(kaiju.feet_y, 65, "the biggest stands at the back");
    }

    #[test]
    fn reaper_comes_waits_collects_and_leaves() {
        let mut s = LiveScene::new(1, 160, (65, 88));
        s.sync(&state(vec![creature(9, "critter", Mood::Zombie, 0)]));
        assert!(s.placements().iter().any(|p| p.species == "reaper"));
        assert!(
            s.placements().iter().any(|p| p.species == "zombie"),
            "zombies are drawn as zombies"
        );
        // The zombie is reaped by the OS before the Reaper gets there.
        for _ in 0..20 {
            s.step();
        }
        s.sync(&with_events(vec![], vec![died(9, true)]));
        assert!(
            s.placements().iter().any(|p| p.species == "zombie"),
            "it waits for the Reaper"
        );
        let mut puffed = false;
        for _ in 0..400 {
            s.step();
            puffed |= s
                .placements()
                .iter()
                .any(|p| matches!(p.effect, Effect::Puff { .. }));
        }
        assert!(puffed, "collected in a puff of smoke");
        for _ in 0..600 {
            s.step();
        }
        assert!(s.placements().is_empty(), "zombie gone, reaper gone");
    }

    #[test]
    fn newborns_hatch_next_to_their_parent() {
        let mut s = LiveScene::new(2, 200, (65, 88));
        s.sync(&state(vec![creature(1, "robot", Mood::Asleep, 2)]));
        let parent_x = s.placements()[0].x;
        let baby = ZooEvent::Born {
            id: id(2),
            species: "critter".into(),
            label: SafeName::new("zsh"),
            parent: Some(id(1)),
            rss_bytes: 1,
        };
        s.sync(&with_events(
            vec![
                creature(1, "robot", Mood::Asleep, 2),
                creature(2, "critter", Mood::Asleep, 0),
            ],
            vec![baby],
        ));
        let b = s
            .placements()
            .into_iter()
            .find(|p| p.id == Some(id(2)))
            .unwrap();
        assert!(matches!(b.effect, Effect::Egg { age: 0 }) && !b.sprite);
        assert!((b.x - parent_x).abs() <= 16 + 8 + 2, "next to its parent");
        for _ in 0..EGG_TICKS {
            s.step();
        }
        let b = s
            .placements()
            .into_iter()
            .find(|p| p.id == Some(id(2)))
            .unwrap();
        assert!(
            matches!(b.effect, Effect::Sparkle { .. }) && b.sprite,
            "hatched"
        );
    }

    #[test]
    fn the_dead_say_goodbye_and_the_hidden_walk_off() {
        let mut s = LiveScene::new(4, 200, (65, 88));
        let both = || {
            vec![
                creature(1, "critter", Mood::Asleep, 0),
                creature(2, "critter", Mood::Asleep, 0),
            ]
        };
        s.sync(&state(both()));
        s.sync(&with_events(vec![], vec![died(1, false)]));
        assert_eq!(s.placements().len(), 2, "both still on stage");
        for _ in 0..GOODBYE_TICKS {
            s.step();
        }
        let one = s
            .placements()
            .into_iter()
            .find(|p| p.id == Some(id(1)))
            .unwrap();
        assert!(matches!(one.effect, Effect::Puff { age: 0 }) && !one.sprite);
        let two = s
            .placements()
            .into_iter()
            .find(|p| p.id == Some(id(2)))
            .unwrap();
        assert_eq!(two.anim, "walk", "the hidden one walks off");
        for _ in 0..400 {
            s.step();
        }
        assert!(s.placements().is_empty());
    }

    #[test]
    fn kaiju_quake_scatters_the_small() {
        let mut s = LiveScene::new(5, 240, (65, 88));
        s.sync(&state(vec![
            creature(1, "kaiju", Mood::Asleep, 4),
            creature(2, "critter", Mood::Asleep, 0),
        ]));
        let woke = ZooEvent::Woke {
            id: id(1),
            species: "kaiju".into(),
            label: SafeName::new("ollama"),
            rss_bytes: 1,
        };
        s.sync(&with_events(
            vec![
                creature(1, "kaiju", Mood::Awake, 4),
                creature(2, "critter", Mood::Asleep, 0),
            ],
            vec![woke],
        ));
        s.step();
        assert_ne!(s.shake(), (0, 0), "the ground shakes");
        let critter = s
            .placements()
            .into_iter()
            .find(|p| p.id == Some(id(2)))
            .unwrap();
        assert_eq!(critter.anim, "walk", "even sleepers run");
        for _ in 0..SHAKE_TICKS {
            s.step();
        }
        assert_eq!(s.shake(), (0, 0));
    }

    #[test]
    fn walkers_do_not_pile_up() {
        let mut s = LiveScene::new(6, 160, (70, 72));
        s.sync(&state(vec![
            creature(1, "hydra", Mood::Awake, 3),
            creature(2, "hydra", Mood::Awake, 3),
        ]));
        let mut worst = i32::MAX;
        for _ in 0..2000 {
            s.step();
            let ps = s.placements();
            worst = worst.min((ps[0].x - ps[1].x).abs());
        }
        assert!(worst >= 52 - 8, "closest approach {worst} px");
    }

    #[test]
    fn newcomers_do_not_pile_up() {
        let mut s = LiveScene::new(3, 200, (65, 88));
        s.sync(&state(vec![
            creature(1, "hydra", Mood::Asleep, 3),
            creature(2, "hydra", Mood::Asleep, 3),
            creature(3, "kaiju", Mood::Asleep, 4),
        ]));
        let mut spans: Vec<(i32, i32)> = s
            .actors
            .iter()
            .map(|a| {
                (
                    a.x16 / 16 - half_width(a.rank),
                    a.x16 / 16 + half_width(a.rank),
                )
            })
            .collect();
        spans.sort();
        for w in spans.windows(2) {
            assert!(w[0].1 <= w[1].0 + 8, "overlap: {spans:?}");
        }
    }

    #[test]
    fn deterministic() {
        let run = || {
            let mut s = LiveScene::new(7, 120, (50, 70));
            s.sync(&state(vec![
                creature(1, "robot", Mood::Awake, 2),
                creature(2, "critter", Mood::Awake, 0),
            ]));
            for _ in 0..300 {
                s.step();
            }
            s.placements()
        };
        assert_eq!(run(), run());
    }

    /// `--share` hides names but critters keep their colours.
    #[test]
    fn hidden_names_keep_their_coats() {
        let seed = 77;
        let mut named = creature(5, "critter", Mood::Asleep, 0);
        named.label = SafeName::new("my-secret-tool");
        let mut hidden = named.clone();
        hidden.label = SafeName::new("Critter");
        hidden.coat = Some(name_hash(seed, "my-secret-tool"));
        let variant = |c: Creature| {
            let mut s = LiveScene::new(seed, 160, (40, 80));
            s.sync(&state(vec![c]));
            s.placements()[0].variant
        };
        assert_eq!(variant(named), variant(hidden));
    }
}
