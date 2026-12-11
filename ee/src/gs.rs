//! GIF/VIF capture and the small GS register interpreter of menu_ref.py (GS, vif_direct, to_record,
//! to_display), producing the same 2D draw records as work/menu/menu.json.

use crate::FxMap;
use crate::json::{round4, Js};

/// Upload source resolved to a loaded file (menu_ref.Machine.owner): path index and tgs image ordinal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Owner {
    pub file: u32,
    pub img: Option<i32>,
}

#[derive(Clone, Copy, Debug)]
pub struct Vtx {
    pub x: f64,
    pub y: f64,
    pub uv: (f64, f64),
    pub st: (f64, f64),
    pub q: f64,
    pub rgba: [u8; 4],
    pub z: u64,
}

#[derive(Clone, Debug)]
pub struct Prim {
    pub typ: u32,
    pub prim: u32,
    pub v: Vec<Vtx>,
    pub path: u8,
    pub tex0: Option<u64>,
    pub alpha: Option<u64>,
    pub test: Option<u64>,
    pub tex1: Option<u64>,
    pub scissor: Option<u64>,
}

pub struct Gs {
    pub r: Vec<Option<u64>>,
    pub prim: u32,
    pub q: f64,
    pub rgba: [u8; 4],
    pub uv: (f64, f64),
    pub st: (f64, f64),
    pub verts: Vec<Vtx>,
    pub out: Vec<Prim>,
    /// DBP of an upload -> owner of its source (None when not traced to a file)
    pub vram: FxMap<u32, Option<Owner>>,
    pub xyoff: [(f64, f64); 2],
    pub path: u8,
}

#[inline]
fn f32b(x: u64) -> f64 {
    f32::from_bits(x as u32) as f64
}

impl Default for Gs {
    fn default() -> Self {
        Gs::new()
    }
}

impl Gs {
    pub fn new() -> Gs {
        Gs {
            r: vec![None; 256],
            prim: 0,
            q: 1.0,
            rgba: [128; 4],
            uv: (0.0, 0.0),
            st: (0.0, 0.0),
            verts: Vec::new(),
            out: Vec::new(),
            vram: FxMap::default(),
            xyoff: [(0.0, 0.0); 2],
            path: 3,
        }
    }

    fn write(&mut self, addr: u32, v: u64) {
        match addr {
            0x00 => {
                self.prim = (v & 0x7ff) as u32;
                self.verts.clear();
            }
            0x01 => {
                self.rgba = [v as u8, (v >> 8) as u8, (v >> 16) as u8, (v >> 24) as u8];
                self.q = f32b(v >> 32);
            }
            0x02 => self.st = (f32b(v), f32b(v >> 32)),
            0x03 => self.uv = ((v & 0x3fff) as f64 / 16.0, ((v >> 16) & 0x3fff) as f64 / 16.0),
            0x04 | 0x05 | 0x0c | 0x0d => {
                let z = (v >> 32) & if addr == 0x04 || addr == 0x0c { 0xff_ffff } else { 0xffff_ffff };
                self.vertex((v & 0xffff) as f64 / 16.0, ((v >> 16) & 0xffff) as f64 / 16.0, addr == 0x04 || addr == 0x05, z);
            }
            _ => {
                self.r[addr as usize & 0xff] = Some(v);
                if addr == 0x18 || addr == 0x19 {
                    self.xyoff[(addr - 0x18) as usize] = ((v & 0xffff) as f64 / 16.0, ((v >> 32) & 0xffff) as f64 / 16.0);
                }
            }
        }
    }

    fn packed(&mut self, reg: u32, a: u64, b: u64) {
        match reg {
            0x1 => self.rgba = [a as u8, (a >> 32) as u8, b as u8, (b >> 32) as u8],
            0x2 => {
                self.st = (f32b(a), f32b(a >> 32));
                self.q = f32b(b);
            }
            0x3 => self.uv = ((a & 0x3fff) as f64 / 16.0, ((a >> 32) & 0x3fff) as f64 / 16.0),
            0x4 | 0x5 => {
                let z = if reg == 0x4 { (b >> 4) & 0xff_ffff } else { b & 0xffff_ffff };
                self.vertex((a & 0xffff) as f64 / 16.0, ((a >> 32) & 0xffff) as f64 / 16.0, (b >> 47) & 1 == 0, z);
            }
            0xe => self.write((b & 0xff) as u32, a),
            0xf => {}
            _ => self.write(reg, a),
        }
    }

