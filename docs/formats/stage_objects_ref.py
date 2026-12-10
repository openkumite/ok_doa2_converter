#!/usr/bin/env python3
"""Stage object placement and visibility for DOA2 Hardcore (SLPS_250.26), taken from the game code.

    python3 -I stage_objects_ref.py NN [--out DIR] [--frames N] [--no-alt] [--quiet]

How it works (see stage.md, section 7):
  * The executable has two 46-entry function-pointer tables indexed by stage number:
        0x5E9D40  init[46](slot)    called once when the stage is set up   (dispatcher 0x311EA0)
        0x5E9C88  draw[46](slot)    called every frame                     (dispatchers 0x311078, 0x314400)
    Each stage's own code decides which psp chunks are drawn and with which VU0 matrix.
  * This script loads the real executable image, loads stageNN.psp, lets the game's own psp
    relocator (0x2AC6A0) build the chunk pointer table (0x551080 + slot*0x400), then *executes*
    init and draw with a small R5900 interpreter (ee_emu.py).  The chunk draw entry points
    (0x2AE890, 0x2AF298, 0x2AF468, 0x2AF5F8, 0x2AFB58, 0x2AFD20) are intercepted: each call is one
    drawn instance, recorded with the current VU0 matrix (vf24..vf27, row vectors X Y Z T,
    p_world = p_local * M) and the f12 argument (alpha/fade for the A/B variants).
  * The base matrix 0x4A18D0 is identity in the game (set at 0x21F5B4).  Almost every stage draws
    its arena with M = T(0,1,0) (the code calls translate(0,1,0) before drawing world chunks), so the
    most common matrix of the frame is taken as the stage frame W and every instance is reported as
    R = M * W^-1, i.e. in the coordinates of the .psp file (world chunks -> identity).
  * "Normal state" = frame 1 after init with default globals (no demo, no replay, no event, phase 0),
    timestep 1.0, camera eye (0, 2.3, -5) looking at (0, 2, 0) (game coordinates).
  * Alternative states (--no-alt disables): reruns with phase/demo/event flags and other camera
    positions; chunks that appear only there are reported with the condition.
  * Chunks never drawn in any tested state are checked for constant references in the stage's code
    (lw a0, k*4(chunkTable) feeding a draw call); otherwise they are "not drawn by stage code"
    (runtime effects spawned by gameplay code, or unused).

Writes <out>/stageNN_normal.obj/.mtl: the assembled normal-state stage (every drawn instance,
transformed into file/world coordinates).  Prints one line per chunk.
"""
import os
import struct
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import ee_emu                     # noqa: E402
import stage_ref                  # noqa: E402

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..'))
PSP = ROOT + '/work/files/dat/stage/stage%02d/stage%02d.psp'
SCRATCH = '/private/tmp/claude-502/-Users-user-Downloads-doa2-converter/c7e61627-8053-4785-80dd-307c19a5d614/scratchpad/agentF'

PSP_ADDR = 0x01000000
INIT_TAB = 0x5E9D40
DRAW_TAB = 0x5E9C88
CHUNKPTR = 0x551080
DRAWFN = {0x2AE890: 'draw', 0x2AF298: 'drawA1', 0x2AF468: 'drawA2', 0x2AF5F8: 'drawA3',
          0x2AFB58: 'drawB', 0x2AFD20: 'drawD'}
STAGE_CODE = (0x311000, 0x381000)

# globals (gp-relative bytes/floats); see stage.md 7.3
G_SLOTIDX = 0x67B1CE      # u8 current stage slot
G_STAGE = 0x67B160        # u8 stage number per slot
G_TIMESTEP = 0x67B24C     # f32 frame time step (1.0 at 60 Hz, 1.2 at 50 Hz)
G_HZ = 0x67B2E6           # u8 60 / 50
G_CAM_EYE = 0x67B310      # f32[3]
G_CAM_TGT = 0x67B320      # f32[3]
G_PHASE = 0x67B375        # u8 game phase (0 normal, 3/4/5 other scenes)
G_SCENE = 0x67B373        # u8
G_DEMO = 0x67BF20         # u8 attract/demo play
G_EVENT = 0x67B2E2        # u8

CAMERAS = {'S': ((0, 2.3, -5), (0, 2, 0)), 'N': ((0, 2.3, 5), (0, 2, 0)),
           'E': ((5, 2.3, 0), (0, 2, 0)), 'W': ((-5, 2.3, 0), (0, 2, 0))}
