#!/usr/bin/env python3
"""Reference decoder for Dead or Alive 2 Hardcore (PS2, SLPS_250.26) .mot files.

Pure Python, no dependencies. See motion.md in the same directory for the spec.

Usage:
  python3 -I motion_ref.py <file.mot>                    # list motions
  python3 -I motion_ref.py <file.mot> <index> [nframes]  # dump one motion
  python3 -I motion_ref.py <file.mot> --check            # validate every motion

<index> is the slot index in the motion table (for t_*.mot files: the
motion ID from the header, e.g. 712, or '#0', '#1' for the n-th entry).
"""
import math
import struct
import sys

# ---------------------------------------------------------------- constants
VALUE_SCALE = 10000.0        # key value  -> float  (lit4 constant 10000.0f, gp-0x78b4)
TAN24_SCALE = 1000000.0      # mode-0 24-bit slopes (lit4 constant 1e6f, gp-0x78b0)
TAN16_SCALE = 2.0 ** -17     # mode-3 16-bit slopes (lui 0x3700)
QUAD_SCALE = 2.0 ** -15      # mode-2 16-bit curvature (lui 0x3800)
KEY_SIZE = {0: 10, 1: 4, 2: 6, 3: 8}   # table at 0x0049fe30 in the ELF
NUM_TRACKS = 44

# Track layout (verified from the motion-start routine at 0x0029ed38):
#   0..2   root translation X,Y,Z        (float = v/1e4)
#   3..5   rotation group A  X,Y,Z       (radians = v/1e4)  [raw-capable]
#   6..8   rotation group B  X,Y,Z                           [raw-capable]
#   9..11  rotation group C  X,Y,Z                           [raw-capable]
#   12+8*i .. : limb i (i=0..3)
#       +0..+2 effector translation X,Y,Z (float)
#       +3..+5 effector rotation X,Y,Z (radians)           [raw-capable]
#       +6..+7 two extra angles (radians)
GROUPS = [("root_pos", "pos", 0), ("rotA", "rot", 3), ("rotB", "rot", 6), ("rotC", "rot", 9)]
for _i in range(4):
    _b = 12 + 8 * _i
    GROUPS += [("limb%d_pos" % _i, "pos", _b), ("limb%d_rot" % _i, "rot", _b + 3),
               ("limb%d_aux" % _i, "aux", _b + 6)]
GROUP_WIDTH = {"pos": 3, "rot": 3, "aux": 2}


def u16(d, o):
    return struct.unpack_from("<H", d, o)[0]


def s16(d, o):
    return struct.unpack_from("<h", d, o)[0]


def u32(d, o):
    return struct.unpack_from("<I", d, o)[0]


# ---------------------------------------------------------------- tables
def motion_table(d, name=""):
    """Return list of (slot_id, pointer_table_offset)."""
    base = name.rsplit("/", 1)[-1]
    if base.startswith("t_"):
        out, o = [], 0
        while True:
            mid, off = struct.unpack_from("<II", d, o)
            if mid == 0xFFFFFFFF:
                return out
            out.append((mid, off))
            o += 8
    out, i = [], 0
    while True:
        v = u32(d, i * 4)
        if v == 0:
            return out
        out.append((i, v))
        i += 1


# ---------------------------------------------------------------- curves
def key_value(d, p):
    """20-bit signed value: top nibble of the key word = bits 16..19."""
    w = u16(d, p)
    v = ((w & 0xF000) << 4) | u16(d, p + 2)
    if v & 0x80000:
        v -= 0x100000
    return v / VALUE_SCALE


def parse_curve(d, p):
    """Return list of segments (t0, dt, mode, p0, coeffs) and the end time.

    Times are 0-based (game frame 1 == local time 0)."""
    segs, t = [], 0
    while True:
        w = u16(d, p)
        mode, dt = w & 3, (w >> 2) & 0x3FF
        p0 = key_value(d, p)
        if (w & 0xFFF) == 0:                       # terminator key: hold value
            segs.append((t, 0, None, p0, (p0, 0.0, 0.0, 0.0)))
            return segs, t
        nxt = p + KEY_SIZE[mode]
        p1 = key_value(d, nxt)
        D = float(dt)
        slope = (p1 - p0) / D
        if mode == 1:                               # linear (0x00243340)
            c = (p0, slope, 0.0, 0.0)
        elif mode == 2:                             # quadratic (0x00243370)
            m = s16(d, p + 4) * QUAD_SCALE
            c = (p0, slope + m * D, -m, 0.0)
        else:                                       # cubic Hermite
            if mode == 3:                           # (0x002432a0) 16-bit slopes
                T0 = s16(d, p + 4) * TAN16_SCALE
                T1 = s16(d, p + 6) * TAN16_SCALE
            else:                                   # mode 0 (0x002431d0) 24-bit slopes
                a = (struct.unpack_from("<b", d, p + 6)[0] << 16) | u16(d, p + 4)
                b = (struct.unpack_from("<b", d, p + 7)[0] << 16) | u16(d, p + 8)
                T0, T1 = a / TAN24_SCALE, b / TAN24_SCALE
            c3 = (T0 + T1 - 2.0 * slope) / (D * D)
            c2 = (3.0 * slope - 2.0 * T0 - T1) / D
            c = (p0, T0, c2, c3)
        segs.append((t, dt, mode, p0, c))
        t += dt
        p = nxt


