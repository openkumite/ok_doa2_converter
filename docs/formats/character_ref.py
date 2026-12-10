#!/usr/bin/env python3
"""Reference assembler for Dead or Alive 2 Hardcore (PS2, SLPS_250.26) character models.

Pure Python 3, no third-party modules.  See character.md (same directory) for the spec.

usage:
  python3 -I character_ref.py <costume_dir> [--elf PATH] [--obj OUT.obj] [--png-dir DIR]
                              [--with-shadow] [--quiet] [--check]

  <costume_dir>  e.g. work/files/dat/char/kas00 (must contain <id>.psp/.dat/.tgs)
  --elf          SLPS_250.26 (default: <costume_dir>/../../../../raw/SLPS_250.26)
  --png-dir      folder holding <id>_NNN.png (default: out/images/char/<id>/<id> next to work/)
  --obj          write a bind-pose OBJ (+ .mtl) here
  --check        print validation numbers (joint seams, symmetry, height, floor)

What it prints per chunk: index, class, bone, world-space AABB, texture PNG names.
"""
import math
import os
import struct
import sys

# ----------------------------------------------------------------------------------------
# ELF (SLPS_250.26) tables.  Two PT_LOAD segments matter: text at VA 0x200000 (file 0x1000)
# and data at VA 0x3c6000 (file 0x1c7000).
# ----------------------------------------------------------------------------------------
ELF_DATA_VA, ELF_DATA_OFF = 0x3C6000, 0x1C7000
SKEL_PTR_TABLE_VA = 0x54BC50   # u32[25]  -> per-character bone-offset table (vec4 per bone)
COSTUME_TABLE_VA = 0x47B210    # u32[26]  -> per-character u32[] -> per-costume command list

# character index (index into both tables above) for each costume-folder prefix
CHAR_INDEX = {'zac': 0, 'tin': 1, 'jan': 2, 'kte': 3, 'ryu': 4, 'kas': 5, 'gen': 6,
              'hik': 7, 'bay': 8, 'bas': 9, 'mam': 10, 'lei': 12, 'aya': 13, 'lor': 16,
              'wba': 14, 'tng': 17, 'yti': 18, 'pdg': 23, 'sam': 24}
# costume folders that have no entry in the costume table (geometry-only fallback)
NO_TABLE_ENTRY = {'kas08'}

BONE_NAMES = ['chest', 'head', 'pelvis', 'foot_L', 'forearm_L', 'hand_L', 'thigh_L', 'shin_L',
              'upperarm_L', 'foot_R', 'forearm_R', 'hand_R', 'thigh_R', 'shin_R', 'upperarm_R',
              'eye_L', 'eye_R', 'wing1_L', 'wing2_L', 'wing3_L', 'wing1_R', 'wing2_R', 'wing3_R']


class Elf:
    def __init__(self, path):
        self.d = open(path, 'rb').read()

    def off(self, va):
        return va - ELF_DATA_VA + ELF_DATA_OFF

    def u32(self, va):
        return struct.unpack_from('<I', self.d, self.off(va))[0]

    def skeleton_offsets(self, char):
        """23 x (x,y,z): translation of bone i relative to its parent joint (bind units)."""
        base = self.u32(SKEL_PTR_TABLE_VA + 4 * char)
        return [struct.unpack_from('<3f', self.d, self.off(base + 16 * i)) for i in range(23)]

    def costume_lists(self, char, folder_rank):
        """Byte lists from the costume command list (command 0xff000000 <ptr>).

        Costume slots of a character are matched to folders by sorting the slot
        pointers by address (rank 0 = lowest address = <id>00, ...)."""
        pc = self.u32(COSTUME_TABLE_VA + 4 * char)
        slots = []
        for k in range(16):
            pl = self.u32(pc + 4 * k)
            if not (ELF_DATA_VA <= pl < 0x700000):
                break
            slots.append(pl)
        slots.sort()
        if folder_rank >= len(slots):
            return None
        pl = slots[folder_rank]
        if self.u32(pl) != 0xFF000000:
            return None
        o = self.off(self.u32(pl + 4))
        out = {0xFE: [], 0xFD: [], 0xFC: [], 0xFB: []}
        cur = 0xFE
        while True:
            b = self.d[o]
            o += 1
            if b == 0xFF:
                break
            if b in out:
                cur = b
            else:
                out[cur].append(b)
        return out


