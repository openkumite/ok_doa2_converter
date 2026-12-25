//! Conversion driver: walks the unpacked ROM tree and writes modern formats + manifest.json.

use crate::audio;

pub const GALLERY_HTML: &str = include_str!("../gallery/index.html");

/// Write index.html with a build stamp so a stale browser tab is easy to spot.
pub fn write_gallery(dir: &Path) -> Result<()> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let html = GALLERY_HTML.replace("__BUILD__", &format!("build {} | v{}", stamp, env!("CARGO_PKG_VERSION")));
    std::fs::write(dir.join("index.html"), html)?;
    Ok(())
}
use anyhow::{Context, Result};
use rayon::prelude::*;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Serialize, Clone, Debug)]
pub struct Asset {
    pub kind: String,  // audio | music | video | image | model | stage | motion
    pub group: String, // gallery grouping, e.g. "voices/ay"
    pub name: String,
    pub files: Vec<String>, // paths relative to the output dir
    pub meta: serde_json::Value,
}

pub struct Ctx {
    pub src: PathBuf,
    pub out: PathBuf,
    pub assets: Mutex<Vec<Asset>>,
    pub errors: Mutex<Vec<String>>,
    pub ogg: bool,
}

impl Ctx {
    pub fn add(&self, a: Asset) {
        self.assets.lock().unwrap().push(a);
    }
    pub fn err(&self, what: impl Into<String>) {
        let s = what.into();
        eprintln!("warn: {s}");
        self.errors.lock().unwrap().push(s);
    }
    pub fn rel(&self, p: &Path) -> String {
        p.strip_prefix(&self.out).unwrap_or(p).to_string_lossy().replace('\\', "/")
    }
    pub fn files_with_ext(&self, ext: &str) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = walkdir::WalkDir::new(&self.src)
            .into_iter()
            .filter_map(|e| e.ok())
            .map(|e| e.into_path())
            .filter(|p| p.extension().map(|e| e.eq_ignore_ascii_case(ext)).unwrap_or(false))
            .collect();
        v.sort();
        v
    }
    pub fn stem(p: &Path) -> String {
        p.file_stem().unwrap().to_string_lossy().to_lowercase()
    }
    /// Write a WAV (and Ogg/Opus) and return the gallery file list.
    fn emit_audio(&self, dir: &Path, name: &str, pcm: &[i16], rate: u32, ch: u16) -> Result<Vec<String>> {
        std::fs::create_dir_all(dir)?;
        let wav = dir.join(format!("{name}.wav"));
        audio::write_wav(&wav, pcm, rate, ch)?;
        let mut files = vec![];
        if self.ogg {
            let ogg = dir.join(format!("{name}.ogg"));
            if audio::to_ogg(&wav, &ogg) {
                files.push(self.rel(&ogg));
            }
        }
        files.push(self.rel(&wav));
        Ok(files)
    }
}

fn dur(n: usize, rate: u32, ch: u16) -> serde_json::Value {
    serde_json::json!({ "rate": rate, "channels": ch, "seconds": (n as f64 / ch as f64 / rate as f64 * 100.0).round() / 100.0 })
}

pub fn audio(ctx: &Ctx) -> Result<()> {
    // Raw voice clips (.vb): mono PS-ADPCM, 22050 Hz (same as the voice banks).
    ctx.files_with_ext("vb").par_iter().for_each(|p| {
        let r: Result<()> = (|| {
            let pcm = audio::decode_psadpcm(&std::fs::read(p)?, false);
            let who = p.parent().unwrap().file_name().unwrap().to_string_lossy().to_string();
            let name = Ctx::stem(p);
            let files = ctx.emit_audio(&ctx.out.join("audio/voice").join(&who), &name, &pcm, 22050, 1)?;
            ctx.add(Asset { kind: "audio".into(), group: format!("Voice clips/{who}"), name, files, meta: dur(pcm.len(), 22050, 1) });
            Ok(())
        })();
        if let Err(e) = r {
            ctx.err(format!("{}: {e}", p.display()));
        }
    });

    // Sound banks (.hd header + .bd body).
    ctx.files_with_ext("hd").par_iter().for_each(|hd| {
        let r: Result<()> = (|| {
            let bd = hd.with_extension("bd");
            let bank = Ctx::stem(hd);
            let sounds = audio::decode_bank(&std::fs::read(hd)?, &std::fs::read(&bd)?)?;
            let group = if bank.starts_with("voice") || bank.starts_with("evoice") {
                "Voice banks"
            } else if bank.contains("_c") || bank.contains("_end") || bank.contains("_vs") {
                "Cutscene audio"
            } else {
                "Sound effects"
            };
            for (i, (rate, pcm)) in sounds.iter().enumerate() {
                if pcm.iter().all(|&s| s == 0) {
                    continue;
                }
                let name = format!("{bank}_{i:03}");
                let files = ctx.emit_audio(&ctx.out.join("audio/bank").join(&bank), &name, pcm, *rate, 1)?;
                ctx.add(Asset { kind: "audio".into(), group: format!("{group}/{bank}"), name, files, meta: dur(pcm.len(), *rate, 1) });
            }
            Ok(())
        })();
        if let Err(e) = r {
            ctx.err(format!("{}: {e}", hd.display()));
        }
    });

    // Music (.int): stereo PCM16, 0x200 interleave, 44100 Hz.
    ctx.files_with_ext("int").par_iter().for_each(|p| {
        let r: Result<()> = (|| {
            let pcm = audio::decode_int(&std::fs::read(p)?, 0x200);
            let name = Ctx::stem(p);
            let files = ctx.emit_audio(&ctx.out.join("music"), &name, &pcm, 44100, 2)?;
            ctx.add(Asset { kind: "music".into(), group: "Music".into(), name, files, meta: dur(pcm.len(), 44100, 2) });
            Ok(())
        })();
        if let Err(e) = r {
            ctx.err(format!("{}: {e}", p.display()));
        }
    });
    Ok(())
}

pub fn video(ctx: &Ctx) -> Result<()> {
    for p in ctx.files_with_ext("ipu") {
        let dir = ctx.out.join("video");
        std::fs::create_dir_all(&dir)?;
        let name = Ctx::stem(&p);
        let mp4 = dir.join(format!("{name}.mp4"));
        let ok = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(&p)
            .args(["-vf", "scale=iw*2:ih*2:flags=lanczos", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "16", "-movflags", "+faststart"])
            .arg(&mp4)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            ctx.add(Asset { kind: "video".into(), group: "FMV".into(), name, files: vec![ctx.rel(&mp4)], meta: serde_json::json!({}) });
        } else {
            ctx.err(format!("{}: ffmpeg failed", p.display()));
        }
    }
    Ok(())
}

pub fn write_manifest(ctx: &Ctx) -> Result<()> {
    let mut assets = ctx.assets.lock().unwrap().clone();
    assets.sort_by(|a, b| (&a.kind, &a.group, &a.name).cmp(&(&b.kind, &b.group, &b.name)));
    // Merge with an existing manifest so phases can be run separately.
    write_gallery(&ctx.out)?;
    let path = ctx.out.join("manifest.json");
    let kinds: std::collections::HashSet<_> = assets.iter().map(|a| a.kind.clone()).collect();
    let mut merged: Vec<serde_json::Value> = std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v["assets"].as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|a| !kinds.contains(a["kind"].as_str().unwrap_or("")))
        .collect();
    merged.extend(assets.iter().map(|a| serde_json::to_value(a).unwrap()));
    let errors = ctx.errors.lock().unwrap().clone();
    std::fs::write(&path, serde_json::to_string_pretty(&serde_json::json!({ "game": "Dead or Alive 2 Hardcore (PS2)", "assets": merged, "warnings": errors }))?)?;
    eprintln!("manifest: {} assets ({} new), {} warnings", merged.len(), assets.len(), errors.len());
    Ok(())
}

