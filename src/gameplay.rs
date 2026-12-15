//! The fight data of `bin/<fighter>.bin` and the executable as JSON (`assets/gameplay/`, doa2core RE.md "Phase 3"):
//!
//! ```text
//! gameplay/<fighter>.json  {"actions", "commands", "attacks", "hit_parts", "scripts", "frames", "down_time*", "faces"}
//! gameplay/common.json     {"commands", "scripts", "input", "fight", "script", "skeleton", "hits", "camera", "round", "cpu", "light", "faces", "costumes"}: the executable's command lists (0x5AF398 in
//!                          SLUS_200.71), the set chooser's tables (`INPUT_TABLES`), the action state machines' (`FIGHT_TABLES`),
//!                          the script interpreter's (`SCRIPT_TABLES`) and
//!                          bin/anime_cm.bin's scripts (the moves >= 0x2000: reactions, guards, holds)
//! gameplay/camera.bin      the camera task's data (`CAMERA_DATA`: its programs, triggers, shakes) as the executable
//!                          holds it; common.json "camera" {"base", "file"} its address
//! ```
//!
//! A fighter's bin starts with 34 u32 section offsets (relocated to pointers when the game loads it):
//! - [0] `actions`: 8-byte records per action id, `[move, b2, b3, attack, b5, b6, b7]` (u16 move id, then bytes;
//!   `attack` = the attack record 0x2BD8F0 picks).
//! - [1] `commands`: per command set a 0-terminated pointer list; each entry is bytecode the matcher 0x210268 reads
//!   backwards from the pointer: here in reading order, `[op, args..]` per op, up to and with the ACT op 0x1F.
//! - [2] `attacks`: 0x24-byte records: `react` the victim's 10 reaction actions (0 standing hit, 2 standing guard,
//!   5 crouching hit, 7 crouching guard), `r14`/`r16` u16, `hold` the hold class (0 high P, 1 high K, 2 mid P, 3 mid
//!   K, 4 low P, 5 low K; negative = no hold), `level` (low 2 bits: 1 high, 2 mid, 3 low), `b1b`, `r1c` u16, `r1e`
//!   5 bytes, `damage`.
//! - [4]: 32-byte records per attack index (the action record's byte 4, as [2]); `attack_turns` their byte 1 for the
//!   indexes 0..255 (the game reads on past the section's few records): 1 = an action of state 0xE turns to the
//!   camera's way (0x2C8D70, 0x2C9700); `b4` the 256 records whole (0x2CA978's follow-ups +0x18 / +0x1A and
//!   byte 8, 0x2CD3C8's bin [5] row byte 0x1C); `throw_damage` per record the bytes its u32 4 points at, to 0xFF (0x2BFEB0:
//!   a throw's / hold's damage by the hit count [64FAD0]; `throw_lists` / `hold_lists` the same of the bins [6] / [7]
//!   records' u32 8, the thrown's in states 0xA / 0xB); `b3` / `b32` bin [3] / [32] as u16s (per attack 6 / 17
//!   actions, 0x2C1060 / 0x2C11E8); `b5` bin [5] as u16s (per row 8 reactions of a fighter hit on the ground by
//!   its side / way: 0x2CD3C8).
//! - [8] `actions_b`: 16-byte records of the actions below 0x1E and from 0x25D (index action - 0x23F) that 0x2C0490
//!   reads (byte 3 the state, 4, 0xC); the actions 0x1E..0x25C have theirs in the executable (common.json
//!   "fight"."actions").
//! - [14] `capsules`, [16] `spheres`: per index a capsule `[x, y, z, x2, y2, z2, r]` / a sphere `[x, y, z, r]` (f32;
//!   pointers to them, [16]'s to a 0; 0x292440 puts hit shape 15 by the player's +0x48C290 pair).
//! - [17] `push_capsules`, [18] `push_spheres`: the same records (pointers to a 0) for the push shapes 0x2926C8 puts by
//!   the player's 0x48B5E0 pairs (the push between the fighters 0x2A1188).
//! - [6] `throws`, [7] `holds`: per attack index (0x2BD8F0) 0x18-byte records (0x2BFCA8; f32 +0 how far 0x2BF4B0
//!   puts a thrower from the one it throws (state 4: [6]) or holds, +0xD 0x2B98E0's).
//! - [13] `hit_spheres`: per index `[x, y, z, r]` (pointers to them, to a 0): 0x292360 puts the 15 attack spheres by
//!   the player's +0x48C250 pairs (bin [19]'s) while +0x39 == 1.
//! - [23] `look`: the head's look programs (0x296A00: script op 0x5A): u32 0 points at the points (`points`: f32 x, y, z
//!   to the section), u32 n at program n's bytes (`programs`: offsets into `code`, the bytes from the first program to
//!   the points; null for 0; 0x296BB8 runs them); null when the section's offset is 0 (Zack).
//! - [19] `hit_parts`: per attack part a list of `[slot, b1, joint]` (0x291DC0; the 15 hit spheres).
//! - [25] `down_time`, [26] `down_time_thrown`, [29] `down_time_foe`: `[action, frames]` pairs to 0xFFFF that 0x202BF8
//!   reads when a player goes down: own [25] by the action before ([64DD40]); the foe's [26] by the foe's throw
//!   ([64DCD0]), [29] added by the action before ([29] goes on past its 0xFFFF with other data).
//! - [29] / [9] `ai`: the CPU's (0x2040C8..) data, the bin's bytes from [29] to [9]'s end and the offset of the first
//!   (`base`) and of [9] (`nine`); [9] starts with 10 pointers into [29] (0x203F10 keeps its +0 / +0xC / +0x18 / +0x24).
//! - [20] `frames`: per action 6 u16 (0x2C0438 / 0x2C07F8 copy them to [64E510..]; Kasumi P 0x84: 9, 2, 13, 3, 0, 0).
//! - [21] `scripts`: per move id (& 0x3FF, 1024) the script's s16 words, from its start to the next script's (the
//!   interpreter 0x28FD38 runs them), null when the move has none.

use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::path::Path;

/// The executable's common command lists per release: (executable, address of the 34 set pointers).
// shortcut: only SLUS_200.71's address is known; SLPS_250.26 packs get no common lists until it is found by content.
const COMMON_LISTS: [(&str, u32); 1] = [("SLUS_200.71", 0x5AF398)];
const COMMON_SETS: u32 = 34;

/// The executable's tables the set chooser 0x20CEF0 reads, per release (SLUS_200.71 addresses; doa2core RE.md "set
/// chooser"): (executable, the "keep" action list 0x3B7FB0, its per-character pointers 0x3B80D8, the set remap pairs
/// 0x3B8178, the free-step direction codes 0x3B8268, numpad directions 0x3B8248, actions 0x3B81E8 / turned 0x3B8200,
/// the foe-move lists per character 0x3B52D8 (0x203408), the wake-up actions 0x3B5280 (0x2032E8)) and the facing's
/// (0x202A28): Ryu's actions that face back (0x3B5340, 0x2030E8), per character the turn limits {s32, s32} of 0x2BEDC0
/// (0x5A8540); the sidesteps' {u32 frames, f32} by +0x43 (3) and +0x44 (3) (0x5324C0; 0x2A1C60).
// shortcut: SLUS_200.71 only, like COMMON_LISTS.
const INPUT_TABLES: [(&str, [u32; 12]); 1] = [(
    "SLUS_200.71",
    [
        0x3B7FB0, 0x3B80D8, 0x3B8178, 0x3B8268, 0x3B8248, 0x3B81E8, 0x3B8200, 0x3B52D8, 0x3B5280, 0x3B5340, 0x5A8540,
        0x5324C0,
    ],
)];
const CHARACTERS: u32 = 26;
/// The executable's data the CPU player 0x2040C8 reads, per release, as raw [start, end) blocks (SLUS_200.71; doa2core
/// RE.md "Session 24"): the CPU scripts 0x3B7AE8.. (by 0x3B7C58 for ids 0xFC on), the per character tables 0x3B7E68..,
/// the parameters 0x3B8590.. (27-byte records; 0x3B8AB0 the tables by [64E520], 0x3B8AC8 mode 0's).
// shortcut: SLUS_200.71 only, like COMMON_LISTS.
const CPU_DATA: [(&str, &[(u32, u32)]); 1] = [("SLUS_200.71", &[(0x3B7AE0, 0x3B8AE3)])];

