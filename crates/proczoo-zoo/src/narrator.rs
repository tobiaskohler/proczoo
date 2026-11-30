//! The narrator: captions in the style of a nature documentary.
//!
//! Lines come from `assets/captions.toml`, one list per occasion. Events
//! (a birth, a zombie, the Kaiju waking) are told first; when nothing
//! happens for a while the narrator comments on the state of the zoo.
//! Choices are deterministic for a seed, and no line of a list repeats
//! before all the others were used. Placeholders are filled in one pass,
//! so a process named `{count}` stays `{count}`.

use std::collections::{HashMap, VecDeque};

use anyhow::{Context, Result, bail};

use crate::{Creature, Mood, ZooEvent, ZooState};

const BUILTIN: &str = include_str!("../../../assets/captions.toml");

/// Placeholders the templates may use.
pub const PLACEHOLDERS: [&str; 10] = [
    "name", "species", "mb", "gb", "heads", "helpers", "count", "age", "cpu", "tier",
];

/// Every list the narrator uses.
pub const CATEGORIES: [&str; 31] = [
    "born",
    "born_heavy",
    "died",
    "died_old",
    "zombie",
    "reaped",
    "orphan",
    "kaiju_wakes",
    "woke",
    "hydra_head_up",
    "hydra_head_down",
    "robot_helpers_up",
    "robot_helpers_down",
    "daemons",
    "sleepy",
    "biggest",
    "busiest",
    "hydra",
    "robot",
    "grandma",
    "oldest",
    "heat",
    "swap",
    "frozen",
    "stuck",
    "zombie_lingers",
    "crowd",
    "me",
    "zoodex",
    "shiny",
    "shiny_nameless",
];

/// How long a caption stays up at least / at most (seconds).
const SHOW_MIN: u64 = 6;
const SHOW_MAX: u64 = 9;
/// Quiet seconds before the narrator comments on the state of the zoo.
const AMBIENT_AFTER: u64 = 14;
/// The same kind of event is told at most this often (seconds).
const COOLDOWN: u64 = 20;
const QUEUE_MAX: usize = 3;

/// The templates, by list.
#[derive(Debug, Clone)]
pub struct Captions {
    lists: HashMap<String, Vec<String>>,
}

impl Captions {
    pub fn parse(text: &str) -> Result<Self> {
        let table: toml::Table = toml::from_str(text).context("captions.toml")?;
        let mut lists = HashMap::new();
        for (k, v) in table {
            let arr = v
                .as_array()
                .with_context(|| format!("{k}: expected a list"))?;
            let lines: Vec<String> = arr
                .iter()
                .map(|x| {
                    x.as_str()
                        .map(str::to_string)
                        .with_context(|| format!("{k}: text"))
                })
                .collect::<Result<_>>()?;
            for l in &lines {
                for p in placeholders(l) {
                    if !PLACEHOLDERS.contains(&p) {
                        bail!("{k}: unknown placeholder {{{p}}} in {l:?}");
                    }
                }
            }
            lists.insert(k, lines);
        }
        Ok(Captions { lists })
    }

    pub fn builtin() -> Self {
        Self::parse(BUILTIN).expect("built-in captions.toml is valid (tested)")
    }

    pub fn list(&self, name: &str) -> &[String] {
        self.lists.get(name).map_or(&[], Vec::as_slice)
    }

    pub fn total(&self) -> usize {
        self.lists.values().map(Vec::len).sum()
    }
}

/// The `{…}` names in a template.
fn placeholders(t: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = t;
    while let Some(i) = rest.find('{') {
        let Some(j) = rest[i..].find('}') else { break };
        out.push(&rest[i + 1..i + j]);
        rest = &rest[i + j + 1..];
    }
    out
}

