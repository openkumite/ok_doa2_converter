//! ".psp" model container: VU1 geometry chunks fed through VIF packets.
//!   header u32[6] = {0x18, meshTableOff, texTableOff, nMesh, nTex, 8}
//!   mesh table u32[nMesh]; chunk k spans offs[k]+0x18 .. offs[k+1]+0x18 (last ends at meshTableOff)
//!   per-chunk header words at chunk-0xc: [2..5] bound sphere, [14] texture index (-1 none), [15] flags
//!   packets: VIF UNPACK V4-32 to addr 0 with n qwords; qw0 = {_, n, _, _}; qw4 = GIF tag (NLOOP = vertex
//!   count); from qw5, per vertex: pos(x,y,z,1) normal(x,y,z,1) uv(u,v,1,0). Triangle strips.

use anyhow::{bail, Result};

#[derive(Clone, Copy, Debug, Default)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub nrm: [f32; 3],
    pub uv: [f32; 2],
    pub col: [f32; 4],
    /// file offset of this vertex's position quadword (the .dat skinning tables refer to it)
    pub src: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Chunk {
    /// chunk record index and sub-batch index within it
    pub index: usize,
    pub sub: usize,
    pub tex: Option<u32>,
    /// Q+0x24: the VU1 program 0x2A8840 starts by MSCAL for it (0x237628 may set it from a costume's record): 0 L00A
    /// (lit with the highlight, character.md 12), 2 L28E (pre-lit vertex colours), 4 L328 (lit, no highlight, the
    /// lights' scale 1), 6 L3C8 (unlit: the colour scale qw2 as every vertex's colour)
    pub mode: u32,
    /// render flags (gs3 word of the sub-batch header)
    pub gs3: u32,
    /// alpha blending enabled (PRIM.ABE of the strip GIF tags, i.e. what the GS actually uses)
    pub blend: bool,
    /// fogged (PRIM.FGE of its strips' GIF tags: the GS mixes the fog colour in by the VU's F)
    pub fog: bool,
    /// one side only: 0x2A8900 draws Q+0x34 = 3 at once, and 1 / 2 by the lists 0x2AB020 / 0x2AB318 / 0x2AB5B0, through
    /// the EE's VU0 path 0x2AAD70 with the functions 0x2ABF80.. (table 0x633938 [4 + Q+0x24 / 2]) when Q+0x28 byte 2 is 1
    /// (mode 3: always); they give ADC to a strip's triangle whose screen cross product, signed by the strip's winding
    /// bit and its parity, is negative, as the GS of M7's dump shows. Mode 0 goes to VU1 as is (both sides).
    pub cull: bool,
    /// Q+0x34's 1 or 2 (0 else): a list's, drawn by 0x2AA4F0 (0x250008) after the fighters and their shadows
    pub list: u32,
    pub sphere: [f32; 4],
    /// the VU1 program's lighting (character.md 11; the same in every packet of a batch): the highlight's and the
    /// lights' scales (qw0 z, w), the colour scale (qw2, 128 = 1) and the highlight's colour (qw3 x, y, z)
    pub light: [f32; 9],
    /// qw3 w (an integer, as the jump L043 takes it): the program's variant (0x237750 sets 8 / 10 / 12 too): the highlight raised to 1, 1, 2, 4, 8 for 4..12 (L043)
    pub variant: f32,
    pub verts: Vec<Vertex>,
    pub tris: Vec<[u32; 3]>,
}

#[derive(Clone, Debug)]
pub struct TexEntry {
    pub w: u16,
    pub h: u16,
    pub flags: u32,
    pub addr: u32,
}

pub struct Psp {
    pub chunks: Vec<Chunk>,
    /// file offset of each chunk record
    pub offs: Vec<usize>,
    pub textures: Vec<TexEntry>,
}

fn u32le(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}
pub(crate) fn f32le(d: &[u8], o: usize) -> f32 {
    f32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}

