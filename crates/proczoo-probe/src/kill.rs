//! Ending processes, safely.
//!
//! The rules (non-negotiable):
//! - only the user's own processes; never PID 0/1, never proczoo itself or
//!   the shell it runs in, never system processes (a blocklist per OS),
//!   never a zombie (there is nothing left to end);
//! - first a polite request (SIGTERM; on Windows `taskkill` without force)
//!   after a confirmation showing name, PID and memory, default "No";
//! - force (SIGKILL) only if the process is still there after 3 seconds,
//!   and only after a second confirmation;
//! - for a hydra, only one head by default; the whole app only after an
//!   explicit confirmation listing every process;
//! - right before every signal the identity (PID *and* start time) is
//!   checked again, so a recycled PID is never hit;
//! - `--read-only` turns all of this off.
//!
//! The flow is a small state machine over a [`Signaller`], so tests drive
//! it with a fake and never signal a real process.

use std::fmt;

use proczoo_core::{ProcId, SafeName};

/// How long the polite request gets before force is offered.
pub const GRACE_MS: u64 = 3000;

/// Processes that are never ended, per OS (executable names).
pub const BLOCKLIST_MACOS: &[&str] = &[
    "kernel_task",
    "launchd",
    "WindowServer",
    "loginwindow",
    "logd",
    "mds",
    "mds_stores",
    "mdworker",
    "opendirectoryd",
    "securityd",
    "coreaudiod",
    "configd",
    "distnoted",
    "UserEventAgent",
    "cfprefsd",
    "syslogd",
    "hidd",
    "powerd",
    "notifyd",
    "trustd",
    "Dock",
    "SystemUIServer",
    "ControlCenter",
    "NotificationCenter",
    "coreservicesd",
    "fseventsd",
    "diskarbitrationd",
    "runningboardd",
    "tccd",
    "sharingd",
    "bluetoothd",
    "airportd",
];
pub const BLOCKLIST_LINUX: &[&str] = &[
    "systemd",
    "init",
    "kthreadd",
    "Xorg",
    "Xwayland",
    "gnome-shell",
    "plasmashell",
    "kwin_x11",
    "kwin_wayland",
    "mutter",
    "sddm",
    "gdm",
    "gdm3",
    "lightdm",
    "dbus-daemon",
    "dbus-broker",
    "systemd-logind",
    "systemd-journald",
    "systemd-udevd",
    "pipewire",
    "wireplumber",
    "pulseaudio",
    "sshd",
    "login",
    "agetty",
    "polkitd",
    "NetworkManager",
];
pub const BLOCKLIST_WINDOWS: &[&str] = &[
    "System",
    "Idle",
    "Registry",
    "MemCompression",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "svchost.exe",
    "explorer.exe",
    "dwm.exe",
    "fontdrvhost.exe",
    "sihost.exe",
    "ctfmon.exe",
    "conhost.exe",
    "WindowsTerminal.exe",
];

/// Which OS's blocklist applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    MacOs,
    Linux,
    Windows,
}

impl Os {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Os::MacOs
        } else if cfg!(windows) {
            Os::Windows
        } else {
            Os::Linux
        }
    }

    fn blocklist(self) -> &'static [&'static str] {
        match self {
            Os::MacOs => BLOCKLIST_MACOS,
            Os::Linux => BLOCKLIST_LINUX,
            Os::Windows => BLOCKLIST_WINDOWS,
        }
    }
}

/// One process that might be ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub id: ProcId,
    pub name: SafeName,
    pub rss_bytes: u64,
    pub own_user: bool,
    pub zombie: bool,
}

/// What proczoo knows about itself when deciding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guard {
    pub read_only: bool,
    /// The demo zoo: nothing in it is real.
    pub demo: bool,
    pub os: Os,
    /// proczoo itself and every ancestor (the shell, the terminal …).
    pub protected: Vec<u32>,
}

/// Why a process may not be ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Demo,
    ReadOnly,
    NotYours,
    Init,
    Itself,
    System,
    Zombie,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Refusal::Demo => "this is the demo zoo: nothing in it is real",
            Refusal::ReadOnly => "proczoo runs read-only (--read-only): ending processes is off",
            Refusal::NotYours => "it belongs to another user or the system",
            Refusal::Init => "that is Grandma Init: the system needs her",
            Refusal::Itself => "that is proczoo itself, or the shell it runs in",
            Refusal::System => "it is part of the operating system",
            Refusal::Zombie => "a zombie has already ended; only its parent can collect it",
        })
    }
}

