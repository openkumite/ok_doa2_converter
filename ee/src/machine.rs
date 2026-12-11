//! The whole-game machine of menu_ref.py: boots SLPS_250.26 or SLUS_200.71 (`Release`) from main with the same HLE hooks
//! (IOP RPC file loads and sound-bank completion, SIF, libmc "no card", libpad, VSync = end of frame,
//! MFIFO kick, chunk draws, kernel syscall stubs, event log wrappers), and builds one JSON object per frame.

use crate::cpu::{Cpu, Flow, Ins, Op};
use crate::gs::{self, Gs, Owner};
use crate::json::Js;
use crate::mem::{GifItem, Mem};

/// One release's addresses: code the machine hooks and the RAM the frame JSON reads.
pub struct Release {
    pub boot: &'static str,
    /// VA of the ROM_00.BIN path records `{u32 0, char* "host0:..."}` (the first is bin/comon.mot)
    pub paths: u32,
    pub main: u32,
    /// stack top crt0's SetupThread gives main
    pub sp: u32,
    /// $gp crt0 sets (.reginfo)
    pub gp: u32,
    /// IOP reboot / module load, CD + display init, SIF RPC init, sound driver bind, sceSifInitRpc, printf
    pub stubs: [u32; 6],
    /// sceSifBindRpc / CallRpc / CheckStatRpc
    pub sif: [u32; 3],
    /// the game's IOP command function
    pub rpc: u32,
    /// the IOP completion counter the sound commands bump
    pub counter: u32,
    pub kick: u32,
    pub syncv: u32,
    /// sceMcSync / GetInfo / GetDir
    pub mc: [u32; 3],
    pub chunk_draw: [u32; 6],
    /// scePadGetSlotMax / GetState / InfoMode / Read
    pub pad: [u32; 4],
    /// kernel syscall stubs `li v1, n; syscall; jr ra; nop` (start, end)
    pub syscalls: (u32, u32),
    /// IOP wait (its caller is recorded)
    pub iop_wait: u32,
    /// se, se2, bgm, bgm_5428, bgm_59c0, bgm_5bb0, voice, sound queue (names are SLPS_250.26's)
    pub sound: [u32; 8],
    pub scene: u32,
    pub title_state: u32,
    pub menu_state: u32,
    /// the language byte set to 1 (USA) at step 3 (None: the release boots in English)
    pub lang: Option<u32>,
    pub stage_slot: u32,
    pub stage_of_slot: u32,
    pub cam: u32,
    pub bones: u32,
}

/// Japan (the user's addresses, docs/formats/menu.md).
pub const SLPS: Release = Release {
    boot: "SLPS_250.26",
    paths: 0x50B6D0,
    main: 0x2BA290,
    sp: 0x694F00,
    gp: 0x67F570,
    stubs: [0x2B8850, 0x2B4FA0, 0x2B87E8, 0x2B50A8, 0x3BEC88, 0x3B68F0],
    sif: [0x3BF2F8, 0x3BF4A8, 0x3BF660],
    rpc: 0x2B6010,
    counter: 0x5C1640,
    kick: 0x2AEBB0,
    syncv: 0x3A60F0,
    mc: [0x3B2930, 0x3B2A70, 0x3B2BA8],
    chunk_draw: [0x2AE890, 0x2AF298, 0x2AF468, 0x2AF5F8, 0x2AFB58, 0x2AFD20],
    pad: [0x3AC858, 0x3ABF88, 0x3AC260, 0x3ABF40],
    syscalls: (0x3BC400, 0x3BCC90),
    iop_wait: 0x2B4848,
    sound: [0x2B68A8, 0x2B6A08, 0x2B51F8, 0x2B5428, 0x2B59C0, 0x2B5BB0, 0x2B8328, 0x3B35E8],
    scene: 0x67B373,
    title_state: 0x67B38C,
    menu_state: 0x5E3608,
    lang: Some(0x4A6E2E),
    stage_slot: 0x67B1CE,
    stage_of_slot: 0x67B160,
    cam: 0x67B310,
    bones: 0x4A2D50,
};

