//! Converts a PNG (finished pixel art) into `.pxl` text on stdout.
//!
//! ```sh
//! cargo run --bin pxl-import -- art/hydra_walk.png --anim walk --frame-width 64 >> assets/creatures/hydra/XL.pxl
//! ```

use anyhow::{Context, Result, bail};
use proczoo_assets::{Assets, import, pxl};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut input = None;
    let mut anim = "idle".to_string();
    let mut frame_width = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--anim" => anim = args.next().context("--anim needs a name")?,
            "--frame-width" => {
                frame_width = Some(
                    args.next()
                        .context("--frame-width needs a number")?
                        .parse()?,
                )
            }
            "-h" | "--help" => {
                println!("usage: pxl-import FILE.png [--anim NAME] [--frame-width PX]");
                return Ok(());
            }
            other if input.is_none() && !other.starts_with('-') => input = Some(other.to_string()),
            other => bail!("unknown argument {other:?}"),
        }
    }
    let input = input.context("missing input PNG")?;
    let bytes = std::fs::read(&input).with_context(|| format!("read {input}"))?;
    let palette = Assets::embedded_palette()?;
    let frames = import::png_to_frames(&bytes, &palette, &anim, frame_width)?;
    print!("{}", pxl::write(&frames, &palette));
    Ok(())
}