impl Guard {
    /// Whether this process may be ended at all.
    pub fn check(&self, t: &Target) -> Result<(), Refusal> {
        if self.demo {
            return Err(Refusal::Demo);
        }
        if self.read_only {
            return Err(Refusal::ReadOnly);
        }
        if t.id.pid <= 1 {
            return Err(Refusal::Init);
        }
        if self.protected.contains(&t.id.pid) {
            return Err(Refusal::Itself);
        }
        if t.zombie {
            return Err(Refusal::Zombie);
        }
        if !t.own_user {
            return Err(Refusal::NotYours);
        }
        let name = t.name.as_str();
        let blocked = self.os.blocklist().iter().any(|b| {
            if self.os == Os::Windows {
                b.eq_ignore_ascii_case(name)
            } else {
                *b == name
            }
        });
        if blocked {
            return Err(Refusal::System);
        }
        Ok(())
    }
}

/// The two signals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// Please end (SIGTERM; Windows: taskkill without /F).
    Term,
    /// End now (SIGKILL; Windows: TerminateProcess).
    Kill,
}

/// Sends signals. Implementations must check the identity themselves:
/// `send` refuses when the PID now belongs to another process.
pub trait Signaller {
    /// Whether exactly this process (PID and start time) still runs.
    fn alive(&mut self, id: ProcId) -> bool;
    /// Sends the signal if exactly this process still runs. Returns false
    /// if it was gone or the OS refused.
    fn send(&mut self, id: ProcId, signal: Signal) -> bool;
}

/// The real thing, through `sysinfo`.
pub struct SystemSignaller {
    sys: sysinfo::System,
}

impl SystemSignaller {
    pub fn new() -> Option<Self> {
        Some(SystemSignaller {
            sys: sysinfo::System::new().ok()?,
        })
    }
}

impl Signaller for SystemSignaller {
    fn alive(&mut self, id: ProcId) -> bool {
        let pid = sysinfo::Pid::from_u32(id.pid);
        self.sys.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::Some(&[pid]),
            true,
            sysinfo::ProcessRefreshKind::nothing(),
        );
        self.sys.process(pid).is_some_and(|p| {
            p.start_time() == id.start_time && p.status() != sysinfo::ProcessStatus::Zombie
        })
    }

    fn send(&mut self, id: ProcId, signal: Signal) -> bool {
        if !self.alive(id) {
            return false;
        }
        let pid = sysinfo::Pid::from_u32(id.pid);
        let Some(p) = self.sys.process(pid) else {
            return false;
        };
        match signal {
            Signal::Kill => p.kill_with(sysinfo::Signal::Kill).unwrap_or(false),
            Signal::Term => match p.kill_with(sysinfo::Signal::Term) {
                Some(sent) => sent,
                // Windows has no SIGTERM: ask the program to close, like
                // clicking its close button.
                None if cfg!(windows) => std::process::Command::new("taskkill")
                    .args(["/PID", &id.pid.to_string()])
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success()),
                None => false,
            },
        }
    }
}

/// Where the flow stands. Every question defaults to "No".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// May not be ended: shown, then closed.
    Refused(Refusal),
    /// "End NAME (pid, memory)?" For a hydra, `whole_app` lists the rest.
    AskTerm { whole_app: bool },
    /// Polite request sent; waiting to see whether they leave.
    Waiting { since_ms: u64 },
    /// Still there after the grace time: "Force it?"
    AskKill,
    /// Over.
    Done(Outcome),
}

/// How it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The user said no (or pressed anything but yes).
    Cancelled,
    /// They all left after the polite request.
    Ended,
    /// Force was used.
    Forced,
    /// Gone before anything was sent, or the PID now belongs to someone else.
    AlreadyGone,
    /// The OS refused (permissions).
    Failed,
}

/// A kill in progress: what is targeted and where the flow stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KillFlow {
    /// The process asked about by default (one head for a hydra).
    pub one: Target,
    /// For a hydra: every process of the app (the leader last).
    pub app: Vec<Target>,
    pub step: Step,
}

/// What the user answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Yes,
    /// For a hydra: switch to "the whole app" (still asks).
    WholeApp,
    /// Anything else, including Enter.
    No,
}

impl KillFlow {
    /// Starts a kill of a creature: `members` are its processes, the leader
    /// first. For a hydra (`heads`), only one head is the default: the
    /// heaviest that is not the leader. Anything else targets its leader.
    pub fn start(guard: &Guard, members: Vec<Target>, heads: bool) -> Option<Self> {
        let leader = members.first()?.clone();
        let one = members
            .iter()
            .skip(1)
            .filter(|t| heads && guard.check(t).is_ok())
            .max_by_key(|t| (t.rss_bytes, t.id))
            .cloned()
            .unwrap_or_else(|| leader.clone());
        let members = if heads { members } else { vec![leader.clone()] };
        let step = match guard.check(&one) {
            Ok(()) => Step::AskTerm { whole_app: false },
            Err(r) => Step::Refused(r),
        };
        let mut app: Vec<Target> = members.into_iter().skip(1).collect();
        app.push(leader);
        Some(KillFlow { one, app, step })
    }

