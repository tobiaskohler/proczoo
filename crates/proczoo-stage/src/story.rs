//! The demo zoo as a little film: a made-up computer whose programs follow
//! a fixed one-minute story, played through exactly the same zoo, scene and
//! narrator as the real thing. Every kind of event happens once per loop:
//! helpers appear, a hydra grows and loses a head, a baby hatches, the Kaiju
//! wakes, a zombie is reaped, a program says goodbye, Grandma adopts an
//! orphan, a program is frozen and thawed. No real processes are read.

use proczoo_core::{Event, ProcId, ProcState, ProcessInfo, ProcessSnapshot, SafeName, events};

/// The made-up computer's clock at the start of the demo (Unix seconds).
pub const EPOCH: u64 = 1_700_000_000;

/// Length of one loop of the story, in seconds.
pub const LOOP_SECS: u32 = 60;

/// A process in the story: who it is, and from when to when it lives.
struct Cast {
    pid: u32,
    parent: u32,
    name: &'static str,
    bundle: Option<&'static str>,
    script: Option<&'static str>,
    root: bool,
    mb: u64,
    /// Seconds within the loop it lives [from, to); `None` = always.
    life: Option<(u32, u32)>,
}

const fn p(pid: u32, parent: u32, name: &'static str, mb: u64) -> Cast {
    Cast {
        pid,
        parent,
        name,
        bundle: None,
        script: None,
        root: false,
        mb,
        life: None,
    }
}

const fn app(pid: u32, parent: u32, name: &'static str, bundle: &'static str, mb: u64) -> Cast {
    Cast {
        bundle: Some(bundle),
        ..p(pid, parent, name, mb)
    }
}

const fn during(c: Cast, from: u32, to: u32) -> Cast {
    Cast {
        life: Some((from, to)),
        ..c
    }
}

const fn root(c: Cast) -> Cast {
    Cast { root: true, ..c }
}

/// The cast. Pids of short-lived roles are shifted every loop, so a
/// second loop has new babies rather than the same ones coming back.
const CAST: &[Cast] = &[
    root(p(1, 0, "launchd", 12)),
    app(400, 1, "Firefox", "Firefox", 420),
    app(401, 400, "plugin-container", "Firefox", 260),
    app(402, 400, "plugin-container", "Firefox", 200),
    app(403, 400, "plugin-container", "Firefox", 160),
    during(app(404, 400, "plugin-container", "Firefox", 140), 6, 50),
    Cast {
        script: Some("claude"),
        ..p(500, 600, "node", 380)
    },
    during(p(501, 500, "zsh", 6), 3, 40),
    during(p(502, 501, "cargo", 160), 4, 38),
    p(510, 1, "ollama", 7200),
    app(600, 1, "Terminal", "Terminal", 160),
    p(601, 600, "zsh", 6),
    during(p(610, 601, "notes", 40), 9, 34),
    during(p(620, 601, "make", 30), 21, 35),
    during(p(621, 620, "sleep", 1), 22, 34),
    app(700, 1, "Spotify", "Spotify", 420),
    during(p(800, 700, "lyrics-helper", 30), 0, 52),
    p(900, 1, "vim", 28),
    root(p(1000, 1, "mds", 80)),
    root(p(1001, 1, "cfprefsd", 12)),
    root(p(1002, 1, "WindowServer", 240)),
];

/// Roles that come and go are reborn with a new pid each loop.
fn pid_in_loop(c: &Cast, lap: u32) -> u32 {
    if c.life.is_some() {
        c.pid + lap * 10_000
    } else {
        c.pid
    }
}

