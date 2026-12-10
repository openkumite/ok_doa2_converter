#!/usr/bin/env python3
"""Reference decoder for DOA2 Hardcore (SLPS_250.26) stage files.

Pure Python, no dependencies.  See docs/formats/stage.md for the format description.

    python3 -I stage_ref.py <stage number> [out_dir] [--all-chunks]

Reads   work/files/dat/stage/stageNN/{stageNN.psp, stageNN.tgs, sNN_dat.bin}
Writes  <out_dir>/stageNN.obj + stageNN.mtl         world-space geometry (what the arena looks like)
        <out_dir>/stageNN_local.obj                  chunks in object-local space (sprites, water
                                                     frames, debris...) that the game places at run time
Prints  chunk / vertex / triangle counts, world bounding box, UV sanity, texture mapping check,
        collision-map summary.

Materials: sub-batch texture index -> tgs image chunk -> out/images/stage/stageNN/stageNN/stageNN_NNN.png as written by
doa2conv (index = rank among tgs chunks that doa2conv's tex::Chunk::texture() accepts).
"""
import math
import os
import struct
import sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..'))
STAGE_DIR = ROOT + '/work/files/dat/stage'
IMG_DIR = ROOT + '/out/images/stage'


def u32(d, o):
    return struct.unpack_from('<I', d, o)[0]


# --------------------------------------------------------------------------------------------
# .psp
# --------------------------------------------------------------------------------------------

def vif_walk(d, p, end):
    """Yield (pos, cmd, code, data_off, nwords) for every VIF code in d[p:end]."""
    while p + 4 <= end:
        v = u32(d, p)
        cmd = (v >> 24) & 0x7f
        num = (v >> 16) & 0xff
        imm = v & 0xffff
        if cmd in (0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x10, 0x11, 0x13, 0x14, 0x15, 0x17):
            w = 0
        elif cmd == 0x20:                      # STMASK
            w = 1
        elif cmd in (0x30, 0x31):              # STROW / STCOL
            w = 4
        elif cmd == 0x4a:                      # MPG
            w = (num or 256) * 2
        elif cmd in (0x50, 0x51):              # DIRECT / DIRECTHL
            w = (imm or 65536) * 4
        elif cmd >= 0x60:                      # UNPACK
            vn, vl = (cmd >> 2) & 3, cmd & 3
            w = ((num or 256) * (32 >> vl) * (vn + 1) + 31) // 32
        else:
            raise ValueError('unknown VIF code %08x at %x' % (v, p))
        yield p, cmd, v, p + 4, w
        p += 4 + 4 * w


class Sub:
    """One material batch inside a chunk (0x30-byte header + VIF stream)."""

    def __init__(self, d, s, chunk_end):
        self.off = s
        self.gs = struct.unpack_from('<4I', d, s)            # render-state words (see doc)
        self.bsphere = struct.unpack_from('<4f', d, s + 0x10)
        self.tex, self.mode, self.par2, self.qwc = struct.unpack_from('<4I', d, s + 0x20)
        self.vif_start = s + 0x30
        self.vif_end = min(s + 0x20 + 16 * self.qwc, chunk_end)
        self.next = s + 0x20 + 16 * self.qwc
        self.batches = []        # list of VU buffers: dict qword_index -> 16 bytes
        self.vif_ops = set()
        mem = {}
        try:
            for p, cmd, v, dp, w in vif_walk(d, self.vif_start, self.vif_end):
                self.vif_ops.add(cmd if cmd < 0x60 else cmd & 0x6f)
                if cmd >= 0x60:
                    assert cmd & 0x6f == 0x6c, 'only UNPACK V4-32 seen in stages'
                    addr = v & 0x3ff
                    n = (v >> 16) & 0xff or 256
                    for i in range(n):
                        mem[addr + i] = d[dp + 16 * i: dp + 16 * i + 16]
                elif cmd in (0x14, 0x15, 0x17):  # MSCAL / MSCALF / MSCNT: VU1 consumes the buffer
                    if mem:
                        self.batches.append(mem)
                    mem = {}
        except ValueError:
            pass                                  # truncated tail (2 subs in the whole game)
        if mem:
            self.batches.append(mem)

    def strips(self):
        """Yield (giftag_lo64, [(pos3, attr4, uv2), ...]) per triangle strip.

        attr4 is a unit normal (x,y,z,1) when mode != 2, else an RGBA colour (0..255, A 0..128)."""
        for mem in self.batches:
            if 0 not in mem:
                continue
            nstrip, nqw = struct.unpack_from('<2I', mem[0])
            a, got = 4, 0
            while a < nqw and a in mem:
                tag = struct.unpack_from('<Q', mem[a])[0]
                nl = tag & 0x7fff
                verts = []
                for i in range(nl):
                    b = a + 1 + 3 * i
                    verts.append((struct.unpack_from('<3f', mem[b]), struct.unpack_from('<4f', mem[b + 1]),
                                  struct.unpack_from('<2f', mem[b + 2])))
                yield tag, verts
                a += 1 + 3 * nl
                got += 1
            assert got == nstrip, 'qw0.x is the strip count'


