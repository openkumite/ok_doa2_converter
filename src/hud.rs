//! `assets/hud/`: the fight HUD's pictures as the game's sprite queue 0x260500 (SLUS_200.71) draws them: the sprite
//! definitions 0x499F10 (16 bytes an id: u0, v0, u1, v1, w, h in 1/16 texels, h of the 224-line field; +0xC the
//! texture entry, +0xE the CLUT entry) whose entries are the sheets `dat/sprite/game/sprite.tgs` (entry 25 + chunk),
//! `game/ext/usa/game_u.tgs` (1505 + chunk) and the fighters' `game/char/<name>/sprite.tgs` (103 + 10 x block +
//! chunk, block = [4F9DF0 + 4 chr] - 3, the sheet's file [4F9D88 + 4 chr]; ids 641 + 5 x block + 0..4: portrait,
//! name, three small pictures).
//!
//! ```text
//! hud/<sheet>_<image>_<clut>.png   an image chunk decoded with a CLUT chunk (the upload's rectangle only)
//! hud/index.json                   {"sprites": {id: S}, "fighters": {chr: [S x 5]}, "glows": {clut: {id: S}}},
//!                                  S = [png, u, v, du, dv, w, h]
//! ```
//! u, v, du, dv: the texels drawn (the png's); w, h: the sprite's size on the 640 x 448 frame (the field's h x 2).
//! "glows": the small font's glows (294..=331) in the CLUT entries its texts set (0x261C98: 0x2E, 0x30, 0x32).

use crate::tex::{Chunk, Tgs};
use anyhow::{Context, Result};
use serde_json::{Map, Value, json};
use std::path::Path;

const DEFS: u32 = 0x499F10;
const IDS: u32 = 0xD11;
const SHEET_FILE: u32 = 0x4F9D88;
const SHEET_SLOT: u32 = 0x4F9DF0;
/// The playable characters' ids (character::char_index).
const FIGHTERS: [u32; 14] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 13, 17, 24];

/// One sprite definition: (texture entry, CLUT entry, [u0, v0, texels across, down, w, h]) (h in frame lines; the
/// texels' last u1 / v1 included).
fn def(m: &ee::mem::Mem, id: u32) -> (i16, i16, [u32; 6]) {
    let a = DEFS + 16 * id;
    let h = |k: u32| u32::from(m.rd16(a + 2 * k)) / 16;
    let span = |k: u32| (h(k + 2) + 1).saturating_sub(h(k));
    (
        m.rd16(a + 0xC) as i16,
        m.rd16(a + 0xE) as i16,
        [h(0), h(1), span(0), span(1), h(4), u32::from(m.rd16(a + 10)) / 8],
    )
}

/// `chunk`'s picture with the palette of `clut` (None: its own format has none): the upload's rectangle.
fn decode(img: &Chunk, more: &[&Chunk], clut: Option<&Chunk>) -> Option<crate::tex::Image> {
    let mut gs = crate::gs::Gs::default();
    let (dx, dy) = ((img.pos >> 32 & 0x7ff) as u32, (img.pos >> 48 & 0x7ff) as u32);
    for c in std::iter::once(img).chain(more.iter().copied()).chain(clut) {
        // (gs::upload takes 32 bits a texel of the 8H / 4HL / 4HH uploads: given as 32-bit words, the index in the
        // alpha byte; the picture alone is decoded, so the word's other bytes do not matter)
        let n = (c.w * c.h) as usize;
        let (data, psm) = match c.dpsm {
            0x1B => (c.data.iter().take(n).flat_map(|&i| [0, 0, 0, i]).collect(), 0),
            0x24 | 0x2C => {
                let at = |i: usize| c.data.get(i / 2).map_or(0, |b| if i.is_multiple_of(2) { b & 15 } else { b >> 4 });
                ((0..n).flat_map(|i| [0, 0, 0, if c.dpsm == 0x24 { at(i) } else { at(i) << 4 }]).collect(), 0)
            }
            _ => (c.data.clone(), c.dpsm),
        };
        gs.upload(&data, c.dbp, c.dbw, psm, (c.pos >> 32 & 0x7ff) as u32, (c.pos >> 48 & 0x7ff) as u32, c.w, c.h);
    }
    // the upload's TEX0 widened over its place in the page, the CLUT at the chosen chunk
    let log2 = |n: u32| n.next_power_of_two().trailing_zeros().min(10) as u64;
    let mut t = img.tex0 & !(0xFF << 26) & !(0x3FFF << 37) & !0x3FFF & !(0x3F << 14);
    t |= u64::from(img.dbp) | u64::from(img.dbw) << 14 | log2(dx + img.w) << 26 | log2(dy + img.h) << 30;
    t |= u64::from(clut.map_or(0, |c| c.dbp)) << 37;
    let (w, _, rgba) = gs.read_tex0(t)?;
    let mut out = Vec::with_capacity((img.w * img.h * 4) as usize);
    for y in dy..dy + img.h {
        let o = ((y * w + dx) * 4) as usize;
        out.extend_from_slice(rgba.get(o..o + (img.w * 4) as usize)?);
    }
    Some(crate::tex::Image { w: img.w, h: img.h, rgba: out, tbp: img.dbp, psm: img.dpsm })
}

