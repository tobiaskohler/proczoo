//! The zoo behind the server: one process reader, zoo and narrator per
//! server process, started on first use and stopped when nobody asked for a
//! while (so an idle chat costs nothing). Several widgets and tool calls
//! share it; events are numbered so every widget gets each one once.

use std::collections::VecDeque;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use proczoo_core::{ProcessSnapshot, SafeName};
use proczoo_probe::reader;
use proczoo_stage::widget::{STAGE_H, STAGE_W, rank_widths};
use proczoo_zoo::narrator::{Captions, Narrator};
use proczoo_zoo::zoodex::Zoodex;
use proczoo_zoo::{Rules, Zoo, ZooEvent, ZooState};

/// Stop reading after this long without any tool call.
const IDLE: Duration = Duration::from_secs(60);
/// Events kept for widgets that poll with `since`.
const LOG_MAX: usize = 400;
/// Individual creatures the widget shows (its stage is small).
pub const MAX_VISIBLE: usize = 12;

/// Everything the tools read.
#[derive(Debug, Default)]
pub struct Data {
    pub state: ZooState,
    pub snap: ProcessSnapshot,
    /// Number of the newest event.
    pub seq: u64,
    pub log: VecDeque<(u64, ZooEvent)>,
    pub caption: Option<String>,
    pub weather: &'static str,
    pub ready: bool,
    /// The "that's me" creature's name, once found.
    pub me: Option<SafeName>,
    introduced: bool,
    last_used: Option<Instant>,
}

struct Worker {
    handle: JoinHandle<()>,
}

/// The shared zoo.
pub struct Live {
    pub seed: u32,
    /// This computer's landscape, ready for the widget (sky and scenery).
    pub scenery: serde_json::Value,
    /// Changes with every server start, so a widget notices a restart.
    pub boot: u64,
    /// This server's ancestors, nearest first (for "that's me").
    pub ancestors: Vec<u32>,
    data: Arc<Mutex<Data>>,
    worker: Mutex<Option<Worker>>,
}

fn night() -> bool {
    !(6..20).contains(&jiff::ZonedDateTime::now().hour())
}

fn epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

impl Live {
    pub fn new(seed: u32, scenery: serde_json::Value, ancestors: Vec<u32>) -> Self {
        Live {
            seed,
            scenery,
            boot: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64 ^ u64::from(std::process::id()))
                .unwrap_or_default()
                % (1 << 52),
            ancestors,
            data: Arc::new(Mutex::new(Data::default())),
            worker: Mutex::new(None),
        }
    }

    /// Makes sure the reader runs and notes that someone is interested.
    pub fn touch(&self) {
        if let Ok(mut d) = self.data.lock() {
            d.last_used = Some(Instant::now());
        }
        let Ok(mut w) = self.worker.lock() else {
            return;
        };
        let alive = w.as_ref().is_some_and(|w| !w.handle.is_finished());
        if !alive {
            if let Ok(mut d) = self.data.lock() {
                d.ready = false;
            }
            *w = self.start().map(|handle| Worker { handle });
        }
    }

    /// Runs `f` on the data, waiting up to ~3 s for the first reading.
    pub async fn with<T>(&self, f: impl FnOnce(&mut Data) -> T) -> Option<T> {
        self.touch();
        for _ in 0..60 {
            if self.data.lock().is_ok_and(|d| d.ready) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let mut d = self.data.lock().ok()?;
        d.ready.then(|| f(&mut d))
    }

    fn start(&self) -> Option<JoinHandle<()>> {
        let visible = Arc::new(Mutex::new(Vec::new()));
        let (rx, _own) = match reader::spawn(visible.clone()) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("[proczoo] cannot read processes: {e}");
                return None;
            }
        };
        let data = self.data.clone();
        let ancestors = self.ancestors.clone();
        let seed = self.seed;
        std::thread::Builder::new()
            .name("zoo".into())
            .spawn(move || {
                let mut zoo = Zoo::new(Rules::builtin());
                zoo.set_stage(STAGE_W as u32, rank_widths(STAGE_H));
                zoo.set_me(ancestors);
                zoo.set_seed(seed);
                let mut narrator = Narrator::new(Captions::builtin(), seed);
                let mut zoodex = Zoodex::load(proczoo_core::data_dir().map(|d| Zoodex::file(&d)));
                let started = Instant::now();
                let mut cpu_avg = 0.0f32;
                loop {
                    let idle = data
                        .lock()
                        .map(|d| d.last_used.is_none_or(|t| t.elapsed() > IDLE))
                        .unwrap_or(true);
                    if idle {
                        // Dropping the receiver stops the reader too.
                        return;
                    }
                    let (snap, ev) = match rx.recv_timeout(Duration::from_secs(2)) {
                        Ok(r) => r,
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => return,
                    };
                    let state = zoo.update(&snap, &ev, MAX_VISIBLE);
                    if let Ok(mut v) = visible.lock() {
                        *v = state
                            .visible
                            .iter()
                            .flat_map(|c| c.members.iter().map(|m| m.pid))
                            .collect();
                    }
                    let now = started.elapsed().as_secs();
                    let me = state.visible.iter().find(|c| c.me).map(|c| c.label.clone());
                    cpu_avg = cpu_avg * 0.95 + state.global_cpu_percent * 0.05;
                    let Ok(mut d) = data.lock() else { return };
                    if let (Some(name), false) = (&me, d.introduced) {
                        narrator.introduce(name.as_str(), now);
                        d.introduced = true;
                    }
                    narrator.observe(&state, now, epoch_secs());
                    for e in zoodex.observe(&state, epoch_secs()) {
                        narrator.zoodex(e.title, e.tier.name(), now);
                    }
                    let _ = zoodex.save();
                    d.caption = narrator.current(now).map(str::to_string);
                    for e in &state.events {
                        d.seq += 1;
                        let n = d.seq;
                        d.log.push_back((n, e.clone()));
                    }
                    while d.log.len() > LOG_MAX {
                        d.log.pop_front();
                    }
                    d.weather = if cpu_avg >= 70.0 {
                        "heat"
                    } else if night() {
                        "night"
                    } else {
                        "day"
                    };
                    d.me = me;
                    d.state = state;
                    d.snap = snap;
                    d.ready = true;
                }
            })
            .ok()
    }
}

/// This process's ancestors, nearest first (pids only).
pub fn ancestors() -> Vec<u32> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    let Ok(mut sys) = System::new() else {
        return Vec::new();
    };
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    let mut out = Vec::new();
    let mut pid = sysinfo::get_current_pid()
        .ok()
        .and_then(|p| sys.process(p))
        .and_then(|p| p.parent());
    while let Some(p) = pid {
        if out.len() >= 16 || out.contains(&p.as_u32()) {
            break;
        }
        out.push(p.as_u32());
        pid = sys.process(p).and_then(|p| p.parent());
    }
    out
}
