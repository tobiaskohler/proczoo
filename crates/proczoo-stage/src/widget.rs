//! What the chat widget needs from Rust.
//!
//! * [`pack`]: every picture the widget draws (sprites, enclosure, palettes),
//!   as plain data, generated from `assets/` so widget and terminal share one
//!   source. The widget build inlines it.
//! * [`state_json`]: the compact zoo state the server sends on every poll.
//! * [`story_fixture`]: the demo story run through the Rust scene and drawing,
//!   tick by tick. The widget's TypeScript port must reproduce it exactly
//!   (same placements, same pixels), which is how the two implementations of
//!   the motion spec are held together without WASM.

use proczoo_assets::landscape::Landscape;
use proczoo_assets::{Assets, Enclosure, SizeClass, shade};
use proczoo_motion::TICK_HZ;
use proczoo_motion::live::{Effect, LiveScene};
use proczoo_render::Framebuffer;
use proczoo_zoo::{Rules, Zoo, ZooState};
use serde_json::{Value, json};

use crate::stage;

/// The widget's fixed logical stage, integer-scaled to fit the chat.
pub const STAGE_W: usize = 192;
pub const STAGE_H: usize = 108;

/// One character per pixel: palette index → character.
const ALPHABET: &[u8; 64] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ-_";

/// One character per pixel; runs of four or more as `~<char><count>.`
/// (the alphabet has digits, so the count is closed by a dot).
fn encode(fb: &Framebuffer) -> String {
    let px = fb.pixels();
    let mut out = String::with_capacity(px.len() / 2);
    let mut i = 0;
    while i < px.len() {
        let c = char::from(ALPHABET[usize::from(px[i]).min(63)]);
        let mut n = 1;
        while i + n < px.len() && px[i + n] == px[i] {
            n += 1;
        }
        if n >= 4 {
            out.push('~');
            out.push(c);
            out.push_str(&n.to_string());
            out.push('.');
        } else {
            (0..n).for_each(|_| out.push(c));
        }
        i += n;
    }
    out
}

fn frame_json(fb: &Framebuffer) -> Value {
    json!({ "w": fb.width(), "h": fb.height(), "px": encode(fb) })
}

fn size_code(s: SizeClass) -> &'static str {
    match s {
        SizeClass::S => "S",
        SizeClass::M => "M",
        SizeClass::L => "L",
        SizeClass::XL => "XL",
        SizeClass::Kaiju => "K",
    }
}

fn hex(rgb: (u8, u8, u8)) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb.0, rgb.1, rgb.2)
}

/// Widths (px) the zoo assumes per size rank, after shrinking for the stage.
pub fn rank_widths(stage_height: usize) -> [u32; 5] {
    const WIDTHS: [u32; 5] = [16, 24, 32, 52, 72];
    let steps = stage::step_down(stage_height);
    std::array::from_fn(|r| WIDTHS[r.saturating_sub(steps)])
}

/// Everything the widget draws, for a stage of `w`×`h`.
/// The landscape behind the widget's zoo: the sky colour and the scenery
/// (hills, fence, ground) at the widget's size. Sent once to the widget,
/// which otherwise shows the meadow baked into its pack.
pub fn scenery_json(assets: &Assets, landscape: &'static Landscape, variety: u32) -> Value {
    let enc = Enclosure::with(STAGE_W, STAGE_H, landscape).varied(variety);
    let mut scenery = Framebuffer::new(STAGE_W, STAGE_H);
    enc.draw_scenery(&mut scenery, assets, 0);
    json!({
        "id": landscape.id,
        "sky": assets.palette.index(landscape.sky).unwrap_or(1),
        "clouds": landscape.clouds,
        "scenery": frame_json(&scenery),
    })
}

