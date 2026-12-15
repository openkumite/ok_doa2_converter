#![allow(clippy::all)] // the user's EE emulator, as written
//! `ee`: DOA2 Hardcore (SLPS_250.26) running on a Rust port of the pure-Python EE emulator
//! (docs/formats/ee_emu.py + docs/formats/menu_ref.py).  Native (rlib, used by `doa2conv game`) and
//! WebAssembly (cdylib, see wasm.rs for the C ABI).  One `Machine::step()` = one game frame; the frame's
//! JSON record (camera, bones, 3D chunk draws, 2D draw records, events, loads) is left in `Machine::json`.

pub mod cpu;
pub mod gs;
pub mod json;
pub mod machine;
pub mod mem;
#[cfg(all(target_arch = "wasm32", feature = "standalone"))]
pub mod wasm;

pub use machine::{button, FileSource, Machine, StepResult};

/// FxHash-style hasher (deterministic, fast, no OS randomness needed on wasm).
#[derive(Default, Clone, Copy)]
pub struct FxHasher(u64);

impl std::hash::Hasher for FxHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ b as u64).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
        }
    }
    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.0 = (self.0.rotate_left(5) ^ i as u64).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

pub type FxMap<K, V> = std::collections::HashMap<K, V, std::hash::BuildHasherDefault<FxHasher>>;
pub type FxSet<K> = std::collections::HashSet<K, std::hash::BuildHasherDefault<FxHasher>>;

/// zlib-compatible CRC-32 (slicing by 8).
pub fn crc32(data: &[u8]) -> u32 {
    static TABLES: std::sync::OnceLock<Box<[[u32; 256]; 8]>> = std::sync::OnceLock::new();
    let t = TABLES.get_or_init(|| {
        let mut t = Box::new([[0u32; 256]; 8]);
        for i in 0..256u32 {
            let mut c = i;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            t[0][i as usize] = c;
        }
        for i in 0..256 {
            for k in 1..8 {
                let p = t[k - 1][i];
                t[k][i] = (p >> 8) ^ t[0][(p & 0xff) as usize];
            }
        }
        t
    });
    let mut c = !0u32;
    let mut chunks = data.chunks_exact(8);
    for ch in &mut chunks {
        let lo = u32::from_le_bytes(ch[0..4].try_into().unwrap()) ^ c;
        let hi = u32::from_le_bytes(ch[4..8].try_into().unwrap());
        c = t[7][(lo & 0xff) as usize]
            ^ t[6][((lo >> 8) & 0xff) as usize]
            ^ t[5][((lo >> 16) & 0xff) as usize]
            ^ t[4][(lo >> 24) as usize]
            ^ t[3][(hi & 0xff) as usize]
            ^ t[2][((hi >> 8) & 0xff) as usize]
            ^ t[1][((hi >> 16) & 0xff) as usize]
            ^ t[0][(hi >> 24) as usize];
    }
    for &b in chunks.remainder() {
        c = t[0][((c ^ b as u32) & 0xff) as usize] ^ (c >> 8);
    }
    !c
}

/// Pad script "start@400:3,down@700,circle@760": button pressed from frame F (step index, 0-based) for
/// H frames (default 2, like menu_ref.probe).  Returns (frame, hold, bits).
pub fn parse_script(s: &str) -> Result<Vec<(u32, u32, u16)>, String> {
    let mut out = Vec::new();
    for item in s.split(',').map(str::trim).filter(|x| !x.is_empty()) {
        let (name, rest) = item.split_once('@').ok_or_else(|| format!("bad script item {}", item))?;
        let (f, h) = match rest.split_once(':') {
            Some((f, h)) => (f, h.parse::<u32>().map_err(|e| e.to_string())?),
            None => (rest, 2),
        };
        let f: u32 = f.parse().map_err(|_| format!("bad frame in {}", item))?;
        let mut bits = 0u16;
        for b in name.split('+') {
            bits |= button(b).ok_or_else(|| format!("unknown button {}", b))?;
        }
        out.push((f, h, bits));
    }
    Ok(out)
}

/// Buttons held at step index `f` under a parsed script.
pub fn script_buttons(script: &[(u32, u32, u16)], f: u32) -> u16 {
    script.iter().filter(|(s, h, _)| f >= *s && f < s + h).fold(0, |a, x| a | x.2)
}
