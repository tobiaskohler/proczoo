//! The Zoodex: which species and feats this computer has seen. Kept in a
//! small text file in the local data directory: entry ids and the time each
//! was first seen, nothing else (no process names), never sent anywhere.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};

use proczoo_core::ProcId;

use crate::{Mood, ZooEvent, ZooState};

/// How rare an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Common,
    Rare,
    Epic,
    Legendary,
    Mythic,
}

impl Tier {
    pub fn name(self) -> &'static str {
        match self {
            Tier::Common => "Common",
            Tier::Rare => "Rare",
            Tier::Epic => "Epic",
            Tier::Legendary => "Legendary",
            Tier::Mythic => "Mythic",
        }
    }
}

/// One page of the album.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    /// Stable id (stored in the file; never rename).
    pub id: &'static str,
    pub title: &'static str,
    pub tier: Tier,
    /// How to get it (shown once found; a vaguer hint before).
    pub how: &'static str,
    pub hint: &'static str,
    /// The sprite shown for it.
    pub species: &'static str,
}

const fn e(
    id: &'static str,
    title: &'static str,
    tier: Tier,
    species: &'static str,
    hint: &'static str,
    how: &'static str,
) -> Entry {
    Entry {
        id,
        title,
        tier,
        how,
        hint,
        species,
    }
}

/// Every entry, in album order.
pub const ENTRIES: &[Entry] = &[
    e(
        "critter",
        "Critter",
        Tier::Common,
        "critter",
        "Run any program.",
        "An ordinary program.",
    ),
    e(
        "daemon",
        "Daemon",
        Tier::Common,
        "daemon",
        "Look at the system's own helpers.",
        "A system service, running as another user.",
    ),
    e(
        "grandma",
        "Grandma Init",
        Tier::Common,
        "oma_init",
        "She was here first.",
        "Process 1, who adopts every orphan.",
    ),
    e(
        "hydra",
        "Hydra",
        Tier::Common,
        "hydra",
        "Open a browser.",
        "A browser or Electron app; every process a head.",
    ),
    e(
        "snake",
        "Snake",
        Tier::Common,
        "snake",
        "Run a Python program.",
        "A Python program.",
    ),
    e(
        "raccoon",
        "Raccoon",
        Tier::Common,
        "raccoon",
        "Run a JavaScript server.",
        "A Node.js (or Bun, Deno) program.",
    ),
    e(
        "crab",
        "Crab",
        Tier::Common,
        "crab",
        "Build something in Rust.",
        "Cargo, rustc or rust-analyzer at work.",
    ),
    e(
        "robot",
        "Coding Robot",
        Tier::Rare,
        "robot",
        "Let an AI write some code.",
        "A coding agent (Claude Code, Codex, Aider …).",
    ),
    e(
        "orphan",
        "Orphan",
        Tier::Rare,
        "critter",
        "Someone's parent has to leave first.",
        "A process whose parent died, adopted by Grandma.",
    ),
    e(
        "zombie",
        "Zombie",
        Tier::Rare,
        "zombie",
        "Some children are never collected.",
        "A finished process its parent never collected.",
    ),
    e(
        "reaper",
        "The Reaper",
        Tier::Rare,
        "reaper",
        "Wait for a zombie's last walk.",
        "Seen collecting a zombie.",
    ),
    e(
        "kaiju",
        "Kaiju",
        Tier::Rare,
        "kaiju",
        "Run a language model on this computer.",
        "A local LLM (ollama, LM Studio, llama.cpp …).",
    ),
    e(
        "whale",
        "Whale",
        Tier::Rare,
        "whale",
        "Put something in a container.",
        "Docker, Podman, Colima or OrbStack.",
    ),
    e(
        "elephant",
        "Elephant",
        Tier::Rare,
        "elephant",
        "Keep a database running.",
        "PostgreSQL, MySQL, MongoDB, Redis …",
    ),
    e(
        "mammoth",
        "Mammoth",
        Tier::Rare,
        "mammoth",
        "Start something on the JVM.",
        "A Java program.",
    ),
    e(
        "hydra20",
        "Hydra, 20 heads",
        Tier::Epic,
        "hydra",
        "Keep a lot of tabs open.",
        "A Hydra with 20 or more heads.",
    ),
    e(
        "robots3",
        "Robot Team",
        Tier::Epic,
        "robot",
        "One robot is not enough.",
        "Three coding robots at once.",
    ),
    e(
        "kaiju16",
        "Giant Kaiju",
        Tier::Epic,
        "kaiju",
        "Feed the Kaiju a bigger model.",
        "A Kaiju using 16 GB of memory or more.",
    ),
    e(
        "polyglot",
        "Polyglot",
        Tier::Epic,
        "raccoon",
        "Speak many languages at once.",
        "A snake, a raccoon, a crab and a mammoth at the same time.",
    ),
    e(
        "shiny",
        "Something Shiny",
        Tier::Epic,
        "critter",
        "One in five hundred. Keep looking.",
        "A shiny creature: rare colours, a twinkle now and then.",
    ),
    e(
        "hydra50",
        "Hydra, 50 heads",
        Tier::Epic,
        "hydra",
        "Keep a truly unreasonable number of tabs open.",
        "A Hydra with 50 or more heads.",
    ),
    e(
        "zombies5",
        "Zombie Horde",
        Tier::Legendary,
        "zombie",
        "Zombies are rarely alone for long.",
        "Five zombies at once.",
    ),
    e(
        "zombie1h",
        "Ancient Zombie",
        Tier::Legendary,
        "zombie",
        "Leave a zombie be.",
        "A zombie that stayed for over an hour while proczoo watched.",
    ),
    e(
        "robots10",
        "Robot Army",
        Tier::Legendary,
        "robot",
        "Ten is an army.",
        "Ten or more coding robots at once.",
    ),
    e(
        "uptime30",
        "Methuselah",
        Tier::Mythic,
        "oma_init",
        "Never restart.",
        "A creature older than 30 days.",
    ),
];