# ----------------------------------------------------------------------------------------
# .psp
# ----------------------------------------------------------------------------------------
class Psp:
    def __init__(self, path):
        d = self.d = open(path, 'rb').read()
        _, self.mesh_tab, self.tex_tab, self.n_mesh, self.n_tex, _ = struct.unpack_from('<6I', d, 0)
        self.offs = list(struct.unpack_from('<%dI' % self.n_mesh, d, self.mesh_tab))
        self.ends = self.offs[1:] + [self.mesh_tab - 0x18]
        self.chunks = [self._chunk(k) for k in range(self.n_mesh)]

    def _chunk(self, k):
        d = self.d
        base = self.offs[k]
        sphere = struct.unpack_from('<4f', d, base + 0x10)
        batches = []
        q = base + 0x20                       # first batch header
        end = self.ends[k] + 0x20
        while q < end:
            w0 = struct.unpack_from('<I', d, q)[0]
            if not (w0 >> 31):
                break
            tex, flags, _, qwc = struct.unpack_from('<4I', d, q + 0x20)
            strips = []
            a, b = q + 0x30, q + 0x20 + 16 * qwc
            i = a
            while i + 4 <= b:
                v = struct.unpack_from('<I', d, i)[0]
                if ((v >> 24) & 0x6F) == 0x6C and (v & 0x3FF) == 0 and ((v >> 16) & 0xFF) > 5:
                    n = (v >> 16) & 0xFF
                    p = i + 4
                    nl = struct.unpack_from('<I', d, p + 0x40)[0] & 0x7FFF
                    if 5 + 3 * nl <= n:
                        verts = []
                        for j in range(nl):
                            o = p + 16 * (5 + 3 * j)
                            verts.append((struct.unpack_from('<3f', d, o),
                                          struct.unpack_from('<3f', d, o + 16),
                                          struct.unpack_from('<2f', d, o + 32)))
                        strips.append(verts)
                        i = p + 16 * n
                        continue
                i += 4
            batches.append(dict(tex=None if tex == 0xFFFFFFFF else tex, flags=flags,
                                blend=(w0 >> 24) == 0x82, strips=strips))
            q = q + 16 * qwc + 32
        return dict(index=k, sphere=sphere, batches=batches)


# ----------------------------------------------------------------------------------------
# .tgs  -> texture-index to image mapping
# ----------------------------------------------------------------------------------------
def tgs_image_tables(path):
    """Returns (type0_chunks, rule_images).

    type0_chunks: tgs chunk indices whose u16 type (chunk+0) == 0, in file order.  The psp
                  texture index t refers to type0_chunks[t]  (verified from the game loader).
    rule_images:  chunks with TEX0 != 0 and TEX0.TBP0 == BITBLTBUF.DBP (how the existing
                  converter numbers <id>_NNN.png)."""
    d = open(path, 'rb').read()
    n = struct.unpack_from('<I', d, 8)[0]
    toff = struct.unpack_from('<I', d, 0x14)[0]
    offs = struct.unpack_from('<%dI' % n, d, toff)
    type0, rule = [], []
    for i, o in enumerate(offs):
        if struct.unpack_from('<H', d, o)[0] == 0:
            type0.append(i)
        tex0 = struct.unpack_from('<Q', d, o + 8)[0]
        bb = struct.unpack_from('<Q', d, o + 0x30)[0]
        if tex0 and (tex0 & 0x3FFF) == ((bb >> 32) & 0x3FFF):
            rule.append(i)
    return type0, rule