/// The executable's tables the action state machines 0x2C8BB0 read, per release (SLUS_200.71; doa2core RE.md "The
/// action state machines"): (executable, the common action records 0x5AF458 (actions 0x1E..0x25C, 16 bytes), the 23
/// tests of 0x2BDED8 ({u8 character (0xFF any), u8 state, u16 action} lists; 0 = none), the per-character distance
/// lists 0x5A81D0 of 0x2C0B50, the move-end actions 0x5B1A18 of 0x2BDAD0, its index remap 0x5AC080 (0x2C4640), the
/// actions 0x5ABFF8 of 0x2C46A0) and the move start 0x2CE0F8's: per character the turn of 0x2BEA48 (0x52F0C8: s16
/// by +0x34 == 1), per character whether 0x2C2518 swaps actions (0x5AC088) and its {chr|FF, ?, action, to} records
/// (0x5AC0A8), the moves 0x2C44B8 turns around (0x5AC060); and the win poses': per character the {u8 test, -, u16
/// action} records of the match's last round (0x5ACDB0, 0x2C6400), the {u8 character, u8 test, -, -, u32} records
/// of 7 actions each (0x5ACE68, to character 0xFF; 0x2C6358) and the 7 when none (0x5ACC88), the actions of state 0xC
/// by +0x35 and +0x37 (0x5AE498, 2 x 4 u16; 0x2C6840); the intro's: per character the {u8 wins, -, u16 action}
/// records the champion picks from by its wins in a row (0x5AD0E8, 0x2C6E10).
// shortcut: SLUS_200.71 only, like COMMON_LISTS.
type FightTables = (&'static str, u32, [u32; 23], u32, u32, u32, u32, [u32; 9]);
const FIGHT_TABLES: [FightTables; 1] = [(
    "SLUS_200.71",
    0x5AF458,
    [
        0x5A8398, 0x5A83D8, 0x5A8300, 0x5A8340, 0x5A8370, 0x5A8428, 0x5A8440, 0x5A8518, 0x5A8530, 0x5ABF58, 0x5ABF88,
        0x5ABFD0, 0x5A8398, 0, 0x5AC5A8, 0x5AC2A0, 0x5AC2E0, 0x5AC2F8, 0x5ABE90, 0, 0x5AC5B0, 0x5AC5C8, 0x5AC3C8,
    ],
    0x5A81D0,
    0x5B1A18,
    0x5AC080,
    0x5ABFF8,
    [0x52F0C8, 0x5AC088, 0x5AC0A8, 0x5AC060, 0x5ACDB0, 0x5ACE68, 0x5ACC88, 0x5AE498, 0x5AD0E8],
)];
/// The executable's tables the script interpreter 0x28FD38 reads, per release (SLUS_200.71; doa2core RE.md "The
/// script interpreter"): (executable, the hit-part lists of op 0x20 (0x52D5D0, 67 pointers, 0x291E80) and of op 0x34
/// (0x52D750, 12, 0x292630), per character the sound lists of ops 0x52 / 0x51 (0x52EDD0 / 0x52EEE0: pointers to 5 u16,
/// 0x28EFF0 / 0x28F070), the sound ids of op 0x3F (0x52F1E0: 3 u32) and op 0x58 (0x52F310: 6 u32), the flags of op 0x4D
/// (0x52F1A0: a byte), the voices of ops 0x42 / 0x5E (0x52F568: s16)); and the motion set 0x28D820's: per character
/// the hit-part list 0x291BF0 starts a move with (four s8 tables 0x20 apart from 0x52CD68: neutral, the others, state
/// 0xD 0x40..0x67, state 9 at a move end), the turns of state 3 actions 0xA4 / 0xA5 by the action before - 0x40
/// (0x52F150, 40 u16), per character the slow frames of state 0xA (0x52F578, u8), the frames 0x28F4B0 counts down by
/// (action before, action) below 0x12 (0x52F598: 18 rows of 20 s8) and per character the action 0x2C6088 reads
/// (0x5AB710: 8-byte records, u16 + 2).
// shortcut: SLUS_200.71 only, like COMMON_LISTS.
const SCRIPT_TABLES: [(&str, [u32; 15]); 1] = [(
    "SLUS_200.71",
    [
        0x52D5D0, 0x52D750, 0x52EDD0, 0x52EEE0, 0x52F1E0, 0x52F310, 0x52F1A0, 0x52F568, 0x52CD68, 0x52F150, 0x52F578,
        0x52F598, 0x5AB710, 0x52D780, 0x64B434,
    ],
)];

/// The hits 0x2CAEC0's tables, per release (SLUS_200.71; doa2core RE.md "Session 13"): (executable, the
/// {character, -, move u16, frames, -} records after whose frames a move may be thrown (0x5AC138, 0x2C5EA8), the
/// {character, -, move u16} throws whose foe may be thrown back (0x5AC120, 0x2C5E28), per character a pointer to the
/// u16 actions its throws catch in states 0xA / 0xB (0x5AC460, 0x2C5930), a throw's 8 kinds on a downed foe (0x5AE4C0,
/// 0x2C1258), the f64 range scales of 0x2CEFF0 (0x634990, 0x634998), per character a pointer to the 16-byte records
/// of the attacks that blow the foe away (0x5AADA8, 0x2C4938: u16 action first, 0xFFFF ends), the 16-byte records of
/// the reactions a wall near behind changes (0x5AC4E8, 0x2C4A30: u16 move first, 0xFFFF ends), the slides a hit
/// pushes its victim back with (0x532640: 100 records {f32 speed, f32 slowing, f32 reach, s32 turn}; 0x29D740 keeps
/// a record's address), per character a pointer to the walks' (actions 0x15..0x1C) 2 x 5 {s32 way, f32 speed} near /
/// far (0x532D70, 0x2A0A90), the launches' (0x29E860): 145 12-byte records {s32 pitch, f32 speed, u8 kind} by a
/// falling hit's byte 0xC (0x531C70), 5 kinds {f32 fall, fall past the top, slowing, slowing on} (0x532340), 3 x
/// 12 {s32 pitch, f32 speed} by an attack's byte 0x21 and the victim's +0x45 (pointers at 0x5324B0), per character
/// the speed (0x532528) and the lowest height (0x532590; x the f32 at 0x64B4B4), the jumps' (0x29EF50 / 0x29F058) 3 x 3
/// {s32 frames, f32 way} by +0x43 / +0x44 (0x5324C0), their f32 fall and x / z slowing (0x532518) and the f32 taken
/// off the first speed (0x64B4BC), the wall throws' 0x14-byte records {character, -, action u16, new action u16, -,
/// f32 farthest (0: any), f32 place (0: none), u8 the hit's side} (0x5AB7D8, 0x2BEF30: 0xFFFF ends; [64FC48] keeps a
/// record's address)).
// shortcut: SLUS_200.71 only, like COMMON_LISTS.
const HIT_TABLES: [(&str, [u32; 20]); 1] = [(
    "SLUS_200.71",
    [
        0x5AC138, 0x5AC120, 0x5AC460, 0x5AE4C0, 0x634990, 0x634998, 0x5AADA8, 0x5AC4E8, 0x532640, 0x532D70, 0x531C70,
        0x532340, 0x5324B0, 0x532528, 0x532590, 0x64B4B4, 0x5324C0, 0x532518, 0x64B4BC, 0x5AB7D8,
    ],
)];

/// The camera task 0x217E30's data, per release: (executable, its first address, its end, the win poses' views)
/// (doa2core RE.md "Session 15": the programs 0x4335A4.., the triggers 0x43B7E8.., the shakes 0x3B8CB8; read by
/// address; the views 0x442B88 of 0x21EBE0: per character a pointer to {pointer, s16 count} of the poses' {pointer,
/// s16 count} of their records' addresses, those headers in .sdata: common.json "camera"."win_views" resolves them).
// shortcut: SLUS_200.71 only, like COMMON_LISTS.
const CAMERA_DATA: [(&str, u32, u32, u32); 1] = [("SLUS_200.71", 0x3B8A00, 0x4438E0, 0x442B88)];

/// A round's start's tables, per release (SLUS_200.71; doa2core RE.md "Session 20"): (executable, per stage the count
/// of the start places 0x276548 picks from at random (0x4F18D0, 0xFF: none, 0x2E stages), per stage the 12 kinds'
/// place records (0x4F11B8; 0x272FB8), the 16-byte place records {f32 x, f32 z, u32 way, f32 apart} (0x4F0E38)).
// shortcut: SLUS_200.71 only, like COMMON_LISTS.
const ROUND_TABLES: [(&str, [u32; 3]); 1] = [("SLUS_200.71", [0x4F18D0, 0x4F11B8, 0x4F0E38])];
const STAGES: u32 = 0x2E;

/// The fight's light tables (`LIGHT_TABLES`): per stage the 3 lights 0x30A668 copies each frame (0x30 bytes: u16 type
/// 0 off / 1 directional / 2 point, f32 ambient rgb +4 (light 0's is the stage's), colour rgb +0x10, u32 pitch +0x1C
/// and yaw +0x20 (0x10000 a turn), point +0x24), per character whether 0x2D47B8 lets the camera's light play (0x5B1E30),
/// and per stage its fog 0x30A4D0 sets (0x5C9EB8, 0x1C bytes: f32 two depths, the GS's F at the second and at the first
/// (0x2A52D0's [64F59C], [64F5A0], [64F598], [64F594]: 0x2A5268's A + B / depth through them, 0x2A5328 clamped to
/// 255 - those F), the colour rgb), and stage 38's / 44's flash curve 0x361910 lights light 0 by (0x5F7490, 90 f32 by the
/// flash's frames).
const LIGHT_TABLES: [(&str, [u32; 4]); 1] = [("SLUS_200.71", [0x5CA3C0, 0x5B1E30, 0x5C9EB8, 0x5F7490])];

/// The light tables as JSON (`LIGHT_TABLES`).
fn light_tables(e: &Exe, t: [u32; 4]) -> Option<Value> {
    let f = |a: u32| Some(f32::from_bits(e.u32(a)?));
    let v3 = |a: u32| Some([f(a)?, f(a + 4)?, f(a + 8)?]);
    let light = |r: u32| {
        Some(
            json!({"type": e.u16(r)?, "ambient": v3(r + 4)?, "colour": v3(r + 0x10)?, "pitch": e.u32(r + 0x1C)?, "yaw": e.u32(r + 0x20)?, "point": v3(r + 0x24)?}),
        )
    };
    Some(json!({
        "stages": (0..STAGES).map(|s| (0..3).map(|i| light(t[0] + 0x90 * s + 0x30 * i)).collect::<Option<Vec<_>>>()).collect::<Option<Vec<_>>>()?,
        "chr": (0..CHARACTERS).map(|c| e.byte(t[1] + c)).collect::<Option<Vec<u8>>>()?,
        "fog": (0..STAGES).map(|s| (0..7).map(|i| f(t[2] + 0x1C * s + 4 * i)).collect::<Option<Vec<_>>>()).collect::<Option<Vec<_>>>()?,
        "flash": (0..90).map(|k| f(t[3] + 4 * k)).collect::<Option<Vec<_>>>()?,
    }))
}

/// A round's start's tables as JSON (`ROUND_TABLES`).
fn round_tables(e: &Exe, t: [u32; 3]) -> Option<Value> {
    let kinds = (0..STAGES)
        .map(|s| (0..12).map(|k| e.byte(t[1] + 12 * s + k)).collect::<Option<Vec<u8>>>())
        .collect::<Option<Vec<_>>>()?;
    let n = kinds.iter().flatten().max().map_or(0, |&m| u32::from(m) + 1);
    let f32at = |a: u32| Some(f32::from_bits(e.u32(a)?));
    Some(json!({
        "counts": (0..STAGES).map(|s| e.byte(t[0] + s)).collect::<Option<Vec<u8>>>()?,
        "kinds": kinds,
        "places": (0..n).map(|i| t[2] + 16 * i).map(|r| Some(json!([f32at(r)?, f32at(r + 4)?, e.u32(r + 8)?, f32at(r + 12)?]))).collect::<Option<Vec<_>>>()?,
    }))
}

/// The win poses' view records' addresses per character and pose (`CAMERA_DATA`'s 0x442B88).
fn win_views(e: &Exe, t: u32) -> Option<Vec<Vec<Vec<u32>>>> {
    let list = |p: u32| -> Option<Vec<u32>> {
        let n = i32::from(u16::from_le_bytes([e.byte(p + 4)?, e.byte(p + 5)?]) as i16).clamp(0, 64) as u32;
        let a = e.u32(p)?;
        (0..n).map(|i| e.u32(a + 4 * i)).collect()
    };
    (0..CHARACTERS)
        .map(|c| match e.u32(t + 4 * c)? {
            0 => Some(Vec::new()),
            p => list(p)?.into_iter().map(list).collect(),
        })
        .collect()
}

/// The hits' tables as JSON (`HIT_TABLES`).
fn hit_tables(e: &Exe, t: [u32; 20]) -> Option<Value> {
    let u16at = |a: u32| Some(u16::from_le_bytes([e.byte(a)?, e.byte(a + 1)?]));
    let f64at = |a: u32| Some(f64::from_bits(u64::from(e.u32(a)?) | u64::from(e.u32(a + 4)?) << 32));
    let records =
        |a: u32, size: u32| (0..256).map(move |i| a + size * i).take_while(move |&r| u16at(r + 2) != Some(0xFFFF));
    let f = |a: u32| Some(f32::from_bits(e.u32(a)?));
    Some(json!({
        "late": records(t[0], 6).map(|r| Some(json!([e.byte(r)?, u16at(r + 2)?, e.byte(r + 4)?]))).collect::<Option<Vec<_>>>()?,
        "throws": records(t[1], 4).map(|r| Some(json!([e.byte(r)?, u16at(r + 2)?]))).collect::<Option<Vec<_>>>()?,
        "thrown": (0..CHARACTERS)
            .map(|c| match e.u32(t[2] + 4 * c)? {
                0 => Some(Vec::new()),
                p => u16_list(e, p),
            })
            .collect::<Option<Vec<_>>>()?,
        "down_kinds": (0..8).map(|i| u16at(t[3] + 2 * i)).collect::<Option<Vec<_>>>()?,
        "range_scale": [f64at(t[4])?, f64at(t[5])?],
        "blows": (0..CHARACTERS)
            .map(|c| match e.u32(t[6] + 4 * c)? {
                0 => Some(Vec::new()),
                p => rows16(e, p),
            })
            .collect::<Option<Vec<_>>>()?,
        "wall_reactions": rows16(e, t[7])?,
        "slides": {
            "base": t[8],
            "records": (0..100)
                .map(|i| {
                    let r = t[8] + 16 * i;
                    Some(json!([f32::from_bits(e.u32(r)?), f32::from_bits(e.u32(r + 4)?), f32::from_bits(e.u32(r + 8)?), e.u32(r + 12)? as i32]))
                })
                .collect::<Option<Vec<_>>>()?,
        },
        "walks": (0..CHARACTERS)
            .map(|c| match e.u32(t[9] + 4 * c)? {
                0 => Some(Vec::new()),
                p => (0..10).map(|i| Some(json!([e.u32(p + 8 * i)? as i32, f32::from_bits(e.u32(p + 8 * i + 4)?)]))).collect(),
            })
            .collect::<Option<Vec<_>>>()?,
        "launches": {
            "falls": (0..145).map(|i| { let r = t[10] + 12 * i; Some(json!([e.u32(r)? as i32, f(r + 4)?, e.byte(r + 8)?])) }).collect::<Option<Vec<_>>>()?,
            "kinds": (0..5).map(|i| (0..4).map(|k| f(t[11] + 16 * i + 4 * k)).collect::<Option<Vec<_>>>()).collect::<Option<Vec<_>>>()?,
            "turns": (0..3)
                .map(|i| { let p = e.u32(t[12] + 4 * i)?; (0..12).map(|k| Some(json!([e.u32(p + 8 * k)? as i32, f(p + 8 * k + 4)?]))).collect::<Option<Vec<_>>>() })
                .collect::<Option<Vec<_>>>()?,
            "speeds": (0..CHARACTERS).map(|c| f(t[13] + 4 * c)).collect::<Option<Vec<_>>>()?,
            "heights": (0..CHARACTERS).map(|c| f(t[14] + 4 * c)).collect::<Option<Vec<_>>>()?,
            "height_scale": f(t[15])?,
        },
        "jumps": {
            "records": (0..9).map(|i| Some(json!([e.u32(t[16] + 8 * i)? as i32, f(t[16] + 8 * i + 4)?]))).collect::<Option<Vec<_>>>()?,
            "fall": [f(t[17])?, f(t[17] + 4)?, f(t[17] + 8)?],
            "lift": f(t[18])?,
        },
        "wall_throws": {
            "base": t[19],
            "records": records(t[19], 0x14).map(|r| Some(json!([e.byte(r)?, u16at(r + 2)?, u16at(r + 4)?, f(r + 8)?, f(r + 12)?, e.byte(r + 16)?]))).collect::<Option<Vec<_>>>()?,
        },
    }))
}

/// The 16-byte records from `a` up to the one whose first u16 is 0xFFFF (at most 256), as byte arrays.
fn rows16(e: &Exe, a: u32) -> Option<Vec<Vec<u8>>> {
    let row = |r: u32| (r..r + 16).map(|b| e.byte(b)).collect::<Option<Vec<u8>>>();
    (0..256)
        .map(|i| row(a + 16 * i))
        .take_while(|r| r.as_ref().is_none_or(|r| r.get(..2) != Some(&[0xFF, 0xFF][..])))
        .collect()
}

/// The skeleton task 0x2995E8's tables, per release: (executable, per character a pointer to its 23 bone offsets
/// (0x52ED40: f32 x, y, z, 16 bytes apart; 0x299E48, 0x295A90), the head's per character (0x52FAF8, 16 bytes: a
/// pointer to its look limits (3 records of 8 s16; 0x296308), a pointer to its eyes' limit polygon (9 points x, y s16;
/// 0x297010), 0, f32), the look limits when [64EF60] (0x52F980), the turns a motion's end takes by its kind (0x294340:
/// 12 u16 per character by the pointers at 0x52F0C8; the thrown one's at [0x52F148])).
// shortcut: SLUS_200.71 only, like COMMON_LISTS.
const SKELETON_TABLES: [(&str, [u32; 5]); 1] = [("SLUS_200.71", [0x52ED40, 0x52FAF8, 0x52F980, 0x52F0C8, 0x52F148])];

/// The skeleton task's tables as JSON (`SKELETON_TABLES`).
fn skeleton_tables(e: &Exe, t: [u32; 5]) -> Option<Value> {
    let f = |a: u32| Some(json!(f32::from_bits(e.u32(a)?)));
    let s16s = |a: u32, n: u32| {
        (0..n)
            .map(|i| Some(i16::from_le_bytes([e.byte(a + 2 * i)?, e.byte(a + 2 * i + 1)?])))
            .collect::<Option<Vec<_>>>()
    };
    let head = (0..CHARACTERS)
        .map(|c| {
            let r = t[1] + 16 * c;
            let (limits, eyes) = (e.u32(r)?, e.u32(r + 4)?);
            // (character 25 has none: null)
            if limits == 0 {
                return Some(Value::Null);
            }
            let limits = (0..3).map(|k| s16s(limits + 16 * k, 8)).collect::<Option<Vec<_>>>()?;
            Some(json!({"limits": limits, "eyes": s16s(eyes, 18)?, "k": f(r + 12)?}))
        })
        .collect::<Option<Vec<_>>>()?;
    let offsets = t[0];
    let offsets = (0..CHARACTERS)
        .map(|c| {
            let p = e.u32(offsets + 4 * c)?;
            // (character 25 has none: null)
            if p == 0 {
                return Some(Value::Null);
            }
            (0..23)
                .map(|i| Some(json!([f(p + 16 * i)?, f(p + 16 * i + 4)?, f(p + 16 * i + 8)?])))
                .collect::<Option<Vec<_>>>()
                .map(Value::from)
        })
        .collect::<Option<Vec<_>>>()?;
    let u16s = |a: u32| s16s(a, 12).map(|v| v.into_iter().map(|x| x as u16).collect::<Vec<_>>());
    let end_turns = (0..CHARACTERS)
        .map(|c| match e.u32(t[3] + 4 * c)? {
            0 => Some(Value::Null),
            p => Some(json!(u16s(p)?)),
        })
        .collect::<Option<Vec<_>>>()?;
    Some(json!({"offsets": offsets, "head": head, "look_limits_ef60": s16s(t[2], 8)?, "end_turns": end_turns,
        "end_turns_thrown": u16s(e.u32(t[4])?)?}))
}

/// The script interpreter's tables as JSON (`SCRIPT_TABLES`).
fn script_tables(e: &Exe, t: [u32; 15]) -> Option<Value> {
    let u16at = |a: u32| Some(u16::from_le_bytes([e.byte(a)?, e.byte(a + 1)?]));
    // [slot, b0, b1] triples to slot 0xFF (0x291E80)
    let parts = |a: u32, n: u32| {
        (0..n)
            .map(|i| {
                let mut p = e.u32(a + 4 * i)?;
                let mut v = Vec::new();
                while e.byte(p)? != 0xFF && v.len() < 32 {
                    v.push([e.byte(p)?, e.byte(p + 1)?, e.byte(p + 2)?]);
                    p += 3;
                }
                Some(v)
            })
            .collect::<Option<Vec<_>>>()
    };
    let by_chr = |a: u32| {
        (0..CHARACTERS)
            .map(|c| match e.u32(a + 4 * c)? {
                0 => Some(Vec::new()),
                p => (0..5).map(|i| u16at(p + 2 * i)).collect(),
            })
            .collect::<Option<Vec<_>>>()
    };
    let u32s = |a: u32, n: u32| {
        (0..CHARACTERS).map(|c| (0..n).map(|i| e.u32(a + 4 * (n * c + i))).collect()).collect::<Option<Vec<Vec<u32>>>>()
    };
    Some(json!({
        "hit_parts_20": parts(t[0], 67)?,
        "hit_parts_34": parts(t[1], 12)?,
        "sounds_52": by_chr(t[2])?,
        "sounds_51": by_chr(t[3])?,
        "sounds_3f": u32s(t[4], 3)?,
        "sounds_58": u32s(t[5], 6)?,
        "flags_4d": (0..CHARACTERS).map(|c| e.byte(t[6] + c)).collect::<Option<Vec<_>>>()?,
        "voices": (0..8).map(|i| Some(u16at(t[7] + 2 * i)? as i16)).collect::<Option<Vec<_>>>()?,
        "start_hit_parts": (0..4)
            .map(|k| (0..CHARACTERS).map(|c| Some(e.byte(t[8] + 0x20 * k + c)? as i8)).collect::<Option<Vec<_>>>())
            .collect::<Option<Vec<_>>>()?,
        "turns_a4": (0..40).map(|i| u16at(t[9] + 2 * i)).collect::<Option<Vec<_>>>()?,
        "slow_frames": (0..CHARACTERS).map(|c| e.byte(t[10] + c)).collect::<Option<Vec<_>>>()?,
        "start_waits": (0..18)
            .map(|r| (0..18).map(|c| Some(e.byte(t[11] + 20 * r + c)? as i8)).collect::<Option<Vec<_>>>())
            .collect::<Option<Vec<_>>>()?,
        "action_2c6088": (0..CHARACTERS).map(|c| u16at(t[12] + 8 * c + 2)).collect::<Option<Vec<_>>>()?,
        // 0x2937A8's fixed stances, 0x90 bytes each: per limb f32 x3, angle x3, hinge x2 (0x20 bytes); the pelvis
        // rotation A (+0x80, angle x3); and Tengu's leg lift
        "stances": (0..6)
            .map(|i| {
                let r = t[13] + 0x90 * i;
                let limbs = (0..4)
                    .map(|k| {
                        let l = r + 0x20 * k;
                        let f = (0..3).map(|j| Some(json!(f32::from_bits(e.u32(l + 4 * j)?)))).collect::<Option<Vec<_>>>()?;
                        let n = (3..8).map(|j| Some(json!(e.u32(l + 4 * j)? as i32))).collect::<Option<Vec<_>>>()?;
                        Some([f, n].concat())
                    })
                    .collect::<Option<Vec<_>>>()?;
                let rot = (0..3).map(|j| Some(e.u32(r + 0x80 + 4 * j)? as i32)).collect::<Option<Vec<_>>>()?;
                Some(json!({"limbs": limbs, "rot": rot}))
            })
            .collect::<Option<Vec<_>>>()?,
        "tengu_leg_up": f32::from_bits(e.u32(t[14])?),
    }))
}

/// The common action records (0x1E..0x25C) and the move-end table's entries (the game writes past entry 251).
const COMMON_ACTIONS: u32 = 0x23F;
const MOVE_ENDS: u32 = 252;

/// The action state machines' tables as JSON (`FIGHT_TABLES`).
fn fight_tables(e: &Exe, t: &FightTables) -> Option<Value> {
    let u16at = |a: u32| Some(u16::from_le_bytes([e.byte(a)?, e.byte(a + 1)?]));
    let f32at = |a: u32| Some(f32::from_bits(e.u32(a)?));
    let actions = (0..COMMON_ACTIONS)
        .map(|i| (0..16).map(|k| e.byte(t.1 + 16 * i + k)).collect::<Option<Vec<u8>>>())
        .collect::<Option<Vec<_>>>()?;
    let tests = t.2.iter().map(|&a| {
        let mut v = Vec::new();
        if a != 0 {
            for i in 0..256 {
                let p = a + 4 * i;
                if u16at(p + 2)? == 0xFFFF {
                    break;
                }
                v.push(json!([e.byte(p)?, e.byte(p + 1)?, u16at(p + 2)?]));
            }
        }
        Some(v)
    });
    let near = (0..CHARACTERS).map(|c| {
        let p = e.u32(t.3 + 4 * c)?;
        let mut v = Vec::new();
        // 0x2C0B50 reads at most 21 entries
        for i in 0..21 {
            let q = p + 12 * i;
            if p == 0 || u16at(q)? == 0xFFFF {
                break;
            }
            v.push(json!([u16at(q)?, f32at(q + 4)?, f32at(q + 8)?]));
        }
        Some(v)
    });
    let mut remap = Vec::new();
    for i in 0..128 {
        let (a, b) = (e.byte(t.5 + 2 * i)?, e.byte(t.5 + 2 * i + 1)?);
        if a == 0xFF {
            break;
        }
        remap.push([a, b]);
    }
    Some(json!({
        "actions": actions,
        "state_tests": tests.collect::<Option<Vec<_>>>()?,
        "near": near.collect::<Option<Vec<_>>>()?,
        "move_ends": (0..MOVE_ENDS).map(|i| Some([u16at(t.4 + 4 * i)?, u16at(t.4 + 4 * i + 2)?])).collect::<Option<Vec<_>>>()?,
        "move_end_remap": remap,
        "keep_hit": u16_list(e, t.6)?,
        "turn_by_character": (0..CHARACTERS)
            .map(|c| {
                let p = e.u32(t.7[0] + 4 * c)?;
                Some([u16at(p)? as i16, u16at(p + 2)? as i16])
            })
            .collect::<Option<Vec<_>>>()?,
        "swap_by_character": (0..CHARACTERS).map(|c| e.byte(t.7[1] + c)).collect::<Option<Vec<_>>>()?,
        "swaps": (0..64)
            .map(|i| t.7[2] + 6 * i)
            .take_while(|&p| u16at(p + 2) != Some(0xFFFF))
            .map(|p| Some([u16::from(e.byte(p)?), u16::from(e.byte(p + 1)?), u16at(p + 2)?, u16at(p + 4)?]))
            .collect::<Option<Vec<_>>>()?,
        "turned_moves": u16_list(e, t.7[3])?,
        "win_last": (0..CHARACTERS)
            .map(|c| match e.u32(t.7[4] + 4 * c)? {
                0 => Some(Vec::new()),
                p => (0..64)
                    .map(|i| p + 4 * i)
                    .take_while(|&r| u16at(r + 2) != Some(0xFFFF))
                    .map(|r| Some([u16::from(e.byte(r)?), u16at(r + 2)?]))
                    .collect(),
            })
            .collect::<Option<Vec<_>>>()?,
        "win_lists": (0..64)
            .map(|i| t.7[5] + 8 * i)
            .take_while(|&r| e.byte(r) != Some(0xFF))
            .map(|r| Some(json!([e.byte(r)?, e.byte(r + 1)?, (0..7).map(|k| u16at(e.u32(r + 4)? + 2 * k)).collect::<Option<Vec<_>>>()?])))
            .collect::<Option<Vec<_>>>()?,
        "win_none": (0..7).map(|k| u16at(t.7[6] + 2 * k)).collect::<Option<Vec<_>>>()?,
        "win_state_c": (0..8).map(|k| u16at(t.7[7] + 2 * k)).collect::<Option<Vec<_>>>()?,
        "intro": (0..CHARACTERS)
            .map(|c| match e.u32(t.7[8] + 4 * c)? {
                0 => Some(Vec::new()),
                p => (0..64)
                    .map(|i| p + 4 * i)
                    .take_while(|&r| u16at(r + 2) != Some(0xFFFF))
                    .map(|r| Some([u16::from(e.byte(r)?), u16at(r + 2)?]))
                    .collect(),
            })
            .collect::<Option<Vec<_>>>()?,
    }))
}

/// A 0xFFFF-terminated u16 list at `a` (at most 256).
fn u16_list(e: &Exe, a: u32) -> Option<Vec<u16>> {
    let mut v = Vec::new();
    for i in 0..256 {
        let w = u16::from_le_bytes([e.byte(a + 2 * i)?, e.byte(a + 2 * i + 1)?]);
        if w == 0xFFFF {
            return Some(v);
        }
        v.push(w);
    }
    None
}

/// The set chooser's tables as JSON (`INPUT_TABLES`).
fn input_tables(e: &Exe, t: [u32; 12]) -> Option<Value> {
    let u16s = |a: u32, n: u32| {
        (0..n)
            .map(|i| Some(u16::from_le_bytes([e.byte(a + 2 * i)?, e.byte(a + 2 * i + 1)?])))
            .collect::<Option<Vec<_>>>()
    };
    let by_chr = |a: u32| {
        (0..CHARACTERS)
            .map(|c| match e.u32(a + 4 * c)? {
                0 => Some(Vec::new()),
                p => u16_list(e, p),
            })
            .collect::<Option<Vec<_>>>()
    };
    let mut remap = Vec::new();
    for i in 0..32 {
        let w = u16s(t[2] + 4 * i, 2)?;
        if w.first().is_none_or(|&f| (f as i16) < 0) {
            break;
        }
        remap.push(w);
    }
    Some(json!({
        "keep": u16_list(e, t[0])?,
        "keep_by_character": by_chr(t[1])?,
        "set_remap": remap,
        "free_step": {
            "codes": u16s(t[3], 8)?,
            "numpad": (0..8).map(|i| e.u32(t[4] + 4 * i)).collect::<Option<Vec<_>>>()?,
            "actions": u16s(t[5], 10)?,
            "actions_turned": u16s(t[6], 10)?,
        },
        "foe_moves_by_character": by_chr(t[7])?,
        "wake_ups": u16s(t[8], 40)?,
        "facing": {
            "backs": u16_list(e, t[9])?,
            "limits": (0..CHARACTERS).map(|c| Some([e.u32(t[10] + 8 * c)? as i32, e.u32(t[10] + 8 * c + 4)? as i32])).collect::<Option<Vec<_>>>()?,
        },
        "sidesteps": (0..9).map(|i| Some(json!([e.u32(t[11] + 8 * i)?, f32::from_bits(e.u32(t[11] + 8 * i + 4)?)]))).collect::<Option<Vec<_>>>()?,
    }))
}

/// Arguments per matcher op (doa2core re/cmds.py: all 3885 entries of the disc parse to an ACT with these).
fn args(op: u8) -> usize {
    match op {
        0x15..=0x1A | 0x1C..=0x1E | 0x20..=0x22 | 0x26..=0x2A | 0x33.. => 0,
        0x07 | 0x08 | 0x0D | 0x0E | 0x10..=0x14 | 0x1B | 0x1F | 0x23 => 2,
        0x2B => 3,
        _ => 1,
    }
}

/// Memory the matcher's pointers point into: a bin (pointer = offset) or the executable (pointer = address).
pub(crate) trait Mem {
    fn byte(&self, p: u32) -> Option<u8>;
    fn u32(&self, p: u32) -> Option<u32> {
        Some(u32::from_le_bytes([self.byte(p)?, self.byte(p + 1)?, self.byte(p + 2)?, self.byte(p + 3)?]))
    }
    fn u16(&self, p: u32) -> Option<u16> {
        Some(u16::from_le_bytes([self.byte(p)?, self.byte(p + 1)?]))
    }
    /// The NUL-ended string at `p` (at most 256 bytes).
    fn cstr(&self, p: u32) -> Option<String> {
        let b: Vec<u8> = (p..p + 256).map_while(|a| self.byte(a).filter(|&c| c != 0)).collect();
        Some(String::from_utf8_lossy(&b).into_owned())
    }
}
impl Mem for [u8] {
    fn byte(&self, p: u32) -> Option<u8> {
        self.get(p as usize).copied()
    }
}
pub(crate) struct Exe<'a> {
    d: &'a [u8],
    /// PT_LOAD segments: (file offset, address, size)
    segs: Vec<(u32, u32, u32)>,
}
impl Exe<'_> {
    pub(crate) fn new(d: &[u8]) -> Option<Exe<'_>> {
        let w = |o: u32| d.u32(o);
        let (phoff, phnum) = (w(0x1C)?, u16::from_le_bytes([d.byte(0x2C)?, d.byte(0x2D)?]));
        let segs = (0..u32::from(phnum))
            .map(|i| phoff + 32 * i)
            .filter(|&p| w(p) == Some(1))
            .map(|p| Some((w(p + 4)?, w(p + 8)?, w(p + 16)?)))
            .collect::<Option<_>>()?;
        Some(Exe { d, segs })
    }
}
impl Mem for Exe<'_> {
    fn byte(&self, a: u32) -> Option<u8> {
        let (o, b, _) = self.segs.iter().find(|(_, b, s)| a >= *b && a - b < *s)?;
        self.d.byte(o + (a - b))
    }
}