pub fn entry(id: &str) -> Option<&'static Entry> {
    ENTRIES.iter().find(|e| e.id == id)
}

/// What the zoo shows right now: the ids of the entries it earns.
pub fn earned(
    state: &ZooState,
    now_s: u64,
    zombie_since: &HashMap<ProcId, u64>,
) -> Vec<&'static str> {
    let all: Vec<_> = state.visible.iter().chain(&state.hidden).collect();
    let has = |s: &str| all.iter().any(|c| c.species == s && c.mood != Mood::Zombie);
    let count = |s: &str| {
        all.iter()
            .filter(|c| c.species == s && c.mood != Mood::Zombie)
            .count()
    };
    let heads = all
        .iter()
        .filter(|c| c.species == "hydra")
        .map(|c| c.heads)
        .max()
        .unwrap_or(0);
    let kaiju_gb = all
        .iter()
        .filter(|c| c.species == "kaiju")
        .map(|c| c.rss_bytes >> 30)
        .max()
        .unwrap_or(0);
    let zombies = all
        .iter()
        .filter(|c| c.mood == Mood::Zombie)
        .count()
        .max(state.zombies);
    // A start time of 0 means the OS didn't say (not "born in 1970").
    let oldest = all
        .iter()
        .filter(|c| c.id.start_time > 0)
        .map(|c| now_s.saturating_sub(c.id.start_time))
        .max()
        .unwrap_or(0);
    let reaped = state.events.iter().any(|e| {
        matches!(
            e,
            ZooEvent::Died {
                was_zombie: true,
                ..
            }
        )
    });
    let robots = count("robot");
    let mut out = Vec::new();
    let mut add = |ok: bool, id: &'static str| {
        if ok {
            out.push(id);
        }
    };
    add(has("critter"), "critter");
    add(has("daemon"), "daemon");
    add(has("oma_init"), "grandma");
    add(has("hydra"), "hydra");
    add(robots >= 1, "robot");
    add(all.iter().any(|c| c.orphan), "orphan");
    add(zombies >= 1, "zombie");
    add(reaped, "reaper");
    add(has("kaiju"), "kaiju");
    add(state.visible.iter().any(|c| c.shiny), "shiny");
    for sp in ["snake", "raccoon", "crab", "whale", "elephant", "mammoth"] {
        add(has(sp), sp);
    }
    add(
        ["snake", "raccoon", "crab", "mammoth"]
            .iter()
            .all(|s| has(s)),
        "polyglot",
    );
    add(heads >= 20, "hydra20");
    add(robots >= 3, "robots3");
    add(kaiju_gb >= 16, "kaiju16");
    add(heads >= 50, "hydra50");
    add(zombies >= 5, "zombies5");
    add(
        zombie_since
            .values()
            .any(|&t| now_s.saturating_sub(t) >= 3600),
        "zombie1h",
    );
    add(robots >= 10, "robots10");
    add(oldest >= 30 * 86_400, "uptime30");
    out
}