/// USA: the same functions found in SLUS_200.71 (doa2core RE.md "SLUS_200.71").
pub const SLUS: Release = Release {
    boot: "SLUS_200.71",
    paths: 0x4F2580,
    main: 0x2B4318,
    sp: 0x667600,
    gp: 0x652970,
    stubs: [0x2B28D0, 0x2AF020, 0x2B2868, 0x2AF128, 0x3ADEC8, 0x3A5B48],
    sif: [0x3AE538, 0x3AE6E8, 0x3AE8A0],
    rpc: 0x2B0090,
    counter: 0x5A4700,
    kick: 0x2A8C20,
    syncv: 0x395348,
    mc: [0x3A1B88, 0x3A1CC8, 0x3A1E00],
    chunk_draw: [0x2A8900, 0x2A9308, 0x2A94D8, 0x2A9668, 0x2A9BC8, 0x2A9D90],
    pad: [0x39BAB0, 0x39B1E0, 0x39B4B8, 0x39B198],
    syscalls: (0x3AB640, 0x3ABED0),
    iop_wait: 0x2AE8B8,
    sound: [0x2B0928, 0x2B0A88, 0x2AF278, 0x2AF4A8, 0x2AFA40, 0x2AFC30, 0x2B23A8, 0x3A2840],
    scene: 0x64E4DF,
    title_state: 0x64E4F4,
    menu_state: 0x5C5B88,
    lang: None,
    stage_slot: 0x64E34E,
    stage_of_slot: 0x64E2E0,
    cam: 0x64E480,
    bones: 0x48C4E0,
};

pub const STEP_BUDGET: u64 = 60_000_000;

/// The release `elf` is: the one whose path records start with bin/comon.mot.
pub fn release(elf: &[u8]) -> Option<&'static Release> {
    [&SLPS, &SLUS].into_iter().find(|r| path_table(elf, r).first().map(String::as_str) == Some("bin/comon.mot"))
}

/// pad bits as the game stores them
pub fn button(name: &str) -> Option<u16> {
    Some(match name {
        "select" => 0x0100,
        "l3" => 0x0200,
        "r3" => 0x0400,
        "start" => 0x0800,
        "up" => 0x1000,
        "right" => 0x2000,
        "down" => 0x4000,
        "left" => 0x8000,
        "l2" => 0x0001,
        "r2" => 0x0002,
        "l1" => 0x0004,
        "r1" => 0x0008,
        "triangle" => 0x0010,
        "circle" => 0x0020,
        "cross" => 0x0040,
        "square" => 0x0080,
        _ => return None,
    })
}

/// Game file access by host file index (the ELF path table index); the path is given for convenience.
pub trait FileSource {
    fn read(&mut self, idx: u32, path: &str) -> Option<Vec<u8>>;
}

/// Reads `<root>/<path>` (native).
#[cfg(not(target_arch = "wasm32"))]
pub struct DirFiles(pub std::path::PathBuf);

#[cfg(not(target_arch = "wasm32"))]
impl FileSource for DirFiles {
    fn read(&mut self, _idx: u32, path: &str) -> Option<Vec<u8>> {
        std::fs::read(self.0.join(path)).ok()
    }
}

/// ELF path table: the host file paths (without the device prefix), up to the first record that is not one.
pub fn path_table(elf: &[u8], r: &Release) -> Vec<String> {
    let u32at = |o: usize| elf.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    // both releases load the executable at 0x200000 from file offset 0x1000
    let off = |va: u32| (va as usize).checked_sub(0x1FF000);
    let mut out = Vec::new();
    while let Some(o) = off(r.paths + 8 * out.len() as u32 + 4).and_then(u32at).and_then(off) {
        let Some(s) = elf.get(o..).and_then(|t| t.split(|&c| c == 0).next()) else { break };
        let Some(p) = s.strip_prefix(b"host0:") else { break };
        out.push(p.iter().map(|&c| c as char).collect());
    }
    out
}

#[derive(Clone, Debug)]
pub struct Loaded {
    pub start: u32,
    pub end: u32,
    pub idx: u32,
    /// tgs chunks: (start, end, class, image ordinal)
    pub tgs: Option<Vec<(u32, u32, u32, i32)>>,
    /// psp mesh table: chunk k spans offs[k]+0x18 .. (offs[k+1] or meshTableOff)+0x18
    pub psp: Option<Vec<u32>>,
}

