//! `doa2conv game`: run DOA2 headless in the Rust EE emulator (crate `ee`) and dump per-frame JSON.

use anyhow::{anyhow, Result};
use std::io::Write;
use std::path::PathBuf;

pub struct Opts {
    pub frames: u32,
    pub script: String,
    pub script2: Option<String>,
    pub dump: Option<PathBuf>,
    pub load_state: Option<PathBuf>,
    pub save_state: Option<PathBuf>,
    pub crc: bool,
    pub watch: Option<(u32, u32)>,
    pub trace: Option<String>,
    pub peek: Vec<String>,
    pub poke: Vec<String>,
    pub elf: PathBuf,
    pub files: PathBuf,
}

pub fn run(o: &Opts) -> Result<()> {
    let elf = std::fs::read(&o.elf)?;
    let script = ee::parse_script(&o.script).map_err(|e| anyhow!(e))?;
    let script2 = o.script2.as_deref().map(ee::parse_script).transpose().map_err(|e| anyhow!(e))?;
    let mut m = ee::Machine::new(&elf, Box::new(ee::machine::DirFiles(o.files.clone()))).map_err(|e| anyhow!(e))?;
    m.crc = o.crc;
    m.two_pads = script2.is_some();
    m.c.watch = o.watch;
    if let Some(t) = &o.trace {
        let (pc, regs) = t.split_once(':').ok_or_else(|| anyhow!("--trace PC+PC:REG,REG,@ADDR.LEN"))?;
        let pc = pc.split('+').map(|p| u32::from_str_radix(p.trim_start_matches("0x"), 16)).collect::<Result<_, _>>()?;
        let (ram, regs): (Vec<_>, Vec<_>) = regs.split(',').partition(|r| r.starts_with('@'));
        let regs = regs.iter().map(|r| r.parse::<usize>().ok().filter(|&r| r < 32)).collect::<Option<Vec<_>>>().ok_or_else(|| anyhow!("--trace: registers 0..31"))?;
        let ram = ram.iter().map(|r| r[1..].split_once('.').and_then(|(a, n)| Some((a.strip_prefix('r').map_or_else(|| u32::from_str_radix(a, 16).ok(), |k| k.parse::<u32>().ok().filter(|&k| k < 32).map(|k| 0xFFFF_FF00 | k))?, u32::from_str_radix(n, 16).ok()?)))).collect::<Option<Vec<_>>>().ok_or_else(|| anyhow!("--trace: RAM as @ADDR.LEN (hex) or @rK.LEN (at register K)"))?;
        m.c.trace = Some((pc, regs, ram));
    }
    if let Some(p) = &o.load_state {
        m.load_state(&std::fs::read(p)?).map_err(|e| anyhow!(e))?;
    }
    let mut out = match &o.dump {
        Some(p) => Some(std::io::BufWriter::new(std::fs::File::create(p)?)),
        None => None,
    };
    let t0 = std::time::Instant::now();
    let mut last = t0;
    let (mut scene, mut menu) = (255u8, 255u8);
    for _ in 0..o.frames {
        m.buttons = ee::script_buttons(&script, m.steps);
        m.pad2 = script2.as_ref().map_or(0, |s| ee::script_buttons(s, m.steps));
        let step = m.steps;
        for spec in &o.poke {
            let at = spec.split_once(':').and_then(|(s, w)| Some((s.parse::<u32>().ok()?, w.split_once('=')?)));
            let (s, (a, v)) = at.ok_or_else(|| anyhow!("--poke STEP:ADDR=WORD (hex address and word)"))?;
            if s == step {
                m.c.m.wr(u32::from_str_radix(a, 16)?, 4, u64::from(u32::from_str_radix(v, 16)?));
            }
        }
        let r = m.step().map_err(|e| anyhow!("step {}: {}", step, e))?;
        if !o.peek.is_empty() {
            let mut line = format!("peek {step}");
            for spec in &o.peek {
                let (a, n) = spec.split_once(':').unwrap_or((spec, "4"));
                let (a, n) = (u32::from_str_radix(a.trim_start_matches("0x"), 16)?, n.parse::<u32>()?);
                line.push(' ');
                line.extend((0..n).map(|i| format!("{:02x}", m.u8(a.wrapping_add(i)))));
            }
            eprintln!("{line}");
        }
        for t in std::mem::take(&mut m.c.traced) {
            eprintln!("trace {step} {t}");
        }
        if let Some(w) = out.as_mut() {
            w.write_all(m.json.as_bytes())?;
            w.write_all(b"\n")?;
        }
        let (s, ms) = (m.u8(m.r.scene), m.u8(m.r.menu_state));
        if s != scene || ms != menu {
            eprintln!("step {:5} frame {:5}: scene {} menu_state {} title_state {}", step, m.frame, s, ms, m.u8(m.r.title_state));
            scene = s;
            menu = ms;
        }
        if last.elapsed().as_secs() >= 10 {
            eprintln!("step {} ({:.2} ms/frame)", step, t0.elapsed().as_secs_f64() * 1000.0 / (step + 1) as f64);
            last = std::time::Instant::now();
        }
        if let ee::StepResult::Returned = r {
            eprintln!("main returned");
            break;
        }
    }
    let dt = t0.elapsed().as_secs_f64();
    eprintln!("{} frames in {:.2} s: {:.3} ms/frame, {:.0} instructions/frame, {:.0} MIPS", o.frames, dt, dt * 1000.0 / o.frames.max(1) as f64, m.icount as f64 / o.frames.max(1) as f64, m.icount as f64 / dt / 1e6);
    let mut reads: Vec<_> = m.c.reads.iter().collect();
    reads.sort();
    for ((pc, off), n) in reads {
        let kind = if off >> 31 == 1 { "store" } else { "watch" };
        eprintln!("{kind} {pc:x} +{:x} {n}", off & 0x7fff_ffff);
    }
    if let Some(p) = &o.save_state {
        std::fs::write(p, m.save_state())?;
    }
    Ok(())
}
