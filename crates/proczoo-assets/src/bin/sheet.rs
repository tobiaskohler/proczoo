//! Review tool: renders contact sheets of all assets as PNG.
//!
//! ```sh
//! cargo run --bin sheet                # writes target/sheets/*.png
//! cargo run --bin sheet -- --out dir
//! cargo run --bin sheet -- --species whale   # one species, every frame, big
//! ```
//!
//! Sheets: `creatures.png` (every species × size × animation × facing),
//! `night.png` and `heat.png` (same with palette swaps), `silhouettes.png`
//! (the 16 px silhouette test), `palette.png` (colours, ramps, swaps).

use std::path::PathBuf;

use anyhow::{Context, Result};
use proczoo_assets::{Assets, Enclosure, PaletteDef, SizeClass};
use proczoo_render::halfblock::{ansi256_map, xterm256_rgb};
use proczoo_render::{Framebuffer, Palette, png_out};

use proczoo_render::tiny::text;

struct Ctx<'a> {
    palette: &'a PaletteDef,
    bg: u8,
    fg: u8,
}

/// One row per species × size: label, then idle/walk right-facing, then left-facing.
fn creatures(assets: &Assets, c: &Ctx) -> Framebuffer {
    let gap = 4usize;
    let mut rows: Vec<(String, Vec<Framebuffer>, usize)> = Vec::new();
    for (id, s) in &assets.species {
        for (size, sprite) in &s.sprites {
            let mut frames = Vec::new();
            for facing_left in [false, true] {
                for anim in sprite.animations.values() {
                    frames.extend(if facing_left {
                        anim.left.clone()
                    } else {
                        anim.right.clone()
                    });
                }
            }
            rows.push((format!("{id} {}", size.code()), frames, sprite.height));
        }
    }
    let label_w = 64;
    let width = rows
        .iter()
        .map(|(_, f, _)| label_w + f.iter().map(|fb| fb.width() + gap).sum::<usize>())
        .max()
        .unwrap_or(64)
        + gap;
    let height: usize = rows.iter().map(|(_, _, h)| h + gap + 2).sum::<usize>() + gap;
    let mut fb = Framebuffer::new(width, height.max(8));
    fb.clear(c.bg);
    let mut y = gap as i32;
    for (label, frames, h) in &rows {
        text(&mut fb, 2, y + (*h as i32) / 2 - 2, label, c.fg);
        let mut x = label_w as i32;
        for f in frames {
            fb.blit(f, x, y);
            x += (f.width() + gap) as i32;
        }
        y += (*h + gap + 2) as i32;
    }
    fb
}

/// A small still of the zoo: enclosure plus a few creatures, depth-sorted.
fn scene(assets: &Assets) -> Framebuffer {
    let enc = Enclosure::new(160, 90);
    let mut fb = Framebuffer::new(enc.width, enc.height);
    enc.draw(&mut fb, assets, 0, 0);
    // (species, size, animation, frame, facing_left, x, feet y)
    let cast = [
        (
            "kaiju",
            SizeClass::Kaiju,
            "idle",
            0,
            false,
            52,
            enc.ground + 6,
        ),
        (
            "zombie",
            SizeClass::L,
            "walk",
            1,
            false,
            112,
            enc.ground + 12,
        ),
        ("robot", SizeClass::L, "walk", 2, true, 140, enc.ground + 20),
        ("robot", SizeClass::S, "idle", 0, false, 96, enc.ground + 24),
        ("zombie", SizeClass::S, "walk", 0, true, 20, enc.ground + 22),
    ];
    let mut order: Vec<_> = cast.iter().collect();
    order.sort_by_key(|c| c.6);
    for &&(id, size, anim, frame, left, x, feet) in &order {
        let Some(s) = assets.species.get(id) else {
            continue;
        };
        let sprite = s.sprite_at_most(size);
        let Some(a) = sprite.animations.get(anim) else {
            continue;
        };
        let frames = if left { &a.left } else { &a.right };
        let f = &frames[frame % frames.len()];
        let (ax, ay) = sprite.anchor(left);
        fb.blit(f, x - ax, feet - ay);
    }
    fb
}

/// The palette as an xterm-256 terminal (Terminal.app) would show it.
fn xterm_palette(base: &Palette) -> Palette {
    Palette::new(ansi256_map(base).into_iter().map(xterm256_rgb).collect())
}