#[derive(Clone, Copy)]
enum WrapCb {
    Caller,
    Ev(&'static str, usize),
}

#[derive(Clone, Copy)]
enum Hook {
    Ret(u64),
    Bind,
    Rpc,
    Kick,
    SyncV,
    McSync,
    /// sceMcGetInfo / GetDir: no card at once; McSync reports this libmc function number
    McCall(u32),
    ChunkDraw(u32),
    PadSlotMax,
    PadInfoMode,
    PadRead,
    Wrap(u32, Ins, WrapCb),
}

pub struct Event {
    pub frame: u32,
    pub kind: &'static str,
    pub args: Vec<u32>,
    pub ra: u32,
}

pub struct Draw3d {
    pub func: u32,
    pub ra: u32,
    pub ptr: u32,
    pub a1: u32,
    pub a2: u32,
    pub a3: u32,
    pub f12: f32,
    pub m: [f32; 16],
    pub file: Option<u32>,
    pub chunk: Option<u32>,
}

pub enum StepResult {
    Frame,
    Returned,
}

pub struct Machine {
    pub r: &'static Release,
    pub c: Cpu,
    pub frame: u32,
    /// number of step() calls (the boot loop index of gen_menu / menu_ref.boot)
    pub steps: u32,
    pub buttons: u16,
    pub pad2: u16,
    /// a second pad is plugged in (port 1 reads `pad2`); off by default, as the runs recorded so far had one
    pub two_pads: bool,
    pub loaded: Vec<Loaded>,
    pub loads: Vec<String>,
    pub events: Vec<Event>,
    pub draws: Vec<Draw3d>,
    pub caller: u32,
    pub paths: Vec<String>,
    pub gs: Gs,
    pub crc: bool,
    /// the last memory card function started (`Hook::McCall`)
    mc_func: u32,
    /// instructions executed (all frames)
    pub icount: u64,
    hooks: Vec<Hook>,
    files: Box<dyn FileSource>,
    pub json: String,
}

fn tgs_chunks(d: &[u8]) -> Option<Vec<(u32, u32, u32, i32)>> {
    let u = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let n = u(8)? as usize;
    let offs: Vec<u32> = (0..n).map(|k| u(0x30 + 4 * k)).collect::<Option<_>>()?;
    let mut res = Vec::new();
    let mut img = -1;
    for (k, &o) in offs.iter().enumerate() {
        let misc = u(o as usize)?;
        if misc & 3 == 0 {
            img += 1;
        }
        let e = if k + 1 < n { offs[k + 1] } else { d.len() as u32 };
        res.push((o, e, misc & 3, img));
    }
    Some(res)
}

fn psp_offs(d: &[u8]) -> Option<Vec<u32>> {
    let u = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    if u(0)? != 0x18 {
        return None;
    }
    let (mt, nm) = (u(4)? as usize, u(12)? as usize);
    let mut v: Vec<u32> = (0..nm).map(|k| u(mt + 4 * k)).collect::<Option<_>>()?;
    v.push(mt as u32);
    Some(v)
}

impl Machine {
    pub fn new(elf: &[u8], files: Box<dyn FileSource>) -> Result<Machine, String> {
        let r = release(elf).ok_or("not SLUS_200.71 or SLPS_250.26 (no ROM_00.BIN path records where they are)")?;
        let m = Mem::new(elf);
        let mut c = Cpu::new(m);
        c.r[29] = r.sp as u64;
        c.r[28] = r.gp as u64;
        let mut mm = Machine {
            r,
            c,
            frame: 0,
            steps: 0,
            buttons: 0,
            pad2: 0,
            two_pads: false,
            loaded: Vec::new(),
            loads: Vec::new(),
            events: Vec::new(),
            draws: Vec::new(),
            caller: 0,
            paths: path_table(elf, r),
            gs: Gs::new(),
            crc: false,
            mc_func: 0,
            icount: 0,
            hooks: Vec::new(),
            files,
            json: String::new(),
        };
        mm.install_hooks();
        mm.c.pc = r.main;
        mm.c.r[31] = 0xff0;
        Ok(mm)
    }

    fn hook(&mut self, pc: u32, h: Hook) {
        let id = self.hooks.len() as u32;
        self.hooks.push(h);
        self.c.hookmap.insert(pc, id);
    }

    fn install_hooks(&mut self) {
        let r = self.r;
        for a in r.stubs {
            self.hook(a, Hook::Ret(0));
        }
        self.hook(r.sif[0], Hook::Bind);
        self.hook(r.sif[1], Hook::Ret(0));
        self.hook(r.sif[2], Hook::Ret(0));
        self.hook(r.rpc, Hook::Rpc);
        self.hook(r.kick, Hook::Kick);
        self.hook(r.syncv, Hook::SyncV);
        self.hook(r.mc[0], Hook::McSync);
        self.hook(r.mc[1], Hook::McCall(1));
        self.hook(r.mc[2], Hook::McCall(0xD));
        // (EE_REAL_DRAWS set: the chunk draws run as the game's code, building their VU1 packets; no draws3d)
        if std::env::var_os("EE_REAL_DRAWS").is_none() {
            for a in r.chunk_draw {
                self.hook(a, Hook::ChunkDraw(a));
            }
        }
        self.hook(r.pad[0], Hook::PadSlotMax);
        self.hook(r.pad[1], Hook::Ret(6));
        self.hook(r.pad[2], Hook::PadInfoMode);
        self.hook(r.pad[3], Hook::PadRead);
        let mut pc = r.syscalls.0;
        while pc < r.syscalls.1 {
            let w = self.c.m.rd32(pc);
            if w & 0xffff_0000 == 0x2403_0000 {
                let v: i64 = match w as u16 as i16 {
                    120 => -1,
                    119 => 1,
                    64 => 1,
                    -120 => -1,
                    _ => 0,
                };
                self.hook(pc, Hook::Ret(v as u64));
            }
            pc += 16;
        }
        let first = self.c.decode(r.iop_wait);
        self.hook(r.iop_wait, Hook::Wrap(r.iop_wait, first, WrapCb::Caller));
        let [se, se2, bgm, b5428, b59c0, b5bb0, voice, sq] = r.sound;
        for (a, kind, n) in [
            (se, "se", 1usize),
            (se2, "se2", 2),
            (bgm, "bgm", 1),
            (b5428, "bgm_5428", 2),
            (b59c0, "bgm_59c0", 2),
            (b5bb0, "bgm_5bb0", 2),
            (voice, "voice", 1),
            (sq, "sq", 3),
        ] {
            let first = self.c.decode(a);
            self.hook(a, Hook::Wrap(a, first, WrapCb::Ev(kind, n)));
        }
    }