    fn vertex(&mut self, x: f64, y: f64, kick: bool, z: u64) {
        let p = self.prim;
        let typ = p & 7;
        let (ox, oy) = self.xyoff[((p >> 9) & 1) as usize];
        let (ox, oy) = (ox.trunc(), oy.trunc());
        self.verts.push(Vtx { x: x - ox, y: y - oy, uv: self.uv, st: self.st, q: self.q, rgba: self.rgba, z });
        let need = match typ {
            0 => 1,
            1 | 2 | 6 => 2,
            3..=5 => 3,
            _ => 1,
        };
        if self.verts.len() >= need {
            if kick {
                let vs = self.verts[self.verts.len() - need..].to_vec();
                self.emit(typ, vs);
            }
            match typ {
                0 | 1 | 3 | 6 | 7 => self.verts.clear(),
                2 => {
                    let l = *self.verts.last().unwrap();
                    self.verts = vec![l];
                }
                4 => {
                    let n = self.verts.len();
                    self.verts = self.verts[n - 2..].to_vec();
                }
                _ => {
                    let f = self.verts[0];
                    let l = *self.verts.last().unwrap();
                    self.verts = vec![f, l];
                }
            }
        }
    }

    fn emit(&mut self, typ: u32, v: Vec<Vtx>) {
        let p = self.prim;
        let ctx = ((p >> 9) & 1) as usize;
        let r = &self.r;
        self.out.push(Prim {
            typ,
            prim: p,
            v,
            path: self.path,
            tex0: r[0x06 + ctx],
            alpha: r[0x42 + ctx],
            test: r[0x47 + ctx],
            tex1: r[0x14 + ctx],
            scissor: r[0x40 + ctx],
        });
    }

    fn image(&mut self, src: Option<u32>, resolve: &dyn Fn(u32) -> Option<Owner>) {
        let bb = self.r[0x50].unwrap_or(0);
        let dbp = ((bb >> 32) & 0x3fff) as u32;
        self.vram.insert(dbp, src.and_then(resolve));
    }

    /// One GIF stream made of (ram address, bytes) segments.
    pub fn feed(&mut self, segs: &[(Option<u32>, &[u8])], resolve: &dyn Fn(u32) -> Option<Owner>) {
        let joined: Vec<u8>;
        let data: &[u8] = if segs.len() == 1 {
            segs[0].1
        } else {
            joined = segs.iter().flat_map(|s| s.1.iter().copied()).collect();
            &joined
        };
        let addr_of = |o: usize| -> Option<u32> {
            let mut s = 0usize;
            for (a, b) in segs {
                if s <= o && o < s + b.len() {
                    return a.map(|a| a.wrapping_add((o - s) as u32));
                }
                s += b.len();
            }
            None
        };
        let q = |o: usize| u64::from_le_bytes(data[o..o + 8].try_into().unwrap());
        let l = data.len();
        let mut o = 0usize;
        while o + 16 <= l {
            let (lo, hi) = (q(o), q(o + 8));
            let tag_o = o;
            o += 16;
            let nloop = (lo & 0x7fff) as usize;
            let pre = (lo >> 46) & 1 != 0;
            let prim = (lo >> 47) & 0x7ff;
            let flg = (lo >> 58) & 3;
            let mut nreg = ((lo >> 60) & 15) as usize;
            if nreg == 0 {
                nreg = 16;
            }
            let regs: Vec<u32> = (0..nreg).map(|i| ((hi >> (4 * i)) & 15) as u32).collect();
            if flg == 0 {
                if pre {
                    self.write(0, prim);
                }
                for _ in 0..nloop {
                    for &rg in &regs {
                        if o + 16 > l {
                            return;
                        }
                        let (a, b) = (q(o), q(o + 8));
                        o += 16;
                        self.packed(rg, a, b);
                    }
                }
            } else if flg == 1 {
                if pre {
                    self.write(0, prim);
                }
                let n = nloop * nreg;
                if o + 8 * n > l {
                    return;
                }
                for i in 0..n {
                    let rg = regs[i % nreg];
                    if rg != 0xe && rg != 0xf {
                        self.write(rg, q(o + 8 * i));
                    }
                }
                o = (o + 8 * n + 15) & !15;
            } else {
                self.image(addr_of(tag_o), resolve);
                o += 16 * nloop;
            }
        }
    }
}

