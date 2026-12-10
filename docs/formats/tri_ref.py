#!/usr/bin/env python3
"""Triangle assembly for DOA2 Hardcore .psp strips, as done by the VU1 microprogram.

Reference for docs/formats/character.md, section "Triangle assembly (from VU1 code)".

Rule (decoded from the VU1 program in the executable's .vutext section, MPG image loaded at
VU1 address 0, main loop L011..L0cc and the four sibling loops):

    for each input vertex i (in strip order) the VU emits v[i] to the GS strip;
    if bit 0 of the raw u32 of v[i].pos.y is 1, it then emits a copy of v[i-1] with the
    XYZF2 ADC bit set (vertex enters the GS queue, no triangle is drawn).

So the GS sees an expanded strip e[]; every e[j] with j >= 2 that is not an ADC copy draws
triangle (e[j-2], e[j-1], e[j]).  The upper 32 bits of the strip GIF tag's REGS dword (tag bits
96..127, beyond NREG=3) are ignored by the GS and loaded but never used by the VU code; from the
data: bits 112..127 = len(e) (NLOOP + number of flags), bits 96..111 = winding bit (1 = CCW
around the vertex normals, 0 = reversed).

Usage:
    python3 -I tri_ref.py --check     before/after edge manifoldness per chunk
"""
import os
import struct
import sys

def _pos_y_flag(v):
    """v: 48 raw bytes (pos, normal, uv qwords) or a sequence of 12 u32 words."""
    if isinstance(v, (bytes, bytearray, memoryview)):
        return struct.unpack_from('<I', v, 4)[0] & 1
    return int(v[1]) & 1


def expand(vertices):
    """Return the GS vertex stream as a list of (input index, drawing kick?)."""
    e = []
    for i, v in enumerate(vertices):
        e.append((i, True))
        if _pos_y_flag(v) and len(e) >= 2:
            # copy of the previous OUTPUT vertex, ADC = 1. After back-to-back flags this is the
            # earlier ADC copy, not v[i-1] (fixes ~90% of the remaining mis-wound triangles).
            e.append((e[-2][0], False))
    return e


def triangles(strip_gif_tag, vertices):
    """Index triples (into vertices) of the triangles the GS rasterises for one strip.

    strip_gif_tag: the strip GIF tag as an int. Either the low 64 bits only (only NLOOP,
        bits 0..14, is needed) or the full 128-bit tag (low dword | REGS dword << 64); with the
        full tag, bits 96..111 (the low half of the REGS upper 32 bits) select the winding:
        1 -> returned triples are counter-clockwise around the vertex normals, 0 -> they were
        stored the other way round and are flipped here.  [winding flag: inferred from data]
    vertices: list of per-vertex records (48 raw bytes, or 12 u32 words: pos, normal, uv).
    Triangle membership is exactly what the VU1 code makes the GS draw [from code].
    """
    n = strip_gif_tag & 0x7fff
    flip = strip_gif_tag >> 64 and not (strip_gif_tag >> 96) & 1
    vertices = vertices[:n]
    e = expand(vertices)
    out = []
    for j in range(2, len(e)):
        k, draw = e[j]
        if not draw:
            continue
        a, b = e[j - 2][0], e[j - 1][0]
        if a == b or a == k or b == k:
            continue
        odd = (j % 2 == 1) != bool(flip)
        out.append((b, a, k) if odd else (a, b, k))
    return out


def plain_triangles(strip_gif_tag, vertices):
    """The old (wrong for this data) rule: plain strip, parity winding, same flip flag."""
    n = min(strip_gif_tag & 0x7fff, len(vertices))
    flip = strip_gif_tag >> 64 and not (strip_gif_tag >> 96) & 1
    out = []
    for j in range(2, n):
        odd = (j % 2 == 1) != bool(flip)
        out.append((j - 1, j - 2, j) if odd else (j - 2, j - 1, j))
    return out


# ------------------------------------------------------------------------------------------
# .psp walker (enough for --check)

def strips(path):
    """Yield (chunk, tag128, [48-byte vertex records]) for every strip of a .psp file."""
    d = open(path, 'rb').read()
    _, mt, _, nm, _, _ = struct.unpack_from('<6I', d, 0)
    offs = struct.unpack_from('<%dI' % nm, d, mt)
    for k in range(nm):
        r = offs[k]
        end = offs[k + 1] if k + 1 < nm else mt
        s = r + 0x20
        while s + 0x30 <= end:
            w0, = struct.unpack_from('<I', d, s)
            if not w0 >> 31:
                break
            qwc, = struct.unpack_from('<I', d, s + 0x2c)
            send = min(s + 0x20 + 16 * qwc, end)
            p = s + 0x30
            ups = []
            while p + 4 <= send:
                v, = struct.unpack_from('<I', d, p)
                p += 4
                c = (v >> 24) & 0x7f
                if c >= 0x60:
                    n = (v >> 16) & 0xff or 256
                    vn, vl = (c >> 2) & 3, c & 3
                    sz = ((32 >> vl) * (vn + 1) * n + 31) // 32 * 4
                    ups.append(d[p:p + sz])
                    p += sz
                elif c in (0x14, 0x15, 0x17):  # MSCAL / MSCALF / MSCNT: VU consumes the buffer
                    buf = b''.join(ups)
                    ups = []
                    if len(buf) < 64:
                        continue
                    nstrip = struct.unpack_from('<I', buf, 0)[0]
                    q = 4
                    for _ in range(nstrip):
                        if q * 16 + 16 > len(buf):
                            break
                        lo, hi = struct.unpack_from('<2Q', buf, q * 16)
                        nl = lo & 0x7fff
                        if (q + 1 + 3 * nl) * 16 > len(buf):
                            break
                        vs = [buf[(q + 1 + 3 * i) * 16:(q + 4 + 3 * i) * 16] for i in range(nl)]
                        yield k, lo | hi << 64, vs
                        q += 1 + 3 * nl
            s = send