# ----------------------------------------------------------------------------------------
# .dat  (joint sections + physics list)
# ----------------------------------------------------------------------------------------
def dat_joints(dat, psp):
    """Joint ("seam") sections: chunk drawn with bone b1, ring vertices given in bone b2."""
    out = []
    o = struct.unpack_from('<I', dat, 0)[0]          # = 0x10, start of section offset list
    prev = 0
    secs = []
    while o + 4 <= len(dat):
        v = struct.unpack_from('<I', dat, o)[0]
        if v <= prev or v >= len(dat):
            break
        secs.append(v)
        prev = v
        o += 4
    for s in secs:
        h = s + 0x10
        off_idx, off_mat, packed = struct.unpack_from('<3I', dat, h)
        ch, b1, b2 = packed & 0xFF, (packed >> 8) & 0xFF, (packed >> 16) & 0xFF
        m = off_mat + 0x10
        rows = [struct.unpack_from('<3f', dat, m + 16 * i) for i in range(6)]
        B = [rows[1], rows[3], rows[5]]
        ring_start, ring_end = m + 0xA0, off_idx + 0x10
        nring = (ring_end - ring_start) // 32
        ring = [struct.unpack_from('<3f', dat, ring_start + 32 * i) for i in range(nring)]
        w = struct.unpack_from('<%dI' % ((len(dat) - ring_end) // 4), dat, ring_end)
        i = vi = 0
        groups = []
        while vi < nring:
            weight = w[i]
            i += 1
            while vi < nring and w[i] != 0:
                lst = []
                while w[i] != 0:
                    lst.append(w[i])
                    i += 1
                i += 1
                groups.append((weight, vi, lst))
                vi += 1
            i += 1
        pairs = []
        for weight, vi, lst in groups:
            q = struct.unpack_from('<3f', psp.d, psp.offs[ch] + lst[0])
            pairs.append((weight, ring[vi], q))
        out.append(dict(chunk=ch, b1=b1, b2=b2, B=B, pairs=pairs))
    return out


def dat_physics(dat):
    base = struct.unpack_from('<I', dat, 4)[0]
    out = []
    if base == 0:
        return out
    o = base
    while o + 8 <= len(dat):
        t, off = struct.unpack_from('<II', dat, o)
        o += 8
        typ = t & 0xFF
        if typ == 0xFF:
            break
        r = base + off
        if r + 0x70 > len(dat):
            continue
        rec = dict(type=typ, nodes=dat[r], bone=dat[r + 1], chunks=[],
                   seg=struct.unpack_from('<f', dat, r + 4)[0],
                   attach=struct.unpack_from('<3f', dat, r + 0x20))
        if typ in (1, 0xFE):
            lp = struct.unpack_from('<I', dat, r + 0x58)[0]
            if lp:
                q = base + lp
                for i in range(rec['nodes']):
                    if q + 2 * i + 2 > len(dat):
                        break
                    v = struct.unpack_from('<H', dat, q + 2 * i)[0]
                    if v == 0:
                        break
                    rec['chunks'].append(None if v == 0xFFFF else v)
        out.append(rec)
    return out


# ----------------------------------------------------------------------------------------
# skeleton (bind pose)
# ----------------------------------------------------------------------------------------
def vadd(a, b): return (a[0] + b[0], a[1] + b[1], a[2] + b[2])
def vsub(a, b): return (a[0] - b[0], a[1] - b[1], a[2] - b[2])
def vmul(a, s): return (a[0] * s, a[1] * s, a[2] * s)
def vlen(a): return math.sqrt(a[0] * a[0] + a[1] * a[1] + a[2] * a[2])
def cross(a, b): return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])
I3 = ((1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0))


def bind_skeleton(t):
    """World bind frames.  frame = (X, Y, Z, origin); world = X*px + Y*py + Z*pz + origin."""
    F = {}
    F[2] = I3 + ((0.0, 0.0, 0.0),)                       # pelvis = root
    F[0] = I3 + (vadd(F[2][3], t[0]),)                   # chest
    F[1] = I3 + (vadd(F[0][3], t[1]),)                   # head
    F[15] = I3 + (vadd(F[1][3], t[15]),)                 # eyes (no seam data: guessed parent/rot)
    F[16] = I3 + (vadd(F[1][3], t[16]),)
    # limbs: (upper, lower, end, parent, pole)
    limbs = [(6, 7, 3, 2, (-1.0, 0.0, 0.0)), (12, 13, 9, 2, (1.0, 0.0, 0.0)),
             (8, 4, 5, 0, (0.0, 1.0, 0.0)), (14, 10, 11, 0, (0.0, 1.0, 0.0))]
    for up, lo, en, par, pole in limbs:
        root = vadd(F[par][3], t[up])
        L1, L2 = vlen(t[lo]), vlen(t[en])
        z = vmul(t[lo], 1.0 / L1)
        y = pole
        x = cross(y, z)
        F[up] = (x, y, z, root)
        knee = vadd(root, vmul(z, L1))
        F[lo] = (vmul(x, -1), y, vmul(z, -1), knee)       # Ry(180deg) of the upper frame
        F[en] = I3 + (vadd(knee, vmul(z, L2)),)           # hand/foot: world aligned
    # tengu wings (bones 17..22): seams show identity rotation; parent of 17/20 guessed = chest
    for a, b, c in ((17, 18, 19), (20, 21, 22)):
        if vlen(t[a]) > 0 and abs(t[a][0]) < 1.0:
            F[a] = I3 + (vadd(F[0][3], t[a]),)
            F[b] = I3 + (vadd(F[a][3], t[b]),)
            F[c] = I3 + (vadd(F[b][3], t[c]),)
    return F