pub fn group_for(ctx: &Ctx, p: &Path) -> String {
    let rel = p.strip_prefix(&ctx.src).unwrap_or(p).parent().map(|d| d.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    rel.trim_start_matches("dat/").to_string()
}

pub fn images(ctx: &Ctx) -> Result<()> {
    use crate::tex;
    ctx.files_with_ext("tgs").par_iter().for_each(|p| {
        let r: Result<()> = (|| {
            let d = std::fs::read(p)?;
            if d.len() < 0x30 {
                return Ok(()); // a few stub files are 20-28 bytes
            }
            let t = tex::parse(&d)?;
            let group = group_for(ctx, p);
            let name = Ctx::stem(p);
            let dir = ctx.out.join("images").join(&group);
            std::fs::create_dir_all(&dir)?;
            if let Some(img) = t.stitched() {
                let png = dir.join(format!("{name}.png"));
                tex::write_png(&png, &img)?;
                ctx.add(Asset { kind: "image".into(), group: format!("Images/{group}"), name, files: vec![ctx.rel(&png)], meta: serde_json::json!({"w": img.w, "h": img.h}) });
                return Ok(());
            }
            let imgs = t.images();
            let sub = dir.join(&name);
            std::fs::create_dir_all(&sub)?;
            let mut files = Vec::new();
            for (i, img) in imgs.iter().enumerate() {
                let Some(img) = img else { continue };
                let png = sub.join(format!("{name}_{i:03}.png"));
                tex::write_png(&png, img)?;
                files.push(ctx.rel(&png));
            }
            if !files.is_empty() {
                ctx.add(Asset { kind: "texset".into(), group: format!("Textures/{group}"), name, meta: serde_json::json!({"count": files.len()}), files });
            }
            Ok(())
        })();
        if let Err(e) = r {
            ctx.err(format!("{}: {e}", p.display()));
        }
    });
    Ok(())
}

pub fn icons(ctx: &Ctx) -> Result<()> {
    use crate::{gltf, ico, tex};
    for p in ctx.files_with_ext("ico") {
        let r: Result<()> = (|| {
            let icon = ico::parse(&std::fs::read(&p)?)?;
            let mut g = gltf::Gltf::default();
            let png = tex::png_bytes(&tex::Image { w: 128, h: 128, rgba: icon.tex.clone(), tbp: 0, psm: 0 })?;
            let t = g.add_png(&png);
            let m = g.add_material("icon", Some(t), false);
            let n = icon.pos.len() as u32;
            let mesh = g.add_mesh("icon", vec![gltf::Prim { pos: icon.pos.clone(), nrm: icon.nrm.clone(), uv: icon.uv.clone(), idx: (0..n).collect(), material: Some(m), col: None, joints: None, weights: None, extras: None }]);
            let node = g.add_node(serde_json::json!({"name": "icon", "mesh": mesh}));
            g.add_root(node);
            let dir = ctx.out.join("models/icon");
            std::fs::create_dir_all(&dir)?;
            let name = Ctx::stem(&p);
            let glb = dir.join(format!("{name}.glb"));
            std::fs::write(&glb, g.to_glb())?;
            let thumb = dir.join(format!("{name}_tex.png"));
            std::fs::write(&thumb, &png)?;
            let mut a = Asset { kind: "icon".into(), group: "Memory card icons".into(), name, files: vec![ctx.rel(&glb)], meta: serde_json::json!({"triangles": n / 3, "parts": 1}) };
            a.meta["thumb"] = serde_json::json!(ctx.rel(&thumb));
            ctx.add(a);
            Ok(())
        })();
        if let Err(e) = r {
            ctx.err(format!("{}: {e}", p.display()));
        }
    }
    Ok(())
}

/// Decode a .tgs into PNG bytes per texture ordinal (None where an image failed to decode).
pub fn texture_pngs(tgs: &Path) -> Vec<Option<Vec<u8>>> {
    texture_pngs_from(&crate::storage::Storage::Gallery, tgs)
}

pub(crate) fn texture_pngs_from(store:&crate::storage::Storage<'_>,tgs: &Path) -> Vec<Option<Vec<u8>>> {
    let Ok(d) = store.read(tgs) else { return vec![] };
    let Ok(t) = crate::tex::parse(&d) else { return vec![] };
    t.images().iter().map(|i| i.as_ref().and_then(|i| crate::tex::png_bytes(i).ok())).collect()
}

fn has_transparency(png: &[u8]) -> bool {
    // cheap check: decode and look for alpha < 200
    let dec = png::Decoder::new(std::io::Cursor::new(png));
    let Ok(mut r) = dec.read_info() else { return false };
    let mut buf = vec![0; r.output_buffer_size().unwrap_or(0)];
    let Ok(info) = r.next_frame(&mut buf) else { return false };
    info.color_type == png::ColorType::Rgba && buf[..info.buffer_size()].chunks_exact(4).any(|p| p[3] < 200)
}

/// Build a GLB from psp sub-batches. `xf` maps (chunk, vertex) -> transformed vertex.
/// `flips`: the flip-books' lists (image ordinals) by chunk (`flip_books`).
pub fn psp_to_glb(name: &str, chunks: &[&crate::psp::Chunk], pngs: &[Option<Vec<u8>>], flips: &std::collections::BTreeMap<usize, Vec<u32>>) -> (Vec<u8>, usize) {
    use crate::gltf;
    use std::collections::BTreeMap;
    let mut g = gltf::Gltf::default();
    let mut tex_ids: BTreeMap<u32, (usize, bool)> = BTreeMap::new();
    let mut mats: BTreeMap<(Option<u32>, bool, bool, bool, Option<Vec<u32>>), usize> = BTreeMap::new();
    let mut prims: BTreeMap<(usize, usize, u32, Option<[u32; 10]>), gltf::Prim> = BTreeMap::new();
    let mut tris = 0;
    let mut seen = std::collections::HashMap::new();
    let has = |t: u32| pngs.get(t as usize).map(|p| p.is_some()).unwrap_or(false);
    for c in chunks {
        let tex = c.tex.filter(|&t| has(t));
        let blend = c.blend;
        let prelit = c.mode == 2;
        // (a flip-book's batch: its texture, then the list's next ones in turn (the lists' entries are distinct))
        let flip = tex.and_then(|t| {
            let l = flips.get(&c.index)?;
            let p = l.iter().position(|&e| e == t)?;
            let s: Vec<u32> = (0..l.len()).map(|k| l[(p + k) % l.len()]).collect();
            s.iter().all(|&t| has(t)).then_some(s)
        });
        let key = (tex, blend, prelit, c.fog, flip.clone());
        let mat = *mats.entry(key).or_insert_with(|| {
            let ti = tex.map(|t| match &flip {
                // (its pictures in a row: material extras `ps2_frames`, as Tekken 4's flip-books)
                Some(s) => {
                    let png = |t: u32| pngs[t as usize].as_ref().unwrap();
                    let first = g.add_png(png(s[0]));
                    s[1..].iter().for_each(|&t| _ = g.add_png(png(t)));
                    (first, has_transparency(png(s[0])))
                }
                None => *tex_ids.entry(t).or_insert_with(|| {
                    let png = pngs[t as usize].as_ref().unwrap();
                    (g.add_png(png), has_transparency(png))
                }),
            });
            let mode = if blend { "BLEND" } else if ti.map(|x| x.1).unwrap_or(false) { "MASK" } else { "OPAQUE" };
            let label = match tex { Some(t) => format!("tex{t:03}"), None => "untextured".into() };
            let m = g.add_material_mode(&label, ti.map(|x| x.0), mode);
            // (fogged: material extras "fog", as Tekken Tag's arenas'; the fog itself is the stage's, common.json)
            if c.fog {
                g.materials[m]["extras"] = serde_json::json!({"fog": 1});
            }
            if let (Some(s), Some((first, _))) = (&flip, ti) {
                g.materials[m]["extras"]["ps2_frames"] = (first..first + s.len()).collect::<Vec<_>>().into();
            }
            m
        });
        // a primitive per chunk and, for a lit batch, per VU1 lighting (extras "doa2_light" as the fighters' parts,
        // character.md 12): the stages' code shows, hides and moves chunks one by one
        // (and the VU1 program the batch's Q+0x24 picks: 0x2A8840's MSCAL, psp::Chunk::mode)
        let lit = (!prelit).then(|| std::array::from_fn::<f32, 10, _>(|i| c.light.get(i).copied().unwrap_or(c.mode as f32)));
        // (and a list's batch, drawn after the fighters and their shadows: extras "doa2_list" its Q+0x34)
        let p = prims.entry((mat, c.index, c.list, lit.map(|l| l.map(f32::to_bits)))).or_insert_with(|| {
            let mut extras = match lit {
                Some(l) => serde_json::json!({"chunk": c.index, "doa2_light": l}),
                None => serde_json::json!({"chunk": c.index}),
            };
            if c.list != 0 {
                extras["doa2_list"] = c.list.into();
            }
            gltf::Prim { pos: vec![], nrm: vec![], uv: vec![], idx: vec![], material: Some(mat), col: Some(vec![]), joints: None, weights: None, extras: Some(extras) }
        });
        // (a lit batch's alpha: its colour scale's (qw2 w, 128 = 1), the translucency of floors over the stage's
        // mirrored copy beneath; its colour is the engine's, by doa2_light; prelit batches (VU1 L28E) take their
        // vertices' colours and alpha)
        let scale = [1.0, 1.0, 1.0, (c.light[5] / 128.0).clamp(0.0, 1.0)];
        let base = p.pos.len() as u32;
        for v in &c.verts {
            p.pos.push(v.pos);
            p.nrm.push(v.nrm);
            p.uv.push(v.uv);
            if let Some(col) = p.col.as_mut() {
                col.push(if prelit { v.col.map(|x| x.clamp(0.0, 1.0)) } else { scale });
            }
        }
        emit_tris(p, base, &c.tris, &mut seen, 0.002);
        tris += c.tris.len();
    }
    // pre-lit prims: drop normals (lighting is baked)
    for ((mat, ..), p) in prims.iter_mut() {
        if mats.iter().any(|(k, m)| m == mat && k.2) {
            p.nrm.clear();
        }
    }
    let mesh = g.add_mesh(name, prims.into_values().collect());
    let node = g.add_node(serde_json::json!({"name": name, "mesh": mesh}));
    g.add_root(node);
    (g.to_glb(), tris)
}

/// Append triangles to a primitive. Exact duplicates of an earlier triangle (same three positions,
/// typically decal/overlay layers) z-fight in WebGL, while the PS2 simply draws the later one on top.
/// Such copies get their own vertices, pushed `eps` per repeat along the face normal so they win.
fn emit_tris(p: &mut crate::gltf::Prim, base: u32, tris: &[[u32; 3]], seen: &mut std::collections::HashMap<[[i32; 3]; 3], u32>, eps: f32) {
    let key = |v: [f32; 3]| v.map(|x| (x * 10000.0).round() as i32);
    for t in tris {
        let idx = t.map(|i| (base + i) as usize);
        let mut k = idx.map(|i| key(p.pos[i]));
        k.sort();
        let n = seen.entry(k).or_insert(0);
        *n += 1;
        if *n == 1 {
            p.idx.extend(idx.iter().map(|&i| i as u32));
            continue;
        }
        let (a, b, c) = (p.pos[idx[0]], p.pos[idx[1]], p.pos[idx[2]]);
        let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let mut f = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        let l = (f[0] * f[0] + f[1] * f[1] + f[2] * f[2]).sqrt().max(1e-12);
        f = f.map(|x| x / l * eps * (*n - 1) as f32);
        for &i in &idx {
            let q = p.pos[i];
            p.pos.push([q[0] + f[0], q[1] + f[1], q[2] + f[2]]);
            if !p.nrm.is_empty() { let v = p.nrm[i]; p.nrm.push(v); }
            if !p.uv.is_empty() { let v = p.uv[i]; p.uv.push(v); }
            if let Some(c) = p.col.as_mut() { let v = c[i]; c.push(v); }
            if let Some(j) = p.joints.as_mut() { let v = j[i]; j.push(v); }
            if let Some(w) = p.weights.as_mut() { let v = w[i]; w.push(v); }
            p.idx.push(p.pos.len() as u32 - 1);
        }
    }
}

/// English stage names from the executable's in-game caption table ("- THE WHITE STORM -", ...):
/// pointers interleaved by language (eng, fra, ger, ita, esp), one row per stage, 46 rows.
fn stage_names(exe: &[u8]) -> Vec<String> {
    let u32at = |o: usize| u32::from_le_bytes(exe[o..o + 4].try_into().unwrap());
    let Some(pos) = exe.windows(20).position(|w| w == b"- THE WHITE STORM -\0") else { return vec![] };
    // PT_LOAD segments (file offset, vaddr, file size): two in SLPS_250.26, one in SLUS_200.71
    let ph = |o: usize| exe.get(o..o + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let phnum = exe.get(0x2c..0x2e).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let segs: Vec<(usize, u32, usize)> = (0..phnum)
        .map(|i| ph(0x1c) as usize + 32 * i)
        .filter(|&p| ph(p) == 1)
        .map(|p| (ph(p + 4) as usize, ph(p + 8), ph(p + 16) as usize))
        .collect();
    let f2v = |o: usize| segs.iter().find(|(off, _, sz)| o >= *off && o < off + sz).map(|(off, va, _)| va + (o - off) as u32);
    let v2f = |v: u32| segs.iter().find(|(_, va, sz)| v >= *va && v < va + *sz as u32).map(|(off, va, _)| off + (v - va) as usize);
    let Some(va) = f2v(pos) else { return vec![] };
    let Some(tab) = (0..exe.len() - 4).step_by(4).find(|&i| u32at(i) == va) else { return vec![] };
    (0..46)
        .map(|k| {
            let o = tab + 4 * 5 * k;
            let s = v2f(u32at(o)).map(|f| {
                let end = exe[f..].iter().position(|&b| b == 0).unwrap_or(0);
                String::from_utf8_lossy(&exe[f..f + end]).trim_matches(|c| c == '-' || c == ' ').to_string()
            });
            let s = s.unwrap_or_default();
            // Title case like the game's English captions ("THE L'S CASTLE" -> "The L's Castle")
            s.split(' ')
                .map(|w| if w.len() == 1 || w.chars().all(|c| c.is_ascii_digit()) { w.to_string() } else {
                    let l = w.to_lowercase();
                    let mut c = l.chars();
                    match c.next() { Some(f) => f.to_uppercase().collect::<String>() + c.as_str(), None => String::new() }
                })
                .collect::<Vec<_>>()
                .join(" ")
                .replace(" Of ", " of ")
        })
        .collect()
}

/// A record of a stage's draw lists (SLUS_200.71, 0xC bytes): +0 a pointer to a wall's point and normal (0: not a
/// wall), +8 s16 its chunk (the psp's chunk record), +0xB s8 `shown` (not a wall: drawn; a wall: drawn while the eye
/// is in front, else faded by it).
pub struct StageRecord {
    pub wall: u32,
    pub chunk: u16,
    pub shown: bool,
}

/// The records of stage `id`'s draw lists, read where its draw code reads them: stage 12's 0x32E568, 0x5E8390 (29
/// records, drawn when shown), the walls 0x5E8670 (38), 0x5E8848 (9), 0x5E88B8 (2); stage 14's 0x330E98, its list
/// 0x5E9330 (8 u32), its flip-books 0x5E9350 / 0x5E9370 (32 bytes each) and chunk 75 (placed by the engine); stage
/// 18's 0x3338F8, its lists 0x5E9A30 .. 0x5E9AF0 and chunks 10, 89, 90, 103, 104; stage 10's 0x32AAC8, its list
/// 0x5E79D8, its audience 0x5E7C00 / 0x5E7C28 and the chunks it names; stage 9's 0x325578; stage 38's 0x360790.
// shortcut: stages 2, 5, 8, 9, 10, 12, 14, 18, 19, 20, 24, 36, 37, 38, 40 and 44 only (each stage has its own draw code); upgrade: the other stages' lists
pub fn stage_lists(exe: &[u8], id: u32) -> Option<Vec<StageRecord>> {
    let m = ee::mem::Mem::new(exe);
    if id == 14 {
        let shown = |chunk: u16| StageRecord { wall: 0, chunk, shown: true };
        let list = (0..8).map(|k| m.rd32(0x5E9330 + 4 * k) as u16).chain((0..64).map(|k| u16::from(m.rd8(0x5E9350 + k)))).chain([75]);
        return Some(list.map(shown).collect());
    }
    if id == 10 {
        // stage 10's draw code 0x32AAC8: list 0x5E79D8 (70), its curtain, boxes, lamps and audience (0x5E7C00 / 0x5E7C28)
        let m = &m;
        let list = (0..70).map(|k| m.rd32(0x5E79D8 + 4 * k)).chain((0..10).flat_map(|k| [m.rd32(0x5E7C00 + 4 * k), m.rd32(0x5E7C28 + 4 * k)]));
        let fixed = [0, 1, 11, 13, 14, 16, 24, 25, 86, 87, 98, 99, 100, 129, 130, 132, 133, 134, 135, 147, 148, 149, 150];
        return Some(list.map(|k| k as u16).chain(fixed).map(|chunk| StageRecord { wall: 0, chunk, shown: true }).collect());
    }
    if id == 18 {
        // stage 18's draw code 0x3338F8: its lists (0x5E9A30 .. 0x5E9AF0) and chunks 10, 89, 90, 103, 104
        let lists = [(0x5E9A30, 8), (0x5E9B18, 15), (0x5E9B58, 27), (0x5E9A00, 6), (0x5E9AD8, 5), (0x5E9AC0, 5), (0x5E9A20, 4), (0x5E9AF0, 10)];
        let m = &m;
        let list = lists.into_iter().flat_map(|(at, n)| (0..n).map(move |k| m.rd32(at + 4 * k) as u16)).chain([10, 89, 90, 103, 104]);
        return Some(list.map(|chunk| StageRecord { wall: 0, chunk, shown: true }).collect());
    }
    if id == 9 {
        // stage 9's draw code 0x325578: its lists (0x5E7178 .. 0x5E73F8) and the chunks it names (the shaft's walls,
        // cage and wheels, gates, rungs, the lift's floor, doors, lamps and corners; before the clock's 0x21B the intro's
        // floor 142..145 with its doors 65..72, 137 (0x325FC4) and the pit's machinery 5, 12, 33, 64, 84, 85, 138
        // (0x3267A4)), and the flare 233 0x32A748 places before the camera
        let lists = [(0x5E71F8, 24), (0x5E71B8, 15), (0x5E7178, 15), (0x5E72C0, 43), (0x5E7258, 8), (0x5E7278, 17), (0x5E7370, 32), (0x5E73F8, 5)];
        let m = &m;
        let list = lists.into_iter().flat_map(|(at, n)| (0..n).map(move |k| m.rd32(at + 4 * k) as u16));
        let fixed = [5, 12, 25, 33, 40, 41, 42, 43, 44, 48, 49, 50, 51, 53, 54, 58, 59, 64, 65, 66, 67, 68, 69, 70, 71, 72, 77, 79, 80, 82, 83, 84, 85, 90, 119, 134, 135, 137, 138, 141, 142, 143, 144, 145, 170, 171, 233];
        return Some(list.chain(fixed).map(|chunk| StageRecord { wall: 0, chunk, shown: true }).collect());
    }
    if id == 38 {
        // stage 38's draw code 0x360790: its tables 0x5F7600 .. 0x5F7970 (lists, the bolts' and the flip-book's frames,
        // 0 ends a list) and the chunks it names (the arms, the smoke, the wheels, the flash, the skies, the water 171);
        // the water's rings 0x5E1F08 (0x30DD70) and splashes 0x5E2278 (0x30EDB0: chunk and alpha by frame)
        let water = (0..10).map(|k| m.rd32(0x5E1F08 + 4 * k)).chain((0..36).map(|k| m.rd32(0x5E2278 + 8 * k)));
        let list = (0..0xDC).map(|k| m.rd32(0x5F7600 + 4 * k)).chain(water).map(|c| c as u16).filter(|&c| c != 0);
        let fixed = [49, 50, 51, 52, 54, 55, 56, 83, 84, 85, 86, 87, 88, 89, 111, 124, 125, 126, 127, 128, 129, 153, 154, 155, 171];
        return Some(list.chain(fixed).map(|chunk| StageRecord { wall: 0, chunk, shown: true }).collect());
    }
    if id == 44 {
        // stage 44's draw code 0x36D6F0 (0x360790's over its own chunks): its tables 0x5FBC10 .. 0x5FBF80 and the chunks
        // it names (the arms, the smoke, the wheels, the flash, the skies, 0x36E3A8's 170, the load's 140); the rings
        // 0x5E1F58 and splashes 0x5E2398
        let water = (0..20).map(|k| m.rd32(0x5E1F58 + 4 * k)).chain((0..36).map(|k| m.rd32(0x5E2398 + 8 * k)));
        let list = (0..0xDC).map(|k| m.rd32(0x5FBC10 + 4 * k)).chain(water).map(|c| c as u16).filter(|&c| c != 0);
        let fixed = [84, 85, 86, 87, 89, 90, 91, 118, 119, 120, 121, 122, 123, 124, 127, 140, 141, 142, 143, 144, 145, 146, 153, 154, 170];
        return Some(list.chain(fixed).map(|chunk| StageRecord { wall: 0, chunk, shown: true }).collect());
    }
    if id == 5 {
        // stage 5's draw code 0x31DB68 in a fight: the sky 0x5E6890, lists 0x5E6BA8, 0x5E6680, 0x5E66A8, the flip-book
        // 0x5E68C8, the turbines' poles 0x5E66B8 and blades 144, the sea 0x5E6878 / 0x5E6888, the deck 0x5E6B78 /
        // 0x5E6B80, the railings' posts 0x5E67B8 and rails 0x5E6758, and 98, 99, 123, 124, 145
        let lists = [(0x5E6890, 6), (0x5E6BA8, 6), (0x5E6680, 10), (0x5E66A8, 4), (0x5E68C8, 8), (0x5E66B8, 5), (0x5E6878, 4), (0x5E6888, 1), (0x5E6B78, 1), (0x5E6B80, 9), (0x5E67B8, 24), (0x5E6758, 24)];
        let m = &m;
        let list = lists.into_iter().flat_map(|(at, n)| (0..n).map(move |k| m.rd32(at + 4 * k) as u16)).chain([98, 99, 123, 124, 144, 145]);
        return Some(list.map(|chunk| StageRecord { wall: 0, chunk, shown: true }).collect());
    }
    if id == 37 {
        // stage 37's draw code 0x35BFC8 in a fight: list 0x5F4AB8, the gate posts' 0x5F4B40 / 0x5F4B48, the wall cells'
        // lists 0x5F4CD0 .. 0x5F4DA0 and the fence panels' 0x5F5230 .. 0x5F5288 (8 bytes apart, ended by 0), and
        // 50, 51, 70, 71
        let m = &m;
        let cells = (0..27).map(|k| (0x5F4CD0 + 8 * k, 4)).chain((0..12).map(|k| (0x5F5230 + 8 * k, 8)));
        let lists = [(0x5F4AB8, 7), (0x5F4B40, 3), (0x5F4B48, 3)].into_iter().chain(cells);
        let list = lists.flat_map(|(at, n)| (0..n).map(move |k| u16::from(m.rd8(at + k)))).filter(|&c| c != 0).chain([0, 50, 51, 70, 71]);
        return Some(list.map(|chunk| StageRecord { wall: 0, chunk, shown: true }).collect());
    }
    if id == 19 {
        // stage 19's draw code 0x335208 on the upper floor: the chunks its code and tables (0x5E9C60, 0x5EA130 ..
        // 0x5EAD00) name
        let mut list = vec![0, 1, 2, 3, 5, 6, 8, 9, 16, 17, 18, 19, 20, 21, 22, 23, 24, 32, 36, 38, 39, 83, 84, 90, 91, 92, 93, 142, 148, 208, 209, 210];
        list.extend((40..=74).chain(95..=124).chain(153..=176).chain(180..=203).chain([206, 207]).chain(222..=230).filter(|c| ![164, 177, 178, 179, 211].contains(c)));
        return Some(list.into_iter().map(|chunk| StageRecord { wall: 0, chunk, shown: true }).collect());
    }
    if id == 2 {
        // stage 2's draw code 0x314F68: lists 0x5E55F0, 0x5E5550, 0x5E5670, 0x5E5690, the walls' panels 0x5E5520 (whole)
        // and 0x5E5538 (broken), and the chunks it names (the floor 44..47 with the eye outside, the corners 43, the
        // walls 22..25, the glass 64 / 65, the lamps 78 and 26, the flares 188, 190, 191, 192)
        let lists = [(0x5E55F0, 12), (0x5E5550, 40), (0x5E5670, 8), (0x5E5690, 8), (0x5E5520, 5), (0x5E5538, 5)];
        let m = &m;
        let list = lists.into_iter().flat_map(|(at, n)| (0..n).map(move |k| m.rd32(at + 4 * k) as u16));
        let fixed = [13, 22, 23, 24, 25, 26, 43, 44, 45, 46, 47, 64, 65, 78, 188, 190, 191, 192];
        return Some(list.chain(fixed).map(|chunk| StageRecord { wall: 0, chunk, shown: true }).collect());
    }
    if id == 20 {
        // stage 20's draw code 0x33B6F0 in a VERSUS fight: every chunk it draws in place (ee: a match of two CPUs, each
        // chunk by its record's address; the far ones 68..81 and 135..160 left out only behind the camera), and those
        // ok_doa2_pak_builder's stage::twenty places: the glows 48 / 50, the rails 59..66 and the moon 58.
        // shortcut: the flyer 47, the birds 67 and what breaks the rails throws (161..186) are left out; upgrade with them
        let list = (2..=40).chain([48, 50, 52, 54, 56, 58, 59, 61, 62, 63, 65, 66]).chain(68..=89).chain([91, 92, 94, 95]);
        let list = list.chain(97..=103).chain([106, 107, 108]).chain(111..=117).chain([119, 120, 121, 124]).chain(127..=130).chain(135..=160);
        return Some(list.map(|chunk| StageRecord { wall: 0, chunk, shown: true }).collect());
    }
    if id == 8 {
        // stage 8's draw code 0x321F00 in a VERSUS fight, the floor whole: the chunks it draws (ee: frames 1397..1900 of
        // doa2draw's s3/e08 run; it picks by no camera). Its lists 0x5E6F20 / 0x5E6F38 hold each floor piece whole
        // (120, 118, 158, 156) or broken (121, 119, 159, 157) by [6530A8..]: the broken ones are left out.
        // shortcut: the floor breaking (0x32207C) and the small parts 2, 3 and 215 it moves (0x323B9C..0x32430C) are not
        // ported; upgrade with an engine port of 0x321F00
        let list = (5..=21).chain(23..=61).chain(78..=103).chain(107..=113).chain([116, 118, 120]).chain(122..=138);
        let list = list.chain([142, 143, 153, 156, 158]).chain(160..=174).chain(176..=196).chain([198, 200]);
        return Some(list.map(|chunk| StageRecord { wall: 0, chunk, shown: true }).collect());
    }
    if id == 24 {
        // stage 24's draw code 0x344080 (kumite_doa2::stage::twenty_four): the list 0x5EF390, the walls 0x5EF530, 65, 69,
        // the parts seen from three sides 0x5EF620..0x5EF738, the lamps 15..17, 53, the pillars 27, 31, 35, the doors 66,
        // 70 (not its debug floor 0 nor the black-lit 2..4 copies the converter's own guess kept).
        // shortcut: the glare 62 and the sparks 98..103 are left out (not ported)
        let list = [18, 19, 20, 21, 22, 23, 28, 32, 36, 40, 52, 75, 24, 72, 76, 61, 77, 73, 26, 55];
        let walls = [71, 67, 68, 63, 64, 41, 51, 79, 78, 80, 54, 56, 57, 58, 39, 14, 1, 59, 60, 74];
        let rest = (2..=13).chain(42..=50).chain([65, 69, 15, 16, 17, 53, 27, 31, 35, 66, 70]);
        return Some(list.into_iter().chain(walls).chain(rest).map(|chunk| StageRecord { wall: 0, chunk, shown: true }).collect());
    }
    if id == 40 {
        // stage 40's draw code 0x363248 in a VERSUS fight (variant 0): the chunks it draws, all where the stage has them
        // (ee: frames 1397..1900 of doa2draw's s3/e40 run; not the other variant's 100, 102, 104, 106, 125, 133, 163, ..).
        // 18..20, 22 and 23 are the clouds 0x366938 turns about the stage (ok_doa2_pak_builder's stage::forty).
        // shortcut: its choices by the camera and the variant [64E313] are not ported; upgrade with an engine port of 0x363248
        let mut list = vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 22, 23, 24, 25, 26, 27, 28, 29, 32, 33, 34, 36, 37];
        list.extend((40..=48).chain([51, 52, 53, 55, 56]).chain(59..=67).chain([69, 70, 71, 72]).chain(74..=99).chain([101, 103, 105]));
        list.extend((107..=124).chain([127, 128, 129, 130, 131, 132, 135]).chain(137..=150).chain(152..=159).chain([161, 162, 166]).chain(167..=185));
        return Some(list.into_iter().map(|chunk| StageRecord { wall: 0, chunk, shown: true }).collect());
    }
    if id == 36 {
        // stage 36's draw code 0x3555F8 in a fight: the chunks its code names (the board's frame, the floor, the cage,
        // its sides and doors, the towers and lamps)
        let list = [0, 4, 5, 6, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 75, 76, 77, 79, 80, 81, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92];
        return Some(list.into_iter().map(|chunk| StageRecord { wall: 0, chunk, shown: true }).collect());
    }
    let lists: &[(u32, u32)] = match id {
        12 => &[(0x5E8390, 29), (0x5E8670, 38), (0x5E8848, 9), (0x5E88B8, 2)],
        _ => return None,
    };
    let record = |r: u32| StageRecord { wall: m.rd32(r), chunk: m.rd16(r + 8), shown: m.rd8(r + 0xB) != 0 };
    Some(lists.iter().flat_map(|&(at, n)| (0..n).map(move |k| at + 0xC * k)).map(record).collect())
}

/// The chunks around their own origin that stage `id`'s draw code places and ok_doa2_pak_builder draws so (stage::placed),
/// of the stages without a list in `stage_lists`: stage 21's fences and lamps (0x33EBA0..0x33ED10), stage 34's 161 (in
/// place, in its middle), stage 41's banners, lanterns and flares (0x3692A0, 0x36803C, 0x36969C).
fn placed_chunks(id: u32) -> &'static [usize] {
    match id {
        21 => &[104, 105, 106, 107],
        34 => &[161],
        41 => &[54, 55, 56, 57, 115, 122, 126],
        _ => &[],
    }
}

