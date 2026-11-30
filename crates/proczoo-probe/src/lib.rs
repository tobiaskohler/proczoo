//! `probe`: OS → [`ProcessSnapshot`].
//!
//! The only crate (besides the binary, for signals) that touches OS APIs.
//! Paths and arguments are read here and reduced to [`SafeName`]s before
//! anything leaves the crate: the bundle name from the executable path, and
//! for interpreters one sanitised token (the script's file name).
//!
//! Cost control: CPU and memory are refreshed every time; the executable
//! path, the owning user and (for interpreters only) the command line are
//! read once per process.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use proczoo_core::{ProcId, ProcState, ProcessInfo, ProcessSnapshot, SafeName};
use sysinfo::{Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind};

pub use proczoo_core::{Event, diff};

pub mod kill;
pub mod ps;
pub mod reader;

/// Executables whose real identity is the script they run.
const INTERPRETERS: &[&str] = &[
    "node", "python", "python3", "bun", "deno", "ruby", "perl", "java", "dotnet",
];

/// What we remember per process so expensive lookups happen once.
#[derive(Debug, Clone)]
struct Cached {
    bundle: Option<SafeName>,
    script: Option<SafeName>,
    own_user: bool,
}

/// Reads the process table. Keep one `Probe` alive: CPU usage is computed
/// between two refreshes.
pub struct Probe {
    sys: System,
    own_uid: Option<sysinfo::Uid>,
    own_pid: Option<Pid>,
    cache: HashMap<ProcId, Cached>,
    /// Start times seen so far, by pid (a zombie keeps its identity).
    starts: HashMap<u32, u64>,
    /// macOS: states from `ps`, refreshed every few seconds.
    ps_rows: Vec<ps::Row>,
    ps_taken_ms: u64,
    /// CPU time bookkeeping per process: (accumulated CPU ms, read at ms,
    /// last percentage). We compute CPU usage ourselves, because with partial
    /// refreshes sysinfo's own figure is 0 for skipped processes and inflated
    /// for the rest on the next full refresh.
    cpu: HashMap<ProcId, (u64, u64, f32)>,
}

/// How often `ps` is consulted on macOS (about once per full refresh).
const PS_INTERVAL_MS: u64 = 4500;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn map_status(s: ProcessStatus) -> ProcState {
    match s {
        ProcessStatus::Run => ProcState::Running,
        ProcessStatus::Sleep
        | ProcessStatus::Parked
        | ProcessStatus::Wakekill
        | ProcessStatus::Waking => ProcState::Sleeping,
        ProcessStatus::Idle => ProcState::Idle,
        ProcessStatus::Zombie | ProcessStatus::Dead => ProcState::Zombie,
        ProcessStatus::Stop | ProcessStatus::Tracing => ProcState::Stopped,
        ProcessStatus::UninterruptibleDiskSleep | ProcessStatus::LockBlocked => {
            ProcState::Uninterruptible
        }
        _ => ProcState::Unknown,
    }
}

/// The outermost `X.app` directory in a path, as "X".
pub fn bundle_name(exe: &Path) -> Option<SafeName> {
    exe.components().find_map(|c| {
        let s = c.as_os_str().to_str()?;
        s.strip_suffix(".app")
            .filter(|n| !n.is_empty())
            .map(SafeName::new)
    })
}

/// For an interpreter's command line, the file name of the first argument
/// that is not an option (e.g. `node /opt/x/claude --foo` → "claude").
pub fn script_token(cmd: &[impl AsRef<OsStr>]) -> Option<SafeName> {
    cmd.iter()
        .skip(1)
        .filter_map(|a| a.as_ref().to_str())
        .find(|a| !a.starts_with('-') && !a.is_empty())
        .map(SafeName::new)
        .filter(|n| !n.is_empty())
}

fn is_interpreter(name: &str) -> bool {
    let base = name.trim_end_matches(".exe");
    INTERPRETERS
        .iter()
        .any(|i| base == *i || base.starts_with(&format!("{i}3.")))
}

