//! Character assembly (spec: docs/formats/character.md, reference: docs/formats/character_ref.py).
//! Skeleton offsets and per-costume chunk->bone lists live in the game executable; joint and
//! physics chunks are described by <id>.dat. Bind pose = zero-rotation T-pose, Y up, facing +Z.

use crate::psp;
use anyhow::{bail, Context, Result};
use std::collections::HashMap;

pub const NBONES: usize = 23;
pub const BONE_NAMES: [&str; NBONES] = [
    "chest", "head", "pelvis", "foot_L", "forearm_L", "hand_L", "thigh_L", "shin_L", "upperarm_L", "foot_R", "forearm_R", "hand_R",
    "thigh_R", "shin_R", "upperarm_R", "eye_L", "eye_R", "wing1_L", "wing2_L", "wing3_L", "wing1_R", "wing2_R", "wing3_R",
];
/// Parent of each bone in the exported hierarchy (None = root).
pub const PARENT: [Option<usize>; NBONES] = [
    Some(2), Some(0), None, Some(7), Some(8), Some(4), Some(2), Some(6), Some(0), Some(13), Some(14), Some(10),
    Some(2), Some(12), Some(0), Some(1), Some(1), Some(0), Some(17), Some(18), Some(0), Some(20), Some(21),
];

/// The releases read, by boot executable: (name, disc, skeleton offset table VA, costume table VA, .data VA).
/// SLUS_200.71's tables: the same layout found by content (Kasumi's ptr[5] t0/t1, 0xFF000000 slot lists).
pub const RELEASES: [(&str, &str, u32, u32, u32); 2] = [
    ("SLPS_250.26", "SLPS-25026", 0x54BC50, 0x47B210, 0x3C6000),
    ("SLUS_200.71", "SLUS-20071", 0x52ED40, 0x4663E0, 0x3B5280),
];

/// Per release the costumes' files 0x2EF710 loads (u16 [table + costume * 0xC8 + character * 8 + 2]: the psp's index
/// in the ROM_00.BIN path records, {0, char *path} each) and those records; SLPS_250.26's are not looked for.
const COSTUME_FILES: [(&str, u32, u32); 1] = [("SLUS_200.71", 0x4F8F08, 0x4F2580)];
/// The costume rows of that table.
pub const COSTUMES: usize = 13;

/// The release's executable in `dir` (doa2conv's `raw/`).
pub fn exe_in(dir: &std::path::Path) -> Option<std::path::PathBuf> {
    RELEASES.iter().map(|r| dir.join(r.0)).find(|p| p.is_file())
}
const NO_TABLE_ENTRY: [&str; 1] = ["kas08"];

/// The face channels' tables per release: channel 0's and 2's (the slots' targets, the targets' count) per character.
const FACE_SLOTS: [(&str, [[u32; 2]; 2]); 1] = [("SLUS_200.71", [[0x479D68, 0x479AE8], [0x479DE8, 0x479B68]])];
/// The chests' springs' coefficients per release (0x234178): per character a pointer (0: none) to 16 bytes a costume.
const CHEST_SPRINGS: [(&str, u32); 1] = [("SLUS_200.71", 0x466340)];
/// The hands' tables per release (0x239858 / 0x239948): channel 5's and 6's (the poses, the targets' count) per character.
const HAND_POSES: [(&str, [[u32; 2]; 2]); 1] = [("SLUS_200.71", [[0x479EE8, 0x479C68], [0x479E68, 0x479BE8]])];

pub fn char_index(prefix: &str) -> Option<usize> {
    Some(match prefix {
        "zac" => 0, "tin" => 1, "jan" => 2, "kte" => 3, "ryu" => 4, "kas" => 5, "gen" => 6, "hik" => 7, "bay" => 8,
        "bas" => 9, "mam" => 10, "lei" => 12, "aya" => 13, "wba" => 14, "lor" => 16, "tng" => 17, "yti" => 18,
        "pdg" => 23, "sam" => 24, _ => return None,
    })
}

/// Motion file stem for a character prefix (base moveset first, fallback m_ file).
pub fn motion_files(prefix: &str) -> &'static [&'static str] {
    match prefix {
        "zac" => &["zack"], "tin" => &["tina"], "jan" => &["janlee"], "kte" => &["karate"], "ryu" => &["ryu"],
        "kas" => &["kasumi"], "gen" => &["genfu"], "hik" => &["hika"], "bay" => &["bayman"], "bas" => &["bass"],
        "mam" => &["m_mama"], "lei" => &["leifan"], "aya" => &["ayane"], "wba" => &["m_wakabs"], "lor" => &["m_loran"],
        "tng" => &["tengu"], "yti" => &["m_ytina"], "pdg" => &["m_pdog"], "sam" => &["sambo"], _ => &[],
    }
}

// ---------------------------------------------------------------- small linear algebra
pub type V3 = [f64; 3];
/// Rigid frame: columns x, y, z and origin o. world = x*p.x + y*p.y + z*p.z + o
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub x: V3,
    pub y: V3,
    pub z: V3,
    pub o: V3,
}
pub const I3: Frame = Frame { x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0], o: [0.0; 3] };