/// Stage `id`'s texture flip-books, read where its draw code reads them: (chunks, list). 0x30A380 moves each of a chunk's
/// batches whose texture (its +0x20 word: the .tgs's upload number) is in the list on to the list's next (the last to
/// the first): stage 20's 0x33B818 (chunks 0x5EDB98, list 0x5ED2D8) and 0x33DBEC (0x5EDDC0, 0x5ED1C8), 24's 0x344ED8
/// (chunk 24, 0x5EF800), 18's 0x333C58 (0x5E9AD8, 0x5E9BC8), 0x333CD4 (0x5E9AC0, 0x5E9BF0), 0x333D94 (0x5E9A20, 0x5E9C10).
pub fn flip_books(exe: &[u8], id: u32) -> Vec<(Vec<usize>, Vec<u32>)> {
    let m = ee::mem::Mem::new(exe);
    let rd = |at: u32, n: u32| (0..n).map(|k| m.rd32(at + 4 * k)).collect::<Vec<u32>>();
    let books: &[((u32, u32), (u32, u32))] = match id {
        20 => &[((0x5EDB98, 12), (0x5ED2D8, 16)), ((0x5EDDC0, 3), (0x5ED1C8, 67))],
        24 => return vec![(vec![24], rd(0x5EF800, 19))],
        18 => &[((0x5E9AD8, 5), (0x5E9BC8, 10)), ((0x5E9AC0, 5), (0x5E9BF0, 8)), ((0x5E9A20, 4), (0x5E9C10, 16))],
        _ => &[],
    };
    books.iter().map(|&((c, nc), (l, nl))| (rd(c, nc).into_iter().map(|k| k as usize).collect(), rd(l, nl))).collect()
}

