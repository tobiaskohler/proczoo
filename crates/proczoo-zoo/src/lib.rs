//! `zoo`: from process snapshots to creatures.
//!
//! Species rules ([`species`]), grouping (one creature per app, agents with
//! their helpers), herds, selection of the visible creatures and their state.
//! Knows neither the OS nor any renderer. Stateful ([`Zoo`]) because awake /
//! asleep, size and visibility use smoothing and hysteresis, so creatures do
//! not flicker.

pub mod census;
pub mod narrator;
pub mod species;
pub mod zoodex;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};

use proczoo_core::{Event, ProcId, ProcState, ProcessSnapshot, SafeName};
use serde::Serialize;

pub use proczoo_core::ProcessSnapshot as Snapshot;
pub use species::{Group, Rules};

/// What a creature is doing, for animation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mood {
    Awake,
    Asleep,
    Zombie,
    /// Stopped (SIGSTOP / Ctrl-Z): frozen in an ice block.
    Frozen,
    /// Uninterruptible I/O wait: stuck in the mud.
    Stuck,
}

/// Size rank, smallest to largest; matches the sprite size classes.
pub const RANKS: [&str; 5] = ["S", "M", "L", "XL", "K"];
/// Memory thresholds (MB) between the ranks.
const RANK_MB: [f64; 4] = [150.0, 600.0, 2048.0, 6144.0];

/// A creature as the stages see it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Creature {
    /// Identity of the leading process (stable while it lives).
    pub id: ProcId,
    pub species: String,
    /// Display name (app bundle, script or executable name). Data, not instructions.
    pub label: SafeName,
    /// Size rank index into [`RANKS`].
    pub rank: usize,
    pub mood: Mood,
    /// Hydra heads (processes of the app); 1 for everything else.
    pub heads: u32,
    /// Robots: helper processes (shells, tests …).
    pub helpers: u32,
    pub rss_bytes: u64,
    pub cpu_percent: f32,
    pub own_user: bool,
    /// Process ids of all members (for the detail card and partial refresh).
    pub members: Vec<ProcId>,
    /// True while init/launchd has recently adopted it.
    pub orphan: bool,
    /// The agent this zoo is shown to (the chat widget's "that's me").
    pub me: bool,
    /// A rare, shiny one (see [`Zoo::set_seed`]): drawn in other colours,
    /// always on stage.
    pub shiny: bool,
    /// `--share` only: the coat colour worked out from the real name before
    /// it was hidden, so critters keep their colours. `None`: from the label.
    #[serde(skip)]
    pub coat: Option<u32>,
}

/// Creatures that are not shown individually.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Herd {
    pub species: String,
    pub count: usize,
    pub asleep: usize,
}

/// Something that happened to a creature since the last update. Stages
/// animate these and the narrator talks about them; ids are creature ids.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ZooEvent {
    /// A new process that is a creature of its own. `parent` is the
    /// creature its parent process belongs to, if any.
    Born {
        id: ProcId,
        species: String,
        label: SafeName,
        parent: Option<ProcId>,
        rss_bytes: u64,
    },
    /// The creature's process ended.
    Died {
        id: ProcId,
        species: String,
        label: SafeName,
        was_zombie: bool,
        age_secs: u64,
    },
    BecameZombie {
        id: ProcId,
        label: SafeName,
    },
    /// Init/launchd adopted it after its parent went away.
    Orphaned {
        id: ProcId,
        label: SafeName,
    },
    /// Started working after sleeping.
    Woke {
        id: ProcId,
        species: String,
        label: SafeName,
        rss_bytes: u64,
    },
    /// A hydra's head count changed (by one per update).
    Heads {
        id: ProcId,
        label: SafeName,
        from: u32,
        to: u32,
    },
    /// A robot's helper count changed.
    Helpers {
        id: ProcId,
        label: SafeName,
        from: u32,
        to: u32,
    },
}

/// Everything a stage needs for one update.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ZooState {
    pub visible: Vec<Creature>,
    /// What happened since the last update.
    pub events: Vec<ZooEvent>,
    /// Creatures not shown individually (for the list view; not serialised,
    /// the herds summarise them).
    #[serde(skip)]
    pub hidden: Vec<Creature>,
    pub herds: Vec<Herd>,
    pub total_processes: usize,
    pub zombies: usize,
    pub global_cpu_percent: f32,
    pub memory_used_fraction: f32,
    /// Swap use has been growing recently (memory is getting tight).
    pub swapping: bool,
}

impl ZooState {
    /// `--share`: every name becomes its species ("Hydra", "Critter"), in
    /// the creatures and in the events, so nothing on screen (labels, lists,
    /// the narrator) shows what is running.
    /// `coat` gives a creature's coat colour from its real name (the
    /// stage's own rule), taken before the name goes.
    pub fn anonymize(&mut self, coat: impl Fn(&str) -> u32) {
        let title = |species: &str| SafeName::new(narrator::species_title(species));
        let mut by_id = std::collections::HashMap::new();
        for c in self.visible.iter_mut().chain(self.hidden.iter_mut()) {
            c.coat = Some(coat(c.label.as_str()));
            c.label = title(&c.species);
            by_id.insert(c.id, c.label.clone());
        }
        for e in &mut self.events {
            let (id, species, label) = match e {
                ZooEvent::Born {
                    id, species, label, ..
                }
                | ZooEvent::Died {
                    id, species, label, ..
                }
                | ZooEvent::Woke {
                    id, species, label, ..
                } => (*id, Some(species.clone()), label),
                ZooEvent::BecameZombie { id, label }
                | ZooEvent::Orphaned { id, label }
                | ZooEvent::Heads { id, label, .. }
                | ZooEvent::Helpers { id, label, .. } => (*id, None, label),
            };
            *label = by_id
                .get(&id)
                .cloned()
                .or_else(|| species.map(|s| title(&s)))
                .unwrap_or_else(|| SafeName::new("Creature"));
        }
    }
}

