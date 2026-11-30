//! `proczoo export`: a short film of the zoo as a GIF (and MP4 when ffmpeg
//! is installed). The hero scene is fixed and the same on every computer;
//! the live scene records this computer for a few seconds. Neither shows
//! a single name: the stage has no labels.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use proczoo_assets::Assets;
use proczoo_assets::landscape::Landscape;
use proczoo_core::events;
use proczoo_motion::TICK_HZ;
use proczoo_probe::Probe;
use proczoo_render::{Framebuffer, Rgb, gif_out};
use proczoo_stage::film::Film;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Scene {
    /// The fixed scene with every star (same on every computer).
    Hero,
    /// This computer, recorded now.
    Live,
}

/// Frames are kept at 20 per second, two ticks each: 10 frames a second
/// is smooth for pixel art and keeps the file small.
const TICKS_PER_FRAME: u32 = 2;

pub fn frames(
    assets: &Assets,
    scene: Scene,
    landscape: &'static Landscape,
    seed: u32,
    seconds: u32,
) -> Result<Vec<Framebuffer>> {
    let mut film = match scene {
        Scene::Hero => Film::hero(seed),
        Scene::Live => live_film(seed)?,
    }
    .in_landscape(landscape, if scene == Scene::Live { seed } else { 0 });
    let n = seconds * TICK_HZ / TICKS_PER_FRAME;
    let mut out = Vec::with_capacity(n as usize);
    for _ in 0..n {
        out.push(film.frame(assets));
        for _ in 0..TICKS_PER_FRAME {
            film.step();
        }
    }
    Ok(out)
}

/// The real computer, one reading per second of wall clock (CPU shares
/// need real time between readings), with a few seconds of warm-up so the
/// first frame already has everyone hatched.
pub fn live_film(seed: u32) -> Result<Film> {
    let mut probe = Probe::new()?;
    std::thread::sleep(Duration::from_millis(300));
    let mut last = probe.snapshot();
    let mut at = Instant::now();
    let source = Box::new(move |_t: u32| {
        let wait = Duration::from_secs(1).saturating_sub(at.elapsed());
        std::thread::sleep(wait);
        at = Instant::now();
        let now = probe.snapshot();
        let ev = events::diff(&last, &now);
        last = now.clone();
        (now, ev)
    });
    let mut film = Film::new(
        source,
        seed,
        proczoo_stage::film::HERO_W,
        proczoo_stage::film::HERO_H,
        10,
    );
    film.zoo.set_seed(seed);
    for _ in 0..3 * TICK_HZ {
        film.step();
    }
    Ok(film)
}

#[allow(clippy::too_many_arguments)]
pub fn run(
    assets: &Assets,
    scene: Scene,
    landscape: &'static Landscape,
    seed: u32,
    seconds: u32,
    scale: usize,
    gif: Option<&Path>,
    mp4: Option<&Path>,
) -> Result<()> {
    if gif.is_none() && mp4.is_none() {
        bail!("say where to: --gif zoo.gif and/or --mp4 zoo.mp4");
    }
    if !(1..=60).contains(&seconds) || !(1..=8).contains(&scale) {
        bail!("--seconds 1 to 60, --scale 1 to 8");
    }
    if scene == Scene::Live {
        eprintln!("recording your zoo for {} seconds…", seconds + 3);
    }
    let fr = frames(assets, scene, landscape, seed, seconds)?;
    let palette = assets.palette.render_palette(None)?;
    // The last frame holds for 1.5 s, so the jump back to the start reads
    // as a new take, not a glitch.
    let delay = (100 / (TICK_HZ / TICKS_PER_FRAME)) as u16;
    let bytes = gif_out::encode(&fr, &palette, scale, Rgb(0, 0, 0), delay, 150)?;
    let tmp = std::env::temp_dir().join(format!("proczoo-{}.gif", std::process::id()));
    let gif_path = gif.unwrap_or(&tmp);
    std::fs::write(gif_path, &bytes).with_context(|| format!("writing {}", gif_path.display()))?;
    if let Some(g) = gif {
        println!(
            "wrote {} ({} frames, {} KB)",
            g.display(),
            fr.len(),
            bytes.len() / 1024
        );
    }
    if let Some(m) = mp4 {
        let status = std::process::Command::new("ffmpeg")
            .args(["-loglevel", "error", "-y", "-i"])
            .arg(gif_path)
            .args([
                "-movflags",
                "faststart",
                "-pix_fmt",
                "yuv420p",
                "-vf",
                "scale=trunc(iw/2)*2:trunc(ih/2)*2:flags=neighbor",
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                "18",
            ])
            .arg(m)
            .status();
        if gif.is_none() {
            let _ = std::fs::remove_file(&tmp);
        }
        match status {
            Ok(s) if s.success() => println!("wrote {}", m.display()),
            Ok(_) => bail!("ffmpeg could not make {}", m.display()),
            Err(_) => bail!("--mp4 needs ffmpeg (not found); --gif works without it"),
        }
    }
    Ok(())
}
