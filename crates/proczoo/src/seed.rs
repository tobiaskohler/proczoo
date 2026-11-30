//! The zoo seed: chosen at random on the first run and kept in the local
//! data directory, so every machine's zoo looks a little different but stays
//! the same from run to run. It is a plain random number: no hardware id,
//! nothing that identifies the machine, never sent anywhere.

use std::time::{SystemTime, UNIX_EPOCH};

use proczoo_assets::landscape::{self, LANDSCAPES, Landscape};

pub use proczoo_core::data_dir;

fn fresh() -> u32 {
    // Time and pid, mixed; good enough to make zoos differ.
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let mut h = (nanos as u64) ^ (u64::from(std::process::id()) << 32);
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    (h as u32).max(1)
}

fn parse(text: &str) -> Option<u32> {
    u32::from_str_radix(text.trim(), 16)
        .ok()
        .filter(|&s| s != 0)
}

/// The zoo seed for this machine, created on first use. If the data
/// directory cannot be written, a fresh seed is used for this run only.
pub fn zoo_seed() -> u32 {
    let Some(dir) = data_dir() else {
        return fresh();
    };
    let path = dir.join("seed");
    if let Some(seed) = std::fs::read_to_string(&path)
        .ok()
        .as_deref()
        .and_then(parse)
    {
        return seed;
    }
    let seed = fresh();
    let _ =
        std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, format!("{seed:08x}\n")));
    seed
}

/// This machine's landscape: chosen once from the seed and remembered by
/// name, so adding landscapes later never moves anyone's zoo. Unwritable
/// data directory: picked from the seed for this run.
pub fn zoo_landscape(seed: u32) -> &'static Landscape {
    landscape_in(data_dir(), seed)
}

fn landscape_in(dir: Option<std::path::PathBuf>, seed: u32) -> &'static Landscape {
    let pick = || LANDSCAPES[seed as usize % LANDSCAPES.len()];
    let Some(dir) = dir else {
        return pick();
    };
    let path = dir.join("landscape");
    if let Some(l) = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| landscape::by_id(t.trim()))
    {
        return l;
    }
    let l = pick();
    let _ =
        std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, format!("{}\n", l.id)));
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_only_valid_seeds() {
        assert_eq!(parse("00c0ffee\n"), Some(0xc0ffee));
        assert_eq!(parse("0"), None);
        assert_eq!(parse("not hex"), None);
        assert_ne!(fresh(), 0);
    }

    #[test]
    fn the_landscape_is_chosen_once_and_kept() {
        let dir = std::env::temp_dir().join(format!("proczoo-landscape-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let first = landscape_in(Some(dir.clone()), 1);
        assert_eq!(
            std::fs::read_to_string(dir.join("landscape"))
                .unwrap()
                .trim(),
            first.id
        );
        // Another seed (or a longer list) does not move it.
        for s in 0..10 {
            assert_eq!(landscape_in(Some(dir.clone()), s), first);
        }
        std::fs::write(dir.join("landscape"), "desert\n").unwrap();
        assert_eq!(landscape_in(Some(dir.clone()), 1).id, "desert");
        // Every landscape comes up for some seed.
        for l in LANDSCAPES {
            assert!(
                (0..64).any(|s| landscape_in(None, s) == *l),
                "{} never chosen",
                l.id
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