pub fn pack(assets: &Assets, w: usize, h: usize) -> Value {
    let enc = Enclosure::new(w, h);
    let p = &assets.palette;
    let palettes: serde_json::Map<String, Value> = [
        ("day", None),
        ("night", Some("night")),
        ("heat", Some("heat")),
    ]
    .into_iter()
    .map(|(name, swap)| {
        let pal = p.render_palette(swap).expect("built-in swaps exist");
        // Index 0 is transparent; colours start at 1.
        let colors: Vec<Value> = std::iter::once(json!(null))
            .chain(pal.colors().iter().map(|c| json!(hex((c.0, c.1, c.2)))))
            .collect();
        (name.to_string(), Value::Array(colors))
    })
    .collect();
    // Characters used by the overlays (z, ice, mud, sweat …).
    let ink: serde_json::Map<String, Value> = "WCSBwgsnmuyOetKDdkhEpPRrYLGF"
        .chars()
        .filter_map(|c| p.index(c).map(|i| (c.to_string(), json!(i))))
        .collect();
    // The ice recolouring by brightness, baked (no floats in the widget).
    let ice: Vec<u8> = (0..=255u8)
        .map(|i| {
            let ix = |c| p.index(c).unwrap_or(1);
            if i == 0 {
                0
            } else {
                let l = p.luma(i);
                if l > 0.75 {
                    ix('W')
                } else if l > 0.45 {
                    ix('C')
                } else if l > 0.2 {
                    ix('S')
                } else {
                    ix('B')
                }
            }
        })
        .collect();

    // The enclosure without sky and clouds; the widget fills the sky and
    // drifts the clouds itself, exactly like `Enclosure::draw`.
    let sky = p.index('S').unwrap_or(1);
    let mut scenery = Framebuffer::new(w, h);
    enc.draw_scenery(&mut scenery, assets, 0);
    let clouds: Vec<Value> = cloud_layout(&enc)
        .into_iter()
        .map(|(sprite, x0, y)| json!({ "sprite": sprite, "x0": x0, "y": y }))
        .collect();
    let cloud_sprites: Vec<Value> = ["cloud", "cloud_small"]
        .iter()
        .map(|n| {
            let src = assets
                .props
                .get(*n)
                .or_else(|| assets.props.get("cloud"))
                .expect("cloud prop");
            frame_json(&shade::shade(src, p))
        })
        .collect();

    let mut species = serde_json::Map::new();
    for (name, sp) in &assets.species {
        let mut sizes = serde_json::Map::new();
        for (size, sprite) in &sp.sprites {
            let mut anims = serde_json::Map::new();
            for (an, anim) in &sprite.animations {
                anims.insert(
                    an.clone(),
                    json!({
                        "fps": anim.fps,
                        "right": anim.right.iter().map(frame_json).collect::<Vec<_>>(),
                        "left": anim.left.iter().map(frame_json).collect::<Vec<_>>(),
                    }),
                );
            }
            sizes.insert(
                size_code(*size).to_string(),
                json!({ "w": sprite.width, "h": sprite.height, "anchor": [sprite.anchor.0, sprite.anchor.1], "anims": anims }),
            );
        }
        species.insert(
            name.clone(),
            json!({ "name": sp.meta.name, "sizes": sizes }),
        );
    }
    let (lo, hi) = enc.walk_band();
    json!({
        "version": 1,
        "alphabet": std::str::from_utf8(ALPHABET).expect("ascii"),
        "stage": { "w": w, "h": h, "ground": enc.ground, "band": [lo, hi], "steps": stage::step_down(h), "rank_widths": rank_widths(h) },
        "tick_hz": TICK_HZ,
        "palettes": palettes,
        "ink": ink,
        "ice": ice,
        "sky": sky,
        "scenery": frame_json(&scenery),
        "clouds": { "span": w as i32 + 60, "items": clouds, "sprites": cloud_sprites },
        "shiny": stage::shiny_map(assets),
        "coats": stage::CRITTER_COATS.iter().map(|c| c.iter().map(|&ch| p.index(ch).unwrap_or(1)).collect::<Vec<_>>()).collect::<Vec<_>>(),
        "species": species,
    })
}

/// (sprite 0/1, x before drift, y) of each cloud, as `Enclosure::draw` places them.
fn cloud_layout(enc: &Enclosure) -> Vec<(usize, i32, i32)> {
    enc.clouds(0)
}

