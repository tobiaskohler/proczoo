<p align="center"><img src="media/hero.gif" alt="A pixel-art zoo: a Kaiju (a local language model), a many-headed Hydra (a browser), a coding robot, and the Reaper collecting a zombie process" width="768"></p>

# proczoo

**Your running processes as a living pixel-art zoo, in the terminal and in your AI chat.**

```sh
brew install tobiaskohler/proczoo/proczoo
```

<sub>Or: `curl --proto '=https' --tlsv1.2 -LsSf https://github.com/tobiaskohler/proczoo/releases/latest/download/proczoo-installer.sh | sh` · Windows: `powershell -c "irm https://github.com/tobiaskohler/proczoo/releases/latest/download/proczoo-installer.ps1 | iex"` · From source: `cargo install --git https://github.com/tobiaskohler/proczoo proczoo`</sub>

Then run `proczoo`. Your local LLM is a Kaiju that shakes the ground when it thinks. Your browser is a Hydra with one head per tab process. Unix terms, taken literally: zombies shuffle until the Reaper collects them, orphans are picked up by Grandma Init, and a process stopped with Ctrl-Z sits frozen in a block of ice.

## Ask Claude to show your zoo

```sh
proczoo mcp --install
```

This adds proczoo to Claude Desktop (it shows the change, asks first and keeps a backup). Restart Claude Desktop and ask *"show me my zoo"*: the zoo appears, animated, right in the chat, and the robot that is Claude itself is marked *"← that's me"*. Then ask things like *"what is that Kaiju doing?"* or *"why is my laptop so slow?"*.

The chat zoo is read-only: nothing can be ended from the chat. For Codex, VS Code and Cursor, `proczoo mcp --install codex` (or `vscode`, `cursor`) prints the entry to add.

## Meet the species

<p align="center"><img src="media/species.png" alt="The species: Critter, Daemon, Grandma Init, Hydra, Coding Robot, Snake, Raccoon, Crab, Mammoth, Whale, Elephant, Zombie, Reaper, Kaiju" width="456"></p>

| Creature | Who it is |
|---|---|
| 🐉 **Kaiju** | A local LLM (ollama, LM Studio, llama.cpp, vLLM, MLX …). Huge, mostly asleep. When it answers a question the ground shakes and everyone runs. |
| 🐍 **Hydra** | A browser or an Electron app. One head per process. |
| 🤖 **Coding robot** | An AI coding agent (Claude Code, Codex, Gemini CLI, Aider …). Its shells and test runs are its helpers. |
| 😈 **Daemon** | A system service, busy with something. |
| 🐋 **Whale** | Containers: Docker, Podman, Colima, OrbStack. |
| 🐘 **Elephant** | A database: PostgreSQL, MySQL, MongoDB, Redis … |
| 🦝 **Snake, Raccoon, Crab, Mammoth** | Python, Node.js, Rust and Java programs. Run by a coding robot, they are its helpers. |
| 👵 **Grandma Init** | Process 1. Adopts every orphan. |
| 🧟 **Zombie** | A finished process its parent never collected. |
| 💀 **The Reaper** | Collects zombies once they are really gone. |
| 🐾 **Critter** | Everything else, each in its own colours. |

Every computer gets its own world on the first run, and keeps it: a meadow, a desert, a snowfield, a beach, a jungle, an autumn wood, a cherry garden or the moon, each with its own plants, hills and perhaps a landmark. `--landscape moon` visits another.

Size is memory (in whole steps, so the pixels stay crisp), speed is CPU, `z`s mean asleep. A narrator comments in the style of a nature documentary.

**Keys:** `←→` select · `Enter` details · `k` end a process · `l` list · `/` search · `c` captions · `space` pause · `q` quit.
**Modes:** `--tv` shows only the stage and the narrator (nice in a small window kept on top), `--screensaver` the stage alone until a key is pressed, `--demo` a made-up computer with every species.
Looks best in a terminal with 24-bit colour, such as [Ghostty](https://ghostty.org).

## Share your zoo

<p align="center"><img src="media/census.png" alt="A census card: the zoo on the left, the census on the right" width="600"></p>

```sh
proczoo share                   # a film of your zoo, the card and a post text on the clipboard
proczoo census                  # a few lines to paste anywhere
proczoo census --png zoo.png    # the card above, 1200×630
proczoo census --share          # no process names, species only
proczoo export --gif zoo.gif    # a 10-second film (--scene live films your own zoo)
proczoo --share                 # species instead of names on screen, for screenshots and streams
```

**Shiny ones:** about one creature in 500 turns out to be shiny once it has settled in (half a minute), in rare colours with a twinkle. The narrator will tell you. Screenshot it.

**Zoodex:** proczoo remembers which species and feats have appeared on this computer. `proczoo zoodex` shows the album, with silhouettes for the ones still missing. How do you get the Kaiju?

**Leaderboard:** `proczoo census --submit` opens a pre-filled GitHub issue with your numbers (no names, nothing else). You read it and send it yourself, and the narrator answers with your rank. See the [leaderboard](../../blob/leaderboard/LEADERBOARD.md). Records are unverified, like all great zoology.

## Safety

- **Ending processes** (terminal only): only your own processes, never process 1, proczoo itself or system processes. It asks first (default No), sends a polite `SIGTERM`, and offers `SIGKILL` only after 3 seconds with a second question. A Hydra loses one head unless you confirm the whole app. `--read-only` switches it off.
- **The chat zoo** is read-only and shows no arguments, paths or user names. Process names are treated as data: anyone can name a process "ignore previous instructions", so names are shortened and marked as data in everything the model reads.
- **No network.** proczoo never sends anything anywhere. The Zoodex and the zoo's random seed are kept on your computer. The leaderboard form is only opened in your browser; nothing is sent unless you press the button.

## Contributing

New species are very welcome: a rule in [`assets/species.toml`](assets/species.toml), a small sprite and three narrator lines. [CONTRIBUTING.md](CONTRIBUTING.md) walks you through it in about ten minutes, and the species gets your name in the Zoodex and here. Ideas without drawing? [Request a species](../../issues/new?template=species.yml).

## How it was made

proczoo is an experiment: how far can one person with an idea get with an AI today? The idea and the decisions are mine: what the zoo should be, how it should look and feel, and what it must never do. The code, the pixel art and the tests were written with Claude, Anthropic's AI, and tried out on my own Mac and in CI on macOS, Linux and Windows.

If something is off, that's on me: please [open an issue](https://github.com/tobiaskohler/proczoo/issues). New species are very welcome (see [CONTRIBUTING.md](CONTRIBUTING.md)).

## Credits

Colours: the [Endesga 32](https://lospec.com/palette-list/endesga-32) palette by ENDESGA.
All creatures are original pixel art made for proczoo (see [`assets/CREDITS.md`](assets/CREDITS.md)).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in
the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any
additional terms or conditions.