class Chunk:
    def __init__(self, d, k, r, end):
        self.index = k
        self.off = r
        self.hdr = struct.unpack_from('<4I', d, r)               # always (0, 1, 0, 0)
        self.bsphere = struct.unpack_from('<4f', d, r + 0x10)
        self.subs = []
        s = r + 0x20
        while s + 0x30 <= end and d[s:s + 16] != b'\0' * 16:
            sub = Sub(d, s, end)
            self.subs.append(sub)
            s = sub.next

    @property
    def local(self):
        """Heuristic: chunk modelled around the origin (placed by game code, not by the file)."""
        cx, cy, cz, r = self.bsphere
        return abs(cx) < 1e-3 and abs(cz) < 1e-3 and r < 10.0 and bool(self.subs)


class Psp:
    def __init__(self, path):
        d = open(path, 'rb').read()
        self.data = d
        h = struct.unpack_from('<6I', d, 0)
        assert h[0] == 0x18
        self.mesh_table, self.tex_table, self.nmesh, self.ntex, self.unk5 = h[1:]
        offs = struct.unpack_from('<%dI' % self.nmesh, d, self.mesh_table)
        self.textures = [struct.unpack_from('<HHII', d, self.tex_table + 12 * i) for i in range(self.ntex)]
        self.chunks = []
        for k in range(self.nmesh):
            end = offs[k + 1] if k + 1 < self.nmesh else self.mesh_table
            self.chunks.append(Chunk(d, k, offs[k], end))


def strip_triangles(verts):
    """Triangle-strip -> triangles (index triples), dropping degenerate stitch triangles."""
    out = []
    for i in range(2, len(verts)):
        a, b, c = i - 2, i - 1, i
        pa, pb, pc = verts[a][0], verts[b][0], verts[c][0]
        if pa == pb or pb == pc or pa == pc:
            continue
        out.append((a, b, c) if i % 2 == 0 else (b, a, c))
    return out


# --------------------------------------------------------------------------------------------
# .tgs  ->  psp texture index mapping
# --------------------------------------------------------------------------------------------

KNOWN_PSM = (0x00, 0x01, 0x02, 0x0a, 0x13, 0x14, 0x1b, 0x24, 0x2c)
INDEXED = (0x13, 0x14, 0x1b, 0x24, 0x2c)


def tgs_chunks(path):
    g = open(path, 'rb').read()
    if len(g) < 0x30 or g[:4] != b'tgs\0':
        return []
    n = u32(g, 8)
    out = []
    for k in range(n):
        o = u32(g, 0x30 + 4 * k)
        misc = u32(g, o)
        tex0 = struct.unpack_from('<Q', g, o + 8)[0]
        dbp = (struct.unpack_from('<Q', g, o + 0x30)[0] >> 32) & 0x3fff
        out.append((k, misc, tex0, dbp))
    return out


def doa2conv_accepts(misc, tex0, dbp):
    """Mirror of doa2conv tex::Chunk::texture() (decides which chunks become PNGs)."""
    psm = (tex0 >> 20) & 0x3f
    tw, th = (tex0 >> 26) & 0xf, (tex0 >> 30) & 0xf
    cpsm = (tex0 >> 51) & 0xf
    return psm in KNOWN_PSM and tw <= 10 and th <= 10 and \
        (tex0 & 0x3fff) == dbp and (psm not in INDEXED or cpsm in (0, 2, 0xa))