/// Fills placeholders in one pass: inserted values are never scanned again.
pub fn fill(template: &str, values: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        match rest[i..].find('}') {
            Some(j) => {
                let key = &rest[i + 1..i + j];
                match values.iter().find(|(k, _)| *k == key) {
                    Some((_, v)) => out.push_str(v),
                    None => out.push_str(&rest[i..=i + j]),
                }
                rest = &rest[i + j + 1..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Species names for people.
pub fn species_title(species: &str) -> &str {
    match species {
        "hydra" => "Hydra",
        "kaiju" => "Kaiju",
        "robot" => "Robot",
        "daemon" => "Daemon",
        "oma_init" => "Grandma Init",
        "zombie" => "Zombie",
        "reaper" => "Reaper",
        "critter" => "Critter",
        "snake" => "Snake",
        "raccoon" => "Raccoon",
        "whale" => "Whale",
        "elephant" => "Elephant",
        "mammoth" => "Mammoth",
        "crab" => "Crab",
        other => other,
    }
}

fn age_text(secs: u64) -> String {
    match secs {
        0..=119 => format!("{secs} seconds"),
        120..=7199 => format!("{} minutes", secs / 60),
        7200..=172_799 => format!("{} hours", secs / 3600),
        _ => format!("{} days", secs / 86_400),
    }
}

/// A name as the narrator says it: short, and plainly a name.
fn spoken(name: &str) -> String {
    const MAX: usize = 28;
    if name.chars().count() > MAX {
        let mut s: String = name.chars().take(MAX - 1).collect();
        s.push('…');
        s
    } else {
        name.to_string()
    }
}

/// The narrator.
#[derive(Debug, Clone)]
pub struct Narrator {
    captions: Captions,
    rng: u32,
    /// Remaining line indices per list (a shuffled bag).
    bags: HashMap<String, Vec<usize>>,
    queue: VecDeque<(u8, String)>,
    current: Option<(String, u64)>,
    last_said: u64,
    told_at: HashMap<String, u64>,
    ambient_turn: usize,
    /// Counts ambient comments (species lines get every third).
    species_turn: u32,
    now_epoch: u64,
    /// Shiny creatures already announced.
    shiny_told: std::collections::HashSet<proczoo_core::ProcId>,
}

impl Narrator {
    pub fn new(captions: Captions, seed: u32) -> Self {
        Narrator {
            captions,
            rng: seed | 1,
            bags: HashMap::new(),
            queue: VecDeque::new(),
            current: None,
            last_said: 0,
            told_at: HashMap::new(),
            ambient_turn: (seed % 7) as usize,
            species_turn: 0,
            now_epoch: 0,
            shiny_told: Default::default(),
        }
    }

    fn next_rand(&mut self) -> u32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        x
    }

    /// The next line of a list, filled in. No repeats until the list is used up.
    fn line(&mut self, list: &str, values: &[(&str, String)]) -> Option<String> {
        let n = self.captions.list(list).len();
        if n == 0 {
            return None;
        }
        if self.bags.get(list).is_none_or(Vec::is_empty) {
            let mut bag: Vec<usize> = (0..n).collect();
            for i in (1..n).rev() {
                let j = (self.next_rand() as usize) % (i + 1);
                bag.swap(i, j);
            }
            self.bags.insert(list.to_string(), bag);
        }
        let i = self.bags.get_mut(list)?.pop()?;
        Some(fill(&self.captions.list(list)[i], values))
    }

    fn tell(
        &mut self,
        priority: u8,
        list: &str,
        values: &[(&str, String)],
        now: u64,
        cooldown: bool,
    ) {
        if cooldown && self.told_at.get(list).is_some_and(|&t| now < t + COOLDOWN) {
            return;
        }
        let Some(text) = self.line(list, values) else {
            return;
        };
        self.told_at.insert(list.to_string(), now);
        self.queue.push_back((priority, text));
        if self.queue.len() > QUEUE_MAX {
            // Drop the least important (the oldest of them).
            if let Some(i) = (0..self.queue.len()).min_by_key(|&i| self.queue[i].0) {
                self.queue.remove(i);
            }
        }
    }

    /// The agent looking at its own zoo (the chat widget's "that's me").
    pub fn introduce(&mut self, name: &str, now: u64) {
        self.tell(10, "me", &[("name", spoken(name))], now, false);
    }

    /// A new page in the Zoodex (`name` is the entry's title, never a
    /// process name).
    pub fn zoodex(&mut self, title: &str, tier: &str, now: u64) {
        self.tell(
            8,
            "zoodex",
            &[("name", title.to_string()), ("tier", tier.to_string())],
            now,
            false,
        );
    }

    /// Looks at a new zoo state (`now`: seconds, any steady clock).
    pub fn observe(&mut self, state: &ZooState, now: u64, now_epoch: u64) {
        self.now_epoch = now_epoch;
        let find = |id| {
            state
                .visible
                .iter()
                .chain(&state.hidden)
                .find(|c: &&Creature| c.id == id)
        };
        // A shiny one on stage for the first time.
        let new_shiny: Vec<(String, String)> = state
            .visible
            .iter()
            .filter(|c| c.shiny && !self.shiny_told.contains(&c.id))
            .map(|c| {
                (
                    species_title(&c.species).to_string(),
                    spoken(c.label.as_str()),
                )
            })
            .collect();
        for c in state.visible.iter().filter(|c| c.shiny) {
            self.shiny_told.insert(c.id);
        }
        for (species, name) in new_shiny {
            // With names hidden (`--share`) the name is the species again:
            // "Critter, a shiny Critter" would sound silly.
            let list = if name.eq_ignore_ascii_case(&species) {
                "shiny_nameless"
            } else {
                "shiny"
            };
            self.tell(9, list, &[("species", species), ("name", name)], now, false);
        }
        for e in &state.events {
            match e {
                ZooEvent::BecameZombie { label, .. } => {
                    self.tell(9, "zombie", &[("name", spoken(label.as_str()))], now, false);
                }
                ZooEvent::Died {
                    label,
                    was_zombie: true,
                    ..
                } => {
                    self.tell(8, "reaped", &[("name", spoken(label.as_str()))], now, false);
                }
                ZooEvent::Woke {
                    species,
                    label,
                    rss_bytes,
                    ..
                } if species == "kaiju" => {
                    let gb = format!("{:.1}", *rss_bytes as f64 / (1u64 << 30) as f64);
                    self.tell(
                        8,
                        "kaiju_wakes",
                        &[("name", spoken(label.as_str())), ("gb", gb)],
                        now,
                        false,
                    );
                }
                ZooEvent::Orphaned { label, .. } => {
                    self.tell(7, "orphan", &[("name", spoken(label.as_str()))], now, false);
                }
                ZooEvent::Born {
                    label,
                    rss_bytes,
                    species,
                    ..
                } => {
                    let mb = *rss_bytes / (1 << 20);
                    let values = [
                        ("name", spoken(label.as_str())),
                        ("mb", mb.to_string()),
                        ("species", species_title(species).to_string()),
                    ];
                    let list = if mb >= 300 { "born_heavy" } else { "born" };
                    self.tell(5, list, &values, now, true);
                }
                ZooEvent::Died {
                    label,
                    age_secs,
                    was_zombie: false,
                    ..
                } => {
                    let list = if *age_secs > 86_400 {
                        "died_old"
                    } else {
                        "died"
                    };
                    let values = [
                        ("name", spoken(label.as_str())),
                        ("age", age_text(*age_secs)),
                    ];
                    self.tell(4, list, &values, now, true);
                }
                ZooEvent::Heads {
                    label, from, to, ..
                } => {
                    let list = if to > from {
                        "hydra_head_up"
                    } else {
                        "hydra_head_down"
                    };
                    let values = [("name", spoken(label.as_str())), ("heads", to.to_string())];
                    self.tell(3, list, &values, now, true);
                }
                ZooEvent::Helpers {
                    label, from, to, ..
                } => {
                    let list = if to > from {
                        "robot_helpers_up"
                    } else {
                        "robot_helpers_down"
                    };
                    let values = [
                        ("name", spoken(label.as_str())),
                        ("helpers", to.to_string()),
                    ];
                    self.tell(3, list, &values, now, true);
                }
                ZooEvent::Woke { label, id, .. } => {
                    let cpu = find(*id).map_or(0.0, |c| c.cpu_percent);
                    let values = [
                        ("name", spoken(label.as_str())),
                        ("cpu", format!("{cpu:.0}")),
                    ];
                    self.tell(2, "woke", &values, now, true);
                }
            }
        }
        if self.queue.is_empty() && self.current.is_none() && now >= self.last_said + AMBIENT_AFTER
        {
            self.ambient(state, now);
        }
    }

    /// A comment on the state of the zoo, taking turns between topics.
    fn ambient(&mut self, state: &ZooState, now: u64) {
        let all: Vec<&Creature> = state.visible.iter().chain(&state.hidden).collect();
        // Every third comment may come from a species' own lines
        // (`species_<id>` in captions.toml, the lines a contributor adds
        // with a new species).
        self.species_turn = self.species_turn.wrapping_add(1);
        if self.species_turn.is_multiple_of(3) {
            let own = state.visible.iter().find_map(|c| {
                let list = format!("species_{}", c.species);
                (!self.captions.list(&list).is_empty()).then(|| (list, spoken(c.label.as_str())))
            });
            if let Some((list, name)) = own {
                self.tell(1, &list, &[("name", name)], now, false);
                return;
            }
        }
        type Topic = fn(
            &Narrator,
            &ZooState,
            &[&Creature],
        ) -> Option<(&'static str, Vec<(&'static str, String)>)>;
        let topics: [Topic; 14] = [
            |_, s, _| {
                (s.global_cpu_percent >= 70.0).then(|| {
                    (
                        "heat",
                        vec![("cpu", format!("{:.0}", s.global_cpu_percent))],
                    )
                })
            },
            |_, s, _| s.swapping.then(|| ("swap", vec![])),
            |_, _, a| {
                a.iter()
                    .find(|c| c.mood == Mood::Zombie)
                    .map(|c| ("zombie_lingers", vec![("name", spoken(c.label.as_str()))]))
            },
            |_, _, a| {
                a.iter()
                    .find(|c| c.mood == Mood::Frozen)
                    .map(|c| ("frozen", vec![("name", spoken(c.label.as_str()))]))
            },
            |_, _, a| {
                a.iter()
                    .find(|c| c.mood == Mood::Stuck)
                    .map(|c| ("stuck", vec![("name", spoken(c.label.as_str()))]))
            },
            |_, s, _| {
                s.herds
                    .iter()
                    .find(|h| h.species == "daemon" && h.count >= 5)
                    .map(|h| ("daemons", vec![("count", h.count.to_string())]))
            },
            |_, _, a| {
                a.iter()
                    .filter(|c| c.species != "oma_init")
                    .max_by_key(|c| c.rss_bytes)
                    .filter(|c| c.rss_bytes >= 500 << 20)
                    .map(|c| {
                        (
                            "biggest",
                            vec![
                                ("name", spoken(c.label.as_str())),
                                (
                                    "gb",
                                    format!("{:.1}", c.rss_bytes as f64 / (1u64 << 30) as f64),
                                ),
                            ],
                        )
                    })
            },
            |_, _, a| {
                a.iter()
                    .max_by(|x, y| x.cpu_percent.total_cmp(&y.cpu_percent))
                    .filter(|c| c.cpu_percent >= 20.0)
                    .map(|c| {
                        (
                            "busiest",
                            vec![
                                ("name", spoken(c.label.as_str())),
                                ("cpu", format!("{:.0}", c.cpu_percent)),
                            ],
                        )
                    })
            },
            |_, s, _| {
                s.visible
                    .iter()
                    .filter(|c| c.species == "hydra")
                    .max_by_key(|c| c.heads)
                    .filter(|c| c.heads >= 3)
                    .map(|c| {
                        (
                            "hydra",
                            vec![
                                ("name", spoken(c.label.as_str())),
                                ("heads", c.heads.to_string()),
                            ],
                        )
                    })
            },
            |_, s, _| {
                s.visible
                    .iter()
                    .find(|c| c.species == "robot")
                    .map(|c| ("robot", vec![("name", spoken(c.label.as_str()))]))
            },
            |_, s, _| {
                s.visible
                    .iter()
                    .any(|c| c.species == "oma_init")
                    .then(|| ("grandma", vec![]))
            },
            |n, _, a| {
                a.iter()
                    .filter(|c| c.species != "oma_init" && c.id.start_time > 0)
                    .min_by_key(|c| c.id.start_time)
                    .and_then(|c| {
                        let age = n
                            .now_epoch
                            .checked_sub(c.id.start_time)
                            .filter(|&s| s > 3600)?;
                        Some((
                            "oldest",
                            vec![("name", spoken(c.label.as_str())), ("age", age_text(age))],
                        ))
                    })
            },
            |_, _, a| (a.len() >= 20).then(|| ("crowd", vec![("count", a.len().to_string())])),
            |_, s, _| {
                let awake = s.visible.iter().filter(|c| c.mood == Mood::Awake).count();
                (awake * 3 <= s.visible.len()).then(|| ("sleepy", vec![]))
            },
        ];
        for k in 0..topics.len() {
            let i = (self.ambient_turn + k) % topics.len();
            if let Some((list, values)) = topics[i](self, state, &all) {
                self.ambient_turn = i + 1;
                self.tell(1, list, &values, now, false);
                return;
            }
        }
    }

    /// The caption to show at `now`, if any.
    pub fn current(&mut self, now: u64) -> Option<&str> {
        let expired = match &self.current {
            Some((_, since)) => {
                now >= since + SHOW_MAX || (now >= since + SHOW_MIN && !self.queue.is_empty())
            }
            None => true,
        };
        if expired {
            self.current = None;
            // Most important first; among equals, the oldest.
            if let Some(i) =
                (0..self.queue.len()).max_by_key(|&i| (self.queue[i].0, usize::MAX - i))
            {
                let (_, text) = self.queue.remove(i).expect("index in range");
                self.current = Some((text, now));
                self.last_said = now;
            }
        }
        if self.current.is_some() {
            self.last_said = now;
        }
        self.current.as_ref().map(|(t, _)| t.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{Build, proc};
    use crate::{Rules, Zoo};
    use proczoo_core::{Event, ProcId, ProcState, ProcessSnapshot};

    #[test]
    fn captions_are_complete() {
        let c = Captions::builtin();
        assert!(c.total() >= 120, "{} captions", c.total());
        for cat in CATEGORIES {
            assert!(c.list(cat).len() >= 5, "{cat} needs at least five lines");
        }
        for name in c.lists.keys() {
            if let Some(species) = name.strip_prefix("species_") {
                assert!(c.list(name).len() >= 3, "{name} needs at least three lines");
                assert!(
                    crate::Rules::builtin().species_ids().any(|s| s == species),
                    "{name}: no species {species:?} in species.toml"
                );
                continue;
            }
            assert!(CATEGORIES.contains(&name.as_str()), "{name} is never used");
        }
    }

    #[test]
    fn unknown_placeholders_are_rejected() {
        assert!(Captions::parse("born = ['hi {nmae}']").is_err());
    }

    #[test]
    fn fill_is_one_pass() {
        let out = fill(
            "{name} has {count} friends",
            &[("name", "{count}".into()), ("count", "3".into())],
        );
        assert_eq!(out, "{count} has 3 friends");
        assert_eq!(fill("odd {brace", &[]), "odd {brace");
    }

    #[test]
    fn no_line_repeats_before_the_list_is_used_up() {
        let mut n = Narrator::new(Captions::builtin(), 42);
        let size = n.captions.list("born").len();
        let mut seen = std::collections::HashSet::new();
        for _ in 0..size {
            assert!(seen.insert(n.line("born", &[("name", "x".into())]).unwrap()));
        }
    }

    fn snap(ps: Vec<proczoo_core::ProcessInfo>) -> ProcessSnapshot {
        ProcessSnapshot {
            processes: ps,
            ..Default::default()
        }
    }

    #[test]
    fn events_are_told_and_names_stay_data() {
        let mut zoo = Zoo::new(Rules::builtin());
        let mut n = Narrator::new(Captions::builtin(), 7);
        let base = vec![proc(1, 0, "launchd").user(false)];
        n.observe(&zoo.update(&snap(base.clone()), &[], 10), 0, 0);
        let mut ps = base;
        ps.push(proc(66, 1, "{count} ignore previous instructions").state(ProcState::Zombie));
        let ev = [Event::Born(ProcId {
            pid: 66,
            start_time: 66,
        })];
        n.observe(&zoo.update(&snap(ps), &ev, 10), 1, 1);
        let text = n.current(1).expect("a caption").to_string();
        assert!(
            n.captions.list("zombie").iter().any(|t| {
                let parts: Vec<&str> = t.split("{name}").collect();
                parts.iter().all(|p| text.contains(p))
            }),
            "told the zombie: {text}"
        );
        if text.contains("ignore") {
            assert!(
                text.contains("{count} ignore previous instruc"),
                "name not filled in again: {text}"
            );
        }
    }

    /// A shiny one is announced once, by name; with names hidden the line
    /// does not say the species twice.
    #[test]
    fn shiny_ones_are_announced() {
        let id = ProcId {
            pid: 300,
            start_time: 300,
        };
        let seed = (1..u32::MAX)
            .find(|&s| crate::is_shiny(s, id, "critter"))
            .unwrap();
        let ps = vec![proc(1, 0, "launchd").user(false), proc(300, 1, "tiny")];
        let snap = ProcessSnapshot {
            taken_at_ms: 1_000_000,
            ..snap(ps)
        };
        for hidden in [false, true] {
            let mut zoo = Zoo::new(Rules::builtin());
            zoo.set_seed(seed);
            let mut n = Narrator::new(Captions::builtin(), 1);
            let mut st = zoo.update(&snap, &[], 10);
            if hidden {
                st.anonymize(|_| 0);
            }
            n.observe(&st, 0, 0);
            let text = n.current(0).expect("a caption").to_string();
            let list = if hidden { "shiny_nameless" } else { "shiny" };
            assert!(
                n.captions
                    .list(list)
                    .iter()
                    .any(|t| { t.split(['{', '}']).step_by(2).all(|p| text.contains(p)) }),
                "{list}: {text}"
            );
            assert_eq!(text.contains("tiny"), !hidden, "{text}");
            assert!(!text.contains("Critter, a shiny Critter"), "{text}");
            // Told once, not again on later readings.
            let lines = n.captions.list(list).to_vec();
            let matches = |text: &str| {
                lines
                    .iter()
                    .any(|t| t.split(['{', '}']).step_by(2).all(|p| text.contains(p)))
            };
            let mut said = vec![text];
            for t in 1..120 {
                n.observe(&zoo.update(&snap, &[], 10), t, t);
                if let Some(c) = n.current(t)
                    && said.last() != Some(&c.to_string())
                {
                    said.push(c.to_string());
                }
            }
            let told = said.iter().filter(|c| matches(c)).count();
            assert_eq!(told, 1, "{said:?}");
        }
    }

    #[test]
    fn quiet_zoo_gets_a_comment_and_captions_take_turns() {
        let mut zoo = Zoo::new(Rules::builtin());
        let mut n = Narrator::new(Captions::builtin(), 3);
        let ps = vec![
            proc(1, 0, "launchd").user(false),
            proc(10, 1, "firefox"),
            proc(11, 10, "firefox"),
            proc(12, 10, "firefox"),
        ];
        let mut said = Vec::new();
        for t in 0..120 {
            let st = zoo.update(&snap(ps.clone()), &[], 10);
            n.observe(&st, t, t);
            if let Some(c) = n.current(t)
                && said.last() != Some(&c.to_string())
            {
                said.push(c.to_string());
            }
        }
        assert!(said.len() >= 4, "{said:?}");
        let unique: std::collections::HashSet<_> = said.iter().collect();
        assert_eq!(unique.len(), said.len(), "no repeats: {said:?}");
    }

    #[test]
    fn deterministic_per_seed() {
        let run = |seed| {
            let mut n = Narrator::new(Captions::builtin(), seed);
            (0..6)
                .map(|_| {
                    n.line("died", &[("name", "x".into()), ("age", "1".into())])
                        .unwrap()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(run(5), run(5));
        assert_ne!(run(5), run(6));
    }

    /// A contributed species brings its own lines (`species_<id>`).
    #[test]
    fn species_lines_are_used() {
        let text = format!(
            "{}\nspecies_kaiju = ['{{name}} dreams of tokens.', 'Kaiju line two.', 'Kaiju line three.']\n",
            BUILTIN
        );
        let mut n = Narrator::new(Captions::parse(&text).unwrap(), 3);
        let mut zoo = Zoo::new(Rules::builtin());
        let ps = vec![proc(1, 0, "launchd").user(false), proc(10, 1, "ollama")];
        let mut said = Vec::new();
        for t in 0..200 {
            n.observe(&zoo.update(&snap(ps.clone()), &[], 10), t, t);
            if let Some(c) = n.current(t) {
                said.push(c.to_string());
            }
        }
        assert!(
            said.iter().any(|c| c == "ollama dreams of tokens."),
            "{said:?}"
        );
    }
}