/// The silhouette test: every species' S sprite as a black shape on white.
fn silhouettes(assets: &Assets, c: &Ctx) -> Framebuffer {
    let ink = c.palette.outline;
    let white = c.palette.index('W').unwrap_or(1);
    let cell = 40usize;
    let n = assets.species.len().max(1);
    let mut fb = Framebuffer::new(cell * n, 36);
    fb.clear(white);
    for (i, (id, s)) in assets.species.iter().enumerate() {
        let sprite = s.sprite_at_most(SizeClass::S);
        if let Some(anim) = sprite.animations.get("idle") {
            let mut sil = anim.right[0].clone();
            for y in 0..sil.height() {
                for x in 0..sil.width() {
                    if sil.get(x, y) != 0 {
                        sil.set(x, y, ink);
                    }
                }
            }
            let x0 = (i * cell + (cell - sil.width()) / 2) as i32;
            fb.blit(&sil, x0, 4);
        }
        let short: String = id.chars().take(9).collect();
        text(&mut fb, (i * cell) as i32 + 2, 26, &short, ink);
    }
    fb
}

/// Every colour with its ramp (hi above, lo below) and the swaps.
fn palette_sheet(p: &PaletteDef, c: &Ctx) -> Result<(Framebuffer, Vec<String>)> {
    let n = p.colors().len();
    let sw = 8usize;
    let mut fb = Framebuffer::new(n * sw + 40, 5 * sw + 8);
    fb.clear(c.bg);
    for (i, col) in p.colors().iter().enumerate() {
        let x = (40 + i * sw) as i32;
        fb.fill_rect(x, 0, sw - 1, sw - 1, col.hi);
        fb.fill_rect(x, sw as i32, sw - 1, sw - 1, (i + 1) as u8);
        fb.fill_rect(x, 2 * sw as i32, sw - 1, sw - 1, col.lo);
    }
    text(&mut fb, 2, 2, "HI", c.fg);
    text(&mut fb, 2, sw as i32 + 2, "BASE", c.fg);
    text(&mut fb, 2, 2 * sw as i32 + 2, "LO", c.fg);
    text(&mut fb, 2, 3 * sw as i32 + 2, "NIGHT", c.fg);
    text(&mut fb, 2, 4 * sw as i32 + 2, "HEAT", c.fg);
    // Swap rows are drawn with base indices; the caller renders them with the swap palette.
    for i in 0..n {
        let x = (40 + i * sw) as i32;
        fb.fill_rect(x, 3 * sw as i32, sw - 1, sw - 1, (i + 1) as u8);
        fb.fill_rect(x, 4 * sw as i32, sw - 1, sw - 1, (i + 1) as u8);
    }
    let names = p
        .colors()
        .iter()
        .map(|c| format!("{} {}", c.ch, c.name))
        .collect();
    Ok((fb, names))
}

fn write(
    path: &PathBuf,
    fb: &Framebuffer,
    palette: &proczoo_render::Palette,
    scale: usize,
) -> Result<()> {
    let bytes = png_out::encode(fb, palette, scale, None)?;
    std::fs::write(path, bytes).with_context(|| format!("write {}", path.display()))?;
    println!(
        "wrote {} ({}×{})",
        path.display(),
        fb.width() * scale,
        fb.height() * scale
    );
    Ok(())
}

/// One species: every size, animation and frame in a row, facing right,
/// on light and dark ground (for drawing a new species).
fn one_species(assets: &Assets, ctx: &Ctx, id: &str) -> Result<Framebuffer> {
    let sp = assets
        .species
        .get(id)
        .with_context(|| format!("no species {id:?}"))?;
    let rows: Vec<_> = sp.sprites.values().collect();
    let cell = rows
        .iter()
        .map(|s| s.height.max(s.width))
        .max()
        .unwrap_or(16)
        + 4;
    let frames: usize = rows
        .iter()
        .map(|s| s.animations.values().map(|a| a.right.len()).sum::<usize>())
        .max()
        .unwrap_or(1);
    let grounds = [
        ctx.bg,
        ctx.palette.index('G').unwrap_or(1),
        ctx.palette.index('W').unwrap_or(1),
    ];
    let mut fb = Framebuffer::new(cell * frames, cell * rows.len() * grounds.len());
    for (gi, &ground) in grounds.iter().enumerate() {
        for (ri, s) in rows.iter().enumerate() {
            let y = ((gi * rows.len() + ri) * cell) as i32;
            fb.fill_rect(0, y, cell * frames, cell, ground);
            let mut x = 0;
            for name in ["idle", "walk"] {
                if let Some(a) = s.animations.get(name) {
                    for f in &a.right {
                        fb.blit(f, x + 2, y + 2);
                        x += cell as i32;
                    }
                }
            }
        }
    }
    Ok(fb)
}