    fn ret(&mut self, v: u64) {
        self.c.sr(2, v);
        self.c.pc = self.c.r[31] as u32;
    }

    pub fn u8(&self, a: u32) -> u8 {
        self.c.m.rd8(a)
    }

    /// RAM address -> loaded file (index into `loaded`) and offset in it.
    fn find_loaded(&self, addr: u32) -> Option<(usize, u32)> {
        let a = addr & 0x1ff_ffff;
        self.loaded.iter().position(|l| l.start <= a && a < l.end).map(|k| (k, a - self.loaded[k].start))
    }

    /// menu_ref.Machine.owner reduced to what the records use (path, image ordinal).
    pub fn owner(&self, addr: u32) -> Option<Owner> {
        let (k, o) = self.find_loaded(addr)?;
        let l = &self.loaded[k];
        if let Some(ch) = &l.tgs {
            for &(co, ce, _cls, img) in ch {
                if co <= o && o < ce {
                    return Some(Owner { file: l.idx, img: Some(img) });
                }
            }
        }
        Some(Owner { file: l.idx, img: None })
    }

    fn loadfile(&mut self, idx: u32, dst: u32) -> Result<(), String> {
        let p = self.paths.get(idx as usize).ok_or_else(|| format!("file index {} out of range", idx))?.clone();
        let d = self.files.read(idx, &p).ok_or_else(|| format!("cannot read file {} {}", idx, p))?;
        let a = (dst & 0x1ff_ffff) as usize;
        let n = d.len().min(crate::mem::RAM_SIZE - a);
        self.c.m.ram[a..a + n].copy_from_slice(&d[..n]);
        let tgs = if d.starts_with(b"tgs\0") { tgs_chunks(&d) } else { None };
        let psp = if p.ends_with(".psp") { psp_offs(&d) } else { None };
        self.loads.push(p);
        let (s, e) = (a as u32, (a + d.len()) as u32);
        self.loaded.retain(|x| x.end <= s || x.start >= e);
        self.loaded.push(Loaded { start: s, end: e, idx, tgs, psp });
        Ok(())
    }

    fn rpc(&mut self) -> Result<(), String> {
        let cmd = self.c.r[4] as u32;
        let a1 = self.c.r[5] as u32;
        let args: Vec<u32> =
            if (0x100000..0x2000000).contains(&a1) { (0..6).map(|i| self.c.m.rd32(a1.wrapping_add(4 * i))).collect() } else { vec![a1] };
        if cmd == 0xC00 {
            if args.len() < 3 {
                return Err("rpc 0xC00 without argument block".into());
            }
            self.loadfile(args[0], args[1])?;
            let v = self.c.m.rd32(args[2]).wrapping_add(1);
            self.c.m.wr(args[2], 4, v as u64);
        } else if matches!(cmd, 0xE01 | 0xF01 | 0xF81) {
            let v = self.c.m.rd32(self.r.counter).wrapping_add(1);
            self.c.m.wr(self.r.counter, 4, v as u64);
        }
        // every other IOP command (sound driver, streams) is reported, for the browser's audio side
        if !matches!(cmd, 0xC00 | 0x8C00 | 0x8E00 | 0xB00) {
            let mut a = vec![cmd];
            a.extend(args.iter().copied());
            self.events.push(Event { frame: self.frame, kind: "iop", args: a, ra: self.c.r[31] as u32 });
        }
        self.ret(0);
        Ok(())
    }