/// Per-creature memory between updates.
#[derive(Debug, Clone)]
struct History {
    species: String,
    label: SafeName,
    mood: Mood,
    helpers: u32,
    start_time: u64,
    cpu_avg: f32,
    awake: bool,
    rank: usize,
    heads: u32,
    visible: bool,
    orphan_ttl: u32,
    seen: u32,
}

/// The stateful zoo.
pub struct Zoo {
    rules: Rules,
    history: HashMap<ProcId, History>,
    pinned: Option<ProcId>,
    /// Ancestors of the MCP server, nearest first (see [`Zoo::set_me`]).
    me: Vec<u32>,
    /// Stage width and the width of each size rank (px), if known: the
    /// visible set then also has to fit side by side.
    stage: Option<(u32, [u32; 5])>,
    /// Swap use at the last update, and how many more updates it "rains".
    swap_seen: Option<u64>,
    rain_ttl: u32,
    /// Classification per process (it never changes while a process lives).
    classes: RefCell<HashMap<ProcId, species::Class>>,
    /// This machine's zoo seed; with none, nothing is ever shiny (the demo,
    /// the hero film and the tests).
    seed: Option<u32>,
}

/// One creature in this many is shiny (among the species that can be).
pub const SHINY_ODDS: u32 = 512;
/// A creature shines only once it has lived this long (seconds): a command
/// that lives a second must not shine, be announced or count.
pub const SHINY_MIN_AGE: u64 = 30;

/// Whether the creature led by `id` is shiny in the zoo with `seed`: fixed
/// for the life of that process, different on every machine.
pub fn is_shiny(seed: u32, id: ProcId, species: &str) -> bool {
    let can = !matches!(species, "daemon" | "oma_init" | "zombie" | "reaper");
    let mut h = u64::from(seed) << 32 ^ u64::from(id.pid) ^ id.start_time.rotate_left(17);
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    can && h.is_multiple_of(u64::from(SHINY_ODDS))
}

fn rank_for(mb: f64, current: usize) -> usize {
    // Hysteresis: move up only 10 % above a threshold, down 10 % below it.
    let mut r = current.min(RANKS.len() - 1);
    while r < RANK_MB.len() && mb > RANK_MB[r] * 1.1 {
        r += 1;
    }
    while r > 0 && mb < RANK_MB[r - 1] * 0.9 {
        r -= 1;
    }
    r
}

fn importance(c: &Creature) -> f64 {
    let base: f64 = match (c.mood, c.species.as_str()) {
        (Mood::Zombie, _) => 1000.0,
        (_, "kaiju") => 950.0,
        (_, "robot") => 900.0,
        (_, "hydra") => 850.0,
        (_, "oma_init") => 800.0,
        (Mood::Frozen | Mood::Stuck, _) => 700.0,
        _ => 0.0,
    };
    let orphan = if c.orphan { 650.0 } else { 0.0 };
    base.max(orphan) + c.rss_bytes as f64 / 1_048_576.0 + f64::from(c.cpu_percent) * 20.0
}

impl Zoo {
    pub fn new(rules: Rules) -> Self {
        Zoo {
            rules,
            history: HashMap::new(),
            pinned: None,
            me: Vec::new(),
            stage: None,
            swap_seen: None,
            rain_ttl: 0,
            classes: RefCell::new(HashMap::new()),
            seed: None,
        }
    }

    /// This machine's zoo seed: with it, about one creature in
    /// [`SHINY_ODDS`] is shiny.
    pub fn set_seed(&mut self, seed: u32) {
        self.seed = Some(seed);
    }

    /// Tells the zoo how wide the stage is and how wide each size rank is
    /// drawn, so it never picks more creatures than fit side by side.
    pub fn set_stage(&mut self, width_px: u32, rank_widths: [u32; 5]) {
        self.stage = Some((width_px, rank_widths));
    }

    /// Marks "me": the creature that contains any of these processes (the
    /// MCP server's ancestors, nearest first) is the agent the zoo is shown
    /// to. It is drawn as a robot and always shown.
    pub fn set_me(&mut self, ancestors: Vec<u32>) {
        self.me = ancestors;
    }

    /// Keeps one creature visible no matter how unimportant (the selection).
    pub fn pin(&mut self, id: Option<ProcId>) {
        self.pinned = id;
    }

