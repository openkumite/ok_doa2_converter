# doa2conv

Converts assets from your own copy of **Dead or Alive 2 Hardcore (PS2, SLPS-25026)** into
modern formats, and builds a local HTML5 gallery to browse them.

Everything runs locally. The gallery server only listens on 127.0.0.1.

## Pipeline

```sh
cargo build --release --features cli
B=./target/release/doa2conv

$B unpack "DOA2 - Hardcore (Japan) (EnJaFrDeEsIt).zip" -o work/doa2.iso  # stream ISO out of the zip
$B extract work/doa2.iso -o work/raw        # ISO9660 -> 13 files (SLPS_250.26, ROM_00.BIN, ...)
$B unrom work/raw -o work/files             # ROM_00.BIN -> 1722 named files
python3 -I tools/gen_stage_placements.py     # run each stage's own game code (EE emulator) -> work/stage_placements/
caffeinate -i python3 -I tools/gen_menu.py   # boot the game in the emulator and capture the menus -> work/menu/menu.json (~1.5 h, resumable)
python3 -I tools/gen_menu_bg.py              # record the game's camera for the 3D stage behind each menu screen (~10 min)
$B convert work/files -o out                # all phases (or -p audio,video,image,icon,model,motion,stage)
$B serve out                                # http://127.0.0.1:8080/ (next free port if busy)
```

`convert` merges results into `out/manifest.json`, so you can re-run a single phase
without redoing the others.

## Gallery

* **Fighters**: pick a fighter and costume; the move list is always visible and every move plays on
  any costume (Space play/pause, `[` `]` previous/next move, `,` `.` step a frame).
* **Levels**: each stage opens on an automatic overview of its fighting area (the camera scores
  candidate viewpoints by raycasting so it never starts inside walls or props). Orbit mode by default;
  press F or W/A/S/D to fly (Q/E down/up, Shift fast, wheel = speed), R resets, "Whole stage" frames
  everything. Deep link: `#levels/stage05`.

## Output

| Source | Output | Notes |
|---|---|---|
| `sound/*.int` | `music/*.ogg` + `.wav` | stereo PCM16, 0x200-byte L/R interleave, 44.1 kHz |
| `sound/*.hd` + `*.bd` | `audio/bank/<bank>/*.ogg/.wav` | Sony IECS banks, PS-ADPCM, per-sample rate from `Vagi` |
| `sound/<ch>/*.vb` | `audio/voice/<ch>/*.ogg/.wav` | raw PS-ADPCM, 22050 Hz |
| `dat/movie/*.ipu` | `video/*.mp4` | PS2 IPU via ffmpeg, upscaled 2x, H.264 |
| `**/*.tgs` | `images/**.png` | GS upload packets replayed through an emulated GS VRAM (swizzle-correct PSMCT32/16, T8, T4, T8H, T4HL/HH, CLUT CSM1); gallery pictures are stitched from 256x256 tiles |
| `dat/icon/*.ico` | `models/icon/*.glb` | PS2 memory-card icons |
| `dat/char/**` | `models/char/<costume>.glb` | skinned, 23-bone skeleton read from the executable; joint seams (shoulders, elbows, wrists, hips, knees, waist, neck) blend between two bones using the per-vertex weights from `.dat`; strips assembled exactly as the game's VU1 microcode does (`docs/formats/character.md`) |
| `bin/<char>.mot` | animations in the first costume of each character (`<id>00.glb`) | 30 fps, about 230-300 moves per fighter (`docs/formats/motion.md`) |
| menus (game code) | `menu/menu.json` | every title, mode select, options and stage select screen as the game draws it (sprites, colours, blending, animation timing), with transitions, sounds, music and the game's camera for the 3D stage behind each screen; played back by the Menu tab (`docs/formats/menu.md`) |
| `dat/stage/**` | `models/stage/*.glb` | the stage as the game draws it in its normal state: the chunk list and every prop transform come from running the stage's own code in an EE emulator (`tools/gen_stage_placements.py`, `docs/formats/stage.md` section 7); alternative/event geometry and debris are left out; pre-lit vertex colours |

Ogg files are Opus at 128 kbps, made with ffmpeg (`libopus`). Pass `--no-ogg` to write WAV only.

## Disc layout notes

* The ISO9660 directory lists only 13 files. LBA 262 to 1572500 is zero padding.
* `ROM_00.BIN` has no usable directory of its own. The file table is inside the executable:
  1722 `{char* "host0:<path>", u32 0}` records, followed by `{u32 offset, u32 size}`
  pairs (see `src/rom.rs`). The tool finds these tables by pattern, not fixed addresses.

## Known limitations

* **Animation uses the game's own pose builder** (decoded from the executable; see `docs/formats/motion.md`
  section 12): pelvis, chest and head are chained, and arms and legs use the game's two-bone IK with the
  hinge axis taken from the motion data. Moves were authored for a shared reference skeleton, so on each
  fighter's own skeleton 2-15% of hand and foot targets are out of reach and get clamped (straight limb).
  The game does exactly the same. Special-case behaviour driven at run time (eyes and head look-at,
  floor tilt on slopes) is not reproduced. The m_-only characters (Loran, Mama, Wakabs, Young Tina, Dog)
  only have a few intro motions, which fit their bodies poorly.
* Physics-driven parts (cloth panels, Tengu's wings, some accessories) hang straight down in the bind pose and
  do not move in animations.
* Stage particles, billboards and flip-book effects spawned by effect code (not the stage's draw list) are not included; animated props are frozen at their first frame.
* `sNN_dat.bin` (collision height map and wall outline) is documented but not exported.
* The 60 fps motion rate is assumed from the game's tick rate.