def eval_curve(segs, t):
    """Evaluate at 0-based time t (float ok)."""
    for (t0, dt, mode, p0, c) in segs:
        if dt == 0 or t < t0 + dt:
            u = max(0.0, t - t0) if dt else 0.0
            return ((c[3] * u + c[2]) * u + c[1]) * u + c[0]
    return segs[-1][4][0]


# ---------------------------------------------------------------- motion
class Motion:
    def __init__(self, d, ptab):
        self.d = d
        self.ptab = ptab
        self.ptrs = list(struct.unpack_from("<%dI" % NUM_TRACKS, d, ptab))
        self.curves = {}
        self.raw = {}          # group start track -> data offset
        length = 0
        for name, kind, b in GROUPS:
            if kind == "rot" and self.ptrs[b] == self.ptrs[b + 1]:
                self.raw[b] = self.ptrs[b]
                continue
            for k in range(b, b + GROUP_WIDTH[kind]):
                segs, end = parse_curve(d, self.ptrs[k])
                self.curves[k] = segs
                length = max(length, end)
        self.length = length            # last key time (0-based)
        self.frames = length + 1        # number of integer frames

    def sample(self, f):
        """Sample at 0-based frame f. Returns dict group -> tuple.
        pos: game units (float); rot/aux: radians."""
        out = {}
        for name, kind, b in GROUPS:
            if b in self.raw:
                o = self.raw[b] + 6 * int(f)
                out[name] = tuple(u16(self.d, o + 2 * j) * (2 * math.pi / 65536.0) for j in range(3))
            else:
                out[name] = tuple(eval_curve(self.curves[k], f) for k in range(b, b + GROUP_WIDTH[kind]))
        return out


def euler_to_quat(x, y, z):
    """Game rotation order: matrix = Rz(z) * Ry(y) * Rx(x) (column vectors),
    i.e. X applied first. Returns quaternion (x, y, z, w) = qz * qy * qx."""
    cx, sx = math.cos(x / 2), math.sin(x / 2)
    cy, sy = math.cos(y / 2), math.sin(y / 2)
    cz, sz = math.cos(z / 2), math.sin(z / 2)
    return (sx * cy * cz - cx * sy * sz,
            cx * sy * cz + sx * cy * sz,
            cx * cy * sz - sx * sy * cz,
            cx * cy * cz + sx * sy * sz)


def main(argv):
    if len(argv) < 2:
        print(__doc__)
        return 1
    path = argv[1]
    d = open(path, "rb").read()
    tab = motion_table(d, path)
    if len(argv) == 2:
        uniq = {}
        for sid, off in tab:
            uniq.setdefault(off, []).append(sid)
        print("%s: %d slots, %d distinct motions" % (path, len(tab), len(uniq)))
        for off, ids in sorted(uniq.items()):
            if off + 4 * NUM_TRACKS > len(d):
                print("  ptab 0x%06x TRUNCATED (past end of file) slots %s" % (off, ids[:8]))
                continue
            m = Motion(d, off)
            print("  ptab 0x%06x frames %4d raw_groups %s slots %s%s" % (
                off, m.frames, sorted(m.raw) or "-", ids[:8], " ..(%d)" % len(ids) if len(ids) > 8 else ""))
        return 0
    if argv[2] == "--check":
        bad = 0
        for off in sorted(set(o for _, o in tab)):
            try:
                Motion(d, off)
            except Exception as e:
                bad += 1
                print("motion at 0x%x: %r" % (off, e))
        print("checked %d motions, %d errors" % (len(set(o for _, o in tab)), bad))
        return 0
    sel = argv[2]
    if sel.startswith("#"):
        off = tab[int(sel[1:])][1]
    else:
        off = dict(tab)[int(sel, 0)]
    m = Motion(d, off)
    n = int(argv[3]) if len(argv) > 3 else 5
    print("motion slot %s ptab=0x%x frames=%d (60 fps assumed) tracks=%d raw_rot_groups=%s" % (
        sel, off, m.frames, NUM_TRACKS, sorted(m.raw)))
    for f in list(range(min(n, m.frames))) + ([m.frames - 1] if n < m.frames else []):
        s = m.sample(f)
        print("frame %d" % f)
        for name, kind, b in GROUPS:
            v = s[name]
            if kind == "pos":
                txt = " ".join("%9.4f" % x for x in v)
            else:
                txt = " ".join("%8.2f" % math.degrees(x) for x in v) + "  deg"
                if kind == "rot":
                    txt += "   q(xyzw)=" + " ".join("%7.4f" % c for c in euler_to_quat(*v))
            print("  %-10s tr%02d  %s" % (name, b, txt))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
