//! Reading process states from `ps` (used on macOS, where sysinfo misses
//! zombies and many states). Parsing is pure and tested on every platform.

use std::collections::{HashMap, HashSet};
use std::process::Command;

use proczoo_core::{ProcId, ProcState, ProcessInfo, SafeName};

/// One `ps` line: pid, parent, state letter(s), elapsed seconds, short name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub pid: u32,
    pub ppid: u32,
    pub stat: String,
    pub elapsed_secs: u64,
    pub name: String,
}

/// Parses `[[dd-]hh:]mm:ss` into seconds.
pub fn parse_etime(s: &str) -> Option<u64> {
    let (days, rest) = match s.split_once('-') {
        Some((d, r)) => (d.parse::<u64>().ok()?, r),
        None => (0, s),
    };
    let parts: Vec<u64> = rest
        .split(':')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    let (h, m, sec) = match parts.as_slice() {
        [m, s] => (0, *m, *s),
        [h, m, s] => (*h, *m, *s),
        _ => return None,
    };
    Some(days * 86_400 + h * 3600 + m * 60 + sec)
}

/// Parses the output of `ps -axo pid=,ppid=,stat=,etime=,ucomm=`.
pub fn parse(output: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let mut it = line.split_whitespace();
            let pid = it.next()?.parse().ok()?;
            let ppid = it.next()?.parse().ok()?;
            let stat = it.next()?.to_string();
            let elapsed_secs = parse_etime(it.next()?)?;
            let name: Vec<&str> = it.collect();
            let name = name.join(" ");
            let name = name
                .trim_start_matches('(')
                .trim_end_matches(')')
                .to_string();
            Some(Row {
                pid,
                ppid,
                stat,
                elapsed_secs,
                name,
            })
        })
        .collect()
}

/// Runs `ps` (no arguments of other processes are requested: `ucomm` is the
/// short accounting name).
pub fn read() -> Option<Vec<Row>> {
    let out = Command::new("ps")
        .args(["-axo", "pid=,ppid=,stat=,etime=,ucomm="])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| parse(&String::from_utf8_lossy(&out.stdout)))
}

fn state_of(stat: &str) -> Option<ProcState> {
    match stat.chars().next()? {
        'Z' => Some(ProcState::Zombie),
        'T' => Some(ProcState::Stopped),
        'U' | 'D' => Some(ProcState::Uninterruptible),
        _ => None,
    }
}

/// Adds zombies that are missing and overrides stopped/uninterruptible
/// states. `starts` holds the last known start time per pid, so a process
/// that turns into a zombie keeps its identity.
pub fn merge(
    processes: &mut Vec<ProcessInfo>,
    rows: &[Row],
    starts: &HashMap<u32, u64>,
    now_secs: u64,
) {
    let index: HashMap<u32, usize> = processes
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.pid, i))
        .collect();
    let own: HashSet<u32> = processes
        .iter()
        .filter(|p| p.is_own_user)
        .map(|p| p.id.pid)
        .collect();
    for row in rows {
        let Some(state) = state_of(&row.stat) else {
            continue;
        };
        match index.get(&row.pid) {
            Some(&i) => processes[i].state = state,
            None if state == ProcState::Zombie => {
                let start_time = starts
                    .get(&row.pid)
                    .copied()
                    .unwrap_or_else(|| now_secs.saturating_sub(row.elapsed_secs));
                processes.push(ProcessInfo {
                    id: ProcId {
                        pid: row.pid,
                        start_time,
                    },
                    parent: Some(row.ppid),
                    name: SafeName::new(&row.name),
                    bundle: None,
                    script: None,
                    state,
                    rss_bytes: 0,
                    cpu_percent: 0.0,
                    // A zombie belongs to whoever owns its parent.
                    is_own_user: own.contains(&row.ppid),
                });
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "    1     0 Ss   12-03:04:05 launchd
  501     1 S       01:02 Terminal
  777   501 T          00:10 vim
  778   700 Z          00:01 (sleep)
  779   700 U+         10:00 mds
";

    #[test]
    fn parses_ps_output() {
        let rows = parse(SAMPLE);
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0].elapsed_secs, 12 * 86_400 + 3 * 3600 + 4 * 60 + 5);
        assert_eq!(rows[3].name, "sleep");
        assert_eq!(parse_etime("1:02:03"), Some(3723));
        assert_eq!(parse_etime("bogus"), None);
    }

    #[test]
    fn merge_adds_zombies_and_overrides_states() {
        let mk = |pid: u32, own: bool| ProcessInfo {
            id: ProcId {
                pid,
                start_time: 100,
            },
            parent: Some(1),
            name: SafeName::new("x"),
            bundle: None,
            script: None,
            state: ProcState::Unknown,
            rss_bytes: 1,
            cpu_percent: 0.0,
            is_own_user: own,
        };
        let mut procs = vec![
            mk(1, false),
            mk(501, true),
            mk(700, true),
            mk(777, true),
            mk(779, false),
        ];
        let starts = HashMap::from([(778, 4242)]);
        merge(&mut procs, &parse(SAMPLE), &starts, 10_000);
        let by = |pid| procs.iter().find(|p| p.id.pid == pid).unwrap();
        assert_eq!(by(777).state, ProcState::Stopped);
        assert_eq!(by(779).state, ProcState::Uninterruptible);
        let z = by(778);
        assert_eq!(z.state, ProcState::Zombie);
        assert_eq!(
            z.id.start_time, 4242,
            "keeps the identity it had while alive"
        );
        assert!(z.is_own_user, "parent 700 is ours");
        assert_eq!(z.name.as_str(), "sleep");
    }

    #[test]
    fn zombie_identity_is_stable_across_readings() {
        let rows = parse(SAMPLE);
        let read_at = |now: u64, starts: &HashMap<u32, u64>| {
            let mut procs = Vec::new();
            merge(&mut procs, &rows, starts, now);
            procs
        };
        let first = read_at(10_000, &HashMap::new());
        let starts: HashMap<u32, u64> = first.iter().map(|p| (p.id.pid, p.id.start_time)).collect();
        // One second later the same (cached) ps rows give the same identity.
        let second = read_at(10_001, &starts);
        let z = |ps: &[ProcessInfo]| ps.iter().find(|p| p.id.pid == 778).map(|p| p.id);
        assert!(z(&first).is_some());
        assert_eq!(z(&first), z(&second));
    }

    #[cfg(unix)]
    #[test]
    fn real_ps_runs() {
        // Linux procps also knows these fields; this checks the invocation.
        if let Some(rows) = read() {
            assert!(rows.iter().any(|r| r.pid == std::process::id()));
        }
    }
}