    /// The processes the polite request goes to right now.
    pub fn targets(&self, guard: &Guard) -> Vec<&Target> {
        match self.step {
            Step::AskTerm { whole_app: true } => {
                self.app.iter().filter(|t| guard.check(t).is_ok()).collect()
            }
            _ => vec![&self.one],
        }
    }

    fn sent_to_app(&self) -> bool {
        self.app.len() > 1 && matches!(self.step, Step::AskTerm { whole_app: true })
    }

    /// The user's answer to the current question.
    pub fn answer(&mut self, guard: &Guard, sig: &mut dyn Signaller, a: Answer, now_ms: u64) {
        match (&self.step, a) {
            (Step::AskTerm { whole_app: false }, Answer::WholeApp) if self.app.len() > 1 => {
                self.step = Step::AskTerm { whole_app: true };
            }
            (Step::AskTerm { .. }, Answer::Yes) => {
                let whole = self.sent_to_app();
                let targets: Vec<Target> = self.targets(guard).into_iter().cloned().collect();
                // The guard is asked again right before signalling.
                let mut sent = 0;
                let mut gone = 0;
                for t in &targets {
                    if guard.check(t).is_err() {
                        continue;
                    }
                    if !sig.alive(t.id) {
                        gone += 1;
                    } else if sig.send(t.id, Signal::Term) {
                        sent += 1;
                    }
                }
                if whole {
                    // From now on the flow follows the whole app.
                    self.one = targets.last().cloned().unwrap_or(self.one.clone());
                    self.app = targets;
                } else {
                    self.app = vec![self.one.clone()];
                }
                self.step = match (sent, gone) {
                    (0, g) if g > 0 => Step::Done(Outcome::AlreadyGone),
                    (0, _) => Step::Done(Outcome::Failed),
                    _ => Step::Waiting { since_ms: now_ms },
                };
            }
            (Step::AskKill, Answer::Yes) => {
                let mut forced = false;
                for t in &self.app {
                    if guard.check(t).is_ok() && sig.send(t.id, Signal::Kill) {
                        forced = true;
                    }
                }
                self.step = Step::Done(if forced {
                    Outcome::Forced
                } else {
                    Outcome::AlreadyGone
                });
            }
            // Any key while waiting stops waiting (the request was sent).
            (Step::AskTerm { .. } | Step::AskKill | Step::Refused(_) | Step::Waiting { .. }, _) => {
                self.step = Step::Done(Outcome::Cancelled);
            }
            _ => {}
        }
    }