/// The compact zoo state the widget receives on every poll.
pub fn state_json(state: &ZooState, caption: Option<&str>, weather: &str) -> Value {
    let creatures: Vec<Value> = state
        .visible
        .iter()
        .map(|c| {
            json!({
                "id": c.id,
                "species": c.species,
                "label": c.label,
                "rank": c.rank,
                "mood": c.mood,
                "heads": c.heads,
                "helpers": c.helpers,
                // Whole percent: the motion rules are integer-only.
                "cpu": c.cpu_percent.clamp(0.0, 10_000.0).round() as u32,
                "rss": c.rss_bytes,
                "own": c.own_user,
                "orphan": c.orphan,
                "me": c.me,
                "shiny": c.shiny,
                "processes": c.members.len(),
            })
        })
        .collect();
    json!({
        "creatures": creatures,
        "events": state.events,
        "total_processes": state.total_processes,
        "creature_count": state.visible.len() + state.hidden.len(),
        "zombies": state.zombies,
        "herds": state.herds,
        "swapping": state.swapping,
        "caption": caption,
        "weather": weather,
    })
}

/// The same rounding the widget sees, applied before the Rust scene syncs.
fn as_widget_sees(state: &ZooState) -> ZooState {
    let mut s = state.clone();
    for c in &mut s.visible {
        c.cpu_percent = c.cpu_percent.clamp(0.0, 10_000.0).round();
    }
    s
}

fn fnv(bytes: &[u8]) -> u32 {
    let mut h = 0x811c_9dc5u32;
    for &b in bytes {
        h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    }
    h
}