// ------------------------------------------------------------------------------------------- VIF1
fn unpack_words(cmd: u32, num: u32, wl: u32, cl: u32) -> usize {
    let (vl, vn) = (cmd & 3, (cmd >> 2) & 3);
    let num = if num == 0 { 256 } else { num };
    let n = if wl > cl { cl * (num / wl) + (num % wl).min(cl) } else { num };
    ((n * (vn + 1) * (32 >> vl) + 31) / 32) as usize
}

/// VIF1 word stream [(value, ram address)] -> GIF segments carried by DIRECT/DIRECTHL.
pub fn vif_direct(words: &[(u32, Option<u32>)]) -> Vec<(Option<u32>, Vec<u8>)> {
    let mut out = Vec::new();
    let (mut wl, mut cl) = (1u32, 1u32);
    let mut i = 0usize;
    let n = words.len();
    while i < n {
        let w = words[i].0;
        let (cmd, imm, num) = ((w >> 24) & 0x7f, w & 0xffff, (w >> 16) & 0xff);
        i += 1;
        match cmd {
            0x01 => {
                wl = (imm >> 8) & 0xff;
                cl = imm & 0xff;
            }
            0x20 => i += 1,
            0x30 | 0x31 => i += 4,
            0x4a => i += (i & 1) + 2 * (if num == 0 { 256 } else { num as usize }),
            0x50 | 0x51 => {
                i = (i + 3) & !3;
                let cnt = 4 * if imm == 0 { 65536 } else { imm as usize };
                let blk = &words[i.min(n)..(i + cnt).min(n)];
                let mut b = Vec::with_capacity(blk.len() * 4);
                for (x, _) in blk {
                    b.extend_from_slice(&x.to_le_bytes());
                }
                out.push((blk.first().and_then(|x| x.1), b));
                i += cnt;
            }
            c if c >= 0x60 => i += unpack_words(cmd, num, wl, cl),
            _ => {}
        }
    }
    out
}

// ------------------------------------------------------------------------------------------- records
fn sheet_name(path: &str) -> &str {
    path.strip_suffix("/sprite.tgs").unwrap_or(path)
}

fn blend_name(k: (u64, u64, u64, u64)) -> String {
    match k {
        (0, 1, 0, 1) => "alpha".into(),
        (0, 2, 0, 1) => "add".into(),
        (2, 0, 0, 1) => "subtract".into(),
        (0, 1, 2, 1) => "alpha_fix".into(),
        (0, 2, 2, 1) => "add_fix".into(),
        _ => format!("abcd{}{}{}{}", k.0, k.1, k.2, k.3),
    }
}

