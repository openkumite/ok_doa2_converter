//! EE memory map (port of ee_emu.Mem + menu_ref.Machine._memwr / rd / chain_segments).
//!
//! 32 MB RAM (any segment, address & 0x1FFFFFFF), 16 KB scratchpad at 0x70000000, hardware registers
//! 0x10000000..0x14000000 kept as a sparse map of 32-bit values (DMA channel starts are captured,
//! CHCR.STR is cleared at once).  Reads of 0xB0000000..0xC0000000 and of unmapped addresses return 0
//! and writes there are dropped, as in the Python reference.

use crate::FxMap;

pub const RAM_SIZE: usize = 32 << 20;
pub const SPR_SIZE: usize = 16 << 10;
const PAD: usize = 64;

/// One GIF stream captured this frame, in issue order.
#[derive(Clone, Debug)]
pub enum GifItem {
    /// GIF channel source chain or normal transfer: (ram address, bytes) segments.
    Path3(Vec<(Option<u32>, Vec<u8>)>),
    /// MFIFO kick (0x2AEBB0): copy of the scratchpad packet.
    Vif(Vec<u8>),
}

pub struct Mem {
    pub ram: Vec<u8>,
    pub spr: Vec<u8>,
    pub hw: FxMap<u32, u32>,
    pub gif: Vec<GifItem>,
}

enum Loc {
    Ram(usize),
    Spr(usize),
    Hw,
}

#[inline]
fn loc(a: u32) -> Loc {
    if (0x7000_0000..0x7000_4000).contains(&a) {
        return Loc::Spr((a - 0x7000_0000) as usize);
    }
    if (0x1000_0000..0x1400_0000).contains(&a) || (0xb000_0000..0xc000_0000).contains(&a) {
        return Loc::Hw;
    }
    let p = (a & 0x1fff_ffff) as usize;
    if p < RAM_SIZE { Loc::Ram(p) } else { Loc::Hw }
}

impl Mem {
    pub fn new(elf: &[u8]) -> Mem {
        let mut m = Mem { ram: vec![0; RAM_SIZE + PAD], spr: vec![0; SPR_SIZE + PAD], hw: FxMap::default(), gif: Vec::new() };
        m.load_elf(elf);
        m
    }

    pub fn load_elf(&mut self, d: &[u8]) {
        let u32at = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
        let phoff = u32at(0x1c) as usize;
        let n = u16::from_le_bytes([d[0x2c], d[0x2d]]) as usize;
        for i in 0..n {
            let b = phoff + 32 * i;
            let (t, off, va, fsz) = (u32at(b), u32at(b + 4) as usize, u32at(b + 8) as usize, u32at(b + 16) as usize);
            if t == 1 && fsz != 0 {
                self.ram[va..va + fsz].copy_from_slice(&d[off..off + fsz]);
            }
        }
    }

    // ------------------------------------------------------------------ reads (ee_emu.Mem.rd)
    #[inline]
    fn rd_n(&self, a: u32, n: usize) -> u64 {
        let (buf, o) = match loc(a) {
            Loc::Ram(o) => (&self.ram, o),
            Loc::Spr(o) => (&self.spr, o),
            Loc::Hw => return if n == 4 { self.hw.get(&a).copied().unwrap_or(0) as u64 } else { 0 },
        };
        let mut v = 0u64;
        for i in 0..n {
            v |= (buf[o + i] as u64) << (8 * i);
        }
        v
    }
    #[inline]
    pub fn rd8(&self, a: u32) -> u8 {
        if a < RAM_SIZE as u32 { self.ram[a as usize] } else { self.rd_n(a, 1) as u8 }
    }
    #[inline]
    pub fn rd16(&self, a: u32) -> u16 {
        if a < RAM_SIZE as u32 {
            let o = a as usize;
            u16::from_le_bytes([self.ram[o], self.ram[o + 1]])
        } else {
            self.rd_n(a, 2) as u16
        }
    }
    #[inline]
    pub fn rd32(&self, a: u32) -> u32 {
        if a < RAM_SIZE as u32 {
            let o = a as usize;
            u32::from_le_bytes(self.ram[o..o + 4].try_into().unwrap())
        } else {
            self.rd_n(a, 4) as u32
        }
    }
    #[inline]
    pub fn rd64(&self, a: u32) -> u64 {
        if a < RAM_SIZE as u32 {
            let o = a as usize;
            u64::from_le_bytes(self.ram[o..o + 8].try_into().unwrap())
        } else {
            self.rd_n(a, 8)
        }
    }
    pub fn rf32(&self, a: u32) -> f32 {
        f32::from_bits(self.rd32(a))
    }

    // ------------------------------------------------------------------ writes
    /// ee_emu.Mem.wr: RAM / scratchpad only, everything else dropped.
    #[inline]
    pub fn raw_wr(&mut self, a: u32, n: usize, v: u64) {
        let (buf, o) = match loc(a) {
            Loc::Ram(o) => (&mut self.ram, o),
            Loc::Spr(o) => (&mut self.spr, o),
            Loc::Hw => return,
        };
        for i in 0..n {
            buf[o + i] = (v >> (8 * i)) as u8;
        }
    }

