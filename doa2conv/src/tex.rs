//! "tgs" texture container. Each chunk is a GS upload packet:
//!   +0x00 u64 misc, +0x08 u64 TEX0 (how the texture is sampled, incl. CLUT address)
//!   +0x20 GIF tag (A+D, 4 regs): BITBLTBUF, TRXPOS, TRXREG, TRXDIR
//!   +0x70 GIF IMAGE tag, +0x80 linear pixel data.
//! Header: "tgs\0", u32 @8 chunk count, u32 @0x18.. misc, u32 @0x28/@0x2c tile grid (cols, rows)
//! for tiled full-screen pictures, u32[count] @0x30 chunk offsets.

use anyhow::{bail, Result};
use std::path::Path;

#[derive(Clone, Debug)]
pub struct Chunk {
    pub misc: u32,
    pub tex0: u64,
    pub dbp: u32,
    pub dpsm: u32,
    pub dbw: u32,
    pub pos: u64,
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
    pub tbp: u32,
    pub psm: u32,
}

pub struct Tgs {
    pub chunks: Vec<Chunk>,
    pub grid: (u32, u32),
}

fn u32le(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}
fn u64le(d: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(d[o..o + 8].try_into().unwrap())
}

pub fn parse(d: &[u8]) -> Result<Tgs> {
    if d.len() < 0x30 || &d[0..4] != b"tgs\0" {
        bail!("not a tgs file");
    }
    let n = u32le(d, 8) as usize;
    if 0x30 + n * 4 > d.len() {
        bail!("bad chunk count");
    }
    let mut chunks = Vec::with_capacity(n);
    for k in 0..n {
        let o = u32le(d, 0x30 + k * 4) as usize;
        if o + 0x80 > d.len() {
            bail!("chunk {k} out of range");
        }
        let bitblt = u64le(d, o + 0x30);
        let trxreg = u64le(d, o + 0x50);
        let img_tag = u64le(d, o + 0x70);
        let qwc = (img_tag & 0x7fff) as usize;
        let len = (qwc * 16).min(d.len() - o - 0x80);
        chunks.push(Chunk {
            misc: u32le(d, o),
            tex0: u64le(d, o + 8),
            dbp: ((bitblt >> 32) & 0x3fff) as u32,
            dpsm: ((bitblt >> 56) & 0x3f) as u32,
            dbw: ((bitblt >> 48) & 0x3f) as u32,
            pos: u64le(d, o + 0x40),
            w: (trxreg & 0xfff) as u32,
            h: ((trxreg >> 32) & 0xfff) as u32,
            data: d[o + 0x80..o + 0x80 + len].to_vec(),
        });
    }
    Ok(Tgs { chunks, grid: (u32le(d, 0x28), u32le(d, 0x2c)) })
}

impl Chunk {
    fn trxpos(&self) -> (u32, u32) {
        ((self.pos & 0x7ff) as u32, ((self.pos >> 16) & 0x7ff) as u32)
    }
    /// Does the +8 word look like the TEX0 that samples this upload?
    fn texture(&self) -> Option<u64> {
        let t = self.tex0;
        let psm = ((t >> 20) & 0x3f) as u32;
        let (tw, th) = ((t >> 26) & 0xf, (t >> 30) & 0xf);
        let known = matches!(psm, 0x00 | 0x01 | 0x02 | 0x0a | 0x13 | 0x14 | 0x1b | 0x24 | 0x2c);
        let cpsm = ((t >> 51) & 0xf) as u32;
        let indexed = matches!(psm, 0x13 | 0x14 | 0x1b | 0x24 | 0x2c);
        (known && tw <= 10 && th <= 10 && (t & 0x3fff) as u32 == self.dbp && (!indexed || matches!(cpsm, 0 | 2 | 0xa))).then_some(t)
    }
}

impl Tgs {
    /// Replay all uploads through an emulated GS. Image chunks are those with `misc & 3 == 0`
    /// (1 = continuation of a split upload, 2 = CLUT). Each image is decoded via its TEX0 just
    /// before the next image chunk starts, so its continuation and CLUT uploads are resident.
    /// Returns one entry per image chunk, in file order (index == texture ordinal used by .psp).
    pub fn images(&self) -> Vec<Option<Image>> {
        let mut gs = crate::gs::Gs::default();
        let mut out: Vec<Option<Image>> = Vec::new();
        let mut pending: Option<u64> = None;
        let decode = |gs: &crate::gs::Gs, t: u64| -> Option<Image> {
            let (w, h, rgba) = gs.read_tex0(t)?;
            Some(Image { w, h, rgba, tbp: (t & 0x3fff) as u32, psm: ((t >> 20) & 0x3f) as u32 })
        };
        for c in &self.chunks {
            if c.misc & 3 == 0 {
                if let Some(t) = pending.take() {
                    out.push(decode(&gs, t));
                }
                pending = Some(c.tex0);
            }
            let (dx, dy) = c.trxpos();
            gs.upload(&c.data, c.dbp, c.dbw, c.dpsm, dx, dy, c.w, c.h);
        }
        if let Some(t) = pending {
            out.push(decode(&gs, t));
        }
        out
    }

    /// Stitch tiles of a gallery picture into one image (grid = cols x rows).
    pub fn stitched(&self) -> Option<Image> {
        let (cols, rows) = self.grid;
        let imgs: Vec<Image> = self.images().into_iter().flatten().collect();
        if cols == 0 || rows == 0 || imgs.len() != (cols * rows) as usize {
            return None;
        }
        let (tw, th) = (imgs[0].w, imgs[0].h);
        if imgs.iter().any(|i| i.w != tw || i.h != th) {
            return None;
        }
        let (w, h) = (tw * cols, th * rows);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for (k, im) in imgs.iter().enumerate() {
            let (cx, cy) = (k as u32 % cols, k as u32 / cols);
            for y in 0..th {
                let src = (y * tw * 4) as usize;
                let dst = (((cy * th + y) * w + cx * tw) * 4) as usize;
                rgba[dst..dst + (tw * 4) as usize].copy_from_slice(&im.rgba[src..src + (tw * 4) as usize]);
            }
        }
        Some(Image { w, h, rgba, tbp: 0, psm: 0 })
    }
}

pub fn write_png(path: &Path, img: &Image) -> Result<()> {
    let f = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut enc = png::Encoder::new(f, img.w, img.h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&img.rgba)?;
    Ok(())
}

pub fn png_bytes(img: &Image) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut buf, img.w, img.h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(&img.rgba)?;
    }
    Ok(buf)
}
