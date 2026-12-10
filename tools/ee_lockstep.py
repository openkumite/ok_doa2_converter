#!/usr/bin/env python3
"""Lockstep check of the Rust EE port (doa2conv/ee, `doa2conv game`) against the Python reference
(docs/formats/menu_ref.py).

    python3 -I tools/ee_lockstep.py dump --frames N [--script S] [--crc] --out py.jsonl
        boot menu_ref.Machine from main with the pad script and write the same per-frame JSON records
        as `doa2conv game --dump` (script "start@400:3,circle@900": button@step[:hold], hold default 2;
        the language byte is set to USA at step 3 as gen_menu does)
    python3 -I tools/ee_lockstep.py compare py.jsonl rust.jsonl
        compare record by record (floats of cam/bones/m/f12 compared as f32); prints the first
        differing frames and a summary
"""
import json
import os
import struct
import sys
import time
import zlib

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..'))
sys.path.insert(0, os.path.join(ROOT, 'docs', 'formats'))
import menu_ref as R     # noqa: E402

BONES = 0x4A2D50


def parse_script(s):
    out = []
    for item in [x.strip() for x in s.split(',') if x.strip()]:
        name, rest = item.split('@')
        f, h = (rest.split(':') + ['2'])[:2]
        bits = 0
        for b in name.split('+'):
            bits |= R.BTN[b]
        out.append((int(f), int(h), bits))
    return out


def buttons_at(script, f):
    b = 0
    for s, h, bits in script:
        if s <= f < s + h:
            b |= bits
    return b


_PSP = {}


def psp_offs(path):
    if path not in _PSP:
        d = open(R.FILES + path, 'rb').read()
        if struct.unpack_from('<I', d, 0)[0] != 0x18:
            _PSP[path] = None
        else:
            mt, nm = struct.unpack_from('<I', d, 4)[0], struct.unpack_from('<I', d, 12)[0]
            _PSP[path] = [struct.unpack_from('<I', d, mt + 4 * k)[0] for k in range(nm)] + [mt]
    return _PSP[path]


def f32(x):
    return struct.unpack('<f', struct.pack('<I', x & 0xffffffff))[0]


def fin(x):
    return x if x == x and abs(x) != float('inf') else None


class Lock:
    def __init__(self, crc=False):
        M = self.M = R.Machine()
        self.crc = crc
        self.gs = None
        self.draws = []
        self.steps = 0
        for a in R.CHUNK_DRAW:
            M.c.hooks[a] = self._draw(a)

    def _draw(self, fn):
        M = self.M

        def h(c):
            p = c.gr(4) & 0xffffffff
            a = p & 0x1ffffff
            file = chunk = None
            for s, e, idx, ch in M.loaded:
                if s <= a < e:
                    file = R.PATHS[idx]
                    if file.endswith('.psp'):
                        offs = psp_offs(file)
                        o = a - s
                        if offs:
                            for k in range(len(offs) - 1):
                                if offs[k] + 0x18 <= o < offs[k + 1] + 0x18:
                                    chunk = k
                                    break
                    break
            m = [fin(c.vf[24 + r][k]) for r in range(4) for k in range(4)]
            self.draws.append({'file': file, 'chunk': chunk, 'fn': '0x%x' % fn, 'ra': '0x%x' % (c.gr(31) & 0xffffffff),
                               'ptr': p, 'a1': c.gr(5) & 0xffffffff, 'a2': c.gr(6) & 0xffffffff,
                               'a3': c.gr(7) & 0xffffffff, 'f12': fin(ee_f(c.f[12])), 'm': m})
            c.pc = c.gr(31) & 0xffffffff
        return h

    def step(self, buttons):
        M = self.M
        if self.steps == 3:
            M.m.wr(R.LANG, 1, 1)
        self.steps += 1
        M.buttons = buttons
        ne, nl = len(M.events), len(M.load_log)
        self.draws = []
        M.step()
        self.gs = M.gs_frame(self.gs)
        recs = R.to_display([R.to_record(p, self.gs) for p in self.gs.out])
        m = M.m
        scene = M.u8(R.SCENE)
        slot = M.u8(R.STAGE_SLOT)
        bones = []
        if scene == 1:
            bones = [[[fin(m.rf(BONES + p * 0x5C0 + b * 64 + 4 * i)) for i in range(16)] for b in range(23)]
                     for p in range(2)]
        rec = {'frame': M.frame, 'scene': scene, 'menu_state': M.u8(R.MENU_STATE),
               'title_state': M.u8(R.TITLE_STATE), 'stage_slot': slot, 'stage': M.u8(R.STAGE_OF_SLOT + slot),
               'cam': {'eye': [fin(m.rf(0x67B310 + 4 * i)) for i in range(3)],
                       'tgt': [fin(m.rf(0x67B320 + 4 * i)) for i in range(3)], 'fov': fin(m.rf(0x67B330))},
               'bones': bones, 'draws3d': self.draws, 'draws2d': recs,
               'events': [{'kind': e[1], 'args': list(e[2]), 'ra': e[3], 'frame': e[0]} for e in M.events[ne:]],
               'loads': M.load_log[nl:]}
        n = sum(R.CPU.vcall.values())
        if n:
            rec['vcallms'] = n
        if self.crc:
            rec['ram_crc'] = zlib.crc32(bytes(m.ram))
        return rec