/// One command entry, read backwards from `p` to its ACT op.
fn entry(m: &(impl Mem + ?Sized), mut p: u32) -> Option<Value> {
    let mut ops = Vec::new();
    for _ in 0..64 {
        let op = m.byte(p)?;
        let mut o = vec![op];
        for _ in 0..args(op) {
            p = p.checked_sub(1)?;
            o.push(m.byte(p)?);
        }
        ops.push(o);
        if op == 0x1F {
            return Some(json!(ops));
        }
        p = p.checked_sub(1)?;
    }
    None
}

/// The command sets: per set pointer (0 = empty) its 0-terminated list of entries.
fn commands(m: &(impl Mem + ?Sized), sets: impl Iterator<Item = u32>) -> Option<Value> {
    let mut out = Vec::new();
    for q in sets {
        let mut list = Vec::new();
        if q != 0 {
            for k in 0.. {
                match m.u32(q + 4 * k)? {
                    0 => break,
                    p => list.push(entry(m, p)?),
                }
            }
        }
        out.push(Value::from(list));
    }
    Some(Value::from(out))
}

/// Per pointer of `table` (`n` of them), the s16 words from it to the next greater pointer or `end`.
fn scripts(d: &[u8], table: u32, n: u32, end: u32) -> Option<Value> {
    let ptrs: Vec<u32> = (0..n).map(|i| d.u32(table + 4 * i)).collect::<Option<_>>()?;
    let mut starts: Vec<u32> = ptrs.iter().copied().filter(|&p| p != 0).collect();
    starts.sort_unstable();
    starts.dedup();
    let words = |p: u32| -> Option<Value> {
        if p == 0 {
            return Some(Value::Null);
        }
        let to = starts.iter().copied().find(|&s| s > p).unwrap_or(end);
        let b = d.get(p as usize..to as usize)?;
        Some(json!(words16(b)))
    };
    Some(Value::from(ptrs.into_iter().map(words).collect::<Option<Vec<_>>>()?))
}