    /// Returns Ok(true) at the end of a frame.
    fn run_hook(&mut self, id: u32) -> Result<bool, String> {
        let h = self.hooks[id as usize];
        match h {
            Hook::Ret(v) => self.ret(v),
            Hook::Bind => {
                let a = (self.c.r[4] as u32).wrapping_add(0x24);
                self.c.m.wr(a, 4, 0x12345678);
                self.ret(0);
            }
            Hook::Rpc => self.rpc()?,
            Hook::Kick => {
                let a0 = self.c.r[4] as u32;
                let a1 = self.c.r[5] as u32;
                let d = self.c.m.kick_bytes(a0, 16usize.saturating_mul(a1 as usize));
                self.c.m.gif.push(GifItem::Vif(d));
                self.c.pc = self.c.r[31] as u32;
            }
            Hook::SyncV => {
                self.frame += 1;
                self.ret((self.frame & 1) as u64);
                return Ok(true);
            }
            Hook::McCall(f) => {
                self.mc_func = f;
                self.ret(0);
            }
            Hook::McSync => {
                // SLUS_200.71 dispatches on the finished function's number
                let cmd = self.c.r[5] as u32;
                if cmd != 0 {
                    self.c.m.wr(cmd, 4, self.mc_func as u64);
                }
                let res = self.c.r[6] as u32;
                if res != 0 {
                    self.c.m.wr(res, 4, 0xffff_fff5);
                }
                self.ret(1);
            }
            Hook::ChunkDraw(func) => {
                let ptr = self.c.r[4] as u32;
                let mut m = [0f32; 16];
                for r in 0..4 {
                    m[4 * r..4 * r + 4].copy_from_slice(&self.c.vf[24 + r]);
                }
                let (file, chunk) = match self.find_loaded(ptr) {
                    Some((k, o)) => {
                        let l = &self.loaded[k];
                        let ch = l.psp.as_ref().and_then(|offs| {
                            (0..offs.len() - 1).find(|&j| offs[j] + 0x18 <= o && o < offs[j + 1] + 0x18).map(|j| j as u32)
                        });
                        (Some(l.idx), ch)
                    }
                    None => (None, None),
                };
                self.draws.push(Draw3d {
                    func,
                    ra: self.c.r[31] as u32,
                    ptr,
                    a1: self.c.r[5] as u32,
                    a2: self.c.r[6] as u32,
                    a3: self.c.r[7] as u32,
                    f12: f32::from_bits(self.c.f[12]),
                    m,
                    file,
                    chunk,
                });
                self.c.pc = self.c.r[31] as u32;
            }
            Hook::PadSlotMax => self.ret(if self.c.r[4] == 0 || (self.two_pads && self.c.r[4] == 1) { 1 } else { 0 }),
            Hook::PadInfoMode => self.ret(if self.c.r[6] == 1 { 7 } else { 0 }),
            Hook::PadRead => {
                let buf = self.c.r[6] as u32;
                let b = !if self.c.r[4] == 1 { self.pad2 } else { self.buttons };
                let bytes = [0u8, 0x73, (b >> 8) as u8, b as u8, 0x80, 0x80, 0x80, 0x80];
                for i in 0..32u32 {
                    let x = if (i as usize) < 8 { bytes[i as usize] } else { 0 };
                    self.c.m.raw_wr(buf.wrapping_add(i), 1, x as u64);
                }
                self.ret(32);
            }
            Hook::Wrap(addr, first, cb) => {
                match cb {
                    WrapCb::Caller => self.caller = self.c.r[31] as u32,
                    WrapCb::Ev(kind, n) => {
                        let mut args: Vec<u32> = (0..n).map(|i| self.c.r[4 + i] as u32).collect();
                        if kind == "sq" {
                            // sound driver command queue (queue, port, cmd*): append the 8 command bytes
                            let p = self.c.r[6] as u32;
                            args.extend((0..8).map(|i| self.c.m.rd8(p.wrapping_add(i)) as u32));
                        }
                        self.events.push(Event { frame: self.frame, kind, args, ra: self.c.r[31] as u32 });
                    }
                }
                match self.c.exec(addr, first) {
                    Flow::Next => {}
                    Flow::Err => return Err(self.c.err.clone()),
                    _ => return Err(format!("branch at wrapped entry {:x}", addr)),
                }
                self.c.pc = addr.wrapping_add(4);
            }
        }
        Ok(false)
    }