    /// Time passes: after the polite request, see who is still there.
    pub fn tick(&mut self, sig: &mut dyn Signaller, now_ms: u64) {
        if let Step::Waiting { since_ms } = self.step {
            let alive = self.app.iter().any(|t| sig.alive(t.id));
            if !alive {
                self.step = Step::Done(Outcome::Ended);
            } else if now_ms >= since_ms + GRACE_MS {
                self.app.retain(|t| sig.alive(t.id));
                self.step = Step::AskKill;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[derive(Default)]
    struct Fake {
        alive: HashSet<ProcId>,
        /// Processes that ignore SIGTERM.
        stubborn: HashSet<ProcId>,
        sent: Vec<(ProcId, Signal)>,
    }

    impl Signaller for Fake {
        fn alive(&mut self, id: ProcId) -> bool {
            self.alive.contains(&id)
        }
        fn send(&mut self, id: ProcId, signal: Signal) -> bool {
            if !self.alive.contains(&id) {
                return false;
            }
            self.sent.push((id, signal));
            if signal == Signal::Kill || !self.stubborn.contains(&id) {
                self.alive.remove(&id);
            }
            true
        }
    }

    fn id(pid: u32) -> ProcId {
        ProcId {
            pid,
            start_time: 100,
        }
    }

    fn t(pid: u32, name: &str, mb: u64) -> Target {
        Target {
            id: id(pid),
            name: SafeName::new(name),
            rss_bytes: mb << 20,
            own_user: true,
            zombie: false,
        }
    }

    fn guard() -> Guard {
        Guard {
            read_only: false,
            demo: false,
            os: Os::MacOs,
            protected: vec![4242, 4000],
        }
    }

    fn fake(pids: &[u32]) -> Fake {
        Fake {
            alive: pids.iter().map(|&p| id(p)).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn the_guard_refuses_what_it_must() {
        let g = guard();
        assert_eq!(g.check(&t(1, "launchd", 1)), Err(Refusal::Init));
        assert_eq!(g.check(&t(4242, "proczoo", 1)), Err(Refusal::Itself));
        assert_eq!(
            g.check(&t(4000, "zsh", 1)),
            Err(Refusal::Itself),
            "the shell proczoo runs in"
        );
        assert_eq!(g.check(&t(300, "WindowServer", 1)), Err(Refusal::System));
        assert_eq!(
            g.check(&Target {
                own_user: false,
                ..t(301, "nginx", 1)
            }),
            Err(Refusal::NotYours)
        );
        assert_eq!(
            g.check(&Target {
                zombie: true,
                ..t(302, "sleep", 1)
            }),
            Err(Refusal::Zombie)
        );
        assert_eq!(g.check(&t(303, "Slack", 1)), Ok(()));
        let demo = Guard {
            demo: true,
            ..guard()
        };
        assert_eq!(demo.check(&t(303, "Slack", 1)), Err(Refusal::Demo));
        let ro = Guard {
            read_only: true,
            ..guard()
        };
        assert_eq!(ro.check(&t(303, "Slack", 1)), Err(Refusal::ReadOnly));
        let win = Guard {
            os: Os::Windows,
            ..guard()
        };
        assert_eq!(win.check(&t(304, "SVCHOST.EXE", 1)), Err(Refusal::System));
        let linux = Guard {
            os: Os::Linux,
            ..guard()
        };
        assert_eq!(linux.check(&t(305, "systemd", 1)), Err(Refusal::System));
    }

    #[test]
    fn nothing_is_sent_without_a_yes_and_enter_means_no() {
        let g = guard();
        let mut f = fake(&[10]);
        let mut flow = KillFlow::start(&g, vec![t(10, "node", 300)], false).unwrap();
        assert_eq!(flow.step, Step::AskTerm { whole_app: false });
        flow.answer(&g, &mut f, Answer::No, 0);
        assert_eq!(flow.step, Step::Done(Outcome::Cancelled));
        assert!(f.sent.is_empty());
    }

    #[test]
    fn polite_first_force_only_after_three_seconds_and_a_second_yes() {
        let g = guard();
        let mut f = fake(&[10]);
        f.stubborn.insert(id(10));
        let mut flow = KillFlow::start(&g, vec![t(10, "node", 300)], false).unwrap();
        flow.answer(&g, &mut f, Answer::Yes, 1000);
        assert_eq!(f.sent, vec![(id(10), Signal::Term)]);
        flow.tick(&mut f, 2000);
        assert_eq!(flow.step, Step::Waiting { since_ms: 1000 }, "not yet");
        flow.tick(&mut f, 4000);
        assert_eq!(flow.step, Step::AskKill);
        flow.answer(&g, &mut f, Answer::No, 4100);
        assert_eq!(flow.step, Step::Done(Outcome::Cancelled));
        assert_eq!(f.sent.len(), 1, "no force without the second yes");

        let mut flow = KillFlow::start(&g, vec![t(10, "node", 300)], false).unwrap();
        flow.answer(&g, &mut f, Answer::Yes, 0);
        flow.tick(&mut f, GRACE_MS);
        flow.answer(&g, &mut f, Answer::Yes, GRACE_MS + 1);
        assert_eq!(flow.step, Step::Done(Outcome::Forced));
        assert_eq!(f.sent.last(), Some(&(id(10), Signal::Kill)));
    }

    #[test]
    fn a_polite_process_leaves_without_force() {
        let g = guard();
        let mut f = fake(&[10]);
        let mut flow = KillFlow::start(&g, vec![t(10, "node", 300)], false).unwrap();
        flow.answer(&g, &mut f, Answer::Yes, 0);
        flow.tick(&mut f, 500);
        assert_eq!(flow.step, Step::Done(Outcome::Ended));
        assert!(f.sent.iter().all(|(_, s)| *s == Signal::Term));
    }

    #[test]
    fn hydra_one_head_never_the_leader_whole_app_only_on_request() {
        let g = guard();
        let mut f = fake(&[20, 21, 22, 23]);
        let members = vec![
            t(20, "Firefox", 900),
            t(21, "plugin-container", 400),
            t(22, "plugin-container", 600),
            t(23, "plugin-container", 100),
        ];
        let mut flow = KillFlow::start(&g, members.clone(), true).unwrap();
        assert_eq!(
            flow.one.id,
            id(22),
            "the heaviest head, not the leader (900 MB)"
        );
        assert_eq!(flow.targets(&g).len(), 1);
        flow.answer(&g, &mut f, Answer::Yes, 0);
        assert_eq!(f.sent, vec![(id(22), Signal::Term)]);

        let mut f = fake(&[20, 21, 22, 23]);
        let mut flow = KillFlow::start(&g, members, true).unwrap();
        flow.answer(&g, &mut f, Answer::WholeApp, 0);
        assert_eq!(
            flow.step,
            Step::AskTerm { whole_app: true },
            "still a question"
        );
        assert!(f.sent.is_empty());
        assert_eq!(flow.targets(&g).len(), 4);
        flow.answer(&g, &mut f, Answer::Yes, 0);
        assert_eq!(f.sent.len(), 4);
        assert_eq!(f.sent.last().unwrap().0, id(20), "the leader goes last");
        flow.tick(&mut f, 10);
        assert_eq!(flow.step, Step::Done(Outcome::Ended));
    }

    #[test]
    fn a_recycled_pid_is_never_hit() {
        let g = guard();
        // PID 10 now belongs to a different process (other start time).
        let mut f = Fake {
            alive: [ProcId {
                pid: 10,
                start_time: 999,
            }]
            .into(),
            ..Default::default()
        };
        let mut flow = KillFlow::start(&g, vec![t(10, "node", 300)], false).unwrap();
        flow.answer(&g, &mut f, Answer::Yes, 0);
        assert_eq!(flow.step, Step::Done(Outcome::AlreadyGone));
        assert!(f.sent.is_empty());
    }

    #[test]
    fn a_robot_is_ended_as_a_whole_creature_not_a_helper() {
        let g = guard();
        let flow = KillFlow::start(&g, vec![t(30, "node", 300), t(31, "zsh", 900)], false).unwrap();
        assert_eq!(flow.one.id, id(30));
        assert_eq!(flow.app.len(), 1);
    }

    /// An app that is not a hydra (a database with its workers) ends its
    /// leader only; "the whole app" is not on offer.
    #[test]
    fn an_app_that_is_no_hydra_ends_its_leader_only() {
        let g = guard();
        let mut f = fake(&[40, 41, 42]);
        let members = vec![
            t(40, "postgres", 200),
            t(41, "postgres", 50),
            t(42, "postgres", 50),
        ];
        let mut flow = KillFlow::start(&g, members.clone(), false).unwrap();
        assert_eq!(flow.one.id, id(40));
        assert_eq!(flow.targets(&g).len(), 1);
        flow.answer(&g, &mut f, Answer::WholeApp, 0);
        assert_eq!(
            flow.step,
            Step::Done(Outcome::Cancelled),
            "not on offer: a no"
        );
        assert!(f.sent.is_empty());
        let mut flow = KillFlow::start(&g, members, false).unwrap();
        flow.answer(&g, &mut f, Answer::Yes, 0);
        assert_eq!(f.sent, vec![(id(40), Signal::Term)]);
    }

    #[test]
    fn refused_targets_never_get_a_question() {
        let g = guard();
        let mut f = fake(&[1]);
        let mut flow = KillFlow::start(&g, vec![t(1, "launchd", 10)], false).unwrap();
        assert_eq!(flow.step, Step::Refused(Refusal::Init));
        flow.answer(&g, &mut f, Answer::Yes, 0);
        assert_eq!(
            flow.step,
            Step::Done(Outcome::Cancelled),
            "a yes to a refusal does nothing"
        );
        assert!(f.sent.is_empty());
    }
}

#[cfg(all(test, unix))]
mod real {
    use super::*;

    /// The real signaller on a child process of the test itself.
    #[test]
    fn system_signaller_ends_its_own_child() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pid = child.id();
        let mut s = SystemSignaller::new().unwrap();
        let mut sys = sysinfo::System::new().unwrap();
        let spid = sysinfo::Pid::from_u32(pid);
        sys.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::Some(&[spid]),
            true,
            sysinfo::ProcessRefreshKind::nothing(),
        );
        let start = sys.process(spid).unwrap().start_time();
        let id = ProcId {
            pid,
            start_time: start,
        };
        assert!(s.alive(id));
        assert!(
            !s.alive(ProcId {
                pid,
                start_time: start + 1
            }),
            "another start time is another process"
        );
        assert!(!s.send(
            ProcId {
                pid,
                start_time: start + 1
            },
            Signal::Term
        ));
        assert!(s.send(id, Signal::Term));
        let _ = child.wait();
        assert!(!s.alive(id), "gone after it ended");
    }
}
