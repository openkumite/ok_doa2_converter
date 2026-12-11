//! R5900 (EE) interpreter: faithful port of docs/formats/ee_emu.py CPU plus the menu_ref.CPU extensions
//! (VCALLMS/VCALLMSR skipped and counted, MTSAB/MTSAH, QFSRV, lane-wise MMI0/MMI1 ops).
//!
//! Floating point follows the Python reference exactly: values are combined in f64 (Python floats) and
//! rounded to f32 with clamping (`fr`: NaN -> FLT_MAX, +-inf -> +-FLT_MAX) where the reference rounds.
//! Instructions are decoded once per pc into `Ins` (a decoded-instruction cache that, like the reference,
//! is never invalidated).  Hooked addresses decode to `Op::Hook`.

use crate::FxMap;
use crate::mem::Mem;

pub const GP: u64 = 0x0067_f570;
const FLT_MAX: f64 = f32::MAX as f64;

#[inline]
pub fn fr(x: f64) -> f32 {
    if x.is_nan() || x > FLT_MAX {
        f32::MAX
    } else if x < -FLT_MAX {
        -f32::MAX
    } else {
        x as f32
    }
}
#[inline]
pub fn f2b(x: f64) -> u32 {
    fr(x).to_bits()
}
#[inline]
pub fn f2b32(x: f32) -> u32 {
    fr(x as f64).to_bits()
}
#[inline]
pub fn b2f(b: u32) -> f64 {
    f32::from_bits(b) as f64
}
#[inline]
pub fn b2f32(b: u32) -> f32 {
    f32::from_bits(b)
}
#[inline]
fn sx32(v: u64) -> u64 {
    v as u32 as i32 as i64 as u64
}
#[inline]
fn sx32i(v: i64) -> u64 {
    v as u32 as i32 as i64 as u64
}
/// Python max(a, b) / min(a, b) on floats (first argument kept unless the second compares greater/less).
#[inline]
fn pymax(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}
#[inline]
fn pymin(a: f64, b: f64) -> f64 {
    if b < a { b } else { a }
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Op {
    #[default]
    Undecoded,
    Hook,
    Invalid,
    Nop,
    Bltz,
    Bgez,
    J,
    Jal,
    Beq,
    Bne,
    Blez,
    Bgtz,
    Jr,
    Jalr,
    Bc1,
    Bc2,
    Mtsab,
    Mtsah,
    Addiu,
    Daddiu,
    Slti,
    Sltiu,
    Andi,
    Ori,
    Xori,
    Lui,
    Lb,
    Lh,
    Lw,
    Lbu,
    Lhu,
    Lwu,
    Ld,
    Sb,
    Sh,
    Sw,
    Sd,
    Lq,
    Sq,
    Lwl,
    Lwr,
    Ldl,
    Ldr,
    Swl,
    Swr,
    Sdl,
    Sdr,
    Lwc1,
    Swc1,
    Lqc2,
    Sqc2,
    Sll,
    Srl,
    Sra,
    Sllv,
    Srlv,
    Srav,
    Movz,
    Movn,
    Mfhi,
    Mthi,
    Mflo,
    Mtlo,
    Mfsa,
    Mtsa,
    Dsllv,
    Dsrlv,
    Dsrav,
    Mult,
    Multu,
    Div,
    Divu,
    Addu,
    Subu,
    And,
    Or,
    Xor,
    Nor,
    Slt,
    Sltu,
    Daddu,
    Dsubu,
    Dsll,
    Dsrl,
    Dsra,
    Dsll32,
    Dsrl32,
    Dsra32,
    Mfc0,
    Mfc1,
    Mtc1,
    Cfc1,
    CvtSW,
    FAdd,
    FSub,
    FMul,
    FDiv,
    FSqrt,
    FAbs,
    FMov,
    FNeg,
    FRsqrt,
    FAdda,
    FSuba,
    FMula,
    FMadd,
    FMsub,
    FMadda,
    FMsuba,
    CvtWS,
    FMax,
    FMin,
    FCF,
    FCEq,
    FCLt,
    FCLe,
    Qmfc2,
    Qmtc2,
    Cfc2,
    Ctc2,
    VBc,
    VQI,
    VBin,
    VOpmsub,
    VIadd,
    VIsub,
    VIaddi,
    VIand,
    VIor,
    Vcallms,
    VAccBc,
    VItof,
    VFtoi,
    VAcc,
    VAbs,
    VOpmula,
    VMove,
    VMr32,
    VLqi,
    VSqi,
    VSqd,
    VMemErr,
    VDiv,
    VSqrt,
    VRsqrt,
    VMtir,
    VMfir,
    VRnext,
    Mult1,
    Multu1,
    Div1,
    Divu1,
    Madd,
    Madd1,
    Mfhi1,
    Mflo1,
    Mthi1,
    Mtlo1,
    Plzcw,
    Paddw,
    Psubw,
    Pextlw,
    Pextlh,
    Pextlb,
    Pextuw,
    Pcpyld,
    Pand,
    Pxor,
    Pmfhi,
    Pmflo,
    Por,
    Pnor,
    Pcpyud,
    Pcpyh,
    Pmthi,
    Pmtlo,
    Pmfhl,
    Qfsrv,
    Lane,
}

/// Decoded instruction.  Integer ops: a = rs, b = rt, c = rd, d = sa, imm = sign-extended immediate or
/// branch target.  VU ops: a = fs, b = ft, c = fd, d = dest mask (bit i = lane i), imm = sub-op data.
#[derive(Clone, Copy, Default, Debug)]
pub struct Ins {
    pub op: Op,
    pub a: u8,
    pub b: u8,
    pub c: u8,
    pub d: u8,
    pub imm: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flow {
    Next,
    /// jump to target after the delay slot
    Br(u32),
    /// branch-likely not taken: skip the delay slot
    Skip(u32),
    Err,
}

// lane-op kinds (menu_ref.CPU._LANE)
const L_ADD: u32 = 0;
const L_SUB: u32 = 1;
const L_CGT: u32 = 2;
const L_CEQ: u32 = 3;
const L_MAX: u32 = 4;
const L_MIN: u32 = 5;
const L_ABS: u32 = 6;
const L_ADDS: u32 = 7;
const L_SUBS: u32 = 8;
const L_ADDU: u32 = 9;
const L_SUBU: u32 = 10;

fn lane_kind(f: u32, sa: u32) -> Option<(u32, u8)> {
    Some(match (f, sa) {
        (0x08, 0x02) => (L_CGT, 32),
        (0x08, 0x03) => (L_MAX, 32),
        (0x08, 0x04) => (L_ADD, 16),
        (0x08, 0x05) => (L_SUB, 16),
        (0x08, 0x06) => (L_CGT, 16),
        (0x08, 0x07) => (L_MAX, 16),
        (0x08, 0x08) => (L_ADD, 8),
        (0x08, 0x09) => (L_SUB, 8),
        (0x08, 0x0a) => (L_CGT, 8),
        (0x08, 0x10) => (L_ADDS, 32),
        (0x08, 0x11) => (L_SUBS, 32),
        (0x08, 0x14) => (L_ADDS, 16),
        (0x08, 0x15) => (L_SUBS, 16),
        (0x08, 0x18) => (L_ADDS, 8),
        (0x08, 0x19) => (L_SUBS, 8),
        (0x28, 0x01) => (L_ABS, 32),
        (0x28, 0x02) => (L_CEQ, 32),
        (0x28, 0x03) => (L_MIN, 32),
        (0x28, 0x05) => (L_ABS, 16),
        (0x28, 0x06) => (L_CEQ, 16),
        (0x28, 0x07) => (L_MIN, 16),
        (0x28, 0x0a) => (L_CEQ, 8),
        (0x28, 0x10) => (L_ADDU, 32),
        (0x28, 0x11) => (L_SUBU, 32),
        (0x28, 0x14) => (L_ADDU, 16),
        (0x28, 0x15) => (L_SUBU, 16),
        (0x28, 0x18) => (L_ADDU, 8),
        (0x28, 0x19) => (L_SUBU, 8),
        _ => return None,
    })
}

const PAGE_BITS: u32 = 12;
const NPAGES: usize = (crate::mem::RAM_SIZE >> PAGE_BITS) as usize;

pub struct Cpu {
    pub m: Mem,
    pub r: [u64; 32],
    pub rh: [u64; 32],
    pub hi: u64,
    pub lo: u64,
    pub hi1: u64,
    pub lo1: u64,
    pub sa: u64,
    pub f: [u32; 32],
    pub facc: f32,
    pub fcc: bool,
    pub vf: [[f32; 4]; 32],
    pub vi: [u32; 32],
    pub acc: [f32; 4],
    pub q: f32,
    pub i: f32,
    pub pc: u32,
    pub cop0count: u64,
    pub vcall: u64,
    pub err: String,
    pages: Vec<Option<Box<[Ins]>>>,
    other: FxMap<u32, Ins>,
    /// pc -> hook index (checked once, when a pc is first decoded for the main path)
    pub hookmap: FxMap<u32, u32>,
    /// loads and stores (offset | 1 << 31) in LO..HI counted by (pc, offset) (`doa2conv game --watch`)
    pub watch: Option<(u32, u32)>,
    pub reads: FxMap<(u32, u32), u32>,
    /// each run of a pc of `trace.0`: the pc, registers `trace.1` and RAM bytes `trace.2` (address, count) as hex
    /// (`doa2conv game --trace`)
    pub trace: Option<(crate::FxSet<u32>, Vec<usize>, Vec<(u32, u32)>)>,
    pub traced: Vec<String>,
}

impl Cpu {
    pub fn new(m: Mem) -> Cpu {
        let mut c = Cpu {
            m,
            r: [0; 32],
            rh: [0; 32],
            hi: 0,
            lo: 0,
            hi1: 0,
            lo1: 0,
            sa: 0,
            f: [0; 32],
            facc: 0.0,
            fcc: false,
            vf: [[0.0; 4]; 32],
            vi: [0; 32],
            acc: [0.0; 4],
            q: 0.0,
            i: 0.0,
            pc: 0,
            cop0count: 0,
            vcall: 0,
            err: String::new(),
            pages: (0..NPAGES).map(|_| None).collect(),
            other: FxMap::default(),
            watch: None,
            reads: FxMap::default(),
            trace: None,
            traced: Vec::new(),
            hookmap: FxMap::default(),
        };
        c.vf[0] = [0.0, 0.0, 0.0, 1.0];
        c.r[28] = GP;
        c
    }

    /// Drop every decoded instruction (after a state load, like a fresh Python Machine).
    pub fn clear_cache(&mut self) {
        for p in self.pages.iter_mut() {
            *p = None;
        }
        self.other.clear();
    }

    #[inline]
    pub fn gr(&self, i: usize) -> u64 {
        self.r[i]
    }
    #[inline]
    pub fn sr(&mut self, i: usize, v: u64) {
        if i != 0 {
            self.r[i] = v;
        }
    }
    #[inline]
    fn sr128(&mut self, i: usize, v: u128) {
        if i != 0 {
            self.r[i] = v as u64;
            self.rh[i] = (v >> 64) as u64;
        }
    }
    #[inline]
    fn g128(&self, i: usize) -> u128 {
        (self.r[i] as u128) | ((self.rh[i] as u128) << 64)
    }
    #[inline]
    fn ff(&self, i: usize) -> f64 {
        b2f(self.f[i])
    }
    #[inline]
    fn sf(&mut self, i: usize, x: f64) {
        self.f[i] = f2b(x);
    }

    /// Main-path fetch: decoded and cached, hooks resolved.
    #[inline(always)]
    pub fn fetch(&mut self, pc: u32) -> Ins {
        if (pc as usize) < crate::mem::RAM_SIZE {
            let pg = (pc >> PAGE_BITS) as usize;
            let k = ((pc >> 2) & ((1 << (PAGE_BITS - 2)) - 1)) as usize;
            if let Some(p) = &self.pages[pg] {
                let ins = p[k];
                if ins.op != Op::Undecoded {
                    return ins;
                }
            }
            let ins = self.decode_hooked(pc);
            let p = self.pages[pg].get_or_insert_with(|| vec![Ins::default(); 1 << (PAGE_BITS - 2)].into_boxed_slice());
            p[k] = ins;
            ins
        } else {
            if let Some(i) = self.other.get(&pc) {
                return *i;
            }
            let ins = self.decode_hooked(pc);
            self.other.insert(pc, ins);
            ins
        }
    }

    /// Delay-slot fetch: hooks are not consulted.
    #[inline]
    pub fn fetch_delay(&mut self, pc: u32) -> Ins {
        let ins = self.fetch(pc);
        if ins.op == Op::Hook { self.decode(pc) } else { ins }
    }

    fn decode_hooked(&self, pc: u32) -> Ins {
        if let Some(&h) = self.hookmap.get(&pc) {
            return Ins { op: Op::Hook, imm: h, ..Default::default() };
        }
        self.decode(pc)
    }

    // ================================================================== decoder
    pub fn decode(&self, pc: u32) -> Ins {
        let w = self.m.rd32(pc);
        let op = w >> 26;
        let rs = ((w >> 21) & 31) as u8;
        let rt = ((w >> 16) & 31) as u8;
        let rd = ((w >> 11) & 31) as u8;
        let sa = ((w >> 6) & 31) as u8;
        let fnc = w & 63;
        let imm = w & 0xffff;
        let si = imm as u16 as i16 as i32 as u32;
        let mk = |op: Op, a: u8, b: u8, c: u8, d: u8, imm: u32| Ins { op, a, b, c, d, imm };
        let inv = Ins { op: Op::Invalid, imm: w, ..Default::default() };
        // menu_ref.CPU.decode extensions first
        if op == 1 && (rt == 0x18 || rt == 0x19) {
            return mk(if rt == 0x18 { Op::Mtsab } else { Op::Mtsah }, rs, 0, 0, 0, imm);
        }
        if op == 0x1c && fnc == 0x28 && sa == 0x1b {
            return mk(Op::Qfsrv, rs, rt, rd, 0, 0);
        }
        if op == 0x1c && (fnc == 0x08 || fnc == 0x28) {
            if let Some((k, bits)) = lane_kind(fnc, sa as u32) {
                return mk(Op::Lane, rs, rt, rd, bits, k);
            }
        }
        if w == 0 {
            return mk(Op::Nop, 0, 0, 0, 0, 0);
        }
        let btgt = pc.wrapping_add(4).wrapping_add(si.wrapping_mul(4));
        match op {
            0 => return self.dec_special(w, rs, rt, rd, sa, fnc),
            1 => {
                let likely = (rt & 2 != 0) as u8;
                let link = ((rt & 0x10 != 0) as u8) << 1;
                return match rt {
                    0 | 2 | 0x10 | 0x12 => mk(Op::Bltz, rs, 0, 0, likely | link, btgt),
                    1 | 3 | 0x11 | 0x13 => mk(Op::Bgez, rs, 0, 0, likely | link, btgt),
                    _ => inv,
                };
            }
            2 | 3 => {
                let tgt = (pc.wrapping_add(4) & 0xf000_0000) | ((w & 0x3ff_ffff) << 2);
                return mk(if op == 3 { Op::Jal } else { Op::J }, 0, 0, 0, 0, tgt);
            }
            4..=7 | 0x14..=0x17 => {
                let likely = (op >= 0x14) as u8;
                let o = [Op::Beq, Op::Bne, Op::Blez, Op::Bgtz][(op & 3) as usize];
                return mk(o, rs, rt, 0, likely, btgt);
            }
            8 | 9 => return mk(Op::Addiu, rs, rt, 0, 0, si),
            0x18 | 0x19 => return mk(Op::Daddiu, rs, rt, 0, 0, si),
            0xa => return mk(Op::Slti, rs, rt, 0, 0, si),
            0xb => return mk(Op::Sltiu, rs, rt, 0, 0, si),
            0xc => return mk(Op::Andi, rs, rt, 0, 0, imm),
            0xd => return mk(Op::Ori, rs, rt, 0, 0, imm),
            0xe => return mk(Op::Xori, rs, rt, 0, 0, imm),
            0xf => return mk(Op::Lui, rs, rt, 0, 0, imm << 16),
            _ => {}
        }
        let ls = |o: Op| mk(o, rs, rt, 0, 0, si);
        match op {
            0x20 => ls(Op::Lb),
            0x21 => ls(Op::Lh),
            0x23 => ls(Op::Lw),
            0x24 => ls(Op::Lbu),
            0x25 => ls(Op::Lhu),
            0x27 => ls(Op::Lwu),
            0x37 => ls(Op::Ld),
            0x28 => ls(Op::Sb),
            0x29 => ls(Op::Sh),
            0x2b => ls(Op::Sw),
            0x3f => ls(Op::Sd),
            0x1e => ls(Op::Lq),
            0x1f => ls(Op::Sq),
            0x22 => ls(Op::Lwl),
            0x26 => ls(Op::Lwr),
            0x1a => ls(Op::Ldl),
            0x1b => ls(Op::Ldr),
            0x2a => ls(Op::Swl),
            0x2e => ls(Op::Swr),
            0x2c => ls(Op::Sdl),
            0x2d => ls(Op::Sdr),
            0x31 => ls(Op::Lwc1),
            0x39 => ls(Op::Swc1),
            0x36 => ls(Op::Lqc2),
            0x3e => ls(Op::Sqc2),
            0x2f | 0x33 => mk(Op::Nop, 0, 0, 0, 0, 0),
            0x10 => {
                if rs == 0 { mk(Op::Mfc0, 0, rt, rd, 0, 0) } else { mk(Op::Nop, 0, 0, 0, 0, 0) }
            }
            0x11 => self.dec_cop1(w, rs, rt, rd, sa, fnc, btgt),
            0x12 => self.dec_cop2(w, rs, rt, rd, btgt),
            0x1c => self.dec_mmi(w, rs, rt, rd, sa, fnc),
            _ => inv,
        }
    }

    fn dec_special(&self, w: u32, rs: u8, rt: u8, rd: u8, sa: u8, f: u32) -> Ins {
        let o = match f {
            0 => Op::Sll,
            2 => Op::Srl,
            3 => Op::Sra,
            4 => Op::Sllv,
            6 => Op::Srlv,
            7 => Op::Srav,
            8 => Op::Jr,
            9 => Op::Jalr,
            0xa => Op::Movz,
            0xb => Op::Movn,
            0xc | 0xd | 0xf => Op::Nop,
            0x10 => Op::Mfhi,
            0x11 => Op::Mthi,
            0x12 => Op::Mflo,
            0x13 => Op::Mtlo,
            0x28 => Op::Mfsa,
            0x29 => Op::Mtsa,
            0x14 => Op::Dsllv,
            0x16 => Op::Dsrlv,
            0x17 => Op::Dsrav,
            0x18 => Op::Mult,
            0x19 => Op::Multu,
            0x1a => Op::Div,
            0x1b => Op::Divu,
            0x20 | 0x21 => Op::Addu,
            0x22 | 0x23 => Op::Subu,
            0x24 => Op::And,
            0x25 => Op::Or,
            0x26 => Op::Xor,
            0x27 => Op::Nor,
            0x2a => Op::Slt,
            0x2b => Op::Sltu,
            0x2c | 0x2d => Op::Daddu,
            0x2e | 0x2f => Op::Dsubu,
            0x38 => Op::Dsll,
            0x3a => Op::Dsrl,
            0x3b => Op::Dsra,
            0x3c => Op::Dsll32,
            0x3e => Op::Dsrl32,
            0x3f => Op::Dsra32,
            _ => return Ins { op: Op::Invalid, imm: w, ..Default::default() },
        };
        Ins { op: o, a: rs, b: rt, c: rd, d: sa, imm: 0 }
    }

    #[allow(clippy::too_many_arguments)]
    fn dec_cop1(&self, w: u32, rs: u8, rt: u8, rd: u8, sa: u8, f: u32, btgt: u32) -> Ins {
        let mk = |op: Op| Ins { op, a: rd, b: rt, c: sa, d: 0, imm: 0 };
        match rs {
            0 => return mk(Op::Mfc1),
            4 => return mk(Op::Mtc1),
            2 => return mk(Op::Cfc1),
            6 => return mk(Op::Nop),
            8 => {
                let d = (rt & 1) | (rt & 2);
                return Ins { op: Op::Bc1, a: 0, b: 0, c: 0, d, imm: btgt };
            }
            0x14 => return mk(Op::CvtSW),
            0x10 => {}
            _ => return Ins { op: Op::Invalid, imm: w, ..Default::default() },
        }
        // fs = a (rd), ft = b (rt), fd = c (sa)
        let o = match f {
            0 => Op::FAdd,
            1 => Op::FSub,
            2 => Op::FMul,
            3 => Op::FDiv,
            4 => Op::FSqrt,
            5 => Op::FAbs,
            6 => Op::FMov,
            7 => Op::FNeg,
            0x16 => Op::FRsqrt,
            0x18 => Op::FAdda,
            0x19 => Op::FSuba,
            0x1a => Op::FMula,
            0x1c => Op::FMadd,
            0x1d => Op::FMsub,
            0x1e => Op::FMadda,
            0x1f => Op::FMsuba,
            0x24 => Op::CvtWS,
            0x28 => Op::FMax,
            0x29 => Op::FMin,
            0x30 => Op::FCF,
            0x32 => Op::FCEq,
            0x34 => Op::FCLt,
            0x36 => Op::FCLe,
            _ => return Ins { op: Op::Invalid, imm: w, ..Default::default() },
        };
        mk(o)
    }

    fn dec_cop2(&self, w: u32, rs: u8, rt: u8, rd: u8, btgt: u32) -> Ins {
        let mk = |op: Op| Ins { op, a: rd, b: rt, c: 0, d: 0, imm: 0 };
        match rs {
            1 => return mk(Op::Qmfc2),
            5 => return mk(Op::Qmtc2),
            2 => return mk(Op::Cfc2),
            6 => return mk(Op::Ctc2),
            8 => return Ins { op: Op::Bc2, a: 0, b: 0, c: 0, d: (rt & 1) | (rt & 2), imm: btgt },
            _ => {}
        }
        if (w >> 25) & 1 == 0 {
            return Ins { op: Op::Invalid, imm: w, ..Default::default() };
        }
        self.dec_vu(w)
    }

    fn dec_vu(&self, w: u32) -> Ins {
        let mut dest = 0u8;
        for i in 0..4 {
            if (w >> (24 - i)) & 1 != 0 {
                dest |= 1 << i;
            }
        }
        let ft = ((w >> 16) & 31) as u8;
        let fs = ((w >> 11) & 31) as u8;
        let fd = ((w >> 6) & 31) as u8;
        let f = w & 63;
        let mk = |op: Op, imm: u32| Ins { op, a: fs, b: ft, c: fd, d: dest, imm };
        let inv = Ins { op: Op::Invalid, imm: w, ..Default::default() };
        if f == 0x38 || f == 0x39 {
            return mk(Op::Vcallms, 0);
        }
        if f < 0x3c {
            if f < 0x1c {
                return mk(Op::VBc, (f >> 2) | ((f & 3) << 8));
            }
            return match f {
                0x1c..=0x27 => mk(Op::VQI, f),
                0x28..=0x2d | 0x2f => mk(Op::VBin, f),
                0x2e => mk(Op::VOpmsub, 0),
                0x30 => mk(Op::VIadd, 0),
                0x31 => mk(Op::VIsub, 0),
                0x32 => mk(Op::VIaddi, 0),
                0x34 => mk(Op::VIand, 0),
                0x35 => mk(Op::VIor, 0),
                _ => inv,
            };
        }
        let op = (((w >> 6) & 31) << 2) | (w & 3);
        let fsf = (w >> 21) & 3;
        let ftf = (w >> 23) & 3;
        if op < 0x10 || (0x18..0x1c).contains(&op) {
            let grp = if op < 0x10 { op >> 2 } else { 4 };
            return mk(Op::VAccBc, grp | ((op & 3) << 8));
        }
        match op {
            0x10..=0x13 => mk(Op::VItof, [0, 4, 12, 15][(op - 0x10) as usize]),
            0x14..=0x17 => mk(Op::VFtoi, [0, 4, 12, 15][(op - 0x14) as usize]),
            0x1c | 0x1e | 0x20..=0x2a | 0x2c | 0x2d => mk(Op::VAcc, op),
            0x1d => mk(Op::VAbs, 0),
            0x1f | 0x2f | 0x3b | 0x3e | 0x3f | 0x42 | 0x43 => mk(Op::Nop, 0),
            0x2e => mk(Op::VOpmula, 0),
            0x30 => mk(Op::VMove, 0),
            0x31 => mk(Op::VMr32, 0),
            0x34 => mk(Op::VLqi, 0),
            0x35 => mk(Op::VSqi, 0),
            0x37 => mk(Op::VSqd, 0),
            0x36 => mk(Op::VMemErr, 0),
            0x38 => mk(Op::VDiv, fsf | (ftf << 8)),
            0x39 => mk(Op::VSqrt, fsf | (ftf << 8)),
            0x3a => mk(Op::VRsqrt, fsf | (ftf << 8)),
            0x3c => mk(Op::VMtir, fsf),
            0x3d => mk(Op::VMfir, 0),
            0x40 | 0x41 => mk(Op::VRnext, 0),
            _ => inv,
        }
    }

    fn dec_mmi(&self, w: u32, rs: u8, rt: u8, rd: u8, sa: u8, f: u32) -> Ins {
        let o = match (f, sa) {
            (0x18, _) => Op::Mult1,
            (0x19, _) => Op::Multu1,
            (0x1a, _) => Op::Div1,
            (0x1b, _) => Op::Divu1,
            (0x00, _) => Op::Madd,
            (0x20, _) => Op::Madd1,
            (0x10, _) => Op::Mfhi1,
            (0x12, _) => Op::Mflo1,
            (0x11, _) => Op::Mthi1,
            (0x13, _) => Op::Mtlo1,
            (0x04, _) => Op::Plzcw,
            (0x08, 0x00) => Op::Paddw,
            (0x08, 0x01) => Op::Psubw,
            (0x08, 0x12) => Op::Pextlw,
            (0x08, 0x16) => Op::Pextlh,
            (0x08, 0x1a) => Op::Pextlb,
            (0x28, 0x12) => Op::Pextuw,
            (0x09, 0x0e) => Op::Pcpyld,
            (0x09, 0x12) => Op::Pand,
            (0x09, 0x13) => Op::Pxor,
            (0x09, 0x08) => Op::Pmfhi,
            (0x09, 0x09) => Op::Pmflo,
            (0x29, 0x12) => Op::Por,
            (0x29, 0x13) => Op::Pnor,
            (0x29, 0x0e) => Op::Pcpyud,
            (0x29, 0x1b) => Op::Pcpyh,
            (0x29, 0x08) => Op::Pmthi,
            (0x29, 0x09) => Op::Pmtlo,
            (0x30, _) => Op::Pmfhl,
            _ => return Ins { op: Op::Invalid, imm: w, ..Default::default() },
        };
        Ins { op: o, a: rs, b: rt, c: rd, d: sa, imm: 0 }
    }

    // ================================================================== execute
    #[inline]
    fn ea(&self, i: &Ins) -> u32 {
        (self.r[i.a as usize] as u32).wrapping_add(i.imm)
    }

    fn fail(&mut self, msg: String) -> Flow {
        self.err = msg;
        Flow::Err
    }

    #[inline(always)]
    pub fn exec(&mut self, pc: u32, i: Ins) -> Flow {
        if let Some((at, regs, ram)) = &self.trace {
            if at.contains(&pc) {
                let mut v: Vec<String> = std::iter::once(pc).chain(regs.iter().map(|&k| self.r[k] as u32)).map(|v| format!("{v:x}")).collect();
                // (an address 0xFFFFFF00 | k: the bytes at register k)
                let at = |a: u32| if a >> 8 == 0xFF_FFFF { self.r[(a & 31) as usize] as u32 } else { a };
                v.extend(ram.iter().map(|&(a, n)| (0..n).map(|i| format!("{:02x}", self.m.rd8(at(a).wrapping_add(i)))).collect()));
                self.traced.push(v.join(" "));
            }
        }
        if let Some((lo, hi)) = self.watch {
            use Op::*;
            let store = matches!(i.op, Sb | Sh | Sw | Sd | Sq | Swl | Swr | Sdl | Sdr | Swc1 | Sqc2);
            if store || matches!(i.op, Lb | Lh | Lw | Lbu | Lhu | Lwu | Ld | Lq | Lwl | Lwr | Ldl | Ldr | Lwc1 | Lqc2) {
                let a = self.ea(&i) & 0x1fff_ffff;
                if (lo..hi).contains(&a) {
                    // (a store's offset with bit 31 set)
                    *self.reads.entry((pc, (a - lo) | (store as u32) << 31)).or_default() += 1;
                }
            }
        }
        let rs = i.a as usize;
        let rt = i.b as usize;
        let rd = i.c as usize;
        match i.op {
            Op::Nop => {}
            Op::Hook | Op::Undecoded => return self.fail(format!("hook in delay slot at {:x}", pc)),
            Op::Invalid => return self.fail(format!("unknown instruction {:08x} at {:x}", i.imm, pc)),
            // ---------------------------------------------------------- branches
            Op::Bltz | Op::Bgez => {
                if i.d & 2 != 0 {
                    self.sr(31, pc.wrapping_add(8) as u64);
                }
                let v = self.r[rs] as i64;
                let take = if i.op == Op::Bltz { v < 0 } else { v >= 0 };
                return if take {
                    Flow::Br(i.imm)
                } else if i.d & 1 != 0 {
                    Flow::Skip(pc.wrapping_add(8))
                } else {
                    Flow::Br(pc.wrapping_add(8))
                };
            }
            Op::J => return Flow::Br(i.imm),
            Op::Jal => {
                self.sr(31, pc.wrapping_add(8) as u64);
                return Flow::Br(i.imm);
            }
            Op::Beq | Op::Bne | Op::Blez | Op::Bgtz => {
                let a = self.r[rs];
                let take = match i.op {
                    Op::Beq => a == self.r[rt],
                    Op::Bne => a != self.r[rt],
                    Op::Blez => (a as i64) <= 0,
                    _ => (a as i64) > 0,
                };
                return if take {
                    Flow::Br(i.imm)
                } else if i.d != 0 {
                    Flow::Skip(pc.wrapping_add(8))
                } else {
                    Flow::Br(pc.wrapping_add(8))
                };
            }
            Op::Jr => return Flow::Br(self.r[rs] as u32),
            Op::Jalr => {
                let t = self.r[rs] as u32;
                self.sr(rd, pc.wrapping_add(8) as u64);
                return Flow::Br(t);
            }
            Op::Bc1 | Op::Bc2 => {
                let want = i.d & 1 != 0;
                let cond = if i.op == Op::Bc1 { self.fcc } else { false };
                return if cond == want {
                    Flow::Br(i.imm)
                } else if i.d & 2 != 0 {
                    Flow::Skip(pc.wrapping_add(8))
                } else {
                    Flow::Br(pc.wrapping_add(8))
                };
            }
            Op::Mtsab => self.sa = ((self.r[rs] & 15) ^ (i.imm as u64 & 15)) * 8,
            Op::Mtsah => self.sa = ((self.r[rs] & 7) ^ (i.imm as u64 & 7)) * 16,
            // ---------------------------------------------------------- immediates
            Op::Addiu => self.sr(rt, sx32(self.r[rs].wrapping_add(i.imm as i32 as i64 as u64))),
            Op::Daddiu => self.sr(rt, self.r[rs].wrapping_add(i.imm as i32 as i64 as u64)),
            Op::Slti => self.sr(rt, ((self.r[rs] as i64) < (i.imm as i32 as i64)) as u64),
            Op::Sltiu => self.sr(rt, (self.r[rs] < (i.imm as i32 as i64 as u64)) as u64),
            Op::Andi => self.sr(rt, self.r[rs] & i.imm as u64),
            Op::Ori => self.sr(rt, self.r[rs] | i.imm as u64),
            Op::Xori => self.sr(rt, self.r[rs] ^ i.imm as u64),
            Op::Lui => self.sr(rt, sx32(i.imm as u64)),
            // ---------------------------------------------------------- loads / stores
            Op::Lb => {
                let v = self.m.rd8(self.ea(&i)) as i8 as i64 as u64;
                self.sr(rt, v)
            }
            Op::Lh => {
                let v = self.m.rd16(self.ea(&i)) as i16 as i64 as u64;
                self.sr(rt, v)
            }
            Op::Lw => {
                let v = self.m.rd32(self.ea(&i)) as i32 as i64 as u64;
                self.sr(rt, v)
            }
            Op::Lbu => {
                let v = self.m.rd8(self.ea(&i)) as u64;
                self.sr(rt, v)
            }
            Op::Lhu => {
                let v = self.m.rd16(self.ea(&i)) as u64;
                self.sr(rt, v)
            }
            Op::Lwu => {
                let v = self.m.rd32(self.ea(&i)) as u64;
                self.sr(rt, v)
            }
            Op::Ld => {
                let v = self.m.rd64(self.ea(&i));
                self.sr(rt, v)
            }
            Op::Sb => {
                let a = self.ea(&i);
                self.m.wr(a, 1, self.r[rt])
            }
            Op::Sh => {
                let a = self.ea(&i);
                self.m.wr(a, 2, self.r[rt])
            }
            Op::Sw => {
                let a = self.ea(&i);
                self.m.wr(a, 4, self.r[rt])
            }
            Op::Sd => {
                let a = self.ea(&i);
                self.m.wr(a, 8, self.r[rt])
            }
            Op::Lq => {
                let a = self.ea(&i) & 0xffff_fff0;
                let lo = self.m.rd64(a);
                let hi = self.m.rd64(a.wrapping_add(8));
                if rt != 0 {
                    self.r[rt] = lo;
                    self.rh[rt] = hi;
                }
            }
            Op::Sq => {
                let a = self.ea(&i) & 0xffff_fff0;
                let (lo, hi) = (self.r[rt], self.rh[rt]);
                self.m.wr(a, 8, lo);
                self.m.wr(a.wrapping_add(8), 8, hi);
            }
            Op::Lwl | Op::Lwr => {
                let a = self.ea(&i);
                let sh = a & 3;
                let memw = self.m.rd32(a & !3) as u64;
                let old = self.r[rt] & 0xffff_ffff;
                let v = if i.op == Op::Lwl {
                    let mask = [0x00ff_ffffu64, 0x0000_ffff, 0x0000_00ff, 0][sh as usize];
                    (old & mask) | ((memw << (24 - 8 * sh)) & 0xffff_ffff)
                } else {
                    let mask = [0u64, 0xff00_0000, 0xffff_0000, 0xffff_ff00][sh as usize];
                    (old & mask) | (memw >> (8 * sh))
                };
                self.sr(rt, sx32(v));
            }
            Op::Ldl | Op::Ldr => {
                let a = self.ea(&i);
                let sh = (a & 7) as u64;
                let memw = self.m.rd64(a & !7);
                let old = self.r[rt];
                let v = if i.op == Op::Ldl {
                    let keep = (1u64 << (8 * (7 - sh))).wrapping_sub(1);
                    (old & keep) | (memw << (8 * (7 - sh)))
                } else {
                    let keep = if sh != 0 { u64::MAX << (8 * (8 - sh)) } else { 0 };
                    (old & keep) | (memw >> (8 * sh))
                };
                self.sr(rt, v);
            }
            Op::Swl | Op::Swr => {
                let a = self.ea(&i);
                let al = a & !3;
                let sh = a & 3;
                let memw = self.m.rd32(al) as u64;
                let v = self.r[rt] & 0xffff_ffff;
                let nv = if i.op == Op::Swl {
                    let mask = [0xffff_ff00u64, 0xffff_0000, 0xff00_0000, 0][sh as usize];
                    (memw & mask) | (v >> (24 - 8 * sh))
                } else {
                    let mask = [0u64, 0xff, 0xffff, 0xff_ffff][sh as usize];
                    (memw & mask) | ((v << (8 * sh)) & 0xffff_ffff)
                };
                self.m.wr(al, 4, nv);
            }
            Op::Sdl | Op::Sdr => {
                let a = self.ea(&i);
                let al = a & !7;
                let sh = (a & 7) as u64;
                let memw = self.m.rd64(al);
                let v = self.r[rt];
                let nv = if i.op == Op::Sdl {
                    let keep = if sh < 7 { u64::MAX << (8 * (sh + 1)) } else { 0 };
                    (memw & keep) | (v >> (8 * (7 - sh)))
                } else {
                    let keep = (1u64 << (8 * sh)) - 1;
                    (memw & keep) | (v << (8 * sh))
                };
                self.m.wr(al, 8, nv);
            }
            Op::Lwc1 => self.f[rt] = self.m.rd32(self.ea(&i)),
            Op::Swc1 => {
                let a = self.ea(&i);
                self.m.wr(a, 4, self.f[rt] as u64)
            }
            Op::Lqc2 => {
                let a = self.ea(&i) & 0xffff_fff0;
                if rt != 0 {
                    for k in 0..4 {
                        self.vf[rt][k] = self.m.rf32(a.wrapping_add(4 * k as u32));
                    }
                }
            }
            Op::Sqc2 => {
                let a = self.ea(&i) & 0xffff_fff0;
                let v = self.vf[rt];
                for k in 0..4 {
                    self.m.wr(a.wrapping_add(4 * k as u32), 4, f2b32(v[k]) as u64);
                }
            }
            // ---------------------------------------------------------- special
            Op::Sll => self.sr(rd, sx32(((self.r[rt] as u32) << i.d) as u64)),
            Op::Srl => self.sr(rd, sx32(((self.r[rt] as u32) >> i.d) as u64)),
            Op::Sra => self.sr(rd, sx32i(((self.r[rt] as u32 as i32) >> i.d) as i64)),
            Op::Sllv => self.sr(rd, sx32(((self.r[rt] as u32) << (self.r[rs] & 31)) as u64)),
            Op::Srlv => self.sr(rd, sx32(((self.r[rt] as u32) >> (self.r[rs] & 31)) as u64)),
            Op::Srav => self.sr(rd, sx32i(((self.r[rt] as u32 as i32) >> (self.r[rs] & 31)) as i64)),
            Op::Movz => {
                if self.r[rt] == 0 {
                    self.sr(rd, self.r[rs])
                }
            }
            Op::Movn => {
                if self.r[rt] != 0 {
                    self.sr(rd, self.r[rs])
                }
            }
            Op::Mfhi => self.sr(rd, self.hi),
            Op::Mthi => self.hi = self.r[rs],
            Op::Mflo => self.sr(rd, self.lo),
            Op::Mtlo => self.lo = self.r[rs],
            Op::Mfsa => self.sr(rd, self.sa),
            Op::Mtsa => self.sa = self.r[rs] & 0xff,
            Op::Dsllv => self.sr(rd, self.r[rt] << (self.r[rs] & 63)),
            Op::Dsrlv => self.sr(rd, self.r[rt] >> (self.r[rs] & 63)),
            Op::Dsrav => self.sr(rd, ((self.r[rt] as i64) >> (self.r[rs] & 63)) as u64),
            Op::Mult | Op::Mult1 => {
                let p = (self.r[rs] as u32 as i32 as i64) * (self.r[rt] as u32 as i32 as i64);
                let (lo, hi) = (sx32i(p), sx32i(p >> 32));
                if i.op == Op::Mult {
                    self.lo = lo;
                    self.hi = hi;
                } else {
                    self.lo1 = lo;
                    self.hi1 = hi;
                }
                self.sr(rd, lo);
            }
            Op::Multu | Op::Multu1 => {
                let p = (self.r[rs] as u32 as u64) * (self.r[rt] as u32 as u64);
                let (lo, hi) = (sx32(p), sx32(p >> 32));
                if i.op == Op::Multu {
                    self.lo = lo;
                    self.hi = hi;
                } else {
                    self.lo1 = lo;
                    self.hi1 = hi;
                }
                self.sr(rd, lo);
            }
            Op::Div | Op::Divu | Op::Div1 | Op::Divu1 => {
                let signed = matches!(i.op, Op::Div | Op::Div1);
                let (a, b) = if signed {
                    (self.r[rs] as u32 as i32 as i64, self.r[rt] as u32 as i32 as i64)
                } else {
                    (self.r[rs] as u32 as i64, self.r[rt] as u32 as i64)
                };
                let (lo, hi) = if b == 0 {
                    let q = if matches!(i.op, Op::Div1 | Op::Divu1) || a >= 0 { -1 } else { 1 };
                    (sx32i(q), sx32i(a))
                } else {
                    let q = a / b;
                    (sx32i(q), sx32i(a - q * b))
                };
                if matches!(i.op, Op::Div | Op::Divu) {
                    self.lo = lo;
                    self.hi = hi;
                } else {
                    self.lo1 = lo;
                    self.hi1 = hi;
                }
            }
            Op::Addu => self.sr(rd, sx32(self.r[rs].wrapping_add(self.r[rt]))),
            Op::Subu => self.sr(rd, sx32(self.r[rs].wrapping_sub(self.r[rt]))),
            Op::And => self.sr(rd, self.r[rs] & self.r[rt]),
            Op::Or => self.sr(rd, self.r[rs] | self.r[rt]),
            Op::Xor => self.sr(rd, self.r[rs] ^ self.r[rt]),
            Op::Nor => self.sr(rd, !(self.r[rs] | self.r[rt])),
            Op::Slt => self.sr(rd, ((self.r[rs] as i64) < (self.r[rt] as i64)) as u64),
            Op::Sltu => self.sr(rd, (self.r[rs] < self.r[rt]) as u64),
            Op::Daddu => self.sr(rd, self.r[rs].wrapping_add(self.r[rt])),
            Op::Dsubu => self.sr(rd, self.r[rs].wrapping_sub(self.r[rt])),
            Op::Dsll => self.sr(rd, self.r[rt] << i.d),
            Op::Dsrl => self.sr(rd, self.r[rt] >> i.d),
            Op::Dsra => self.sr(rd, ((self.r[rt] as i64) >> i.d) as u64),
            Op::Dsll32 => self.sr(rd, self.r[rt] << (i.d + 32)),
            Op::Dsrl32 => self.sr(rd, self.r[rt] >> (i.d + 32)),
            Op::Dsra32 => self.sr(rd, ((self.r[rt] as i64) >> (i.d + 32)) as u64),
            // ---------------------------------------------------------- COP0
            Op::Mfc0 => {
                self.cop0count += 1000;
                let v = if rd == 9 { sx32(self.cop0count) } else { 0 };
                self.sr(rt, v);
            }
            // ---------------------------------------------------------- COP1 (a = fs/rd, b = ft/rt, c = fd/sa)
            Op::Mfc1 => self.sr(rt, sx32(self.f[rs] as u64)),
            Op::Mtc1 => self.f[rs] = self.r[rt] as u32,
            Op::Cfc1 => self.sr(rt, if self.fcc { 1 << 23 } else { 0 }),
            Op::CvtSW => {
                let x = self.f[rs] as i32 as f64;
                self.sf(rd, x)
            }
            Op::FAdd => self.sf(rd, self.ff(rs) + self.ff(rt)),
            Op::FSub => self.sf(rd, self.ff(rs) - self.ff(rt)),
            Op::FMul => self.sf(rd, self.ff(rs) * self.ff(rt)),
            Op::FDiv => {
                let (a, b) = (self.ff(rs), self.ff(rt));
                if b == 0.0 {
                    let pos = (a >= 0.0) == !b.is_sign_negative();
                    self.sf(rd, if pos { FLT_MAX } else { -FLT_MAX });
                } else {
                    self.sf(rd, a / b);
                }
            }
            Op::FSqrt => self.sf(rd, self.ff(rt).abs().sqrt()),
            Op::FAbs => self.sf(rd, self.ff(rs).abs()),
            Op::FMov => self.f[rd] = self.f[rs],
            Op::FNeg => self.f[rd] = self.f[rs] ^ 0x8000_0000,
            Op::FRsqrt => {
                let b = self.ff(rt).abs().sqrt();
                let v = if b != 0.0 { self.ff(rs) / b } else { FLT_MAX };
                self.sf(rd, v);
            }
            Op::FAdda => self.facc = fr(self.ff(rs) + self.ff(rt)),
            Op::FSuba => self.facc = fr(self.ff(rs) - self.ff(rt)),
            Op::FMula => self.facc = fr(self.ff(rs) * self.ff(rt)),
            Op::FMadd => self.sf(rd, self.facc as f64 + self.ff(rs) * self.ff(rt)),
            Op::FMsub => self.sf(rd, self.facc as f64 - self.ff(rs) * self.ff(rt)),
            Op::FMadda => self.facc = fr(self.facc as f64 + self.ff(rs) * self.ff(rt)),
            Op::FMsuba => self.facc = fr(self.facc as f64 - self.ff(rs) * self.ff(rt)),
            Op::CvtWS => {
                let x = self.ff(rs);
                self.f[rd] = if x >= 2147483647.0 {
                    0x7fff_ffff
                } else if x <= -2147483648.0 {
                    0x8000_0000
                } else if x.is_nan() {
                    0
                } else {
                    x.trunc() as i64 as u32
                };
            }
            Op::FMax => self.sf(rd, pymax(self.ff(rs), self.ff(rt))),
            Op::FMin => self.sf(rd, pymin(self.ff(rs), self.ff(rt))),
            Op::FCF => self.fcc = false,
            Op::FCEq => self.fcc = self.ff(rs) == self.ff(rt),
            Op::FCLt => self.fcc = self.ff(rs) < self.ff(rt),
            Op::FCLe => self.fcc = self.ff(rs) <= self.ff(rt),
            // ---------------------------------------------------------- COP2 moves (a = rd, b = rt)
            Op::Qmfc2 => {
                let v = self.vf[rs];
                let lo = f2b32(v[0]) as u64 | ((f2b32(v[1]) as u64) << 32);
                let hi = f2b32(v[2]) as u64 | ((f2b32(v[3]) as u64) << 32);
                if rt != 0 {
                    self.r[rt] = lo;
                    self.rh[rt] = hi;
                }
            }
            Op::Qmtc2 => {
                if rs != 0 {
                    let (lo, hi) = (self.r[rt], self.rh[rt]);
                    self.vf[rs] = [b2f32(lo as u32), b2f32((lo >> 32) as u32), b2f32(hi as u32), b2f32((hi >> 32) as u32)];
                }
            }
            Op::Cfc2 => {
                let v = if rs < 16 {
                    (self.vi[rs] & 0xffff) as u64
                } else if rs == 21 {
                    sx32(f2b32(self.i) as u64)
                } else if rs == 22 {
                    sx32(f2b32(self.q) as u64)
                } else {
                    self.vi[rs] as u64
                };
                self.sr(rt, v);
            }
            Op::Ctc2 => {
                let x = self.r[rt];
                if rs == 21 {
                    self.i = b2f32(x as u32);
                } else if rs == 22 {
                    self.q = b2f32(x as u32);
                } else if rs > 0 && rs < 16 {
                    self.vi[rs] = (x & 0xffff) as u32;
                } else if rs >= 16 {
                    self.vi[rs] = x as u32;
                }
            }
            Op::Vcallms => self.vcall += 1,
            // ---------------------------------------------------------- VU0 macro (a = fs, b = ft, c = fd, d = dest)
            _ => return self.exec_vu_mmi(pc, i),
        }
        Flow::Next
    }

    #[inline]
    fn wr_vf(&mut self, d: usize, dest: u8, r: [f64; 4]) {
        if d == 0 {
            return;
        }
        for k in 0..4 {
            if dest & (1 << k) != 0 {
                self.vf[d][k] = fr(r[k]);
            }
        }
    }

    fn exec_vu_mmi(&mut self, pc: u32, i: Ins) -> Flow {
        let fs = i.a as usize;
        let ft = i.b as usize;
        let fd = i.c as usize;
        let dest = i.d;
        match i.op {
            Op::VBc => {
                let grp = i.imm & 0xff;
                let a = self.vf[fs];
                let b = self.vf[ft][(i.imm >> 8) as usize] as f64;
                let mut r = [0f64; 4];
                for k in 0..4 {
                    let x = a[k] as f64;
                    let ac = self.acc[k] as f64;
                    r[k] = match grp {
                        0 => x + b,
                        1 => x - b,
                        2 => ac + x * b,
                        3 => ac - x * b,
                        4 => pymax(x, b),
                        5 => pymin(x, b),
                        _ => x * b,
                    };
                }
                self.wr_vf(fd, dest, r);
            }
            Op::VQI => {
                let a = self.vf[fs];
                let q = self.q as f64;
                let iv = self.i as f64;
                let mut r = [0f64; 4];
                for k in 0..4 {
                    let x = a[k] as f64;
                    let ac = self.acc[k] as f64;
                    r[k] = match i.imm {
                        0x1c => x * q,
                        0x1d => pymax(x, iv),
                        0x1e => x * iv,
                        0x1f => pymin(x, iv),
                        0x20 => x + q,
                        0x21 => ac + x * q,
                        0x22 => x + iv,
                        0x23 => ac + x * iv,
                        0x24 => x - q,
                        0x25 => ac - x * q,
                        0x26 => x - iv,
                        _ => ac - x * iv,
                    };
                }
                self.wr_vf(fd, dest, r);
            }
            Op::VBin => {
                let a = self.vf[fs];
                let b = self.vf[ft];
                let mut r = [0f64; 4];
                for k in 0..4 {
                    let (x, y) = (a[k] as f64, b[k] as f64);
                    let ac = self.acc[k] as f64;
                    r[k] = match i.imm {
                        0x28 => x + y,
                        0x29 => ac + x * y,
                        0x2a => x * y,
                        0x2b => pymax(x, y),
                        0x2c => x - y,
                        0x2d => ac - x * y,
                        _ => pymin(x, y),
                    };
                }
                self.wr_vf(fd, dest, r);
            }
            Op::VOpmsub => {
                let a = self.vf[fs].map(|x| x as f64);
                let b = self.vf[ft].map(|x| x as f64);
                let ac = self.acc.map(|x| x as f64);
                let r = [ac[0] - a[1] * b[2], ac[1] - a[2] * b[0], ac[2] - a[0] * b[1]];
                if fd != 0 {
                    for k in 0..3 {
                        self.vf[fd][k] = fr(r[k]);
                    }
                }
            }
            Op::VIadd | Op::VIsub | Op::VIaddi | Op::VIand | Op::VIor => {
                let (it, is, id) = (ft & 15, fs & 15, fd & 15);
                match i.op {
                    Op::VIadd if id != 0 => self.vi[id] = (self.vi[is].wrapping_add(self.vi[it])) & 0xffff,
                    Op::VIsub if id != 0 => self.vi[id] = (self.vi[is].wrapping_sub(self.vi[it])) & 0xffff,
                    Op::VIaddi if it != 0 => {
                        let imm5 = if fd < 16 { fd as i32 } else { fd as i32 - 32 };
                        self.vi[it] = (self.vi[is] as i32).wrapping_add(imm5) as u32 & 0xffff;
                    }
                    Op::VIand if id != 0 => self.vi[id] = self.vi[is] & self.vi[it],
                    Op::VIor if id != 0 => self.vi[id] = self.vi[is] | self.vi[it],
                    _ => {}
                }
            }
            Op::VAccBc => {
                let grp = i.imm & 0xff;
                let a = self.vf[fs];
                let b = self.vf[ft][(i.imm >> 8) as usize] as f64;
                for k in 0..4 {
                    if dest & (1 << k) == 0 {
                        continue;
                    }
                    let x = a[k] as f64;
                    let ac = self.acc[k] as f64;
                    self.acc[k] = fr(match grp {
                        0 => x + b,
                        1 => x - b,
                        2 => ac + x * b,
                        3 => ac - x * b,
                        _ => x * b,
                    });
                }
            }
            Op::VItof => {
                let a = self.vf[fs];
                let div = (1u32 << i.imm) as f64;
                let r = a.map(|x| f2b32(x) as i32 as f64 / div);
                if ft != 0 {
                    for k in 0..4 {
                        if dest & (1 << k) != 0 {
                            self.vf[ft][k] = fr(r[k]);
                        }
                    }
                }
            }
            Op::VFtoi => {
                if ft != 0 {
                    let mul = (1u32 << i.imm) as f64;
                    for k in 0..4 {
                        if dest & (1 << k) == 0 {
                            continue;
                        }
                        let mut x = self.vf[fs][k] as f64 * mul;
                        if 2147483647.0 < x {
                            x = 2147483647.0;
                        }
                        if -2147483648.0 > x {
                            x = -2147483648.0;
                        }
                        let v = if x.is_nan() { 0 } else { x.trunc() as i64 as u32 };
                        self.vf[ft][k] = b2f32(v);
                    }
                }
            }
            Op::VAcc => {
                let a = self.vf[fs];
                let b = self.vf[ft];
                let q = self.q as f64;
                let iv = self.i as f64;
                for k in 0..4 {
                    if dest & (1 << k) == 0 {
                        continue;
                    }
                    let (x, y) = (a[k] as f64, b[k] as f64);
                    let ac = self.acc[k] as f64;
                    self.acc[k] = fr(match i.imm {
                        0x1c => x * q,
                        0x1e => x * iv,
                        0x20 => x + q,
                        0x21 => ac + x * q,
                        0x22 => x + iv,
                        0x23 => ac + x * iv,
                        0x24 => x - q,
                        0x25 => ac - x * q,
                        0x26 => x - iv,
                        0x27 => ac - x * iv,
                        0x28 => x + y,
                        0x29 => ac + x * y,
                        0x2a => x * y,
                        0x2c => x - y,
                        _ => ac - x * y,
                    });
                }
            }
            Op::VAbs => {
                if ft != 0 {
                    for k in 0..4 {
                        if dest & (1 << k) != 0 {
                            self.vf[ft][k] = self.vf[fs][k].abs();
                        }
                    }
                }
            }
            Op::VOpmula => {
                let a = self.vf[fs].map(|x| x as f64);
                let b = self.vf[ft].map(|x| x as f64);
                self.acc[0] = fr(a[1] * b[2]);
                self.acc[1] = fr(a[2] * b[0]);
                self.acc[2] = fr(a[0] * b[1]);
            }
            Op::VMove | Op::VMr32 => {
                if ft != 0 {
                    let s = self.vf[fs];
                    let r = if i.op == Op::VMove { s } else { [s[1], s[2], s[3], s[0]] };
                    for k in 0..4 {
                        if dest & (1 << k) != 0 {
                            self.vf[ft][k] = r[k];
                        }
                    }
                }
            }
            Op::VLqi => {
                let is = fs & 15;
                let a = self.vi[is].wrapping_mul(16);
                if ft != 0 {
                    for k in 0..4 {
                        self.vf[ft][k] = self.m.rf32(0x1100_4000u32.wrapping_add(a).wrapping_add(4 * k as u32));
                    }
                }
                self.vi[is] = (self.vi[is] + 1) & 0xffff;
            }
            // (SQI / SQD: vf fs to VU0 memory at vi it (the ft field), after it / before it, by dest)
            Op::VSqi | Op::VSqd => {
                let it = ft & 15;
                if i.op == Op::VSqd {
                    self.vi[it] = self.vi[it].wrapping_sub(1) & 0xffff;
                }
                let a = 0x1100_4000u32.wrapping_add(self.vi[it].wrapping_mul(16));
                for k in 0..4 {
                    if dest & (1 << k) != 0 {
                        self.m.wr(a.wrapping_add(4 * k as u32), 4, u64::from(self.vf[fs][k].to_bits()));
                    }
                }
                if i.op == Op::VSqi {
                    self.vi[it] = (self.vi[it] + 1) & 0xffff;
                }
            }
            Op::VMemErr => return self.fail(format!("vu mem op at {:x}", pc)),
            Op::VDiv | Op::VSqrt | Op::VRsqrt => {
                let a = self.vf[fs][(i.imm & 3) as usize] as f64;
                let b = self.vf[ft][(i.imm >> 8) as usize] as f64;
                self.q = match i.op {
                    Op::VDiv => {
                        if b != 0.0 || b.is_nan() {
                            fr(a / b)
                        } else if a >= 0.0 {
                            f32::MAX
                        } else {
                            -f32::MAX
                        }
                    }
                    Op::VSqrt => fr(b.abs().sqrt()),
                    _ => {
                        let s = b.abs().sqrt();
                        if s != 0.0 { fr(a / s) } else { f32::MAX }
                    }
                };
            }
            Op::VMtir => {
                let it = ft & 15;
                if it != 0 {
                    self.vi[it] = f2b32(self.vf[fs][i.imm as usize]) & 0xffff;
                }
            }
            Op::VMfir => {
                let is = fs & 15;
                if ft != 0 {
                    let v = self.vi[is] as u16 as i16 as i32 as u32;
                    for k in 0..4 {
                        if dest & (1 << k) != 0 {
                            self.vf[ft][k] = b2f32(v);
                        }
                    }
                }
            }
            Op::VRnext => {
                if ft != 0 {
                    for k in 0..4 {
                        if dest & (1 << k) != 0 {
                            self.vf[ft][k] = 1.5;
                        }
                    }
                }
            }
            // ---------------------------------------------------------- MMI (a = rs, b = rt, c = rd, d = sa)
            _ => return self.exec_mmi(pc, i),
        }
        Flow::Next
    }

    fn exec_mmi(&mut self, pc: u32, i: Ins) -> Flow {
        let rs = i.a as usize;
        let rt = i.b as usize;
        let rd = i.c as usize;
        let words = |v: u128| [v as u32, (v >> 32) as u32, (v >> 64) as u32, (v >> 96) as u32];
        let pack = |w: [u32; 4]| (w[0] as u128) | ((w[1] as u128) << 32) | ((w[2] as u128) << 64) | ((w[3] as u128) << 96);
        match i.op {
            Op::Madd | Op::Madd1 => {
                let one = i.op == Op::Madd1;
                let (h, l) = if one { (self.hi1, self.lo1) } else { (self.hi, self.lo) };
                let acc = ((h & 0xffff_ffff) << 32) | (l & 0xffff_ffff);
                let p = (self.r[rs] as u32 as i32 as i64) * (self.r[rt] as u32 as i32 as i64);
                let acc = acc.wrapping_add(p as u64);
                let (lo, hi) = (sx32(acc), sx32(acc >> 32));
                if one {
                    self.lo1 = lo;
                    self.hi1 = hi;
                } else {
                    self.lo = lo;
                    self.hi = hi;
                }
                self.sr(rd, lo);
            }
            Op::Mfhi1 => self.sr(rd, self.hi1),
            Op::Mflo1 => self.sr(rd, self.lo1),
            Op::Mthi1 => self.hi1 = self.r[rs],
            Op::Mtlo1 => self.lo1 = self.r[rs],
            Op::Plzcw => {
                let mut out = 0u64;
                for k in 0..2 {
                    let x = (self.r[rs] >> (32 * k)) as u32;
                    let sb = x >> 31;
                    let mut n = 0u64;
                    for b in (0..31).rev() {
                        if (x >> b) & 1 == sb {
                            n += 1;
                        } else {
                            break;
                        }
                    }
                    out |= n << (32 * k);
                }
                self.sr(rd, out);
            }
            Op::Paddw | Op::Psubw => {
                let (a, b) = (words(self.g128(rs)), words(self.g128(rt)));
                let mut r = [0u32; 4];
                for k in 0..4 {
                    r[k] = if i.op == Op::Paddw { a[k].wrapping_add(b[k]) } else { a[k].wrapping_sub(b[k]) };
                }
                self.sr128(rd, pack(r));
            }
            Op::Pextlw => {
                let (a, b) = (words(self.g128(rs)), words(self.g128(rt)));
                self.sr128(rd, pack([b[0], a[0], b[1], a[1]]));
            }
            Op::Pextuw => {
                let (a, b) = (words(self.g128(rs)), words(self.g128(rt)));
                self.sr128(rd, pack([b[2], a[2], b[3], a[3]]));
            }
            Op::Pextlh => {
                let (a, b) = (self.r[rs], self.r[rt]);
                let mut v = 0u128;
                for k in 0..4 {
                    v |= (((b >> (16 * k)) & 0xffff) as u128) << (32 * k);
                    v |= (((a >> (16 * k)) & 0xffff) as u128) << (32 * k + 16);
                }
                self.sr128(rd, v);
            }
            Op::Pextlb => {
                let (a, b) = (self.r[rs], self.r[rt]);
                let mut v = 0u128;
                for k in 0..8 {
                    v |= (((b >> (8 * k)) & 0xff) as u128) << (16 * k);
                    v |= (((a >> (8 * k)) & 0xff) as u128) << (16 * k + 8);
                }
                self.sr128(rd, v);
            }
            Op::Pcpyld => {
                let v = ((self.r[rs] as u128) << 64) | self.r[rt] as u128;
                self.sr128(rd, v)
            }
            Op::Pand => {
                let v = self.g128(rs) & self.g128(rt);
                self.sr128(rd, v)
            }
            Op::Pxor => {
                let v = self.g128(rs) ^ self.g128(rt);
                self.sr128(rd, v)
            }
            Op::Por => {
                let v = self.g128(rs) | self.g128(rt);
                self.sr128(rd, v)
            }
            Op::Pnor => {
                let v = !(self.g128(rs) | self.g128(rt));
                self.sr128(rd, v)
            }
            Op::Pmfhi => {
                let v = self.hi as u128 | ((self.hi1 as u128) << 64);
                self.sr128(rd, v)
            }
            Op::Pmflo => {
                let v = self.lo as u128 | ((self.lo1 as u128) << 64);
                self.sr128(rd, v)
            }
            Op::Pcpyud => {
                let v = (self.rh[rs] as u128) | ((self.rh[rt] as u128) << 64);
                self.sr128(rd, v)
            }
            Op::Pcpyh => {
                let lo = self.r[rt] & 0xffff;
                let hi = self.rh[rt] & 0xffff;
                let mut v = 0u128;
                for k in 0..4 {
                    v |= (lo as u128) << (16 * k);
                    v |= (hi as u128) << (64 + 16 * k);
                }
                self.sr128(rd, v);
            }
            Op::Pmthi => {
                self.hi = self.r[rs];
                self.hi1 = self.rh[rs];
            }
            Op::Pmtlo => {
                self.lo = self.r[rs];
                self.lo1 = self.rh[rs];
            }
            Op::Pmfhl => {
                if i.d != 0 {
                    return self.fail(format!("pmfhl sa {} at {:x}", i.d, pc));
                }
                let v = (self.lo & 0xffff_ffff) as u128
                    | (((self.hi & 0xffff_ffff) as u128) << 32)
                    | (((self.lo1 & 0xffff_ffff) as u128) << 64)
                    | (((self.hi1 & 0xffff_ffff) as u128) << 96);
                self.sr128(rd, v);
            }
            Op::Qfsrv => {
                let (hi, lo) = (self.g128(rs), self.g128(rt));
                let s = self.sa as u32;
                let v = if s == 0 {
                    lo
                } else if s < 128 {
                    (lo >> s) | (hi << (128 - s))
                } else if s < 256 {
                    hi >> (s - 128)
                } else {
                    0
                };
                self.sr128(rd, v);
            }
            Op::Lane => {
                let bits = i.d as u32;
                let n = 128 / bits;
                let mask: u128 = (1u128 << bits) - 1;
                let half: i64 = 1i64 << (bits - 1);
                let sx = |v: u128| -> i64 {
                    let v = v as i64;
                    if v & half != 0 { v - (1i64 << bits) } else { v }
                };
                let (a, b) = (self.g128(rs), self.g128(rt));
                let mut out = 0u128;
                for k in 0..n {
                    let x = (a >> (bits * k)) & mask;
                    let y = (b >> (bits * k)) & mask;
                    let r: i64 = match i.imm {
                        L_ADD => (x + y) as i64,
                        L_SUB => (x as i64) - (y as i64),
                        L_CGT => {
                            if sx(x) > sx(y) { mask as i64 } else { 0 }
                        }
                        L_CEQ => {
                            if x == y { mask as i64 } else { 0 }
                        }
                        L_MAX => {
                            if sx(x) >= sx(y) { x as i64 } else { y as i64 }
                        }
                        L_MIN => {
                            if sx(x) <= sx(y) { x as i64 } else { y as i64 }
                        }
                        L_ABS => sx(y).abs().min(half - 1),
                        L_ADDS => (sx(x) + sx(y)).clamp(-half, half - 1),
                        L_SUBS => (sx(x) - sx(y)).clamp(-half, half - 1),
                        L_ADDU => ((x + y) as i64).min(mask as i64),
                        _ => ((x as i64) - (y as i64)).max(0),
                    };
                    out |= ((r as u64 as u128) & mask) << (bits * k);
                }
                self.sr128(rd, out);
            }
            _ => return self.fail(format!("unhandled op {:?} at {:x}", i.op, pc)),
        }
        Flow::Next
    }
}
