# DOA2 Hardcore menus: state machine, sprite draw path, sound (`work/menu/menu.json`)

This document describes how the menus of SLPS_250.26 work, how `tools/gen_menu.py` captures them, and
what `work/menu/menu.json` contains. Addresses are SLPS_250.26 virtual addresses (text VA 0x200000 =
file 0x1000, data VA 0x3C6000 = file 0x1C7000, `$gp` = 0x67F570).

Tags: **[code]** read from the disassembly; **[emu]** observed by running the game's own code in the
emulator; **[inferred]** interpretation only.

Reference implementation: `docs/formats/menu_ref.py` (built on `ee_emu.py`); generator: `tools/gen_menu.py`.

```
python3 -I tools/gen_menu.py [-j JOBS] [--png] [--fresh]      # writes work/menu/menu.json (+ work/menu/png/)
python3 -I docs/formats/menu_ref.py boot DIR                   # boot to the title, DIR/title.snap
python3 -I docs/formats/menu_ref.py render SNAP OUT.png        # render the next frame of a snapshot
```

## 1. Approach: run the whole game

Stage code (stage.md section 7) could be called function by function. The menus cannot: they are
coroutines that wait for frames, load files and poll the pad. So `menu_ref.Machine` boots the executable
from `main` (0x2BA290) and runs the real main loop. Only the following are replaced **[emu]**:

| address | what | replacement |
|---|---|---|
| 0x2B8850, 0x2B4FA0, 0x2B87E8, 0x2B50A8, 0x3BEC88 | IOP reboot / module load, CD + display init, SIF RPC init, sound driver bind | return |
| 0x3BF2F8 / 0x3BF4A8 / 0x3BF660 | sceSifBindRpc / CallRpc / CheckStatRpc | bind succeeds, calls return 0 |
| 0x3BC400..0x3BCC80 | kernel syscall stubs | return 0 (SifDmaStat -1) |
| **0x2B6010** | the game's IOP command function (`cmd`, `args`) | 0xC00 = load file `args[0]` (host file table index) to `args[1]`, read from `work/files`, then bump the completion counter `args[2]` that command 0x8C00 polls. Other commands are logged and ignored |
| 0x3B2930 / 0x3B2A70 / 0x3B2BA8 | sceMcSync / GetInfo / GetDir | every memory card request finishes at once with "no card" (-11) |
| 0x3AC858, 0x3ABF88, 0x3AC260, 0x3ABF40 | scePadGetSlotMax, GetState, InfoMode, Read | one DualShock in port 0, state "stable"; Read returns the buttons of the simulated pad |
| **0x3A60F0** | sceGsSyncV | end of frame: the emulator stops here; returns the field (alternating 0/1) |
| **0x2AEBB0** | scratchpad -> MFIFO packet kick | the packet is kept for the VIF1 parser (section 4) |
| 0x2AE890, 0x2AF298, 0x2AF468, 0x2AF5F8, 0x2AFB58, 0x2AFD20 | psp chunk draw entries (stage.md 7.3) | only record which chunk was drawn (3D is not rendered; this makes a menu frame ~10x faster) |
| 0x3B68F0 | printf | return |

The main thread stack is set as crt0 (0x200008) does: `SetupThread(stack 0x693200, size 0x2000)`.
DMA channel writes finish at once (the STR bit is cleared when CHCR is written). The CPU is
`menu_ref.CPU`: `ee_emu.CPU` plus VCALLMS/VCALLMSR (VU0 micro subroutines, skipped and counted),
MTSAB/MTSAH/QFSRV and the lane-wise MMI0/MMI1 add/sub/compare/min/max ops.

A frame costs about 0.1 s in a menu (about 1 s with the 3D drawing code enabled). Boot to the title takes
464 frames, about 8 s.

Language: `u8 [0x4A6E2E]` (= system data 0x4A61C8 + 0xC66) selects the language, 0 jpn, 1 usa, 2 fra,
3 ger, 4 ita, 5 esp **[code]**: the select-sheet loader 0x2F8E90 loads `u16 [0x5E4478 + 8*lang + 8 ..]`
(`select/<lang>/{chr,mod,stg,tag}_sel`) and the OPTIONS language item (0x2FAE88) writes it. The
generator sets it to 1 (USA) at frame 3 of the boot, which is what choosing English in the options does.