def xf(fr, p):
    X, Y, Z, o = fr
    return (X[0] * p[0] + Y[0] * p[1] + Z[0] * p[2] + o[0],
            X[1] * p[0] + Y[1] * p[1] + Z[1] * p[2] + o[1],
            X[2] * p[0] + Y[2] * p[1] + Z[2] * p[2] + o[2])


def xn(fr, n):
    X, Y, Z, _ = fr
    return (X[0] * n[0] + Y[0] * n[1] + Z[0] * n[2],
            X[1] * n[0] + Y[1] * n[1] + Z[1] * n[2],
            X[2] * n[0] + Y[2] * n[1] + Z[2] * n[2])


def shift(fr, d):
    return fr[:3] + (vadd(fr[3], d),)


# ----------------------------------------------------------------------------------------
def assemble(cdir, elf_path=None, png_dir=None):
    cdir = os.path.abspath(cdir)
    cid = os.path.basename(cdir)
    pre = cid[:3]
    if elf_path is None:
        elf_path = os.path.normpath(os.path.join(cdir, '..', '..', '..', '..', 'raw', 'SLPS_250.26'))
    if png_dir is None:
        png_dir = os.path.normpath(os.path.join(cdir, '..', '..', '..', '..', '..', 'out', 'images', 'char', cid, cid))
    elf = Elf(elf_path)
    psp = Psp(os.path.join(cdir, cid + '.psp'))
    dat = open(os.path.join(cdir, cid + '.dat'), 'rb').read()
    type0, rule = tgs_image_tables(os.path.join(cdir, cid + '.tgs'))

    char = CHAR_INDEX[pre]
    t = elf.skeleton_offsets(char)
    frames = bind_skeleton(t)

    # chunk -> attachment
    att = {}
    notes = []
    lists = None
    if cid not in NO_TABLE_ENTRY:
        folders = sorted(x for x in os.listdir(os.path.dirname(cdir)) if x.startswith(pre)
                         and x not in NO_TABLE_ENTRY)
        lists = elf.costume_lists(char, folders.index(cid))
    if lists is None:
        notes.append('no costume table entry: rigid chunk->bone lists unavailable')
    joints = dat_joints(dat, psp)
    phys = dat_physics(dat)
    extra_inst = {}
    if lists:
        for b, ch in enumerate(lists[0xFE]):
            att.setdefault(ch, ('rigid', b))
        for j, ch in enumerate(lists[0xFD]):
            att.setdefault(ch, ('eye', 15 + j))
    for jn in joints:
        att.setdefault(jn['chunk'], ('joint', jn['b1']))
    for r in phys:
        if r['type'] != 1:
            continue
        for node, ch in enumerate(r['chunks']):
            if ch is not None and ch < psp.n_mesh:
                if ch not in att:
                    att[ch] = ('phys', r['bone'], node, r['attach'], r['seg'])
                    extra_inst[ch] = []
                elif att[ch][0] == 'phys':        # same chunk re-used by further nodes
                    extra_inst[ch].append(('phys', r['bone'], node, r['attach'], r['seg']))
    if lists:
        for b, ch in enumerate(lists[0xFC]):
            att.setdefault(ch, ('shadow', b))
        for ch in lists[0xFB]:
            att.setdefault(ch, ('fx', None))

    def chunk_frame(a):
        kind = a[0]
        if kind in ('rigid', 'eye', 'joint', 'shadow'):
            return frames.get(a[1])
        if kind == 'phys':
            _, bone, node, attach, seg = a
            parent = frames.get(bone)
            if parent is None:
                return None
            o = vadd(xf(parent, attach), (0.0, -seg * node, 0.0))   # rest: hang straight down
            return I3 + (o,)
        return None

    # floor: lowest vertex of the two rigid feet -> y = 0
    lowest = None
    for b in (3, 9):
        if lists and b < len(lists[0xFE]):
            for bt in psp.chunks[lists[0xFE][b]]['batches']:
                for s in bt['strips']:
                    for p, _, _ in s:
                        y = xf(frames[b], p)[1]
                        lowest = y if lowest is None else min(lowest, y)
    lift = (0.0, -(lowest or 0.0), 0.0)
    frames = {k: shift(v, lift) for k, v in frames.items()}

    def png_name(tex):
        if tex is None:
            return None
        if tex >= len(type0):
            return '<bad tex %d>' % tex
        ch = type0[tex]
        idx = rule.index(ch) if ch in rule else tex
        return '%s_%03d.png' % (cid, idx)

    out = []
    for c in psp.chunks:
        a = att.get(c['index'], ('unknown', None))
        fr = chunk_frame(a)
        pts = []
        tri_src = []
        for bt in c['batches']:
            for s in bt['strips']:
                tri_src.append((bt['tex'], s))
                if fr is not None:
                    pts.extend(xf(fr, p) for p, _, _ in s)
        aabb = None
        if pts:
            aabb = tuple(min(p[i] for p in pts) for i in range(3)) + tuple(max(p[i] for p in pts) for i in range(3))
        inst = [fr] + [chunk_frame(x) for x in extra_inst.get(c['index'], [])]
        out.append(dict(index=c['index'], att=a, frame=fr, instances=inst, aabb=aabb, strips=tri_src,
                        textures=sorted({png_name(bt['tex']) for bt in c['batches'] if bt['tex'] is not None})))
    return dict(cid=cid, char=char, offsets=t, frames=frames, chunks=out, joints=joints,
                lists=lists, notes=notes, png_dir=png_dir, pelvis_height=lift[1], psp=psp,
                tex_png=png_name)


