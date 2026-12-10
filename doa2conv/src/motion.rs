//! .mot motion decoder (spec: docs/formats/motion.md, reference: docs/formats/motion_ref.py).
//! Each motion = 44 tracks: root pos (3), rotation groups A/B/C (3 each), 4 limbs x
//! {effector pos (3), effector rot (3), aux angles (2)}. Keys are 20-bit fixed point / 10000.

use anyhow::{bail, Result};

pub const NUM_TRACKS: usize = 44;
const KEY_SIZE: [usize; 4] = [10, 4, 6, 8];

fn u16le(d: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([d[o], d[o + 1]])
}
fn s16le(d: &[u8], o: usize) -> i16 {
    i16::from_le_bytes([d[o], d[o + 1]])
}
fn u32le(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}

/// (slot id, pointer-table offset). Plain files: u32 table ending in 0; t_*.mot: (id, off) pairs ending in 0xffffffff.
pub fn table(d: &[u8], tag_file: bool) -> Vec<(u32, usize)> {
    let mut out = Vec::new();
    if tag_file {
        let mut o = 0;
        while o + 8 <= d.len() {
            let (id, off) = (u32le(d, o), u32le(d, o + 4));
            if id == 0xffff_ffff {
                break;
            }
            out.push((id, off as usize));
            o += 8;
        }
    } else {
        let mut i = 0;
        while i * 4 + 4 <= d.len() {
            let v = u32le(d, i * 4);
            if v == 0 {
                break;
            }
            out.push((i as u32, v as usize));
            i += 1;
        }
    }
    out
}

#[derive(Clone)]
struct Seg {
    t0: u32,
    dt: u32,
    c: [f64; 4],
}

fn key_value(d: &[u8], p: usize) -> f64 {
    let w = u16le(d, p) as i32;
    let mut v = ((w & 0xf000) << 4) | u16le(d, p + 2) as i32;
    if v & 0x80000 != 0 {
        v -= 0x100000;
    }
    v as f64 / 10000.0
}

fn parse_curve(d: &[u8], mut p: usize) -> Result<(Vec<Seg>, u32)> {
    let mut segs = Vec::new();
    let mut t = 0u32;
    for _ in 0..100_000 {
        if p + 4 > d.len() {
            bail!("curve runs past end of file");
        }
        let w = u16le(d, p);
        let (mode, dt) = ((w & 3) as usize, ((w >> 2) & 0x3ff) as u32);
        let p0 = key_value(d, p);
        if w & 0xfff == 0 {
            segs.push(Seg { t0: t, dt: 0, c: [p0, 0.0, 0.0, 0.0] });
            return Ok((segs, t));
        }
        let nxt = p + KEY_SIZE[mode];
        if nxt + 10 > d.len() {
            bail!("key runs past end of file");
        }
        let p1 = key_value(d, nxt);
        let dd = dt as f64;
        let slope = (p1 - p0) / dd;
        let c = match mode {
            1 => [p0, slope, 0.0, 0.0],
            2 => {
                let m = s16le(d, p + 4) as f64 * 2f64.powi(-15);
                [p0, slope + m * dd, -m, 0.0]
            }
            _ => {
                let (t0, t1) = if mode == 3 {
                    (s16le(d, p + 4) as f64 * 2f64.powi(-17), s16le(d, p + 6) as f64 * 2f64.powi(-17))
                } else {
                    let a = ((d[p + 6] as i8 as i32) << 16) | u16le(d, p + 4) as i32;
                    let b = ((d[p + 7] as i8 as i32) << 16) | u16le(d, p + 8) as i32;
                    (a as f64 / 1e6, b as f64 / 1e6)
                };
                let c3 = (t0 + t1 - 2.0 * slope) / (dd * dd);
                let c2 = (3.0 * slope - 2.0 * t0 - t1) / dd;
                [p0, t0, c2, c3]
            }
        };
        segs.push(Seg { t0: t, dt, c });
        t += dt;
        p = nxt;
    }
    bail!("curve too long")
}

