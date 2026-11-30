//! `proczoo share`: everything for a post in one go. Films a few seconds of
//! this computer's zoo (in its own world) as a GIF, makes the census card,
//! writes a short post text and puts it on the clipboard. No process name
//! appears anywhere, and nothing is sent: the files and the text are for the
//! person to post themselves.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use proczoo_assets::Assets;
use proczoo_assets::landscape::Landscape;
use proczoo_core::{PROJECT_URL, data_dir};
use proczoo_motion::TICK_HZ;
use proczoo_render::{Framebuffer, Rgb, gif_out, tiny};
use proczoo_zoo::census::Census;
use proczoo_zoo::zoodex::Zoodex;

use crate::census::{card_png, say};
use crate::export::live_film;

pub struct Options<'a> {
    pub out: &'a Path,
    pub seconds: u32,
    pub seed: u32,
    pub landscape: &'static Landscape,
}

/// Seconds of film, and frames per second (GIF limits: X takes up to 5 MB
/// from phones, 350 frames, 1280×1080).
const FPS: u32 = 10;

/// The line under the film, so a repost still says where it came from.
pub fn banner_text() -> String {
    format!(
        "MY PROCZOO · {}",
        PROJECT_URL.trim_start_matches("https://").to_uppercase()
    )
}

/// The frame with a band underneath carrying `text`.
pub fn with_banner(assets: &Assets, frame: &Framebuffer, text: &str) -> Framebuffer {
    let ix = |c: char| assets.palette.index(c).unwrap_or(1);
    let band = 9;
    let mut fb = Framebuffer::new(frame.width(), frame.height() + band);
    fb.fill_rect(0, frame.height() as i32, frame.width(), band, ix('K'));
    fb.blit(frame, 0, 0);
    let x = (frame.width() as i32 - tiny::width(text) as i32).max(2) / 2;
    tiny::text(&mut fb, x, frame.height() as i32 + 2, text, ix('g'));
    fb
}

/// The post: a few numbers (never a name), a question, the link. Fits X's
/// 280 characters whatever the numbers.
pub fn post_text(c: &Census) -> String {
    let mut facts = vec![format!(
        "{} creature{}",
        c.creatures,
        if c.creatures == 1 { "" } else { "s" }
    )];
    if c.shinies > 0 {
        facts.push(format!(
            "{} shiny one{} ✨",
            c.shinies,
            if c.shinies == 1 { "" } else { "s" }
        ));
    }
    if let Some((_, bytes)) = &c.kaiju {
        facts.push(format!(
            "a {:.1} GB Kaiju",
            *bytes as f64 / (1u64 << 30) as f64
        ));
    }
    if let Some((_, heads, _)) = &c.hydra {
        facts.push(format!(
            "a Hydra with {heads} head{}",
            if *heads == 1 { "" } else { "s" }
        ));
    }
    if c.robots > 0 {
        facts.push(format!(
            "{} coding robot{}",
            c.robots,
            if c.robots == 1 { "" } else { "s" }
        ));
    }
    if c.zombies > 0 {
        facts.push(format!(
            "{} zombie{}",
            c.zombies,
            if c.zombies == 1 { "" } else { "s" }
        ));
    }
    facts.truncate(4);
    let list = match facts.len() {
        1 => facts[0].clone(),
        n => format!("{} and {}", facts[..n - 1].join(", "), facts[n - 1]),
    };
    format!(
        "My computer is a zoo 🦁 {list}. What lives in yours? {} #proczoo",
        PROJECT_URL.trim_start_matches("https://")
    )
}

