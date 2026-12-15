# ok_doa2_converter

Converts your own Dead or Alive 2 Hardcore disc (PlayStation 2, USA SLUS-20071 or Japan SLPS-25026) into a pack of its fighters,
motions and stages for OpenKumite (an open-source 3D fighting game engine, a separate project), and **doa2conv**, a
research tool that converts every asset of the disc into modern formats, runs the game's own code headless in an EE
emulator and serves a local HTML5 gallery (`--features cli`; docs/doa2conv.md). Dead or Alive 2 in OpenKumite is an
alpha.

The OpenKumite browser worker calls `pack::convert_disc` with a data track and a
`PackVfs`. It reads individual ROM members on demand and publishes the pack index
after a successful conversion. Native builds use the same conversion with a folder.
The real-disc test compares both outputs after reopening the pack.

> **Unofficial.** ok_doa2_converter is not affiliated with, endorsed or sponsored by Koei Tecmo. Dead or Alive is a
> trademark of Koei Tecmo. This repository contains no game data: you need your own legally obtained disc, which the
> converter reads on your computer. Do not ask for, or share, disc images or converted files.

It reads Dead or Alive 2 Hardcore USA (SLUS-20071) and Japan (SLPS-25026) only and refuses any other disc
(`src/pack.rs`, from `SYSTEM.CNF`; the executable's tables per release: `character::RELEASES`). The research tool's
`ee` emulator runs both (`ee::machine::Release`; on the USA disc X confirms, and the pad script starts after the
memory card notice: `start@700:3,start@800:3,cross@1000,cross@1100,cross@1200` reaches a STORY fight). Images: everything `ok_converter_common::disc` opens (.iso, .cue/.bin, .chd, ... also inside .zip / .7z).

## OpenKumite's pack

    cargo build --release --features cli
    ./target/release/doa2conv pack "DOA2 - Hardcore (USA) (En,Ja,Fr,De,Es,It).iso" pack/

The pack's layout and its format number are described at the top of `src/pack.rs`; OpenKumite lists Dead or Alive 2
when the pack is installed as its `packs/doa2/`.

Tests on the real disc: `T_DOA2=<image> cargo test --release` (unset: skipped). `sh check.sh` runs formatting, clippy,
the tests and cargo deny, as CI does.

## Layout

| Path | What |
|---|---|
| `src/pack.rs` | OpenKumite's pack |
| `src/gameplay.rs` | the pack's fight data (`gameplay/*.json`) from the fighters' `bin/*.bin` and the executable |
| `src/*.rs` (others), `ee/`, `gallery/`, `tools/` | doa2conv as the user wrote it (rustfmt skips it) |
| `docs/doa2conv.md` | doa2conv's pipeline, gallery and output |
| `docs/formats/` | the disc's formats, with Python reference decoders and the Python EE emulator |

## License

MIT (`LICENSE`).
