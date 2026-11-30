//! `proczoo census`: the zoo in a few lines (or a picture card) to post,
//! and `--submit` to send it to the leaderboard yourself. Nothing is ever
//! sent by proczoo: `--submit` only opens a pre-filled form in the browser,
//! and the person reads it and presses the button (or not).

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use proczoo_assets::Assets;
use proczoo_assets::landscape::Landscape;
use proczoo_core::{PROJECT_URL, ProcessSnapshot, data_dir};
use proczoo_motion::TICK_HZ;
use proczoo_probe::Probe;
use proczoo_render::png_out;
use proczoo_stage::card::{self, Card, Look};
use proczoo_stage::film::Film;
use proczoo_stage::widget::{STAGE_H, STAGE_W};
use proczoo_zoo::census::Census;
use proczoo_zoo::narrator::{Captions, Narrator};
use proczoo_zoo::zoodex::Zoodex;

pub struct Options<'a> {
    pub png: Option<&'a Path>,
    pub share: bool,
    pub submit: bool,
    pub seed: u32,
    /// The hero scene's made-up computer instead of this one (for
    /// pictures and tests; the Zoodex is left alone).
    pub demo: bool,
    /// The landscape on the picture card.
    pub landscape: &'static Landscape,
}

/// Prints a line; a closed pipe (`proczoo census | head`) is not an error.
pub fn say(text: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stdout(), "{text}");
}

fn now_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

/// Two readings a second apart (CPU shares need the time between).
fn reading() -> Result<ProcessSnapshot> {
    let mut probe = Probe::new()?;
    probe.snapshot();
    std::thread::sleep(Duration::from_secs(1));
    Ok(probe.snapshot())
}

pub fn run(assets: &Assets, opts: &Options) -> Result<()> {
    if opts.demo && opts.submit {
        anyhow::bail!("--submit is for your own zoo, not the made-up one of --demo");
    }
    let (snap, now) = if opts.demo {
        (
            proczoo_stage::story::hero::snapshot(8),
            proczoo_stage::story::EPOCH + 8,
        )
    } else {
        (reading()?, now_s())
    };
    let date = jiff::ZonedDateTime::now().date().to_string();
    // The film settles the zoo: everyone hatched, standing in place.
    let still = snap.clone();
    let mut film = Film::new(
        Box::new(move |_| (still.clone(), Vec::new())),
        opts.seed,
        STAGE_W,
        STAGE_H,
        8,
    )
    .in_landscape(opts.landscape, if opts.demo { 0 } else { opts.seed });
    if !opts.demo {
        film.zoo.set_seed(opts.seed);
    }
    for _ in 0..6 * TICK_HZ {
        film.step();
    }
    let census = Census::of(&film.state, now);
    let path = data_dir().map(|d| Zoodex::file(&d)).filter(|_| !opts.demo);
    let mut dex = Zoodex::load(path);
    dex.observe(&film.state, now);
    let _ = dex.save();
    let progress = dex.progress();

    say(&format!(
        "{}\n📖 Zoodex {}/{}",
        census.text(&date, opts.share),
        progress.0,
        progress.1
    ));

    if let Some(path) = opts.png {
        let png = card_png(
            assets, &film, &census, &date, opts.share, progress, opts.seed,
        )?;
        std::fs::write(path, png).with_context(|| format!("writing {}", path.display()))?;
        say(&format!("wrote {} (1200×630)", path.display()));
    }

    if opts.submit {
        let url = submit_url(&census.submission(&date, progress), &date);
        say(&format!(
            "\nThis is everything that would be sent (numbers only, no names):\n\n{}\n\n\
             Opening the form in your browser. Nothing is sent until you press\n\
             \"Create\" there yourself. If no browser opens, use this link:\n{url}",
            census.submission(&date, progress)
        ));
        let _ = open_browser(&url);
    }
    Ok(())
}

/// The picture card (PNG bytes). With `share`, no process name appears.
pub fn card_png(
    assets: &Assets,
    film: &Film,
    census: &Census,
    date: &str,
    share: bool,
    progress: (usize, usize),
    seed: u32,
) -> Result<Vec<u8>> {
    let lines = card_lines(census, share);
    let caption = (!share).then(|| caption(film, seed)).flatten();
    let stage = film.frame(assets);
    let footer = PROJECT_URL.trim_start_matches("https://");
    let fb = card::render(
        assets,
        &Card {
            stage: &stage,
            date,
            lines: &lines,
            caption: caption.as_deref(),
            zoodex: Some(progress),
            footer,
        },
    );
    let palette = assets.palette.render_palette(None)?;
    Ok(png_out::encode(&fb, &palette, 1, None)?)
}