/// Every enclosure prop, shaded, with its name.
fn props(assets: &Assets, ctx: &Ctx) -> Framebuffer {
    let names: Vec<&String> = assets.props.keys().collect();
    let (cell_w, cell_h, per_row) = (44usize, 40usize, 8usize);
    let rows = names.len().div_ceil(per_row);
    let mut fb = Framebuffer::new(cell_w * per_row, cell_h * rows);
    fb.clear(ctx.bg);
    for (i, name) in names.iter().enumerate() {
        let (cx, cy) = ((i % per_row * cell_w) as i32, (i / per_row * cell_h) as i32);
        let shaded = proczoo_assets::shade::shade(&assets.props[*name], ctx.palette);
        fb.blit(
            &shaded,
            cx + 2,
            cy + (cell_h as i32 - 8 - shaded.height() as i32).max(0),
        );
        text(
            &mut fb,
            cx + 2,
            cy + cell_h as i32 - 6,
            &name.replace('_', "-"),
            ctx.fg,
        );
    }
    fb
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut out = PathBuf::from("target/sheets");
    let mut only: Option<String> = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--out" => out = PathBuf::from(args.next().context("--out needs a directory")?),
            "--species" => only = Some(args.next().context("--species needs a species id")?),
            "-h" | "--help" => {
                println!("usage: sheet [--out DIR]");
                return Ok(());
            }
            other => anyhow::bail!("unknown argument {other:?}"),
        }
    }
    std::fs::create_dir_all(&out)?;
    let assets = Assets::load()?;
    let p = &assets.palette;
    let ctx = Ctx {
        palette: p,
        bg: p.index('d').unwrap_or(1),
        fg: p.index('w').unwrap_or(1),
    };
    let base = p.render_palette(None)?;
    if let Some(id) = only {
        let fb = one_species(&assets, &ctx, &id)?;
        write(&out.join(format!("species-{id}.png")), &fb, &base, 6)?;
        for swap in ["night", "heat"] {
            write(
                &out.join(format!("species-{id}-{swap}.png")),
                &fb,
                &p.render_palette(Some(swap))?,
                6,
            )?;
        }
        return Ok(());
    }
    let sheet = creatures(&assets, &ctx);
    write(&out.join("creatures.png"), &sheet, &base, 4)?;
    for swap in ["night", "heat"] {
        write(
            &out.join(format!("{swap}.png")),
            &sheet,
            &p.render_palette(Some(swap))?,
            4,
        )?;
    }
    write(
        &out.join("silhouettes.png"),
        &silhouettes(&assets, &ctx),
        &base,
        6,
    )?;
    write(&out.join("props.png"), &props(&assets, &ctx), &base, 4)?;
    let still = scene(&assets);
    write(&out.join("scene.png"), &still, &base, 6)?;
    write(
        &out.join("scene-night.png"),
        &still,
        &p.render_palette(Some("night"))?,
        6,
    )?;
    write(
        &out.join("scene-heat.png"),
        &still,
        &p.render_palette(Some("heat"))?,
        6,
    )?;
    write(&out.join("scene-256.png"), &still, &xterm_palette(&base), 6)?;
    write(
        &out.join("creatures-256.png"),
        &sheet,
        &xterm_palette(&base),
        4,
    )?;

    // Palette sheet: render base rows with the base palette, swap rows with the swaps.
    let (pal_fb, names) = palette_sheet(p, &ctx)?;
    let mut composed = Framebuffer::new(pal_fb.width(), pal_fb.height());
    composed.blit(&pal_fb, 0, 0);
    let mut rgba_rows = Vec::new();
    for (swap, row) in [
        (None, 0..24),
        (Some("night"), 24..32),
        (Some("heat"), 32..48),
    ] {
        let pal = p.render_palette(swap)?;
        rgba_rows.push((pal, row));
    }
    let scale = 6;
    let (w, h) = (composed.width() * scale, composed.height() * scale);
    let mut rgba = vec![0u8; w * h * 4];
    for (pal, rows) in &rgba_rows {
        let part = composed.to_rgba(pal, None);
        for y in 0..h {
            let sy = y / scale;
            if !rows.contains(&sy) && !(sy >= 48 && rows.start == 32) {
                continue;
            }
            for x in 0..w {
                let sx = x / scale;
                let src = (sy * composed.width() + sx) * 4;
                rgba[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&part[src..src + 4]);
            }
        }
    }
    let path = out.join("palette.png");
    let mut bytes = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut bytes, w as u32, h as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(&rgba)?;
    }
    std::fs::write(&path, bytes)?;
    println!(
        "wrote {} (colours left to right: {})",
        path.display(),
        names.join(", ")
    );
    Ok(())
}