/// The album and what it remembers.
#[derive(Debug, Default)]
pub struct Zoodex {
    /// Entry id → Unix time first seen.
    pub found: BTreeMap<String, u64>,
    /// Zombies on stage and since when (this run only).
    zombie_since: HashMap<ProcId, u64>,
    path: Option<PathBuf>,
    dirty: bool,
}

impl Zoodex {
    /// The Zoodex file in `dir` (usually [`proczoo_core::data_dir`]).
    pub fn file(dir: &Path) -> PathBuf {
        dir.join("zoodex.txt")
    }

    /// Loads the album (an empty one if there is none yet or it cannot be
    /// read). With no path nothing is ever written.
    pub fn load(path: Option<PathBuf>) -> Self {
        let found = path
            .as_deref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|t| parse(&t))
            .unwrap_or_default();
        Zoodex {
            found,
            path,
            ..Default::default()
        }
    }

    /// Looks at the zoo. Returns entries seen for the first time.
    pub fn observe(&mut self, state: &ZooState, now_s: u64) -> Vec<&'static Entry> {
        let zombies: Vec<ProcId> = state
            .visible
            .iter()
            .chain(&state.hidden)
            .filter(|c| c.mood == Mood::Zombie)
            .map(|c| c.id)
            .collect();
        self.zombie_since.retain(|id, _| zombies.contains(id));
        for id in zombies {
            self.zombie_since.entry(id).or_insert(now_s);
        }
        let mut new = Vec::new();
        for id in earned(state, now_s, &self.zombie_since) {
            if !self.found.contains_key(id) {
                self.found.insert(id.to_string(), now_s);
                self.dirty = true;
                new.extend(entry(id));
            }
        }
        new
    }

    /// Entries found, entries there are.
    pub fn progress(&self) -> (usize, usize) {
        (
            ENTRIES
                .iter()
                .filter(|e| self.found.contains_key(e.id))
                .count(),
            ENTRIES.len(),
        )
    }

    /// Writes what is new. Another proczoo (the terminal and the chat
    /// widget can both run) may have written meanwhile: its entries are
    /// kept, and the file is replaced in one step so it is never half
    /// written.
    pub fn save(&mut self) -> std::io::Result<()> {
        let Some(path) = self.path.clone().filter(|_| self.dirty) else {
            return Ok(());
        };
        if let Ok(text) = std::fs::read_to_string(&path) {
            for (id, t) in parse(&text) {
                let e = self.found.entry(id).or_insert(t);
                *e = (*e).min(t);
            }
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension(format!("tmp{}", std::process::id()));
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(b"# proczoo Zoodex: entry and the Unix time it was first seen.\n")?;
            for (id, t) in &self.found {
                writeln!(f, "{id} {t}")?;
            }
            f.sync_all()?;
        }
        std::fs::rename(&tmp, &path)?;
        self.dirty = false;
        Ok(())
    }
}