/// to_record + to_display of one primitive, written as a JSON object (Python key order).
pub fn write_record(js: &mut Js, p: &Prim, gs: &Gs, paths: &[String]) {
    let typ = p.typ;
    let prim = p.prim;
    let tex0 = p.tex0.unwrap_or(0);
    let vs = &p.v;
    js.sep();
    js.raw("{");
    if typ == 6 {
        js.key("rect");
        js.raw("[");
        for (k, v) in [vs[0].x, vs[0].y * 2.0, vs[1].x, vs[1].y * 2.0].iter().enumerate() {
            if k > 0 {
                js.raw(",");
            }
            js.f64(round4(*v));
        }
        js.raw("]");
    } else {
        js.key("prim");
        js.str(match typ {
            0 => "point",
            1 => "line",
            2 => "linestrip",
            3 => "tri",
            4 => "tristrip",
            5 => "trifan",
            _ => "7",
        });
        js.key("verts");
        js.raw("[");
        for (k, v) in vs.iter().enumerate() {
            if k > 0 {
                js.raw(",");
            }
            js.raw("[");
            js.f64(round4(v.x));
            js.raw(",");
            js.f64(round4(v.y * 2.0));
            js.raw("]");
        }
        js.raw("]");
        js.key("vrgba");
        js.raw("[");
        for (k, v) in vs.iter().enumerate() {
            if k > 0 {
                js.raw(",");
            }
            js.raw(&format!("[{},{},{},{}]", v.rgba[0], v.rgba[1], v.rgba[2], v.rgba[3]));
        }
        js.raw("]");
    }
    if (prim >> 4) & 1 != 0 {
        let tw = (1u64 << ((tex0 >> 26) & 15)) as f64;
        let th = (1u64 << ((tex0 >> 30) & 15)) as f64;
        let uvs: Vec<(f64, f64)> = if (prim >> 8) & 1 != 0 {
            vs.iter().map(|v| v.uv).collect()
        } else {
            vs.iter()
                .map(|v| {
                    let q = if v.q == 0.0 { 1.0 } else { v.q };
                    (v.st.0 / q * tw, v.st.1 / q * th)
                })
                .collect()
        };
        if typ == 6 {
            js.key("uv");
            js.raw("[");
            for (k, v) in [uvs[0].0, uvs[0].1, uvs[1].0, uvs[1].1].iter().enumerate() {
                if k > 0 {
                    js.raw(",");
                }
                js.f64(round4(*v));
            }
            js.raw("]");
        } else {
            js.key("vuv");
            js.raw("[");
            for (k, u) in uvs.iter().enumerate() {
                if k > 0 {
                    js.raw(",");
                }
                js.raw("[");
                js.f64(round4(u.0));
                js.raw(",");
                js.f64(round4(u.1));
                js.raw("]");
            }
            js.raw("]");
        }
        let own = gs.vram.get(&((tex0 & 0x3fff) as u32)).copied().flatten();
        js.key("sheet");
        match own {
            Some(o) => js.str(sheet_name(&paths[o.file as usize])),
            None => js.null(),
        }
        js.key("image");
        match own.and_then(|o| o.img) {
            Some(i) => js.int(i as i64),
            None => js.null(),
        }
        if own.is_none() {
            js.key("tbp");
            js.int((tex0 & 0x3fff) as i64);
            js.key("psm");
            js.int(((tex0 >> 20) & 0x3f) as i64);
            js.key("cbp");
            js.int(((tex0 >> 37) & 0x3fff) as i64);
        }
        if matches!((tex0 >> 20) & 0x3f, 0x13 | 0x14 | 0x1b | 0x24 | 0x2c) {
            let co = gs.vram.get(&(((tex0 >> 37) & 0x3fff) as u32)).copied().flatten();
            if let (Some(co), Some(own)) = (co, own) {
                if co.file != own.file || co.img != own.img {
                    js.key("clut");
                    js.raw("{");
                    js.key("sheet");
                    js.str(sheet_name(&paths[co.file as usize]));
                    js.key("image");
                    match co.img {
                        Some(i) => js.int(i as i64),
                        None => js.null(),
                    }
                    js.raw("}");
                }
            }
        }
        js.key("tfx");
        js.str(["modulate", "decal", "highlight", "highlight2"][((tex0 >> 35) & 3) as usize]);
        js.key("tcc");
        js.int(((tex0 >> 34) & 1) as i64);
        js.key("filter");
        js.str(if p.tex1.is_some_and(|t| t != 0 && (t >> 5) & 1 != 0) { "linear" } else { "nearest" });
    }
    let last = vs.last().unwrap();
    js.key("rgba");
    js.raw(&format!("[{},{},{},{}]", last.rgba[0], last.rgba[1], last.rgba[2], last.rgba[3]));
    js.key("blend");
    if (prim >> 6) & 1 != 0 {
        let a = p.alpha.unwrap_or(0);
        let k = (a & 3, (a >> 2) & 3, (a >> 4) & 3, (a >> 6) & 3);
        js.str(&blend_name(k));
        if k.2 == 2 {
            js.key("fix");
            js.int(((a >> 32) & 0xff) as i64);
        }
    } else {
        js.str("none");
    }
    if let Some(sc) = p.scissor {
        let s = [sc & 0x7ff, (sc >> 32) & 0x7ff, ((sc >> 16) & 0x7ff) + 1, ((sc >> 48) & 0x7ff) + 1];
        if s != [0, 0, 640, 224] {
            js.key("scissor");
            js.raw(&format!("[{},{},{},{}]", s[0], s[1] * 2, s[2], s[3] * 2));
        }
    }
    if let Some(t) = p.test {
        if t & 1 != 0 {
            js.key("atest");
            js.raw(&format!("{{\"method\":{},\"ref\":{},\"fail\":{}}}", (t >> 1) & 7, (t >> 4) & 0xff, (t >> 12) & 3));
        }
        if (t >> 16) & 1 != 0 && (t >> 17) & 3 != 1 {
            js.key("ztest");
            js.str(["never", "always", "gequal", "greater"][((t >> 17) & 3) as usize]);
            js.key("z");
            js.int(last.z as i64);
        }
    }
    if p.path == 2 {
        js.key("path");
        js.int(2);
    }
    js.raw("}");
}
