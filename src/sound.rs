//! `assets/audio/`: what a VS fight plays (SLUS_200.71; doa2core FORMATS.md "Sound"), from the disc's `sound/` files
//! and the executable's tables:
//!
//! ```text
//! audio/bank/<bank>/<vagi>.wav  a Sony IECS bank's samples (PS-ADPCM, their Vagi rate): fight_se1 / fight_se2 (ports
//!                               0 / 1) and every fighter's voice bank of the English voices (0x5A4CA0)
//! audio/vb/<dir>/<stem>.wav     the streamed sounds (raw PS-ADPCM .vb, mono, 23438 Hz: measured): the English table 0x5A4F10's
//!                               (sounds 0x8000 + k) and the announcer's (sound/sys/)
//! audio/music/<stem>.flac       the VS matches' music (sound/<stem>.int, 48000 Hz stereo: PCSX2-measured, L / R in 0x200-byte blocks)
//! audio/sound.json              {"banks": {bank: {note: [{"file", "speed", "gain"}]}}, "voices": {chr: {"bank", "id"}},
//!                               "streams": [file index per sound 0x8000 + k], "files": {file index: vb path},
//!                               "bgm": [music file per BGM id, 0x5A51C8], "bgm_of_chr": 0x4F08C8, "vs_bgm": 0x4F0E28}
//! ```
//! A key on (0x2B0928 / 0x2B0A88: note = id + 12 of program 0) plays its split's samples of velocity 127 at
//! 2^((note + transpose + detune / 128 - base - sample detune / 128) / 12) of their rate, at split x sample volume.
//! shortcut: the Japanese voices (0x5A4C68 / 0x5A4CD8) and the pans are not exported.

use crate::gameplay::{Exe, Mem};
use crate::rom::RomFile;
use anyhow::{Context, Result};
use serde_json::{Map, Value, json};
use std::path::Path;

/// SLUS_200.71's tables: bank .bd / .hd file indices 0x5A47C0 / 0x5A49B8 (u32 per bank), the English voice bank per
/// sound character 0x5A4CA0 (u16, 4 bytes apart), its sound id 0x5A5838 (u16), sound character per character
/// 0x4F9F40, the English streams 0x5A4F10 (u16 file index, 0 ends), BGM file names 0x5A51C8 (47 pointers), BGM per
/// character 0x4F08C8, the VS rotation 0x4F0E28 (12) and the cases of 0x272970 (a stage's bank) by the stage 0x621A40.
const TABLES: [(&str, [u32; 10]); 1] = [(
    "SLUS_200.71",
    [0x5A47C0, 0x5A49B8, 0x5A4CA0, 0x5A5838, 0x4F9F40, 0x5A4F10, 0x5A51C8, 0x4F08C8, 0x4F0E28, 0x621A40],
)];

pub fn write(files: &Path, rom: &[RomFile], exe: &[u8], boot: &str, assets: &Path) -> Result<()> {
    write_from(&crate::storage::Storage::Gallery, files, rom, exe, boot, assets)
}