fn eval(segs: &[Seg], t: f64) -> f64 {
    for s in segs {
        if s.dt == 0 || t < (s.t0 + s.dt) as f64 {
            let u = if s.dt == 0 { 0.0 } else { (t - s.t0 as f64).max(0.0) };
            return ((s.c[3] * u + s.c[2]) * u + s.c[1]) * u + s.c[0];
        }
    }
    segs.last().map(|s| s.c[0]).unwrap_or(0.0)
}

enum Track {
    Curve(Vec<Seg>),
    /// raw rotation group: u16 x/y/z per frame at offset, component j
    Raw(usize, usize),
}

pub struct Motion {
    tracks: Vec<Track>,
    pub frames: usize,
    data_len: usize,
}

/// Groups: (first track, width, is_rotation_group_capable_of_raw)
const GROUPS: [(usize, usize, bool); 16] = [
    (0, 3, false), (3, 3, true), (6, 3, true), (9, 3, true),
    (12, 3, false), (15, 3, true), (18, 2, false),
    (20, 3, false), (23, 3, true), (26, 2, false),
    (28, 3, false), (31, 3, true), (34, 2, false),
    (36, 3, false), (39, 3, true), (42, 2, false),
];

impl Motion {
    pub fn parse(d: &[u8], ptab: usize) -> Result<Self> {
        if ptab + NUM_TRACKS * 4 > d.len() {
            bail!("pointer table out of range");
        }
        let ptrs: Vec<usize> = (0..NUM_TRACKS).map(|k| u32le(d, ptab + k * 4) as usize).collect();
        let mut tracks: Vec<Option<Track>> = (0..NUM_TRACKS).map(|_| None).collect();
        let mut length = 0u32;
        for &(b, w, raw_ok) in &GROUPS {
            if raw_ok && ptrs[b] == ptrs[b + 1] {
                for j in 0..3 {
                    tracks[b + j] = Some(Track::Raw(ptrs[b], j));
                }
                continue;
            }
            for k in b..b + w {
                let (segs, end) = parse_curve(d, ptrs[k])?;
                length = length.max(end);
                tracks[k] = Some(Track::Curve(segs));
            }
        }
        let mut m = Motion { tracks: tracks.into_iter().map(|t| t.unwrap()).collect(), frames: length as usize + 1, data_len: d.len() };
        // raw groups define their own length: frames until the pointer table
        if m.tracks.iter().all(|t| matches!(t, Track::Raw(..))) {
            m.frames = 1;
        }
        let _ = m.data_len;
        Ok(m)
    }

    /// Sample all 44 values at frame f (rotations in radians, positions in metres).
    pub fn sample(&self, d: &[u8], f: usize) -> [f64; NUM_TRACKS] {
        let mut out = [0.0; NUM_TRACKS];
        for (k, t) in self.tracks.iter().enumerate() {
            out[k] = match t {
                Track::Curve(s) => eval(s, f as f64),
                Track::Raw(o, j) => {
                    let a = o + 6 * f + 2 * j;
                    if a + 2 <= d.len() { u16le(d, a) as f64 * std::f64::consts::TAU / 65536.0 } else { 0.0 }
                }
            };
        }
        out
    }
}


#[cfg(test)]
mod tests {
    /// Dumps samples for cross-checking against motion_ref.py (run with --nocapture).
    #[test]
    fn dump_for_crosscheck() {
        let Ok(path) = std::env::var("MOT_FILE") else { return };
        let d = std::fs::read(&path).unwrap();
        let tag = path.rsplit('/').next().unwrap().starts_with("t_");
        for (id, off) in super::table(&d, tag).iter().take(6) {
            let m = super::Motion::parse(&d, *off).unwrap();
            let s = m.sample(&d, m.frames / 2);
            println!("XCHK {id} {} {:.6} {:.6} {:.6} {:.6}", m.frames, s[0], s[4], s[13], s[40]);
        }
    }
}