/// CPU percent of one process: CPU time used since its last reading, over
/// the wall time in between. Processes not refreshed this time keep their
/// last figure.
fn cpu_percent(
    book: &mut HashMap<ProcId, (u64, u64, f32)>,
    id: ProcId,
    p: &sysinfo::Process,
    refreshed: bool,
    now: u64,
) -> f32 {
    let acc = p.accumulated_cpu_time();
    match book.get(&id).copied() {
        Some((_, _, pct)) if !refreshed => pct,
        Some((prev, at, _)) if now > at => {
            let pct = acc.saturating_sub(prev) as f32 / (now - at) as f32 * 100.0;
            book.insert(id, (acc, now, pct));
            pct
        }
        Some((_, _, pct)) => pct,
        None => {
            let pct = p.cpu_usage();
            book.insert(id, (acc, now, pct));
            pct
        }
    }
}

impl Probe {
    /// Creates a probe and takes a first reading (needed for CPU usage).
    pub fn new() -> anyhow::Result<Self> {
        let mut sys = System::new()?;
        let own_pid = sysinfo::get_current_pid().ok();
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, Self::kind());
        let own_uid = own_pid
            .and_then(|p| sys.process(p))
            .and_then(|p| p.user_id().cloned());
        Ok(Probe {
            sys,
            own_uid,
            own_pid,
            cache: HashMap::new(),
            starts: HashMap::new(),
            ps_rows: Vec::new(),
            ps_taken_ms: 0,
            cpu: HashMap::new(),
        })
    }

    fn kind() -> ProcessRefreshKind {
        ProcessRefreshKind::nothing()
            .with_cpu()
            .with_memory()
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_user(UpdateKind::OnlyIfNotSet)
            .without_tasks()
    }

    /// pid of this proczoo process.
    pub fn own_pid(&self) -> Option<u32> {
        self.own_pid.map(|p| p.as_u32())
    }

    /// Refreshes every process and returns the snapshot (finds births and deaths).
    pub fn snapshot(&mut self) -> ProcessSnapshot {
        self.sys
            .refresh_processes_specifics(ProcessesToUpdate::All, true, Self::kind());
        self.build(None)
    }

    /// Cheap refresh: only the given processes get new CPU and memory
    /// numbers; everything else keeps its last values. Births and deaths are
    /// only noticed by [`Probe::snapshot`].
    pub fn snapshot_partial(&mut self, pids: &[u32]) -> ProcessSnapshot {
        let pids: Vec<Pid> = pids.iter().map(|&p| Pid::from_u32(p)).collect();
        self.sys
            .refresh_processes_specifics(ProcessesToUpdate::Some(&pids), false, Self::kind());
        let refreshed: HashSet<u32> = pids.iter().map(|p| p.as_u32()).collect();
        self.build(Some(&refreshed))
    }

    fn build(&mut self, refreshed: Option<&HashSet<u32>>) -> ProcessSnapshot {
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();

        // Command lines only for interpreters we have not seen yet.
        let need_cmd: Vec<Pid> = self
            .sys
            .processes()
            .iter()
            .filter(|(pid, p)| {
                let id = ProcId {
                    pid: pid.as_u32(),
                    start_time: p.start_time(),
                };
                !self.cache.contains_key(&id) && is_interpreter(&p.name().to_string_lossy())
            })
            .map(|(pid, _)| *pid)
            .collect();
        if !need_cmd.is_empty() {
            self.sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&need_cmd),
                false,
                ProcessRefreshKind::nothing().with_cmd(UpdateKind::OnlyIfNotSet),
            );
        }

        let mut seen = HashSet::new();
        let now = now_ms();
        let mut processes = Vec::with_capacity(self.sys.processes().len());
        for (pid, p) in self.sys.processes() {
            if p.thread_kind().is_some() {
                continue; // Linux threads and kernel threads are not creatures.
            }
            let id = ProcId {
                pid: pid.as_u32(),
                start_time: p.start_time(),
            };
            seen.insert(id);
            let own_uid = &self.own_uid;
            let cached = self.cache.entry(id).or_insert_with(|| Cached {
                bundle: p.exe().and_then(bundle_name),
                script: if is_interpreter(&p.name().to_string_lossy()) {
                    script_token(p.cmd())
                } else {
                    None
                },
                own_user: own_uid.is_some() && p.user_id() == own_uid.as_ref(),
            });
            // Prefer the executable's file name: process names can be truncated
            // (15 characters on Linux).
            let name = p
                .exe()
                .and_then(|e| e.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| p.name().to_string_lossy().into_owned());
            processes.push(ProcessInfo {
                id,
                parent: p.parent().map(|pp| pp.as_u32()),
                name: SafeName::new(&name),
                bundle: cached.bundle.clone(),
                script: cached.script.clone(),
                state: map_status(p.status()),
                rss_bytes: p.memory(),
                cpu_percent: 0.0,
                is_own_user: cached.own_user,
            });
            let fresh = refreshed.is_none_or(|r| r.contains(&pid.as_u32()));
            let pct = cpu_percent(&mut self.cpu, id, p, fresh, now);
            if let Some(last) = processes.last_mut() {
                last.cpu_percent = pct;
            }
        }
        self.cache.retain(|id, _| seen.contains(id));
        self.cpu.retain(|id, _| seen.contains(id));
        self.apply_ps(&mut processes);
        self.starts = processes
            .iter()
            .map(|p| (p.id.pid, p.id.start_time))
            .collect();
        processes.sort_by_key(|p| p.id);
        ProcessSnapshot {
            taken_at_ms: now_ms(),
            processes,
            total_memory_bytes: self.sys.total_memory(),
            used_memory_bytes: self.sys.used_memory(),
            used_swap_bytes: self.sys.used_swap(),
            global_cpu_percent: self.sys.global_cpu_usage(),
        }
    }
}