## 2. Boot, scenes and the task scheduler

- **Scheduler [code]**: 18 cooperative tasks at 0x681100, 8 bytes each `{u16 state (0 free, 1 waiting,
  2 new), u16 wait, u32 sp}`. `0x200400(fn, slot)` creates a task with stack `0x693200 - 0x1000*slot`;
  `0x20044C(n)` sleeps n frames; `0x20061C` ends the task; `0x200100` (called once per frame by main)
  resumes every task whose wait has elapsed. The saved return address at `[sp]` of a waiting task tells
  which function it is in (`Machine.tasks()`).
- **Main task 0x286DB8 [code]** (slot 0) loops on the scene byte `u8 [0x67B373]` with the jump table
  0x656220: 0 = 0x2877D0 (menus), 1 = 0x287908/0x289BC0 (fight), 2 = 0x2875B8 (boot / title), 3 = 0x287FF8,
  4 = 0x288548.
- **Boot sequence [emu]**: TECMO logo (sheet `ranking` image 0), START; the "no memory card" notice
  (`base` font); START; title. The no-card notice appears because libmc reports no card.
- **Title [code]**: task 0x2470E0, sub-state `u8 [0x67B38C]` (jump table 0x638260). State 1 = logo:
  0x2483A8 draws `ranking` images 2, 5, 1 (logo) and 7 (copyright); 0x248330 blinks image 6
  ("PRESS START BUTTON", 45 frames on / 45 off). After 390 frames the screen flashes white and the
  title switches to state 5, the attract demo (stage/character files are preloaded during the logo).
  START (0x2477F8 path) goes to the menus.

## 3. The menu state machine

The menus run in task 0x2DD1B8 (slot 1) with the context at **0x5E32E0** **[code]**:

```
loop:  0x2DD398(ctx)                      per-frame common work
       s = u8 ctx[0x328]  (0x5E3608)       menu state
       if s < 13: call table0x5E3230[s](ctx)
       if s >= 13: leave (0x2DE478) -> game
```

| state | handler | screen (observed) |
|---|---|---|
| 0 | 0x2DF560 | MODE SELECT (cursor `u8 ctx[0x32D]` = 0x5E360D, 0..10: STORY, TIME ATTACK, SURVIVAL, TAG BATTLE, TEAM BATTLE, VERSUS, SPARRING, WATCH, UPS, BATTLE REC., OPTIONS) |
| 1 | 0x2E02B8 | CHARACTER SELECT (out of scope, treated as an exit) |
| 2 | 0x2E2E58 | STAGE SELECT |
| 3 | 0x2E3A68 | TAG BATTLE ENTRY SELECT |
| 4 | 0x2E41D0 | OPTIONS and its pages |
| 5..12 | 0x2E8770, 0x2E87E0, 0x2E9440, 0x30ABE8, 0x2E4258, 0x308850, 0x309268, 0x30A9E0 | 6 = SPARRING ENTRY SELECT, 7 = BATTLE REC. select; see the coverage table for the others that were reached |

Other menu tasks seen in mode select: 0x2F6CA8, 0x2F7600 (3D background stage), 0x2EA0B8, 0x30AEF8,
0x2F0428 **[emu]**. Each screen's own cursor lives in the menu context or in its handler's statics; the
explorer does not need them (section 6).

Mode select loads (0x2F8E90 / 0x2DD290) `select/cmn/{chr,mod,stg,tag}_sel`, `select/usa/...`, `option`,
`ups`, `base`, then `stage02` (psp, dat, tgs) for the 3D background **[emu]**.

## 4. How a 2D sprite reaches the GS

