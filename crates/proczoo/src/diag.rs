//! Developer diagnostics: `proczoo probe` (how this OS reports processes,
//! and what reading them costs) and `proczoo testcard` (the same small scene
//! in each terminal drawing method, side by side).

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use anyhow::Result;
use proczoo_assets::Assets;
use proczoo_core::{ProcState, ProcessSnapshot};
use proczoo_probe::Probe;
use proczoo_render::halfblock::{self, ColorMode};
use proczoo_render::{Framebuffer, Palette};
use proczoo_stage::film::Film;

fn mb(bytes: u64) -> f64 {
    bytes as f64 / 1_048_576.0
}

/// Prints a privacy-safe report: names, bundle names, states and numbers.
/// No paths, no arguments, no user names.
pub fn probe_report(samples: u32) -> Result<()> {
    let t0 = Instant::now();
    let mut probe = Probe::new()?;
    let first_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let mut timings = Vec::new();
    let mut own_cpu = Vec::new();
    let mut snap = ProcessSnapshot::default();
    for _ in 0..samples {
        std::thread::sleep(Duration::from_millis(500));
        let t = Instant::now();
        snap = probe.snapshot();
        timings.push(t.elapsed().as_secs_f64() * 1000.0);
        if let Some(me) = probe
            .own_pid()
            .and_then(|pid| snap.processes.iter().find(|p| p.id.pid == pid))
        {
            own_cpu.push((me.cpu_percent, me.rss_bytes));
        }
    }
    let avg = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;

    println!("=== proczoo probe report (paste everything from here) ===");
    println!(
        "os: {} · arch: {} · cores: {}",
        sysinfo::System::long_os_version().unwrap_or_else(|_| "?".into()),
        std::env::consts::ARCH,
        std::thread::available_parallelism().map_or(0, |n| n.get())
    );
    let own = snap.processes.iter().filter(|p| p.is_own_user).count();
    println!(
        "processes: {} total, {} own user · memory {:.0} MB total, swap used {:.0} MB · global cpu {:.1} %",
        snap.processes.len(),
        own,
        mb(snap.total_memory_bytes),
        mb(snap.used_swap_bytes),
        snap.global_cpu_percent
    );
    println!(
        "probe cost: first read {first_ms:.1} ms, refresh avg {:.1} ms (max {:.1}) over {} samples",
        avg(&timings),
        timings.iter().cloned().fold(0.0, f64::max),
        timings.len()
    );
    if let Some(&(cpu, rss)) = own_cpu.last() {
        let avg_cpu = own_cpu.iter().map(|c| f64::from(c.0)).sum::<f64>() / own_cpu.len() as f64;
        println!(
            "proczoo itself: cpu avg {avg_cpu:.1} % (last {cpu:.1} %), rss {:.1} MB",
            mb(rss)
        );
    }

    let mut states: BTreeMap<String, usize> = BTreeMap::new();
    for p in &snap.processes {
        *states.entry(format!("{:?}", p.state)).or_default() += 1;
    }
    println!(
        "states: {}",
        states
            .iter()
            .map(|(k, v)| format!("{k} {v}"))
            .collect::<Vec<_>>()
            .join(" · ")
    );
    let busy = snap
        .processes
        .iter()
        .filter(|p| p.cpu_percent >= 1.0)
        .count();
    println!("busy (cpu >= 1 %): {busy}");

    // Groups: bundle if any, else executable name.
    #[derive(Default)]
    struct G {
        count: usize,
        rss: u64,
        cpu: f32,
        own: usize,
        names: BTreeMap<String, usize>,
    }
    let mut groups: HashMap<String, G> = HashMap::new();
    for p in &snap.processes {
        let key = p
            .bundle
            .as_ref()
            .map_or_else(|| p.name.to_string(), |b| format!("[{b}]"));
        let g = groups.entry(key).or_default();
        g.count += 1;
        g.rss += p.rss_bytes;
        g.cpu += p.cpu_percent;
        g.own += usize::from(p.is_own_user);
        *g.names.entry(p.name.to_string()).or_default() += 1;
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by_key(|g| std::cmp::Reverse(g.1.rss));
    println!("\n--- top groups by memory ([bundle] or executable name) ---");
    println!(
        "{:>8} {:>6} {:>5} {:>4}  group  ← executable names inside",
        "rss MB", "cpu %", "procs", "own"
    );
    for (key, g) in groups.iter().take(60) {
        let mut names: Vec<_> = g.names.iter().collect();
        names.sort_by_key(|n| std::cmp::Reverse(*n.1));
        let inner: Vec<String> = names
            .iter()
            .take(4)
            .map(|(n, c)| format!("{n}×{c}"))
            .collect();
        println!(
            "{:>8.0} {:>6.1} {:>5} {:>4}  {key}  ← {}",
            mb(g.rss),
            g.cpu,
            g.count,
            g.own,
            inner.join(", ")
        );
    }

    println!("\n--- interpreters (script file name only) ---");
    let mut scripts: BTreeMap<String, usize> = BTreeMap::new();
    for p in &snap.processes {
        if let Some(s) = &p.script {
            *scripts.entry(format!("{} {s}", p.name)).or_default() += 1;
        }
    }
    for (k, v) in &scripts {
        println!("{v:>4}  {k}");
    }

    println!("\n--- zombies, stopped, uninterruptible ---");
    let by_pid: HashMap<u32, &str> = snap
        .processes
        .iter()
        .map(|p| (p.id.pid, p.name.as_str()))
        .collect();
    for p in &snap.processes {
        if matches!(
            p.state,
            ProcState::Zombie | ProcState::Stopped | ProcState::Uninterruptible
        ) {
            let parent = p.parent.and_then(|pp| by_pid.get(&pp)).unwrap_or(&"?");
            println!(
                "{:?}: {} (pid {}, parent {parent})",
                p.state, p.name, p.id.pid
            );
        }
    }

    println!("\n--- this process's ancestors ---");
    let parents: HashMap<u32, Option<u32>> = snap
        .processes
        .iter()
        .map(|p| (p.id.pid, p.parent))
        .collect();
    let mut chain = Vec::new();
    let mut cur = probe.own_pid();
    while let Some(pid) = cur {
        if chain.len() > 12 {
            break;
        }
        chain.push(by_pid.get(&pid).copied().unwrap_or("?").to_string());
        cur = parents.get(&pid).copied().flatten();
    }
    println!("{}", chain.join(" ← "));
    println!("=== end of report ===");
    Ok(())
}

/// Each pixel as two cells of background colour: no glyph at all, so no
/// font can leave seams. Half the resolution of halfblocks.
fn encode_glyph_free(
    fb: &Framebuffer,
    palette: &Palette,
    mode: ColorMode,
    rows_step: usize,
) -> Vec<String> {
    let map = halfblock::ansi256_map(palette);
    (0..fb.height())
        .step_by(rows_step)
        .map(|y| {
            let mut line = String::new();
            for x in 0..fb.width() {
                let i = fb.get(x, y);
                match (palette.get(i), mode) {
                    (None, _) => line.push_str("\x1b[49m"),
                    (Some(c), ColorMode::TrueColor) => {
                        line.push_str(&format!("\x1b[48;2;{};{};{}m", c.0, c.1, c.2))
                    }
                    (Some(_), ColorMode::Ansi256) => {
                        line.push_str(&format!("\x1b[48;5;{}m", map[usize::from(i) - 1]))
                    }
                }
                line.push_str("  ");
            }
            line.push_str("\x1b[0m");
            line
        })
        .collect()
}

/// Prints the same small scene with each drawing method.
pub fn testcard(assets: &Assets, palette: &Palette, mode: ColorMode) -> Result<()> {
    let still = |w, h| {
        let mut film = Film::story(5, w, h);
        for _ in 0..120 {
            film.step();
        }
        film.frame(assets)
    };
    let fb = still(64, 40);
    println!("proczoo testcard · colour mode {mode:?}");
    println!("\nA) upper half block ▀ (current)");
    for l in halfblock::encode(&fb, palette, mode) {
        println!("{l}");
    }
    println!("\nB) lower half block ▄ (same pixels, other glyph)");
    for l in lower_correct(&fb, palette, mode) {
        println!("{l}");
    }
    println!("\nC) no glyphs, 2 cells per pixel (half resolution, same screen area)");
    // The coarse mode draws a native stage of half the size (creatures a rank
    // smaller), never a downsampled picture.
    let coarse = still(32, 20);
    for l in encode_glyph_free(&coarse, palette, mode, 1) {
        println!("{l}");
    }
    Ok(())
}

/// Lower-half-block encoding that shows exactly the same pixels as A.
fn lower_correct(fb: &Framebuffer, palette: &Palette, mode: ColorMode) -> Vec<String> {
    let map = halfblock::ansi256_map(palette);
    let color = |i: u8, fg: bool| -> String {
        let code = if fg { 38 } else { 48 };
        match (palette.get(i), mode) {
            (None, _) => format!("\x1b[{}m", if fg { 39 } else { 49 }),
            (Some(c), ColorMode::TrueColor) => format!("\x1b[{code};2;{};{};{}m", c.0, c.1, c.2),
            (Some(_), ColorMode::Ansi256) => format!("\x1b[{code};5;{}m", map[usize::from(i) - 1]),
        }
    };
    (0..fb.height().div_ceil(2))
        .map(|row| {
            let mut line = String::new();
            for x in 0..fb.width() {
                let (t, b) = (fb.get(x, row * 2), fb.get(x, row * 2 + 1));
                line.push_str(&color(b, true));
                line.push_str(&color(t, false));
                line.push('▄');
            }
            line.push_str("\x1b[0m");
            line
        })
        .collect()
}
