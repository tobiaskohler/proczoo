//! The census: a short text card about a zoo, for posts and for hosts that
//! cannot show the widget. Never users, paths or arguments; names are cut
//! short.

use crate::{Creature, Mood, ZooState};

fn gb(bytes: u64) -> String {
    let g = bytes as f64 / (1u64 << 30) as f64;
    if g >= 1.0 {
        format!("{g:.1} GB")
    } else {
        format!("{} MB", (bytes >> 20).max(1))
    }
}

/// A process name as the census shows it: at most 24 characters.
pub fn short(name: &str) -> String {
    const MAX: usize = 24;
    if name.chars().count() > MAX {
        let mut s: String = name.chars().take(MAX - 1).collect();
        s.push('…');
        s
    } else {
        name.to_string()
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The facts on a census card.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Census {
    pub creatures: usize,
    pub zombies: usize,
    pub orphans: usize,
    /// The biggest Kaiju: name and memory.
    pub kaiju: Option<(String, u64)>,
    /// The Hydra with the most heads: name, heads and memory.
    pub hydra: Option<(String, usize, u64)>,
    pub robots: usize,
    pub daemons: usize,
    pub asleep: usize,
    /// Every species in the zoo right now (ids, e.g. "kaiju").
    pub species: std::collections::BTreeSet<String>,
    /// Age of the oldest creature, whole days.
    pub oldest_days: u64,
    /// Rare shiny creatures right now.
    pub shinies: usize,
}

/// First line of a leaderboard submission (the parser checks it).
pub const SUBMISSION_HEADER: &str = "proczoo-census v1";

impl Census {
    /// The census of `state`; `now_s` (Unix seconds) dates the creatures.
    pub fn of(state: &ZooState, now_s: u64) -> Self {
        let all: Vec<&Creature> = state.visible.iter().chain(&state.hidden).collect();
        let count = |s: &str| all.iter().filter(|c| c.species == s).count();
        Census {
            creatures: all.len(),
            zombies: state.zombies,
            orphans: all.iter().filter(|c| c.orphan).count(),
            kaiju: all
                .iter()
                .filter(|c| c.species == "kaiju")
                .max_by_key(|c| c.rss_bytes)
                .map(|k| (short(k.label.as_str()), k.rss_bytes)),
            hydra: all
                .iter()
                .filter(|c| c.species == "hydra")
                .max_by_key(|c| (c.members.len(), c.rss_bytes))
                .map(|h| (short(h.label.as_str()), h.members.len(), h.rss_bytes)),
            robots: count("robot"),
            daemons: count("daemon"),
            asleep: all.iter().filter(|c| c.mood == Mood::Asleep).count(),
            species: all.iter().map(|c| c.species.clone()).collect(),
            shinies: all.iter().filter(|c| c.shiny).count(),
            // A start time of 0 means the OS didn't say.
            oldest_days: all
                .iter()
                .filter(|c| c.id.start_time > 0)
                .map(|c| now_s.saturating_sub(c.id.start_time) / 86_400)
                .max()
                .unwrap_or(0),
        }
    }

    /// The leaderboard submission: numbers only, never a name. One
    /// `key value` per line after the header; the leaderboard parser reads
    /// exactly this.
    pub fn submission(&self, date: &str, zoodex: (usize, usize)) -> String {
        let kaiju_gb = self.kaiju.as_ref().map_or(0, |k| (k.1 * 10) >> 30);
        [
            SUBMISSION_HEADER.to_string(),
            format!("date {date}"),
            format!("creatures {}", self.creatures),
            format!("hydra_heads {}", self.hydra.as_ref().map_or(0, |h| h.1)),
            format!("kaiju_gb {}.{}", kaiju_gb / 10, kaiju_gb % 10),
            format!("robots {}", self.robots),
            format!("zombies {}", self.zombies),
            format!("oldest_days {}", self.oldest_days),
            format!("zoodex {}/{}", zoodex.0, zoodex.1),
        ]
        .join("\n")
    }

    /// The card's lines, each with its emoji (for the text card) apart
    /// from the words (the picture card has no emoji). With `share`, no
    /// process name appears, only species.
    pub fn lines(&self, share: bool) -> Vec<(&'static str, String)> {
        let mut lines = Vec::new();
        let mut head = vec![plural(self.creatures, "creature", "creatures")];
        if self.zombies > 0 {
            head.push(plural(self.zombies, "zombie", "zombies"));
        }
        if self.orphans > 0 {
            head.push(plural(self.orphans, "orphan", "orphans"));
        }
        lines.push(("", head.join(" · ")));
        if let Some((name, bytes)) = &self.kaiju {
            lines.push(match share {
                false => ("🐉", format!("Kaiju: {name} ({})", gb(*bytes))),
                true => ("🐉", format!("Kaiju ({})", gb(*bytes))),
            });
        }
        if let Some((name, heads, bytes)) = &self.hydra {
            lines.push(match share {
                false => (
                    "🐍",
                    format!("Hydra: {name} ({heads} heads, {})", gb(*bytes)),
                ),
                true => ("🐍", format!("Hydra ({heads} heads, {})", gb(*bytes))),
            });
        }
        let mut tail = Vec::new();
        if self.shinies > 0 {
            tail.push(("✨", plural(self.shinies, "shiny one", "shiny ones")));
        }
        if self.robots > 0 {
            tail.push(("🤖", plural(self.robots, "coding robot", "coding robots")));
        }
        if self.daemons > 0 {
            tail.push(("😈", plural(self.daemons, "daemon", "daemons")));
        }
        tail.push(("💤", format!("{} asleep", self.asleep)));
        lines.extend(tail);
        lines
    }

    /// The text card. `date` is shown as given (e.g. "2026-11-29").
    pub fn text(&self, date: &str, share: bool) -> String {
        let mut out = vec![format!("🦁 my proczoo — {date}")];
        let lines = self.lines(share);
        let (head, rest) = lines.split_first().expect("head line");
        out.push(if self.zombies > 0 {
            format!("{} 🧟", head.1)
        } else {
            head.1.clone()
        });
        let (big, small): (Vec<_>, Vec<_>) =
            rest.iter().partition(|(e, _)| *e == "🐉" || *e == "🐍");
        out.extend(big.iter().map(|(e, l)| format!("{e} {l}")));
        out.push(
            small
                .iter()
                .map(|(e, l)| format!("{e} {l}"))
                .collect::<Vec<_>>()
                .join(" · "),
        );
        out.join("\n")
    }
}

/// The census card. `date` is shown as given (e.g. "2026-11-29").
pub fn text(state: &ZooState, date: &str) -> String {
    Census::of(state, 0).text(date, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{Build, proc};
    use crate::{Rules, Zoo};
    use proczoo_core::{ProcState, ProcessSnapshot};

    #[test]
    fn census_card() {
        let snap = ProcessSnapshot {
            processes: vec![
                proc(1, 0, "launchd").user(false),
                proc(10, 1, "ollama").rss_mb(22_000),
                proc(20, 1, "Google Chrome")
                    .bundle("Google Chrome")
                    .rss_mb(4000),
                proc(21, 20, "Google Chrome Helper")
                    .bundle("Google Chrome")
                    .rss_mb(2000),
                proc(30, 1, "node").script("claude"),
                proc(40, 1, "sleep").state(ProcState::Zombie),
                proc(50, 1, "mds").user(false),
            ],
            ..Default::default()
        };
        let mut zoo = Zoo::new(Rules::builtin());
        let card = text(&zoo.update(&snap, &[], 10), "2026-11-29");
        assert_eq!(
            card,
            "🦁 my proczoo — 2026-11-29\n\
             6 creatures · 1 zombie 🧟\n\
             🐉 Kaiju: ollama (21.5 GB)\n\
             🐍 Hydra: Google Chrome (2 heads, 5.9 GB)\n\
             🤖 1 coding robot · 😈 1 daemon · 💤 5 asleep"
        );
        let shared = Census::of(&zoo.update(&snap, &[], 10), 0).text("2026-11-29", true);
        assert!(
            !shared.contains("ollama") && !shared.contains("Chrome"),
            "{shared}"
        );
        assert!(shared.contains("Kaiju (21.5 GB)"), "{shared}");
        assert_eq!(
            short("a-very-long-process-name-indeed"),
            "a-very-long-process-nam…"
        );
    }
}