/// Little-endian s16 words.
fn words16(b: &[u8]) -> Vec<i16> {
    b.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect()
}

/// A costume's `.dat` part 2 kind 5 record (0x231BA8's wings: two of 3 bones, the second mirrored), or None: its
/// frames (+0), the rest angles (+4: per bone x, y, z), per bone its keys (+8 / +0xC / +0x10: x, y, z a frame) and its
/// place in the bone before (+0x18: f32 x, y, z, 0x10 bytes each). The draw nodes (+0x14) are left out.
fn wings(d: &[u8]) -> Option<Value> {
    let base = d.u32(4)?;
    let r = (0..)
        .map_while(|i| d.u32(base + 8 * i).filter(|t| t & 0xFF != 0xFF).map(|t| (t, i)))
        .find(|(t, _)| t & 0xFF == 5)?;
    let r = base + d.u32(base + 8 * r.1 + 4)?;
    let (frames, at) = (d.u32(r)?, |k: u32| Some(base + d.u32(r + k)?));
    let angles = |a: u32, n: u32| {
        Some(words16(d.get(a as usize..(a + 6 * n) as usize)?).chunks(3).map(|c| c.to_vec()).collect::<Vec<_>>())
    };
    let f = |a: u32| Some(f32::from_bits(d.u32(a)?));
    let places = (0..3)
        .map(|i| Some(vec![f(at(0x18)? + 16 * i)?, f(at(0x18)? + 16 * i + 4)?, f(at(0x18)? + 16 * i + 8)?]))
        .collect::<Option<Vec<_>>>()?;
    Some(json!({
        "frames": frames,
        "rest": angles(at(4)?, 3)?,
        "keys": [angles(at(8)?, frames)?, angles(at(0xC)?, frames)?, angles(at(0x10)?, frames)?],
        "places": places,
    }))
}