/// Reads the file: one `id time` per line; anything else is skipped.
fn parse(text: &str) -> BTreeMap<String, u64> {
    text.lines()
        .filter_map(|l| {
            let (id, t) = l.trim().split_once(' ')?;
            let t: u64 = t.trim().parse().ok()?;
            entry(id).map(|e| (e.id.to_string(), t))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{Build, proc};
    use crate::{Rules, Zoo};
    use proczoo_core::{ProcState, ProcessSnapshot};

    fn tmp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("proczoo-zoodex-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn ids_are_unique_and_the_album_is_ordered_by_rarity() {
        let mut ids: Vec<_> = ENTRIES.iter().map(|e| e.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), ENTRIES.len());
        assert!(ENTRIES.windows(2).all(|w| w[0].tier <= w[1].tier));
    }

    #[test]
    fn finds_species_and_feats_and_remembers_them() {
        let dir = tmp_dir("find");
        let path = Zoodex::file(&dir);
        let mut procs = vec![
            proc(1, 0, "launchd").user(false),
            proc(10, 1, "ollama").rss_mb(20_000),
            proc(20, 1, "Google Chrome").bundle("Google Chrome"),
            proc(30, 1, "sleep").state(ProcState::Zombie),
        ];
        for i in 0..21 {
            procs.push(proc(100 + i, 20, "Google Chrome Helper").bundle("Google Chrome"));
        }
        let snap = ProcessSnapshot {
            processes: procs,
            ..Default::default()
        };
        let mut zoo = Zoo::new(Rules::builtin());
        let state = zoo.update(&snap, &[], 10);
        let mut dex = Zoodex::load(Some(path.clone()));
        let new: Vec<_> = dex.observe(&state, 1_000).iter().map(|e| e.id).collect();
        for id in ["grandma", "kaiju", "kaiju16", "hydra", "hydra20", "zombie"] {
            assert!(new.contains(&id), "{id} not in {new:?}");
        }
        assert!(!new.contains(&"hydra50") && !new.contains(&"zombie1h"));
        // Seen again: nothing new. An hour later the zombie is ancient.
        assert!(dex.observe(&state, 2_000).is_empty());
        let later: Vec<_> = dex
            .observe(&state, 1_000 + 3_600)
            .iter()
            .map(|e| e.id)
            .collect();
        assert_eq!(later, ["zombie1h"]);
        dex.save().unwrap();

        // Only ids and times are written.
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("ollama") && !text.contains("Chrome"),
            "{text}"
        );
        assert!(text.contains("kaiju 1000\n"), "{text}");

        // Another proczoo found the Reaper meanwhile: both are kept.
        let mut other = Zoodex::load(Some(path.clone()));
        other.found.insert("reaper".into(), 5);
        other.dirty = true;
        dex.found.insert("robot".into(), 7);
        dex.dirty = true;
        other.save().unwrap();
        dex.save().unwrap();
        let merged = Zoodex::load(Some(path.clone()));
        assert!(merged.found.contains_key("reaper") && merged.found.contains_key("robot"));
        assert_eq!(merged.progress().0, dex.found.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_file_is_ignored_line_by_line() {
        let got = parse("kaiju 12\nnot a line\nunknown 5\nzombie x\nrobot 9\n");
        assert_eq!(
            got.into_iter().collect::<Vec<_>>(),
            [("kaiju".into(), 12), ("robot".into(), 9)]
        );
    }

    /// Some systems report no start time (0) for a process: that is not a
    /// creature born in 1970, so it unlocks nothing and the census stays sane.
    #[test]
    fn unknown_start_times_are_not_ancient() {
        let now = 1_800_000_000;
        let mut p = proc(10, 1, "mystery");
        p.id.start_time = 0;
        let mut init = proc(1, 0, "launchd").user(false);
        init.id.start_time = now - 1_000;
        let snap = ProcessSnapshot {
            processes: vec![init, p],
            ..Default::default()
        };
        let state = Zoo::new(Rules::builtin()).update(&snap, &[], 10);
        assert!(!earned(&state, now, &HashMap::new()).contains(&"uptime30"));
        let census = crate::census::Census::of(&state, now);
        assert!(census.oldest_days < 3_650, "{}", census.oldest_days);
    }
}