ALTS = [('phase=3', {G_PHASE: 3}), ('phase=4', {G_PHASE: 4}), ('phase=5', {G_PHASE: 5}),
        ('scene=1', {G_SCENE: 1}), ('scene=2', {G_SCENE: 2}), ('demo=1', {G_DEMO: 1}),
        ('event=1', {G_EVENT: 1})]


class Run:
    def __init__(self, stage, flags=None, cam='S', slot=0):
        self.stage, self.slot = stage, slot
        m = self.m = ee_emu.Mem()
        c = self.c = ee_emu.CPU(m)
        c.r[29] = 0x01F00000
        self.psp = open(PSP % (stage, stage), 'rb').read()
        m.ram[PSP_ADDR:PSP_ADDR + len(self.psp)] = self.psp
        self.nchunk = struct.unpack_from('<I', self.psp, 12)[0]
        m.wr(0x5133B8 + 12 * slot, 4, PSP_ADDR)          # stage psp buffer pointer
        c.call(0x2AC6A0, (slot, 1))                       # game's psp relocator (type 1 = stage)
        self.ptr2idx = {m.r32(CHUNKPTR + slot * 0x400 + 4 * k): k for k in range(self.nchunk)}
        for i in range(4):
            m.wf(0x4A18D0 + 20 * i, 1.0)                  # base matrix = identity (as 0x21F5B4)
            m.wf(0x61F750 + 20 * i, 1.0)                  # identity, rewritten every frame by 0x237E2C
        m.wr(G_SLOTIDX, 1, slot)
        m.wr(G_STAGE + slot, 1, stage)
        m.wf(G_TIMESTEP, 1.0)
        m.wr(G_HZ, 1, 60)
        eye, tgt = CAMERAS[cam]
        for i in range(3):
            m.wf(G_CAM_EYE + 4 * i, eye[i])
            m.wf(G_CAM_TGT + 4 * i, tgt[i])
        for a, v in (flags or {}).items():
            m.wr(a, 1, v)
        self.draws = []
        self.frame = -1
        for a, name in DRAWFN.items():
            c.hooks[a] = self._hook(name)
        c.hooks[0x3B68F0] = self._ret          # printf
        c.hooks[0x2AEBB0] = self._ret          # DMA kick

    def _ret(self, c):
        c.sr(2, 0)
        c.pc = c.gr(31) & 0xffffffff

    def _hook(self, name):
        def h(c):
            a0 = c.gr(4) & 0xffffffff
            k = self.ptr2idx.get(a0)
            if k is not None:
                M = tuple(tuple(c.vf[24 + i]) for i in range(4))
                self.draws.append((self.frame, name, k, M, c.ff(12), (c.gr(31) - 8) & 0xffffffff))
            c.pc = c.gr(31) & 0xffffffff
        return h

    def go(self, nframes):
        self.frame = -1
        c = self.c
        c.call(0x387618)                    # matrix stack init (16 entries at 0x6265C0)
        c.call(0x387808, (0x4A18D0,))       # current matrix = base (identity)
        c.call(0x311EA0)                    # generic stage init: scale 0x5FF530=(1,1,1), ..., init[stage](slot)
        f = self.m.r32(DRAW_TAB + 4 * self.stage)
        for i in range(nframes):
            self.frame = i
            c.call(0x387808, (0x4A18D0,))   # as the main loop does at 0x311188 before draw[stage]
            c.call(f, (self.slot,))
        return self


# ---------------------------------------------------------------------------- matrices
def det3(M):
    a = M
    return (a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1]) - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
            + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]))


def inv_affine(M):
    a = [list(M[i][:3]) for i in range(3)]
    det = (a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1]) - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
           + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]))
    inv = [[0.0] * 3 for _ in range(3)]
    for i in range(3):
        for j in range(3):
            r = [x for x in range(3) if x != j]
            cc = [x for x in range(3) if x != i]
            minor = a[r[0]][cc[0]] * a[r[1]][cc[1]] - a[r[0]][cc[1]] * a[r[1]][cc[0]]
            inv[i][j] = ((-1) ** (i + j)) * minor / det
    t = M[3][:3]
    ti = [-(t[0] * inv[0][j] + t[1] * inv[1][j] + t[2] * inv[2][j]) for j in range(3)]
    return [inv[0] + [0.0], inv[1] + [0.0], inv[2] + [0.0], ti + [1.0]]


def mul(A, B):
    return [[sum(A[i][k] * B[k][j] for k in range(4)) for j in range(4)] for i in range(4)]