    /// ee_emu.CPU.run until stop_pc or the end of a frame.
    fn run(&mut self, stop: u32, budget: u64) -> Result<StepResult, String> {
        let mut n: u64 = 0;
        loop {
            let pc = self.c.pc;
            if pc == stop {
                self.icount += n;
                return Ok(StepResult::Returned);
            }
            let ins = self.c.fetch(pc);
            if ins.op == Op::Hook {
                if self.run_hook(ins.imm)? {
                    self.icount += n;
                    return Ok(StepResult::Frame);
                }
                continue;
            }
            match self.c.exec(pc, ins) {
                Flow::Next => self.c.pc = pc.wrapping_add(4),
                Flow::Br(t) => {
                    let d = self.c.fetch_delay(pc.wrapping_add(4));
                    match self.c.exec(pc.wrapping_add(4), d) {
                        Flow::Next => {}
                        Flow::Err => return Err(self.c.err.clone()),
                        _ => return Err(format!("branch in delay slot at {:x}", pc.wrapping_add(4))),
                    }
                    n += 1;
                    self.c.pc = t;
                }
                Flow::Skip(t) => self.c.pc = t,
                Flow::Err => return Err(self.c.err.clone()),
            }
            n += 1;
            if n > budget {
                return Err(format!("budget exceeded at {:x}", self.c.pc));
            }
        }
    }

    /// One game frame (menu_ref.Machine.step + gs_frame) and its JSON record in `self.json`.
    pub fn step(&mut self) -> Result<StepResult, String> {
        if let (3, Some(lang)) = (self.steps, self.r.lang) {
            self.c.m.wr(lang, 1, 1); // USA language, as gen_menu / menu_ref.boot
        }
        self.steps += 1;
        self.c.m.gif.clear();
        self.draws.clear();
        self.events.clear();
        self.loads.clear();
        let r = self.run(0xff0, STEP_BUDGET)?;
        self.gs_frame();
        self.build_json();
        Ok(r)
    }

    fn vif_words(&self, kick: &[u8]) -> Vec<(u32, Option<u32>)> {
        // cur = (in kick?, offset or address)
        let mut words = Vec::new();
        let mut stack: Vec<(bool, u32)> = Vec::new();
        let mut cur: Option<(bool, u32)> = Some((true, 0));
        let m = &self.c.m;
        let rdq = |c: (bool, u32), nq: usize| -> &[u8] {
            if c.0 {
                let s = (c.1 as usize).min(kick.len());
                &kick[s..(s + 16 * nq).min(kick.len())]
            } else {
                m.slice(c.1, 16 * nq)
            }
        };
        for _ in 0..100_000 {
            let Some(c) = cur else { break };
            if c.0 && c.1 as usize + 16 > kick.len() {
                break;
            }
            let t = rdq(c, 1);
            if t.len() < 16 {
                break;
            }
            let w = |k: usize| u32::from_le_bytes(t[4 * k..4 * k + 4].try_into().unwrap());
            let (t0, t1, t2, t3) = (w(0), w(1), w(2), w(3));
            let qwc = (t0 & 0xffff) as usize;
            let tid = (t0 >> 28) & 7;
            let addr = (t1 & 0x7fff_ffff) | if t1 >> 31 != 0 { 0x7000_0000 } else { 0 };
            words.extend_from_slice(&[(0, None), (0, None), (t2, None), (t3, None)]);
            let nxt = (c.0, c.1.wrapping_add(16));
            let (src, mut after) = if matches!(tid, 0 | 3 | 4) { ((false, addr), Some(nxt)) } else { (nxt, Some((nxt.0, nxt.1.wrapping_add(16 * qwc as u32)))) };
            if !matches!(tid, 0 | 3 | 4) {
                if tid == 5 {
                    stack.push(after.unwrap());
                    after = Some((false, addr));
                } else if tid == 6 {
                    after = stack.pop();
                }
            }
            let b = rdq(src, qwc);
            for k in 0..b.len() / 4 {
                let v = u32::from_le_bytes(b[4 * k..4 * k + 4].try_into().unwrap());
                words.push((v, if src.0 { None } else { Some(src.1.wrapping_add(4 * k as u32)) }));
            }
            if tid == 0 {
                break;
            }
            cur = after;
        }
        words
    }

    fn gs_frame(&mut self) {
        let items = std::mem::take(&mut self.c.m.gif);
        let mut gs = std::mem::take(&mut self.gs);
        gs.out.clear();
        {
            let resolve = |a: u32| self.owner(a);
            for it in &items {
                match it {
                    GifItem::Vif(data) => {
                        gs.path = 2;
                        let words = self.vif_words(data);
                        for (src, seg) in gs::vif_direct(&words) {
                            gs.feed(&[(src, &seg)], &resolve);
                        }
                    }
                    GifItem::Path3(segs) => {
                        gs.path = 3;
                        let s: Vec<(Option<u32>, &[u8])> = segs.iter().map(|(a, b)| (*a, b.as_slice())).collect();
                        gs.feed(&s, &resolve);
                    }
                }
            }
        }
        self.gs = gs;
        self.c.m.gif = items;
    }