def write_obj(model, path, with_shadow=False):
    mtl = os.path.splitext(path)[0] + '.mtl'
    used = set()
    vs, vts, vns, lines = [], [], [], []
    for c in model['chunks']:
        kind = c['att'][0]
        if c['frame'] is None or kind in ('fx', 'unknown') or (kind == 'shadow' and not with_shadow):
            continue
        for ii, fr in enumerate(c['instances']):
            if fr is None:
                continue
            lines.append('o chunk%02d_%s_%s%s' % (c['index'], kind, c['att'][1], '_inst%d' % ii if ii else ''))
            for tex, s in c['strips']:
                base = len(vs) + 1
                for p, n, uv in s:
                    vs.append(xf(fr, p))
                    vns.append(xn(fr, n))
                    vts.append((uv[0], 1.0 - uv[1]))
                name = 'tex%03d' % tex if tex is not None else 'untextured'
                used.add((name, tex))
                lines.append('usemtl ' + name)
                for j in range(len(s) - 2):
                    # Plain triangle strip, no restarts.  Winding is NOT consistent in the
                    # data (the GS draws both faces), so orient every triangle by its normals.
                    a, b, cc = base + j, base + j + 1, base + j + 2
                    pa, pb, pc = vs[a - 1], vs[b - 1], vs[cc - 1]
                    g = cross(vsub(pb, pa), vsub(pc, pa))
                    if vlen(g) < 1e-12:
                        continue
                    nsum = vadd(vadd(vns[a - 1], vns[b - 1]), vns[cc - 1])
                    if g[0] * nsum[0] + g[1] * nsum[1] + g[2] * nsum[2] < 0:
                        a, b = b, a
                    lines.append('f %d/%d/%d %d/%d/%d %d/%d/%d' % (a, a, a, b, b, b, cc, cc, cc))
    with open(path, 'w') as f:
        f.write('mtllib %s\n' % os.path.basename(mtl))
        for v in vs: f.write('v %.6f %.6f %.6f\n' % v)
        for v in vts: f.write('vt %.6f %.6f\n' % v)
        for v in vns: f.write('vn %.6f %.6f %.6f\n' % v)
        f.write('\n'.join(lines) + '\n')
    with open(mtl, 'w') as f:
        for name, tex in sorted(used, key=lambda x: x[0]):
            f.write('newmtl %s\n' % name)
            if tex is not None:
                f.write('map_Kd %s\n' % os.path.join(model['png_dir'], model['tex_png'](tex)))
            f.write('\n')
    return len(vs)


