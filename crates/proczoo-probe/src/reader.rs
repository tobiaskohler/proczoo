//! Reading processes on a background thread, at proczoo's cadence: a cheap
//! partial refresh of the processes on stage every second, a full refresh
//! (births and deaths, `ps` on macOS) every five seconds. The thread stops
//! by itself when the receiver is dropped.

use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use proczoo_core::{Event, ProcessSnapshot, events};

use crate::Probe;

/// Seconds between full process refreshes (births and deaths).
pub const FULL_EVERY: Duration = Duration::from_secs(5);
/// Seconds between readings.
pub const READ_EVERY: Duration = Duration::from_secs(1);

/// One reading: the snapshot and what changed since the last full one.
pub type Reading = (ProcessSnapshot, Vec<Event>);

/// Starts the reader. `visible` holds the pids worth a partial refresh
/// (the processes of the creatures on stage). Returns the readings and
/// proczoo's own pid.
pub fn spawn(visible: Arc<Mutex<Vec<u32>>>) -> Result<(Receiver<Reading>, Option<u32>)> {
    let mut probe = Probe::new()?;
    let own = probe.own_pid();
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("probe".into())
        .spawn(move || {
            // CPU usage needs a little time between the first two readings.
            std::thread::sleep(Duration::from_millis(250));
            let mut last_full = probe.snapshot();
            let mut full_at = Instant::now();
            if tx.send((last_full.clone(), Vec::new())).is_err() {
                return;
            }
            loop {
                std::thread::sleep(READ_EVERY);
                let reading = if full_at.elapsed() >= FULL_EVERY {
                    let snap = probe.snapshot();
                    let ev = events::diff(&last_full, &snap);
                    last_full = snap.clone();
                    full_at = Instant::now();
                    (snap, ev)
                } else {
                    let pids = visible.lock().map(|v| v.clone()).unwrap_or_default();
                    (probe.snapshot_partial(&pids), Vec::new())
                };
                if tx.send(reading).is_err() {
                    return;
                }
            }
        })?;
    Ok((rx, own))
}
