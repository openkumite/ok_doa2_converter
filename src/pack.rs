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
pub const FORMAT: i64 = 3;
/// The folder of the files the game reads (its game root).
pub const ASSETS: &str = "assets";

/// The ROM_00.BIN members the pack is made from: the fighters, their motions and the stages.
const NEEDED: [&str; 3] = ["dat/char/", "dat/stage/", "bin/"];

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
    let work = out.join(".work");
    // (doa2conv's modules index the disc's data directly: a panic on a bad disc is an error)
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| write(disc, out, &work, log)))
        .map_err(|p| {
            anyhow!("the disc's data is not as expected: {}", p.downcast_ref::<String>().map_or("", |s| s.as_str()))
        })
        .and_then(|r| r);
    let _ = std::fs::remove_dir_all(&work);
    r
}

fn write(disc: &Path, out: &Path, work: &Path, log: &dyn Fn(&str)) -> Result<()> {
    log(&format!("[doa2] opening {}", disc.display()));
    let image = Disc::open_path(disc)?;
    let mut iso = Iso::open(image.data()?)?;
    let mut file = |name: &str| -> Result<Vec<u8>> {
        let (lba, size) = iso.find(name).with_context(|| format!("the disc has no {name}"))?;
        iso.read_file(lba, size)
    };
    let (boot, disc_id) = check_boot(&file("SYSTEM.CNF")?)?;
    let exe = file(boot)?;
    let (rom_lba, rom_size) = iso.find("ROM_00.BIN").context("the disc has no ROM_00.BIN")?;
    let files = crate::rom::read_directory(&exe, u64::from(rom_size))?;

    // doa2conv's layout: raw/<executable>, files/<ROM_00.BIN member>
    std::fs::create_dir_all(work.join("raw"))?;
    std::fs::write(work.join("raw").join(boot), &exe)?;
    let src = work.join("files");
    let mut n = 0;
    for f in files.iter().filter(|f| NEEDED.iter().any(|d| f.path.starts_with(d))) {
        if f.path.split('/').any(|c| c.is_empty() || c == "." || c == "..") {
            bail!("ROM_00.BIN member {:?}: not a plain relative path", f.path);
        }
        let dest = src.join(&f.path);
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let lba = u32::try_from(f.offset / 2048)
            .ok()
            .and_then(|o| rom_lba.checked_add(o))
            .context("ROM_00.BIN member past the disc")?;
        std::fs::write(&dest, iso.read_file(lba, f.size as u32)?)?;
        n += 1;
    }
    log(&format!("[doa2] {n} of {} files of ROM_00.BIN", files.len()));

    let assets = out.join(ASSETS);
    let _ = std::fs::remove_dir_all(&assets);
    let ctx =
        convert::Ctx { src, out: assets.clone(), assets: Default::default(), errors: Default::default(), ogg: false };
    log("[doa2] fighters and their motions");
    convert::models(&ctx)?;
    log("[doa2] stages");
    convert::stages(&ctx)?;
    log("[doa2] fight data");
    let gameplay = crate::gameplay::write(&ctx.src, &exe, boot, &assets)?;
    motions(&ctx.src, &assets, &gameplay)?;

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
        "fingerprint": format!("{:016x}", fingerprint(&assets)?),
        "fighters": fighters,
        "stages": stages,
        "gameplay": gameplay,
        "warnings": warnings,
    });
    std::fs::write(out.join("manifest.json"), serde_json::to_string_pretty(&manifest)?)?;
    Ok(())
}

/// `assets/motion/`: the motion files of the `fighters` and the common one, and their index.
fn motions(files: &Path, assets: &Path, fighters: &[String]) -> Result<()> {
    let dir = assets.join("motion");
    std::fs::create_dir_all(&dir)?;
    let mut index = serde_json::Map::new();
    // (the disc names a fighter's motion file by the first 6 letters of its bin's: leifang.bin, leifan.mot)
    for (key, stem) in fighters.iter().map(|n| (n.as_str(), n.get(..6).unwrap_or(n))).chain([("common", "comon")]) {
        let file = format!("{stem}.mot");
        std::fs::copy(files.join("bin").join(&file), dir.join(&file))
            .with_context(|| format!("the disc has no bin/{file}"))?;
        index.insert(key.into(), file.into());
    }
    std::fs::write(dir.join("index.json"), serde_json::to_vec(&index)?)?;
    Ok(())
}

/// FNV-1a 64 of every file under `dir`: its path (relative, `/`) then its bytes, in path order.
pub fn fingerprint(dir: &Path) -> Result<u64> {
    let mut paths: Vec<PathBuf> = walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .collect();
    paths.sort();
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for p in paths {
        let rel = p.strip_prefix(dir).unwrap_or(&p).to_string_lossy().replace('\\', "/");
        for b in rel.bytes().chain(std::fs::read(&p)?) {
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
        std::fs::remove_dir_all(&out).unwrap();
    }
}