/// A file under `dat/stage/`, by path components (Windows paths use `\`).
fn in_stage_dir(p: &Path) -> bool {
    p.ancestors().any(|a| a.ends_with("dat/stage"))
}

pub fn stages(ctx: &Ctx) -> Result<()> {
    stages_from(ctx, &crate::storage::Storage::Gallery)
}

pub(crate) fn stages_from(ctx: &Ctx, store: &crate::storage::Storage<'_>) -> Result<()> {
    let exe = crate::character::RELEASES.iter().map(|r|ctx.src.parent().unwrap_or(&ctx.src).join("raw").join(r.0)).find(|p| store.exists(p)).and_then(|p| store.read(p).ok());
    let names = exe.as_deref().map(stage_names).unwrap_or_default();
    let dirs: Vec<PathBuf> = match store {
        crate::storage::Storage::Gallery => ctx.files_with_ext("psp"),
        crate::storage::Storage::Pack{members,..} => members.keys().filter(|p|p.extension().is_some_and(|e|e.eq_ignore_ascii_case("psp"))).cloned().collect(),
    }.into_iter().filter(|p| in_stage_dir(p)).collect();
    #[cfg(target_arch="wasm32")]
    let entries = dirs.iter();
    #[cfg(not(target_arch="wasm32"))]
    let entries = dirs.par_iter();
    entries.for_each(|p| {
        let r: Result<()> = (|| {
            let psp = crate::psp::parse(&store.read(p)?)?;
            let name = Ctx::stem(p);
            let pngs = texture_pngs_from(store,&p.with_extension("tgs"));
            // Object-space props (billboards, flip-book frames, debris) are placed by game code: keep them out.
            // Preferred: the game's own normal-state draw list (work/stage_placements/stageNN.json,
            // produced by tools/gen_stage_placements.py from the stage code): drawn chunks only, each
            // instance with its transform. Fallback: leave out chunks modelled around the origin.
            let placements = ctx.src.parent().map(|r| r.join("stage_placements").join(format!("{name}.json")));
            let placed: Option<Vec<crate::psp::Chunk>> = placements.as_ref().and_then(|f| store.read(f).ok()).and_then(|b| {
                let v: serde_json::Value = serde_json::from_slice(&b).ok()?;
                let mut out = vec![];
                for inst in v["instances"].as_array()? {
                    let k = inst["chunk"].as_u64()? as usize;
                    let m: Vec<[f32; 3]> = inst["m"].as_array()?.iter().map(|r| {
                        let r = r.as_array().unwrap();
                        [0, 1, 2].map(|j| r[j].as_f64().unwrap_or(0.0) as f32)
                    }).collect();
                    if m.len() != 4 {
                        return None;
                    }
                    // row vectors: p_world = p * M (rows 0..2 linear, row 3 translation)
                    let xf = |p: [f32; 3], t: bool| -> [f32; 3] {
                        std::array::from_fn(|j| p[0] * m[0][j] + p[1] * m[1][j] + p[2] * m[2][j] + if t { m[3][j] } else { 0.0 })
                    };
                    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
                    for c in psp.chunks.iter().filter(|c| c.index == k) {
                        let mut c = c.clone();
                        for v in &mut c.verts {
                            v.pos = xf(v.pos, true);
                            v.nrm = xf(v.nrm, false);
                        }
                        if det < 0.0 {
                            for t in &mut c.tris {
                                t.swap(0, 1); // mirrored instance: keep faces consistent with normals
                            }
                        }
                        out.push(c);
                    }
                }
                Some(out)
            });
            let is_local = |c: &crate::psp::Chunk| (c.sphere[0] * c.sphere[0] + c.sphere[2] * c.sphere[2]).sqrt() < 2.0 && c.sphere[3] < 10.0;
            let id = name.strip_prefix("stage").and_then(|n| n.parse().ok());
            let own = id.map_or(&[][..], placed_chunks);
            let fallback: Vec<&crate::psp::Chunk> = psp.chunks.iter().filter(|c| !is_local(c) || own.contains(&c.index)).collect();
            // the chunks the stage's draw code draws (walls too: shown by the eye in the engine)
            let listed: Option<std::collections::BTreeSet<usize>> = exe.as_deref().zip(name.strip_prefix("stage").and_then(|n| n.parse().ok())).and_then(|(e, id)| stage_lists(e, id)).map(|l| l.iter().filter(|r| r.shown || r.wall != 0).map(|r| usize::from(r.chunk)).collect());
            let (world, source): (Vec<&crate::psp::Chunk>, &str) = match (&listed, &placed) {
                (Some(l), _) => (psp.chunks.iter().filter(|c| l.contains(&c.index)).collect(), "the stage's draw lists"),
                (None, Some(p)) => (p.iter().collect(), "game draw list"),
                (None, None) => (fallback, "heuristic (run tools/gen_stage_placements.py)"),
            };
            let drawn: std::collections::BTreeSet<usize> = world.iter().map(|c| c.index).collect();
            let all: std::collections::BTreeSet<usize> = psp.chunks.iter().map(|c| c.index).collect();
            let local = all.len() - drawn.len();
            // the flip-books' lists by chunk, as image ordinals (an upload's: the image uploads before it, `Tgs::images`)
            let images: Vec<bool> = store.read(p.with_extension("tgs")).ok().and_then(|d| crate::tex::parse(&d).ok()).map(|t| t.chunks.iter().map(|c| c.misc & 3 == 0).collect()).unwrap_or_default();
            let ordinal = |u: u32| images.get(u as usize).filter(|&&i| i).map(|_| images[..u as usize].iter().filter(|&&i| i).count() as u32);
            let books = exe.as_deref().zip(name.strip_prefix("stage").and_then(|n| n.parse().ok())).map(|(e, id)| flip_books(e, id)).unwrap_or_default();
            let flips: std::collections::BTreeMap<usize, Vec<u32>> =
                books.into_iter().filter_map(|(chunks, list)| Some((chunks, list.into_iter().map(ordinal).collect::<Option<Vec<u32>>>()?))).flat_map(|(chunks, l)| chunks.into_iter().map(move |c| (c, l.clone()))).collect();
            let (glb, tris) = psp_to_glb(&name, &world, &pngs, &flips);
            let dir = ctx.out.join("models/stage");
            let out = dir.join(format!("{name}.glb"));
            store.write(&out, glb)?;
            let thumb = ctx.out.join(format!("images/stage/{name}/{name}"));
            let thumb = matches!(store,crate::storage::Storage::Gallery).then(||std::fs::read_dir(&thumb).ok()).flatten().and_then(|rd| {
                let mut v: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
                v.sort_by_key(|p| std::cmp::Reverse(std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)));
                v.first().map(|p| ctx.rel(p))
            });
            ctx.add(Asset {
                kind: "stage".into(),
                group: "Stages".into(),
                name: name.clone(),
                files: vec![ctx.rel(&out)],
                meta: serde_json::json!({"triangles": tris, "parts": world.len(), "thumb": thumb,
                    "title": name.strip_prefix("stage").and_then(|n| n.parse::<usize>().ok()).and_then(|n| names.get(n)).cloned().unwrap_or_default(),
                    "note": format!("{} of {} chunks drawn ({source}); {local} not drawn in the normal state", drawn.len(), all.len())}),
            });
            Ok(())
        })();
        if let Err(e) = r {
            ctx.err(format!("{}: {e}", p.display()));
        }
    });
    Ok(())
}