**Game side [code]:** `0x264200(desc)` queues one sprite: `desc+0` = sprite id (< 3492) into the
definition table at 0x4B1090 (16 bytes per id; `+0xC` texture entry, `+0xE` CLUT entry, both indexes
into the 16-byte table at 0x4B9220), `desc+8` = layer (< 11). Sheets are registered by
`0x2661B8(slot, tgs address)` after the tgs is loaded (e.g. `ranking` -> 0x8B0000). Each frame
0x263C64 turns the queue into a DMA source chain in the double buffer 0x4C8270 + 352*`u8 [0x67BC5C]`,
and 0x264128 starts it on the GIF channel (D2_TADR, CHCR 0x105). The chain uploads each texture straight
from the tgs in RAM (`ref` tags to chunk+0x20 = the chunk's BITBLTBUF/TRXPOS/TRXREG/TRXDIR + IMAGE
packet) and then draws REGLIST sprites (PRIM, RGBAQ, UV, XYZ2). The desc layout beyond id and layer
(x/y as 16-bit with flags, scale floats) is **[inferred]**.

Some primitives (register setup, frame masks, some overlays) are sent through VIF1 instead: the game
builds VIF packets in the scratchpad and 0x2AEBB0 copies them into the MFIFO ring (0x700000); they
contain `ref` DMA tags to GIF packets in RAM sent with VIF DIRECTHL.

**Capture side [emu]:** `Machine` collects, in issue order, every GIF channel chain (from D2_TADR when
CHCR is written with STR) and every MFIFO kick (walked as a VIF1 chain with TTE: cnt/ref/refs/call/ret/end,
VIF codes parsed for DIRECT/DIRECTHL, UNPACK/MPG/STROW skipped). `menu_ref.GS` interprets PACKED,
REGLIST and IMAGE GIF packets: PRIM, RGBAQ, ST/UV, XYZ2/XYZF2 (vertex kick), TEX0/TEX1/CLAMP, ALPHA,
TEST, SCISSOR, XYOFFSET. For each IMAGE transfer it records the destination block pointer (BITBLTBUF.DBP)
and the RAM address of the packet; `Machine.owner()` maps that address to the loaded file, tgs chunk and
**image ordinal** (count of chunks with `misc & 3 == 0` up to that chunk, i.e. the `sprite_NNN.png` index
of the converter). A textured primitive's TEX0.TBP0 is looked up in that table, so every record is
labelled with `sheet` + `image` from the actual upload, not guessed from sizes. CLUT uploads (`misc&3 == 2`)
are mapped the same way; a record gets `clut` only when its palette comes from another image.

Coordinates: XYOFFSET is (1728, 1936) with 1936.5 on odd fields (interlace). The integer part is
subtracted, so the same sprite has the same coordinates in both fields. Each field is 640x224 (FRAME
FBW 10, SCISSOR 0..639 x 0..223); menu.json uses the 640x448 display frame (y * 2).

## 5. Sound and music

- **Sound effects [code]**: `se_play 0x2B68A8(id)`. Ids below 55 are sent as `{0xFD, 0x10, 0, id+12,
  0, 127, 0}` to SE port 0, ids 55..4095 the same on port 1, via 0x3B35E8 (IOP sound queue at 0x6A99E8).
  Port 0 / 1 play the banks `sound/fight_se1` / `sound/fight_se2` (loaded at boot as host files 2..5)
  **[inferred from the banks]**: both .hd files have a single program whose split blocks cover exactly
  notes 12..66 (fight_se1) and 67..90 (fight_se2), i.e. ids 0..54 and 55..78. The note selects a split
  block -> Sset -> Smpl -> **Vagi index** (`menu_ref.se_sound`). Menu ids seen: 35 cursor move (fight_se1
  Vagi 1), 36 confirm (Vagi 22), 41 cancel/back (Vagi 11). Splits with two samples (stereo/layers) list
  both in `layers`.
- **Music [code]**: `bgm_play 0x2B51F8(id)` keeps the current id at `s32 [0x5C28A4]`; the file is
  `u32 [0x5C1B00 + 4*id]`, a host file index of a `sound/*.int` stream (id 14 = `sel_sng`, the menu music).
  menu.json gives the `.int` base name per screen (`music`) and the id (`bgm_id`). The title has no BGM
  (id -1) **[emu]**.

## 6. Capture method (tools/gen_menu.py)

