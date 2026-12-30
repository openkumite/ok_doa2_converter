//! The pack OpenKumite plays Dead or Alive 2 Hardcore from (kind `"doa2"`, a game of its own: `packs/doa2/`), made
//! from the player's disc image (anything `ok_converter_common::disc` opens, also inside a .zip / .7z):
//!
//! ```text
//! manifest.json                    {"pack": "doa2", "format", "source", "fingerprint", "fighters", "stages", "gameplay", "warnings"}
//! assets/models/char/<id>.glb      a costume (`zac00`, `tin01`, ...): skinned, the 23 bones of the executable's
//!                                  skeleton; the first costume of each fighter holds its moves as animations
//!                                  (doa2conv's `models`, docs/formats/character.md, motion.md)
//! assets/models/stage/<name>.glb   a stage (`stage00`..): the chunks the stage's own code draws in its normal state
//!                                  (doa2conv's `stages`, docs/formats/stage.md)
//! assets/gameplay/<fighter>.json  a fighter's fight data: actions, command lists, attack records, hit parts, move
//!                                  scripts (`gameplay`); gameplay/common.json the shared command lists and scripts
//! assets/motion/<file>.mot         the fighters' motions and the common ones (`comon.mot`) as the disc has them
//!                                  (docs/formats/motion.md: the engine evaluates the curves itself);
//!                                  motion/index.json {fighter: file, "common": "comon.mot"}
//! assets/stage_data/sNN_dat.bin    the stages' data files as the disc has them (the ground grid, ..) and index.json
//!                                  {"stageNN": {"file", "ground"}} (`grounds`)
//! assets/audio/                    the sound banks' samples, the streamed sounds, the VS music and sound.json
//!                                  (`sound`)
//! assets/effects/                  the frames of a dust (dust.png, 16 of a metre) and a puff (puff.png, 17 of 1.5
//!                                  metres), side by side (`effects`)
//! assets/hud/                      the fight HUD's pictures and sprite definitions (`hud`; USA only)
//! ```
//!
//! The fingerprint (FNV-1a 64 of every file's path and bytes, by path) names the conversion.

use crate::convert;
use anyhow::{Context, Result, anyhow, bail};
use ok_converter_common::disc::{Disc, Iso};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub const KIND: &str = "doa2";
/// The pack's layout and content version (the engine asks to convert again when it is older).
pub const FORMAT: i64 = 5;
/// The folder of the files the game reads (its game root).
pub const ASSETS: &str = "assets";

/// The ROM_00.BIN members the pack is made from: the fighters, their motions, the stages, the effects, the sounds and the HUD.
const NEEDED: [&str; 6] = ["dat/char/", "dat/stage/", "dat/efc/", "bin/", "sound/", "dat/sprite/game/"];

/// The release (`character::RELEASES`) whose executable `SYSTEM.CNF`'s `BOOT2 = cdrom0:\SLUS_200.71;1` names; any
/// other is refused (another release's addresses would read garbage).
pub fn check_boot(cnf: &[u8]) -> Result<(&'static str, &'static str)> {
    let text = String::from_utf8_lossy(cnf);
    let boot = text
        .lines()
        .find_map(|l| l.split_once("cdrom0:\\").map(|(_, r)| r.split(';').next().unwrap_or_default().trim()));
    match boot {
        Some(b) => crate::character::RELEASES.iter().find(|r| r.0 == b).map(|r| (r.0, r.1)).ok_or_else(|| {
            anyhow!("this disc boots {b}: not Dead or Alive 2 Hardcore (USA SLUS-20071 or Japan SLPS-25026)")
        }),
        None => bail!("SYSTEM.CNF names no boot executable: not a PlayStation 2 game disc"),
    }
}

/// Converts `disc` into the pack folder `out` (made if missing; its `assets/` and manifest replaced).
pub fn convert(disc: &Path, out: &Path, log: &dyn Fn(&str)) -> Result<()> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        convert_disc(&Disc::open_path(disc)?, &ok_converter_common::io::StdFs(out.to_owned()), log)
    }))
    .map_err(|p| {
        anyhow!("the disc's data is not as expected: {}", p.downcast_ref::<String>().map_or("", |s| s.as_str()))
    })?
}