pub fn models(ctx: &Ctx) -> Result<()> {
    models_from(ctx, &crate::storage::Storage::Gallery)
}

pub(crate) fn models_from(ctx: &Ctx, store: &crate::storage::Storage<'_>) -> Result<()> {
    use crate::character::{self as chr, Frame, NBONES};
    use crate::gltf;
    let raw = ctx.src.parent().unwrap_or(&ctx.src).join("raw");
    let release = *chr::RELEASES.iter().find(|r|store.exists(&raw.join(r.0))).context("missing game executable")?;
    let exe = chr::Exe::from_bytes(release, store.read(raw.join(release.0))?)?;
    let char_root = ctx.src.join("dat/char");
    let mut dirs = store.children(&char_root,true)?;
    dirs.sort();
    // first costume of each character gets the baked moveset
    let mut first: std::collections::HashSet<PathBuf> = Default::default();
    let mut seen = std::collections::HashSet::new();
    for d in &dirs {
        let id = d.file_name().unwrap().to_string_lossy().to_string();
        if chr::char_index(&id[..3]).is_some() && seen.insert(id[..3].to_string()) && store.exists(&d.join(format!("{id}.psp"))) {
            first.insert(d.clone());
        }
    }
    #[cfg(target_arch="wasm32")]
    let entries = dirs.iter();
    #[cfg(not(target_arch="wasm32"))]
    let entries = dirs.par_iter();
    entries.for_each(|cdir| {
        let r: Result<()> = (|| {
            let id = cdir.file_name().unwrap().to_string_lossy().to_string();
            if chr::char_index(&id[..3.min(id.len())]).is_none() || !store.exists(&cdir.join(format!("{id}.psp"))) {
                return Ok(());
            }
            let model = chr::assemble_from(store,&exe, cdir)?;
            let pngs = texture_pngs_from(store,&cdir.join(format!("{id}.tgs")));
            let mut g = gltf::Gltf::default();
            // skeleton nodes
            let present: Vec<usize> = (0..NBONES).filter(|&b| model.frames[b].is_some()).collect();
            let mut node_of: std::collections::HashMap<usize, usize> = present.iter().enumerate().map(|(i, &b)| (b, i)).collect();
            let local = |frames: &[Option<Frame>; NBONES], b: usize| -> Frame {
                let w = frames[b].unwrap();
                match chr::PARENT[b].and_then(|p| frames[p]) {
                    Some(p) => p.inv().then(&w),
                    None => w,
                }
            };
            for &b in &present {
                let l = local(&model.frames, b);
                let q = l.quat();
                g.add_node(serde_json::json!({"name": chr::BONE_NAMES[b], "translation": l.o.map(|x| x as f32), "rotation": q.map(|x| x as f32)}));
            }
            for &b in &present {
                let kids: Vec<usize> = present.iter().filter(|&&c| chr::PARENT[c] == Some(b) && model.frames[b].is_some()).map(|c| node_of[c]).collect();
                if !kids.is_empty() {
                    g.nodes[node_of[&b]]["children"] = serde_json::json!(kids);
                }
            }
            // the chains' node joints (kumite_doa2::chains moves them), children of their bones
            for (j, (b, f)) in model.chain_frames.iter().enumerate() {
                let l = model.frames[*b].map(|w| w.inv().then(f)).unwrap_or(*f);
                let n = g.add_node(serde_json::json!({"name": format!("chain_{j}"), "translation": l.o.map(|x| x as f32), "rotation": l.quat().map(|x| x as f32)}));
                node_of.insert(NBONES + j, n);
                if let Some(&bn) = node_of.get(b) {
                    let mut kids = g.nodes[bn]["children"].as_array().cloned().unwrap_or_default();
                    kids.push(serde_json::json!(n));
                    g.nodes[bn]["children"] = serde_json::json!(kids);
                }
            }
            let root_node = node_of[&2];
            // geometry: one primitive per (texture, blend, VU1 lighting: extras "doa2_light" = psp::Chunk::light and variant),
            // skinned rigidly to the part's bone
            use std::collections::BTreeMap;
            let mut prims: BTreeMap<(Option<u32>, bool, bool, [u32; 11]), gltf::Prim> = BTreeMap::new();
                        // each glb vertex's .psp offset (the part buffers' places), by primitive
            let mut srcs: BTreeMap<(Option<u32>, bool, bool, [u32; 11]), Vec<u32>> = BTreeMap::new();
            let mut tris = 0;
            let mut seen = std::collections::HashMap::new();
            for part in &model.parts {
                let c = &part.chunk;
                let tex = c.tex.filter(|&t| pngs.get(t as usize).map(|p| p.is_some()).unwrap_or(false));
                let blend = c.blend;
                // (then the variant: the highlight's power, character.md 12; last the VU1 program the batch's Q+0x24
                // picks: 0x2A8840's MSCAL, psp::Chunk::mode)
                let light: [f32; 11] = std::array::from_fn(|i| c.light.get(i).copied().unwrap_or(if i == 9 { c.variant } else { c.mode as f32 }));
                let p = prims.entry((tex, blend, c.cull, light.map(f32::to_bits))).or_insert_with(|| gltf::Prim { pos: vec![], nrm: vec![], uv: vec![], idx: vec![], material: None, col: None, joints: Some(vec![]), weights: Some(vec![]), extras: Some(serde_json::json!({"doa2_light": light})) });
                let base = p.pos.len() as u32;
                let j = node_of.get(&part.bone).copied().unwrap_or(root_node) as u16;
                srcs.entry((tex, blend, c.cull, light.map(f32::to_bits))).or_default().extend(c.verts.iter().map(|v| v.src));
                for v in &c.verts {
                    let w = part.frame.apply(v.pos.map(|x| x as f64));
                    let n = part.frame.rot(v.nrm.map(|x| x as f64));
                    // a vertex a chain moves: at its node, all on that node's joint
                    if let Some((jn, f)) = part.deform.get(&v.src).and_then(|&(jj, at)| Some((node_of.get(&jj)?, model.chain_frames.get(jj - NBONES)?.1.apply(at)))) {
                        p.pos.push(f.map(|x| x as f32));
                        p.nrm.push(n.map(|x| x as f32));
                        p.uv.push(v.uv);
                        p.joints.as_mut().unwrap().push([*jn as u16, 0, 0, 0]);
                        p.weights.as_mut().unwrap().push([1.0, 0.0, 0.0, 0.0]);
                        continue;
                    }
                    p.pos.push(w.map(|x| x as f32));
                    p.nrm.push(n.map(|x| x as f32));
                    p.uv.push(v.uv);
                    match part.skin.get(&v.src).and_then(|&(b2, w2)| node_of.get(&b2).map(|&n| (n as u16, w2))) {
                        Some((j2, w2)) if w2 > 0.0 => {
                            p.joints.as_mut().unwrap().push([j, j2, 0, 0]);
                            p.weights.as_mut().unwrap().push([1.0 - w2, w2, 0.0, 0.0]);
                        }
                        _ => {
                            p.joints.as_mut().unwrap().push([j, 0, 0, 0]);
                            p.weights.as_mut().unwrap().push([1.0, 0.0, 0.0, 0.0]);
                        }
                    }
                }
                emit_tris(p, base, &c.tris, &mut seen, 0.0005);
                tris += c.tris.len();
            }
            let mut tex_ids: BTreeMap<u32, (usize, bool)> = BTreeMap::new();
            let mut list = vec![];
            // the glb's vertices by .psp offset (their index over the drawn primitives, as the mesh's vertices)
            let mut at_src: std::collections::HashMap<u32, Vec<usize>> = Default::default();
            let mut n = 0;
            for (key, p) in &prims {
                if p.idx.is_empty() {
                    continue;
                }
                for (i, &src) in srcs.get(key).into_iter().flatten().enumerate() {
                    at_src.entry(src).or_default().push(n + i);
                }
                n += p.pos.len();
            }
            for ((tex, blend, cull, _), mut p) in prims {
                let ti = tex.map(|t| *tex_ids.entry(t).or_insert_with(|| {
                    let png = pngs[t as usize].as_ref().unwrap();
                    (g.add_png(png), has_transparency(png))
                }));
                let mode = if blend { "BLEND" } else if ti.map(|x| x.1).unwrap_or(false) { "MASK" } else { "OPAQUE" };
                let m = g.add_material_mode(&format!("{}", tex.map(|t| format!("tex{t:03}")).unwrap_or("untextured".into())), ti.map(|x| x.0), mode);
                g.materials[m]["doubleSided"] = serde_json::json!(!cull);
                p.material = Some(m);
                list.push(p);
            }
            // the face's, the chest's and the hands' morphs (positions; 7 and 8: the hands' normals), by the glb's vertices
            let face = match store.read(cdir.join(format!("{id}.apv"))) {
                Ok(apv) => {
                    let costume = model.costume.unwrap_or(0);
                    let ch = chr::char_index(&id[..3]);
                    let slots = |k| ch.and_then(|ch| exe.face_slots(ch, costume, k));
                    let poses = |k| ch.and_then(|ch| exe.hand_poses(ch, costume, k));
                    // (channel, the apv's block, its part's buffer offset and bind frame, its extras)
                    let blocks = [(0u8, 1usize, 1usize), (2, 3, 1), (3, 4, 0), (5, 6, 5), (6, 7, 11), (7, 8, 5), (8, 9, 11)].map(|(c, k, part)| {
                        let extra = match c {
                            0 | 2 => slots(usize::from(c)).map(|s| serde_json::json!({"slots": s})),
                            3 => Some(serde_json::json!({})),
                            _ => poses(usize::from(c % 2 == 0)).map(|(p, n)| serde_json::json!({"poses": p, "count": n})),
                        };
                        let at = model.part_chunks.get(part).and_then(|&(chunk, off)| Some((off, model.parts.iter().find(|q| q.chunk.index == chunk)?.frame)));
                        (c, k, at, extra)
                    });
                    let chest = ch.map(|ch| exe.chest_spring(ch, costume)).unwrap_or_default();
                    face_morphs(&apv, &blocks, &at_src).map(|mut f| {
                        f["chest"] = serde_json::json!(chest);
                        f
                    })
                }
                _ => None,
            };
            let mesh = g.add_mesh(&id, list);
            let mut ibm: Vec<[f32; 16]> = present.iter().map(|&b| model.frames[b].unwrap().inv().mat4_colmajor()).collect();
            ibm.extend(model.chain_frames.iter().map(|(_, f)| f.inv().mat4_colmajor()));
            let skin = g.add_skin((0..present.len() + model.chain_frames.len()).collect(), &ibm, root_node);
            let mesh_node = g.add_node(serde_json::json!({"name": format!("{id}_mesh"), "mesh": mesh, "skin": skin}));
            g.add_root(root_node);
            g.add_root(mesh_node);

            // animations
            let mut n_anim = 0;
            let mut reach_clamped = [(0usize, 0usize); 2]; // [legs, arms]
            if first.contains(cdir) {
                for stem in chr::motion_files(&id[..3]) {
                    let Ok(md) = store.read(ctx.src.join(format!("bin/{stem}.mot"))) else { continue };
                    let table = crate::motion::table(&md, stem.starts_with("t_"));
                    let wings = model.frames[17].is_some();
                    let mut used = std::collections::HashSet::new();
                    for (slot, off) in &table {
                        if !used.insert(*off) {
                            continue; // empty slots alias slot 0
                        }
                        let Ok(m) = crate::motion::Motion::parse(&md, *off) else { continue };
                        if m.frames < 2 {
                            continue;
                        }
                        let step = 2; // 60 fps -> 30 fps
                        let fr: Vec<usize> = (0..m.frames).step_by(step).collect();
                        let times: Vec<f32> = fr.iter().map(|&f| f as f32 / 60.0).collect();
                        let mut rot: Vec<Vec<Vec<f32>>> = vec![vec![]; present.len()];
                        let mut root_t: Vec<Vec<f32>> = vec![];
                        for &f in &fr {
                            let s = m.sample(&md, f);
                            let pose = chr::pose(&model.offsets, &s, wings);
                            // reach statistic: motion limbs 0/1 arms, 2/3 legs
                            for (li, &c) in pose.clamped.iter().enumerate() {
                                let rc = &mut reach_clamped[if li < 2 { 1 } else { 0 }];
                                rc.1 += 1;
                                rc.0 += c as usize;
                            }
                            for (i, &b) in present.iter().enumerate() {
                                let l = local(&pose.world, b);
                                let mut q = l.quat();
                                if let Some(prev) = rot[i].last() {
                                    if prev[0] as f64 * q[0] + prev[1] as f64 * q[1] + prev[2] as f64 * q[2] + prev[3] as f64 * q[3] < 0.0 {
                                        q = q.map(|x| -x);
                                    }
                                }
                                rot[i].push(q.map(|x| x as f32).to_vec());
                                if b == 2 {
                                    root_t.push(l.o.map(|x| x as f32).to_vec());
                                }
                            }
                        }
                        let mut chans: Vec<(usize, &str, Vec<Vec<f32>>)> = vec![(root_node, "translation", root_t)];
                        for (i, r) in rot.into_iter().enumerate() {
                            chans.push((i, "rotation", r));
                        }
                        let label = if stem.starts_with("m_") { format!("{stem} #{slot:03}") } else { format!("move {slot:03}") };
                        g.add_animation(&label, &times, chans);
                        n_anim += 1;
                    }
                }
            }
            let dir = ctx.out.join("models/char");
            let out = dir.join(format!("{id}.glb"));
            store.write(&out, g.to_glb())?;
            // the chains kumite_doa2 moves: each with the glb node of its first node joint (the nodes' follow)
            let chains: Vec<serde_json::Value> = model.chains.iter().filter_map(|(j, c)| {
                let mut c = c.clone();
                c["joint"] = serde_json::json!(node_of.get(&(NBONES + j))?);
                Some(c)
            }).collect();
            store.write(dir.join(format!("{id}.chains.json")), serde_json::to_vec(&chains)?)?;
            if let Some(face) = face {
                store.write(dir.join(format!("{id}.face.json")), serde_json::to_vec(&face)?)?;
            }
            // the cloths kumite_doa2 moves: each point's vertices as the glb's (their .psp places)
            let cloths: Vec<serde_json::Value> = model
                .cloths
                .iter()
                .map(|c| {
                    let mut j = c.json.clone();
                    let at = |o: &u32| at_src.get(o).cloned().unwrap_or_default();
                    j["verts"] = serde_json::json!(c.verts.iter().map(|row| row.iter().map(|v| v.iter().flat_map(at).collect::<Vec<_>>()).collect::<Vec<_>>()).collect::<Vec<_>>());
                    // 0x22CA50's lists: per vertex its glb vertices
                    let [clear, tris, copy] = c.normals.each_ref().map(|l| l.iter().map(|v| v.iter().map(at).collect::<Vec<_>>()).collect::<Vec<_>>());
                    j["normals"] = serde_json::json!({"clear": clear, "tris": tris, "copy": copy});
                    j
                })
                .collect();
            store.write(dir.join(format!("{id}.cloth.json")), serde_json::to_vec(&cloths)?)?;
            // the shadow chunks kumite_doa2::shadow places (0x23E3F8): per place the vertices (x, y, z) and triangles
            let shadows: Vec<serde_json::Value> = model.shadows.iter().map(|s| match s {
                Some((v, t)) => serde_json::json!({"pos": v.iter().flatten().collect::<Vec<_>>(), "tris": t.iter().flatten().collect::<Vec<_>>()}),
                None => serde_json::Value::Null,
            }).collect();
            store.write(dir.join(format!("{id}.shadow.json")), serde_json::to_vec(&shadows)?)?;
            let thumb = ctx.out.join(format!("images/char/{id}/{id}/{id}_000.png"));
            let mut meta = serde_json::json!({"triangles": tris, "parts": model.parts.len(), "bones": present.len(),
                "height": (model.height * 100.0).round() / 100.0, "omitted_batches": model.skipped, "animations": n_anim});
            if store.exists(&thumb) {
                meta["thumb"] = serde_json::json!(ctx.rel(&thumb));
            }
            if n_anim > 0 {
                let pct = |r: (usize, usize)| 100.0 * r.0 as f64 / r.1.max(1) as f64;
                meta["note"] = serde_json::json!(format!("animation: IK reconstruction (approximate); targets out of reach: legs {:.1}%, arms {:.1}%",
                    pct(reach_clamped[0]), pct(reach_clamped[1])));
            }
            ctx.add(Asset { kind: "model".into(), group: format!("Characters/{}", &id[..3]), name: id, files: vec![ctx.rel(&out)], meta });
            Ok(())
        })();
        if let Err(e) = r {
            ctx.err(format!("{}: {e}", cdir.display()));
        }
    });
    Ok(())
}