    pub fn ram_crc(&self) -> u32 {
        crate::crc32(self.c.m.ram())
    }

    fn build_json(&mut self) {
        let mut js = Js::new();
        let m = &self.c.m;
        let r = self.r;
        let scene = m.rd8(r.scene);
        let slot = m.rd8(r.stage_slot);
        js.raw("{");
        js.key("frame");
        js.int(self.frame as i64);
        js.key("scene");
        js.int(scene as i64);
        js.key("menu_state");
        js.int(m.rd8(r.menu_state) as i64);
        js.key("title_state");
        js.int(m.rd8(r.title_state) as i64);
        js.key("stage_slot");
        js.int(slot as i64);
        js.key("stage");
        js.int(m.rd8(r.stage_of_slot.wrapping_add(slot as u32)) as i64);
        js.key("cam");
        js.raw("{");
        for (k, a, n) in [("eye", r.cam, 3), ("tgt", r.cam + 0x10, 3)] {
            js.key(k);
            js.raw("[");
            for i in 0..n {
                js.sep();
                js.f32(m.rf32(a + 4 * i));
            }
            js.raw("]");
        }
        js.key("fov");
        js.f32(m.rf32(r.cam + 0x20));
        js.raw("}");
        js.key("bones");
        js.raw("[");
        if scene == 1 {
            for p in 0..2u32 {
                js.sep();
                js.raw("[");
                for b in 0..23u32 {
                    js.sep();
                    js.raw("[");
                    for i in 0..16u32 {
                        js.sep();
                        js.f32(m.rf32(r.bones + p * 0x5C0 + b * 64 + 4 * i));
                    }
                    js.raw("]");
                }
                js.raw("]");
            }
        }
        js.raw("]");
        js.key("draws3d");
        js.raw("[");
        for d in &self.draws {
            js.sep();
            js.raw("{");
            js.key("file");
            match d.file {
                Some(f) => js.str(&self.paths[f as usize]),
                None => js.null(),
            }
            js.key("chunk");
            match d.chunk {
                Some(k) => js.int(k as i64),
                None => js.null(),
            }
            js.key("fn");
            js.str(&format!("0x{:x}", d.func));
            js.key("ra");
            js.str(&format!("0x{:x}", d.ra));
            js.key("ptr");
            js.int(d.ptr as i64);
            js.key("a1");
            js.int(d.a1 as i64);
            js.key("a2");
            js.int(d.a2 as i64);
            js.key("a3");
            js.int(d.a3 as i64);
            js.key("f12");
            js.f32(d.f12);
            js.key("m");
            js.raw("[");
            for x in d.m {
                js.sep();
                js.f32(x);
            }
            js.raw("]}");
        }
        js.raw("]");
        js.key("draws2d");
        js.raw("[");
        for p in &self.gs.out {
            gs::write_record(&mut js, p, &self.gs, &self.paths);
        }
        js.raw("]");
        js.key("events");
        js.raw("[");
        for e in &self.events {
            js.sep();
            js.raw("{");
            js.key("kind");
            js.str(e.kind);
            js.key("args");
            js.raw("[");
            for a in &e.args {
                js.sep();
                js.int(*a as i64);
            }
            js.raw("]");
            js.key("ra");
            js.int(e.ra as i64);
            js.key("frame");
            js.int(e.frame as i64);
            js.raw("}");
        }
        js.raw("]");
        js.key("loads");
        js.raw("[");
        for l in &self.loads {
            js.sep();
            js.str(l);
        }
        js.raw("]");
        if self.c.vcall != 0 {
            js.key("vcallms");
            js.int(self.c.vcall as i64);
        }
        if self.crc {
            js.key("ram_crc");
            js.int(self.ram_crc() as i64);
        }
        js.raw("}");
        self.json = js.s;
    }