def affine(M):
    return [list(M[0][:3]) + [0.0], list(M[1][:3]) + [0.0], list(M[2][:3]) + [0.0], list(M[3][:3]) + [1.0]]


def is_ident(R, eps=1e-4):
    return all(abs(R[i][j] - (1.0 if i == j else 0.0)) < eps for i in range(4) for j in range(3))


def key(M):
    return tuple(round(x, 4) for row in M for x in row[:3])


def fmt(R):
    if is_ident(R):
        return 'world (identity)'
    lin = [R[i][:3] for i in range(3)]
    sc = [sum(x * x for x in lin[i]) ** 0.5 for i in range(3)]
    s = 'T=(%.3f, %.3f, %.3f)' % tuple(R[3][:3])
    if all(abs(lin[i][j] - (1.0 if i == j else 0.0)) < 1e-4 for i in range(3) for j in range(3)):
        return s
    if max(sc) - min(sc) < 1e-3 and abs(sc[0] - 1) > 1e-3:
        s += ' S=%.3f' % sc[0]
    elif abs(sc[0] - 1) > 1e-3 or abs(sc[1] - 1) > 1e-3 or abs(sc[2] - 1) > 1e-3:
        s += ' S=(%.3f, %.3f, %.3f)' % tuple(sc)
    s += ' rows=' + ' '.join('(%.3f %.3f %.3f)' % tuple(lin[i][j] / (sc[i] or 1) for j in range(3)) for i in range(3))
    return s