/// A costume's morphs (the .apv's blocks: per channel the base and the targets as i16, each vertex's places in the
/// glb: its part buffer's qwords by the block's lists, 0x2365B4) with its part's bind frame (x, y, z axes, origin) and
/// extras (the face's slots, the hands' poses).
#[allow(clippy::type_complexity)]
fn face_morphs(apv: &[u8], blocks: &[(u8, usize, Option<(u32, crate::character::Frame)>, Option<serde_json::Value>)], at_src: &std::collections::HashMap<u32, Vec<usize>>) -> Option<serde_json::Value> {
    let u32_at = |o: usize| Some(u32::from_le_bytes(apv.get(o..o + 4)?.try_into().ok()?) as usize);
    let u16_at = |o: usize| Some(u16::from_le_bytes(apv.get(o..o + 2)?.try_into().ok()?) as usize);
    let i16s = |o: usize, n: usize| -> Option<Vec<i16>> { (0..3 * n).map(|k| Some(i16::from_le_bytes(apv.get(o + 2 * k..o + 2 * k + 2)?.try_into().ok()?))).collect() };
    let mut channels = Vec::new();
    for (channel, k, part, extra) in blocks {
        let (Some((off, frame)), Some(extra), Some(b)) = (part, extra, u32_at(4 * k).filter(|&b| b as i32 >= 0 && b != 0)) else { continue };
        let (n, verts, lists, at) = (u32_at(b)?, u32_at(b + 4)?, b + u32_at(b + 8)?, u32_at(b + 0xC)?);
        if n > 64 || verts > 4096 {
            continue;
        }
        // per 128 vertices a list (its offset first): per vertex a count and its buffer's qwords
        let places = (0..verts.div_ceil(128))
            .map(|batch| {
                let mut q = lists + u16_at(lists + 2 * batch)?;
                (batch * 128..verts.min(batch * 128 + 128))
                    .map(|_| {
                        let c = u16_at(q)?;
                        let d: Vec<usize> = (0..c).map(|i| u16_at(q + 2 + 2 * i)).collect::<Option<_>>()?;
                        q += 2 + 2 * c;
                        // (the normals' lists, 7 and 8, are of the normals' qwords, after the positions')
                        let qw = |d: usize| (off + 16 * d as u32).checked_sub(if *channel >= 7 { 16 } else { 0 });
                        Some(d.iter().flat_map(|&d| qw(d).and_then(|q| at_src.get(&q)).into_iter().flatten().copied()).collect::<Vec<usize>>())
                    })
                    .collect::<Option<Vec<_>>>()
            })
            .collect::<Option<Vec<_>>>();
        let (Some(places), Some(base)) = (places, i16s(b + at, verts)) else { continue };
        let Some(targets) = (0..n).map(|t| i16s(b + u32_at(b + 0x10 + 4 * t)?, verts)).collect::<Option<Vec<_>>>() else { continue };
        let f = [frame.x, frame.y, frame.z, frame.o].concat();
        let mut c = serde_json::json!({"channel": channel, "frame": f, "base": base, "targets": targets, "places": places.concat()});
        if let (Some(c), Some(e)) = (c.as_object_mut(), extra.as_object()) {
            c.extend(e.clone());
        }
        channels.push(c);
    }
    (!channels.is_empty()).then(|| serde_json::json!({"channels": channels}))
}