/// The JSON of a fighter's bin (one with command lists); None when it does not parse.
fn fighter(d: &[u8]) -> Option<Value> {
    let h: [u32; 34] = (0..34).map(|i| d.u32(4 * i)).collect::<Option<Vec<_>>>()?.try_into().ok()?;
    // a section ends where the next one (by offset) starts
    let end = |s: u32| h.iter().copied().filter(|&o| o > s).min().unwrap_or(d.len() as u32);
    let recs = |s: u32, size: u32| (s..end(s)).step_by(size as usize).filter(move |p| p + size <= end(s));
    let actions: Vec<Value> = recs(h[0], 8)
        .map(|p| {
            Some(json!([
                u16::from_le_bytes([d.byte(p)?, d.byte(p + 1)?]),
                d.byte(p + 2)?,
                d.byte(p + 3)?,
                d.byte(p + 4)?,
                d.byte(p + 5)?,
                d.byte(p + 6)?,
                d.byte(p + 7)?
            ]))
        })
        .collect::<Option<_>>()?;
    let attacks: Vec<Value> = recs(h[2], 0x24)
        .map(|p| {
            let r: [u8; 0x24] = d.get(p as usize..p as usize + 0x24)?.try_into().ok()?;
            let w = words16(&r);
            Some(json!({
                "react": w.get(..10)?,
                "r14": *w.get(10)? as u16, "r16": *w.get(11)? as u16, "hold": w.get(12)?, "level": r[0x1A], "b1b": r[0x1B],
                "r1c": *w.get(14)? as u16, "r1e": r.get(0x1E..0x23)?, "damage": r[0x23],
            }))
        })
        .collect::<Option<_>>()?;
    let hit_parts: Vec<Value> = recs(h[19], 4)
        .map(|q| {
            let mut p = d.u32(q)?;
            let mut parts = Vec::new();
            while p != 0 && d.byte(p)? != 0xFF {
                parts.push([d.byte(p)?, d.byte(p + 1)?, d.byte(p + 2)?]);
                p += 3;
            }
            Some(json!(parts))
        })
        .collect::<Option<_>>()?;
    let pairs = |s: usize| {
        let mut v = Vec::new();
        let mut p = *h.get(s)?;
        while u16::from_le_bytes([d.byte(p)?, d.byte(p + 1)?]) != 0xFFFF {
            v.push([
                u16::from_le_bytes([d.byte(p)?, d.byte(p + 1)?]),
                u16::from_le_bytes([d.byte(p + 2)?, d.byte(p + 3)?]),
            ]);
            p += 4;
        }
        Some(v)
    };
    let floats = |s: usize, n: u32, stop: bool| {
        let mut v = Vec::new();
        for q in recs(*h.get(s)?, 4) {
            let p = d.u32(q)?;
            if stop && p == 0 {
                break;
            }
            v.push((0..n).map(|i| Some(json!(f32::from_bits(d.u32(p + 4 * i)?)))).collect::<Option<Vec<_>>>()?);
        }
        Some(v)
    };
    // (offset 0: none, as Zack's)
    let look = if h[23] == 0 {
        Value::Null
    } else {
        let w: Vec<u32> = recs(*h.get(23)?, 4).map(|q| d.u32(q)).collect::<Option<_>>()?;
        let (&pts, progs) = w.split_first()?;
        let start = progs.iter().copied().filter(|&p| p != 0).min().unwrap_or(pts);
        json!({
            "code": d.get(start as usize..pts as usize)?,
            "programs": progs.iter().map(|&p| (p != 0).then(|| p - start)).collect::<Vec<_>>(),
            "points": (pts..*h.get(23)?).step_by(12).filter(|p| p + 12 <= h[23])
                .map(|p| (0..3).map(|i| Some(f32::from_bits(d.u32(p + 4 * i)?))).collect::<Option<Vec<_>>>()).collect::<Option<Vec<_>>>()?,
        })
    };
    // the bytes a damage list pointer points at, to 0xFF (at most 32; the last record's pointer is 0xFFFFFFFF, a
    // throw / hold record without a list has 0, the bins [6]' last one (Ayane's) points out of the bin: none)
    let list = |mut p: u32| {
        let mut v = Vec::new();
        while p != 0 && v.len() < 32 && d.byte(p).is_some_and(|b| b != 0xFF) {
            v.push(d.byte(p)?);
            p += 1;
        }
        Some(v)
    };
    Some(json!({
        "look": look,
        "actions": actions,
        "capsules": floats(14, 7, false)?,
        "spheres": floats(16, 4, true)?,
        "hit_spheres": floats(13, 4, true)?,
        "push_capsules": floats(17, 7, true)?,
        "push_spheres": floats(18, 4, true)?,
        "throws": recs(h[6], 0x18).map(|p| d.get(p as usize..p as usize + 0x18)).collect::<Option<Vec<_>>>()?,
        "holds": recs(h[7], 0x18).map(|p| d.get(p as usize..p as usize + 0x18)).collect::<Option<Vec<_>>>()?,
        "commands": commands(d, recs(h[1], 4).map(|q| d.u32(q)).collect::<Option<Vec<_>>>()?.into_iter())?,
        "attacks": attacks,
        "hit_parts": hit_parts,
        "throw_damage": recs(h[4], 32).map(|q| list(d.u32(q + 4)?)).collect::<Option<Vec<_>>>()?,
        "throw_lists": recs(h[6], 0x18).map(|q| list(d.u32(q + 8)?)).collect::<Option<Vec<_>>>()?,
        "hold_lists": recs(h[7], 0x18).map(|q| list(d.u32(q + 8)?)).collect::<Option<Vec<_>>>()?,
        "attack_turns": (0..256).map(|i| d.byte(h[4] + 32 * i + 1).unwrap_or(0)).collect::<Vec<_>>(),
        "b4": (0..256).map(|i| (0..32).map(|k| d.byte(h[4] + 32 * i + k).unwrap_or(0)).collect::<Vec<_>>()).collect::<Vec<_>>(),
        "actions_b": recs(h[8], 16).map(|p| d.get(p as usize..p as usize + 16)).collect::<Option<Vec<_>>>()?,
        "scripts": scripts(d, h[21], 1024, end(h[21]))?,
        // [24]: the fighter's own voices' faces (0x23B1F0's voices 8.. by 0x2AEC10 slot 0x18): u32 count, pointer to
        // a pointer per voice (null when the offset is 0)
        "faces": if h[24] == 0 { json!([]) } else { (0..d.u32(h[24])?).map(|i| face_voice(d, d.u32(d.u32(h[24] + 4)? + 4 * i)?)).collect::<Option<Vec<_>>>()?.into() },
        // (their key lists' file offsets, for the tests to name the game's key pointers 0x667EB8 / 0x6682B8 +0)
        "faces_at": if h[24] == 0 { json!([]) } else { (0..d.u32(h[24])?).map(|i| face_at(d, d.u32(d.u32(h[24] + 4)? + 4 * i)?)).collect::<Option<Vec<_>>>()?.into() },
        "frames": recs(h[20], 12)
            .map(|p| (0..6).map(|i| Some(u16::from_le_bytes([d.byte(p + 2 * i)?, d.byte(p + 2 * i + 1)?]))).collect())
            .collect::<Option<Vec<Vec<u16>>>>()?,
        "b3": recs(h[3], 2).map(|p| Some(u16::from_le_bytes([d.byte(p)?, d.byte(p + 1)?]))).collect::<Option<Vec<_>>>()?,
        "b5": recs(h[5], 2).map(|p| Some(u16::from_le_bytes([d.byte(p)?, d.byte(p + 1)?]))).collect::<Option<Vec<_>>>()?,
        "b32": recs(h[32], 2).map(|p| Some(u16::from_le_bytes([d.byte(p)?, d.byte(p + 1)?]))).collect::<Option<Vec<_>>>()?,
        "down_time": pairs(25)?,
        "down_time_thrown": pairs(26)?,
        "down_time_foe": pairs(29)?,
        // the CPU's data (0x2040C8..): [29] and [9] (its pointers, relocated by the game, are file offsets here)
        "ai": {"base": h[29], "nine": h[9], "bytes": d.get(h[29] as usize..end(h[9]) as usize)?},
    }))
}