struct Sheet<'a> {
    name: String,
    tgs: Tgs,
    /// the sheet's first texture entry
    base: i16,
    dir: &'a Path,
    store: &'a crate::storage::Storage<'a>,
}

impl Sheet<'_> {
    /// Sprite `id`'s [png, u, v, texels across, down, w, h] (the png written once), None when its entries are not
    /// this sheet's; `moved`: u, v from the upload's place (0x2621C8 moves a fighter's uploads and their sprites' u0, v0
    /// to its player's place); `with`: another CLUT entry than the definition's.
    fn sprite(&self, m: &ee::mem::Mem, id: u32, moved: bool, with: Option<i16>) -> Result<Option<Value>> {
        let (tex, clut, [u, v, du, dv, w, h]) = def(m, id);
        let clut = with.unwrap_or(clut);
        let n = self.tgs.chunks.len() as i16;
        let (Some(k), c) =
            ((tex - self.base >= 0 && tex - self.base < n).then(|| (tex - self.base) as usize), clut - self.base)
        else {
            return Ok(None);
        };
        let Some(img) = self.tgs.chunks.get(k) else { return Ok(None) };
        let clut = if c >= 0 { self.tgs.chunks.get(c as usize) } else { None };
        let more: Vec<&Chunk> = self.tgs.chunks.iter().skip(k + 1).take_while(|c| c.misc & 3 == 1).collect();
        let png = format!("{}_{k}_{}.png", self.name, clut.map_or(-1, |_| i32::from(c)));
        let path = self.dir.join(&png);
        if !self.store.exists(&path) {
            let pic = decode(img, &more, clut).with_context(|| format!("{}: image {k} does not decode", self.name))?;
            self.store.write(&path, crate::tex::png_bytes(&pic)?)?;
        }
        let (dx, dy) = if moved { (u, v) } else { ((img.pos >> 32 & 0x7ff) as u32, (img.pos >> 48 & 0x7ff) as u32) };
        Ok(Some(json!([png, u.saturating_sub(dx), v.saturating_sub(dy), du, dv, w, h])))
    }
}

pub fn write(files: &Path, exe: &[u8], rom: &[crate::rom::RomFile], assets: &Path) -> Result<()> {
    write_from(&crate::storage::Storage::Gallery, files, exe, rom, assets)
}

pub(crate) fn write_from(
    store: &crate::storage::Storage<'_>,
    files: &Path,
    exe: &[u8],
    rom: &[crate::rom::RomFile],
    assets: &Path,
) -> Result<()> {
    let m = ee::mem::Mem::new(exe);
    let dir = assets.join("hud");
    let sheet = |name: &str, path: &str, base: i16| -> Result<Sheet> {
        let d = store.read(files.join(path)).with_context(|| path.to_string())?;
        Ok(Sheet { name: name.into(), tgs: crate::tex::parse(&d)?, base, dir: &dir, store })
    };
    let shared =
        [sheet("game", "dat/sprite/game/sprite.tgs", 25)?, sheet("usa", "dat/sprite/game/ext/usa/game_u.tgs", 1505)?];
    let mut sprites = Map::new();
    for id in 0..IDS {
        for s in &shared {
            if let Some(v) = s.sprite(&m, id, false, None)? {
                sprites.insert(id.to_string(), v);
            }
        }
    }
    let mut glows = Map::new();
    for clut in [0x2E, 0x30, 0x32] {
        let mut by = Map::new();
        for id in 294..=331 {
            for s in &shared {
                if let Some(v) = s.sprite(&m, id, false, Some(clut))? {
                    by.insert(id.to_string(), v);
                }
            }
        }
        glows.insert(clut.to_string(), by.into());
    }
    let mut fighters = Map::new();
    for chr in FIGHTERS {
        let index = (m.rd32(SHEET_FILE + 4 * chr) & 0xFFFF) as usize;
        let path = rom
            .iter()
            .find(|f| f.index == index)
            .map(|f| f.path.clone())
            .context("a fighter's HUD sheet is not in ROM_00.BIN")?;
        let block = m.rd32(SHEET_SLOT + 4 * chr).checked_sub(3).context("a fighter's HUD block")?;
        let s = sheet(&format!("chr{chr}"), &path, 103 + 10 * block as i16)?;
        let pics = (0..5).map(|k| s.sprite(&m, 641 + 5 * block + k, true, None)).collect::<Result<Option<Vec<_>>>>()?;
        fighters.insert(chr.to_string(), pics.context("a fighter's HUD sprites are not its sheet's")?.into());
    }
    store.write(
        dir.join("index.json"),
        serde_json::to_vec(&json!({"sprites": sprites, "fighters": fighters, "glows": glows}))?,
    )?;
    Ok(())
}