/// Every chunk of a psp as its own mesh node "c<k>" (chunk record index k, in the chunk's own
/// coordinates). The Gameplay tab instances these with the matrices the running game draws them with.
pub fn psp_chunks_glb(psp: &crate::psp::Psp, pngs: &[Option<Vec<u8>>]) -> Vec<u8> {
    use crate::gltf;
    use std::collections::BTreeMap;
    let mut g = gltf::Gltf::default();
    let mut tex_ids: BTreeMap<u32, (usize, bool)> = BTreeMap::new();
    let mut mats: BTreeMap<(Option<u32>, bool, bool), usize> = BTreeMap::new();
    let mut by_index: BTreeMap<usize, Vec<&crate::psp::Chunk>> = BTreeMap::new();
    for c in &psp.chunks {
        by_index.entry(c.index).or_default().push(c);
    }
    for (k, chunks) in by_index {
        let mut prims: BTreeMap<usize, gltf::Prim> = BTreeMap::new();
        let mut seen = std::collections::HashMap::new();
        for c in chunks {
            let tex = c.tex.filter(|&t| pngs.get(t as usize).map(|p| p.is_some()).unwrap_or(false));
            let prelit = c.mode == 2;
            let key = (tex, c.blend, prelit);
            let mat = *mats.entry(key).or_insert_with(|| {
                let ti = tex.map(|t| {
                    *tex_ids.entry(t).or_insert_with(|| {
                        let png = pngs[t as usize].as_ref().unwrap();
                        (g.add_png(png), has_transparency(png))
                    })
                });
                let mode = if c.blend { "BLEND" } else if ti.map(|x| x.1).unwrap_or(false) { "MASK" } else { "OPAQUE" };
                let label = match tex { Some(t) => format!("tex{t:03}"), None => "untextured".into() };
                g.add_material_mode(&label, ti.map(|x| x.0), mode)
            });
            let p = prims.entry(mat).or_insert_with(|| gltf::Prim { pos: vec![], nrm: vec![], uv: vec![], idx: vec![], material: Some(mat), col: if prelit { Some(vec![]) } else { None }, joints: None, weights: None, extras: None });
            let base = p.pos.len() as u32;
            for v in &c.verts {
                p.pos.push(v.pos);
                p.nrm.push(v.nrm);
                p.uv.push(v.uv);
                if let Some(col) = p.col.as_mut() {
                    col.push(v.col.map(|x| x.clamp(0.0, 1.0)));
                }
            }
            emit_tris(p, base, &c.tris, &mut seen, 0.002);
        }
        for p in prims.values_mut() {
            if p.col.is_some() {
                p.nrm.clear();
            }
        }
        let name = format!("c{k}");
        let mesh = g.add_mesh(&name, prims.into_values().collect());
        let node = g.add_node(serde_json::json!({"name": name, "mesh": mesh}));
        g.add_root(node);
    }
    g.to_glb()
}