def check(model):
    F = model['frames']
    # 1. seam residual: ring vertex through bone b2 vs psp vertex through bone b1
    worst = 0.0
    n = 0
    for j in model['joints']:
        if j['b1'] not in F or j['b2'] not in F:
            continue
        for w, r, q in j['pairs']:
            if w != 16:
                continue
            worst = max(worst, vlen(vsub(xf(F[j['b2']], r), xf(F[j['b1']], q))))
            n += 1
    # 2. extents
    allp = [c['aabb'] for c in model['chunks'] if c['aabb'] and c['att'][0] in ('rigid', 'joint', 'eye')]
    lo = tuple(min(a[i] for a in allp) for i in range(3))
    hi = tuple(max(a[i + 3] for a in allp) for i in range(3))
    # 3. L/R symmetry of rigid parts (mirror x)
    sym = 0.0
    lists = model['lists']
    byc = {c['index']: c for c in model['chunks']}
    if lists:
        fe = lists[0xFE]
        for a, b in ((3, 9), (4, 10), (5, 11), (6, 12), (7, 13), (8, 14)):
            A, B = byc[fe[a]]['aabb'], byc[fe[b]]['aabb']
            if A and B:
                d = max(abs(A[0] + B[3]), abs(A[3] + B[0]), *(abs(A[i] - B[i]) for i in (1, 2, 4, 5)))
                sym = max(sym, d)
    # 4. pile at origin
    pile = sum(1 for c in model['chunks'] if c['aabb'] and c['att'][0] not in ('shadow', 'fx', 'unknown')
               and vlen(tuple((c['aabb'][i] + c['aabb'][i + 3]) / 2 for i in range(3))) < 0.05)
    # 5. UV range
    tot = inside = 0
    for c in model['chunks']:
        for tex, s in c['strips']:
            for _, _, uv in s:
                tot += 1
                inside += (-0.01 <= uv[0] <= 1.01 and -0.01 <= uv[1] <= 1.01)
    feet = []
    if lists:
        for b in (3, 9):
            a = byc[lists[0xFE][b]]['aabb']
            feet.append(a[1] if a else None)
    kinds = {}
    for c in model['chunks']:
        kinds[c['att'][0]] = kinds.get(c['att'][0], 0) + 1
    return dict(seam_max_err=worst, seam_verts=n, height=hi[1] - lo[1], bbox_min=lo, bbox_max=hi,
                pelvis_y=model['pelvis_height'], lr_sym_max_err=sym, origin_pile=pile,
                uv_in_01=inside / max(tot, 1), feet_min_y=feet, kinds=kinds)


def main(argv):
    args = [a for a in argv[1:] if not a.startswith('--')]
    opts = {}
    it = iter(argv[1:])
    for a in it:
        if a in ('--elf', '--obj', '--png-dir'):
            opts[a] = next(it)
        elif a.startswith('--'):
            opts[a] = True
    if not args:
        print(__doc__)
        return 2
    cdir = args[0]
    model = assemble(cdir, opts.get('--elf'), opts.get('--png-dir'))
    cid = model['cid']
    if not opts.get('--quiet'):
        print('# %s  char=%d  pelvis_y=%.4f  notes=%s' % (cid, model['char'], model['pelvis_height'], model['notes']))
        for c in model['chunks']:
            a = c['att']
            bone = a[1]
            bname = BONE_NAMES[bone] if isinstance(bone, int) and bone < len(BONE_NAMES) else bone
            ab = ('(%.3f %.3f %.3f)-(%.3f %.3f %.3f)' % c['aabb']) if c['aabb'] else '-'
            extra = ' node=%d' % a[2] if a[0] == 'phys' else ''
            print('chunk %2d %-7s bone=%-2s %-11s%s aabb=%s tex=%s' % (
                c['index'], a[0], bone if bone is not None else '-', bname or '', extra, ab,
                ','.join(c['textures']) or '-'))
    if '--check' in opts:
        for k, v in check(model).items():
            print('check %s = %s' % (k, v))
    if '--obj' in opts:
        nv = write_obj(model, opts['--obj'], with_shadow=bool(opts.get('--with-shadow')))
        print('wrote %s (%d vertices)' % (opts['--obj'], nv))
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv))