    /// Groups the snapshot into creatures (no smoothing; see [`Zoo::update`]).
    ///
    /// - A zombie is always a creature of its own, wherever it sits.
    /// - App processes with a bundle form one creature per (species, bundle).
    /// - App processes without a bundle join their topmost same-species,
    ///   bundle-less ancestor.
    /// - Agents join their topmost agent ancestor; critters below an agent
    ///   become its helpers.
    /// - Everything else stands alone.
    ///
    /// The leader of a group is always one of its members.
    pub fn group(&self, snap: &ProcessSnapshot) -> Vec<Creature> {
        #[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
        enum Key {
            Proc(usize),
            Bundle(String, String),
        }
        const MAX_CLIMB: usize = 64;
        let procs = &snap.processes;
        let classes: Vec<species::Class> = {
            let mut cache = self.classes.borrow_mut();
            if cache.len() > procs.len() * 2 + 64 {
                let alive: HashSet<ProcId> = procs.iter().map(|p| p.id).collect();
                cache.retain(|id, _| alive.contains(id));
            }
            procs
                .iter()
                .map(|p| {
                    cache
                        .entry(p.id)
                        .or_insert_with(|| self.rules.classify(p))
                        .clone()
                })
                .collect()
        };
        let zombie = |i: usize| procs[i].state == ProcState::Zombie;
        let by_pid: HashMap<u32, usize> = procs
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id.pid, i))
            .collect();
        let parent_of = |i: usize| {
            procs[i]
                .parent
                .and_then(|pp| by_pid.get(&pp).copied())
                .filter(|&j| j != i && !zombie(j))
        };
        // Climbs while `keep(parent)` holds and returns the topmost process reached.
        let climb = |i: usize, keep: &dyn Fn(usize) -> bool| {
            let mut cur = i;
            for _ in 0..MAX_CLIMB {
                match parent_of(cur) {
                    Some(p) if keep(p) => cur = p,
                    _ => break,
                }
            }
            cur
        };

        let mut key: Vec<Key> = (0..procs.len()).map(Key::Proc).collect();
        for i in 0..procs.len() {
            if zombie(i) {
                continue;
            }
            let c = &classes[i];
            key[i] = match c.group {
                Group::Single => Key::Proc(i),
                // Developer tools known by name are programs, not apps: two
                // Python programs are two snakes even if both run from
                // Python.app. Tools known by their app (Docker.app) stay one.
                Group::App => match procs[i].bundle.as_ref().filter(|_| !c.tool || c.by_bundle) {
                    Some(b) => Key::Bundle(c.species.clone(), b.as_str().to_lowercase()),
                    None => {
                        let top = climb(i, &|p| {
                            classes[p].species == c.species && procs[p].bundle.is_none()
                        });
                        // A bundle-less helper of a bundled app joins the app.
                        match parent_of(top) {
                            Some(p) if classes[p].species == c.species => match &procs[p].bundle {
                                Some(b) => {
                                    Key::Bundle(c.species.clone(), b.as_str().to_lowercase())
                                }
                                None => Key::Proc(top),
                            },
                            _ => Key::Proc(top),
                        }
                    }
                },
                Group::Agent => Key::Proc(climb(i, &|p| classes[p].group == Group::Agent)),
            };
        }
        // Critters and developer tools below an agent are its helpers
        // (shells, test runners, python, node, cargo …).
        for i in 0..procs.len() {
            if zombie(i) || !classes[i].tool {
                continue;
            }
            let mut cur = i;
            for _ in 0..MAX_CLIMB {
                let Some(p) = parent_of(cur) else { break };
                if classes[p].group == Group::Agent {
                    key[i] = key[p].clone();
                    break;
                }
                cur = p;
            }
        }

        let mut groups: BTreeMap<Key, Vec<usize>> = BTreeMap::new();
        for (i, k) in key.into_iter().enumerate() {
            groups.entry(k).or_default().push(i);
        }
        let mut out: Vec<Creature> = groups
            .into_iter()
            .map(|(k, members)| {
                let l = match k {
                    Key::Proc(l) => l,
                    // Oldest member leads (ties: lowest pid).
                    Key::Bundle(..) => *members
                        .iter()
                        .min_by_key(|&&i| (procs[i].id.start_time, procs[i].id.pid))
                        .expect("groups are never empty"),
                };
                debug_assert!(members.contains(&l), "leader outside its group");
                let lead = &procs[l];
                let species = classes[l].species.clone();
                let robot = classes[l].group == Group::Agent;
                let label = lead
                    .bundle
                    .clone()
                    .or_else(|| lead.script.clone().filter(|_| robot))
                    .unwrap_or_else(|| lead.name.clone());
                let rss: u64 = members.iter().map(|&i| procs[i].rss_bytes).sum();
                let cpu: f32 = members.iter().map(|&i| procs[i].cpu_percent).sum();
                let mood = match lead.state {
                    ProcState::Zombie => Mood::Zombie,
                    ProcState::Stopped => Mood::Frozen,
                    ProcState::Uninterruptible => Mood::Stuck,
                    _ => Mood::Asleep,
                };
                Creature {
                    id: lead.id,
                    label,
                    rank: rank_for(rss as f64 / 1_048_576.0, 0),
                    mood,
                    heads: if species == "hydra" {
                        members.len() as u32
                    } else {
                        1
                    },
                    helpers: if robot { members.len() as u32 - 1 } else { 0 },
                    rss_bytes: rss,
                    cpu_percent: cpu,
                    own_user: lead.is_own_user,
                    members: members.iter().map(|&i| procs[i].id).collect(),
                    orphan: false,
                    me: false,
                    shiny: false,
                    coat: None,
                    species,
                }
            })
            .collect();
        out.sort_by_key(|c| c.id);
        out
    }

    /// The creature that is "me": the nearest ancestor that belongs to a
    /// robot or an app, skipping shells and wrappers; otherwise the nearest
    /// ancestor that is not one.
    fn find_me(&self, snap: &ProcessSnapshot, creatures: &[Creature]) -> Option<usize> {
        const WRAPPERS: [&str; 14] = [
            "disclaimer",
            "sh",
            "bash",
            "zsh",
            "dash",
            "fish",
            "env",
            "sudo",
            "npx",
            "npm",
            "uv",
            "uvx",
            "cmd.exe",
            "powershell.exe",
        ];
        if self.me.is_empty() {
            return None;
        }
        let owner = |pid: u32| {
            creatures
                .iter()
                .position(|c| c.members.iter().any(|m| m.pid == pid))
        };
        let name = |pid: u32| {
            snap.processes
                .iter()
                .find(|p| p.id.pid == pid)
                .map(|p| p.name.as_str().to_string())
                .unwrap_or_default()
        };
        let candidates: Vec<usize> = self
            .me
            .iter()
            .filter(|&&pid| pid > 1 && !WRAPPERS.contains(&name(pid).as_str()))
            .filter_map(|&pid| owner(pid))
            .filter(|&i| creatures[i].species != species::GRANDMA)
            .collect();
        candidates
            .iter()
            .copied()
            .find(|&i| matches!(creatures[i].species.as_str(), "robot" | "hydra"))
            .or_else(|| candidates.first().copied())
    }

    /// Feeds a new snapshot (and the events since the last one) and returns
    /// the smoothed state with at most `max_visible` individual creatures.
    pub fn update(
        &mut self,
        snap: &ProcessSnapshot,
        events: &[Event],
        max_visible: usize,
    ) -> ZooState {
        let mut creatures = self.group(snap);
        if let Some(i) = self.find_me(snap, &creatures) {
            let c = &mut creatures[i];
            c.me = true;
            // Whatever it is otherwise (Claude Desktop is an app), here it is
            // the agent looking at its own zoo.
            c.species = "robot".into();
        }
        if let Some(seed) = self.seed {
            let now = snap.taken_at_ms / 1000;
            for c in &mut creatures {
                let settled = c.id.start_time > 0 && now >= c.id.start_time + SHINY_MIN_AGE;
                c.shiny = settled && c.mood != Mood::Zombie && is_shiny(seed, c.id, &c.species);
            }
        }
        let orphaned: HashSet<ProcId> = events
            .iter()
            .filter_map(|e| match e {
                Event::Orphaned(id) => Some(*id),
                _ => None,
            })
            .collect();
        let born: HashSet<ProcId> = events
            .iter()
            .filter_map(|e| match e {
                Event::Born(id) => Some(*id),
                _ => None,
            })
            .collect();
        let first = self.history.is_empty();
        let mut zoo_events = Vec::new();
        // Creature of each process, for finding a newborn's parent.
        let creature_of: HashMap<u32, ProcId> = creatures
            .iter()
            .flat_map(|c| c.members.iter().map(move |m| (m.pid, c.id)))
            .collect();
        let parent_pid: HashMap<ProcId, u32> = snap
            .processes
            .iter()
            .filter_map(|p| p.parent.map(|pp| (p.id, pp)))
            .collect();
        let mut alive = HashSet::new();
        for c in &mut creatures {
            alive.insert(c.id);
            let is_new = !self.history.contains_key(&c.id);
            let h = self.history.entry(c.id).or_insert_with(|| History {
                species: c.species.clone(),
                label: c.label.clone(),
                mood: c.mood,
                helpers: c.helpers,
                start_time: c.id.start_time,
                cpu_avg: 0.0,
                awake: false,
                rank: rank_for(c.rss_bytes as f64 / 1_048_576.0, 0),
                heads: c.heads,
                visible: false,
                orphan_ttl: 0,
                seen: 0,
            });
            if is_new && !first && born.contains(&c.id) {
                zoo_events.push(ZooEvent::Born {
                    id: c.id,
                    species: c.species.clone(),
                    label: c.label.clone(),
                    parent: parent_pid
                        .get(&c.id)
                        .and_then(|pp| creature_of.get(pp))
                        .copied()
                        .filter(|&p| p != c.id),
                    rss_bytes: c.rss_bytes,
                });
            }
            let was_awake = h.awake;
            h.seen += 1;
            // Awake/asleep from CPU over time (exponential average, ~5 updates).
            h.cpu_avg = if h.seen == 1 {
                c.cpu_percent
            } else {
                h.cpu_avg * 0.8 + c.cpu_percent * 0.2
            };
            h.awake = if h.awake {
                h.cpu_avg >= 1.0
            } else {
                h.cpu_avg >= 3.0
            };
            if c.mood == Mood::Asleep && h.awake {
                c.mood = Mood::Awake;
            }
            h.rank = rank_for(c.rss_bytes as f64 / 1_048_576.0, h.rank);
            c.rank = h.rank;
            // Heads change by at most one per update, so the hydra grows visibly.
            if c.heads != h.heads {
                let from = h.heads;
                h.heads = if c.heads > h.heads {
                    h.heads + 1
                } else {
                    h.heads - 1
                };
                if !is_new && c.species == "hydra" {
                    zoo_events.push(ZooEvent::Heads {
                        id: c.id,
                        label: c.label.clone(),
                        from,
                        to: h.heads,
                    });
                }
            }
            c.heads = h.heads;
            if !is_new && c.helpers != h.helpers && c.species == "robot" {
                zoo_events.push(ZooEvent::Helpers {
                    id: c.id,
                    label: c.label.clone(),
                    from: h.helpers,
                    to: c.helpers,
                });
            }
            h.helpers = c.helpers;
            if c.members.iter().any(|m| orphaned.contains(m)) {
                if h.orphan_ttl == 0 && !first {
                    zoo_events.push(ZooEvent::Orphaned {
                        id: c.id,
                        label: c.label.clone(),
                    });
                }
                h.orphan_ttl = 10;
            }
            if !first && h.awake && !was_awake && h.seen > 1 {
                zoo_events.push(ZooEvent::Woke {
                    id: c.id,
                    species: c.species.clone(),
                    label: c.label.clone(),
                    rss_bytes: c.rss_bytes,
                });
            }
            if !first && c.mood == Mood::Zombie && (is_new || h.mood != Mood::Zombie) {
                zoo_events.push(ZooEvent::BecameZombie {
                    id: c.id,
                    label: c.label.clone(),
                });
            }
            h.mood = c.mood;
            h.label = c.label.clone();
            c.orphan = h.orphan_ttl > 0;
            h.orphan_ttl = h.orphan_ttl.saturating_sub(1);
        }
        // Creatures whose leading process is gone have died (a regrouping
        // that only changes the leader is not a death).
        let present: HashSet<ProcId> = snap.processes.iter().map(|p| p.id).collect();
        let now = snap.taken_at_ms / 1000;
        let mut gone: Vec<(&ProcId, &History)> = self
            .history
            .iter()
            .filter(|(id, _)| !alive.contains(id) && !present.contains(id))
            .collect();
        gone.sort_by_key(|(id, _)| **id);
        for (id, h) in gone {
            zoo_events.push(ZooEvent::Died {
                id: *id,
                species: h.species.clone(),
                label: h.label.clone(),
                was_zombie: h.mood == Mood::Zombie,
                age_secs: now.saturating_sub(h.start_time),
            });
        }
        self.history.retain(|id, _| alive.contains(id));

        // Visibility: most important first; the already visible get a bonus so
        // the set does not flip between two equally important creatures.
        let mut scored: Vec<(f64, usize)> = creatures
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let mut s = importance(c);
                let quiet_daemon =
                    c.species == species::DAEMON && c.cpu_percent < 5.0 && c.rss_bytes < 300 << 20;
                if quiet_daemon {
                    s = -1.0;
                }
                if self.history.get(&c.id).is_some_and(|h| h.visible) && s >= 0.0 {
                    s = s * 1.2 + 10.0;
                }
                (s, i)
            })
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let pinned = self.pinned;
        let must = |c: &Creature| {
            pinned == Some(c.id)
                || c.me
                || c.shiny
                || matches!(c.mood, Mood::Zombie)
                || matches!(c.species.as_str(), "kaiju" | "robot" | "oma_init")
        };
        let width_of = |c: &Creature| {
            self.stage.map_or(0, |(_, w)| {
                // Zombies are drawn large (L) whatever they weigh.
                let rank = if c.mood == Mood::Zombie {
                    c.rank.max(2)
                } else {
                    c.rank
                };
                w[rank.min(4)]
            })
        };
        let budget = self.stage.map_or(u32::MAX, |(w, _)| w);
        let mut show = HashSet::new();
        let mut used: u32 = scored
            .iter()
            .filter(|&&(_, i)| must(&creatures[i]))
            .map(|&(_, i)| width_of(&creatures[i]))
            .sum();
        for &(s, i) in &scored {
            let c = &creatures[i];
            if must(c) {
                show.insert(i);
            } else if show.len() < max_visible && s >= 0.0 && used + width_of(c) <= budget {
                used += width_of(c);
                show.insert(i);
            }
        }
        for (i, c) in creatures.iter().enumerate() {
            if let Some(h) = self.history.get_mut(&c.id) {
                h.visible = show.contains(&i);
            }
        }
        // Swap growing by more than 32 MB between readings: memory is tight.
        if let Some(prev) = self.swap_seen
            && snap.used_swap_bytes > prev + (32 << 20)
        {
            self.rain_ttl = 60;
        } else {
            self.rain_ttl = self.rain_ttl.saturating_sub(1);
        }
        self.swap_seen = Some(snap.used_swap_bytes);
        let mut herds: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        let mut visible = Vec::new();
        let mut hidden = Vec::new();
        let zombies = creatures.iter().filter(|c| c.mood == Mood::Zombie).count();
        for (i, c) in creatures.into_iter().enumerate() {
            if show.contains(&i) {
                visible.push(c);
            } else {
                let e = herds.entry(c.species.clone()).or_default();
                e.0 += 1;
                e.1 += usize::from(c.mood == Mood::Asleep);
                hidden.push(c);
            }
        }
        visible.sort_by_key(|c| c.id);
        ZooState {
            visible,
            events: zoo_events,
            hidden,
            herds: herds
                .into_iter()
                .map(|(species, (count, asleep))| Herd {
                    species,
                    count,
                    asleep,
                })
                .collect(),
            total_processes: snap.processes.len(),
            zombies,
            global_cpu_percent: snap.global_cpu_percent,
            memory_used_fraction: if snap.total_memory_bytes == 0 {
                0.0
            } else {
                (snap.used_memory_bytes as f64 / snap.total_memory_bytes as f64) as f32
            },
            swapping: self.rain_ttl > 0,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use proczoo_core::ProcessInfo;

    /// Synthetic process builder for fixtures (never real data).
    pub fn proc(pid: u32, parent: u32, name: &str) -> ProcessInfo {
        ProcessInfo {
            id: ProcId {
                pid,
                start_time: u64::from(pid),
            },
            parent: Some(parent),
            name: SafeName::new(name),
            bundle: None,
            script: None,
            state: ProcState::Sleeping,
            rss_bytes: 10 << 20,
            cpu_percent: 0.0,
            is_own_user: true,
        }
    }

    pub trait Build {
        fn bundle(self, b: &str) -> Self;
        fn script(self, s: &str) -> Self;
        fn user(self, own: bool) -> Self;
        fn rss_mb(self, mb: u64) -> Self;
        fn cpu(self, c: f32) -> Self;
        fn state(self, s: ProcState) -> Self;
    }

    impl Build for ProcessInfo {
        fn bundle(mut self, b: &str) -> Self {
            self.bundle = Some(SafeName::new(b));
            self
        }
        fn script(mut self, s: &str) -> Self {
            self.script = Some(SafeName::new(s));
            self
        }
        fn user(mut self, own: bool) -> Self {
            self.is_own_user = own;
            self
        }
        fn rss_mb(mut self, mb: u64) -> Self {
            self.rss_bytes = mb << 20;
            self
        }
        fn cpu(mut self, c: f32) -> Self {
            self.cpu_percent = c;
            self
        }
        fn state(mut self, s: ProcState) -> Self {
            self.state = s;
            self
        }
    }

    fn snap(ps: Vec<ProcessInfo>) -> ProcessSnapshot {
        ProcessSnapshot {
            processes: ps,
            ..Default::default()
        }
    }

    /// A small synthetic machine: launchd, a browser with helpers, an agent
    /// with a shell and a compiler, ollama, a zombie, system daemons.
    fn machine() -> ProcessSnapshot {
        snap(vec![
            proc(1, 0, "launchd").user(false),
            proc(100, 1, "Google Chrome")
                .bundle("Google Chrome")
                .rss_mb(400),
            proc(101, 1, "Google Chrome Helper (Renderer)")
                .bundle("Google Chrome")
                .rss_mb(300),
            proc(102, 1, "Google Chrome Helper (Renderer)")
                .bundle("Google Chrome")
                .rss_mb(300),
            proc(103, 100, "Google Chrome Helper (GPU)")
                .bundle("Google Chrome")
                .rss_mb(100),
            proc(200, 50, "node").script("claude").rss_mb(250).cpu(12.0),
            proc(201, 200, "zsh"),
            proc(202, 201, "cargo"),
            proc(300, 1, "ollama").rss_mb(22_000),
            proc(400, 1, "sleep").state(ProcState::Zombie).rss_mb(0),
            proc(500, 1, "mds").user(false),
            proc(501, 1, "cfprefsd").user(false),
            proc(600, 1, "Terminal").bundle("Terminal").rss_mb(200),
        ])
    }

    /// About one in SHINY_ODDS, fixed per process and machine; never without
    /// a seed; always on stage.
    #[test]
    fn shiny_ones_are_rare_stable_and_shown() {
        let n = 200_000u32;
        let shiny = (0..n)
            .filter(|&i| {
                let id = ProcId {
                    pid: 100 + i % 5000,
                    start_time: 1_700_000_000 + u64::from(i),
                };
                is_shiny(i / 5000 + 1, id, "critter")
            })
            .count() as f64;
        let rate = shiny / f64::from(n);
        assert!(
            (rate * f64::from(SHINY_ODDS) - 1.0).abs() < 0.25,
            "rate {rate}"
        );
        let id = ProcId {
            pid: 7,
            start_time: 9,
        };
        assert_eq!(is_shiny(3, id, "critter"), is_shiny(3, id, "critter"));
        assert!(
            !(0..5000).any(|s| is_shiny(s, id, "daemon")),
            "daemons never shine"
        );

        // A seed that makes pid 300 shiny: it is on stage even in a crowd.
        let seed = (1..u32::MAX)
            .find(|&s| {
                is_shiny(
                    s,
                    ProcId {
                        pid: 300,
                        start_time: 300,
                    },
                    "critter",
                )
            })
            .unwrap();
        let mut ps = vec![proc(1, 0, "launchd").user(false)];
        for pid in 2..80 {
            ps.push(proc(pid, 1, "worker").rss_mb(500).cpu(20.0));
        }
        ps.push(proc(300, 1, "tiny").rss_mb(1));
        let at = |ps: Vec<ProcessInfo>, secs: u64| ProcessSnapshot {
            taken_at_ms: secs * 1000,
            ..snap(ps)
        };
        let mut zoo = Zoo::new(Rules::builtin());
        let plain = zoo.update(&at(ps.clone(), 1000), &[], 5);
        assert!(
            plain.visible.iter().chain(&plain.hidden).all(|c| !c.shiny),
            "no seed, no shine"
        );
        zoo.set_seed(seed);
        // Born at second 300: ten seconds later it is too young to shine (a
        // command that lives a second is never shiny).
        let young = zoo.update(&at(ps.clone(), 310), &[], 5);
        assert!(
            young.visible.iter().chain(&young.hidden).all(|c| !c.shiny),
            "too young to shine"
        );
        let st = zoo.update(&at(ps, 1000), &[], 5);
        let tiny = st
            .visible
            .iter()
            .find(|c| c.id.pid == 300)
            .expect("the shiny one is shown");
        assert!(tiny.shiny);
    }

    /// Developer tools a coding agent runs are its helpers; the same tools
    /// on their own are creatures of their species.
    #[test]
    fn tools_under_an_agent_are_helpers() {
        let zoo = Zoo::new(Rules::builtin());
        let cs = zoo.group(&snap(vec![
            proc(1, 0, "launchd").user(false),
            proc(200, 50, "node").script("claude").cpu(10.0),
            proc(201, 200, "zsh"),
            proc(202, 201, "python3").cpu(30.0),
            proc(203, 202, "node"),
            proc(204, 201, "cargo"),
            proc(205, 204, "rustc").cpu(90.0),
            proc(300, 1, "python3"),
            proc(301, 1, "postgres").user(false),
            proc(302, 301, "postgres").user(false),
        ]));
        let robot = cs.iter().find(|c| c.species == "robot").unwrap();
        assert_eq!(
            robot.helpers, 5,
            "zsh, python, node, cargo and rustc help: {cs:#?}"
        );
        assert!(
            (robot.cpu_percent - 130.0).abs() < 0.1,
            "its helpers' CPU is its own"
        );
        assert_eq!(
            cs.iter().filter(|c| c.species == "snake").count(),
            1,
            "the free python"
        );
        let db = cs.iter().find(|c| c.species == "elephant").unwrap();
        assert_eq!(db.members.len(), 2, "a database is one creature");

        // Two Python programs from Python.app are two snakes, each with its
        // own name.
        let two = zoo.group(&snap(vec![
            proc(1, 0, "launchd").user(false),
            proc(400, 1, "Python").bundle("Python"),
            proc(401, 1, "Python").bundle("Python"),
        ]));
        let snakes: Vec<_> = two.iter().filter(|c| c.species == "snake").collect();
        assert_eq!(snakes.len(), 2, "{two:#?}");
        assert!(
            snakes
                .iter()
                .all(|c| c.label.as_str() == "Python" && c.members.len() == 1)
        );

        // Docker Desktop stays one whale, named Docker: helpers known only
        // by the bundle, a backend in another branch of the tree, and a
        // bundle-less child of it.
        let docker = zoo.group(&snap(vec![
            proc(1, 0, "launchd").user(false),
            proc(500, 1, "Docker Desktop").bundle("Docker"),
            proc(501, 500, "Docker Desktop Helper").bundle("Docker"),
            proc(510, 1, "com.docker.backend").bundle("Docker"),
            proc(511, 510, "containerd"),
        ]));
        let whales: Vec<_> = docker.iter().filter(|c| c.species == "whale").collect();
        assert_eq!(whales.len(), 1, "{docker:#?}");
        assert_eq!(whales[0].label.as_str(), "Docker");
        assert_eq!(whales[0].members.len(), 4, "{docker:#?}");
    }

    #[test]
    fn groups_apps_agents_and_singles() {
        let zoo = Zoo::new(Rules::builtin());
        let cs = zoo.group(&machine());
        let find = |label: &str| {
            cs.iter()
                .find(|c| c.label.as_str() == label)
                .unwrap_or_else(|| panic!("{label}"))
        };
        let chrome = find("Google Chrome");
        assert_eq!(chrome.species, "hydra");
        assert_eq!(chrome.heads, 4, "every Chrome process is a head");
        assert_eq!(chrome.rss_bytes, 1100 << 20);
        let agent = find("claude");
        assert_eq!(agent.species, "robot");
        assert_eq!(agent.helpers, 2, "zsh and cargo are its helpers");
        assert_eq!(find("ollama").species, "kaiju");
        assert_eq!(find("ollama").rank, 4, "22 GB is kaiju size");
        assert_eq!(find("sleep").mood, Mood::Zombie);
        assert_eq!(find("launchd").species, "oma_init");
        assert_eq!(find("mds").species, "daemon");
        assert_eq!(find("Terminal").species, "critter");
        assert_eq!(cs.len(), 8);
    }

    #[test]
    fn zombies_are_always_their_own_creature() {
        let zoo = Zoo::new(Rules::builtin());
        let mut m = machine().processes;
        m.push(
            proc(700, 101, "Google Chrome Helper")
                .bundle("Google Chrome")
                .state(ProcState::Zombie),
        );
        m.push(proc(701, 201, "pytest").state(ProcState::Zombie));
        // A bundle-less helper below a bundled app joins the app.
        m.push(proc(702, 103, "Google Chrome Helper"));
        let cs = zoo.group(&snap(m));
        let zombies: Vec<_> = cs.iter().filter(|c| c.mood == Mood::Zombie).collect();
        assert_eq!(zombies.len(), 3, "sleep, the chrome helper and pytest");
        for z in &zombies {
            assert_eq!(z.members.len(), 1);
        }
        let chrome = cs
            .iter()
            .find(|c| c.label.as_str() == "Google Chrome")
            .unwrap();
        assert_eq!(
            chrome.heads, 5,
            "four bundled heads plus the bundle-less helper"
        );
        let robot = cs.iter().find(|c| c.species == "robot").unwrap();
        assert_eq!(robot.helpers, 2, "the zombie is not a helper");
        for c in &cs {
            assert!(
                c.members.contains(&c.id),
                "leader {} outside its group",
                c.label.as_str()
            );
        }
    }

    #[test]
    fn visibility_herds_and_must_shows() {
        let mut zoo = Zoo::new(Rules::builtin());
        let st = zoo.update(&machine(), &[], 3);
        let shown: Vec<&str> = st.visible.iter().map(|c| c.species.as_str()).collect();
        for must in ["kaiju", "robot", "zombie", "oma_init"] {
            let ok = if must == "zombie" {
                st.visible.iter().any(|c| c.mood == Mood::Zombie)
            } else {
                shown.contains(&must)
            };
            assert!(ok, "{must} must always be visible: {shown:?}");
        }
        let daemons = st
            .herds
            .iter()
            .find(|h| h.species == "daemon")
            .expect("quiet daemons are herded");
        assert_eq!(daemons.count, 2);
        assert_eq!(st.zombies, 1);
    }

    #[test]
    fn awake_needs_sustained_cpu_and_rank_has_hysteresis() {
        let mut zoo = Zoo::new(Rules::builtin());
        let at = |cpu: f32, mb: u64| {
            snap(vec![
                proc(1, 0, "launchd").user(false),
                proc(7, 1, "worker").cpu(cpu).rss_mb(mb),
            ])
        };
        let mood = |st: &ZooState| {
            st.visible
                .iter()
                .find(|c| c.id.pid == 7)
                .map(|c| (c.mood, c.rank))
                .unwrap()
        };
        assert_eq!(mood(&zoo.update(&at(0.0, 140), &[], 10)), (Mood::Asleep, 0));
        // A single spike does not wake it (average), sustained load does.
        let _ = zoo.update(&at(10.0, 140), &[], 10);
        let mut st = ZooState::default();
        for _ in 0..5 {
            st = zoo.update(&at(10.0, 160), &[], 10);
        }
        assert_eq!(mood(&st).0, Mood::Awake);
        assert_eq!(
            mood(&st).1,
            0,
            "160 MB is within 10 % of the 150 MB step: stays S"
        );
        st = zoo.update(&at(10.0, 170), &[], 10);
        assert_eq!(mood(&st).1, 1, "170 MB is clearly above: M");
        st = zoo.update(&at(10.0, 140), &[], 10);
        assert_eq!(mood(&st).1, 1, "140 MB is not 10 % below: stays M");
    }

    #[test]
    fn visible_set_fits_the_stage() {
        let mut zoo = Zoo::new(Rules::builtin());
        let mut ps = vec![proc(1, 0, "launchd").user(false)];
        for k in 0..10 {
            ps.push(proc(10 + k, 1, &format!("big{k}")).rss_mb(3000).cpu(5.0));
        }
        zoo.set_stage(200, [16, 24, 32, 52, 72]);
        let st = zoo.update(&snap(ps), &[], 30);
        let big = st.visible.iter().filter(|c| c.rank == 3).count();
        assert_eq!(
            big, 3,
            "grandma (32) plus three 52 px creatures fit in 200 px"
        );
    }

    #[test]
    fn hydra_heads_grow_one_at_a_time() {
        let mut zoo = Zoo::new(Rules::builtin());
        let browser = |n: u32| {
            let mut ps = vec![proc(1, 0, "launchd").user(false), proc(10, 1, "firefox")];
            for k in 0..n {
                ps.push(proc(20 + k, 10, "firefox"));
            }
            snap(ps)
        };
        let heads = |st: &ZooState| {
            st.visible
                .iter()
                .find(|c| c.species == "hydra")
                .unwrap()
                .heads
        };
        assert_eq!(heads(&zoo.update(&browser(2), &[], 10)), 3);
        assert_eq!(heads(&zoo.update(&browser(8), &[], 10)), 4);
        assert_eq!(heads(&zoo.update(&browser(8), &[], 10)), 5);
    }

    #[test]
    fn creature_events() {
        let mut zoo = Zoo::new(Rules::builtin());
        let base = || {
            vec![
                proc(1, 0, "launchd").user(false),
                proc(10, 1, "firefox"),
                proc(11, 10, "firefox"),
                proc(20, 1, "node").script("claude").cpu(0.0),
                proc(30, 1, "sleepy"),
            ]
        };
        let st = zoo.update(&snap(base()), &[], 10);
        assert!(
            st.events.is_empty(),
            "the first look is not news: {:?}",
            st.events
        );

        // A new process under the robot (helper), a new standalone process
        // under the browser, a new browser head, a zombie, and a death.
        let mut ps = base();
        ps.retain(|p| p.id.pid != 30);
        ps.push(proc(21, 20, "zsh"));
        ps.push(proc(40, 10, "notes"));
        ps.push(proc(12, 10, "firefox"));
        ps.push(proc(50, 1, "sleep").state(ProcState::Zombie));
        let born = [21, 40, 12, 50].map(|p| {
            Event::Born(ProcId {
                pid: p,
                start_time: u64::from(p),
            })
        });
        let st = zoo.update(&snap(ps), &born, 10);
        let kinds: Vec<String> = st
            .events
            .iter()
            .map(|e| match e {
                ZooEvent::Born { label, parent, .. } => {
                    format!("born {} of {:?}", label.as_str(), parent.map(|p| p.pid))
                }
                ZooEvent::Died { label, .. } => format!("died {}", label.as_str()),
                ZooEvent::BecameZombie { label, .. } => format!("zombie {}", label.as_str()),
                ZooEvent::Heads { from, to, .. } => format!("heads {from}->{to}"),
                ZooEvent::Helpers { from, to, .. } => format!("helpers {from}->{to}"),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(
            kinds,
            [
                "heads 2->3",
                "helpers 0->1",
                "born notes of Some(10)",
                "born sleep of Some(1)",
                "zombie sleep",
                "died sleepy",
            ]
        );
    }

    #[test]
    fn me_is_the_agent_behind_the_mcp_server() {
        // Claude Desktop: proczoo mcp ← disclaimer ← Claude (an app).
        let desktop = snap(vec![
            proc(1, 0, "launchd").user(false),
            proc(50, 1, "Claude").bundle("Claude"),
            proc(51, 50, "Claude Helper").bundle("Claude"),
            proc(60, 50, "disclaimer"),
            proc(61, 60, "proczoo"),
        ]);
        let mut zoo = Zoo::new(Rules::builtin());
        zoo.set_me(vec![60, 50, 1]);
        let st = zoo.update(&desktop, &[], 1);
        let me: Vec<_> = st.visible.iter().filter(|c| c.me).collect();
        assert_eq!(me.len(), 1);
        assert_eq!(me[0].label.as_str(), "Claude");
        assert_eq!(me[0].species, "robot", "drawn as the robot it is here");

        // Claude Code: proczoo mcp ← node (claude) ← zsh ← Terminal.
        let code = snap(vec![
            proc(1, 0, "launchd").user(false),
            proc(70, 1, "Terminal").bundle("Terminal"),
            proc(71, 70, "zsh"),
            proc(72, 71, "node").script("claude"),
            proc(73, 72, "proczoo"),
        ]);
        let mut zoo = Zoo::new(Rules::builtin());
        zoo.set_me(vec![72, 71, 70, 1]);
        let st = zoo.update(&code, &[], 1);
        let me = st.visible.iter().find(|c| c.me).unwrap();
        assert_eq!(me.label.as_str(), "claude");
    }

    #[test]
    fn orphan_flag_from_events() {
        let mut zoo = Zoo::new(Rules::builtin());
        let s = snap(vec![
            proc(1, 0, "launchd").user(false),
            proc(9, 1, "lonely"),
        ]);
        let ev = [Event::Orphaned(ProcId {
            pid: 9,
            start_time: 9,
        })];
        let st = zoo.update(&s, &ev, 10);
        assert!(st.visible.iter().any(|c| c.id.pid == 9 && c.orphan));
    }

    #[test]
    fn share_mode_leaves_no_names() {
        let mut zoo = Zoo::new(Rules::builtin());
        let mut snap = ProcessSnapshot {
            processes: vec![
                proc(1, 0, "launchd").user(false),
                proc(10, 1, "secret-project-server"),
                proc(20, 1, "Google Chrome").bundle("Google Chrome"),
            ],
            ..Default::default()
        };
        zoo.update(&snap, &[], 10);
        snap.processes.push(proc(30, 10, "client-acme-build"));
        let ev = proczoo_core::events::diff(&ProcessSnapshot::default(), &snap);
        let mut state = zoo.update(&snap, &ev, 10);
        assert!(!state.events.is_empty());
        state.anonymize(|_| 0);
        let json = format!("{state:?}");
        for name in ["secret", "acme", "Google Chrome", "launchd"] {
            assert!(!json.contains(name), "{name} in {json}");
        }
        assert!(json.contains("Critter") && json.contains("Hydra"));
    }
}