def _stats(tris):
    """tris: list of ((p0,p1,p2), normal-sum). Returns (manifold, nTri, loose spikes, oriented)."""
    key = {}
    def wid(p):
        return key.setdefault((round(p[0] / 1e-4), round(p[1] / 1e-4), round(p[2] / 1e-4)), len(key))
    edges = {}
    tt = []
    good = 0
    for t, ns in tris:
        ids = [wid(p) for p in t]
        if len(set(ids)) < 3:
            continue
        for a, b in ((0, 1), (1, 2), (2, 0)):
            e = (min(ids[a], ids[b]), max(ids[a], ids[b]))
            edges[e] = edges.get(e, 0) + 1
        L = max(sum((t[a][c] - t[b][c]) ** 2 for c in range(3)) ** 0.5 for a, b in ((0, 1), (1, 2), (2, 0)))
        tt.append((ids, L))
        u = [t[1][c] - t[0][c] for c in range(3)]
        v = [t[2][c] - t[0][c] for c in range(3)]
        n = (u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0])
        good += sum(n[c] * ns[c] for c in range(3)) > 0
    if not edges:
        return 0.0, 0, 0, 0.0
    man = sum(1 for c in edges.values() if c == 2) / len(edges)
    med = sorted(L for _, L in tt)[len(tt) // 2]
    loose = 0
    for ids, L in tt:
        if L > 4 * med and any(edges[(min(ids[a], ids[b]), max(ids[a], ids[b]))] == 1
                               for a, b in ((0, 1), (1, 2), (2, 0))):
            loose += 1
    return man, len(tt), loose, good / len(tt)


def check(path, label, per_chunk=True):
    by = {}
    flags = hi_ok = hi_n = 0
    for k, tag, vs in strips(path):
        pos = [struct.unpack_from('<3f', v, 0) for v in vs]
        nrm = [struct.unpack_from('<3f', v, 16) for v in vs]
        a, b = by.setdefault(k, ([], []))
        for lst, fn in ((a, plain_triangles), (b, triangles)):
            lst.extend((tuple(pos[i] for i in t),
                        tuple(nrm[t[0]][c] + nrm[t[1]][c] + nrm[t[2]][c] for c in range(3)))
                       for t in fn(tag, vs))
        flags += sum(_pos_y_flag(v) for v in vs)
        hi_n += 1
        hi_ok += (tag >> 112) == len(expand(vs))
    print('== %s: %d strips, %d swap flags; REGS[63:48] == NLOOP + #flags in %d/%d strips'
          % (label, hi_n, flags, hi_ok, hi_n))
    tot = [0.0] * 8
    rows = []
    for k in sorted(by):
        A = _stats(by[k][0])
        B = _stats(by[k][1])
        rows.append((k, A, B))
        for i, (x, y) in enumerate(((A[0] * A[1], B[0] * B[1]), (A[1], B[1]), (A[2], B[2]), (A[3] * A[1], B[3] * B[1]))):
            tot[2 * i] += x; tot[2 * i + 1] += y
    if per_chunk:
        print('  chunk   manifold plain->vu1   tris plain->vu1   loose spikes   normal-agreeing winding')
        for k, A, B in rows:
            print('  %5d   %6.3f -> %.3f   %5d -> %-5d   %4d -> %-4d   %.3f -> %.3f'
                  % (k, A[0], B[0], A[1], B[1], A[2], B[2], A[3], B[3]))
    print('  TOTAL manifold %.3f -> %.3f | loose spikes %d -> %d | winding agrees with normals %.3f -> %.3f'
          ' | chunks better %d, worse %d, equal %d'
          % (tot[0] / max(tot[2], 1), tot[1] / max(tot[3], 1), tot[4], tot[5], tot[6] / max(tot[2], 1),
             tot[7] / max(tot[3], 1), sum(B[0] > A[0] + 1e-9 for _, A, B in rows),
             sum(B[0] < A[0] - 1e-9 for _, A, B in rows), sum(abs(B[0] - A[0]) <= 1e-9 for _, A, B in rows)))


if __name__ == '__main__':
    root = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '..', 'work', 'files', 'dat')
    if '--check' in sys.argv:
        brief = '--brief' in sys.argv
        for c in ('kas00', 'tin00', 'bay03', 'jan05', 'hik05'):
            check(os.path.join(root, 'char', c, c + '.psp'), c, not brief)
        for s in ('stage00', 'stage03', 'stage07'):
            check(os.path.join(root, 'stage', s, s + '.psp'), s, not brief)
    else:
        print(__doc__)