/// The made-up computer at second `t` (counting from the start of the demo).
pub fn snapshot(t: u32) -> ProcessSnapshot {
    let (lap, s) = (t / LOOP_SECS, t % LOOP_SECS);
    let mut processes = Vec::new();
    for c in CAST {
        if let Some((from, to)) = c.life
            && !(from..to).contains(&s)
        {
            continue;
        }
        let pid = pid_in_loop(c, lap);
        // Spotify leaves at 36 s and comes back for the next loop.
        if c.pid == 700 && (36..LOOP_SECS - 2).contains(&s) {
            continue;
        }
        let mut parent = match CAST.iter().find(|x| x.pid == c.parent) {
            Some(pc) => pid_in_loop(pc, lap),
            None => c.parent,
        };
        // The lyrics helper loses its parent with Spotify: Grandma adopts it.
        if c.pid == 800 && s >= 36 {
            parent = 1;
        }
        let mut state = ProcState::Sleeping;
        let mut cpu = match c.pid {
            400 => 6.0,
            401 => 9.0,
            500 => 22.0,
            502 => 140.0,
            600 => 2.0,
            1002 => 3.0,
            _ => 0.0,
        };
        // The Kaiju is asked a question.
        if c.pid == 510 && (12..21).contains(&s) {
            cpu = 380.0;
        }
        // The sleep under make finished, but make never collected it.
        if c.pid == 621 && s >= 27 {
            state = ProcState::Zombie;
            cpu = 0.0;
        }
        // Someone pressed Ctrl-Z in vim, and later typed fg.
        if c.pid == 900 && (42..54).contains(&s) {
            state = ProcState::Stopped;
        }
        processes.push(ProcessInfo {
            // Born when its role starts (the long-lived ones five hours ago).
            id: ProcId {
                pid,
                start_time: match c.life {
                    Some((from, _)) => EPOCH + u64::from(lap * LOOP_SECS + from),
                    None => EPOCH - 5 * 3600 - u64::from(c.pid),
                },
            },
            parent: (c.parent != 0).then_some(parent),
            name: SafeName::new(c.name),
            bundle: c.bundle.map(SafeName::new),
            script: c.script.map(SafeName::new),
            state,
            rss_bytes: c.mb << 20,
            cpu_percent: cpu,
            is_own_user: !c.root,
        });
    }
    processes.sort_by_key(|p| p.id);
    let busy: f32 = processes.iter().map(|p| p.cpu_percent).sum();
    ProcessSnapshot {
        taken_at_ms: (EPOCH + u64::from(t)) * 1000,
        processes,
        total_memory_bytes: 16 << 30,
        used_memory_bytes: 11 << 30,
        used_swap_bytes: 0,
        global_cpu_percent: busy / 8.0,
    }
}

/// The reading for second `t`: the snapshot and what changed since `t - 1`.
pub fn reading(t: u32) -> (ProcessSnapshot, Vec<Event>) {
    let now = snapshot(t);
    let ev = if t == 0 {
        Vec::new()
    } else {
        events::diff(&snapshot(t - 1), &now)
    };
    (now, ev)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proczoo_zoo::{Rules, Zoo, ZooEvent};

    /// One loop of the story produces every kind of creature event.
    #[test]
    fn every_event_happens_in_a_loop() {
        let mut zoo = Zoo::new(Rules::builtin());
        let mut kinds = std::collections::BTreeSet::new();
        for t in 0..LOOP_SECS * 2 {
            let (snap, ev) = reading(t);
            for e in zoo.update(&snap, &ev, 12).events {
                kinds.insert(match e {
                    ZooEvent::Born { .. } => "born",
                    ZooEvent::Died {
                        was_zombie: true, ..
                    } => "reaped",
                    ZooEvent::Died { .. } => "died",
                    ZooEvent::BecameZombie { .. } => "zombie",
                    ZooEvent::Orphaned { .. } => "orphan",
                    ZooEvent::Woke { species, .. } if species == "kaiju" => "kaiju",
                    ZooEvent::Woke { .. } => "woke",
                    ZooEvent::Heads { from, to, .. } if to > from => "head+",
                    ZooEvent::Heads { .. } => "head-",
                    ZooEvent::Helpers { .. } => "helpers",
                });
            }
        }
        for k in [
            "born", "reaped", "died", "zombie", "orphan", "kaiju", "head+", "head-", "helpers",
        ] {
            assert!(kinds.contains(k), "{k} missing: {kinds:?}");
        }
    }

    #[test]
    fn the_story_is_the_same_every_time() {
        assert_eq!(reading(37).1, reading(37).1);
        assert_eq!(snapshot(5).processes, snapshot(5).processes);
    }
}

/// The hero scene: a short, fixed choreography for the README's first GIF.
/// A Kaiju, a Hydra, a robot hard at work, Grandma Init, a zombie and the
/// Reaper, all in frame within the first seconds, nothing crowded. It runs
/// once (no loop); [`HERO_PREROLL_SECS`] seconds are played before
/// recording starts, so the first frame is already mid-action.
pub mod hero {
    use super::*;

