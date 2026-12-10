//! The fight data of `bin/<fighter>.bin` and the executable as JSON (`assets/gameplay/`, doa2core RE.md "Phase 3"):
//!
//! ```text
//! gameplay/<fighter>.json  {"actions", "commands", "attacks", "hit_parts", "scripts", "frames", "down_time*"}
//! gameplay/common.json     {"commands", "scripts", "input"}: the executable's command lists (0x5AF398 in SLUS_200.71), the
//!                          set chooser's tables (`INPUT_TABLES`) and
//!                          bin/anime_cm.bin's scripts (the moves >= 0x2000: reactions, guards, holds)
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
//! - [19] `hit_parts`: per attack part a list of `[slot, b1, joint]` (0x291DC0; the 15 hit spheres).
//! - [25] `down_time`, [26] `down_time_thrown`, [29] `down_time_foe`: `[action, frames]` pairs to 0xFFFF that 0x202BF8
//!   reads when a player goes down: own [25] by the action before ([64DD40]); the foe's [26] by the foe's throw
//!   ([64DCD0]), [29] added by the action before ([29] goes on past its 0xFFFF with other data).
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
/// the foe-move lists per character 0x3B52D8 (0x203408), the wake-up actions 0x3B5280 (0x2032E8)).
// shortcut: SLUS_200.71 only, like COMMON_LISTS.
const INPUT_TABLES: [(&str, [u32; 9]); 1] =
    [("SLUS_200.71", [0x3B7FB0, 0x3B80D8, 0x3B8178, 0x3B8268, 0x3B8248, 0x3B81E8, 0x3B8200, 0x3B52D8, 0x3B5280])];
const CHARACTERS: u32 = 26;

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
fn input_tables(e: &Exe, t: [u32; 9]) -> Option<Value> {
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
trait Mem {
    fn byte(&self, p: u32) -> Option<u8>;
    fn u32(&self, p: u32) -> Option<u32> {
        Some(u32::from_le_bytes([self.byte(p)?, self.byte(p + 1)?, self.byte(p + 2)?, self.byte(p + 3)?]))
    }
}
impl Mem for [u8] {
    fn byte(&self, p: u32) -> Option<u8> {
        self.get(p as usize).copied()
    }
}
struct Exe<'a> {
    d: &'a [u8],
    /// PT_LOAD segments: (file offset, address, size)
    segs: Vec<(u32, u32, u32)>,
}
impl Exe<'_> {
    fn new(d: &[u8]) -> Option<Exe<'_>> {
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
    Some(json!({
        "actions": actions,
        "commands": commands(d, recs(h[1], 4).map(|q| d.u32(q)).collect::<Option<Vec<_>>>()?.into_iter())?,
        "attacks": attacks,
        "hit_parts": hit_parts,
        "scripts": scripts(d, h[21], 1024, end(h[21]))?,
        "frames": recs(h[20], 12)
            .map(|p| (0..6).map(|i| Some(u16::from_le_bytes([d.byte(p + 2 * i)?, d.byte(p + 2 * i + 1)?]))).collect())
            .collect::<Option<Vec<Vec<u16>>>>()?,
        "down_time": pairs(25)?,
        "down_time_thrown": pairs(26)?,
        "down_time_foe": pairs(29)?,
    }))
}

/// Writes `out/gameplay/*.json` from the bins in `files/bin/` and the executable `exe` (named `boot`); returns the
/// fighters' names.
pub fn write(files: &Path, exe: &[u8], boot: &str, out: &Path) -> Result<Vec<String>> {
    let dir = out.join("gameplay");
    std::fs::create_dir_all(&dir)?;
    let mut names = Vec::new();
    let mut bins: Vec<_> = std::fs::read_dir(files.join("bin"))?.filter_map(|e| e.ok().map(|e| e.path())).collect();
    bins.sort();
    for p in bins.iter().filter(|p| p.extension().is_some_and(|e| e == "bin")) {
        let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let d = std::fs::read(p)?;
        // (the bins of the intro / ending extras have no command lists: not fighters)
        if name == "anime_cm" || d.u32(4) == Some(0) {
            continue;
        }
        let v = fighter(&d).with_context(|| format!("bin/{name}.bin: the fight data does not parse"))?;
        std::fs::write(dir.join(format!("{name}.json")), serde_json::to_vec(&v)?)?;
        names.push(name);
    }
    let cm = std::fs::read(files.join("bin/anime_cm.bin")).context("the disc has no bin/anime_cm.bin")?;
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
    std::fs::write(
        dir.join("common.json"),
        serde_json::to_vec(&json!({"commands": lists, "scripts": cm_scripts, "input": input}))?,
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
