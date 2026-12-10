//! WebAssembly C ABI (no wasm-bindgen).  Build: `cargo build -p ee --release --target wasm32-unknown-unknown`
//! (from doa2conv/), output doa2conv/target/wasm32-unknown-unknown/release/ee.wasm.
//!
//! Exports (all i32 = wasm i32; pointers are offsets into the module's exported `memory`):
//!   ee_alloc(len) -> ptr                 allocate len bytes (for the ELF or a saved state); never freed
//!                                        except by ee_free(ptr, len)
//!   ee_free(ptr, len)
//!   ee_init(elf_ptr, elf_len) -> i32     boot a new machine from main 0x2BA290 with the given
//!                                        SLPS_250.26 bytes; 0 = ok, -1 = error (see host_log).  The
//!                                        language byte 0x4A6E2E is set to 1 (USA) at step 3, as gen_menu does.
//!   ee_set_pad(port, buttons)            pad bits as the game stores them (menu_ref.BTN: select 0x100,
//!                                        start 0x800, up 0x1000, right 0x2000, down 0x4000, left 0x8000,
//!                                        l2 1, r2 2, l1 4, r1 8, triangle 0x10, circle 0x20, cross 0x40,
//!                                        square 0x80); only port 0 is connected
//!   ee_step() -> i32                     run one frame; 1 = frame done, 0 = main returned, -1 = error
//!   ee_frame_json() -> ptr               UTF-8 JSON of the last frame (valid until the next ee_step)
//!   ee_frame_json_len() -> len
//!   ee_save_state() -> ptr               raw state (RAM, scratchpad, hw registers, CPU, counters, loaded
//!   ee_save_state_len() -> len           files); the buffer stays valid until the next ee_save_state
//!   ee_load_state(ptr, len) -> i32       0 = ok (decode cache and GS state are reset, like a fresh Runner)
//!   ee_set_crc(on)                       add "ram_crc" (CRC-32 of the 32 MB RAM) to each frame record
//!
//! Imports (module "env"):
//!   host_file_size(idx: u32) -> i32      size of host file `idx` (ELF path table index), < 0 if missing
//!   host_file_read(idx: u32, dst: *mut u8) -> i32   copy the whole file to dst synchronously; < 0 = error
//!   host_log(ptr, len)                   UTF-8 message (errors, panics)

use crate::machine::{FileSource, Machine, StepResult};

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    fn host_file_size(idx: u32) -> i32;
    fn host_file_read(idx: u32, dst: *mut u8) -> i32;
    fn host_log(ptr: *const u8, len: usize);
}

fn log(s: &str) {
    unsafe { host_log(s.as_ptr(), s.len()) }
}

struct HostFiles;

impl FileSource for HostFiles {
    fn read(&mut self, idx: u32, _path: &str) -> Option<Vec<u8>> {
        let n = unsafe { host_file_size(idx) };
        if n < 0 {
            return None;
        }
        let mut v = vec![0u8; n as usize];
        if unsafe { host_file_read(idx, v.as_mut_ptr()) } < 0 {
            return None;
        }
        Some(v)
    }
}

static mut M: Option<Machine> = None;
static mut STATE: Vec<u8> = Vec::new();

#[allow(static_mut_refs)]
fn machine() -> Option<&'static mut Machine> {
    unsafe { M.as_mut() }
}

#[unsafe(no_mangle)]
pub extern "C" fn ee_alloc(len: usize) -> *mut u8 {
    let mut v = vec![0u8; len.max(1)];
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ee_free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() {
        drop(unsafe { Vec::from_raw_parts(ptr, len.max(1), len.max(1)) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ee_init(elf_ptr: *const u8, elf_len: usize) -> i32 {
    std::panic::set_hook(Box::new(|info| log(&format!("panic: {}", info))));
    let elf = unsafe { std::slice::from_raw_parts(elf_ptr, elf_len) };
    if elf.len() < 0x30C6D0 + 8 * 1722 || &elf[..4] != b"\x7fELF" {
        log("ee_init: not the SLPS_250.26 ELF");
        return -1;
    }
    unsafe {
        M = Some(Machine::new(elf, Box::new(HostFiles)));
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn ee_set_pad(port: u32, buttons: u32) {
    if let Some(m) = machine() {
        if port == 0 {
            m.buttons = buttons as u16;
        } else {
            m.pad2 = buttons as u16;
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ee_set_crc(on: u32) {
    if let Some(m) = machine() {
        m.crc = on != 0;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ee_step() -> i32 {
    let Some(m) = machine() else { return -1 };
    match m.step() {
        Ok(StepResult::Frame) => 1,
        Ok(StepResult::Returned) => 0,
        Err(e) => {
            log(&format!("ee_step: {}", e));
            -1
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ee_frame_json() -> *const u8 {
    machine().map(|m| m.json.as_ptr()).unwrap_or(std::ptr::null())
}

#[unsafe(no_mangle)]
pub extern "C" fn ee_frame_json_len() -> usize {
    machine().map(|m| m.json.len()).unwrap_or(0)
}

#[unsafe(no_mangle)]
#[allow(static_mut_refs)]
pub extern "C" fn ee_save_state() -> *const u8 {
    let Some(m) = machine() else { return std::ptr::null() };
    unsafe {
        STATE = m.save_state();
        STATE.as_ptr()
    }
}

#[unsafe(no_mangle)]
#[allow(static_mut_refs)]
pub extern "C" fn ee_save_state_len() -> usize {
    unsafe { STATE.len() }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ee_load_state(ptr: *const u8, len: usize) -> i32 {
    let Some(m) = machine() else { return -1 };
    let d = unsafe { std::slice::from_raw_parts(ptr, len) };
    match m.load_state(d) {
        Ok(()) => 0,
        Err(e) => {
            log(&format!("ee_load_state: {}", e));
            -1
        }
    }
}