/// Convert the selected disc directly into a folder or a browser pack. The
/// caller publishes the VFS checkpoint only after this function succeeds.
pub fn convert_disc(image: &Disc, output: &dyn ok_converter_common::io::Vfs, log: &dyn Fn(&str)) -> Result<()> {
    log(&format!("[doa2] opening {}", image.image));
    let mut iso = Iso::open(image.data()?)?;
    let mut file = |name: &str| -> Result<Vec<u8>> {
        let (lba, size) = iso.find(name).with_context(|| format!("the disc has no {name}"))?;
        iso.read_file(lba, size)
    };
    let (boot, disc_id) = check_boot(&file("SYSTEM.CNF")?)?;
    let exe = file(boot)?;
    let (rom_lba, rom_size) = iso.find("ROM_00.BIN").context("the disc has no ROM_00.BIN")?;
    let files = crate::rom::read_directory(&exe, u64::from(rom_size))?;

    let src = PathBuf::from("files");
    let mut members = std::collections::BTreeMap::new();
    members.insert(Path::new("raw").join(boot), iso.find(boot).context("missing executable")?);
    for f in files.iter().filter(|f| NEEDED.iter().any(|d| f.path.starts_with(d))) {
        if f.path.contains(['\\', ':']) || f.path.split('/').any(|c| c.is_empty() || c == "." || c == "..") {
            bail!("ROM_00.BIN member {:?}: not a plain relative path", f.path);
        }
        let lba = u32::try_from(f.offset / 2048)
            .ok()
            .and_then(|o| rom_lba.checked_add(o))
            .context("ROM_00.BIN member past the disc")?;
        let len = u32::try_from(f.size).context("ROM member too large")?;
        if f.offset % 2048 != 0 || f.offset.saturating_add(u64::from(len)) > u64::from(rom_size) {
            bail!("invalid ROM member {}", f.path);
        }
        members.insert(src.join(&f.path), (lba, len));
    }
    log(&format!("[doa2] {} of {} files of ROM_00.BIN", members.len() - 1, files.len()));
    let store = &crate::storage::Storage::Pack { iso: std::sync::Mutex::new(iso), members, output };
    let assets = PathBuf::from(ASSETS);
    output.remove_all(ASSETS)?;
    let ctx =
        convert::Ctx { src, out: assets.clone(), assets: Default::default(), errors: Default::default(), ogg: false };
    log("[doa2] fighters and their motions");
    convert::models_from(&ctx, store)?;
    log("[doa2] stages");
    convert::stages_from(&ctx, store)?;
    log("[doa2] fight data");
    let gameplay = crate::gameplay::write_from(store, &ctx.src, &exe, boot, &assets)?;
    motions(store, &ctx.src, &assets, &gameplay)?;
    grounds(store, &ctx.src, &exe, boot, &assets)?;
    log("[doa2] effects");
    crate::effects::write_from(store, &ctx.src, &assets)?;
    log("[doa2] sounds and music");
    crate::sound::write_from(store, &ctx.src, &files, &exe, boot, &assets)?;
    if boot == GROUND.0 {
        log("[doa2] the fight HUD");
        crate::hud::write_from(store, &ctx.src, &exe, &files, &assets)?;
    }

    let made = ctx.assets.lock().map_err(|_| anyhow!("conversion poisoned"))?.clone();
    let names = |kind: &str| -> Vec<Value> {
        let mut v: Vec<&str> = made.iter().filter(|a| a.kind == kind).map(|a| a.name.as_str()).collect();
        v.sort_unstable();
        v.into_iter().map(Value::from).collect()
    };
    let (fighters, stages) = (names("model"), names("stage"));
    if fighters.is_empty() || stages.is_empty() {
        bail!("the disc gave {} fighters and {} stages", fighters.len(), stages.len());
    }
    // (paths relative to the disc's files: the work folder is gone after the conversion)
    let files = format!("{}/", ctx.src.display());
    let warnings: Vec<String> =
        ctx.errors.lock().map_err(|_| anyhow!("conversion poisoned"))?.iter().map(|w| w.replace(&files, "")).collect();
    log(&format!("[doa2] {} fighters' costumes, {} stages; the fingerprint", fighters.len(), stages.len()));
    let manifest = json!({
        "pack": KIND,
        "format": FORMAT,
        "source": {"disc": disc_id, "image": image.image},
        "fingerprint": format!("{:016x}", fingerprint_vfs(output)?),
        "fighters": fighters,
        "stages": stages,
        "gameplay": gameplay,
        "warnings": warnings,
    });
    store.write("manifest.json", serde_json::to_string_pretty(&manifest)?)?;
    Ok(())
}

