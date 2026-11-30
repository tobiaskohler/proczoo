//! proczoo command-line entry point.
//!
//! `proczoo` shows the live zoo of your real processes; `proczoo --demo`
//! the deterministic demo zoo with every species.

mod census;
mod diag;
mod export;
mod install;
mod live;
mod screen;
mod seed;
mod share;
mod term;
mod zoodex;

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use proczoo_assets::Assets;
use proczoo_assets::landscape::{self, Landscape};
use proczoo_render::halfblock::{ansi256_map, xterm256_rgb};
use proczoo_render::{Palette, png_out};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ColorChoice {
    /// Detect from the environment.
    Auto,
    /// 24-bit colour.
    Truecolor,
    /// xterm 256 colours (e.g. macOS Terminal.app).
    #[value(name = "256")]
    Ansi256,
}

/// Your running processes as a living pixel-art zoo.
#[derive(Debug, Parser)]
#[command(name = "proczoo", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// Show the demo zoo (every species, no real processes).
    #[arg(long, global = true)]
    demo: bool,
    /// Colour mode for the terminal.
    #[arg(long, global = true, value_enum, default_value_t = ColorChoice::Auto)]
    color: ColorChoice,
    /// Light: auto (by the clock, hot under heavy load), day, night or heat.
    /// The demo uses day unless told otherwise.
    #[arg(long, default_value = "auto")]
    time: String,
    /// Seed for the choreography (demo default 42; the live zoo uses this
    /// machine's own random seed unless one is given).
    #[arg(long, global = true)]
    seed: Option<u32>,
    /// Show the zoo in another landscape (meadow, desert …). Your zoo has its
    /// own, chosen on the first run; the demo and the hero film use the meadow.
    #[arg(long, global = true, value_name = "NAME")]
    landscape: Option<String>,
    /// Write one still frame as PNG instead of animating.
    #[arg(long, value_name = "PNG")]
    snapshot: Option<PathBuf>,
    /// Tick for --snapshot (20 ticks per second).
    #[arg(long, default_value_t = 200)]
    tick: u32,
    /// Never end processes: `k` is switched off.
    #[arg(long)]
    read_only: bool,
    /// TV mode: only the stage and the narrator's subtitles (for a small
    /// window in a corner).
    #[arg(long)]
    tv: bool,
    /// Show species instead of process names everywhere (for screenshots
    /// and streams). proczoo never shows users, paths or arguments anyway.
    #[arg(long)]
    share: bool,
    /// Screensaver: the stage alone, no names; any key ends it.
    #[arg(long)]
    screensaver: bool,
    /// Print proczoo's own average CPU use on exit (diagnostics).
    #[arg(long, hide = true)]
    cpu_report: bool,
    /// Stage size in pixels for --snapshot, e.g. 160x90.
    #[arg(long, default_value = "160x90")]
    size: String,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Diagnostics: how this OS reports processes and what reading them costs.
    #[command(hide = true)]
    Probe {
        /// Number of samples (one every 0.5 s).
        #[arg(long, default_value_t = 10)]
        samples: u32,
    },
    /// Diagnostics: the same scene in each terminal drawing method.
    #[command(hide = true)]
    Testcard,
    /// The chat widget: a local MCP server for Claude Desktop and other
    /// MCP hosts (read-only). `--install` adds it to Claude Desktop.
    Mcp {
        /// Set proczoo up in an MCP host. claude (the default) changes Claude
        /// Desktop's configuration after asking, with a backup; codex, vscode
        /// and cursor print the entry to add.
        #[arg(long, value_enum, num_args = 0..=1, default_missing_value = "claude")]
        install: Option<install::Host>,
    },
    /// The zoo in a few lines to post (or as a picture with --png).
    Census {
        /// Also write a 1200×630 picture card.
        #[arg(long, value_name = "FILE")]
        png: Option<PathBuf>,
        /// Leave out every process name (species only).
        #[arg(long)]
        share: bool,
        /// Open a pre-filled leaderboard form in the browser (numbers only;
        /// you see everything and press send yourself).
        #[arg(long)]
        submit: bool,
    },
    /// Everything for a post: a short film of your zoo, the census card and a
    /// text on the clipboard. No names are shown; nothing is sent.
    Share {
        /// Where the files go (default: here).
        #[arg(long, value_name = "DIR", default_value = ".")]
        out: PathBuf,
        /// Length of the film in seconds.
        #[arg(long, default_value_t = 6, value_parser = clap::value_parser!(u32).range(2..=20))]
        seconds: u32,
    },
    /// Your Zoodex: every species and feat this computer has seen.
    Zoodex {
        /// Also write the album picture as PNG.
        #[arg(long, value_name = "FILE")]
        png: Option<PathBuf>,
    },
    /// A short film of the zoo as a GIF (or MP4 with ffmpeg installed).
    /// No names are shown.
    Export {
        /// Write a GIF here.
        #[arg(long, value_name = "FILE")]
        gif: Option<PathBuf>,
        /// Write an MP4 here (needs ffmpeg).
        #[arg(long, value_name = "FILE")]
        mp4: Option<PathBuf>,
        /// hero: the fixed scene with every star; live: this computer, now.
        #[arg(long, value_enum, default_value_t = export::Scene::Hero)]
        scene: export::Scene,
        /// Length in seconds.
        #[arg(long, default_value_t = 10)]
        seconds: u32,
        /// Pixel size (4 = each zoo pixel is 4×4 screen pixels).
        #[arg(long, default_value_t = 4)]
        scale: usize,
    },
}