- **State identity [emu]**: after an input, frames are run until the set of (sheet, image, rect, uv)
  draws has been unchanged for 30 frames (max 400). Then 64 more frames are run and the draws present in
  all 64 frames form the state's static signature; with the scene byte and menu state byte it is hashed
  into the state id. Blinking, pulsing and fading parts drop out of the signature, so a state is the same
  whatever the animation phase.
- **Exploration**: breadth first from two roots: mode select (title + START) and stage select (mode select,
  down to SPARRING, confirm, confirm SINGLE, then confirm until the menu state is 2). From every state
  every input (up, down, left, right, circle, cross, start) is tried from the saved snapshot. Character
  select, the fight and the attract demo are exits (`external:...`), not expanded. In the option pages
  (menu state 4) a left/right that changes a value creates a state that is captured but not expanded, so
  value combinations are not enumerated.
- **Loop capture**: 360 frames are recorded from each state's snapshot. The smallest period P <= 180 for
  which frame i and i+P agree (to 0.5 px and 2 colour units) on at least 98% of the frames is the loop;
  otherwise the first 180 frames are kept with `loop: false`. Frames are run-length coded.
- **SFX / music / links**: the `se_play` calls seen while an input is processed give the effect; the
  BGM byte gives the music. A confirm that starts a fight stops the probe as soon as the scene byte becomes 1
  and reads the stage number from `u8 [0x67B160 + u8 [0x67B1CE]]`; when that was not recorded the link
  is the stage whose psp the stage select is drawing as its 3D preview (both agree on the two states
  checked: stage 9 and stage 20).
- Long runs: the explorer needs about 1.5 h on 10 cores and the Mac must not sleep (`caffeinate -i`);
  an idle sleep only pauses it. Every step is cached in `work/menu/cache` and the run resumes.

## 7. menu.json

```
{"framebuffer": [640, 448], "notes": {...},
 "screens": {"<state>": {"name", "music": "<int name>|null", "bgm_id",
                         "frames": [[draw, ...], ...], "durations": [n, ...], "fps": 60, "loop", "period",
                         "game_state": {"scene", "menu_state", "title_state"},
                         "background_3d": {"<psp path>": chunk draws per frame}, "state_hash", ...}},
 "transitions": {"<state>": {"up"|"down"|"left"|"right"|"confirm"|"cancel"|"start": "<state>|external:...",
                             "_music_on_<input>": "<int name>"}},
 "sfx": {"<state>": {"<input>": {"bank": "fight_se1", "index": <Vagi>, "note", "se_id", "layers"?}}},
 "links": {"<stage select state>": {"stage": NN}},
 "external": {"external:<name>": {"reached_from": [state, input]}}}
```

A draw (in draw order):

| key | meaning |
|---|---|
| `sheet`, `image` | `dat/sprite/...` (tgs without `/sprite.tgs`) and the image ordinal = `out/images/sprite/<path>/sprite/sprite_NNN.png` |
| `uv` | `[u0, v0, u1, v1]` texels; u0,v0 maps to x0,y0 (u1 < u0 = mirrored) |
| `rect` | `[x0, y0, x1, y1]` in the 640x448 frame |
| `rgba` | GS vertex colour, 128 = 1.0 |
| `blend` | `none` (opaque), `alpha` ((Cs-Cd)·As+Cd), `add` (Cs·As+Cd), `alpha_fix`/`add_fix` (FIX/128 instead of As, `fix`), else `abcdABCD` raw |
| `tfx`, `tcc`, `filter` | texture function (modulate: texel·rgba/128), alpha from texture, bilinear or nearest |
| `scissor` | clip rectangle when it is not the full frame |
| `atest` | alpha test (method, ref, fail) when enabled |
| `ztest`, `z` | depth test (`greater`/`gequal`) and the sprite depth: such sprites only cover pixels where the 3D background did not draw (e.g. the black full-screen sprite behind the title) |
| `clut` | palette from another image (`{sheet, image}`) |
| `path` | 2 = sent through VIF1 DIRECT rather than the GIF channel |
| `prim`, `verts`, `vrgba`, `vuv` | non-sprite primitives (triangles, lines) |