/// Puts `text` on the clipboard with the system's own tool, if there is one.
fn copy_to_clipboard(text: &str) -> bool {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let tries: &[&[&str]] = if cfg!(target_os = "macos") {
        &[&["pbcopy"]]
    } else if cfg!(windows) {
        &[&["clip"]]
    } else {
        &[
            &["wl-copy"],
            &["xclip", "-selection", "clipboard"],
            &["xsel", "--clipboard", "--input"],
        ]
    };
    for cmd in tries {
        let Ok(mut child) = Command::new(cmd[0])
            .args(&cmd[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        // Windows' clip reads UTF-16 (with its mark); otherwise the emoji
        // would arrive garbled.
        let bytes: Vec<u8> = if cfg!(windows) {
            [0xFEFFu16]
                .into_iter()
                .chain(text.encode_utf16())
                .flat_map(u16::to_le_bytes)
                .collect()
        } else {
            text.as_bytes().to_vec()
        };
        let ok = child
            .stdin
            .take()
            .is_some_and(|mut s| s.write_all(&bytes).is_ok());
        if ok && child.wait().is_ok_and(|s| s.success()) {
            return true;
        }
    }
    false
}

pub fn run(assets: &Assets, opts: &Options) -> Result<()> {
    say(&format!(
        "Filming your zoo for {} seconds (no names are shown) …",
        opts.seconds + 3
    ));
    let mut film = live_film(opts.seed)?.in_landscape(opts.landscape, opts.seed);
    let banner = banner_text();
    let n = opts.seconds * FPS;
    let mut frames = Vec::with_capacity(n as usize);
    for _ in 0..n {
        frames.push(with_banner(assets, &film.frame(assets), &banner));
        for _ in 0..TICK_HZ / FPS {
            film.step();
        }
    }
    let palette = assets.palette.render_palette(None)?;
    let gif = gif_out::encode(&frames, &palette, 4, Rgb(0, 0, 0), (100 / FPS) as u16, 150)?;

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    let census = Census::of(&film.state, now);
    let mut dex = Zoodex::load(data_dir().map(|d| Zoodex::file(&d)));
    dex.observe(&film.state, now);
    let _ = dex.save();
    let date = jiff::ZonedDateTime::now().date().to_string();
    let card = card_png(
        assets,
        &film,
        &census,
        &date,
        true,
        dex.progress(),
        opts.seed,
    )?;

    std::fs::create_dir_all(opts.out).with_context(|| format!("making {}", opts.out.display()))?;
    let gif_path: PathBuf = opts.out.join("proczoo-zoo.gif");
    let card_path: PathBuf = opts.out.join("proczoo-census.png");
    std::fs::write(&gif_path, &gif).with_context(|| format!("writing {}", gif_path.display()))?;
    std::fs::write(&card_path, &card)
        .with_context(|| format!("writing {}", card_path.display()))?;

    let text = post_text(&census);
    let copied = copy_to_clipboard(&text);
    say(&format!(
        "\nReady to post:\n  {}  (the film, {} KB)\n  {}  (the card)\n\n{text}\n\n{}",
        gif_path.display(),
        gif.len() / 1024,
        card_path.display(),
        if copied {
            "The text is on your clipboard. Nothing has been sent anywhere."
        } else {
            "Copy the text above. Nothing has been sent anywhere."
        }
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn census(n: usize) -> Census {
        Census {
            creatures: n,
            zombies: n,
            orphans: n,
            kaiju: Some(("secret-model-server".into(), u64::MAX / 4)),
            hydra: Some(("Top Secret Browser".into(), n, 1 << 40)),
            robots: n,
            daemons: n,
            asleep: n,
            species: Default::default(),
            oldest_days: 3650,
            shinies: n,
        }
    }

    /// The post names no process and fits X's 280 characters, also with
    /// absurd numbers.
    #[test]
    fn the_post_is_short_and_names_nothing() {
        for n in [1, 7, 412, usize::MAX] {
            let t = post_text(&census(n));
            assert!(t.chars().count() <= 280, "{} chars: {t}", t.chars().count());
            assert!(!t.contains("secret") && !t.contains("Secret"), "{t}");
            assert!(t.contains("github.com/") && t.contains("#proczoo"), "{t}");
        }
        let quiet = Census {
            creatures: 3,
            ..Census::default()
        };
        assert!(post_text(&quiet).contains("3 creatures. What lives"));
    }

    /// The film carries the address in its own pixels and stays within
    /// what X accepts.
    #[test]
    fn the_banner_fits_the_stage() {
        let assets = Assets::load().unwrap();
        let text = banner_text();
        assert!(
            tiny::width(&text) <= proczoo_stage::widget::STAGE_W,
            "{text}"
        );
        let frame = Framebuffer::new(
            proczoo_stage::widget::STAGE_W,
            proczoo_stage::widget::STAGE_H,
        );
        let fb = with_banner(&assets, &frame, &text);
        let (w, h) = (fb.width() * 4, fb.height() * 4);
        assert!(w <= 1280 && h <= 1080, "{w}×{h}");
        const { assert!(FPS * 20 <= 350, "frames for the longest film") };
    }
}