fn parse_size(s: &str) -> Result<(usize, usize)> {
    let (w, h) = s.split_once('x').context("size must look like 160x90")?;
    let (w, h): (usize, usize) = (w.parse()?, h.parse()?);
    if !(32..=1000).contains(&w) || !(24..=1000).contains(&h) {
        bail!("size out of range");
    }
    Ok((w, h))
}

fn swap_name(time: &str) -> Result<Option<&'static str>> {
    Ok(match time {
        "day" | "auto" => None,
        "night" => Some("night"),
        "heat" => Some("heat"),
        other => bail!("unknown --time {other:?} (day, night, heat)"),
    })
}

/// The landscape to draw: `--landscape` if given; else this computer's own
/// for its real zoo (`own`), the meadow for the demo and the hero film.
fn landscape(name: Option<&str>, own: bool) -> Result<&'static Landscape> {
    match name {
        Some(name) => landscape::by_id(name).with_context(|| {
            let names: Vec<_> = landscape::LANDSCAPES.iter().map(|l| l.id).collect();
            format!(
                "unknown landscape {name:?} (there are: {})",
                names.join(", ")
            )
        }),
        None if own => Ok(seed::zoo_landscape(seed::zoo_seed())),
        None => Ok(&landscape::MEADOW),
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Probe { samples }) => return diag::probe_report(samples.max(2)),
        Some(Command::Testcard) => {
            let assets = Assets::load()?;
            let palette = assets.palette.render_palette(None)?;
            return diag::testcard(&assets, &palette, term::detect_color(cli.color));
        }
        Some(Command::Mcp {
            install: Some(install::Host::Claude),
        }) => return install::run(),
        Some(Command::Mcp {
            install: Some(host),
        }) => return install::show(host),
        Some(Command::Mcp { install: None }) => {
            let seed = cli.seed.unwrap_or_else(seed::zoo_seed);
            let landscape = landscape(cli.landscape.as_deref(), true)?;
            return proczoo_mcp::run(proczoo_mcp::Options { seed, landscape });
        }
        Some(Command::Census { png, share, submit }) => {
            let assets = Assets::load()?;
            let seed = match cli.demo {
                true => cli.seed.unwrap_or(proczoo_stage::film::HERO_SEED),
                false => cli.seed.unwrap_or_else(seed::zoo_seed),
            };
            return census::run(
                &assets,
                &census::Options {
                    png: png.as_deref(),
                    share,
                    submit,
                    seed,
                    demo: cli.demo,
                    landscape: landscape(cli.landscape.as_deref(), !cli.demo)?,
                },
            );
        }
        Some(Command::Share { out, seconds }) => {
            if cli.demo {
                anyhow::bail!("share films your own zoo, not the made-up one of --demo");
            }
            let assets = Assets::load()?;
            let seed = cli.seed.unwrap_or_else(seed::zoo_seed);
            return share::run(
                &assets,
                &share::Options {
                    out: &out,
                    seconds,
                    seed,
                    landscape: landscape(cli.landscape.as_deref(), true)?,
                },
            );
        }
        Some(Command::Zoodex { png }) => {
            let assets = Assets::load()?;
            return zoodex::show(
                &assets,
                term::detect_color(cli.color),
                png.as_deref(),
                cli.demo,
            );
        }
        Some(Command::Export {
            gif,
            mp4,
            scene,
            seconds,
            scale,
        }) => {
            let assets = Assets::load()?;
            let seed = match scene {
                export::Scene::Hero => cli.seed.unwrap_or(proczoo_stage::film::HERO_SEED),
                export::Scene::Live => cli.seed.unwrap_or_else(seed::zoo_seed),
            };
            let land = landscape(cli.landscape.as_deref(), scene == export::Scene::Live)?;
            return export::run(
                &assets,
                scene,
                land,
                seed,
                seconds,
                scale,
                gif.as_deref(),
                mp4.as_deref(),
            );
        }
        None => {}
    }
    // `--demo --snapshot`: one still of the demo zoo.
    if let (true, Some(path)) = (cli.demo, &cli.snapshot) {
        let seed = cli.seed.unwrap_or(42);
        let assets = Assets::load().context("loading built-in assets")?;
        let swap = swap_name(&cli.time)?;
        let palette = assets.palette.render_palette(swap)?;

        let (w, h) = parse_size(&cli.size)?;
        let mut film = proczoo_stage::film::Film::story(seed, w, h).in_landscape(
            landscape(cli.landscape.as_deref(), false)?,
            if cli.landscape.is_some() { seed } else { 0 },
        );
        for _ in 0..cli.tick {
            film.step();
        }
        let fb = film.frame(&assets);
        let pal = if cli.color == ColorChoice::Ansi256 {
            Palette::new(
                ansi256_map(&palette)
                    .into_iter()
                    .map(xterm256_rgb)
                    .collect(),
            )
        } else {
            palette
        };
        std::fs::write(path, png_out::encode(&fb, &pal, 6, None)?)?;
        println!(
            "wrote {} (tick {}, {w}×{h} px, ×6)",
            path.display(),
            cli.tick
        );
        return Ok(());
    }
    let assets = Assets::load().context("loading built-in assets")?;
    let forced = match cli.time.as_str() {
        // The demo is a sunny day unless asked otherwise.
        "auto" if cli.demo => Some(live::Weather::Day),
        "auto" => None,
        "day" => Some(live::Weather::Day),
        "night" => Some(live::Weather::Night),
        "heat" => Some(live::Weather::Heat),
        other => bail!("unknown --time {other:?} (auto, day, night, heat)"),
    };
    let palettes = [
        assets.palette.render_palette(None)?,
        assets.palette.render_palette(Some("night"))?,
        assets.palette.render_palette(Some("heat"))?,
    ];
    let palette = palettes[forced.unwrap_or(live::Weather::Day) as usize].clone();
    let seed = match (cli.seed, cli.demo) {
        (Some(s), _) => s,
        (None, true) => 42,
        (None, false) => seed::zoo_seed(),
    };
    let land = landscape(cli.landscape.as_deref(), !cli.demo)?;
    if let Some(path) = &cli.snapshot {
        let size = parse_size(&cli.size)?;
        let fb = live::still(&assets, seed, land, size, cli.tick)?;
        std::fs::write(path, png_out::encode(&fb, &palette, 6, None)?)?;
        println!(
            "wrote {} (your zoo, {}×{} px, ×6)",
            path.display(),
            size.0,
            size.1
        );
        return Ok(());
    }
    live::run(
        &assets,
        &palettes,
        live::Options {
            forced,
            mode: term::detect_color(cli.color),
            seed,
            landscape: land,
            cpu_report: cli.cpu_report,
            tv: cli.tv,
            share: cli.share,
            screensaver: cli.screensaver,
            read_only: cli.read_only,
            source: if cli.demo {
                live::Source::Story
            } else {
                live::Source::Probe
            },
        },
    )
}
