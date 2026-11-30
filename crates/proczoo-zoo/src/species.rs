//! Species rules (`assets/species.toml`): which process becomes which creature.

use anyhow::{Context, Result, bail};
use proczoo_core::ProcessInfo;
use serde::Deserialize;

/// How processes of one species are combined into creatures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    /// One creature per app (bundle or same-species parent chain).
    App,
    /// The process plus its descendants form one creature.
    Agent,
    /// Every process is its own creature.
    Single,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub species: String,
    pub group: Group,
    #[serde(default)]
    pub names: Vec<String>,
    #[serde(default)]
    pub prefixes: Vec<String>,
    #[serde(default)]
    pub bundles: Vec<String>,
    #[serde(default)]
    pub scripts: Vec<String>,
    /// A developer tool: when a coding agent runs it, it is the agent's
    /// helper, not a creature of its own.
    #[serde(default)]
    pub tool: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    rule: Vec<Rule>,
}

/// The built-in rules.
pub const BUILTIN: &str = include_str!("../../../assets/species.toml");

/// Species for processes no rule matches.
pub const CRITTER: &str = "critter";
/// Species for other users' processes (system services).
pub const DAEMON: &str = "daemon";
/// Species of PID 1.
pub const GRANDMA: &str = "oma_init";

/// Parsed rules plus the fixed fallbacks.
#[derive(Debug, Clone)]
pub struct Rules {
    rules: Vec<Rule>,
}

fn norm(s: &str) -> String {
    s.trim_end_matches(".exe").to_lowercase()
}

/// The result of classifying one process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Class {
    pub species: String,
    pub group: Group,
    /// Runs under a coding agent as its helper (see [`Rule::tool`]).
    pub tool: bool,
    /// Recognised by its app bundle (Docker.app), not by its name.
    pub by_bundle: bool,
}

