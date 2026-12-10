//! Minimal ISO9660 reader (PS2 DVDs are ISO9660 + UDF bridge; ISO9660 is enough).

use anyhow::{bail, Context, Result};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const SECTOR: u64 = 2048;

#[derive(Debug, Clone)]
pub struct IsoEntry {
    pub path: String,
    pub lba: u32,
    pub size: u32,
    pub is_dir: bool,
}

pub struct Iso {
    file: File,
}

impl Iso {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
        Ok(Self { file })
    }

    pub fn read_at(&mut self, offset: u64, len: usize) -> Result<Vec<u8>> {
        let mut buf = vec![0u8; len];
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.read_exact(&mut buf)?;
        Ok(buf)
    }

    pub fn read_entry(&mut self, e: &IsoEntry) -> Result<Vec<u8>> {
        self.read_at(e.lba as u64 * SECTOR, e.size as usize)
    }

    /// Walk the whole directory tree from the Primary Volume Descriptor.
    pub fn list(&mut self) -> Result<Vec<IsoEntry>> {
        let pvd = self.read_at(16 * SECTOR, SECTOR as usize)?;
        if &pvd[1..6] != b"CD001" || pvd[0] != 1 {
            bail!("not an ISO9660 image (no PVD at sector 16)");
        }
        let root = parse_record(&pvd[156..190]).context("bad root record")?;
        let mut out = Vec::new();
        self.walk(root.lba, root.size, "", &mut out, 0)?;
        Ok(out)
    }

    fn walk(&mut self, lba: u32, size: u32, prefix: &str, out: &mut Vec<IsoEntry>, depth: u32) -> Result<()> {
        if depth > 32 {
            bail!("directory nesting too deep");
        }
        let data = self.read_at(lba as u64 * SECTOR, size as usize)?;
        let mut pos = 0usize;
        while pos < data.len() {
            let len = data[pos] as usize;
            if len == 0 {
                // records never span sectors; skip to next sector
                pos = (pos / SECTOR as usize + 1) * SECTOR as usize;
                continue;
            }
            let Some(rec) = parse_record(&data[pos..(pos + len).min(data.len())]) else {
                pos += len;
                continue;
            };
            pos += len;
            if rec.name == "\0" || rec.name == "\u{1}" {
                continue; // . and ..
            }
            let path = if prefix.is_empty() { rec.name.clone() } else { format!("{prefix}/{}", rec.name) };
            out.push(IsoEntry { path: path.clone(), lba: rec.lba, size: rec.size, is_dir: rec.is_dir });
            if rec.is_dir {
                self.walk(rec.lba, rec.size, &path, out, depth + 1)?;
            }
        }
        Ok(())
    }
}

struct Record {
    lba: u32,
    size: u32,
    is_dir: bool,
    name: String,
}

fn parse_record(r: &[u8]) -> Option<Record> {
    if r.len() < 34 {
        return None;
    }
    let lba = u32::from_le_bytes(r[2..6].try_into().ok()?);
    let size = u32::from_le_bytes(r[10..14].try_into().ok()?);
    let is_dir = r[25] & 2 != 0;
    let nlen = r[32] as usize;
    let raw = r.get(33..33 + nlen)?;
    let mut name = String::from_utf8_lossy(raw).into_owned();
    if let Some(i) = name.find(';') {
        name.truncate(i); // strip ";1" version suffix
    }
    Some(Record { lba, size, is_dir, name })
}

/// Stream the ISO out of the (deflated) zip into `dest`, once.
pub fn unpack_zip(zip_path: &Path, dest: &Path) -> Result<()> {
    let f = File::open(zip_path)?;
    let mut z = zip::ZipArchive::new(f)?;
    let idx = (0..z.len())
        .find(|&i| z.by_index(i).map(|e| format!("{:?}", e.name()).to_lowercase().contains(".iso")).unwrap_or(false))
        .context("no .iso inside zip")?;
    let mut entry = z.by_index(idx)?;
    let total = entry.size();
    if dest.exists() && std::fs::metadata(dest)?.len() == total {
        eprintln!("ISO already unpacked: {}", dest.display());
        return Ok(());
    }
    if let Some(p) = dest.parent() {
        std::fs::create_dir_all(p)?;
    }
    let tmp = dest.with_extension("iso.part");
    let mut out = std::io::BufWriter::new(File::create(&tmp)?);
    let mut buf = vec![0u8; 8 << 20];
    let mut done = 0u64;
    let mut last_pct = u64::MAX;
    loop {
        let n = entry.read(&mut buf)?;
        if n == 0 {
            break;
        }
        std::io::Write::write_all(&mut out, &buf[..n])?;
        done += n as u64;
        let pct = done * 100 / total.max(1);
        if pct != last_pct && pct % 5 == 0 {
            eprintln!("unpacking ISO: {pct}%");
            last_pct = pct;
        }
    }
    std::io::Write::flush(&mut out)?;
    drop(out);
    std::fs::rename(&tmp, dest)?;
    Ok(())
}