pub fn parse(d: &[u8]) -> Result<Psp> {
    if d.len() < 0x18 || u32le(d, 0) != 0x18 {
        bail!("not a psp file");
    }
    let (mt, tt, nm, nt) = (u32le(d, 4) as usize, u32le(d, 8) as usize, u32le(d, 12) as usize, u32le(d, 16) as usize);
    if mt + nm * 4 > d.len() || tt + nt * 12 > d.len() {
        bail!("psp tables out of range");
    }
    let offs: Vec<usize> = (0..nm).map(|k| u32le(d, mt + k * 4) as usize).collect();
    let textures = (0..nt)
        .map(|i| {
            let o = tt + i * 12;
            TexEntry { w: u16::from_le_bytes([d[o], d[o + 1]]), h: u16::from_le_bytes([d[o + 2], d[o + 3]]), flags: u32le(d, o + 4), addr: u32le(d, o + 8) }
        })
        .collect();
    let mut chunks = Vec::new();
    for k in 0..nm {
        // Chunk record R: u32[4] {0,1,0,0}, f32[4] bound sphere, then sub-batches from R+0x20.
        let r = offs[k];
        let end = if k + 1 < nm { offs[k + 1] } else { mt }.min(d.len());
        if r + 0x20 > end {
            continue;
        }
        let sphere = [f32le(d, r + 0x10), f32le(d, r + 0x14), f32le(d, r + 0x18), f32le(d, r + 0x1c)];
        let mut sub = r + 0x20;
        let mut si = 0;
        while sub + 0x30 <= end {
            if d[sub..sub + 16].iter().all(|&b| b == 0) {
                break; // zero padding ends the sub list
            }
            let tex = u32le(d, sub + 0x20);
            let mode = u32le(d, sub + 0x24);
            let qwc = u32le(d, sub + 0x2c) as usize;
            let send = (sub + 0x20 + 16 * qwc).min(end);
            if qwc == 0 || send <= sub + 0x30 {
                break;
            }
            let mut c = Chunk {
                index: k,
                sub: si,
                tex: (tex != 0xffff_ffff && (tex as usize) < nt).then_some(tex),
                mode,
                gs3: u32le(d, sub + 0x0c),
                cull: match u32le(d, sub + 0x34) {
                    3 => true,
                    1 | 2 => u32le(d, sub + 0x28) >> 16 & 0xff == 1,
                    _ => false,
                },
                list: u32le(d, sub + 0x34) * u32::from(matches!(u32le(d, sub + 0x34), 1 | 2)),
                sphere,
                ..Default::default()
            };
            decode_vif(d, sub + 0x30, send, &mut c);
            if !c.tris.is_empty() {
                chunks.push(c);
            }
            sub = send;
            si += 1;
        }
    }
    Ok(Psp { chunks, textures, offs })
}

/// Run the VIF stream: UNPACK V4-32 writes qwords into a VU1 buffer at `addr`; MSCNT/MSCAL(F)
/// consumes it. Buffer: qw0 {nStrip, nQw, _, _}, qw1..3 material, then nStrip x (GIF tag, NLOOP x 3 qw).
fn decode_vif(d: &[u8], mut p: usize, end: usize, c: &mut Chunk) {
    let mut buf: Vec<[u8; 16]> = vec![[0; 16]; 1024];
    let mut srcs: Vec<u32> = vec![0; 1024];
    let mut used = 0usize;
    while p + 4 <= end {
        let v = u32le(d, p);
        p += 4;
        let cmd = (v >> 24) & 0x7f;
        match cmd {
            0x60..=0x7f => {
                let vn = (cmd >> 2) & 3;
                let vl = cmd & 3;
                let n = match (v >> 16) & 0xff { 0 => 256, x => x as usize };
                let size = ((32 >> vl) * (vn as usize + 1) * n + 31) / 32 * 4;
                if cmd & 0x6f == 0x6c {
                    let addr = (v & 0x3ff) as usize;
                    for i in 0..n {
                        let q = p + i * 16;
                        if q + 16 > end || addr + i >= buf.len() {
                            break;
                        }
                        buf[addr + i].copy_from_slice(&d[q..q + 16]);
                        srcs[addr + i] = q as u32;
                        used = used.max(addr + i + 1);
                    }
                }
                p += size;
            }
            0x14 | 0x15 | 0x17 => {
                consume(&buf[..used], &srcs[..used], c);
                used = 0;
            }
            0x20 => p += 4,
            0x30 | 0x31 => p += 16,
            0x4a => p += match (v >> 16) & 0xff { 0 => 256, x => x as usize } * 8,
            0x50 | 0x51 => p += (v & 0xffff) as usize * 16,
            _ => {}
        }
    }
}