    /// Seconds played before the first recorded frame.
    pub const PREROLL_SECS: u32 = 6;
    /// Seconds worth recording after the pre-roll.
    pub const SECS: u32 = 10;

    struct Role {
        pid: u32,
        parent: u32,
        name: &'static str,
        bundle: Option<&'static str>,
        script: Option<&'static str>,
        root: bool,
        mb: u64,
        from: u32,
        to: u32,
    }

    const fn r(pid: u32, parent: u32, name: &'static str, mb: u64) -> Role {
        Role {
            pid,
            parent,
            name,
            bundle: None,
            script: None,
            root: false,
            mb,
            from: 0,
            to: u32::MAX,
        }
    }

    // Pids decide the order creatures arrive in, and so where they stand.
    const ROLES: &[Role] = &[
        Role {
            root: true,
            ..r(1, 0, "launchd", 12)
        },
        r(30, 1, "ollama", 9400),
        Role {
            bundle: Some("Google Chrome"),
            ..r(40, 1, "Google Chrome", 700)
        },
        Role {
            bundle: Some("Google Chrome"),
            ..r(41, 40, "Google Chrome Helper", 300)
        },
        Role {
            bundle: Some("Google Chrome"),
            ..r(42, 40, "Google Chrome Helper", 300)
        },
        Role {
            bundle: Some("Google Chrome"),
            ..r(43, 40, "Google Chrome Helper", 250)
        },
        Role {
            bundle: Some("Google Chrome"),
            from: 8,
            ..r(44, 40, "Google Chrome Helper", 250)
        },
        Role {
            script: Some("claude"),
            ..r(50, 95, "node", 420)
        },
        r(51, 50, "zsh", 6),
        r(52, 51, "cargo", 300),
        Role {
            root: true,
            ..r(90, 1, "mds", 80)
        },
        Role {
            root: true,
            ..r(91, 1, "WindowServer", 200)
        },
        Role {
            bundle: Some("Terminal"),
            ..r(95, 1, "Terminal", 140)
        },
        r(96, 95, "make", 20),
        Role {
            to: 10,
            ..r(97, 96, "sleep", 1)
        },
    ];

    /// The made-up computer at second `t` of the hero scene.
    pub fn snapshot(t: u32) -> ProcessSnapshot {
        let mut processes = Vec::new();
        for c in ROLES.iter().filter(|c| (c.from..c.to).contains(&t)) {
            let mut state = ProcState::Sleeping;
            let cpu = match c.pid {
                // The Kaiju is asked a question at 7 s.
                30 if t >= 7 => 390.0,
                40 => 8.0,
                50 => 30.0,
                52 => 160.0,
                91 => 3.0,
                _ => 0.0,
            };
            // The sleep under make finished long ago; make never collected it.
            if c.pid == 97 {
                state = ProcState::Zombie;
            }
            processes.push(ProcessInfo {
                id: ProcId {
                    pid: c.pid,
                    start_time: EPOCH - 3 * 3600 + u64::from(c.from) + u64::from(c.pid),
                },
                parent: (c.parent != 0).then_some(c.parent),
                name: SafeName::new(c.name),
                bundle: c.bundle.map(SafeName::new),
                script: c.script.map(SafeName::new),
                state,
                rss_bytes: c.mb << 20,
                cpu_percent: cpu,
                is_own_user: !c.root,
            });
        }
        processes.sort_by_key(|p| p.id);
        let busy: f32 = processes.iter().map(|p| p.cpu_percent).sum();
        ProcessSnapshot {
            taken_at_ms: (EPOCH + u64::from(t)) * 1000,
            processes,
            total_memory_bytes: 32 << 30,
            used_memory_bytes: 20 << 30,
            used_swap_bytes: 0,
            global_cpu_percent: busy / 10.0,
        }
    }

    /// The reading for second `t`.
    pub fn reading(t: u32) -> (ProcessSnapshot, Vec<Event>) {
        let now = snapshot(t);
        let ev = if t == 0 {
            Vec::new()
        } else {
            events::diff(&snapshot(t - 1), &now)
        };
        (now, ev)
    }
}
