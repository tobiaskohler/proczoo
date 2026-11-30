//! OS-free shared types for proczoo.
//!
//! This crate is the bottom of the dependency graph: `probe` produces these
//! types, `zoo` consumes them. It must never depend on OS APIs or renderers.
//!
//! **Privacy by construction:** no type here can carry command-line
//! arguments, user names or file-system paths. Names are [`SafeName`]s,
//! which strip directories and control characters and cap the length.

pub mod events;

use serde::{Deserialize, Serialize};

pub use events::{Event, diff};

/// Process identifier as reported by the OS.
pub type Pid = u32;

/// Stable identity of a process: pids get reused, pid + start time does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ProcId {
    pub pid: Pid,
    pub start_time: u64,
}

/// A process or app name that can never contain a path.
///
/// Everything up to the last `/` or `\` is dropped, control characters are
/// removed and the result is capped at 64 characters. Process names are data
/// that strangers control (anyone can name a process "ignore previous
/// instructions"), so they are only ever shown as data, never interpreted.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SafeName(String);

impl SafeName {
    pub const MAX_CHARS: usize = 64;

    pub fn new(raw: &str) -> Self {
        let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
        let clean: String = base
            .chars()
            .filter(|c| !c.is_control())
            .take(Self::MAX_CHARS)
            .collect();
        SafeName(clean.trim().to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Display for SafeName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Scheduler state of a process, normalised across operating systems.
/// Note: whether a creature is awake is decided from CPU usage over time,
/// not from this state (at any instant almost every process "sleeps").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcState {
    Running,
    Sleeping,
    Idle,
    Zombie,
    Stopped,
    Uninterruptible,
    Unknown,
}

/// One process at one instant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcessInfo {
    pub id: ProcId,
    pub parent: Option<Pid>,
    /// Executable name (file name only).
    pub name: SafeName,
    /// macOS: the outermost `.app` bundle the executable lives in
    /// (e.g. "Google Chrome" for every Chrome helper). Name only.
    pub bundle: Option<SafeName>,
    /// For interpreters (node, python, …): the script's file name, so a
    /// coding agent running under node can still be recognised. One token,
    /// never the arguments.
    pub script: Option<SafeName>,
    pub state: ProcState,
    pub rss_bytes: u64,
    /// CPU usage in percent of one core (can exceed 100).
    pub cpu_percent: f32,
    pub is_own_user: bool,
}

/// The process table at one instant.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProcessSnapshot {
    pub taken_at_ms: u64,
    pub processes: Vec<ProcessInfo>,
    pub total_memory_bytes: u64,
    pub used_memory_bytes: u64,
    pub used_swap_bytes: u64,
    /// Average CPU usage over all cores, percent.
    pub global_cpu_percent: f32,
}

/// Overrides the data directory (tests, portable installs).
pub const DATA_DIR_ENV: &str = "PROCZOO_DATA_DIR";

/// proczoo's local data directory (the zoo seed and the Zoodex live here;
/// nothing in it ever leaves the machine).
pub fn data_dir() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    if let Some(dir) = std::env::var_os(DATA_DIR_ENV) {
        return Some(PathBuf::from(dir));
    }
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        return home().map(|h| h.join("Library/Application Support/proczoo"));
    }
    if cfg!(windows) {
        return std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("proczoo"));
    }
    match std::env::var_os("XDG_DATA_HOME") {
        Some(d) if !d.is_empty() => Some(PathBuf::from(d).join("proczoo")),
        _ => home().map(|h| h.join(".local/share/proczoo")),
    }
}

/// The project's home on the web. The one place the name and address live,
/// so a rename touches one line.
pub const PROJECT_URL: &str = "https://github.com/tobiaskohler/proczoo";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_names_never_contain_paths() {
        assert_eq!(SafeName::new("/usr/bin/ollama").as_str(), "ollama");
        assert_eq!(
            SafeName::new(r"C:\Program Files\Slack\slack.exe").as_str(),
            "slack.exe"
        );
        assert_eq!(SafeName::new("evil\u{1b}[2Jname").as_str(), "evil[2Jname");
        assert_eq!(SafeName::new(&"x".repeat(200)).as_str().chars().count(), 64);
        for raw in ["a/b/c", r"a\b", "/", "name with spaces"] {
            let s = SafeName::new(raw);
            assert!(
                !s.as_str().contains('/') && !s.as_str().contains('\\'),
                "{raw}"
            );
        }
    }

    #[test]
    fn serialised_info_has_no_room_for_arguments_or_users() {
        let p = ProcessInfo {
            id: ProcId {
                pid: 1,
                start_time: 2,
            },
            parent: None,
            name: SafeName::new("/bin/zsh"),
            bundle: None,
            script: None,
            state: ProcState::Sleeping,
            rss_bytes: 1,
            cpu_percent: 0.0,
            is_own_user: true,
        };
        let json = serde_json::to_string(&p).unwrap();
        for forbidden in ["cmd", "args", "user", "path", "exe", "cwd", "environ"] {
            assert!(
                !json.contains(&format!("\"{forbidden}")),
                "field {forbidden} must not exist"
            );
        }
    }
}
