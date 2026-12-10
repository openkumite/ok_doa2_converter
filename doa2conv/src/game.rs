//! `doa2conv game`: run DOA2 headless in the Rust EE emulator (crate `ee`) and dump per-frame JSON.

use anyhow::{anyhow, Result};
use std::io::Write;
use std::path::PathBuf;

pub struct Opts {
    pub frames: u32,
    pub script: String,
    pub dump: Option<PathBuf>,
    pub load_state: Option<PathBuf>,
    pub save_state: Option<PathBuf>,
    pub crc: bool,
    pub elf: PathBuf,
    pub files: PathBuf,
}

pub fn run(o: &Opts) -> Result<()> {
    let elf = std::fs::read(&o.elf)?;
    let script = ee::parse_script(&o.script).map_err(|e| anyhow!(e))?;
    let mut m = ee::Machine::new(&elf, Box::new(ee::machine::DirFiles(o.files.clone())));
    m.crc = o.crc;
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
        let step = m.steps;
        let r = m.step().map_err(|e| anyhow!("step {}: {}", step, e))?;
        if let Some(w) = out.as_mut() {
            w.write_all(m.json.as_bytes())?;
            w.write_all(b"\n")?;
        }
        let (s, ms) = (m.u8(ee::machine::SCENE), m.u8(ee::machine::MENU_STATE));
        if s != scene || ms != menu {
            eprintln!("step {:5} frame {:5}: scene {} menu_state {} title_state {}", step, m.frame, s, ms, m.u8(ee::machine::TITLE_STATE));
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
    if let Some(p) = &o.save_state {
        std::fs::write(p, m.save_state())?;
    }
    Ok(())
}