/// `assets/motion/`: the motion files of the `fighters` and the common one, and their index.
fn motions(store: &crate::storage::Storage<'_>, files: &Path, assets: &Path, fighters: &[String]) -> Result<()> {
    let dir = assets.join("motion");
    let mut index = serde_json::Map::new();
    // (the disc names a fighter's motion file by the first 6 letters of its bin's: leifang.bin, leifan.mot)
    for (key, stem) in fighters.iter().map(|n| (n.as_str(), n.get(..6).unwrap_or(n))).chain([("common", "comon")]) {
        let file = format!("{stem}.mot");
        store
            .write(dir.join(&file), store.read(files.join("bin").join(&file))?)
            .with_context(|| format!("the disc has no bin/{file}"))?;
        index.insert(key.into(), file.into());
    }
    store.write(dir.join("index.json"), serde_json::to_vec(&index)?)?;
    Ok(())
}

/// The ground setup 0x3053B8 of SLUS_200.71 (stage slot [64E34E], stage per slot [64E2E0], variant [64E313], the slot's
/// `sNN_dat.bin` at [0x5C9B20 + 4 slot]) and what it sets: 0x650784.. cell, base, min x, min z, max x, max z, the rows
/// 0x3059A8 takes neighbours within [65079C], row length [6507A0], grid [6507A8]; the walls 0x306090 reads: the edge
/// count [6507A4], the points [6507AC] (f32 x, z), the edges [6507B0] (u16 a, u16 b, u16 angle, u8 kind, u8).
const GROUND: (&str, u32, u32) = ("SLUS_200.71", 0x3053B8, 0x650784);

/// `assets/stage_data/`: each stage's `sNN_dat.bin` as on the disc (+0x10.. its ground grid: u16 rows, the low 12 bits
/// the height in 1/1024 m), then what a variant's setup builds past it (stage 19's 0x3049E4: the points and edges again
/// at +0x18000 with the executable's 0x5C9B28 / 0x5C9C58 and 37 edges more) and `index.json` {"stageNN": {"file", "ground": [per variant 0..3: {"cell", "base", "min",
/// "max", "rows", "row", "grid", "edges", "points", "edge_list", "level"} or {"flat"}], "vs": true, "storm"}}, the values
/// 0x3053B8 sets, run in ee (offsets into the file; "edges" the count, 0 / null pointers: no walls), each with the stage's
/// "objects" (`objects`) when it has them; "vs": an arena of
/// VERSUS's stage list 0x5C7710 (u16s to 0xFFFF, read at 0x2DBABC); "storm": stage 38's and 44's draw tables (`storm`).
fn grounds(store: &crate::storage::Storage<'_>, files: &Path, exe: &[u8], boot: &str, assets: &Path) -> Result<()> {
    if boot != GROUND.0 {
        return Ok(());
    }
    let dir = assets.join("stage_data");
    let mut index = serde_json::Map::new();
    let m = ee::mem::Mem::new(exe);
    let vs: Vec<u32> = (0..64).map(|k| u32::from(m.rd16(0x5C7710 + 2 * k))).take_while(|&s| s != 0xFFFF).collect();
    for id in 0..45u32 {
        let file = format!("s{id:02}_dat.bin");
        let Ok(mut data) = store.read(files.join(format!("dat/stage/stage{id:02}/{file}"))) else { continue };
        let mut ground = Vec::new();
        for variant in 0..4u64 {
            let (g, past) = ground_of(exe, id, variant, &data)?;
            ground.push(g);
            if past.len() > data.len() {
                data = past;
            }
        }
        store.write(dir.join(&file), &data)?;
        if let Some(o) = objects(store, &m, id, files) {
            for g in ground.iter_mut().filter_map(Value::as_object_mut) {
                g.insert("objects".into(), o.clone());
            }
        }
        let mut entry = serde_json::Map::new();
        entry.insert("file".into(), json!(file));
        entry.insert("ground".into(), json!(ground));
        if let Some(w) = walls(exe, id) {
            entry.insert("walls".into(), w);
        }
        if vs.contains(&id) {
            entry.insert("vs".into(), json!(true));
        }
        // (stage 44's 0x36D458 points its task at the same tables)
        if matches!(id, 38 | 44) {
            entry.insert("storm".into(), storm(&m));
        }
        index.insert(format!("stage{id:02}"), entry.into());
    }
    store.write(dir.join("index.json"), serde_json::to_vec(&index)?)?;
    Ok(())
}