/// The voice task's face tables 0x23B1F0 reads, per release: (executable, [64E2B0]: four (count, pointer) pairs: the
/// voices 0.. (common), 0x2F00.., 0x7F00.. (per voice a pointer per voice language [491158]) and 0x3F00..).
const FACE_TABLES: [(&str, u32); 1] = [("SLUS_200.71", 0x64E2B0)];

/// A voice's faces (0x23B1F0): its record's pointers, channel 0's (the brows and eyes, 0x2389C8) and channel 2's (the
/// mouth, 0x239098) keys, 8 bytes each `[slot, frames, weight]` up to one of 0 frames (with it); null: none.
fn face_voice(m: &(impl Mem + ?Sized), r: u32) -> Option<Value> {
    let keys = |mut p: u32| -> Option<Value> {
        if p == 0 {
            return Some(Value::Null);
        }
        let mut k = Vec::new();
        loop {
            let frames = m.u16(p + 2)? as i16;
            k.push(json!([m.u16(p)? as i16, frames, f32::from_bits(m.u32(p + 4)?)]));
            if frames == 0 || k.len() >= 256 {
                return Some(json!(k));
            }
            p += 8;
        }
    };
    Some(json!([keys(m.u32(r)?)?, keys(m.u32(r + 4)?)?]))
}

