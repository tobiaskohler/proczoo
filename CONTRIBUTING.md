# Contributing to proczoo

Thank you! The most fun way to help is a **new species**. Bug reports, narrator
lines and ideas are welcome too. If you don't want to draw, open a
[species request](../../issues/new?template=species.yml) and someone else may pick it up
(look for the label `good first species`).

## A new species in about ten minutes

A species is three things: **a rule** (which programs become it), **a sprite**
(16 pixels tall, from the zoo's palette) and **three narrator lines**. Say we
add an otter for Go programs. Its id is `otter`.

### 1. The rule

Add a block to [`assets/species.toml`](assets/species.toml). The comments at the
top of that file explain the matching; the first matching rule wins, so put
specific rules before general ones.

```toml
[[rule]]
species = "otter"
group = "app"              # a program and its children form one creature
tool = true                # run by a coding robot, it is the robot's helper
names = ["gopls", "dlv"]
```

### 2. The sprite

Make a folder `assets/creatures/otter/` with two files.

`anim.json` says how it moves, and who drew it:

```json
{
  "species": "otter",
  "name": "Otter",
  "credit": "@your-github-name",
  "shading": "auto",
  "sizes": { "S": { "file": "S.pxl", "anchor": [8, 15] } },
  "animations": { "idle": { "fps": 3 }, "walk": { "fps": 8 } }
}
```

`S.pxl` is the drawing: one character per pixel, `.` for transparent, 16 rows per
frame, each frame under an `@animation index` line. `idle` needs 2 to 4 frames,
`walk` 4 to 6. The characters are the colours of [`assets/palette.toml`](assets/palette.toml)
(the zoo uses only those 32 colours). Draw flat shapes: with `"shading": "auto"`
the outline and the light are added for you. The anchor is the point between the
feet, where the creature stands. Copy [`assets/creatures/critter/S.pxl`](assets/creatures/critter/S.pxl)
to start from something that works.

Bigger sizes (`M` 24, `L` 32, `XL` 48 pixels tall) are optional: without them
the zoo uses the biggest one you made.

Look at your creature with

```sh
cargo run --bin sheet -- --species otter   # every frame of it, big, on three grounds
cargo run --bin sheet                     # all creatures in target/sheets/creatures.png
cargo run --release        # your real zoo, if the program is running
```

### 3. Three narrator lines

Add a list to [`assets/captions.toml`](assets/captions.toml), nature-documentary
style. `{name}` is the program's name:

```toml
species_otter = [
  "{name} floats on its back, holding a goroutine. It will not share.",
  "An otter: {name}. It cracks problems on its belly, one at a time.",
  "{name} dives in. Concurrently.",
]
```

Gentle jokes only: "put to sleep", not violence.

### 4. Its name and its Zoodex page

- Its display name: the `name` in `anim.json`, and the same in `species_title` in
  [`crates/proczoo-zoo/src/narrator.rs`](crates/proczoo-zoo/src/narrator.rs).
- Its Zoodex entry: one line in `ENTRIES` in
  [`crates/proczoo-zoo/src/zoodex.rs`](crates/proczoo-zoo/src/zoodex.rs)
  (title, rarity, a hint for people who haven't found it yet) and the condition in
  `earned` right below. Your `credit` from `anim.json` appears in the Zoodex as
  "discovered by".
- Its place in the album: `SPECIES` in
  [`crates/proczoo-stage/src/album.rs`](crates/proczoo-stage/src/album.rs), then
  `PROCZOO_REGENERATE=1 cargo test -p proczoo-stage icons_are_current` for its portrait.
- A line in [`assets/CREDITS.md`](assets/CREDITS.md): `otter — discovered by @you`.

### 5. Check and send

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The chat widget carries its own copy of the sprites. If a test says the widget
data is out of date, regenerate it and rebuild the widget:

```sh
PROCZOO_REGENERATE=1 cargo test -p proczoo-stage committed_widget_data
cd crates/proczoo-mcp/widget && npm ci && npm run build
```

Then open a pull request with a screenshot of your creature. Thank you!

## The rules for art

- **Original designs only.** No brand logos or mascots, not even redrawn. Many projects
  have an animal mascot: draw a plain animal of your own, never theirs.
- **The palette only**, and integer pixels: no smooth scaling, no anti-aliasing.
- At 16 pixels the creature must still be recognisable as a silhouette.

## Everything else

- Run the tests above before sending a change; CI runs them on macOS, Linux and Windows.
- **Ending processes and the MCP server are safety-critical.** Changes there need
  tests, and "safe" wins over "fun". Process names are data that strangers control:
  never put them anywhere a program or a model would read them as instructions.
- proczoo never uses the network. Please keep it that way.
- Contributions are dual-licensed MIT OR Apache-2.0, like the project.
