//! PS2 memory-card icon (.ico): animated 3D icon with a 128x128 A1B5G5R5 texture.
//!   u32 magic 0x00010000, u32 shapes, u32 tex_type, u32 unk, u32 nverts
//!   per vertex: shapes x s16[4] pos, s16[4] normal, s16[2] uv (1/4096), u8[4] colour
//!   animation block (u32 0x01, frame_len, f32 speed, play_offset, nframes, frames...)
//!   texture: tex_type & 8 => RLE (u32 size, then u16 codes) else raw 32 KB.

use anyhow::{bail, Result};

pub struct Icon {
    pub pos: Vec<[f32; 3]>,
    pub nrm: Vec<[f32; 3]>,
    pub uv: Vec<[f32; 2]>,
    pub tex: Vec<u8>, // RGBA 128x128
}

fn rd16(d: &[u8], o: usize) -> i16 {
    i16::from_le_bytes([d[o], d[o + 1]])
}
fn rd32(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}

pub fn parse(d: &[u8]) -> Result<Icon> {
    if d.len() < 20 || rd32(d, 0) != 0x0001_0000 {
        bail!("not a PS2 icon");
    }
    let shapes = rd32(d, 4) as usize;
    let tex_type = rd32(d, 8);
    let nverts = rd32(d, 16) as usize;
    let stride = shapes * 8 + 8 + 4 + 4;
    let mut o = 20;
    if shapes == 0 || o + nverts * stride > d.len() {
        bail!("bad icon header");
    }
    let (mut pos, mut nrm, mut uv) = (vec![], vec![], vec![]);
    for _ in 0..nverts {
        let p = [rd16(d, o), rd16(d, o + 2), rd16(d, o + 4)];
        pos.push([p[0] as f32 / 4096.0, -(p[1] as f32) / 4096.0, -(p[2] as f32) / 4096.0]);
        let n = o + shapes * 8;
        nrm.push([rd16(d, n) as f32 / 4096.0, -(rd16(d, n + 2) as f32) / 4096.0, -(rd16(d, n + 4) as f32) / 4096.0]);
        uv.push([rd16(d, n + 8) as f32 / 4096.0, rd16(d, n + 10) as f32 / 4096.0]);
        o += stride;
    }
    // animation block
    if o + 20 > d.len() || rd32(d, o) != 1 {
        bail!("missing animation header");
    }
    let nframes = rd32(d, o + 16) as usize;
    o += 20;
    for _ in 0..nframes {
        if o + 16 > d.len() {
            bail!("truncated animation");
        }
        let keys = rd32(d, o + 4) as usize;
        o += 16 + keys * 8;
    }
    // texture
    let mut px: Vec<u16> = Vec::with_capacity(128 * 128);
    if tex_type & 8 != 0 {
        let size = rd32(d, o) as usize;
        let mut p = o + 4;
        let end = (p + size).min(d.len());
        while p + 2 <= end && px.len() < 128 * 128 {
            let code = u16::from_le_bytes([d[p], d[p + 1]]);
            p += 2;
            if code & 0x8000 != 0 {
                for _ in 0..(0x10000 - code as u32) {
                    if p + 2 > end {
                        break;
                    }
                    px.push(u16::from_le_bytes([d[p], d[p + 1]]));
                    p += 2;
                }
            } else {
                if p + 2 > end {
                    break;
                }
                let v = u16::from_le_bytes([d[p], d[p + 1]]);
                p += 2;
                px.extend(std::iter::repeat(v).take(code as usize));
            }
        }
    } else {
        px.extend(d[o..].chunks_exact(2).take(128 * 128).map(|b| u16::from_le_bytes([b[0], b[1]])));
    }
    px.resize(128 * 128, 0);
    let mut tex = Vec::with_capacity(128 * 128 * 4);
    for v in px {
        let c = |x: u16| ((x & 31) as u32 * 255 / 31) as u8;
        tex.extend_from_slice(&[c(v), c(v >> 5), c(v >> 10), 255]);
    }
    Ok(Icon { pos, nrm, uv, tex })
}