def ee_f(b):
    return f32(b)


def nan_none(o):
    if isinstance(o, float):
        return fin(o)
    if isinstance(o, list):
        return [nan_none(x) for x in o]
    if isinstance(o, dict):
        return {k: nan_none(v) for k, v in o.items()}
    return o


def dump(args):
    n = int(args[args.index('--frames') + 1])
    script = parse_script(args[args.index('--script') + 1]) if '--script' in args else []
    out = args[args.index('--out') + 1]
    L = Lock('--crc' in args)
    t0 = time.time()
    with open(out, 'w') as f:
        for i in range(n):
            rec = nan_none(L.step(buttons_at(script, i)))
            f.write(json.dumps(rec, separators=(',', ':')) + '\n')
            f.flush()
            if i % 50 == 0:
                print('%5d frame %d scene %d menu %d  %.2f s/frame' % (i, rec['frame'], rec['scene'], rec['menu_state'],
                      (time.time() - t0) / (i + 1)), flush=True)


FLOAT32 = ('cam', 'bones', 'draws3d')


def r32(o):
    if isinstance(o, float):
        return struct.unpack('<f', struct.pack('<f', o))[0]
    if isinstance(o, list):
        return [r32(x) for x in o]
    if isinstance(o, dict):
        return {k: r32(v) for k, v in o.items()}
    return o


def compare(args):
    a = [json.loads(x) for x in open(args[1])]
    b = [json.loads(x) for x in open(args[2])]
    n = min(len(a), len(b))
    bad = 0
    keys_bad = {}
    for i in range(n):
        x, y = a[i], b[i]
        diff = []
        for k in sorted(set(x) | set(y)):
            u, v = x.get(k), y.get(k)
            if k in FLOAT32:
                u, v = r32(u), r32(v)
            if u != v:
                diff.append(k)
        if diff:
            bad += 1
            for k in diff:
                keys_bad[k] = keys_bad.get(k, 0) + 1
            if bad <= 5:
                print('frame index %d differs in %s' % (i, diff))
                for k in diff[:3]:
                    u, v = x.get(k), y.get(k)
                    if isinstance(u, list) and isinstance(v, list):
                        for j, (p, q) in enumerate(zip(u, v)):
                            if (r32(p) if k in FLOAT32 else p) != (r32(q) if k in FLOAT32 else q):
                                print('   %s[%d]: %s\n   %s[%d]: %s' % (k, j, json.dumps(p)[:300], k, j, json.dumps(q)[:300]))
                                break
                        if len(u) != len(v):
                            print('   %s lengths %d vs %d' % (k, len(u), len(v)))
                    else:
                        print('   %s: %s vs %s' % (k, json.dumps(u)[:200], json.dumps(v)[:200]))
    print('%d frames compared (%d vs %d lines), %d differ %s' % (n, len(a), len(b), bad, keys_bad))
    return bad


def main():
    a = sys.argv[1:]
    if a and a[0] == 'dump':
        dump(a)
    elif a and a[0] == 'compare':
        sys.exit(1 if compare(a) else 0)
    else:
        print(__doc__)


if __name__ == '__main__':
    main()