No rotation was observed: every menu primitive is an axis-aligned GS SPRITE; scaling is expressed by
rect size vs uv size.

## 8. Coverage (run of 2026-11-26)

263 screens, 963 transitions, 1267 distinct (run-length coded) frames, 217 632 draw records, 22.9 MB.
Validation (`--png` renders every screen's first frame with `menu_ref.render`; a checker walked every
record): 0 textured draws without a resolved sheet/image, 0 rects outside the frame (+-64 px), 0 uv outside
its PNG. Renders checked by eye: TECMO logo, no-card notice, title (logo + blinking PRESS START BUTTON),
mode select (cursor, caption and glow on the right item), OPTIONS, GAME SETTING, STORY/TIME ATTACK MODE
SETTING (values and the cursor arrow line up), RECORDS, TIME ATTACK RANKING, STAGE SELECT (stage name and
frame on the selected thumbnail): text is legible and in order.

| screen | states | notes |
|---|---|---|
| title | 1 | 85 keyframes / 390 ticks, then timeout to the attract demo; START -> mode select (SE 36). 3D stage09 behind (`ztest` black sprite) |
| mode_select | 10 | every selectable mode (VERSUS is greyed and skipped by the cursor with one pad); confirm leads to character select, the entry selects, OPTIONS or UPS |
| sparring / tag entry select, battle rec select, menu8 | 4 / 2 / 3 / 1 | sub-choices before character select |
| options | 220 | OPTIONS, GAME SETTING and the per-mode pages, AUDIO, CONTROLLER, RECORDS (+ rankings, percentages, versus data), MEMORY CARD (no-card messages), TV SETTING (`tvset` sheet), UPS (needs a card: message only). 87 are one-step value changes (`note`) |
| stage_select | 22 | both pages; 20 distinct stages linked in `links` (0, 2, 5, 8, 9, 10, 12, 18-21, 24, 31, 34, 36-41) |

Loops: 255 screens loop (typical periods 15-64 frames: glow pulse, cursor blink); 8 do not within 180
frames (title by design; 5 option pages with the running TOTAL RUN TIME clock or other counters; 2 stage
select states) and keep 180 frames with `loop: false`.

Missing / approximated: the `collection` sheet was not reached (not in these menus with fresh save data);
L1/R1 (ranking page switch), triangle and square were not tried, so the other ranking pages are not
captured; settings are captured one change deep; VERSUS needs a second pad; the memory card is absent;
3D backgrounds are named, not rendered; music is the same `sel_sng` on every menu screen (the title is
silent).

## 9. Verified vs inferred

**Verified [code]/[emu]:** scheduler and task layout; main-task scene table; title sub-state and its
draw functions; menu context, state byte and handler table; mode-select cursor byte; language byte and
the select sheet table; the IOP file-load command and its completion counter; the GIF chain builder /
kick (0x263C64 / 0x264128) and the MFIFO kick; sheet + image of every textured draw (traced from the
upload source address in RAM); BGM function, current-BGM variable and BGM table; se_play and its port
split; the split-block note ranges of both SE banks.