/// The stage's objects the walls code meets before the walls (`kumite_doa2::objects`): per object 0x30A8F0's out
/// [x, y, z, width x (+0x10), height (+0x14), width z (+0x18)], by the stage's get (table 0x5CE198): stage 41
/// 0x3680F0 (8 posts 0x5F9060 0.5 wide, 2.7 [gp-0x519C] high, then 10 pillars 0x5F90E0 0.4 [gp-0x5198], 10 high), 13
/// 0x32F508 (8 from 0x5E8A50, 0x40 apart, 0.5 x 0.7 [gp-0x66C8], 10 high), 42 0x36A308 (4 from 0x5F9490, 0.5, 4 high),
/// and the stage model's chunks' middles (their bounding spheres, R+0x10; the nodes 0x534170 point at): 19 0x3392E8
/// (the chunks 0x5ECF70, 0.4 [gp-0x6454], 5 high), 1 / 15 / 34 0x36FE68 (0x5FC7E8 [1 on stage 1, 2 on 34, else 0]: +0x44
/// count, +0x40 the chunks' bytes; 0.25, 3.5 high).
fn objects(store: &crate::storage::Storage<'_>, m: &ee::mem::Mem, id: u32, files: &Path) -> Option<Value> {
    let f = |a: u32| f32::from_bits(m.rd32(a));
    let at = |a: u32| [f(a), f(a + 4), f(a + 8)];
    let row = |p: [f32; 3], w: f32, h: f32, wz: f32| json!([p[0], p[1], p[2], w, h, wz]);
    let gp = 0x652970;
    let chunks = |list: Vec<u32>, w: f32, h: f32| -> Option<Vec<Value>> {
        let psp = crate::psp::parse(&store.read(files.join(format!("dat/stage/stage{id:02}/stage{id:02}.psp"))).ok()?)
            .ok()?;
        list.iter()
            .map(|&k| {
                psp.chunks
                    .iter()
                    .find(|c| c.index == k as usize)
                    .map(|c| row([c.sphere[0], c.sphere[1], c.sphere[2]], w, h, w))
            })
            .collect()
    };
    let rows = match id {
        41 => (0..8)
            .map(|i| row(at(0x5F9060 + 16 * i), 0.5, f(gp - 0x519C), 0.5))
            .chain((0..10).map(|i| row(at(0x5F90E0 + 16 * i), f(gp - 0x5198), 10.0, f(gp - 0x5198))))
            .collect(),
        13 => (0..8).map(|i| row(at(0x5E8A50 + 0x40 * i), 0.5, 10.0, f(gp - 0x66C8))).collect(),
        42 => (0..4).map(|i| row(at(0x5F9490 + 16 * i), 0.5, 4.0, 0.5)).collect(),
        19 => chunks((0..4).map(|i| m.rd32(0x5ECF70 + 4 * i)).collect(), f(gp - 0x6454), 5.0)?,
        1 | 15 | 34 => {
            let s = m.rd32(0x5FC7E8 + 4 * if id == 34 { 2 } else { u32::from(id == 1) });
            chunks((0..m.rd32(s + 0x44)).map(|i| u32::from(m.rd8(m.rd32(s + 0x40) + i))).collect(), 0.25, 3.5)?
        }
        _ => return None,
    };
    Some(Value::Array(rows))
}

