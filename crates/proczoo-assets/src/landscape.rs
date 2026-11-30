//! Landscapes: every computer's zoo stands in its own world (a meadow, a
//! desert, the moon …), and within it its own arrangement (which plants,
//! which hills, perhaps a landmark). Only the painting changes; the
//! geometry (sky height, ground line, where creatures walk) is the same
//! everywhere, so motion, the chat widget and click targets never depend on
//! it. Colours are codes of the one palette, so night and heat swaps work.

/// The shape of the far hills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hills {
    /// Gentle rolling hills.
    Rolling,
    /// Flat-topped mesas with steep sides.
    Mesas,
    /// Pointed mountains.
    Peaks,
    /// A flat sea on the horizon.
    Sea,
}

/// One landscape.
#[derive(Debug, PartialEq, Eq)]
pub struct Landscape {
    /// Stable id (stored per computer; never rename).
    pub id: &'static str,
    pub title: &'static str,
    pub sky: char,
    /// Stars in the sky (the moon), in this colour.
    pub stars: Option<char>,
    pub clouds: bool,
    pub far: char,
    pub far_shape: Hills,
    pub near: char,
    /// Fence rails and posts, if there is a fence.
    pub fence: Option<char>,
    /// Plants along the fence line; each world mixes them in its own way.
    pub shrubs: &'static [&'static str],
    /// Small things scattered on the ground.
    pub ground_props: &'static [&'static str],
    /// Big things on the horizon; most worlds get one of them.
    pub landmarks: &'static [&'static str],
    /// Something in the sky; some worlds get it.
    pub sky_props: &'static [&'static str],
    pub ground: char,
    /// The lit edge where the ground meets the hills.
    pub ground_edge: char,
    /// Specks in the ground: light and dark.
    pub speck_light: char,
    pub speck_dark: char,
}

/// The classic meadow: what the demo, the hero film and the tests show
/// (with arrangement 0, the classic one).
pub const MEADOW: Landscape = Landscape {
    id: "meadow",
    title: "Meadow",
    sky: 'S',
    stars: None,
    clouds: true,
    far: 'w',
    far_shape: Hills::Rolling,
    near: 'F',
    fence: Some('u'),
    shrubs: &["bush", "tree", "bush", "sunflower"],
    ground_props: &["flower", "flower_blue", "flower", "mushroom"],
    landmarks: &["windmill", "barn"],
    sky_props: &["balloon"],
    ground: 'G',
    ground_edge: 'L',
    speck_light: 'L',
    speck_dark: 'F',
};

pub const DESERT: Landscape = Landscape {
    id: "desert",
    title: "Desert",
    sky: 'S',
    stars: None,
    clouds: true,
    far: 'r',
    far_shape: Hills::Mesas,
    near: 'o',
    fence: None,
    shrubs: &["cactus", "barrel_cactus", "cactus", "dead_tree"],
    ground_props: &["pebble", "pebble", "skull"],
    landmarks: &["pyramid"],
    sky_props: &[],
    ground: 't',
    ground_edge: 'e',
    speck_light: 'e',
    speck_dark: 'u',
};

pub const SNOW: Landscape = Landscape {
    id: "snow",
    title: "Snowfield",
    sky: 'S',
    stars: None,
    clouds: true,
    far: 'g',
    far_shape: Hills::Peaks,
    near: 'w',
    fence: None,
    shrubs: &["pine_snow", "pine", "pine_snow"],
    ground_props: &["snow_tuft", "snow_tuft", "pebble"],
    landmarks: &["igloo", "snowman"],
    sky_props: &[],
    ground: 'W',
    ground_edge: 'w',
    speck_light: 'w',
    speck_dark: 'g',
};

pub const BEACH: Landscape = Landscape {
    id: "beach",
    title: "Beach",
    sky: 'S',
    stars: None,
    clouds: true,
    far: 'B',
    far_shape: Hills::Sea,
    near: 'e',
    fence: None,
    shrubs: &["palm"],
    ground_props: &["shell", "starfish", "pebble"],
    landmarks: &["lighthouse", "sandcastle"],
    sky_props: &["balloon"],
    ground: 't',
    ground_edge: 'e',
    speck_light: 'e',
    speck_dark: 'u',
};