**Inferred:** SE port 0/1 = fight_se1/fight_se2 (the IOP driver is not emulated; the mapping rests on the
note ranges matching ids 0..54 / 55..78 exactly); the meaning of the sprite descriptor beyond id/layer;
that the white flash / attract demo follows the title by timeout on real hardware (the emulated timing is
the game's own frame count).

**Not captured / approximated:** 3D backgrounds are only identified (`background_3d`: psp file and number
of chunk draws), not rendered; VU0 micro subroutines are skipped (they only feed 3D animation); the
memory card is always absent, so the memory card pages show their "no card" messages; settings changes
are captured one step deep; character select and everything after a fight starts are out of scope.

## 10. 3D backgrounds (tools/gen_menu_bg.py)

The menus draw a stage in 3D behind their sprites. Its camera comes from the game's own code **[emu]**:

- **Camera globals [code]**: eye `f32[3] 0x67B310`, target `f32[3] 0x67B320`, vertical field of view in
  degrees `f32 0x67B330` (followed by near 0.3 and 32768). They are written through 0x21EFF8 (store at
  0x21F0DC..0x21F0F0), called by the menu tasks 0x2F0428 and 0x30AEF8 and by the title.
- **View and projection [emu]**: the matrix at 0x4A1690 (row vectors) is a look-at from eye to target
  with world up +Y (right = forward x up, screen y down). The projection that follows at 0x4A16D0 scales
  x by 3840 and y by 1792 with w = 0.3201 z, i.e. 749.8 px horizontal and 349.9 field lines vertical
  focal length for the 640x224 field: a vertical FOV of 35.5 degrees on a 4:3 display, matching the
  global.
- **Stage frame**: every stage chunk is drawn with VU0 matrix W = T(0, 1, 0) (stage.md 7), so the
  converted glb (file coordinates) is placed with W and seen with the camera above.
- **Tracks**: mode select, options and the entry selects (239 screens over `stage02`) share one camera
  that keeps running across screens and loops every 3420 frames (57 s, one cut). The title flies over
  `stage09` for 385 frames (fov 50.5). Each stage select state previews the selected stage with its own
  camera (900 frames recorded; it wraps with a cut where no period was found).

menu.json gets `"backgrounds": {key: {"stage", "W", "fps", "eye", "tgt", "fov", "loop", "period",
"shared", "screens"}}` and `"bg": key` on each screen. Playback: the 3D frame is drawn first and the
sprites are blended over it, skipping the frame clear (first opaque full-screen draw) and the
depth-tested sprites, which only fill pixels the 3D pass left empty.

## 11. Rust port (doa2conv/ee) and the gameplay frame stream

`doa2conv/ee` (crate `ee`, rlib + cdylib) is a faithful port of `ee_emu.CPU` + `menu_ref.CPU`, `Mem`,
`Machine` (every hook above plus the sound-bank completion of IOP commands 0xE01/0xF01/0xF81, which bump
the counter at 0x5C1640), `GS`, `vif_direct`, `to_record` and `to_display`. Floating point is computed
exactly like the Python reference (f64 arithmetic, f32 rounding with clamping where the reference rounds),
so both produce bit-identical RAM. Instructions are decoded once per pc (cache never invalidated, as in
the reference). Game files come through the `FileSource` trait (native: `work/files`; wasm: host imports).

- `doa2conv game --frames N [--script S] [--dump F.jsonl] [--crc] [--save-state F] [--load-state F]`
  runs headless; the script is `button@step[:hold]` items (hold 2 by default, `a+b` for chords), steps
  counted from boot. One JSON object per frame: `frame, scene, menu_state, title_state, stage_slot,
  stage, cam {eye, tgt, fov}, bones` (2 x 23 x 16 floats at 0x4A2D50 + 0x5C0 * player, only in scene 1),
  `draws3d` (`file, chunk` from the psp mesh table, `fn, ra` hex strings, `ptr, a1, a2, a3, f12, m` =
  vf24..vf27 at the chunk-draw hook), `draws2d` (menu.json draw records), `events` (`kind, args, ra,
  frame`), `loads`, optional `vcallms` and `ram_crc`. Non-finite floats are written as null.
- WebAssembly: `cargo build -p ee --release --target wasm32-unknown-unknown` in doa2conv/ (with the rustup
  toolchain first on PATH), C ABI documented at the top of `ee/src/wasm.rs`; `tools/ee_wasm_run.mjs`
  drives it from Node.
- Pad script that reaches a fight (Kasumi vs Ayane, stage 9; scene 1 from step 1571):
  `start@400:3,start@460:3,start@600,down@800,circle@900,circle@1000,circle@1100,circle@1200,circle@1300,circle@1500`.
- Lockstep check: `python3 -I tools/ee_lockstep.py dump --frames N --script S --crc --out py.jsonl` writes
  the same records from `menu_ref.Machine`; `... compare py.jsonl rust.jsonl`. Boot, title, mode select,
  sparring, character confirms, stage select and the fight with pad input match frame by frame (RAM
  CRC-32 included).