impl Probe {
    /// macOS: sysinfo drops zombies (it cannot read their executable path) and
    /// reports no state for many processes. `ps` knows both.
    fn apply_ps(&mut self, processes: &mut Vec<ProcessInfo>) {
        if !cfg!(target_os = "macos") {
            return;
        }
        let now = now_ms();
        if now.saturating_sub(self.ps_taken_ms) >= PS_INTERVAL_MS {
            if let Some(rows) = ps::read() {
                self.ps_rows = rows;
            }
            self.ps_taken_ms = now;
        }
        ps::merge(processes, &self.ps_rows, &self.starts, now / 1000);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_is_the_outermost_app() {
        let p = Path::new(
            "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Helpers/Google Chrome Helper (Renderer).app/Contents/MacOS/Google Chrome Helper (Renderer)",
        );
        assert_eq!(bundle_name(p).unwrap().as_str(), "Google Chrome");
        assert_eq!(bundle_name(Path::new("/usr/bin/zsh")), None);
    }

    #[test]
    fn script_token_is_one_file_name() {
        let cmd = [
            "node",
            "--max-old-space-size=4096",
            "/opt/homebrew/lib/node_modules/@x/claude-code/cli.js",
            "--secret",
            "token",
        ];
        assert_eq!(script_token(&cmd).unwrap().as_str(), "cli.js");
        assert_eq!(script_token(&["python3"]), None);
    }

    #[test]
    fn interpreters() {
        assert!(is_interpreter("node"));
        assert!(is_interpreter("python3.12"));
        assert!(is_interpreter("node.exe"));
        assert!(!is_interpreter("nodemon"));
    }

    #[test]
    fn live_snapshot_sees_this_process() {
        let mut probe = Probe::new().unwrap();
        let snap = probe.snapshot();
        let me = probe.own_pid().unwrap();
        let mine = snap
            .processes
            .iter()
            .find(|p| p.id.pid == me)
            .expect("own process listed");
        assert!(mine.is_own_user);
        assert!(mine.rss_bytes > 0);
    }
}
