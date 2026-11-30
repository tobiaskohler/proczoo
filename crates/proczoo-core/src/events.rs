//! Diffing two snapshots into events.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::{ProcId, ProcState, ProcessSnapshot};

/// Something that happened between two snapshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "process")]
pub enum Event {
    Born(ProcId),
    Died(ProcId),
    BecameZombie(ProcId),
    /// The parent went away and PID 1 (init/launchd) adopted the process.
    Orphaned(ProcId),
    /// CPU usage crossed [`SPIKE_PERCENT`] from below.
    Spiked(ProcId),
}

/// CPU threshold for [`Event::Spiked`].
pub const SPIKE_PERCENT: f32 = 80.0;

/// Events between `before` and `after`, in a stable order (by pid, then kind).
pub fn diff(before: &ProcessSnapshot, after: &ProcessSnapshot) -> Vec<Event> {
    let old: HashMap<ProcId, _> = before.processes.iter().map(|p| (p.id, p)).collect();
    let new: HashMap<ProcId, _> = after.processes.iter().map(|p| (p.id, p)).collect();
    let mut events = Vec::new();
    for (id, p) in &new {
        match old.get(id) {
            None => events.push(Event::Born(*id)),
            Some(o) => {
                if p.state == ProcState::Zombie && o.state != ProcState::Zombie {
                    events.push(Event::BecameZombie(*id));
                }
                if p.parent == Some(1) && o.parent.is_some_and(|pp| pp != 1) {
                    events.push(Event::Orphaned(*id));
                }
                if p.cpu_percent >= SPIKE_PERCENT && o.cpu_percent < SPIKE_PERCENT {
                    events.push(Event::Spiked(*id));
                }
            }
        }
    }
    for id in old.keys() {
        if !new.contains_key(id) {
            events.push(Event::Died(*id));
        }
    }
    let key = |e: &Event| match e {
        Event::Born(id) => (id.pid, 0),
        Event::BecameZombie(id) => (id.pid, 1),
        Event::Orphaned(id) => (id.pid, 2),
        Event::Spiked(id) => (id.pid, 3),
        Event::Died(id) => (id.pid, 4),
    };
    events.sort_by_key(key);
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ProcessInfo, SafeName};

    fn p(pid: u32, start: u64, parent: u32, state: ProcState, cpu: f32) -> ProcessInfo {
        ProcessInfo {
            id: ProcId {
                pid,
                start_time: start,
            },
            parent: Some(parent),
            name: SafeName::new("x"),
            bundle: None,
            script: None,
            state,
            rss_bytes: 0,
            cpu_percent: cpu,
            is_own_user: true,
        }
    }

    fn snap(ps: Vec<ProcessInfo>) -> ProcessSnapshot {
        ProcessSnapshot {
            processes: ps,
            ..Default::default()
        }
    }

    #[test]
    fn detects_all_event_kinds() {
        let before = snap(vec![
            p(10, 1, 5, ProcState::Sleeping, 0.0),
            p(11, 1, 5, ProcState::Sleeping, 10.0),
            p(12, 1, 7, ProcState::Sleeping, 0.0),
            p(13, 1, 5, ProcState::Running, 0.0),
        ]);
        let after = snap(vec![
            p(10, 1, 5, ProcState::Zombie, 0.0),
            p(11, 1, 5, ProcState::Sleeping, 95.0),
            p(12, 1, 1, ProcState::Sleeping, 0.0),
            p(14, 9, 5, ProcState::Running, 0.0),
        ]);
        let ev = diff(&before, &after);
        let id = |pid, start_time| ProcId { pid, start_time };
        assert_eq!(
            ev,
            vec![
                Event::BecameZombie(id(10, 1)),
                Event::Spiked(id(11, 1)),
                Event::Orphaned(id(12, 1)),
                Event::Died(id(13, 1)),
                Event::Born(id(14, 9)),
            ]
        );
    }

    #[test]
    fn reused_pid_is_death_and_birth() {
        let before = snap(vec![p(20, 1, 5, ProcState::Sleeping, 0.0)]);
        let after = snap(vec![p(20, 2, 5, ProcState::Sleeping, 0.0)]);
        let ev = diff(&before, &after);
        assert!(ev.contains(&Event::Died(ProcId {
            pid: 20,
            start_time: 1
        })));
        assert!(ev.contains(&Event::Born(ProcId {
            pid: 20,
            start_time: 2
        })));
    }
}
