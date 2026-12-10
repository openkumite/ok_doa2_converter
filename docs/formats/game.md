# DOA2 Hardcore gameplay: what the Gameplay tab reads from the running game

The Gameplay tab runs the game's own executable (SLPS_250.26) in an R5900 interpreter (the `ee` crate,
built for WebAssembly, port of `ee_emu.py` + `menu_ref.Machine`, see menu.md sections 1-5) and renders
what the game draws with the converted assets. Nothing of the game logic is reimplemented: menus,
character select, fight rules, the CPU opponent's AI, physics and camera are the game's code.

Tags: **[code]** read from the disassembly; **[emu]** observed by running the game's code.

## 1. Getting into a fight

- From stage select, confirm (circle) leaves the menus (menu state 13) and sets the scene byte
  `u8 [0x67B373]` to 1 (fight) **[emu]**.
- The fight loader task (0x2845F0 area, waits at 0x2846A0) loads the character voice bank with
  `0x2B4908(0xF00, file, flags, ..)`, which sends IOP command 0xF01 with the argument block at 0x5C1680
  `{file index, flags, a3, t0}` (0xE00 -> 0xE01, 0xF80 -> 0xF81 likewise), then polls command 0x8C00
  (0x2B4848), which compares the completion counter `u32 [0x5C1640]` with the value saved at
  `[gp - 0x2F48]` **[code]**. The emulator completes these at once by incrementing 0x5C1640 (the
  sound driver runs on the IOP, which is not emulated). Until then the fight tasks stay created but
  suspended.
- Task suspend / resume: `0x2007B8(slot)` sets bit 15 of the task state, `0x2007E4(slot)` clears it;
  the scheduler 0x200100 only runs states 1 (waiting) and 2 (new) **[code]**.
- No VU0 micro subroutine (VCALLMS) is called during a fight **[emu]**.

## 2. Per-frame state the renderer uses

| what | where | notes |
|---|---|---|
| bone world matrices | `f32[23][16]` at 0x4A2D50 + player * 0x5C0 | row vectors (p_world = p_local * M), bone order = character.md (chest, head, pelvis, ...); the rigid body parts are drawn with exactly these matrices **[emu]** |
| camera | eye 0x67B310, target 0x67B320, fov 0x67B330 | look-at with +Y up, vertical fov in degrees (menu.md section 10) |
| chunk draws | entries 0x2AE890 (plain), 0x2AF298, 0x2AF468, 0x2AF5F8, 0x2AFB58, 0x2AFD20 | a0 = chunk pointer in a loaded psp, VU0 vf24..vf27 = matrix |
| draw fade | f12 at the A1/A2/A3/B/D entries | 0x2AF468: returns when f12 < 0, else stores f12 as word 3 of the VU1 material qword at 0x550070 (alpha factor) **[code]**; e.g. stage09 chunk 232 (camera-facing light flare) is drawn with f12 = 0 when not lit **[emu]** |
| 2D | GIF PATH2/PATH3 records | HUD, timer, health, sparring statistics: same records as the menus |
| sound | sound-driver queue 0x3B35E8(queue, port, cmd) | section 2.1 |
| music | bgm_play 0x2B51F8(id) | BGM id -> track in `game.json` (tools/gen_game_meta.py) |

Character chunk draws by caller **[emu]**: 0x236D68 rigid parts with the bone matrix (main pass),
0x241190 a second pass of the rigid parts (a2 = 0x7F7FFFFF), 0x22EC68 / 0x22E5E8 / 0x22E520 joint and
cloth chunks from vertex buffers the CPU fills (a2 points into them), 0x236E50 eyes, 0x236B58 effect
chunks (efc0) placed at the hands, at zero scale while unused.

### 2.1 Sound

Every sound goes through the driver queue `0x3B35E8(queue 0x6A99E8, port, u8 cmd[8])` **[code]**:
`FD 10 prog note slot vel 00` = key on (vel 0 = key off), `F9 01 ..` = pan / volume of a playing
channel (the positional sounds of 0x2B6A98 send F9 then FD). se_play 0x2B68A8 sends `FD 10 00 id+12 00 7F`
on port 0 (ids < 55) or 1. The port selects the bank: 0 / 1 = `fight_se1` / `fight_se2` (loaded at
boot), others = the bank IOP command 0xF01 loaded with that slot in the low byte of its flags. A fight
loads the stage set (e.g. `dangerset`, slot 6) and both fighters' voice banks (e.g. `voice_ks` slot 2,
`evoice_ay` slot 3) **[emu]**. The core reports each queue call as an `sq` event with the 8 bytes and
every other IOP command as an `iop` event; the tab maps key-ons through `game.json` `banks`
(program -> note splits -> Vagi, from the .hd) to the converted bank samples. Ids >= 0x8000 of se_play /
0x2B6A08 are translated by the tables 0x5C1C30 / 0x5C1E68 (chosen by `u8 [0x4A79C8]`) and played by
0x2B8328, which sends IOP command 0x261 (a streamed sound; reported as `voice` events, not mapped yet).

## 3. Rendering in the tab

- **Stage, effects, items**: every chunk draw is instanced from `models/chunks/<path>.glb` (convert
  phase `chunks`: one node `c<k>` per chunk record, in chunk coordinates) with the draw's matrix, so
  moving stage parts, props and effects are where the game puts them. Pre-lit chunks are unlit with
  vertex colours; the fade applies per instance.
- **Fighters**: the costume glb (`models/char/<id>.glb`) is identified per player by a rigid draw that
  uses one of that player's bone matrices; its joints are flattened under an identity root and each
  gets the game's world matrix, so the converted skin (inverse bind = bind frame, character.md) gives
  the game's pose exactly. Cloth and hair chains are not yet driven (they hang as in the bind pose).
- **2D**: the shared sprite renderer composites the HUD over the 3D frame (the frame clear and
  depth-tested sprites are skipped, as in the Menu tab).
- **Input**: keyboard and gamepads map to the PS2 pad bits (menu_ref.BTN). The Japanese build
  confirms with circle and cancels with cross.

## 4. Files

`out/game/`: `SLPS_250.26` (the executable), `ee.wasm` (core), `game.json` (paths, bgm, se, bones),
`files` (symlink to work/files: the game loads its files at run time through the host import),
`sample.jsonl` (optional recording, replayed with `#game/replay`). All local; nothing is published.
