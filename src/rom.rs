//! ROM_00.BIN archive: the file directory lives inside the game executable (SLPS_250.26)
//! as an array of `{char* path; u32 0}` records followed directly by `{u32 offset; u32 size}`
//! records (byte offsets into ROM_00.BIN). The tables are located by pattern so this also
//! works if the executable layout shifts between releases.

use anyhow::{bail, Context, Result};

#[derive(Debug, Clone, serde::Serialize)]
pub struct RomFile {
    pub index: usize,
    pub path: String,
    pub offset: u64,
    pub size: u64,
}

struct Elf<'a> {
    data: &'a [u8],
    segs: Vec<(usize, u32, usize)>, // file offset, vaddr, file size
}

impl<'a> Elf<'a> {
    fn parse(data: &'a [u8]) -> Result<Self> {
        if data.get(0..4) != Some(b"\x7fELF") {
            bail!("executable is not an ELF");
        }
        let u32_at = |o: usize| u32::from_le_bytes(data[o..o + 4].try_into().unwrap());
        let phoff = u32_at(0x1c) as usize;
        let phnum = u16::from_le_bytes(data[0x2c..0x2e].try_into().unwrap()) as usize;
        let segs = (0..phnum)
            .map(|i| phoff + i * 32)
            .filter(|&p| u32_at(p) == 1)
            .map(|p| (u32_at(p + 4) as usize, u32_at(p + 8), u32_at(p + 16) as usize))
            .collect();
        Ok(Self { data, segs })
    }

    fn u32(&self, o: usize) -> u32 {
        u32::from_le_bytes(self.data[o..o + 4].try_into().unwrap())
    }

    fn cstr_at_vaddr(&self, va: u32) -> Option<&'a [u8]> {
        let (off, base, size) = self.segs.iter().find(|(_, b, s)| va >= *b && va < b + *s as u32)?;
        let o = off + (va - base) as usize;
        let end = self.data[o..].iter().position(|&b| b == 0)?;
        let _ = size;
        Some(&self.data[o..o + end])
    }

    fn host_path(&self, va: u32) -> Option<String> {
        let s = self.cstr_at_vaddr(va)?;
        s.strip_prefix(b"host0:").map(|p| String::from_utf8_lossy(p).into_owned())
    }
}

pub fn read_directory(elf_bytes: &[u8], rom_size: u64) -> Result<Vec<RomFile>> {
    let elf = Elf::parse(elf_bytes)?;
    // Find the longest run of 8-byte records whose first word points at a "host0:" string.
    let (mut best_start, mut best_len) = (0usize, 0usize);
    let mut i = 0;
    while i + 8 <= elf.data.len() {
        let mut n = 0;
        while i + n * 8 + 8 <= elf.data.len() && elf.host_path(elf.u32(i + n * 8)).is_some() {
            n += 1;
        }
        if n > best_len {
            best_start = i;
            best_len = n;
        }
        i += if n > 0 { n * 8 } else { 4 };
    }
    if best_len < 100 {
        bail!("could not find the file path table in the executable");
    }
    // The offset/size table overlaps the last path record's zero word:
    // offset[k] = u32 at (end - 4 + 8k), size[k] = u32 at (end + 8k).
    let end = best_start + best_len * 8;
    let mut files = Vec::with_capacity(best_len);
    for k in 0..best_len {
        let path = elf.host_path(elf.u32(best_start + k * 8)).unwrap();
        let offset = elf.u32(end - 4 + k * 8) as u64;
        let size = elf.u32(end + k * 8) as u64;
        if offset % 2048 != 0 || offset + size > rom_size {
            bail!("directory entry {k} ({path}) out of range: off={offset:#x} size={size:#x}");
        }
        files.push(RomFile { index: k, path, offset, size });
    }
    Ok(files)
}

pub fn load(raw_dir: &std::path::Path) -> Result<(Vec<RomFile>, std::fs::File)> {
    let elf_path = std::fs::read_dir(raw_dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| p.file_name().map(|n| n.to_string_lossy().starts_with("SLPS_")).unwrap_or(false))
        .context("game executable SLPS_* not found")?;
    let rom = std::fs::File::open(raw_dir.join("ROM_00.BIN")).context("ROM_00.BIN")?;
    let size = rom.metadata()?.len();
    Ok((read_directory(&std::fs::read(&elf_path)?, size)?, rom))
}