/// A voice record's key lists' addresses, channel 0's and 2's (0: none).
fn face_at(m: &(impl Mem + ?Sized), r: u32) -> Option<[u32; 2]> {
    if r == 0 {
        return Some([0, 0]);
    }
    Some([m.u32(r)?, m.u32(r + 4)?])
}

/// The face tables (`FACE_TABLES`) as JSON: {"common", "x2f00", "x3f00": a voice's faces each, "x7f00": per voice
/// its faces in both languages}.
fn face_tables(e: &Exe, t: u32) -> Option<Value> {
    let list = |k: u32| -> Option<Vec<Value>> {
        (0..e.u32(t + 8 * k)?).map(|i| face_voice(e, e.u32(e.u32(t + 8 * k + 4)? + 4 * i)?)).collect()
    };
    let x7f00 = (0..e.u32(t + 16)?).map(|i| {
        let r = e.u32(t + 20)? + 8 * i;
        Some(json!([face_voice(e, e.u32(r)?)?, face_voice(e, e.u32(r + 4)?)?]))
    });
    // (their key lists' addresses as the lists, for the tests)
    let at = |k: u32| -> Option<Vec<[u32; 2]>> {
        (0..e.u32(t + 8 * k)?).map(|i| face_at(e, e.u32(e.u32(t + 8 * k + 4)? + 4 * i)?)).collect()
    };
    let at7 = (0..e.u32(t + 16)?).map(|i| {
        let r = e.u32(t + 20)? + 8 * i;
        Some([face_at(e, e.u32(r)?)?, face_at(e, e.u32(r + 4)?)?])
    });
    let at = json!({"common": at(0)?, "x2f00": at(1)?, "x3f00": at(3)?, "x7f00": at7.collect::<Option<Vec<_>>>()?});
    Some(
        json!({"common": list(0)?, "x2f00": list(1)?, "x3f00": list(3)?, "x7f00": x7f00.collect::<Option<Vec<_>>>()?, "at": at}),
    )
}

