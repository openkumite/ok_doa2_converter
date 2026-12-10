// Run the ee.wasm build headless in Node (same C ABI the browser uses) and dump one JSON line per frame,
// to check that the wasm output is identical to `doa2conv game --dump`.
//   node tools/ee_wasm_run.mjs FRAMES "start@400:3,start@460:3" out.jsonl [--crc] [--state FILE]
// (--state: start from a state written by `doa2conv game --save-state`; script frames count from 0 there)
import fs from 'node:fs';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
const [frames, script, out] = process.argv.slice(2);
const crc = process.argv.includes('--crc');
const elf = fs.readFileSync(ROOT + '/work/raw/SLPS_250.26');

// ELF path table (menu_ref.path_table)
const base = 0x50B6D0 - 0x3C6000 + 0x1C7000;
const paths = [];
for (let i = 0; i < 1722; i++) {
  const p = elf.readUInt32LE(base + 8 * i + 4) - 0x3C6000 + 0x1C7000;
  const s = elf.toString('latin1', p, elf.indexOf(0, p));
  paths.push(s.slice(s.indexOf(':') + 1));
}
const BTN = { select: 0x100, l3: 0x200, r3: 0x400, start: 0x800, up: 0x1000, right: 0x2000, down: 0x4000, left: 0x8000,
  l2: 1, r2: 2, l1: 4, r1: 8, triangle: 0x10, circle: 0x20, cross: 0x40, square: 0x80 };
const items = (script || '').split(',').filter(x => x.trim()).map(it => {
  const [name, rest] = it.trim().split('@');
  const [f, h] = rest.split(':');
  return [+f, h === undefined ? 2 : +h, name.split('+').reduce((a, b) => a | BTN[b], 0)];
});

let mem;
const cache = new Map();
const file = idx => {
  if (!cache.has(idx)) {
    try { cache.set(idx, fs.readFileSync(ROOT + '/work/files/' + paths[idx])); } catch { cache.set(idx, null); }
  }
  return cache.get(idx);
};
const env = {
  host_file_size: idx => { const d = file(idx); return d ? d.length : -1; },
  host_file_read: (idx, dst) => { const d = file(idx); if (!d) return -1; new Uint8Array(mem.buffer, dst, d.length).set(d); return d.length; },
  host_log: (p, n) => console.error(Buffer.from(mem.buffer, p, n).toString('utf8')),
};
const { instance } = await WebAssembly.instantiate(fs.readFileSync(ROOT + '/doa2conv/target/wasm32-unknown-unknown/release/ee.wasm'), { env });
const ex = instance.exports;
mem = ex.memory;
const p = ex.ee_alloc(elf.length);
new Uint8Array(mem.buffer, p, elf.length).set(elf);
if (ex.ee_init(p, elf.length) !== 0) throw new Error('init failed');
if (crc) ex.ee_set_crc(1);
const si = process.argv.indexOf('--state');
if (si > 0) {
  const st = fs.readFileSync(process.argv[si + 1]);
  const sp = ex.ee_alloc(st.length);
  new Uint8Array(mem.buffer, sp, st.length).set(st);
  if (ex.ee_load_state(sp, st.length) !== 0) throw new Error('load state failed');
  ex.ee_free(sp, st.length);
}
const fd = fs.openSync(out, 'w');
const t0 = performance.now();
for (let f = 0; f < +frames; f++) {
  ex.ee_set_pad(0, items.filter(([s, h]) => f >= s && f < s + h).reduce((a, x) => a | x[2], 0));
  const r = ex.ee_step();
  if (r < 0) throw new Error('step failed at ' + f);
  fs.writeSync(fd, Buffer.from(mem.buffer, ex.ee_frame_json(), ex.ee_frame_json_len()));
  fs.writeSync(fd, '\n');
}
fs.closeSync(fd);
console.error(`${frames} frames, ${((performance.now() - t0) / frames).toFixed(3)} ms/frame`);