pub fn add(a: V3, b: V3) -> V3 { [a[0] + b[0], a[1] + b[1], a[2] + b[2]] }
pub fn sub(a: V3, b: V3) -> V3 { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
pub fn mul(a: V3, s: f64) -> V3 { [a[0] * s, a[1] * s, a[2] * s] }
pub fn dot(a: V3, b: V3) -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
pub fn len(a: V3) -> f64 { dot(a, a).sqrt() }
pub fn norm(a: V3) -> V3 { let l = len(a); if l > 1e-12 { mul(a, 1.0 / l) } else { a } }
pub fn cross(a: V3, b: V3) -> V3 { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }

impl Frame {
    pub fn at(o: V3) -> Frame { Frame { o, ..I3 } }
    pub fn apply(&self, p: V3) -> V3 { add(add(add(mul(self.x, p[0]), mul(self.y, p[1])), mul(self.z, p[2])), self.o) }
    pub fn rot(&self, n: V3) -> V3 { add(add(mul(self.x, n[0]), mul(self.y, n[1])), mul(self.z, n[2])) }
    /// Inverse of a rigid frame.
    pub fn inv(&self) -> Frame {
        let (x, y, z) = (self.x, self.y, self.z);
        let rx = [x[0], y[0], z[0]];
        let ry = [x[1], y[1], z[1]];
        let rz = [x[2], y[2], z[2]];
        let o = [-dot(x, self.o), -dot(y, self.o), -dot(z, self.o)];
        Frame { x: rx, y: ry, z: rz, o }
    }
    /// self * other (apply other first)
    pub fn then(&self, other: &Frame) -> Frame {
        Frame { x: self.rot(other.x), y: self.rot(other.y), z: self.rot(other.z), o: self.apply(other.o) }
    }
    pub fn mat4_colmajor(&self) -> [f32; 16] {
        let f = |v: f64| v as f32;
        [
            f(self.x[0]), f(self.x[1]), f(self.x[2]), 0.0,
            f(self.y[0]), f(self.y[1]), f(self.y[2]), 0.0,
            f(self.z[0]), f(self.z[1]), f(self.z[2]), 0.0,
            f(self.o[0]), f(self.o[1]), f(self.o[2]), 1.0,
        ]
    }
    /// Rotation part as quaternion [x,y,z,w].
    pub fn quat(&self) -> [f64; 4] {
        let (m00, m01, m02) = (self.x[0], self.y[0], self.z[0]);
        let (m10, m11, m12) = (self.x[1], self.y[1], self.z[1]);
        let (m20, m21, m22) = (self.x[2], self.y[2], self.z[2]);
        let tr = m00 + m11 + m22;
        let q = if tr > 0.0 {
            let s = (tr + 1.0).sqrt() * 2.0;
            [(m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s, 0.25 * s]
        } else if m00 > m11 && m00 > m22 {
            let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
            [0.25 * s, (m01 + m10) / s, (m02 + m20) / s, (m21 - m12) / s]
        } else if m11 > m22 {
            let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
            [(m01 + m10) / s, 0.25 * s, (m12 + m21) / s, (m02 - m20) / s]
        } else {
            let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
            [(m02 + m20) / s, (m12 + m21) / s, 0.25 * s, (m10 - m01) / s]
        };
        let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
        [q[0] / l, q[1] / l, q[2] / l, q[3] / l]
    }
}

// ---------------------------------------------------------------- executable tables
pub struct Exe {
    d: Vec<u8>,
    segs: Vec<(usize, u32, usize)>,
    release: (&'static str, &'static str, u32, u32, u32),
}

impl Exe {
    pub fn load(path: &std::path::Path) -> Result<Self> {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let release = *RELEASES.iter().find(|r| r.0 == name).context("not a known release's executable")?;
        Self::from_bytes(release, std::fs::read(path)?)
    }
    /// `release` (one of [`RELEASES`]) from its executable's bytes.
    pub fn from_bytes(release: (&'static str, &'static str, u32, u32, u32), d: Vec<u8>) -> Result<Self> {
        if d.get(0..4) != Some(b"\x7fELF") {
            bail!("not an ELF");
        }
        let u = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
        let (phoff, phnum) = (u(0x1c) as usize, u16::from_le_bytes([d[0x2c], d[0x2d]]) as usize);
        let segs = (0..phnum).map(|i| phoff + i * 32).filter(|&p| u(p) == 1).map(|p| (u(p + 4) as usize, u(p + 8), u(p + 16) as usize)).collect();
        Ok(Self { d, segs, release })
    }
    fn off(&self, va: u32) -> Option<usize> {
        self.segs.iter().find(|(_, b, s)| va >= *b && va < b + *s as u32).map(|(o, b, _)| o + (va - b) as usize)
    }
    fn u32(&self, va: u32) -> Option<u32> {
        let o = self.off(va)?;
        Some(u32::from_le_bytes(self.d.get(o..o + 4)?.try_into().ok()?))
    }
    fn f32(&self, va: u32) -> Option<f64> {
        let o = self.off(va)?;
        Some(f32::from_le_bytes(self.d.get(o..o + 4)?.try_into().ok()?) as f64)
    }
    pub fn skeleton_offsets(&self, ch: usize) -> Option<[V3; NBONES]> {
        let base = self.u32(self.release.2 + 4 * ch as u32)?;
        let mut t = [[0.0; 3]; NBONES];
        for (i, v) in t.iter_mut().enumerate() {
            let a = base + 16 * i as u32;
            *v = [self.f32(a)?, self.f32(a + 4)?, self.f32(a + 8)?];
        }
        Some(t)
    }
    /// A costume's face channel's (0: the brows and eyes, 2: the mouth) target per expression slot, -1 for none
    /// (0x238EC0 / 0x239588 take the tables `FACE_SLOTS` per character and costume: 24 i16, and the targets' count).
    pub fn face_slots(&self, ch: usize, costume: usize, channel: usize) -> Option<Vec<i16>> {
        let t = FACE_SLOTS.iter().find(|t| t.0 == self.release.0)?.1[if channel == 0 { 0 } else { 1 }];
        let i16_at = |va: u32| Some(i16::from_le_bytes(self.d.get(self.off(va)?..self.off(va)? + 2)?.try_into().ok()?));
        let count = i16_at(self.u32(t[1] + 4 * ch as u32)? + 2 * costume as u32)?;
        let at = self.u32(self.u32(t[0] + 4 * ch as u32)? + 4 * costume as u32)?;
        (0..24).map(|k| i16_at(at + 2 * k).map(|i| if (0..count).contains(&i) { i } else { -1 })).collect()
    }
    /// The folder (`zac01`) of character `ch`'s costume `c` (0x2EF710's table; none for SLPS_250.26).
    pub fn costume_folder(&self, ch: usize, c: usize) -> Option<String> {
        let &(_, table, paths) = COSTUME_FILES.iter().find(|t| t.0 == self.release.0)?;
        let o = self.off(table + (c * 0xC8 + ch * 8 + 2) as u32)?;
        let psp = u16::from_le_bytes(self.d.get(o..o + 2)?.try_into().ok()?);
        let o = self.off(self.u32(paths + 8 * u32::from(psp) + 4)?)?;
        let path = self.d.get(o..)?.split(|&b| b == 0).next()?;
        let path = std::str::from_utf8(path).ok()?;
        Some(path.rsplit('/').nth(1)?.to_string())
    }
    /// The first costume of character `ch` drawn from folder `cid` (its costume script's slot).
    pub fn costume_of(&self, ch: usize, cid: &str) -> Option<usize> {
        (0..COSTUMES).find(|&c| self.costume_folder(ch, c).as_deref() == Some(cid))
    }
    /// The material records of character `ch`'s costume `c` (its script 0x4663E0[ch][c]'s 0xFF02 lists, 0x30 bytes
    /// each, 0xFF ending), each with the record 0x2371F0 takes its values from (flags 4 / 8 / 0x10: 0x4665A0 /
    /// 0x4665D0 / 0x466600, in SLUS_200.71).
    pub fn materials(&self, ch: usize, c: usize) -> Vec<([u8; 0x30], [u8; 0x30])> {
        let rec = |va: u32| -> Option<[u8; 0x30]> {
            let o = self.off(va)?;
            self.d.get(o..o + 0x30)?.try_into().ok()
        };
        let mut out = Vec::new();
        let Some(mut p) = self.u32(self.release.3 + 4 * ch as u32).and_then(|pc| self.u32(pc + 4 * c as u32)) else { return out };
        while let Some(w) = self.u32(p).filter(|&w| w != 0) {
            // (0x234A78's ops: 0xFF00, 0xFF01|0, 0xFF04|2, 0xFF05 take a word more)
            match w >> 16 {
                0xFF00 | 0xFF05 => p += 8,
                0xFF01 if w & 0xFFFF == 0 => p += 8,
                0xFF04 if w & 0xFFFF == 2 => p += 8,
                0xFF02 => {
                    let mut r = self.u32(p + 4).unwrap_or(0);
                    while let Some(own) = rec(r).filter(|o| o[0] != 0xFF) {
                        let from = match own[0] & 0x1C {
                            0 => Some(own),
                            f if self.release.0 == "SLUS_200.71" => rec([0x4665A0, 0x4665D0, 0x466600][f.trailing_zeros() as usize - 2]),
                            _ => None,
                        };
                        out.extend(from.map(|f| (own, f)));
                        r += 0x30;
                    }
                    p += 8;
                }
                _ => p += 4,
            }
            if out.len() > 4096 {
                break;
            }
        }
        out
    }
    /// A costume's chest spring's 4 f32 coefficients (none: 0).
    pub fn chest_spring(&self, ch: usize, costume: usize) -> [f32; 4] {
        let at = CHEST_SPRINGS.iter().find(|t| t.0 == self.release.0).and_then(|t| self.u32(t.1 + 4 * ch as u32)).filter(|&a| a != 0);
        std::array::from_fn(|i| at.and_then(|a| self.f32(a + 16 * costume as u32 + 4 * i as u32)).unwrap_or(0.0) as f32)
    }
    /// A costume's hand (0: channel 5's, 1: channel 6's) poses and its targets' count: per pose 0..22 its targets in
    /// turn (none: the hand at rest), 0x239858 / 0x239948.
    pub fn hand_poses(&self, ch: usize, costume: usize, hand: usize) -> Option<(Vec<Vec<i16>>, i16)> {
        let t = HAND_POSES.iter().find(|t| t.0 == self.release.0)?.1[hand.min(1)];
        let i16_at = |va: u32| Some(i16::from_le_bytes(self.d.get(self.off(va)?..self.off(va)? + 2)?.try_into().ok()?));
        let count = i16_at(self.u32(t[1] + 4 * ch as u32)? + 2 * costume as u32)?;
        let at = self.u32(self.u32(t[0] + 4 * ch as u32)? + 4 * costume as u32)?;
        let poses = (0..23u32)
            .map(|k| {
                let n = i16_at(at + 8 * k)?.clamp(0, 64) as u32;
                match self.u32(at + 8 * k + 4)? {
                    0 => Some(vec![]),
                    keys => (0..n).map(|i| i16_at(keys + 2 * i)).collect(),
                }
            })
            .collect::<Option<_>>()?;
        Some((poses, count))
    }
    /// A character's costume lists in the game's costume order (the files' order is theirs by address).
    fn costume_slots(&self, ch: usize) -> Option<Vec<u32>> {
        let pc = self.u32(self.release.3 + 4 * ch as u32)?;
        let mut slots = vec![];
        for k in 0..16 {
            let pl = self.u32(pc + 4 * k)?;
            if !(self.release.4..0x700000).contains(&pl) {
                break;
            }
            slots.push(pl);
        }
        Some(slots)
    }
    /// Byte lists 0xFE (rigid, position = bone), 0xFD (eyes), 0xFC (shadow), 0xFB (fx).
    pub fn costume_lists(&self, ch: usize, rank: usize) -> Option<HashMap<u8, Vec<u8>>> {
        let mut slots = self.costume_slots(ch)?;
        slots.sort();
        let pl = *slots.get(rank)?;
        if self.u32(pl)? != 0xFF00_0000 {
            return None;
        }
        let mut o = self.off(self.u32(pl + 4)?)?;
        let mut out: HashMap<u8, Vec<u8>> = [0xFE, 0xFD, 0xFC, 0xFB].iter().map(|&k| (k, vec![])).collect();
        let mut cur = 0xFE;
        loop {
            let b = *self.d.get(o)?;
            o += 1;
            if b == 0xFF {
                break;
            }
            if out.contains_key(&b) {
                cur = b;
            } else {
                out.get_mut(&cur)?.push(b);
            }
        }
        Some(out)
    }
}

// ---------------------------------------------------------------- .dat
fn rd32(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?))
}
fn rdf(d: &[u8], o: usize) -> Option<f64> {
    Some(f32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?) as f64)
}