def texture_map(psp, tgs_path):
    """Sub-batch texture index (par[0]) -> tgs chunk index, plus the psp-table order.

    par[0] indexes the list of tgs *image* chunks (misc & 3 == 0) in file order.  The psp texture
    table lists the same textures in a different order: tgs texture j is described by psp entry
    order[j], order = [entries with flags&0xff != 1] + [entries with flags&0xff == 1] (table order
    inside each group).  Stage 06 is the one exception (identity order)."""
    ch = tgs_chunks(tgs_path)
    texchunks = [c for c in ch if c[1] & 3 == 0]          # misc&3: 0 image, 1 continuation, 2 CLUT
    T = psp.textures

    def dims(c):
        return 1 << ((c[2] >> 26) & 0xf), 1 << ((c[2] >> 30) & 0xf)

    def score(order):                                      # tgs may hold down-scaled copies
        ok = 0
        for j, i in enumerate(order):
            if j < len(texchunks):
                (w, h), (pw, ph) = dims(texchunks[j]), T[i][:2]
                ok += (pw * h == ph * w and w <= pw)
        return ok
    grouped = [i for i, t in enumerate(T) if t[2] & 0xff != 1] + [i for i, t in enumerate(T) if t[2] & 0xff == 1]
    seq = list(range(len(T)))
    order, rule = (grouped, 'grouped') if score(grouped) >= score(seq) else (seq, 'sequential')
    return [c[0] for c in texchunks], order, ch, rule, score(order)


def png_size(path):
    with open(path, 'rb') as f:
        h = f.read(24)
    return struct.unpack('>II', h[16:24])


# --------------------------------------------------------------------------------------------
# sNN_dat.bin  (collision: floor height/attribute grid + wall polygon)
# --------------------------------------------------------------------------------------------