/// Stage 38's draw tables (0x360790 by the frames its task counts, `kumite_doa2::stage::Storm`): "swing" the four
/// 120-frame curves the arms' pointers [5F7B50..5C] start at (0x5F62C0 / 0x5F64A0 turns about x, 0x5F6680 a height,
/// 0x5F6860 a turn about y), "beat" 0x5F6A40 (60 turns about x), the intro smoke's 120 places 0x5F6B30 (x, y, z of
/// 16 bytes) and turns about x 0x5F72B0.
fn storm(m: &ee::mem::Mem) -> Value {
    let i = |a: u32, n: u32| (0..n).map(|k| m.rd32(a + 4 * k) as i32).collect::<Vec<_>>();
    let f = |a: u32| f32::from_bits(m.rd32(a));
    json!({
        "swing": [i(0x5F62C0, 120), i(0x5F64A0, 120), (0..120).map(|k| f(0x5F6680 + 4 * k)).collect::<Vec<_>>(), i(0x5F6860, 120)],
        "beat": i(0x5F6A40, 60),
        "smoke": (0..120).map(|k| [0, 4, 8].map(|o| f(0x5F6B30 + 16 * k + o))).collect::<Vec<_>>(),
        "smoke_turn": i(0x5F72B0, 120),
    })
}

/// The stages' walls their draw code shows by the eye (`convert::stage_lists`' wall records) as {"chunk", "point",
/// "normal", "fade"} (`kumite_doa2::stage::wall`): its point and normal (f32 x, y, z, w each at the record's pointer),
/// "fade" when its +0xB is 0 (drawn at d >= 0.5, faded in by 2 d above 0, hidden at d <= 0; else drawn at d >= 0).
fn walls(exe: &[u8], id: u32) -> Option<Value> {
    let m = ee::mem::Mem::new(exe);
    let f = |a: u32| f64::from(f32::from_bits(m.rd32(a)));
    let v3 = |a: u32| json!([f(a), f(a + 4), f(a + 8)]);
    let list = convert::stage_lists(exe, id)?.into_iter().filter(|r| r.wall != 0);
    Some(
        list.map(|r| json!({"chunk": r.chunk, "point": v3(r.wall), "normal": v3(r.wall + 0x10), "fade": !r.shown}))
            .collect(),
    )
}

/// 0x3053B8 run in ee for stage `id`, `variant`, with its dat file at 0x1000000; with the file as it then is up to the
/// end of the walls it points at, when past the file.
fn ground_of(exe: &[u8], id: u32, variant: u64, data: &[u8]) -> Result<(Value, Vec<u8>)> {
    const FILE: u32 = 0x100_0000;
    const BACK: u32 = 0x10;
    let mut c = ee::cpu::Cpu::new(ee::mem::Mem::new(exe));
    for (a, n, v) in
        [(0x64E34E, 1, 0), (0x64E2E0, 1, u64::from(id)), (0x64E313, 1, variant), (0x5C9B20, 4, u64::from(FILE))]
    {
        c.m.wr(a, n, v);
    }
    for (i, b) in data.iter().enumerate() {
        c.m.wr(FILE + i as u32, 1, u64::from(*b));
    }
    (c.r[28], c.r[29], c.r[31], c.pc) = (0x652970, 0x1F0_0000, u64::from(BACK), GROUND.1);
    for _ in 0..10_000_000 {
        let pc = c.pc;
        if pc == BACK {
            let f = |a: u32| f64::from(c.m.rf32(GROUND.2 + a));
            let grid = c.m.rd32(GROUND.2 + 0x24);
            let edges = c.m.rd32(GROUND.2 + 0x2C).checked_sub(FILE).map(|e| e + 8 * c.m.rd32(GROUND.2 + 0x20));
            // (only what the setup wrote: stage 25's edge count reaches 24 bytes past its file, as the disc has it)
            let past: Vec<u8> = match edges {
                Some(end) if grid != 0 && end as usize > data.len() && end < 0x10_0000 => {
                    (0..end).map(|a| c.m.rd8(FILE + a)).collect()
                }
                _ => Vec::new(),
            };
            let past =
                if past.get(data.len()..).is_some_and(|p| p.iter().any(|&b| b != 0)) { past } else { Vec::new() };
            // (no grid: 0x305668 gives 1, or [64B8F0] on stage 14; stage 2 has a grid (walls, attributes, 0x305848)
            // but 0x305668 / 0x3059A8 take it as level at base + 1: "level")
            return Ok((
                if grid == 0 {
                    json!({"flat": if id == 14 { f64::from(c.m.rf32(0x64B8F0)) } else { 1.0 }})
                } else {
                    json!({"cell": f(0), "base": f(4), "min": [f(8), f(0xC)], "max": [f(0x10), f(0x14)],
                    "rows": c.m.rd32(GROUND.2 + 0x18), "row": c.m.rd32(GROUND.2 + 0x1C), "grid": grid.wrapping_sub(FILE),
                    "edges": c.m.rd32(GROUND.2 + 0x20), "points": c.m.rd32(GROUND.2 + 0x28).checked_sub(FILE),
                    "edge_list": c.m.rd32(GROUND.2 + 0x2C).checked_sub(FILE), "level": id == 2})
                },
                past,
            ));
        }
        let ins = c.fetch(pc);
        match c.exec(pc, ins) {
            ee::cpu::Flow::Next => c.pc = pc.wrapping_add(4),
            ee::cpu::Flow::Br(t) => {
                let d = c.fetch_delay(pc.wrapping_add(4));
                if !matches!(c.exec(pc.wrapping_add(4), d), ee::cpu::Flow::Next) {
                    bail!("stage {id}'s ground setup: a branch in a delay slot at {:x}", pc + 4);
                }
                c.pc = t;
            }
            ee::cpu::Flow::Skip(t) => c.pc = t,
            ee::cpu::Flow::Err => bail!("stage {id}'s ground setup: {}", c.err),
        }
    }
    bail!("stage {id}'s ground setup did not return (at {:x})", c.pc)
}