/// Joint (seam) section: chunk `chunk` is drawn by bone `b1`; listed vertices blend toward `b2`.
pub struct Joint {
    pub chunk: usize,
    pub b1: usize,
    pub b2: usize,
    /// (weight out of 16 toward b2, chunk-relative .psp offsets of the vertices sharing it)
    pub verts: Vec<(u32, Vec<u32>)>,
    /// fully-weighted ring vertices, in b2's local space
    pub ring16: Vec<V3>,
}

/// Joint sections of a .dat (reference: docs/formats/character_ref.py dat_joints).
/// Weight 16 = fully on b2 (verified: those ring vertices match b2's frame exactly).
fn dat_joints(dat: &[u8]) -> Vec<Joint> {
    let mut out = vec![];
    let Some(mut o) = rd32(dat, 0).map(|x| x as usize) else { return out };
    let mut prev = 0u32;
    let mut secs = vec![];
    while let Some(v) = rd32(dat, o) {
        if v <= prev || v as usize >= dat.len() {
            break;
        }
        secs.push(v as usize);
        prev = v;
        o += 4;
    }
    for s in secs {
        let h = s + 0x10;
        let (Some(off_idx), Some(off_mat), Some(packed)) = (rd32(dat, h), rd32(dat, h + 4), rd32(dat, h + 8)) else { continue };
        let (chunk, b1, b2) = ((packed & 0xff) as usize, ((packed >> 8) & 0xff) as usize, ((packed >> 16) & 0xff) as usize);
        let ring_start = off_mat as usize + 0x10 + 0xa0;
        let ring_end = off_idx as usize + 0x10;
        if ring_end < ring_start || ring_end > dat.len() {
            out.push(Joint { chunk, b1, b2, verts: vec![], ring16: vec![] });
            continue;
        }
        let nring = (ring_end - ring_start) / 32;
        let w = |i: usize| rd32(dat, ring_end + 4 * i);
        let (mut i, mut vi) = (0usize, 0usize);
        let mut verts = vec![];
        let mut ring16 = vec![];
        'outer: while vi < nring {
            let Some(weight) = w(i) else { break };
            i += 1;
            loop {
                if vi >= nring { break; }
                match w(i) { Some(0) | None => break, _ => {} }
                let mut lst = vec![];
                while let Some(x) = w(i) {
                    if x == 0 { break; }
                    lst.push(x);
                    i += 1;
                }
                if w(i).is_none() { break 'outer; }
                i += 1;
                if weight == 16 {
                    let r = ring_start + 32 * vi;
                    if let (Some(x), Some(y), Some(z)) = (rdf(dat, r), rdf(dat, r + 4), rdf(dat, r + 8)) {
                        ring16.push([x, y, z]);
                    }
                }
                verts.push((weight, lst));
                vi += 1;
            }
            i += 1;
        }
        out.push(Joint { chunk, b1, b2, verts, ring16 });
    }
    out
}

/// A type 1 record of `.dat` part 2: a chain of `nodes` segments hanging from `bone`, which the game's 0x22BB40
/// (SLUS_200.71) copies into the player's chain state, 0x22BCD0 / 0x22BF00 move and 0x22CC38 / 0x22D0C0 draw
/// (docs/formats/character.md 5.3). `json`: its fields as kumite_doa2::chains reads them.
pub struct ChainRec {
    pub bone: usize,
    pub nodes: usize,
    pub seg: f64,
    pub attach: V3,
    /// +0x58: a chunk per node (0x7FFF none), or (first word 0xFFFF / 0xFFFE) one chunk the nodes move: then
    /// `verts` per node its vertices (+0x5C, in the node's frame) with their places in the chunk (+0x60), and `copies`
    /// (+0x64: a vertex's place, the place it copies)
    pub draw: Vec<u16>,
    pub verts: Vec<Vec<([f64; 3], Vec<u32>)>>,
    pub copies: Vec<(u32, u32)>,
    pub json: serde_json::Value,
}

impl ChainRec {
    pub fn deform(&self) -> bool {
        matches!(self.draw.first(), Some(0xFFFE | 0xFFFF))
    }
}

/// The type 1 records of `.dat` part 2 (the entries' offsets and the records' pointers are from part 2's start; the
/// type 0xFE records after one are other places of it, not chains of their own).
fn dat_chains(dat: &[u8]) -> Vec<ChainRec> {
    let mut out = vec![];
    let Some(base) = rd32(dat, 4).map(|x| x as usize) else { return out };
    if base == 0 {
        return out;
    }
    let f = |o: usize| rdf(dat, o).unwrap_or(0.0);
    let ptr = |r: usize, o: usize| rd32(dat, r + o).filter(|&p| p != 0).map(|p| base + p as usize);
    let mut o = base;
    while let (Some(t), Some(off)) = (rd32(dat, o), rd32(dat, o + 4)) {
        o += 8;
        if t & 0xff == 0xff {
            break;
        }
        let r = base.wrapping_add(off as usize);
        if t & 0xff != 1 || r + 0x74 > dat.len() {
            continue;
        }
        let (nodes, bone) = (dat[r] as usize, dat[r + 1] as usize);
        let shapes = dat_shapes(dat, ptr(r, 0x54));
        let draw: Vec<u16> = match ptr(r, 0x58) {
            Some(d) => (0..nodes).map_while(|i| dat.get(d + 2 * i..d + 2 * i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))).collect(),
            None => vec![],
        };
        // 0x22D0C0's walk: per node its vertices until x = 999 (a lone 999: none); per vertex its places (bit 0: one
        // more follows), 0xFFFFFFFF none
        let mut verts = vec![];
        if let (Some(mut s1), Some(mut s3)) = (ptr(r, 0x5c), ptr(r, 0x60)) {
            for _ in 0..nodes {
                let mut group = vec![];
                if f(s1) != 999.0 {
                    loop {
                        let Some(mut a) = rd32(dat, s3) else { break };
                        s3 += 4;
                        if a != 0xffff_ffff {
                            let mut at = vec![];
                            while a & 1 == 1 {
                                at.push(a & !1);
                                let Some(n) = rd32(dat, s3) else { break };
                                (a, s3) = (n, s3 + 4);
                            }
                            at.push(a);
                            group.push(([f(s1), f(s1 + 4), f(s1 + 8)], at));
                        }
                        s1 += 16;
                        if s1 + 4 > dat.len() || f(s1) == 999.0 {
                            break;
                        }
                    }
                }
                s1 += 16;
                verts.push(group);
            }
        }
        let mut copies = vec![];
        if let Some(mut c) = ptr(r, 0x64) {
            while let (Some(dst), Some(src)) = (rd32(dat, c), rd32(dat, c + 4)) {
                if dst == 0xffff_ffff {
                    break;
                }
                copies.push((dst, src));
                c += 12;
            }
        }
        let v3 = |o: usize| [f(o), f(o + 4), f(o + 8)];
        let json = serde_json::json!({
            "nodes": nodes, "bone": bone, "mode": dat[r + 3], "seg": f(r + 4), "gravity": f(r + 8), "inertia": f(r + 0xc),
            "damping": f(r + 0x10), "attach": v3(r + 0x20), "pull": v3(r + 0x30), "decay": f(r + 0x40),
            "stiffness": f(r + 0x44), "wind": f(r + 0x48), "cap": f(r + 0x4c), "shapes": shapes,
            "deform": matches!(draw.first(), Some(0xFFFE | 0xFFFF)), "anchored": draw.first() == Some(&0xFFFF),
        });
        out.push(ChainRec { bone, nodes, seg: f(r + 4), attach: v3(r + 0x20), draw, verts, copies, json });
    }
    out
}

/// The collision shapes at `q` (0x1C bytes each until kind 0xFF: bone, kind, 6 floats from +4), as kumite_doa2's
/// chains::Shape reads them.
fn dat_shapes(dat: &[u8], q: Option<usize>) -> Vec<serde_json::Value> {
    let mut shapes = vec![];
    let mut q = q.unwrap_or(dat.len());
    while let (Some(&b), Some(&k)) = (dat.get(q), dat.get(q + 1)) {
        if k == 0xff || q + 0x1c > dat.len() {
            break;
        }
        shapes.push(serde_json::json!({"bone": b, "kind": k, "p": (0..6).map(|i| rdf(dat, q + 4 + 4 * i).unwrap_or(0.0)).collect::<Vec<_>>()}));
        q += 0x1c;
    }
    shapes
}

/// A cloth of `.dat` part 2 (type 2): its fields as kumite_doa2::cloth reads them, and per row and column 1..C the
/// vertices (.psp file offsets) 0x22D530 writes that point to.
pub struct ClothRec {
    pub verts: Vec<Vec<Vec<u32>>>,
    /// 0x22CA50's lists (vertex .psp offsets): the normals it clears (+0xEC), the triangles it adds (+0xF0), and per
    /// copy (+0xF4) the source then the normals it goes to
    pub normals: [Vec<Vec<u32>>; 3],
    pub json: serde_json::Value,
}