pub const JUNGLE: Landscape = Landscape {
    id: "jungle",
    title: "Jungle",
    sky: 'S',
    stars: None,
    clouds: true,
    far: 'G',
    far_shape: Hills::Rolling,
    near: 'V',
    fence: None,
    shrubs: &["fern", "tree", "fern", "palm"],
    ground_props: &["red_flower", "mushroom", "red_flower"],
    landmarks: &["temple"],
    sky_props: &[],
    ground: 'F',
    ground_edge: 'G',
    speck_light: 'G',
    speck_dark: 'V',
};

pub const AUTUMN: Landscape = Landscape {
    id: "autumn",
    title: "Autumn Wood",
    sky: 'S',
    stars: None,
    clouds: true,
    far: 'o',
    far_shape: Hills::Rolling,
    near: 'r',
    fence: Some('m'),
    shrubs: &["autumn_tree", "autumn_tree", "bush"],
    ground_props: &["pumpkin", "leaves", "mushroom", "leaves"],
    landmarks: &["scarecrow", "barn"],
    sky_props: &["balloon"],
    ground: 'G',
    ground_edge: 'L',
    speck_light: 'Y',
    speck_dark: 'r',
};

pub const MOON: Landscape = Landscape {
    id: "moon",
    title: "The Moon",
    sky: 'K',
    stars: Some('W'),
    clouds: false,
    far: 'd',
    far_shape: Hills::Mesas,
    near: 's',
    fence: None,
    shrubs: &["crystal"],
    ground_props: &["crater", "pebble", "crater"],
    landmarks: &["rocket", "flag"],
    sky_props: &["planet"],
    ground: 'g',
    ground_edge: 'w',
    speck_light: 'w',
    speck_dark: 's',
};

pub const SAKURA: Landscape = Landscape {
    id: "sakura",
    title: "Cherry Garden",
    sky: 'S',
    stars: None,
    clouds: true,
    far: 'w',
    far_shape: Hills::Peaks,
    near: 'F',
    fence: None,
    shrubs: &["cherry_tree", "cherry_tree", "pine"],
    ground_props: &["petals", "lantern", "petals"],
    landmarks: &["torii"],
    sky_props: &[],
    ground: 'G',
    ground_edge: 'L',
    speck_light: 'k',
    speck_dark: 'F',
};

/// Every landscape, in a fixed order. A computer's landscape is chosen once
/// and remembered by id, so adding one here never moves anyone's zoo. Once
/// released, a landscape's lists and colours are frozen too (a world is
/// arranged by picking from them): add a new landscape instead of changing
/// one (`released_worlds_stay_the_same` guards this).
pub const LANDSCAPES: &[&Landscape] = &[
    &MEADOW, &DESERT, &SNOW, &BEACH, &JUNGLE, &AUTUMN, &MOON, &SAKURA,
];

pub fn by_id(id: &str) -> Option<&'static Landscape> {
    LANDSCAPES.iter().copied().find(|l| l.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Assets;

    #[test]
    fn ids_are_unique_and_every_colour_and_prop_exists() {
        let assets = Assets::load().unwrap();
        let mut ids: Vec<_> = LANDSCAPES.iter().map(|l| l.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), LANDSCAPES.len());
        for l in LANDSCAPES {
            for c in [
                l.sky,
                l.far,
                l.near,
                l.ground,
                l.ground_edge,
                l.speck_light,
                l.speck_dark,
            ]
            .into_iter()
            .chain(l.fence)
            .chain(l.stars)
            {
                assert!(
                    assets.palette.index(c).is_some(),
                    "{}: no colour {c:?}",
                    l.id
                );
            }
            assert!(
                !l.shrubs.is_empty() && !l.ground_props.is_empty(),
                "{}",
                l.id
            );
            for prop in l
                .shrubs
                .iter()
                .chain(l.ground_props)
                .chain(l.landmarks)
                .chain(l.sky_props)
            {
                assert!(assets.props.contains_key(*prop), "{}: no prop {prop}", l.id);
            }
            assert_eq!(by_id(l.id), Some(*l));
        }
    }
}