fn consume(buf: &[[u8; 16]], srcs: &[u32], c: &mut Chunk) {
    if buf.len() < 5 {
        return;
    }
    let w = |q: usize, i: usize| u32::from_le_bytes(buf[q][i * 4..i * 4 + 4].try_into().unwrap());
    let f = |q: usize, i: usize| f32::from_le_bytes(buf[q][i * 4..i * 4 + 4].try_into().unwrap());
    let nstrip = w(0, 0) as usize;
    c.light = [f(0, 2), f(0, 3), f(2, 0), f(2, 1), f(2, 2), f(2, 3), f(3, 0), f(3, 1), f(3, 2)];
    c.variant = w(3, 3) as f32;
    let lit = c.mode != 2;
    let mut q = 4;
    for _ in 0..nstrip.min(256) {
        if q >= buf.len() {
            break;
        }
        let nloop = (w(q, 0) & 0x7fff) as usize;
        let prim = (w(q, 1) >> 15) & 0x7ff; // GIF tag PRIM field (bits 47..57)
        if prim & 0x40 != 0 {
            c.blend = true;
        }
        // shortcut: a batch fogged when any of its strips is (FGE is per strip); upgrade: split the batch by it
        c.fog |= prim & 0x20 != 0;
        // tag hi dword: low half = winding bit (1: counter-clockwise around the normals,
        // 0: stored flipped); high half = vertices actually sent (NLOOP + swap flags).
        // (0x2ABF80 starts its facing sign at +1 for a non-zero low half, -1 for zero, and turns it at every vertex sent)
        let flip = w(q, 3) & 1 == 0;
        q += 1;
        let base = c.verts.len() as u32;
        let mut swap = Vec::with_capacity(nloop);
        for _ in 0..nloop {
            if q + 3 > buf.len() {
                break;
            }
            let second = [f(q + 1, 0), f(q + 1, 1), f(q + 1, 2)];
            c.verts.push(Vertex {
                pos: [f(q, 0), f(q, 1), f(q, 2)],
                src: srcs[q],
                nrm: if lit { second } else { [0.0, 1.0, 0.0] },
                uv: [f(q + 2, 0), f(q + 2, 1)],
                col: if lit { [1.0; 4] } else { [second[0] / 128.0, second[1] / 128.0, second[2] / 128.0, f(q + 1, 3) / 128.0] },
            });
            // bit 0 of the raw pos.y is the VU1 "swap" flag (docs/formats/character.md section 11)
            swap.push(w(q, 1) & 1 != 0);
            q += 3;
        }
        // Expand to the stream the VU1 program sends to the GS: after a flagged vertex v[i] it
        // re-sends the previous *output* vertex with ADC set (enters the strip, draws nothing).
        // After back-to-back flags that previous output is the earlier ADC copy, not v[i-1].
        let mut stream: Vec<(u32, bool)> = Vec::with_capacity(swap.len() * 2);
        for (i, &sw) in swap.iter().enumerate() {
            stream.push((i as u32, true));
            if sw && stream.len() >= 2 {
                stream.push((stream[stream.len() - 2].0, false));
            }
        }
        for j in 2..stream.len() {
            let (k, draw) = stream[j];
            if !draw {
                continue;
            }
            let (a, b) = (stream[j - 2].0, stream[j - 1].0);
            if a == b || a == k || b == k {
                continue;
            }
            let odd = (j % 2 == 1) != flip;
            let mut tri = if odd { [base + b, base + a, base + k] } else { [base + a, base + b, base + k] };
            let (va, vb, vc) = (c.verts[tri[0] as usize], c.verts[tri[1] as usize], c.verts[tri[2] as usize]);
            let (pa, pb, pc) = (va.pos, vb.pos, vc.pos);
            if pa == pb || pb == pc || pa == pc {
                continue; // degenerate stitch triangle
            }
            // The decoded winding agrees with the normals ~99% of the time; enforce it so
            // viewers never flip the normals of a mis-wound face.
            if lit && !c.cull {
                let e1 = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
                let e2 = [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]];
                let f = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                let n: [f32; 3] = std::array::from_fn(|k| va.nrm[k] + vb.nrm[k] + vc.nrm[k]);
                if f[0] * n[0] + f[1] * n[1] + f[2] * n[2] < 0.0 {
                    tri.swap(0, 1);
                }
            }
            c.tris.push(tri);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dump_counts() {
        let Ok(f) = std::env::var("PSP_FILE") else { return };
        let p = super::parse(&std::fs::read(f).unwrap()).unwrap();
        let mut per: std::collections::BTreeMap<usize, (usize, usize)> = Default::default();
        for c in &p.chunks {
            let e = per.entry(c.index).or_default();
            e.0 += c.verts.len();
            e.1 += c.tris.len();
        }
        for (k, (v, t)) in per {
            println!("RC {k} {v} {t}");
        }
        for c in &p.chunks {
            for t in &c.tris {
                let mut k: Vec<[i64; 3]> = t.iter().map(|&i| c.verts[i as usize].pos.map(|x| (x as f64 * 1e5).round() as i64)).collect();
                k.sort();
                println!("RT {} {:?}", c.index, k);
            }
        }
    }
}
