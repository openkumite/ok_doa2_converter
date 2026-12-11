#![allow(clippy::all, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
//! doa2conv: the user's converter (docs/doa2conv.md), and `pack`, OpenKumite's pack (ok_doa2_converter::pack).
//! (Its modules are as the user wrote them: rustfmt skips them.)
#[rustfmt::skip]
mod game;
#[rustfmt::skip]
mod serve;

use anyhow::Result;
use clap::{Parser, Subcommand};
use ok_doa2_converter::{convert, iso, rom};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "doa2conv", about = "Convert DOA2 Hardcore (PS2) assets to modern formats")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Convert the disc image into OpenKumite's pack folder (src/pack.rs)
    Pack { disc: PathBuf, out: PathBuf },
    /// Stream the ISO out of the game .zip into a cache file
    Unpack {
        zip: PathBuf,
        #[arg(short, long, default_value = "work/doa2.iso")]
        out: PathBuf,
    },
    /// List files on the ISO
    Ls { iso: PathBuf },
    /// Extract every file from the ISO into a directory
    Extract {
        iso: PathBuf,
        #[arg(short, long, default_value = "work/raw")]
        out: PathBuf,
    },
    /// Unpack ROM_00.BIN into named files using the directory in the executable
    Unrom {
        #[arg(default_value = "work/raw")]
        raw: PathBuf,
        #[arg(short, long, default_value = "work/files")]
        out: PathBuf,
    },
    /// Convert unpacked files to modern formats (phases: audio,video,image,model,motion,stage)
    Convert {
        #[arg(default_value = "work/files")]
        src: PathBuf,
        #[arg(short, long, default_value = "out")]
        out: PathBuf,
        #[arg(short, long, value_delimiter = ',', default_value = "audio,video,image,icon,stage,model")]
        phases: Vec<String>,
        /// Skip Ogg/Opus transcoding (WAV only)
        #[arg(long)]
        no_ogg: bool,
    },
    /// Serve the gallery (output folder) on http://127.0.0.1:<port>/
    Serve {
        #[arg(default_value = "out")]
        dir: PathBuf,
        #[arg(short, long, default_value_t = 8080)]
        port: u16,
    },
    /// Fingerprint extracted files (extension, magic bytes) to guide format work
    Scan { dir: PathBuf },
    /// Run the game headless in the Rust EE emulator (crate ee) and write one JSON line per frame
    Game {
        /// number of frames to run
        #[arg(long, default_value_t = 600)]
        frames: u32,
        /// pad script "start@400:3,down@700,circle@760" (button@frame[:hold frames, default 2])
        #[arg(long, default_value = "")]
        script: String,
        /// plug in a second pad and play this script on it (same syntax as --script)
        #[arg(long)]
        script2: Option<String>,
        /// write the frame records (JSON lines) here
        #[arg(long)]
        dump: Option<PathBuf>,
        /// boot from main (default unless --load-state is given)
        #[arg(long)]
        from_boot: bool,
        /// start from a state written by --save-state
        #[arg(long)]
        load_state: Option<PathBuf>,
        /// write the machine state after the last frame
        #[arg(long)]
        save_state: Option<PathBuf>,
        /// add "ram_crc" (CRC-32 of RAM) to every record
        #[arg(long)]
        crc: bool,
        /// count the loads and stores in RAM LO..HI (hex) by pc and offset, printed at the end ("watch|store PC +OFF COUNT")
        #[arg(long, value_parser = parse_range)]
        watch: Option<(u32, u32)>,
        /// print "trace STEP PC R.. RAM.." each time a pc runs: --trace PC+PC..:REG,@ADDR.LEN (hex pcs, register numbers, RAM bytes as hex)
        #[arg(long)]
        trace: Option<String>,
        /// print "peek STEP HEX.." after each frame: RAM bytes at ADDR (hex), LEN of them (default 4); repeatable
        #[arg(long)]
        peek: Vec<String>,
        /// write RAM bytes before the first frame (after --load-state): ADDR:HEX (hex address, the bytes as hex); repeatable
        #[arg(long)]
        poke: Vec<String>,
        #[arg(long, default_value = "work/raw/SLPS_250.26")]
        elf: PathBuf,
        #[arg(long, default_value = "work/files")]
        files: PathBuf,
    },
}