/// The demo story through zoo, scene and drawing, as the widget must
/// reproduce it: one zoo state per second, placements every 4 ticks and a
/// checksum of the drawn frame every 10 ticks, and every 100 ticks the same
/// frame in the desert (the landscape the server sends replaces the meadow).
pub fn story_fixture(assets: &Assets, seconds: u32) -> Value {
    let (w, h) = (STAGE_W, STAGE_H);
    let enc = Enclosure::new(w, h);
    let desert = Enclosure::with(w, h, &proczoo_assets::landscape::DESERT).varied(7);
    let mut zoo = Zoo::new(Rules::builtin());
    zoo.set_stage(w as u32, rank_widths(h));
    let mut scene = LiveScene::new(42, w, enc.walk_band());
    let mut states = Vec::new();
    let mut frames = Vec::new();
    // One creature is made shiny (the story's zoo has no seed, so nothing
    // shines by chance), so the widget's shiny drawing is checked too.
    let read = |zoo: &mut Zoo, t: u32| {
        let (snap, ev) = crate::story::reading(t);
        let mut st = zoo.update(&snap, &ev, 12);
        for c in st.visible.iter_mut().chain(st.hidden.iter_mut()) {
            c.shiny = c.label.as_str() == "vim";
        }
        st
    };
    let st = read(&mut zoo, 0);
    states.push(state_json(&st, None, "day"));
    scene.sync(&as_widget_sees(&st));
    for tick in 1..=seconds * TICK_HZ {
        scene.step();
        if tick % TICK_HZ == 0 {
            let st = read(&mut zoo, tick / TICK_HZ);
            states.push(state_json(&st, None, "day"));
            scene.sync(&as_widget_sees(&st));
        }
        if tick % 4 == 0 || tick % 10 == 0 {
            let mut rec = serde_json::Map::new();
            rec.insert("tick".into(), json!(tick));
            if tick % 4 == 0 {
                let ps: Vec<Value> = scene
                    .placements()
                    .iter()
                    .map(|p| {
                        let effect = match p.effect {
                            Effect::None => json!(null),
                            Effect::Egg { age } => json!(["egg", age]),
                            Effect::Sparkle { age } => json!(["sparkle", age]),
                            Effect::Puff { age } => json!(["puff", age]),
                        };
                        json!([
                            p.id.map_or(0, |i| i.pid),
                            p.species,
                            p.size,
                            p.anim,
                            p.anim_ticks,
                            p.facing_left,
                            p.x,
                            p.feet_y,
                            effect,
                            p.sprite
                        ])
                    })
                    .collect();
                rec.insert("placements".into(), Value::Array(ps));
                let (dx, dy) = scene.shake();
                rec.insert("shake".into(), json!([dx, dy]));
            }
            if tick % 10 == 0 {
                let bg = stage::render_background(assets, &enc, stage::cloud_drift(scene.tick()));
                let (fb, _) =
                    stage::draw_live(assets, &enc, &scene.placements(), None, scene.tick(), bg);
                let fb = stage::shaken(&fb, scene.shake());
                rec.insert("checksum".into(), json!(fnv(fb.pixels())));
            }
            if tick % 100 == 0 {
                let bg =
                    stage::render_background(assets, &desert, stage::cloud_drift(scene.tick()));
                let (fb, _) =
                    stage::draw_live(assets, &desert, &scene.placements(), None, scene.tick(), bg);
                let fb = stage::shaken(&fb, scene.shake());
                rec.insert("desert".into(), json!(fnv(fb.pixels())));
            }
            frames.push(Value::Object(rec));
        }
    }
    json!({
        "seed": 42,
        "stage": [w, h],
        "max_visible": 12,
        "states": states,
        "frames": frames,
        "landscape": scenery_json(assets, &proczoo_assets::landscape::DESERT, 7),
        // A landscape without clouds: its background at cloud drift 40.
        "moon": scenery_json(assets, &proczoo_assets::landscape::MOON, 3),
        "moon_background": fnv(stage::render_background(
            assets,
            &Enclosure::with(w, h, &proczoo_assets::landscape::MOON).varied(3),
            40,
        )
        .pixels()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The widget's committed data matches what the assets produce now.
    #[test]
    fn committed_widget_data_is_current() {
        let assets = Assets::load().unwrap();
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../proczoo-mcp/widget");
        let pack_now = serde_json::to_string(&pack(&assets, STAGE_W, STAGE_H)).unwrap();
        let fixture_now = serde_json::to_string(&story_fixture(&assets, 64)).unwrap();
        let regenerate = std::env::var_os("PROCZOO_REGENERATE").is_some();
        for (rel, now) in [
            ("src/generated/pack.json", &pack_now),
            ("fixtures/story.json", &fixture_now),
        ] {
            let path = format!("{root}/{rel}");
            if regenerate {
                std::fs::create_dir_all(std::path::Path::new(&path).parent().unwrap()).unwrap();
                std::fs::write(&path, now).unwrap();
                continue;
            }
            let committed = std::fs::read_to_string(&path).unwrap_or_default();
            assert!(
                committed == *now,
                "{rel} is out of date: run PROCZOO_REGENERATE=1 cargo test -p proczoo-stage committed_widget_data"
            );
        }
    }

    /// Every species has a name for people, the same in the narrator as in
    /// its sprite's anim.json (the widget shows the latter).
    #[test]
    fn every_species_has_its_title() {
        let assets = Assets::load().unwrap();
        for (id, sp) in &assets.species {
            assert_eq!(
                proczoo_zoo::narrator::species_title(id),
                sp.meta.name,
                "{id}"
            );
        }
    }

    #[test]
    fn scenery_plus_sky_and_clouds_is_the_background() {
        let assets = Assets::load().unwrap();
        for (land, drift) in proczoo_assets::landscape::LANDSCAPES
            .iter()
            .flat_map(|l| [0, 7, 300].map(|d| (*l, d)))
        {
            let enc = Enclosure::with(STAGE_W, STAGE_H, land).varied(drift as u32 + 5);
            let full = stage::render_background(&assets, &enc, drift);
            let mut rebuilt = Framebuffer::new(STAGE_W, STAGE_H);
            let sent = scenery_json(&assets, land, drift as u32 + 5);
            let sky = sent["sky"].as_u64().unwrap() as u8;
            rebuilt.fill_rect(0, 0, STAGE_W, enc.ground as usize, sky);
            let span = STAGE_W as i32 + 60;
            let clouds = if sent["clouds"] == json!(true) {
                cloud_layout(&enc)
            } else {
                Vec::new()
            };
            for (sprite, x0, y) in clouds {
                let name = if sprite == 0 { "cloud" } else { "cloud_small" };
                let src = shade::shade(assets.props.get(name).unwrap(), &assets.palette);
                rebuilt.blit(&src, (x0 + drift).rem_euclid(span) - 30, y);
            }
            let mut scenery = Framebuffer::new(STAGE_W, STAGE_H);
            enc.draw_scenery(&mut scenery, &assets, 0);
            assert_eq!(sent["scenery"], frame_json(&scenery), "{}", land.id);
            rebuilt.blit(&scenery, 0, 0);
            assert!(rebuilt == full, "{} drift {drift}", land.id);
        }
    }
}