pub(crate) fn write_from(
    store: &crate::storage::Storage<'_>,
    files: &Path,
    rom: &[RomFile],
    exe: &[u8],
    boot: &str,
    assets: &Path,
) -> Result<()> {
    let Some(&(_, [bd_t, hd_t, voice_t, id_t, chr_t, stream_t, bgm_t, bgm_chr_t, vs_t, stage_t])) =
        TABLES.iter().find(|t| t.0 == boot)
    else {
        return Ok(());
    };
    let e = Exe::new(exe).context("the executable is not an ELF")?;
    let path = |index: u32| {
        rom.iter()
            .find(|f| f.index == index as usize)
            .map(|f| f.path.as_str())
            .context("a file index past ROM_00.BIN's")
    };
    let out = assets.join("audio");
    let mut banks = Map::new();
    let mut bank = |name: &str| -> Result<()> {
        if !banks.contains_key(name) {
            let hd = store.read(files.join(format!("sound/{name}.hd")))?;
            let bd = store.read(files.join(format!("sound/{name}.bd")))?;
            banks.insert(name.into(), notes(store, name, &hd, &bd, &out).with_context(|| format!("sound/{name}.hd"))?);
        }
        Ok(())
    };
    let named = |idx: u16| -> Result<String> {
        let file = |t: u32| -> Result<String> {
            let p = path(e.u32(t + 4 * u32::from(idx)).context("no bank table")?)?;
            Ok(p.trim_start_matches("sound/").trim_end_matches(".bd").trim_end_matches(".hd").to_string())
        };
        let (b, h) = (file(bd_t)?, file(hd_t)?);
        anyhow::ensure!(b == h, "bank {idx}: {b}.bd with {h}.hd");
        Ok(b)
    };
    bank("fight_se1")?;
    bank("fight_se2")?;
    let mut voices = Map::new();
    for chr in 0..32u32 {
        let v = u32::from(e.byte(chr_t + chr).context("no sound character table")?);
        let Some(idx) = e.u16(voice_t + 4 * v).filter(|&i| i != 0xFFFF) else { continue };
        let b = named(idx)?;
        // (the extras' characters share character 0's entry: only the fighters' are kept)
        if v == 0 && chr != 0 {
            continue;
        }
        bank(&b)?;
        voices.insert(chr.to_string(), json!({"bank": b, "id": e.u16(id_t + 2 * v).context("no sound id table")?}));
    }
    // the stages' banks (their sounds' ids: 0x4000 + the note - 12): each case returns its bank's number (`jr $ra;
    // addiu $v0, $zero, n`), -1 for none
    let mut stages = Map::new();
    for stage in 0..0x2Du32 {
        let case = e.u32(stage_t + 4 * stage).and_then(|at| e.u32(at + 4)).context("no stage bank table")?;
        anyhow::ensure!(case >> 16 == 0x2402, "stage {stage}'s bank: {case:08x}");
        if case & 0xFFFF != 0xFFFF {
            let b = named(case as u16)?;
            bank(&b)?;
            stages.insert(stage.to_string(), b.into());
        }
    }
    // the streams: the English table and the announcer (sound/sys/)
    let mut streams = Vec::new();
    while let Some(i) = e.u16(stream_t + 2 * streams.len() as u32).filter(|&i| i != 0) {
        streams.push(i);
    }
    let mut vb = Map::new();
    let sys = rom.iter().filter(|f| f.path.starts_with("sound/sys/")).map(|f| f.index as u32);
    for i in streams.iter().filter(|&&i| i != 0xFFFF).map(|&i| u32::from(i)).chain(sys) {
        let p = path(i)?;
        let wav = format!("vb/{}.wav", p.trim_start_matches("sound/").rsplit_once('.').map_or(p, |s| s.0));
        let pcm = crate::audio::decode_psadpcm(&store.read(files.join(p))?, true);
        // (PCSX2 M3: a win quote matches at 1.06 x 22050 Hz; 2000 / 4096 x 48000 = 23437.5 Hz taken)
        crate::audio::write_wav_from(store, &out.join(&wav), &pcm, 23438, 1)?;
        vb.insert(i.to_string(), wav.into());
    }
    // the music: BGM id -> file; the VS rotation's tracks converted
    let mut bgm = Vec::new();
    for k in 0..47u32 {
        let name = e.cstr(e.u32(bgm_t + 4 * k).context("no BGM table")?).context("a BGM file name")?;
        bgm.push(name.rsplit('/').next().and_then(|s| s.strip_suffix(".int")).unwrap_or_default().to_string());
    }
    let bgm_of_chr: Vec<u8> =
        (0..32).map(|c| e.byte(bgm_chr_t + c)).collect::<Option<_>>().context("no BGM per character")?;
    let vs_bgm: Vec<u8> = (0..12).map(|k| e.byte(vs_t + k)).collect::<Option<_>>().context("no VS rotation")?;
    for &c in &vs_bgm {
        let stem = bgm_of_chr.get(usize::from(c)).and_then(|&b| bgm.get(usize::from(b))).context("a VS track")?;
        let flac = out.join(format!("music/{stem}.flac"));
        if !store.exists(&flac) {
            let pcm = crate::audio::decode_int(&store.read(files.join(format!("sound/{stem}.int")))?, 0x200);
            let pcm = ok_converter_common::psx::Pcm { rate: 48000, channels: 2, samples: pcm };
            store.write(&flac, ok_converter_common::psx::flac(&pcm)?)?;
        }
    }
    let index = json!({"banks": banks, "voices": voices, "stages": stages, "streams": streams, "files": vb, "bgm": bgm,
        "bgm_of_chr": bgm_of_chr, "vs_bgm": vs_bgm});
    store.write(out.join("sound.json"), serde_json::to_vec(&index)?)?;
    Ok(())
}