def dat_areas(d):
    """Split into standard area blocks {u32 0x10, pts_off, edges_off, end} (offsets block-relative)."""
    if len(d) < 16:
        return []
    h0 = u32(d, 0)
    if h0 in (0x8, 0x10) and u32(d, h0) == 0x10:          # container: u32 offsets[h0/4]
        offs = [u32(d, 4 * i) for i in range(h0 // 4)] + [len(d)]
        return [d[offs[i]:offs[i + 1]] for i in range(len(offs) - 1)]
    if h0 == 0x10 and u32(d, 4) < u32(d, 8) <= u32(d, 12) <= len(d):
        return [d]
    return None                                           # other formats (stages 14, 23, 32)


def guess_width(grid):
    n, best = len(grid), (0, None)
    for w in range(40, min(n // 20, 800)):
        if n % w:
            continue
        num = den = 0
        for i in range(0, n - w, 7):
            if grid[i] != 0x8000:
                den += 1
                num += abs((grid[i] & 0xfff) - (grid[i + w] & 0xfff)) < 24
        if den and num / den > best[0] + 1e-9:
            best = (num / den, w)
    return best[1]


def parse_area(b):
    _, po, eo, end = struct.unpack_from('<4I', b, 0)
    grid = struct.unpack_from('<%dH' % ((po - 0x10) // 2), b, 0x10)
    pts = [struct.unpack_from('<2f', b, po + 8 * i) for i in range((eo - po) // 8)]
    edges = [struct.unpack_from('<HHHBB', b, eo + 8 * i) for i in range((end - eo) // 8)]
    return grid, pts, edges


# --------------------------------------------------------------------------------------------

def main():
    args = [a for a in sys.argv[1:] if not a.startswith('--')]
    all_chunks = '--all-chunks' in sys.argv
    s = int(args[0])
    out = args[1] if len(args) > 1 else '.'
    os.makedirs(out, exist_ok=True)
    nn = '%02d' % s
    base = '%s/stage%s/' % (STAGE_DIR, nn)
    psp = Psp(base + 'stage%s.psp' % nn)

    # texture mapping
    tmap, order, tch, rule, compat = texture_map(psp, base + 'stage%s.tgs' % nn)
    png_rank, r = {}, 0
    for k, misc, tex0, dbp in tch:
        if doa2conv_accepts(misc, tex0, dbp):
            png_rank[k] = r
            r += 1
    img_dir = '%s/stage%s/stage%s' % (IMG_DIR, nn, nn)
    png_of, png_ok, png_missing = {}, 0, 0
    for i, k in enumerate(tmap):
        if k is None or k not in png_rank:
            continue
        p = '%s/stage%s_%03d.png' % (img_dir, nn, png_rank[k])
        png_of[i] = p
        if os.path.exists(p):
            tex0 = [c for c in tch if c[0] == k][0][2]
            png_ok += png_size(p) == (1 << ((tex0 >> 26) & 0xf), 1 << ((tex0 >> 30) & 0xf))
        else:
            png_missing += 1

    # geometry
    with open('%s/stage%s.mtl' % (out, nn), 'w') as mtl:
        mtl.write('newmtl notex\nKd 1 1 1\n')
        for i in range(psp.ntex):
            mtl.write('newmtl tex%03d\nKd 1 1 1\n' % i)
            if i in png_of:
                mtl.write('map_Kd %s\n' % png_of[i])
    stats = {'world': [0, 0, 0], 'local': [0, 0, 0]}       # chunks, verts, tris
    bb = [[1e30] * 3, [-1e30] * 3]
    floor_area = {}                     # y (0.25 bins) -> area of up/down-facing tris near the centre
    uv_total = uv_sane = uv_unit = 0
    modes, prims, ops = {}, {}, set()
    files = {}
    for key in ('world', 'local'):
        f = open('%s/stage%s%s.obj' % (out, nn, '' if key == 'world' else '_local'), 'w')
        f.write('mtllib stage%s.mtl\n' % nn)
        files[key] = [f, 0]
    for c in psp.chunks:
        key = 'local' if (c.local and not all_chunks) else 'world'
        f, vbase = files[key]
        if not c.subs:
            continue
        stats[key][0] += 1
        f.write('o chunk%03d\n' % c.index)
        for sub in c.subs:
            modes[sub.mode] = modes.get(sub.mode, 0) + 1
            ops |= sub.vif_ops
            f.write('usemtl %s\n' % ('notex' if sub.tex == 0xffffffff else 'tex%03d' % sub.tex))
            for tag, verts in sub.strips():
                prim = (tag >> 47) & 0x7ff
                prims[prim] = prims.get(prim, 0) + 1
                for (p, a, t) in verts:
                    if sub.mode == 2:                      # prelit: RGBA, 0x80 = 1.0
                        col = ' %.3f %.3f %.3f' % tuple(min(1.0, a[i] / 128.0) for i in range(3))
                    else:
                        col = ''
                    f.write('v %.5f %.5f %.5f%s\n' % (p[0], p[1], p[2], col))
                    f.write('vt %.5f %.5f\n' % (t[0], 1.0 - t[1]))
                    if sub.mode != 2:
                        f.write('vn %.4f %.4f %.4f\n' % (a[0], a[1], a[2]))
                    else:
                        f.write('vn 0 1 0\n')
                    if key == 'world':
                        for i in range(3):
                            bb[0][i] = min(bb[0][i], p[i])
                            bb[1][i] = max(bb[1][i], p[i])
                        uv_total += 1
                        uv_sane += all(-8.0 <= x <= 8.0 for x in t)
                        uv_unit += all(-0.01 <= x <= 1.01 for x in t)
                tris = strip_triangles(verts)
                if key == 'world':
                    for (a, b, cc) in tris:
                        p0, p1, p2 = verts[a][0], verts[b][0], verts[cc][0]
                        ux, uy, uz = (p1[i] - p0[i] for i in range(3))
                        vx, vy, vz = (p2[i] - p0[i] for i in range(3))
                        nx, ny, nz = uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx
                        ln = math.sqrt(nx * nx + ny * ny + nz * nz)
                        cx, cy, cz = ((p0[i] + p1[i] + p2[i]) / 3 for i in range(3))
                        if ln > 0 and abs(ny) / ln > 0.95 and abs(cx) < 15 and abs(cz) < 15:
                            yb = round(cy * 4) / 4
                            floor_area[yb] = floor_area.get(yb, 0) + ln / 2
                for (a, b, cc) in tris:
                    ia, ib, ic = vbase + a + 1, vbase + b + 1, vbase + cc + 1
                    f.write('f %d/%d/%d %d/%d/%d %d/%d/%d\n' % (ia, ia, ia, ib, ib, ib, ic, ic, ic))
                vbase += len(verts)
                stats[key][1] += len(verts)
                stats[key][2] += len(tris)
        files[key][1] = vbase
    for f, _ in files.values():
        f.close()

    print('stage%s: %d chunks (header word5=%d), %d psp textures' % (nn, psp.nmesh, psp.unk5, psp.ntex))
    print('  world-space : %d chunks, %d verts, %d tris' % tuple(stats['world']))
    print('  local-space : %d chunks, %d verts, %d tris  (unplaced; -> stage%s_local.obj)' % (tuple(stats['local']) + (nn,)))
    print('  empty chunks: %d' % sum(1 for c in psp.chunks if not c.subs))
    print('  world bbox  : min (%.2f, %.2f, %.2f)  max (%.2f, %.2f, %.2f)' % tuple(bb[0] + bb[1]))
    if floor_area:
        tot = sum(floor_area.values())
        top = sorted(floor_area.items(), key=lambda kv: -kv[1])[:3]
        print('  horizontal area within |x|,|z|<15 by height: %s (total %.0f)'
              % (', '.join('y=%.2f: %.0f%%' % (y, 100 * a / tot) for y, a in top), tot))
    if uv_total:
        print('  UVs in [-8,8]: %.4f   in [0,1]: %.4f   (%d verts)' % (uv_sane / uv_total, uv_unit / uv_total, uv_total))
    print('  sub modes (par[1]) : %s' % dict(sorted(modes.items())))
    print('  GIF PRIM values    : %s' % {hex(k): v for k, v in sorted(prims.items())})
    print('  VIF ops seen       : %s' % sorted(hex(x) for x in ops))
    gs_ok = gs_n = 0                    # sub gs word 2: bits 0-2 log2(h)-3, bits 3-5 log2(w)-3
    for c in psp.chunks:
        for sub in c.subs:
            if sub.tex < len(order):
                w2 = sub.gs[2]
                gs_n += 1
                gs_ok += psp.textures[order[sub.tex]][:2] == (8 << ((w2 >> 3) & 7), 8 << (w2 & 7))
    print('  textures: %d tgs images for %d psp entries; psp order rule=%s (%d/%d size-compatible);'
          % (len(tmap), psp.ntex, rule, compat, psp.ntex))
    print('            sub gs-word size check %d/%d; %d PNG sizes verified, %d PNGs missing'
          % (gs_ok, gs_n, png_ok, png_missing))

    # collision map
    d = open(base + 's%s_dat.bin' % nn, 'rb').read()
    areas = dat_areas(d)
    if areas is None:
        print('  dat: %d bytes, non-standard layout (header %08x)' % (len(d), u32(d, 0)))
    elif not areas:
        print('  dat: %d-byte stub %s (no collision map)' % (len(d), d.hex()))
    for ai, b in enumerate(areas or []):
        grid, pts, edges = parse_area(b)
        w = guess_width(grid)
        attrs = {}
        for v in grid:
            if v != 0x8000:
                attrs[v >> 12] = attrs.get(v >> 12, 0) + 1
        xs = [p[0] for p in pts] or [0]
        zs = [p[1] for p in pts] or [0]
        types = {}
        for e in edges:
            types[e[3]] = types.get(e[3], 0) + 1
        print('  dat area %d: grid %d cells (row width guess %s -> %sx%s), attr nibbles %s'
              % (ai, len(grid), w, (len(grid) // w) if w else '?', w, dict(sorted(attrs.items()))))
        print('              wall polygon %d points, %d edges, x %.2f..%.2f z %.2f..%.2f, edge types %s'
              % (len(pts), len(edges), min(xs), max(xs), min(zs), max(zs), dict(sorted(types.items()))))


if __name__ == '__main__':
    main()