/// Writes `out/gameplay/*.json` from the bins in `files/bin/` and the executable `exe` (named `boot`); returns the
/// fighters' names.
pub fn write(files: &Path, exe: &[u8], boot: &str, out: &Path) -> Result<Vec<String>> {
    write_from(&crate::storage::Storage::Gallery, files, exe, boot, out)
}

pub(crate) fn write_from(
    store: &crate::storage::Storage<'_>,
    files: &Path,
    exe: &[u8],
    boot: &str,
    out: &Path,
) -> Result<Vec<String>> {
    let dir = out.join("gameplay");
    let mut names = Vec::new();
    let mut bins: Vec<_> = store.children(&files.join("bin"), false)?;
    bins.sort();
    for p in bins.iter().filter(|p| p.extension().is_some_and(|e| e == "bin")) {
        let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let d = store.read(p)?;
        // (the bins of the intro / ending extras have no command lists: not fighters)
        if name == "anime_cm" || d.u32(4) == Some(0) {
            continue;
        }
        let mut v = fighter(&d).with_context(|| format!("bin/{name}.bin: the fight data does not parse"))?;
        // (the costumes' files go by the character's prefix: tengu's are tng00, tng01..)
        const PREFIXES: [&str; 19] = [
            "zac", "tin", "jan", "kte", "ryu", "kas", "gen", "hik", "bay", "bas", "mam", "lei", "aya", "wba", "lor",
            "tng", "yti", "pdg", "sam",
        ];
        let pre = PREFIXES
            .into_iter()
            .find(|p| crate::character::motion_files(p).iter().any(|m| name.starts_with(m)))
            .unwrap_or(&name);
        let wings: Value = (0..)
            .map_while(|k| store.read(files.join(format!("dat/char/{pre}{k:02}/{pre}{k:02}.dat"))).ok())
            .map(|d| wings(&d).unwrap_or(Value::Null))
            .collect();
        if let Some(o) = v.as_object_mut() {
            o.insert("wings".into(), wings);
        }
        store.write(dir.join(format!("{name}.json")), serde_json::to_vec(&v)?)?;
        names.push(name);
    }
    let cm = store.read(files.join("bin/anime_cm.bin")).context("the disc has no bin/anime_cm.bin")?;
    let table = cm.u32(0).context("bin/anime_cm.bin is empty")?;
    let cm_scripts = scripts(&cm, table, 1024, cm.len() as u32).context("bin/anime_cm.bin's scripts do not parse")?;
    let lists = match COMMON_LISTS.iter().find(|c| c.0 == boot) {
        Some(&(_, at)) => {
            let e = Exe::new(exe).context("the executable is not an ELF")?;
            let sets: Vec<u32> =
                (0..COMMON_SETS).map(|k| e.u32(at + 4 * k)).collect::<Option<_>>().context("no command lists")?;
            commands(&e, sets.into_iter()).context("the executable's command lists do not parse")?
        }
        None => json!([]),
    };
    let input = match INPUT_TABLES.iter().find(|c| c.0 == boot) {
        Some(&(_, t)) => input_tables(&Exe::new(exe).context("the executable is not an ELF")?, t)
            .context("the set chooser's tables do not parse")?,
        None => Value::Null,
    };
    let fight = match FIGHT_TABLES.iter().find(|c| c.0 == boot) {
        Some(t) => fight_tables(&Exe::new(exe).context("the executable is not an ELF")?, t)
            .context("the action state machines' tables do not parse")?,
        None => Value::Null,
    };
    let script = match SCRIPT_TABLES.iter().find(|c| c.0 == boot) {
        Some(&(_, t)) => script_tables(&Exe::new(exe).context("the executable is not an ELF")?, t)
            .context("the script interpreter's tables do not parse")?,
        None => Value::Null,
    };
    let skeleton = match SKELETON_TABLES.iter().find(|c| c.0 == boot) {
        Some(&(_, t)) => skeleton_tables(&Exe::new(exe).context("the executable is not an ELF")?, t)
            .context("the skeleton task's tables do not parse")?,
        None => Value::Null,
    };
    let hits = match HIT_TABLES.iter().find(|c| c.0 == boot) {
        Some(&(_, t)) => hit_tables(&Exe::new(exe).context("the executable is not an ELF")?, t)
            .context("the hits' tables do not parse")?,
        None => Value::Null,
    };
    let camera = match CAMERA_DATA.iter().find(|c| c.0 == boot) {
        Some(&(_, a, b, views)) => {
            let e = Exe::new(exe).context("the executable is not an ELF")?;
            let data: Vec<u8> = (a..b)
                .map(|p| e.byte(p))
                .collect::<Option<_>>()
                .context("the camera's data is not in the executable")?;
            store.write(dir.join("camera.bin"), data)?;
            let views = win_views(&e, views).context("the win poses' views do not parse")?;
            json!({"base": a, "file": "camera.bin", "win_views": views})
        }
        None => Value::Null,
    };
    let cpu = match CPU_DATA.iter().find(|c| c.0 == boot) {
        Some((_, blocks)) => {
            let e = Exe::new(exe).context("the executable is not an ELF")?;
            let blocks = blocks
                .iter()
                .map(|&(a, b)| Some(json!([a, (a..b).map(|p| e.byte(p)).collect::<Option<Vec<u8>>>()?])))
                .collect::<Option<Vec<_>>>();
            json!({"blocks": blocks.context("the CPU's data is not in the executable")?})
        }
        None => Value::Null,
    };
    let round = match ROUND_TABLES.iter().find(|c| c.0 == boot) {
        Some(&(_, t)) => round_tables(&Exe::new(exe).context("the executable is not an ELF")?, t)
            .context("the round start's tables do not parse")?,
        None => Value::Null,
    };
    let light = match LIGHT_TABLES.iter().find(|c| c.0 == boot) {
        Some(&(_, t)) => light_tables(&Exe::new(exe).context("the executable is not an ELF")?, t)
            .context("the light tables do not parse")?,
        None => Value::Null,
    };
    let faces = match FACE_TABLES.iter().find(|c| c.0 == boot) {
        Some(&(_, t)) => face_tables(&Exe::new(exe).context("the executable is not an ELF")?, t)
            .context("the face tables do not parse")?,
        None => Value::Null,
    };
    // per character id (0..24) its costumes' folders (0x2EF710's table; none for SLPS_250.26)
    let costumes = crate::character::RELEASES
        .iter()
        .find(|r| r.0 == boot)
        .and_then(|&r| crate::character::Exe::from_bytes(r, exe.to_vec()).ok())
        .map(|e| {
            (0..25)
                .map(|ch| (0..crate::character::COSTUMES).map(|c| e.costume_folder(ch, c)).collect::<Option<Vec<_>>>())
                .collect::<Option<Vec<_>>>()
        });
    let costumes = costumes.flatten().map_or(Value::Null, |c| json!(c));
    store.write(
        dir.join("common.json"),
        serde_json::to_vec(
            &json!({"commands": lists, "scripts": cm_scripts, "input": input, "fight": fight, "script": script, "skeleton": skeleton, "hits": hits, "camera": camera, "round": round, "cpu": cpu, "light": light, "faces": faces, "costumes": costumes}),
        )?,
    )?;
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_read_backwards_to_act() {
        // `press=(P) ACT 084` laid out in memory as the matcher reads it (from the pointer down)
        let mem = [0x84u8, 0x00, 0x1F, 0x02, 0x02];
        assert_eq!(entry(&mem[..], 4), Some(json!([[2, 2], [0x1F, 0, 0x84]])));
        assert_eq!(entry(&mem[..2], 1), None);
    }
}