    /// menu_ref.Machine._memwr: hardware register writes are kept (and DMA starts captured).
    #[inline]
    pub fn wr(&mut self, a: u32, n: usize, v: u64) {
        if a < RAM_SIZE as u32 {
            let o = a as usize;
            match n {
                1 => self.ram[o] = v as u8,
                2 => self.ram[o..o + 2].copy_from_slice(&(v as u16).to_le_bytes()),
                4 => self.ram[o..o + 4].copy_from_slice(&(v as u32).to_le_bytes()),
                _ => self.ram[o..o + 8].copy_from_slice(&v.to_le_bytes()),
            }
            return;
        }
        if (0x1000_0000..0x1400_0000).contains(&a) {
            self.hw_wr(a, v);
            return;
        }
        self.raw_wr(a, n, v);
    }

    fn hw_wr(&mut self, a: u32, mut v: u64) {
        if a == 0x1000_A000 && v & 0x100 != 0 {
            if v & 4 != 0 {
                let tadr = self.hw.get(&0x1000_A030).copied().unwrap_or(0);
                let segs = self.chain_segments(tadr, 100_000);
                self.gif.push(GifItem::Path3(segs));
            } else {
                let madr = self.hw.get(&0x1000_A010).copied().unwrap_or(0);
                let qwc = self.hw.get(&0x1000_A020).copied().unwrap_or(0);
                let d = self.rd_bytes(madr, 16 * qwc as usize);
                self.gif.push(GifItem::Path3(vec![(Some(madr), d)]));
            }
        }
        if a & 0xfff == 0 && (0x1000_8000..=0x1000_E000).contains(&a) {
            v &= !0x100;
        }
        self.hw.insert(a, v as u32);
    }

    /// menu_ref.Machine.rd: scratchpad or RAM (address & 0x1FFFFFF), truncated at the end.
    pub fn slice(&self, a: u32, n: usize) -> &[u8] {
        if (0x7000_0000..0x7000_4000).contains(&a) {
            let o = (a - 0x7000_0000) as usize;
            return &self.spr[o..o.saturating_add(n).min(SPR_SIZE).max(o)];
        }
        let o = (a & 0x1ff_ffff) as usize;
        &self.ram[o..o.saturating_add(n).min(RAM_SIZE).max(o)]
    }
    pub fn rd_bytes(&self, a: u32, n: usize) -> Vec<u8> {
        self.slice(a, n).to_vec()
    }

    fn rd_q(&self, a: u32) -> u64 {
        let b = self.rd_bytes(a, 8);
        let mut x = [0u8; 8];
        x[..b.len()].copy_from_slice(&b);
        u64::from_le_bytes(x)
    }

    /// GIF channel source chain -> [(address, data)] (menu_ref.Machine.chain_segments).
    pub fn chain_segments(&self, tadr: u32, limit: usize) -> Vec<(Option<u32>, Vec<u8>)> {
        let mut out = Vec::new();
        let mut stack: Vec<u32> = Vec::new();
        let mut a = tadr;
        for _ in 0..limit {
            let t0 = self.rd_q(a);
            let qwc = (t0 & 0xffff) as u32;
            let tid = (t0 >> 28) & 7;
            let mut addr = ((t0 >> 32) & 0x7fff_ffff) as u32;
            if (t0 >> 63) & 1 != 0 {
                addr |= 0x7000_0000;
            }
            if matches!(tid, 0 | 3 | 4) {
                out.push((Some(addr), self.rd_bytes(addr, 16 * qwc as usize)));
                if tid == 0 {
                    break;
                }
                a = a.wrapping_add(16);
            } else {
                let s = a.wrapping_add(16);
                out.push((Some(s), self.rd_bytes(s, 16 * qwc as usize)));
                match tid {
                    1 => a = a.wrapping_add(16 + 16 * qwc),
                    2 => a = addr,
                    5 => {
                        stack.push(a.wrapping_add(16 + 16 * qwc));
                        a = addr;
                    }
                    6 if !stack.is_empty() => a = stack.pop().unwrap(),
                    _ => break,
                }
            }
        }
        out
    }

    /// Copy of the bytes at a0 for the MFIFO kick (scratchpad or RAM; hardware -> empty).
    pub fn kick_bytes(&self, a: u32, n: usize) -> Vec<u8> {
        match loc(a) {
            Loc::Ram(o) => self.ram[o..o.saturating_add(n).min(RAM_SIZE).max(o)].to_vec(),
            Loc::Spr(o) => self.spr[o..o.saturating_add(n).min(SPR_SIZE).max(o)].to_vec(),
            Loc::Hw => Vec::new(),
        }
    }

    pub fn ram(&self) -> &[u8] {
        &self.ram[..RAM_SIZE]
    }
}