/// FNV-1a 64 of every file under `dir`: its path (relative, `/`) then its bytes, in path order.
pub fn fingerprint(dir: &Path) -> Result<u64> {
    fingerprint_tree(&ok_converter_common::io::StdFs(dir.to_owned()), "")
}

fn fingerprint_vfs(files: &dyn ok_converter_common::io::Vfs) -> Result<u64> {
    fingerprint_tree(files, ASSETS)
}

fn fingerprint_tree(files: &dyn ok_converter_common::io::Vfs, root: &str) -> Result<u64> {
    let mut paths = Vec::new();
    let mut dirs = vec![PathBuf::new()];
    while let Some(dir) = dirs.pop() {
        for entry in files.list(&ok_converter_common::io::join(root, &dir.to_string_lossy().replace('\\', "/")))? {
            let path = dir.join(entry.name);
            if entry.is_dir { dirs.push(path) } else { paths.push(path) }
        }
    }
    paths.sort();
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for p in paths {
        let rel = p.to_string_lossy().replace('\\', "/");
        for b in rel.bytes().chain(files.read(&ok_converter_common::io::join(root, &rel))?) {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    Ok(hash)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)] // tests: a failure stops them
mod tests {
    use super::*;

    #[test]
    fn only_known_releases_boot() {
        assert!(check_boot(b"BOOT2 = cdrom0:\\SLPS_250.26;1\nVER = 1.00\n").is_ok());
        assert_eq!(check_boot(b"BOOT2 = cdrom0:\\SLUS_200.71;1\nVER = 1.12\n").unwrap().1, "SLUS-20071");
        assert!(check_boot(b"BOOT2 = cdrom0:\\SLUS_200.01;1\n").is_err());
        assert!(check_boot(b"").is_err());
    }

    #[test]
    fn fingerprint_covers_paths_and_bytes() {
        let dir = std::env::temp_dir().join(format!("ok_doa2_fp_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::write(dir.join("a/x"), b"1").unwrap();
        let one = fingerprint(&dir).unwrap();
        std::fs::write(dir.join("a/x"), b"2").unwrap();
        let two = fingerprint(&dir).unwrap();
        std::fs::rename(dir.join("a/x"), dir.join("a/y")).unwrap();
        let three = fingerprint(&dir).unwrap();
        assert!(one != two && two != three);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The real disc (T_DOA2: its image; unset: skipped): a pack with fighters and stages, each a glb.
    #[test]
    fn real_disc() {
        let Ok(disc) = std::env::var("T_DOA2") else { return };
        let out = std::env::temp_dir().join(format!("ok_doa2_pack_{}", std::process::id()));
        convert(Path::new(&disc), &out, &|s| eprintln!("{s}")).unwrap();
        let m: Value = serde_json::from_slice(&std::fs::read(out.join("manifest.json")).unwrap()).unwrap();
        assert_eq!((m["pack"].as_str(), m["format"].as_i64()), (Some(KIND), Some(FORMAT)));
        for (list, dir) in [("fighters", "char"), ("stages", "stage")] {
            for id in m[list].as_array().unwrap() {
                assert!(out.join(format!("{ASSETS}/models/{dir}/{}.glb", id.as_str().unwrap())).is_file(), "{id}");
            }
        }
        // Kasumi (RE.md "Phase 3", measured in ee): P = action 0x84 -> move 0x33, attack 0 (10 damage, high P);
        // K = attack 3 (27, high K); 2K = action 0x89 -> attack 5 (low K); the common set 20 has `press=(P) ACT 084`
        let g = |n: &str| -> Value {
            serde_json::from_slice(&std::fs::read(out.join(format!("{ASSETS}/gameplay/{n}.json"))).unwrap()).unwrap()
        };
        let k = g("kasumi");
        assert_eq!(
            (k["actions"][0x84][0].as_u64(), k["actions"][0x84][3].as_u64(), k["actions"][0x89][3].as_u64()),
            (Some(0x33), Some(0), Some(5))
        );
        for (a, damage, hold, level) in [(0, 10, 0, 1), (3, 27, 1, 9), (5, 10, 5, 0xB)] {
            let r = &k["attacks"][a];
            assert_eq!(
                (r["damage"].as_u64(), r["hold"].as_i64(), r["level"].as_u64()),
                (Some(damage), Some(hold), Some(level)),
                "attack {a}"
            );
        }
        let slots: Vec<_> = k["hit_parts"][3].as_array().unwrap().iter().map(|t| t[0].as_u64().unwrap()).collect();
        assert_eq!(slots, [5, 4, 8], "P's hit parts: the arm");
        // the down timers (0x202BF8): Kasumi's [26] {0x172, 200}, [29] starts {0x13E, -46}; the wake-ups 0x40..0x67
        assert_eq!(k["down_time_thrown"], serde_json::json!([[0x172, 200]]));
        assert_eq!(k["down_time_foe"][0], serde_json::json!([0x13E, 0xFFD2]));
        assert_eq!(g("common")["input"]["wake_ups"][39].as_u64(), Some(0x67));
        assert_eq!(k["frames"][0x84], serde_json::json!([9, 2, 13, 3, 0, 0]));
        assert!(
            g("common")["commands"][20].as_array().unwrap().contains(&serde_json::json!([[2, 2], [0x1F, 0, 0x84]]))
        );
        // the action state machines' tables (RE.md "The action state machines"; lockstepped in kumite_doa2)
        let f = &g("common")["fight"];
        assert_eq!(f["actions"].as_array().map(Vec::len), Some(0x23F));
        assert_eq!(f["state_tests"].as_array().map(Vec::len), Some(23));
        assert_eq!(f["move_ends"][2], serde_json::json!([0, 2]));
        assert_eq!((k["attack_turns"][0].as_u64(), k["actions_b"].as_array().map(Vec::len)), (Some(1), Some(64)));
        assert_eq!((f["turned_moves"][0].as_u64(), f["swaps"].as_array().map(Vec::len)), (Some(8425), Some(18)));
        assert_eq!((k["throw_damage"][0].clone(), k["b32"][14].as_u64()), (serde_json::json!([20]), Some(0)));
        // the script interpreter's tables (RE.md "The script interpreter")
        let s = &g("common")["script"];
        assert_eq!(
            (s["hit_parts_20"].as_array().map(Vec::len), s["hit_parts_34"].as_array().map(Vec::len)),
            (Some(67), Some(12))
        );
        assert_eq!(
            (s["voices"][0].as_i64(), s["flags_4d"][1].as_u64(), s["sounds_3f"][0][0].as_u64()),
            (Some(0x2F03), Some(1), Some(0x1100))
        );
        // the motion set 0x28D820's (RE.md "Session 8")
        assert_eq!(
            (s["start_hit_parts"][0][0].as_i64(), s["start_waits"][2][0].as_i64(), s["action_2c6088"][5].as_u64()),
            (Some(28), Some(7), Some(393))
        );
        // the skeleton task's (RE.md "Session 10"): the bone offsets per character, Kasumi's capsules [14] / spheres [16]
        // Kasumi's look: 16 points, program 1 ends at once, program 2 looks at point 0 on the root (0x10 0x81 0)
        let look = &g("kasumi")["look"];
        assert_eq!(
            (look["points"].as_array().map(Vec::len), &look["code"][0], &look["programs"][1]),
            (Some(16), &serde_json::json!(0), &serde_json::json!(1))
        );
        let sk = &g("common")["skeleton"];
        assert_eq!(sk["offsets"].as_array().map(Vec::len), Some(26));
        // Kasumi's look limits (pitch -10922..2730, yaw 13653 / -10922, offsets 1820 / -2730, factors 25) and eyes
        assert_eq!(sk["head"][5]["limits"][0], serde_json::json!([-10922, 2730, 13653, -10922, 1820, -2730, 25, 25]));
        assert_eq!((sk["head"][5]["eyes"][0].as_i64(), sk["look_limits_ef60"][0].as_i64()), (Some(-2366), Some(-5461)));
        assert_eq!(
            (k["capsules"].as_array().map(Vec::len), k["spheres"].as_array().map(Vec::len)),
            (Some(34), Some(12))
        );
        assert_eq!((k["capsules"][15][1].as_f64(), k["spheres"][0][3].as_f64()), (Some(1.1999999284744263), Some(1.0)));
        let g: Value =
            serde_json::from_slice(&std::fs::read(out.join("assets/stage_data/index.json")).unwrap()).unwrap();
        assert_eq!(
            (g["stage09"]["ground"][0]["row"].as_u64(), g["stage09"]["ground"][0]["grid"].as_u64()),
            (Some(122), Some(0x10))
        );
        assert_eq!(g["stage09"]["ground"][0]["min"][0].as_f64(), Some(-15.0));
        // (stage 34's first object: chunk 180's middle, as ee's node 0x19C0D80 +0x10 holds it in a VS fight)
        let o = &g["stage34"]["ground"][0]["objects"];
        assert_eq!(
            (o.as_array().map(Vec::len), o[0][0].as_f64(), o[0][2].as_f64()),
            (Some(4), Some(-0.6500018835067749), Some(-17.5))
        );
        assert_eq!(g["stage41"]["ground"][0]["objects"].as_array().map(Vec::len), Some(18));
        assert_eq!((s["turns_a4"][0].as_u64(), s["slow_frames"][8].as_u64()), (Some(0x8000), Some(5)));
        assert_eq!(
            (s["stances"][2]["limbs"][0][3].as_i64(), s["stances"][5]["rot"][1].as_i64()),
            (Some(6529), Some(10922))
        );
        assert_eq!(m["gameplay"].as_array().map(Vec::len), Some(14));
        let index: Value =
            serde_json::from_slice(&std::fs::read(out.join(format!("{ASSETS}/motion/index.json"))).unwrap()).unwrap();
        assert_eq!((index["leifang"].as_str(), index["common"].as_str()), (Some("leifan.mot"), Some("comon.mot")));
        assert_eq!(std::fs::read(out.join(format!("{ASSETS}/motion/kasumi.mot"))).unwrap().len(), 1_107_876);
        assert!(!out.join(".work").exists());
        use ok_converter_common::io::{PackVfs, StdStore, Vfs};
        let reopen = || {
            PackVfs::open(
                Box::new(StdStore::open(&out.join("doa2.pack")).unwrap()),
                Box::new(StdStore::open(&out.join("doa2.idx")).unwrap()),
            )
            .unwrap()
        };
        let pack = reopen();
        convert_disc(&Disc::open_path(Path::new(&disc)).unwrap(), &pack, &|_| {}).unwrap();
        pack.checkpoint(&[]).unwrap();
        drop(pack);
        let stored = reopen();
        let saved: Value = serde_json::from_slice(&stored.read("manifest.json").unwrap()).unwrap();
        assert_eq!(saved["fingerprint"], m["fingerprint"]);
        assert_eq!(fingerprint_vfs(&stored).unwrap(), fingerprint(&out.join(ASSETS)).unwrap());
        drop(stored);
        std::fs::remove_dir_all(&out).unwrap();
    }
}