/// A background service running under the user's own account (macOS
/// agents like `mediaanalysisd`, `sharingd`, `cloudd`): started by init /
/// launchd itself, a plain lowercase name ending in "d", not part of an app
/// bundle. Tools like `esbuild` or `chmod` run under a shell, not init.
fn looks_like_service(p: &ProcessInfo) -> bool {
    let n = p.name.as_str();
    p.parent == Some(1)
        && p.bundle.is_none()
        && p.script.is_none()
        && n.len() >= 5
        && n.ends_with('d')
        && n.starts_with(|c: char| c.is_ascii_lowercase())
        && n.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

impl Rules {
    pub fn parse(text: &str) -> Result<Self> {
        let file: File = toml::from_str(text).context("species.toml")?;
        for r in &file.rule {
            if r.names.is_empty()
                && r.prefixes.is_empty()
                && r.bundles.is_empty()
                && r.scripts.is_empty()
            {
                bail!("species.toml: a rule for {:?} matches nothing", r.species);
            }
        }
        Ok(Rules { rules: file.rule })
    }

    pub fn builtin() -> Self {
        Self::parse(BUILTIN).expect("built-in species.toml is valid (tested)")
    }

    /// Every species a process can become (rule species and the fallbacks).
    pub fn species_ids(&self) -> impl Iterator<Item = &str> {
        self.rules
            .iter()
            .map(|r| r.species.as_str())
            .chain([CRITTER, DAEMON, GRANDMA])
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// Classifies one process. Precedence: PID 1, bundle, script, name,
    /// prefix (each in file order), then system service, then critter.
    pub fn classify(&self, p: &ProcessInfo) -> Class {
        if p.id.pid == 1 {
            return Class {
                species: GRANDMA.into(),
                group: Group::Single,
                tool: false,
                by_bundle: false,
            };
        }
        let hit = |r: &Rule| Class {
            species: r.species.clone(),
            group: r.group,
            tool: r.tool,
            by_bundle: false,
        };
        if let Some(b) = &p.bundle {
            let b = b.as_str().to_lowercase();
            if let Some(r) = self
                .rules
                .iter()
                .find(|r| r.bundles.iter().any(|x| x.to_lowercase() == b))
            {
                return Class {
                    by_bundle: true,
                    ..hit(r)
                };
            }
        }
        if let Some(s) = &p.script {
            let s = norm(s.as_str());
            if let Some(r) = self
                .rules
                .iter()
                .find(|r| r.scripts.iter().any(|x| norm(x) == s))
            {
                return hit(r);
            }
        }
        let n = norm(p.name.as_str());
        if let Some(r) = self
            .rules
            .iter()
            .find(|r| r.names.iter().any(|x| norm(x) == n))
        {
            return hit(r);
        }
        if let Some(r) = self
            .rules
            .iter()
            .find(|r| r.prefixes.iter().any(|x| n.starts_with(&x.to_lowercase())))
        {
            return hit(r);
        }
        if !p.is_own_user || looks_like_service(p) {
            return Class {
                species: DAEMON.into(),
                group: Group::Single,
                tool: false,
                by_bundle: false,
            };
        }
        Class {
            species: CRITTER.into(),
            group: Group::Single,
            tool: true,
            by_bundle: false,
        }
    }

    /// Why [`Rules::classify`] chose what it chose, in plain words.
    pub fn why(&self, p: &ProcessInfo) -> &'static str {
        if p.id.pid == 1 {
            return "it is process 1, the ancestor of all others";
        }
        if let Some(b) = &p.bundle {
            let b = b.as_str().to_lowercase();
            if self
                .rules
                .iter()
                .any(|r| r.bundles.iter().any(|x| x.to_lowercase() == b))
            {
                return "its app is on the species list";
            }
        }
        if let Some(sc) = &p.script {
            let sc = norm(sc.as_str());
            if self
                .rules
                .iter()
                .any(|r| r.scripts.iter().any(|x| norm(x) == sc))
            {
                return "the script it runs is a known coding agent";
            }
        }
        let n = norm(p.name.as_str());
        if self
            .rules
            .iter()
            .any(|r| r.names.iter().any(|x| norm(x) == n))
        {
            return "its name is on the species list";
        }
        if self
            .rules
            .iter()
            .any(|r| r.prefixes.iter().any(|x| n.starts_with(&x.to_lowercase())))
        {
            return "its name starts like one on the species list";
        }
        if !p.is_own_user {
            return "it belongs to another user or the system";
        }
        if looks_like_service(p) {
            return "its name ends in \"d\", the mark of a background service";
        }
        "nothing special about it: a regular program"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{Build, proc};

    #[test]
    fn user_services_are_daemons() {
        let r = Rules::builtin();
        for n in ["mediaanalysisd", "sharingd", "cloudd", "gvfsd"] {
            assert_eq!(r.classify(&proc(9, 1, n)).species, DAEMON, "{n}");
        }
        for n in ["Finder", "vim", "lld", "Upload Tool", "speedtest"] {
            assert_eq!(r.classify(&proc(9, 1, n)).species, CRITTER, "{n}");
        }
        assert_eq!(
            r.classify(&proc(9, 1, "helperd").bundle("Some App"))
                .species,
            CRITTER,
            "part of an app"
        );
        for n in ["esbuild", "chmod", "cloudd"] {
            assert_eq!(
                r.classify(&proc(9, 40, n)).species,
                CRITTER,
                "{n} under a shell is a tool"
            );
        }
    }

    #[test]
    fn builtin_rules_parse() {
        let r = Rules::builtin();
        assert!(r.rules().len() >= 4);
    }

    #[test]
    fn precedence() {
        let r = Rules::builtin();
        let cls = |p: &ProcessInfo| r.classify(p).species;
        // PID 1 beats everything.
        assert_eq!(cls(&proc(1, 0, "launchd").user(false)), "oma_init");
        // Bundle beats name: a Chrome helper is a hydra head.
        assert_eq!(
            cls(&proc(10, 1, "Google Chrome Helper (Renderer)").bundle("Google Chrome")),
            "hydra"
        );
        // Script beats name: node running claude is an agent.
        assert_eq!(cls(&proc(11, 1, "node").script("claude")), "robot");
        assert_eq!(cls(&proc(12, 1, "node")), "raccoon");
        // Names are case-insensitive and ignore .exe.
        assert_eq!(cls(&proc(13, 1, "Ollama.exe")), "kaiju");
        // Other users' unmatched processes are daemons; ours are critters.
        assert_eq!(cls(&proc(14, 1, "mds").user(false)), "daemon");
        assert_eq!(cls(&proc(15, 1, "zsh")), "critter");
        // A browser run by another user is still a hydra (rule before daemon).
        assert_eq!(cls(&proc(16, 1, "firefox").user(false)), "hydra");
    }

    /// The developer-tool species: what becomes what, by name, bundle and
    /// owner (the process names these programs use).
    #[test]
    fn developer_tools() {
        let r = Rules::builtin();
        let cls = |p: &ProcessInfo| r.classify(p);
        let table = [
            (proc(20, 1, "python3.12"), "snake"),
            (proc(21, 1, "Python"), "snake"),
            (proc(22, 1, "uvicorn"), "snake"),
            (proc(23, 1, "postgres").user(false), "elephant"),
            (proc(24, 1, "mysqld").user(false), "elephant"),
            (proc(25, 1, "redis-server"), "elephant"),
            (proc(26, 1, "dockerd").user(false), "whale"),
            (proc(27, 1, "com.docker.backend").bundle("Docker"), "whale"),
            (proc(28, 1, "colima"), "whale"),
            (proc(29, 1, "node"), "raccoon"),
            (proc(30, 1, "bun"), "raccoon"),
            (proc(31, 1, "java"), "mammoth"),
            (proc(32, 1, "rust-analyzer"), "crab"),
            (proc(33, 1, "cargo"), "crab"),
            // Still what they were.
            (proc(34, 1, "node").script("claude"), "robot"),
            (proc(35, 1, "Code Helper").bundle("Code"), "hydra"),
            (proc(36, 1, "ollama"), "kaiju"),
            (proc(37, 1, "pythonista"), "critter"),
        ];
        for (p, want) in table {
            assert_eq!(cls(&p).species, want, "{}", p.name.as_str());
        }
        assert!(cls(&proc(38, 1, "python3")).tool && !cls(&proc(39, 1, "ollama")).tool);
    }

    #[test]
    fn rejects_empty_rules() {
        assert!(Rules::parse("[[rule]]\nspecies = \"x\"\ngroup = \"single\"\n").is_err());
    }
}