/// Per-chunk GLBs of every non-character psp (stages, effects, items) for the Gameplay tab:
/// out/models/chunks/<path under dat without .psp>.glb
pub fn chunks(ctx: &Ctx) -> Result<()> {
    use rayon::prelude::*;
    let dat = ctx.src.join("dat");
    let mut list = vec![];
    for top in ["stage", "efc", "item"] {
        for e in walkdir::WalkDir::new(dat.join(top)).into_iter().flatten() {
            if e.path().extension().map(|x| x == "psp").unwrap_or(false) {
                list.push(e.path().to_path_buf());
            }
        }
    }
    let n = std::sync::atomic::AtomicUsize::new(0);
    list.par_iter().for_each(|p| {
        let r: Result<()> = (|| {
            let psp = crate::psp::parse(&std::fs::read(p)?)?;
            let pngs = texture_pngs(&p.with_extension("tgs"));
            let rel = p.strip_prefix(&dat)?.with_extension("glb");
            let dst = ctx.out.join("models/chunks").join(rel);
            std::fs::create_dir_all(dst.parent().unwrap())?;
            std::fs::write(&dst, psp_chunks_glb(&psp, &pngs))?;
            n.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        })();
        if let Err(e) = r {
            ctx.errors.lock().unwrap().push(format!("{}: {e}", p.display()));
        }
    });
    eprintln!("chunks: {} psp files", n.into_inner());
    Ok(())
}

/// Gameplay tab: the game's own executable runs in the browser (the `ee` crate built for wasm32).
/// out/game/ gets the executable, the wasm core, game.json (tools/gen_game_meta.py) and a symlink
/// `files` -> the extracted disc files the game loads at run time. Everything stays local.
pub fn game(ctx: &Ctx) -> Result<()> {
    let Some(root) = ctx.src.parent().map(|p| p.to_path_buf()) else { return Ok(()) };
    let dir = ctx.out.join("game");
    std::fs::create_dir_all(&dir)?;
    let meta = root.join("game/game.json");
    if !meta.exists() {
        ctx.err(format!("{}: not found (run tools/gen_game_meta.py first)", meta.display()));
        return Ok(());
    }
    std::fs::copy(&meta, dir.join("game.json"))?;
    std::fs::copy(root.join("raw/SLPS_250.26"), dir.join("SLPS_250.26"))?;
    let link = dir.join("files");
    if std::fs::symlink_metadata(&link).is_err() {
        #[cfg(unix)]
        std::os::unix::fs::symlink(ctx.src.canonicalize()?, &link)?;
    }
    // the wasm core, if it has been built (cargo build -p ee --release --target wasm32-unknown-unknown)
    let wasm = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/wasm32-unknown-unknown/release/ee.wasm");
    let has_wasm = wasm.exists();
    if has_wasm {
        std::fs::copy(&wasm, dir.join("ee.wasm"))?;
    } else {
        ctx.err(format!("{}: not built; the Gameplay tab can only replay recordings", wasm.display()));
    }
    let replay = dir.join("sample.jsonl").exists();
    ctx.add(Asset { kind: "game".into(), group: "Gameplay".into(), name: "game".into(), files: vec!["game/game.json".into()], meta: serde_json::json!({"wasm": has_wasm, "replay": replay}) });
    Ok(())
}

/// Game menus captured from the game's own menu code (tools/gen_menu.py -> work/menu/menu.json):
/// copied next to the gallery, which replays the sprite draw lists in the Menu tab.
pub fn menu(ctx: &Ctx) -> Result<()> {
    let Some(src) = ctx.src.parent().map(|r| r.join("menu").join("menu.json")) else { return Ok(()) };
    if !src.exists() {
        ctx.err(format!("{}: not found (run tools/gen_menu.py first)", src.display()));
        return Ok(());
    }
    let dir = ctx.out.join("menu");
    std::fs::create_dir_all(&dir)?;
    let dst = dir.join("menu.json");
    std::fs::copy(&src, &dst)?;
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&dst)?)?;
    let screens = v["screens"].as_object().map(|o| o.len()).unwrap_or(0);
    ctx.add(Asset { kind: "menu".into(), group: "Game menu".into(), name: "menu".into(), files: vec![ctx.rel(&dst)], meta: serde_json::json!({"screens": screens}) });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_files_by_components() {
        // Built from components, so it has the platform's own separator (`\` on Windows, as walkdir returns).
        let p = |parts: &[&str]| parts.iter().collect::<PathBuf>();
        assert!(in_stage_dir(&p(&["C:", "disc", "files", "dat", "stage", "stage01", "stage01.psp"])));
        assert!(!in_stage_dir(&p(&["C:", "disc", "files", "dat", "chr", "ayane", "ayane.psp"])));
        assert!(!in_stage_dir(&p(&["C:", "disc", "files", "mydat", "stage", "stage01.psp"])));
    }
}