    // ------------------------------------------------------------------ state
    /// Raw machine state: RAM, scratchpad, hardware registers, CPU registers, frame counters, loaded files.
    pub fn save_state(&self) -> Vec<u8> {
        let c = &self.c;
        let mut o = Vec::with_capacity(crate::mem::RAM_SIZE + 65536);
        o.extend_from_slice(b"EEST0001");
        o.extend_from_slice(c.m.ram());
        o.extend_from_slice(&c.m.spr[..crate::mem::SPR_SIZE]);
        let p32 = |o: &mut Vec<u8>, v: u32| o.extend_from_slice(&v.to_le_bytes());
        let p64 = |o: &mut Vec<u8>, v: u64| o.extend_from_slice(&v.to_le_bytes());
        let mut hw: Vec<(u32, u32)> = c.m.hw.iter().map(|(a, b)| (*a, *b)).collect();
        hw.sort();
        p32(&mut o, hw.len() as u32);
        for (a, v) in hw {
            p32(&mut o, a);
            p32(&mut o, v);
        }
        for i in 0..32 {
            p64(&mut o, c.r[i]);
            p64(&mut o, c.rh[i]);
        }
        for v in [c.hi, c.lo, c.hi1, c.lo1, c.sa, c.cop0count] {
            p64(&mut o, v);
        }
        for i in 0..32 {
            p32(&mut o, c.f[i]);
        }
        p32(&mut o, c.facc.to_bits());
        p32(&mut o, c.fcc as u32);
        for i in 0..32 {
            for k in 0..4 {
                p32(&mut o, c.vf[i][k].to_bits());
            }
        }
        for i in 0..32 {
            p32(&mut o, c.vi[i]);
        }
        for k in 0..4 {
            p32(&mut o, c.acc[k].to_bits());
        }
        p32(&mut o, c.q.to_bits());
        p32(&mut o, c.i.to_bits());
        p32(&mut o, c.pc);
        p32(&mut o, self.frame);
        p32(&mut o, self.steps);
        p32(&mut o, self.loaded.len() as u32);
        for l in &self.loaded {
            p32(&mut o, l.start);
            p32(&mut o, l.end);
            p32(&mut o, l.idx);
        }
        o
    }

    pub fn load_state(&mut self, d: &[u8]) -> Result<(), String> {
        if d.len() < 8 + crate::mem::RAM_SIZE + crate::mem::SPR_SIZE || &d[..8] != b"EEST0001" {
            return Err("bad state".into());
        }
        let mut p = 8usize;
        let ram = crate::mem::RAM_SIZE;
        self.c.m.ram[..ram].copy_from_slice(&d[p..p + ram]);
        p += ram;
        let spr = crate::mem::SPR_SIZE;
        self.c.m.spr[..spr].copy_from_slice(&d[p..p + spr]);
        p += spr;
        let mut g32 = || -> Result<u32, String> {
            let v = d.get(p..p + 4).ok_or("truncated state")?;
            p += 4;
            Ok(u32::from_le_bytes(v.try_into().unwrap()))
        };
        let mut hw = crate::FxMap::default();
        for _ in 0..g32()? {
            let a = g32()?;
            hw.insert(a, g32()?);
        }
        let g64 = |g: &mut dyn FnMut() -> Result<u32, String>| -> Result<u64, String> { Ok(g()? as u64 | ((g()? as u64) << 32)) };
        let c = &mut self.c;
        c.m.hw = hw;
        for i in 0..32 {
            c.r[i] = g64(&mut g32)?;
            c.rh[i] = g64(&mut g32)?;
        }
        c.hi = g64(&mut g32)?;
        c.lo = g64(&mut g32)?;
        c.hi1 = g64(&mut g32)?;
        c.lo1 = g64(&mut g32)?;
        c.sa = g64(&mut g32)?;
        c.cop0count = g64(&mut g32)?;
        for i in 0..32 {
            c.f[i] = g32()?;
        }
        c.facc = f32::from_bits(g32()?);
        c.fcc = g32()? != 0;
        for i in 0..32 {
            for k in 0..4 {
                c.vf[i][k] = f32::from_bits(g32()?);
            }
        }
        for i in 0..32 {
            c.vi[i] = g32()?;
        }
        for k in 0..4 {
            c.acc[k] = f32::from_bits(g32()?);
        }
        c.q = f32::from_bits(g32()?);
        c.i = f32::from_bits(g32()?);
        c.pc = g32()?;
        self.frame = g32()?;
        self.steps = g32()?;
        let n = g32()?;
        let mut loaded = Vec::new();
        for _ in 0..n {
            let (s, e, idx) = (g32()?, g32()?, g32()?);
            loaded.push((s, e, idx));
        }
        // tgs / psp tables are rebuilt from the files
        self.loaded.clear();
        for (s, e, idx) in loaded {
            let p = self.paths.get(idx as usize).cloned().unwrap_or_default();
            let dd = self.files.read(idx, &p).unwrap_or_default();
            let tgs = if dd.starts_with(b"tgs\0") { tgs_chunks(&dd) } else { None };
            let psp = if p.ends_with(".psp") { psp_offs(&dd) } else { None };
            self.loaded.push(Loaded { start: s, end: e, idx, tgs, psp });
        }
        self.c.clear_cache();
        self.gs = Gs::new();
        Ok(())
    }
}