/// A bank's samples written (`bank/<name>/<vagi>.wav`) and program 0's key map: note -> its split's samples of
/// velocity 127 with their speed, gain and, for one that loops, the seconds it goes back to (the IECS layout: docs/formats/menu_ref.py hd_programs, SCEI's field order).
fn notes(store: &crate::storage::Storage<'_>, name: &str, hd: &[u8], bd: &[u8], out: &Path) -> Option<Value> {
    let u16_ = |o: usize| Some(u16::from_le_bytes([*hd.get(o)?, *hd.get(o + 1)?]));
    let u32_ = |o: usize| Some(u32::from_le_bytes(hd.get(o..o + 4)?.try_into().ok()?));
    let chunk = |tag: &[u8]| -> Option<(usize, Vec<u32>)> {
        let i = hd.windows(8).position(|w| w == tag)?;
        let n = u32_(i + 12)? as usize + 1;
        Some((i, (0..n).map(|k| u32_(i + 16 + 4 * k)).collect::<Option<_>>()?))
    };
    let (vi, vo) = chunk(b"IECSigaV")?;
    let (si, so) = chunk(b"IECSlpmS")?;
    let (ti, to) = chunk(b"IECStesS")?;
    let (pi, po) = chunk(b"IECSgorP")?;
    // the samples: Vagi k = {offset in the .bd, rate}
    let vag: Vec<(usize, u16)> = vo
        .iter()
        .map(|&o| Some((u32_(vi + o as usize)? as usize, u16_(vi + o as usize + 4)?)))
        .collect::<Option<_>>()?;
    let dir = out.join("bank").join(name);
    let mut written = vec![false; vag.len()];
    let mut loops = vec![None; vag.len()];
    let mut map = Map::new();
    let p = pi + *po.first()? as usize;
    let (sbo, n, sz) = (u32_(p)? as usize, usize::from(*hd.get(p + 4)?), usize::from(*hd.get(p + 5)?));
    for k in 0..n {
        let s = p + sbo + k * sz;
        let (set, lo, hi) = (u16_(s)?, *hd.get(s + 2)?, *hd.get(s + 4)?);
        let (vol, transpose, detune) = (*hd.get(s + 16)?, *hd.get(s + 18)? as i8, *hd.get(s + 19)? as i8);
        let Some(&o) = to.get(usize::from(set)).filter(|&&o| o != 0xFFFF_FFFF) else { continue };
        let t = ti + o as usize;
        let mut layers = Vec::new();
        for j in 0..usize::from(*hd.get(t + 3)?) {
            let Some(&so) = so.get(usize::from(u16_(t + 4 + 2 * j)?)) else { continue };
            let m = si + so as usize;
            let (v, vel_hi, base, sdetune, svol) =
                (u16_(m)?, *hd.get(m + 4)?, *hd.get(m + 11)?, *hd.get(m + 12)? as i8, *hd.get(m + 16)?);
            let (&(off, rate), seen) = (vag.get(usize::from(v))?, written.get_mut(usize::from(v))?);
            if vel_hi < 0x7F {
                continue;
            }
            if !*seen {
                let end = vag.iter().map(|x| x.0).filter(|&e| e > off).min().unwrap_or(bd.len()).min(bd.len());
                let data = bd.get(off..end)?;
                *loops.get_mut(usize::from(v))? =
                    crate::audio::loop_start(data).map(|s| s as f64 / f64::from(rate.max(1000)));
                let pcm = crate::audio::decode_psadpcm(data, true);
                crate::audio::write_wav_from(store, &dir.join(format!("{v}.wav")), &pcm, u32::from(rate.max(1000)), 1)
                    .ok()?;
                *seen = true;
            }
            layers.push((v, base, sdetune, svol, loops.get(usize::from(v)).copied().flatten()));
        }
        for note in lo..=hi {
            let l: Vec<Value> = layers
                .iter()
                .map(|&(v, base, sdetune, svol, again)| {
                    let semis = f64::from(note) + f64::from(transpose) + f64::from(detune) / 128.0
                        - f64::from(base)
                        - f64::from(sdetune) / 128.0;
                    json!({"file": format!("bank/{name}/{v}.wav"), "speed": (semis / 12.0).exp2(),
                        "gain": f64::from(vol) / 127.0 * f64::from(svol) / 127.0, "loop": again})
                })
                .collect();
            if !l.is_empty() {
                map.insert(note.to_string(), l.into());
            }
        }
    }
    Some(map.into())
}