fn parse_range(s: &str) -> std::result::Result<(u32, u32), String> {
    let hex = |x: &str| u32::from_str_radix(x.trim_start_matches("0x"), 16).map_err(|e| e.to_string());
    let (lo, hi) = s.split_once(':').ok_or("LO:HI")?;
    Ok((hex(lo)?, hex(hi)?))
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Pack { disc, out } => ok_doa2_converter::pack::convert(&disc, &out, &|s| eprintln!("{s}"))?,
        Cmd::Unpack { zip, out } => iso::unpack_zip(&zip, &out)?,
        Cmd::Ls { iso } => {
            let mut img = iso::Iso::open(&iso)?;
            for e in img.list()? {
                println!("{:>10} {:>8} {}{}", e.size, e.lba, e.path, if e.is_dir { "/" } else { "" });
            }
        }
        Cmd::Extract { iso, out } => {
            let mut img = iso::Iso::open(&iso)?;
            let entries = img.list()?;
            for e in entries.iter().filter(|e| !e.is_dir) {
                let dest = out.join(&e.path);
                std::fs::create_dir_all(dest.parent().unwrap())?;
                std::fs::write(&dest, img.read_entry(e)?)?;
            }
            eprintln!("extracted {} files to {}", entries.iter().filter(|e| !e.is_dir).count(), out.display());
        }
        Cmd::Unrom { raw, out } => {
            use std::io::{Read, Seek, SeekFrom};
            let (files, mut rom) = rom::load(&raw)?;
            for f in &files {
                let dest = out.join(&f.path);
                std::fs::create_dir_all(dest.parent().unwrap())?;
                let mut buf = vec![0u8; f.size as usize];
                rom.seek(SeekFrom::Start(f.offset))?;
                rom.read_exact(&mut buf)?;
                std::fs::write(dest, buf)?;
            }
            std::fs::write(out.join("directory.json"), serde_json::to_string_pretty(&files)?)?;
            eprintln!("unpacked {} files to {}", files.len(), out.display());
        }
        Cmd::Convert { src, out, phases, no_ogg } => {
            let ctx = convert::Ctx { src, out, assets: Default::default(), errors: Default::default(), ogg: !no_ogg };
            std::fs::create_dir_all(&ctx.out)?;
            for ph in &phases {
                let t = std::time::Instant::now();
                match ph.as_str() {
                    "audio" => convert::audio(&ctx)?,
                    "video" => convert::video(&ctx)?,
                    "image" => convert::images(&ctx)?,
                    "icon" => convert::icons(&ctx)?,
                    "stage" => convert::stages(&ctx)?,
                    "model" => convert::models(&ctx)?,
                    "menu" => convert::menu(&ctx)?,
                    "chunks" => convert::chunks(&ctx)?,
                    "game" => convert::game(&ctx)?,
                    other => anyhow::bail!("unknown phase {other}"),
                }
                eprintln!("phase {ph}: {:.1}s", t.elapsed().as_secs_f32());
            }
            convert::write_manifest(&ctx)?;
        }
        Cmd::Serve { dir, port } => {
            convert::write_gallery(&dir)?;
            serve::serve(&dir, port)?
        }
        Cmd::Scan { dir } => scan(&dir)?,
        Cmd::Game {
            frames,
            script,
            script2,
            dump,
            from_boot,
            load_state,
            save_state,
            crc,
            watch,
            trace,
            peek,
            poke,
            elf,
            files,
        } => {
            let ls = if from_boot { None } else { load_state };
            game::run(&game::Opts {
                frames,
                script,
                script2,
                dump,
                load_state: ls,
                save_state,
                crc,
                watch,
                trace,
                peek,
                poke,
                elf,
                files,
            })?
        }
    }
    Ok(())
}

fn scan(dir: &PathBuf) -> Result<()> {
    let mut by_magic: BTreeMap<String, (usize, u64, String)> = BTreeMap::new();
    for e in walkdir::WalkDir::new(dir).into_iter().filter_map(|e| e.ok()).filter(|e| e.file_type().is_file()) {
        let p = e.path();
        let ext = p.extension().map(|s| s.to_string_lossy().to_uppercase()).unwrap_or_default();
        let mut head = [0u8; 8];
        let n = std::io::Read::read(&mut std::fs::File::open(p)?, &mut head)?;
        let magic: String =
            head[..n.min(4)].iter().map(|&b| if b.is_ascii_graphic() { b as char } else { '.' }).collect();
        let hex: String = head[..n].iter().map(|b| format!("{b:02x}")).collect();
        let key = format!("{ext:<6} {magic:<4} {hex}");
        let ent = by_magic.entry(key).or_insert((0, 0, p.display().to_string()));
        ent.0 += 1;
        ent.1 += e.metadata()?.len();
    }
    println!("{:<34} {:>6} {:>12}  example", "ext   magic hex", "count", "bytes");
    for (k, (c, b, ex)) in by_magic {
        println!("{k:<34} {c:>6} {b:>12}  {ex}");
    }
    Ok(())
}