/// Words that belong together stay on one line ("9.2 GB", "5 heads").
fn glue(s: &str) -> String {
    let mut out = String::new();
    let mut prev_digit = false;
    for c in s.chars() {
        if c == ' ' && prev_digit {
            out.push('\u{a0}');
        } else {
            out.push(c);
        }
        prev_digit = c.is_ascii_digit();
    }
    out
}

/// The census as the picture card shows it: a headline, then each star
/// with its details underneath.
fn card_lines(c: &Census, share: bool) -> Vec<(Look, String)> {
    let plural =
        |n: usize, one: &str, many: &str| glue(&format!("{n} {}", if n == 1 { one } else { many }));
    let gb = |b: u64| glue(&format!("{:.1} GB", b as f64 / (1u64 << 30) as f64));
    let mut out = vec![(Look::Head, plural(c.creatures, "creature", "creatures"))];
    if let Some((name, bytes)) = &c.kaiju {
        out.push((Look::Fact, "Kaiju".into()));
        out.push((
            Look::Detail,
            if share {
                gb(*bytes)
            } else {
                format!("{name}, {}", gb(*bytes))
            },
        ));
    }
    if let Some((name, heads, _)) = &c.hydra {
        out.push((Look::Fact, "Hydra".into()));
        let h = plural(*heads, "head", "heads");
        out.push((Look::Detail, if share { h } else { format!("{name}, {h}") }));
    }
    let mut first = true;
    for (n, one, many) in [
        (c.shinies, "shiny one!", "shiny ones!"),
        (c.robots, "coding robot", "coding robots"),
        (c.zombies, "zombie", "zombies"),
        (c.orphans, "orphan", "orphans"),
        (c.daemons, "daemon", "daemons"),
    ] {
        if n > 0 {
            out.push((
                if first { Look::Fact } else { Look::More },
                plural(n, one, many),
            ));
            first = false;
        }
    }
    out
}

/// What the narrator would say about this zoo right now.
fn caption(film: &Film, seed: u32) -> Option<String> {
    let mut n = Narrator::new(Captions::builtin(), seed);
    let mut state = film.state.clone();
    state.events.clear();
    n.observe(&state, 0, now_s());
    n.observe(&state, 30, now_s());
    n.current(30).map(|c| format!("\"{c}\""))
}

/// The pre-filled issue form (`.github/ISSUE_TEMPLATE/census.yml`; its
/// `census` field takes the submission).
pub fn submit_url(submission: &str, date: &str) -> String {
    format!(
        "{PROJECT_URL}/issues/new?template=census.yml&title={}&census={}",
        encode(&format!("Census {date}")),
        encode(submission)
    )
}

/// Percent-encoding for a query value (everything but unreserved bytes).
fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Asks the system to open `url` in the default browser.
fn open_browser(url: &str) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    let mut cmd = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(windows) {
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else {
        Command::new("xdg-open")
    };
    cmd.arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proczoo_zoo::census::SUBMISSION_HEADER;

    #[test]
    fn the_form_link_carries_the_submission() {
        let url = submit_url("proczoo-census v1\nrobots 3", "2026-11-29");
        assert!(url.starts_with(PROJECT_URL));
        assert!(url.contains("template=census.yml"));
        assert!(url.contains("&census=proczoo-census%20v1%0Arobots%203"));
        assert!(!url.contains(' ') && !url.contains('\n'));
    }

    /// The leaderboard parser's tests read this file: they test what this
    /// program really sends. Regenerate with
    /// `PROCZOO_REGENERATE=1 cargo test -p proczoo submission_fixture`.
    #[test]
    fn submission_fixture_is_current() {
        let census = Census {
            creatures: 412,
            zombies: 3,
            orphans: 1,
            kaiju: Some(("ollama".into(), 22_400 << 20)),
            hydra: Some(("Google Chrome".into(), 38, 6 << 30)),
            robots: 4,
            daemons: 214,
            asleep: 300,
            species: Default::default(),
            oldest_days: 41,
            shinies: 1,
        };
        let text = census.submission("2026-11-29", (9, 17)) + "\n";
        assert!(text.starts_with(SUBMISSION_HEADER));
        assert!(!text.contains("ollama") && !text.contains("Chrome"));
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../.github/scripts/fixtures/submission.txt"
        );
        if std::env::var_os("PROCZOO_REGENERATE").is_some() {
            std::fs::create_dir_all(Path::new(path).parent().unwrap()).unwrap();
            std::fs::write(path, &text).unwrap();
        }
        // Git on Windows may check the file out with CRLF line ends.
        let committed = std::fs::read_to_string(path)
            .unwrap_or_default()
            .replace("\r\n", "\n");
        assert_eq!(committed, text, "regenerate the fixture");
    }
}