# ---------------------------------------------------------------------------- static scan
def static_refs(m, stage, nchunk):
    """Constant chunk references in the stage's own functions: lw a0, k*4(rB) feeding a draw call."""
    def w32(a):
        return m.r32(a)
    todo = [m.r32(INIT_TAB + 4 * stage), m.r32(DRAW_TAB + 4 * stage)]
    seen = set()
    refs = {}
    while todo:
        f = todo.pop()
        if f in seen or not (STAGE_CODE[0] <= f < STAGE_CODE[1]):
            continue
        seen.add(f)
        pc = f
        while pc < f + 0x4000:
            w = w32(pc)
            op = w >> 26
            if op in (2, 3):
                t = ((pc + 4) & 0xF0000000) | ((w & 0x3FFFFFF) << 2)
                if t in DRAWFN or t == 0x2AFD10:
                    for q in (pc - 8, pc - 4, pc + 4):     # a0 loaded just before or in the delay slot
                        x = w32(q)
                        if x >> 26 == 0x23 and (x >> 16) & 31 == 4 and (x >> 21) & 31 not in (28, 29):
                            off = x & 0xFFFF
                            if 0 < off < 0x8000 and off % 4 == 0 and off // 4 < nchunk:
                                refs.setdefault(off // 4, []).append(q)
                elif op == 3:
                    todo.append(t)
            if w == 0x03E00008:                         # jr ra: stop if the next function starts
                n2 = w32(pc + 8)
                if (n2 & 0xFFFF8000) == 0x27BD8000 or pc + 8 in seen:
                    break
            pc += 4
    return refs


# ---------------------------------------------------------------------------- OBJ
def write_obj(stage, inst, out):
    nn = '%02d' % stage
    base = '%s/stage%s/' % (stage_ref.STAGE_DIR, nn)
    psp = stage_ref.Psp(base + 'stage%s.psp' % nn)
    tmap, order, tch, rule, compat = stage_ref.texture_map(psp, base + 'stage%s.tgs' % nn)
    png_rank, r = {}, 0
    for k, misc, tex0, dbp in tch:
        if stage_ref.doa2conv_accepts(misc, tex0, dbp):
            png_rank[k] = r
            r += 1
    img_dir = '%s/stage%s/stage%s' % (stage_ref.IMG_DIR, nn, nn)
    os.makedirs(out, exist_ok=True)
    with open('%s/stage%s_normal.mtl' % (out, nn), 'w') as mtl:
        mtl.write('newmtl notex\nKd 1 1 1\n')
        for i in range(psp.ntex):
            mtl.write('newmtl tex%03d\nKd 1 1 1\n' % i)
            if i < len(tmap) and tmap[i] in png_rank:
                mtl.write('map_Kd %s/stage%s_%03d.png\n' % (img_dir, nn, png_rank[tmap[i]]))
    nv = 0
    ntri = 0
    with open('%s/stage%s_normal.obj' % (out, nn), 'w') as f:
        f.write('mtllib stage%s_normal.mtl\n' % nn)
        for n, (k, R, name) in enumerate(inst):
            c = psp.chunks[k]
            f.write('o chunk%03d_i%d_%s\n' % (k, n, name))
            lin = [R[i][:3] for i in range(3)]
            for sub in c.subs:
                f.write('usemtl %s\n' % ('notex' if sub.tex == 0xffffffff else 'tex%03d' % sub.tex))
                for tag, verts in sub.strips():
                    for (p, a, t) in verts:
                        q = [p[0] * lin[0][j] + p[1] * lin[1][j] + p[2] * lin[2][j] + R[3][j] for j in range(3)]
                        f.write('v %.5f %.5f %.5f\nvt %.5f %.5f\n' % (q[0], q[1], q[2], t[0], 1.0 - t[1]))
                    for (a, b, cc) in stage_ref.strip_triangles(verts):
                        f.write('f %d/%d %d/%d %d/%d\n' % (nv + a + 1, nv + a + 1, nv + b + 1, nv + b + 1,
                                                           nv + cc + 1, nv + cc + 1))
                        ntri += 1
                    nv += len(verts)
    return nv, ntri


# ---------------------------------------------------------------------------- main
def analyse(stage, frames=8, alt=True):
    run = Run(stage).go(frames)
    nchunk = run.nchunk
    fr_norm = 1 if frames > 1 else 0
    norm = [d for d in run.draws if d[0] == fr_norm]
    # stage frame W = most common matrix in the normal frame
    cnt = {}
    for d in norm:
        cnt[key(d[3])] = cnt.get(key(d[3]), 0) + 1
    W = affine(((1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 1, 0, 1)))   # T(0,1,0) fallback
    def lin_ident(kk):                                                       # prefer pure translations
        return all(abs(kk[3 * i + j] - (1.0 if i == j else 0.0)) < 1e-4 for i in range(3) for j in range(3))
    for kW in sorted(cnt, key=lambda kk: (lin_ident(kk), cnt[kk]), reverse=True):
        cand = affine([d[3] for d in norm if key(d[3]) == kW][0])
        if abs(det3(cand)) > 1e-6:
            W = cand
            break
    Wi = inv_affine(W)
    rel = lambda M: mul(affine(M), Wi)                         # noqa: E731
    # per chunk instances in the normal frame; animation over all frames (instance = n-th draw of chunk)
    per = {}
    for d in norm:
        per.setdefault(d[2], []).append(d)
    track = {}
    for fr in range(fr_norm, frames):
        occ = {}
        for d in run.draws:
            if d[0] != fr:
                continue
            i = occ.get(d[2], 0)
            occ[d[2]] = i + 1
            track.setdefault((d[2], i), []).append(rel(d[3]))
    # camera-dependent visibility: union with instances seen from other cameras (N, E, W) whose matrix is
    # identical in >= 2 of the 4 views (excludes camera-facing billboards / camera-following skies)
    seen = {}
    for d in norm:
        seen.setdefault((d[2], key(rel(d[3]))), [d, set()])[1].add('S')
    for cam in ('N', 'E', 'W'):
        try:
            rc = Run(stage, cam=cam).go(2)
        except Exception:               # noqa: BLE001
            continue
        occ = set()
        for d in rc.draws:
            if d[0] != 1:
                continue
            kk = (d[2], key(rel(d[3])))
            if kk in occ:
                continue
            occ.add(kk)
            seen.setdefault(kk, [d, set()])[1].add(cam)
    camdep = {}
    for (k, mk), (d, cams) in seen.items():
        if 'S' not in cams and len(cams) >= 2:
            per.setdefault(k, []).append(d)
            camdep[(k, mk)] = cams
        elif 'S' in cams and len(cams) < 4 and len(cams) >= 2:
            camdep[(k, mk)] = cams
    alts = {}
    if alt:
        for name, fl in ALTS:
            try:
                r2 = (Run(stage, cam=fl) if isinstance(fl, str) else Run(stage, flags=fl)).go(2)
            except Exception as e:      # noqa: BLE001
                alts[name] = 'error %r' % e
                continue
            alts[name] = set(d[2] for d in r2.draws if d[0] == 1)
    refs = static_refs(run.m, stage, nchunk)
    psp = stage_ref.Psp(PSP % (stage, stage))
    rows = []
    for k in range(nchunk):
        c = psp.chunks[k]
        sph = c.bsphere
        if k in per:
            insts = []
            for i, d in enumerate(per[k]):
                R = rel(d[3])
                tr = track.get((k, i), [R])
                flat0 = [x for row in tr[0] for x in row]
                anim = any(max(abs(a - b) for a, b in zip([x for row in T for x in row], flat0)) > 1e-4 for T in tr)
                note = ''
                cd = camdep.get((k, key(R)))
                if cd is not None:
                    note += ' camera-dependent (drawn with camera %s)' % ''.join(sorted(cd))
                if d[1] != 'draw':
                    note = ' %s(f12=%.3g)' % (d[1], d[4])
                if anim:
                    xs = [T[3][0] for T in tr]
                    ys = [T[3][1] for T in tr]
                    zs = [T[3][2] for T in tr]
                    note += ' ANIMATED over %d frames: T x %.3f..%.3f y %.3f..%.3f z %.3f..%.3f' % (
                        len(tr), min(xs), max(xs), min(ys), max(ys), min(zs), max(zs))
                insts.append((R, d, fmt(R) + note + ' [call 0x%x]' % d[5]))
            rows.append((k, 'yes', insts, sph))
        else:
            why = []
            for name, s in alts.items():
                if isinstance(s, set) and k in s:
                    why.append(name)
            if why:
                rows.append((k, 'no', 'drawn only with ' + ', '.join(why), sph))
            elif k in refs:
                rows.append((k, 'no', 'constant reference in stage code at %s, branch not taken in tested states'
                             % ','.join('0x%x' % a for a in refs[k][:3]), sph))
            elif not c.subs:
                rows.append((k, 'no', 'empty chunk', sph))
            else:
                rows.append((k, 'no', 'not drawn by the stage code in any tested state (runtime effect/particle'
                             ' spawned by other code, table-driven conditional path, or unused)', sph))
    return run, W, rows, alts


def main():
    args = [a for a in sys.argv[1:]]
    stage = int(args[0])
    out = SCRATCH
    frames = 8
    if '--out' in args:
        out = args[args.index('--out') + 1]
    if '--frames' in args:
        frames = int(args[args.index('--frames') + 1])
    alt = '--no-alt' not in args
    quiet = '--quiet' in args
    run, W, rows, alts = analyse(stage, frames, alt)
    if '--json' in args:
        # machine-readable placements for doa2conv: one entry per drawn instance;
        # matrix rows are row vectors (p_world = p_local * M), relative to the stage frame W
        import json
        insts = []
        for k, yes, info, sph in rows:
            if yes == 'yes':
                for R, d, txt in info:
                    insts.append({'chunk': k, 'm': [[float(x) for x in R[i][:3]] for i in range(4)],
                                  'animated': 'ANIMATED' in txt, 'camera_dependent': 'camera-dependent' in txt})
        path = args[args.index('--json') + 1]
        with open(path, 'w') as fp:
            json.dump({'stage': stage, 'chunks': run.nchunk, 'instances': insts}, fp)
        print('wrote %s (%d instances)' % (path, len(insts)))
        return
    print('stage%02d: %d chunks, init 0x%x, draw 0x%x, executed %d instructions, header[0x14]=%d' % (
        stage, run.nchunk, run.m.r32(INIT_TAB + 4 * stage), run.m.r32(DRAW_TAB + 4 * stage), run.c.count,
        struct.unpack_from('<I', run.psp, 0x14)[0]))
    print('stage frame W (most common draw matrix) T=(%.3f %.3f %.3f)%s' % (
        W[3][0], W[3][1], W[3][2], '' if is_ident([r[:] for r in W[:3]] + [[0, 0, 0, 1]]) else ' (non-trivial rotation!)'))
    inst = []
    nyes = 0
    for k, yes, info, sph in rows:
        s = 'chunk %3d sph=(%8.2f %8.2f %8.2f r%7.2f) ' % ((k,) + tuple(sph))
        if yes == 'yes':
            nyes += 1
            for R, d, txt in info:
                inst.append((k, R, d[1]))
            if not quiet:
                if len(info) == 1:
                    print(s + 'drawn: ' + info[0][2])
                else:
                    print(s + 'drawn x%d:' % len(info))
                    for R, d, txt in info:
                        print('        ' + txt)
        elif not quiet:
            print(s + 'NOT drawn: ' + info)
    nv, nt = write_obj(stage, inst, out)
    print('normal state: %d/%d chunks drawn, %d instances, OBJ %s/stage%02d_normal.obj (%d verts, %d tris)' % (
        nyes, run.nchunk, len(inst), out, stage, nv, nt))


if __name__ == '__main__':
    main()