/// The type 2 records (0x22D8F8, SLUS_200.71, copies one into the player's cloth state, 0x290 bytes at 0x447F40 +
/// 0x5D00 p): +0 .. +7 bytes, +8 .. +0x2C floats, +0x30 the columns' rest lengths, +0x60 the rows' angles, +0xA0 their
/// lengths, +0xE0 .. pointers (from part 2's start): +0xE0 the rows' anchor points, +0xE4 the vertex list, +0xE8 the
/// shapes, +0xF8 the anchors' vertices (flag 0x20: their places in the chunk, read from `psp` at the chunk's record
/// `offs`); on bone 0x0F the held item's record it hangs from.
fn dat_cloths(dat: &[u8], psp: &[u8], offs: &[usize]) -> Vec<ClothRec> {
    let mut out = vec![];
    let Some(base) = rd32(dat, 4).map(|x| x as usize).filter(|&b| b != 0) else { return out };
    let f = |o: usize| rdf(dat, o).unwrap_or(0.0);
    let i16_at = |o: usize| dat.get(o..o + 2).map_or(0, |b| i16::from_le_bytes([b[0], b[1]]));
    // the held item (type 4, 0x231540): its bone (+0), place (+0x10) and turns (+0x20 x, +0x22 y, +0x24 z) as it starts
    let mut held = serde_json::Value::Null;
    let mut o = base;
    while let (Some(t), Some(off)) = (rd32(dat, o), rd32(dat, o + 4)) {
        o += 8;
        if t & 0xff == 0xff {
            break;
        }
        let r = base.wrapping_add(off as usize);
        if t & 0xff == 4 && r + 0x26 <= dat.len() {
            held = serde_json::json!({"bone": dat[r], "at": [f(r + 0x10), f(r + 0x14), f(r + 0x18)], "turn": [i16_at(r + 0x20), i16_at(r + 0x22), i16_at(r + 0x24)]});
        }
    }
    let mut o = base;
    while let (Some(t), Some(off)) = (rd32(dat, o), rd32(dat, o + 4)) {
        o += 8;
        if t & 0xff == 0xff {
            break;
        }
        let r = base.wrapping_add(off as usize);
        if t & 0xff != 2 || r + 0xFC > dat.len() {
            continue;
        }
        let ptr = |o: usize| rd32(dat, r + o).filter(|&p| p != 0).map(|p| base + p as usize);
        let (rows, cols, flags, chunk) = (dat[r + 4] as usize, dat[r + 5] as usize, dat[r + 7], dat[r + 3] as usize);
        // the anchors: a record per row (flag 1: one x >= 99.0 more before a row taking the next bone's matrix)
        let mut anchors = vec![];
        if let Some(a) = ptr(0xE0) {
            let mut row = 0;
            while row < rows || anchors.len() < rows {
                let at = a + 16 * anchors.len();
                let Some(v) = (0..4).map(|i| rdf(dat, at + 4 * i)).collect::<Option<Vec<_>>>() else { break };
                if !(flags & 1 != 0 && row < rows && 99.0 <= v[0]) {
                    row += 1;
                }
                anchors.push(v);
            }
        }
        // flag 0x20: each row's anchor is a vertex of the chunk
        let chunk_at = offs.get(chunk).copied().unwrap_or(usize::MAX);
        let at_verts: Vec<Vec<f64>> = match ptr(0xF8) {
            Some(l) if flags & 0x20 != 0 => (0..rows)
                .map_while(|i| {
                    let v = chunk_at.checked_add(rd32(dat, l + 4 * i)? as usize)?;
                    (0..3).map(|k| rdf(psp, v + 4 * k)).collect()
                })
                .collect(),
            _ => vec![],
        };
        // 0x22D530's walk: per row, per column 1..C, a vertex's places (bit 0: one more follows) until 0xFFFFFFFF
        let mut verts = vec![vec![vec![]; cols]; rows];
        if let Some(mut l) = ptr(0xE4) {
            'all: for row in verts.iter_mut() {
                for v in row.iter_mut() {
                    loop {
                        match rd32(dat, l) {
                            Some(0xFFFF_FFFF) | None => break 'all,
                            Some(a) => {
                                v.extend(u32::try_from(chunk_at.wrapping_add((a & !1) as usize)).ok());
                                l += 4;
                                if a & 1 == 0 {
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }
        // 0x22CA50's lists: the normals' (a vertex +0x10) words to 0xFFFFFFFF; the triangles' halfwords to 0xFFFF; the
        // copies' words (bit 0: one more goes to) to 0xFFFFFFFF
        let at = |a: u32| u32::try_from(chunk_at.wrapping_add((a & !1) as usize)).unwrap_or(u32::MAX).wrapping_sub(0x10);
        let words = |l: Option<usize>| (0..).map_while(move |i| rd32(dat, l? + 4 * i).filter(|&w| w != 0xFFFF_FFFF)).collect::<Vec<_>>();
        let clear = words(ptr(0xEC)).into_iter().map(|w| vec![at(w)]).collect();
        let tris = ptr(0xF0).map_or(vec![], |l| {
            let half = |o: usize| dat.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).filter(|&h| h != 0xFFFF);
            (0..).map_while(|i| Some([half(l + 6 * i)?, half(l + 6 * i + 2)?, half(l + 6 * i + 4)?])).map(|t| t.iter().map(|&h| at(u32::from(h) + 0x10)).collect()).collect()
        });
        let mut copy: Vec<Vec<u32>> = vec![];
        let mut more = false;
        for w in words(ptr(0xF4)) {
            match copy.last_mut() {
                Some(c) if c.len() == 1 || more => c.push(at(w)),
                _ => copy.push(vec![at(w)]),
            }
            more = copy.last().is_some_and(|c| c.len() > 1) && w & 1 != 0;
        }
        let json = serde_json::json!({
            "ring": dat[r], "bone": dat[r + 1], "drawn": dat[r + 2], "chunk": chunk, "rows": rows, "cols": cols, "mid": dat[r + 6],
            "flags": flags, "seg": f(r + 8), "gravity": f(r + 0xC), "inertia": f(r + 0x10), "damping": f(r + 0x14),
            "reach": f(r + 0x18), "drop": f(r + 0x1C), "decay": f(r + 0x20), "stiffness": f(r + 0x24), "wind": f(r + 0x28),
            "cap": f(r + 0x2C), "rest": (0..cols).map(|i| f(r + 0x30 + 4 * i)).collect::<Vec<_>>(),
            "angles": (0..rows).map(|i| rd32(dat, r + 0x60 + 4 * i).unwrap_or(0)).collect::<Vec<_>>(),
            "lens": (0..rows).map(|i| f(r + 0xA0 + 4 * i)).collect::<Vec<_>>(),
            "anchors": anchors, "at_verts": at_verts, "shapes": dat_shapes(dat, ptr(0xE8)),
            "held": if dat[r + 1] == 0xF { held.clone() } else { serde_json::Value::Null },
        });
        out.push(ClothRec { verts, normals: [clear, tris, copy], json });
    }
    out
}

/// `.dat` part 2's type 0xFC records into the psp: 0x22B620 runs 0x22B4A8 once at the costume's set up (player flags
/// 0xFF; ee: Tina tin00 at the fight's load only, nothing writes those qwords after it): per 0x20 entry (u16 chunk,
/// u16 offset; 0xFFFF ends) the qword at chunk + offset (LQ / SQ: low 4 bits dropped) gets +0x10's x, y, z by the
/// masks 0x612E00 / 0x612E10 (y keeps its bit 0, w kept). Only tin00 has one (chunks 7 and 19, 72 entries).
/// 0xFD (0x22B430: +0x10..+0x18 and +0x20 into a qword) only rewrites chunks' and batches' bound spheres: not drawn.
fn dat_patches(psp: &mut [u8], dat: &[u8]) {
    let Some(base) = rd32(dat, 4).map(|x| x as usize).filter(|&b| b != 0) else { return };
    let (Some(table), Some(n)) = (rd32(psp, 4), rd32(psp, 0xC)) else { return };
    let mut o = base;
    while let (Some(t), Some(off)) = (rd32(dat, o), rd32(dat, o + 4)) {
        o += 8;
        if t & 0xff == 0xff {
            break;
        }
        if t & 0xff != 0xFC {
            continue;
        }
        let mut r = base.wrapping_add(off as usize);
        while let Some(e) = dat.get(r..r + 0x20).filter(|e| e[..2] != [0xFF, 0xFF]) {
            r += 0x20;
            let k = u32::from(u16::from_le_bytes([e[0], e[1]]));
            let Some(chunk) = (k < n).then(|| rd32(psp, (table + 4 * k) as usize)).flatten() else { continue };
            let at = (chunk as usize + usize::from(u16::from_le_bytes([e[2], e[3]]))) & !15;
            let (Some(y), Some(_)) = (rd32(psp, at + 4), psp.get(at..at + 12)) else { continue };
            let w = |i: usize| u32::from_le_bytes([e[0x10 + i], e[0x11 + i], e[0x12 + i], e[0x13 + i]]);
            psp[at..at + 4].copy_from_slice(&w(0).to_le_bytes());
            psp[at + 4..at + 8].copy_from_slice(&(w(4) & !1 | y & 1).to_le_bytes());
            psp[at + 8..at + 12].copy_from_slice(&w(8).to_le_bytes());
        }
    }
}

/// Props of `.dat` part 2 as they start: (bone, chunk, frame in the bone's). Type 0: 0x22FAE0 (SLUS_200.71) copies
/// it, 0x22FDB0 draws it while attached (state 1, the start) at bone +1 moved by +0x20 and turned by +0x30 / +0x32 /
/// +0x34 (X, Y, Z, 0x10000 a turn; Z first), chunk +0x36; prop type 3 (+0) it never draws. Type 4 (a held item,
/// Tengu's fan): 0x231540 copies it, 0x2315A8 draws it (scale 1 at the start) at bone +0 moved by +0x10 and turned by
/// +0x20 / +0x22 / +0x24, chunk +2. Type 2 (cloth) with +2 set: 0x22E4E0 draws chunk +3 at bone +1, 0x0F being the
/// held item's matrix (0x2315A8 leaves it at 0x45EAB0).
fn dat_props(dat: &[u8]) -> Vec<(usize, usize, Frame)> {
    let mut out = vec![];
    let Some(base) = rd32(dat, 4).map(|x| x as usize).filter(|&b| b != 0) else { return out };
    let f = |o: usize| rdf(dat, o).unwrap_or(0.0);
    let a = |o: usize| dat.get(o..o + 2).map_or(0, |b| i16::from_le_bytes([b[0], b[1]])) as f64 * std::f64::consts::TAU / 65536.0;
    let mut o = base;
    let mut held = None;
    while let (Some(t), Some(off)) = (rd32(dat, o), rd32(dat, o + 4)) {
        o += 8;
        if t & 0xff == 0xff {
            break;
        }
        let r = base.wrapping_add(off as usize);
        if t & 0xff == 2 && r + 4 <= dat.len() && dat[r + 2] != 0 {
            // (its rest shape: kumite_doa2::cloth moves the vertices 0x22D530 writes)
            let on = if dat[r + 1] == 0xF { held } else { Some((dat[r + 1] as usize, I3)) };
            out.extend(on.map(|(b, at)| (b, dat[r + 3] as usize, at)));
            continue;
        }
        // (bone, chunk, offset, angles) places per type
        let (b, k, m, n) = match t & 0xff {
            0 if r + 0x38 <= dat.len() && dat[r] != 3 => (r + 1, r + 0x36, r + 0x20, r + 0x30),
            4 if r + 0x26 <= dat.len() => (r, r + 2, r + 0x10, r + 0x20),
            _ => continue,
        };
        let at = Frame::at([f(m), f(m + 4), f(m + 8)]).then(&rot_zyx(a(n), a(n + 2), a(n + 4)));
        if t & 0xff == 4 {
            held = Some((dat[b] as usize, at));
        }
        out.push((dat[b] as usize, u16::from_le_bytes([dat[k], dat[k + 1]]) as usize, at));
    }
    out
}

// ---------------------------------------------------------------- skeleton
/// World bind frames for the 23 bones (None where the character lacks the bone).
pub fn bind_skeleton(t: &[V3; NBONES]) -> [Option<Frame>; NBONES] {
    let mut f: [Option<Frame>; NBONES] = [None; NBONES];
    f[2] = Some(I3);
    f[0] = Some(Frame::at(add(f[2].unwrap().o, t[0])));
    f[1] = Some(Frame::at(add(f[0].unwrap().o, t[1])));
    f[15] = Some(Frame::at(add(f[1].unwrap().o, t[15])));
    f[16] = Some(Frame::at(add(f[1].unwrap().o, t[16])));
    for (up, lo, en, par, pole) in LIMBS {
        let root = add(f[par].unwrap().o, t[up]);
        let (l1, l2) = (len(t[lo]), len(t[en]));
        let z = mul(t[lo], 1.0 / l1.max(1e-9));
        let y = pole;
        let x = cross(y, z);
        f[up] = Some(Frame { x, y, z, o: root });
        let knee = add(root, mul(z, l1));
        f[lo] = Some(Frame { x: mul(x, -1.0), y, z: mul(z, -1.0), o: knee });
        f[en] = Some(Frame::at(add(knee, mul(z, l2))));
    }
    for (a, b, c) in [(17, 18, 19), (20, 21, 22)] {
        if len(t[a]) > 0.0 && t[a][0].abs() < 1.0 {
            f[a] = Some(Frame::at(add(f[0].unwrap().o, t[a])));
            f[b] = Some(Frame::at(add(f[a].unwrap().o, t[b])));
            f[c] = Some(Frame::at(add(f[b].unwrap().o, t[c])));
        }
    }
    f
}

/// (upper, lower, end, parent, pole) for left leg, right leg, left arm, right arm.
pub const LIMBS: [(usize, usize, usize, usize, V3); 4] =
    [(6, 7, 3, 2, [-1.0, 0.0, 0.0]), (12, 13, 9, 2, [1.0, 0.0, 0.0]), (8, 4, 5, 0, [0.0, 1.0, 0.0]), (14, 10, 11, 0, [0.0, 1.0, 0.0])];

// ---------------------------------------------------------------- assembly
pub struct Part {
    pub chunk: psp::Chunk,
    pub bone: usize,
    /// frame placing the chunk's stored vertices into bind world space
    pub frame: Frame,
    /// seam vertices (by .psp file offset) blending toward a second bone: (bone, weight)
    pub skin: HashMap<u32, (usize, f32)>,
    /// a chain's moved vertices (by .psp file offset): (joint, place in that node's frame)
    pub deform: HashMap<u32, (usize, V3)>,
}

pub struct Model {
    pub frames: [Option<Frame>; NBONES],
    pub parts: Vec<Part>,
    pub skipped: usize,
    pub height: f64,
    /// skeleton offsets (input of the pose builder)
    pub offsets: [V3; NBONES],
    /// the chains' node joints (numbered from NBONES in `Part::bone`): (bone, bind frame)
    pub chain_frames: Vec<(usize, Frame)>,
    /// per chain its first node's joint (an index in `chain_frames`) and its fields (`ChainRec::json`)
    pub chains: Vec<(usize, serde_json::Value)>,
    /// per part (the costume list's 0xFE: 0..14) its chunk record and that record's file offset (the game's part buffer,
    /// 0x533170, is the loaded record: its vertex `d` the qword at offset + 16d)
    pub part_chunks: Vec<(usize, u32)>,
    /// the game's costume number of this file (its list's place in the character's table; Zack's, Gen Fu's and Lei
    /// Fang's do not follow the file numbers: zac01 is costume 0); none: no list
    pub costume: Option<usize>,
    /// the cloths (kumite_doa2::cloth moves them)
    pub cloths: Vec<ClothRec>,
    /// the costume list's 0xFC: per place (0..14, the order 0x23E3F8 draws them by) its shadow chunk's stored vertices and
    /// triangles (closed, wound as the strips: 0x2A2410's screen cross product sorts them into the marking and the
    /// unmarking list), none when the list has no chunk there
    pub shadows: Vec<Option<(Vec<[f32; 3]>, Vec<[u32; 3]>)>>,
}

/// 0x2371F0 at the costume's load: each material record (`own`, its values `from`) sets the VU1 lighting of batch
/// (+1 chunk, +2 batch) alone (kind 1), of the chunk's batches (2) or the model's (3) whose highlight colour (qw3 rgb) is
/// that batch's (before the record), as 0x237628 / 0x237750 do: +0x2C the batch's flags Q+0x24 (0, 2, 4, 6; -2 kept);
/// then +0x1C the variant (4..12 even, else nothing), +4 the lights' scale, +8 the alpha, +0xC.. the colour scale, +0x18
/// the highlight's scale, +0x20.. the highlight's colour (0..1 x 255), each in that order until one is out of range.
/// shortcut: a reference batch without triangles (psp::parse drops it) matches nothing; +0x2D (Q+0x28's byte, 0 in every
/// record) is not kept.
fn materials(chunks: &mut [psp::Chunk], recs: &[([u8; 0x30], [u8; 0x30])]) {
    let f = |r: &[u8; 0x30], o: usize| f32::from_le_bytes([r[o], r[o + 1], r[o + 2], r[o + 3]]);
    for (own, from) in recs {
        let kind = own[0] & 0xE3;
        let (chunk, batch) = (own[1] as i8, i16::from_le_bytes([own[2], own[3]]));
        if own[0] == 0xFE || chunk < 0 || batch < 0 || !(1..=3).contains(&kind) {
            continue;
        }
        let at = |c: &psp::Chunk| c.index == chunk as usize && c.sub == batch as usize;
        let Some(key) = chunks.iter().find(|c| at(c)).map(|c| [c.light[6], c.light[7], c.light[8]]) else { continue };
        for c in chunks.iter_mut() {
            let same = [c.light[6], c.light[7], c.light[8]] == key;
            if !(at(c) || kind == 2 && c.index == chunk as usize && same || kind == 3 && same) {
                continue;
            }
            let mode = from[0x2C] as i8;
            if matches!(mode, 0 | 2 | 4 | 6) {
                c.mode = mode as u32;
            }
            let variant = i32::from_le_bytes([from[0x1C], from[0x1D], from[0x1E], from[0x1F]]);
            if !matches!(variant, 4 | 6 | 8 | 10 | 12) {
                continue;
            }
            c.variant = variant as f32;
            // (record offset, light index, x 255)
            for (o, i, byte) in [(4, 1, false), (8, 5, true), (0xC, 2, true), (0x10, 3, true), (0x14, 4, true), (0x18, 0, false), (0x20, 6, true), (0x24, 7, true), (0x28, 8, true)] {
                let v = f(from, o);
                if !(0.0 <= v && (!byte || v <= 1.0)) {
                    break;
                }
                c.light[i] = if byte { v * 255.0 } else { v };
            }
        }
    }
}

pub fn assemble(exe: &Exe, cdir: &std::path::Path) -> Result<Model> {
    assemble_from(&crate::storage::Storage::Gallery, exe,cdir)
}

pub(crate) fn assemble_from(store:&crate::storage::Storage<'_>,exe: &Exe, cdir: &std::path::Path) -> Result<Model> {
    let cid = cdir.file_name().context("dir")?.to_string_lossy().to_string();
    let prefix = &cid[..3.min(cid.len())];
    let ch = char_index(prefix).context("unknown character prefix")?;
    let mut pspd = store.read(cdir.join(format!("{cid}.psp")))?;
    let dat = store.read(cdir.join(format!("{cid}.dat"))).unwrap_or_default();
    dat_patches(&mut pspd, &dat);
    let mut p = psp::parse(&pspd)?;
    if let Some(c) = exe.costume_of(ch, &cid) {
        materials(&mut p.chunks, &exe.materials(ch, c));
    }
    let t = exe.skeleton_offsets(ch).context("skeleton table")?;
    let mut frames = bind_skeleton(&t);

    let mut costume = None;
    let lists = if NO_TABLE_ENTRY.contains(&cid.as_str()) {
        None
    } else {
        let mut folders: Vec<String> = store.children(cdir.parent().unwrap(), true)?.into_iter()
            .filter_map(|p| p.file_name().map(|n|n.to_string_lossy().to_string()))
            .filter(|n| n.starts_with(prefix) && !NO_TABLE_ENTRY.contains(&n.as_str()))
            .collect();
        folders.sort();
        let rank = folders.iter().position(|f| *f == cid).unwrap_or(0);
        costume = exe.costume_of(ch, &cid);
        exe.costume_lists(ch, rank)
    };

    let shadow = |k: u8| {
        let (mut v, mut t) = (Vec::new(), Vec::new());
        for c in p.chunks.iter().filter(|c| c.index == usize::from(k)) {
            let n = v.len() as u32;
            t.extend(c.tris.iter().map(|x| x.map(|i| i + n)));
            v.extend(c.verts.iter().map(|x| x.pos));
        }
        (!t.is_empty()).then_some((v, t))
    };
    let shadows = lists.as_ref().map(|l| l[&0xFC].iter().map(|&k| shadow(k)).collect()).unwrap_or_default();
    // chunk -> (bone, frame relative to that bone's bind frame); first assignment wins
    enum Att {
        Bone(usize),
        /// a prop: its bone and frame in that bone's
        Prop(usize, Frame),
        Chain,
        Skip,
    }
    let mut att: HashMap<usize, Att> = HashMap::new();
    // Costumes without a part list (kas08) reuse models from sibling costumes (head, hands, feet,
    // eyes...): match chunks by their bounding sphere and borrow the sibling's bone. Left/right
    // twins share one model; the first occurrence takes the left bone, as in every list.
    if lists.is_none() {
        let key = |sp: [f32; 4]| sp.map(|x| (x * 10000.0).round() as i32);
        let mut lib: HashMap<[i32; 4], Vec<usize>> = HashMap::new();
        let mut folders: Vec<String> = store.children(cdir.parent().unwrap(), true)?.into_iter()
            .filter_map(|p| p.file_name().map(|n|n.to_string_lossy().to_string()))
            .filter(|n| n.starts_with(prefix) && !NO_TABLE_ENTRY.contains(&n.as_str()))
            .collect();
        folders.sort();
        for (rank, sib) in folders.iter().enumerate() {
            let (Some(l), Ok(sd)) = (exe.costume_lists(ch, rank), store.read(cdir.parent().unwrap().join(sib).join(format!("{sib}.psp")))) else { continue };
            let Ok(sp) = psp::parse(&sd) else { continue };
            let sphere_of = |k: usize| sp.chunks.iter().find(|c| c.index == k).map(|c| c.sphere);
            let bones = l[&0xFE].iter().enumerate().map(|(b, &c)| (b, c)).chain(l[&0xFD].iter().enumerate().map(|(j, &c)| (15 + j, c)));
            for (b, c) in bones {
                if let Some(s) = sphere_of(c as usize) {
                    let e = lib.entry(key(s)).or_default();
                    if !e.contains(&b) {
                        e.push(b);
                    }
                }
            }
        }
        let mut used: std::collections::HashSet<usize> = Default::default();
        let mut idx: Vec<usize> = p.chunks.iter().map(|c| c.index).collect();
        idx.dedup();
        for k in idx {
            let Some(c) = p.chunks.iter().find(|c| c.index == k) else { continue };
            if let Some(bs) = lib.get(&key(c.sphere)) {
                let mut bs = bs.clone();
                bs.sort();
                if let Some(&b) = bs.iter().find(|b| !used.contains(b)) {
                    used.insert(b);
                    att.insert(k, Att::Bone(b));
                }
            }
        }
    }
    for (b, k, at) in dat_props(&dat) {
        att.entry(k).or_insert(Att::Prop(b, at));
    }
    if let Some(l) = &lists {
        for (b, &c) in l[&0xFE].iter().enumerate() {
            att.entry(c as usize).or_insert(Att::Bone(b));
        }
        for (j, &c) in l[&0xFD].iter().enumerate() {
            att.entry(c as usize).or_insert(Att::Bone(15 + j));
        }
    }
    let joints = dat_joints(&dat);
    for j in &joints {
        att.entry(j.chunk).or_insert(Att::Bone(j.b1));
    }
    // chains: per chunk the joints it is drawn at (a chunk per node) or the one chain moving its vertices
    let recs: Vec<ChainRec> = dat_chains(&dat).into_iter().filter(|c| frames.get(c.bone).copied().flatten().is_some()).collect();
    let mut chain_parts: HashMap<usize, Vec<(usize, Option<usize>)>> = HashMap::new();
    let mut first = vec![];
    let mut nj = 0;
    for (i, c) in recs.iter().enumerate() {
        first.push(nj);
        if c.deform() {
            if let Some(&k) = c.draw.get(1) {
                chain_parts.entry((k & 0x7fff) as usize).or_default().push((nj, Some(i)));
            }
        } else {
            for (n, &k) in c.draw.iter().enumerate().filter(|x| x.1 & 0x7fff != 0x7fff) {
                chain_parts.entry((k & 0x7fff) as usize).or_default().push((nj + n, None));
            }
        }
        nj += c.nodes;
    }
    for &k in chain_parts.keys() {
        att.insert(k, Att::Chain);
    }
    // A chunk that contains every fully-weighted seam vertex of a joint (in the joint's second
    // bone's space) is that bone's own rigid part. The costume list only covers bones 0..14,
    // so this is how Tengu's wing segments are found. Wing chains then continue by chunk order.
    let mut by_bone: HashMap<usize, usize> = HashMap::new();
    for j in &joints {
        // (a bone of the list, 0..14, has its chunk there: Ayane aya00's chunk 28, a copy of her skirt, is not drawn)
        if j.ring16.len() < 3 || frames.get(j.b2).copied().flatten().is_none() || (j.b2 < 15 && att.values().any(|a| matches!(a, Att::Bone(b) if *b == j.b2))) {
            continue;
        }
        // Candidates are whole chunks (all sub-batches together), nearest chunk number first:
        // mirrored parts have identical data, so this keeps each side together.
        let mut cands: Vec<usize> = p.chunks.iter().map(|c| c.index).filter(|k| !att.contains_key(k)).collect();
        cands.sort();
        cands.dedup();
        cands.sort_by_key(|&k| (k as i64 - j.chunk as i64).abs());
        for k in cands {
            let hit = j.ring16.iter().all(|r| {
                p.chunks.iter().filter(|c| c.index == k).any(|c| c.verts.iter().any(|v| (0..3).all(|i| (v.pos[i] as f64 - r[i]).abs() < 1e-3)))
            });
            if hit {
                att.insert(k, Att::Bone(j.b2));
                by_bone.insert(j.b2, k);
                break;
            }
        }
    }
    for (a, b, c) in [(17usize, 18usize, 19usize), (20, 21, 22)] {
        if let (Some(&ka), Some(&kb)) = (by_bone.get(&a), by_bone.get(&b)) {
            if kb == ka + 1 && frames[c].is_some() && !att.contains_key(&(kb + 1)) && p.chunks.iter().any(|x| x.index == kb + 1) {
                att.insert(kb + 1, Att::Bone(c));
            }
        }
    }
    if let Some(l) = &lists {
        for &c in l[&0xFC].iter().chain(l[&0xFB].iter()) {
            att.entry(c as usize).or_insert(Att::Skip); // shadow / effect chunks
        }
    }

    // lift so the lowest foot vertex sits on y=0
    let mut lowest = f64::MAX;
    for (&k, a) in att.iter() {
        if let Att::Bone(b @ (3 | 9)) = a {
            if let Some(fr) = frames[*b] {
                for pc in p.chunks.iter().filter(|x| x.index == k) {
                    for v in &pc.verts {
                        lowest = lowest.min(fr.apply(v.pos.map(|x| x as f64))[1]);
                    }
                }
            }
        }
    }
    let lift = if lowest.is_finite() && lowest != f64::MAX { -lowest } else { 0.0 };
    for f in frames.iter_mut().flatten() {
        f.o[1] += lift;
    }

    // a chain node's bind frame: the bone's, moved to the attach point and down the chain hanging straight in the
    // bone's space (0x22CC38 draws node n's chunk n segments down, 0x22D0C0 places node n's vertices at its end)
    let mut chain_frames = vec![];
    let mut chains = vec![];
    for (c, &j) in recs.iter().zip(&first) {
        let Some(bf) = frames[c.bone] else { continue };
        for n in 0..c.nodes {
            let down = (n + usize::from(c.deform())) as f64 * c.seg;
            chain_frames.push((c.bone, bf.then(&Frame::at(sub(c.attach, [0.0, down, 0.0])))));
        }
        chains.push((j, c.json.clone()));
    }

    let mut parts = vec![];
    let mut skipped = 0;
    let mut top = 0.0f64;
    for c in p.chunks {
        if let Some(on) = chain_parts.get(&c.index) {
            // the chunk's chains all write their vertices into its one buffer (Tina's fringes: 9 to a chunk), drawn once
            let mut moved: Option<Part> = None;
            for &(j, rec) in on {
                let part = match rec.and_then(|i| recs.get(i)) {
                    // the moved chunk: its vertices at their nodes, the rest where the chain's bone draws it (at the
                    // attach point, 0xFFFF)
                    Some(r) => {
                        let Some(bf) = frames[r.bone] else { continue };
                        let base = p.offs.get(c.index).copied().unwrap_or(0) as u32;
                        let mut deform = moved.take().map(|m| m.deform).unwrap_or_default();
                        for (n, group) in r.verts.iter().enumerate() {
                            for (at, places) in group {
                                for &o in places {
                                    deform.insert(base + o, (NBONES + j + n, *at));
                                }
                            }
                        }
                        for &(dst, src) in &r.copies {
                            if let Some(&v) = deform.get(&(base + src)) {
                                deform.insert(base + dst, v);
                            }
                        }
                        let at = if r.draw.first() == Some(&0xFFFF) { r.attach } else { [0.0; 3] };
                        moved = Some(Part { chunk: c.clone(), bone: r.bone, frame: bf.then(&Frame::at(at)), skin: HashMap::new(), deform });
                        continue;
                    }
                    None => match chain_frames.get(j) {
                        Some(&(_, f)) => Part { chunk: c.clone(), bone: NBONES + j, frame: f, skin: HashMap::new(), deform: HashMap::new() },
                        None => continue,
                    },
                };
                for v in &part.chunk.verts {
                    top = top.max(part.frame.apply(v.pos.map(|x| x as f64))[1]);
                }
                parts.push(part);
            }
            if let Some(part) = moved {
                for v in &part.chunk.verts {
                    top = top.max(part.frame.apply(v.pos.map(|x| x as f64))[1]);
                }
                parts.push(part);
            }
            continue;
        }
        let placed = match att.get(&c.index) {
            Some(Att::Bone(b)) => frames.get(*b).copied().flatten().map(|f| (*b, f)),
            Some(Att::Prop(b, at)) => frames.get(*b).copied().flatten().map(|f| (*b, f.then(at))),
            _ => None,
        };
        match placed {
            Some((bone, frame)) => {
                for v in &c.verts {
                    top = top.max(frame.apply(v.pos.map(|x| x as f64))[1]);
                }
                let mut skin = HashMap::new();
                for j in joints.iter().filter(|j| j.chunk == c.index && j.b1 == bone && frames.get(j.b2).copied().flatten().is_some()) {
                    let base = p.offs.get(j.chunk).copied().unwrap_or(0) as u32;
                    for (wt, lst) in &j.verts {
                        for off in lst {
                            skin.insert(base + off, (j.b2, (*wt as f32 / 16.0).clamp(0.0, 1.0)));
                        }
                    }
                }
                parts.push(Part { chunk: c, bone, frame, skin, deform: HashMap::new() });
            }
            None => skipped += 1,
        }
    }
    let part_chunks = lists.as_ref().map(|l| l[&0xFE].iter().filter_map(|&c| Some((usize::from(c), u32::try_from(*p.offs.get(usize::from(c))?).ok()?))).collect()).unwrap_or_default();
    let cloths = dat_cloths(&dat, &pspd, &p.offs);
    Ok(Model { frames, parts, skipped, height: top, offsets: t, chain_frames, chains, part_chunks, costume, cloths, shadows })
}

// ---------------------------------------------------------------- animation baking
pub struct Pose {
    /// world frames per bone
    pub world: [Option<Frame>; NBONES],
    /// per motion limb (0 R arm, 1 L arm, 2 R leg, 3 L leg): target was out of reach and clamped
    pub clamped: [bool; 4],
}

fn rot_x(a: f64) -> Frame {
    let (s, c) = a.sin_cos();
    Frame { x: [1.0, 0.0, 0.0], y: [0.0, c, s], z: [0.0, -s, c], o: [0.0; 3] }
}
fn rot_y(a: f64) -> Frame {
    let (s, c) = a.sin_cos();
    Frame { x: [c, 0.0, -s], y: [0.0, 1.0, 0.0], z: [s, 0.0, c], o: [0.0; 3] }
}
fn rot_z(a: f64) -> Frame {
    let (s, c) = a.sin_cos();
    Frame { x: [c, s, 0.0], y: [-s, c, 0.0], z: [0.0, 0.0, 1.0], o: [0.0; 3] }
}
/// Motion Euler triple (x, y, z) -> Rz * Ry * Rx.
fn rot_zyx(x: f64, y: f64, z: f64) -> Frame {
    rot_z(z).then(&rot_y(y)).then(&rot_x(x))
}

/// IK limbs in game order: (upper, lower, end, parent, joint offset index, side sign).
/// Motion limb i drives IK limb i [code 0x0029f830]; side -1 negates both IK angles [0x002a2e44].
const IK_LIMBS: [(usize, usize, usize, usize, usize, f64); 4] =
    [(14, 10, 11, 0, 14, -1.0), (8, 4, 5, 0, 8, 1.0), (12, 13, 9, 2, 12, -1.0), (6, 7, 3, 2, 6, 1.0)];
/// Added to |d|^2 before sqrt in the solver [code 0x002a2d04].
const IK_EPS: f64 = 0.00097;

/// Pose builder reconstructed from the game code (docs/formats/motion.md section 12,
/// reference docs/formats/pose_ref.py). `t` = 23 skeleton offsets, `s` = 44 motion values.
/// Positions are in motion space: root y is the absolute pelvis height, the floor is y=0.
pub fn pose(t: &[V3; NBONES], s: &[f64; crate::motion::NUM_TRACKS], wings: bool) -> Pose {
    let mut w: [Option<Frame>; NBONES] = [None; NBONES];
    let body = Frame::at([s[0], s[1], s[2]]);
    // pelvis = T(root) * R(rotA); chest = pelvis * T(t0) * R(rotB); head = chest * T(t1) * R(rotC)
    let pelvis = body.then(&rot_zyx(s[3], s[4], s[5]));
    let chest = pelvis.then(&Frame::at(t[0])).then(&rot_zyx(s[6], s[7], s[8]));
    let head = chest.then(&Frame::at(t[1])).then(&rot_zyx(s[9], s[10], s[11]));
    w[2] = Some(pelvis);
    w[0] = Some(chest);
    w[1] = Some(head);
    // eyes follow the head (the game aims them procedurally)
    w[15] = Some(head.then(&Frame::at(t[15])));
    w[16] = Some(head.then(&Frame::at(t[16])));
    if wings {
        // physics-driven in game; rest offsets from the chest
        for (a, b, c) in [(17, 18, 19), (20, 21, 22)] {
            let fa = chest.then(&Frame::at(t[a]));
            let fb = fa.then(&Frame::at(t[b]));
            w[a] = Some(fa);
            w[b] = Some(fb);
            w[c] = Some(fb.then(&Frame::at(t[c])));
        }
    }
    let mut clamped = [false; 4];
    for (li, &(up, lo, en, par, j, side)) in IK_LIMBS.iter().enumerate() {
        // bone lengths: x component for arms, y component for legs
        let k = if li < 2 { 0 } else { 1 };
        let (l1, l2) = (t[lo][k].abs(), t[en][k].abs());
        let reach = l1 + l2;
        let b = 12 + 8 * li;
        let mut target = [s[0] + s[b], s[b + 1], s[2] + s[b + 2]];
        // hinge axis from the two extra angles (character-space spherical direction)
        let (a1, a2) = (s[b + 6], s[b + 7]);
        let hinge = [a1.cos() * a2.sin(), -a1.sin(), a1.cos() * a2.cos()];
        let p0 = w[par].unwrap().apply(t[j]); // shoulder / hip
        let d = sub(target, p0);
        let dsq = dot(d, d) + IK_EPS;
        let dist = dsq.sqrt();
        let (mut ta, mut tb);
        if reach < dist {
            target = add(p0, mul(d, reach / dist));
            ta = 0.0;
            tb = 0.0;
            clamped[li] = true;
        } else if IK_EPS < dist {
            let ca = (dsq + l1 * l1 - l2 * l2) / (2.0 * dist * l1);
            let cb = (dsq + l2 * l2 - l1 * l1) / (2.0 * dist * l2);
            ta = (1.0 - ca * ca).max(0.0).sqrt().atan2(ca);
            tb = (1.0 - cb * cb).max(0.0).sqrt().atan2(cb);
        } else {
            ta = std::f64::consts::FRAC_PI_2;
            tb = ta;
        }
        if side < 0.0 {
            ta = -ta;
            tb = -tb;
        }
        let z = norm(d);
        let y = norm(sub(hinge, mul(z, dot(hinge, z))));
        let x = cross(y, z);
        let upper = Frame { x, y, z, o: p0 }.then(&rot_y(ta));
        let lower = upper.then(&Frame::at([0.0, 0.0, l1])).then(&rot_y(std::f64::consts::PI - ta - tb));
        // hand / foot: absolute character-space orientation at the target
        let end = Frame::at(target).then(&rot_zyx(s[b + 3], s[b + 4], s[b + 5]));
        w[up] = Some(upper);
        w[lo] = Some(lower);
        w[en] = Some(end);
    }
    Pose { world: w, clamped }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dat_props_places() {
        // part 2 at 0x10: a type 0 prop (bas01's hat: bone 1, chunk 1, raised 0.2), a type 3 one, a type 4 held item
        let mut d = vec![0u8; 0x200];
        d[4] = 0x10;
        for (i, (t, off)) in [(0u8, 0x40u8), (0, 0x80), (4, 0xC0), (2, 0xE8), (0xFF, 0)].iter().enumerate() {
            d[0x10 + 8 * i] = *t;
            d[0x14 + 8 * i] = *off;
        }
        d[0x50..0x52].copy_from_slice(&[1, 1]);
        d[0x74..0x78].copy_from_slice(&0.2f32.to_le_bytes());
        d[0x86] = 1;
        d[0x90] = 3;
        d[0xC6] = 2;
        d[0xD0] = 11;
        d[0xD2] = 40;
        d[0xF5] = 0x40; // +0x24: Z a quarter turn
        d[0xF8..0xFC].copy_from_slice(&[0, 0xF, 1, 41]);
        let p = super::dat_props(&d);
        assert_eq!(p.iter().map(|x| (x.0, x.1)).collect::<Vec<_>>(), [(1, 1), (11, 40), (11, 41)]);
        assert!((p[0].2.o[1] - 0.2).abs() < 1e-6 && (p[1].2.x[1] - 1.0).abs() < 1e-6);
    }
    #[test]
    fn dat_patches_write_xyz() {
        // psp: table at 0x20 (1 chunk at 0x40); dat part 2 at 0x10: one 0xFC record, an entry at chunk 0 + 0x18
        let mut p = vec![0u8; 0x80];
        p[4] = 0x20;
        p[0xC] = 1;
        p[0x20] = 0x40;
        p[0x54] = 1; // y's bit 0 (kept)
        p[0x5C] = 7; // w (kept)
        let mut d = vec![0u8; 0x80];
        d[4] = 0x10;
        d[0x10] = 0xFC;
        d[0x14] = 0x20;
        d[0x18] = 0xFF;
        d[0x32] = 0x18;
        for (i, v) in [1.0f32, 2.0, 3.0].iter().enumerate() {
            d[0x40 + 4 * i..0x44 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        d[0x50..0x52].copy_from_slice(&[0xFF, 0xFF]);
        super::dat_patches(&mut p, &d);
        let f = |o: usize| u32::from_le_bytes(p[o..o + 4].try_into().unwrap());
        assert_eq!([f(0x50), f(0x54), f(0x58), f(0x5C)], [1.0f32.to_bits(), 2.0f32.to_bits() | 1, 3.0f32.to_bits(), 7]);
    }
    /// The costumes' folders and Ryu's costume 0 materials as the game loads them (ee, the m05 boot: 0x2AE8B8 loads files
    /// 0xD2 ryu00.psp and 0x62 zac01.psp; Ryu's batch 0 in RAM after 0x2371F0: z 0.5, w 0.1, colour (153, 140.25, 102,
    /// 128.01), variant 8). EXE = SLUS_200.71.
    #[test]
    fn costumes_are_the_games() {
        let Ok(exe) = std::env::var("EXE") else { return };
        let exe = super::Exe::load(std::path::Path::new(&exe)).unwrap();
        let folders = |ch| (0..5).map(|c| exe.costume_folder(ch, c).unwrap()).collect::<Vec<_>>();
        assert_eq!(folders(0), ["zac01", "zac00", "zac02", "zac03", "zac04"]);
        assert_eq!(folders(8), ["bay01", "bay00", "bay03", "bay04", "bay05"]);
        assert_eq!(exe.costume_of(4, "ryu00"), Some(0));
        let mut c = vec![crate::psp::Chunk { light: [0.0, 1.0, 128.0, 128.0, 128.0, 128.0, 51.0, 51.0, 51.0], variant: 4.0, ..Default::default() }];
        super::materials(&mut c, &exe.materials(4, 0));
        let want = [0.5, 0.1, 153.0, 140.25, 102.0, 128.01, 153.25, 127.5, 127.24];
        assert!(c[0].light.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.01), "{:?}", c[0].light);
        assert_eq!(c[0].variant, 8.0);
    }

    /// Prints posed frames for cross-checking against docs/formats/pose_ref.py (MOT_FILE + EXE).
    #[test]
    fn chains_sharing_a_chunk_draw_it_once() {
        // tin00 (TIN00_DIR its folder): 9 fringe chains a forearm write into one chunk; each batch of it is drawn once
        let (Ok(exe), Ok(dir)) = (std::env::var("EXE"), std::env::var("TIN00_DIR")) else { return };
        let exe = super::Exe::load(std::path::Path::new(&exe)).unwrap();
        let m = super::assemble(&exe, std::path::Path::new(&dir)).unwrap();
        let mut batches: Vec<_> = m.parts.iter().filter(|p| !p.deform.is_empty()).map(|p| (p.chunk.index, p.chunk.sub)).collect();
        let n = batches.len();
        batches.sort();
        batches.dedup();
        assert_eq!((batches.len(), n), (n, 42));
    }

    #[test]
    fn pose_crosscheck() {
        let (Ok(mot), Ok(exe)) = (std::env::var("MOT_FILE"), std::env::var("EXE")) else { return };
        let exe = super::Exe::load(std::path::Path::new(&exe)).unwrap();
        let t = exe.skeleton_offsets(5).unwrap();
        let d = std::fs::read(mot).unwrap();
        for (slot, off) in crate::motion::table(&d, false).iter().take(4) {
            let m = crate::motion::Motion::parse(&d, *off).unwrap();
            let p = super::pose(&t, &m.sample(&d, m.frames / 3), false);
            for b in [2usize, 0, 1, 14, 10, 11, 6, 7, 3] {
                let f = p.world[b].unwrap();
                println!("XP {slot} {b} {:.5} {:.5} {:.5} {:.5} {:.5} {:.5}", f.o[0], f.o[1], f.o[2], f.x[0], f.x[1], f.y[2]);
            }
        }
    }
}
