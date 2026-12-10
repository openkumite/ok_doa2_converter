#!/usr/bin/env python3
"""Reference pose builder for Dead or Alive 2 Hardcore (PS2, SLPS_250.26).

Turns one sample of the 44 motion tracks (motion_ref.Motion.sample) into world frames of the
23 skeleton bones, exactly as the game's skeleton builder does (see motion.md section 12):

    0x0029f300  per-player skeleton builder (world matrix, calls the three below)
    0x0029f798  limb targets + hinge axes into the IK work area (0x0054dc60 + 0x200*player)
    0x0029fb78  pelvis / chest / head, shoulder and hip joints, then tail-calls
    0x002a2c10  two-bone IK + hand/foot orientation for the 4 limbs
    0x0029b3b8  per-character IK setup (bone lengths, reach)

Pure Python, no dependencies. Frames are (X, Y, Z, O) like character_ref.py:
world = X*px + Y*py + Z*pz + O.  Character space: Y up, the character faces +Z,
player yaw = 0 and player position = (0, 0, 0).

Usage:
  python3 -I pose_ref.py <file.mot> <slot> <frame>        # print the bone frames
  python3 -I pose_ref.py --check [mot ...]                 # validation statistics
"""
import math
import os
import struct
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import motion_ref  # noqa: E402

ROOT = os.path.abspath(os.path.join(HERE, "..", ".."))
ELF_PATH = os.path.join(ROOT, "work", "raw", "SLPS_250.26")
BIN_DIR = os.path.join(ROOT, "work", "files", "bin")
SKEL_PTR_TABLE_VA = 0x54BC50
ANG = 2 * math.pi / 65536.0

# IK limbs in game order [code 0x0029b3b8, table 0x0054ea50]:
#   (upper, lower, end, parent, joint offset index, side_sign)
#   side_sign = -1: the solver negates both IK angles (limbs 0 and 2) [code 0x002a2e44]
#   motion limb i drives IK limb i (pose+0x40+0x30i -> work area limb i) [code 0x0029f830]
IK_LIMBS = [
    (14, 10, 11, 0, 14, -1),   # 0: right arm  (shoulder t[14], chest)
    (8, 4, 5, 0, 8, +1),       # 1: left arm   (shoulder t[8],  chest)
    (12, 13, 9, 2, 12, -1),    # 2: right leg  (hip t[12], pelvis)
    (6, 7, 3, 2, 6, +1),       # 3: left leg   (hip t[6],  pelvis)
]
# bone lengths [code 0x0029b3b8]: L1 = |component of t[lower]|, L2 = |component of t[end]|
#   arms use the x component, legs the y component; reach = L1 + L2 (no margin)
IK_EPS = 0.00097   # float at gp-0x7450 (0x00678120), added to |d|^2 before sqrt [code 0x002a2d04]


# ------------------------------------------------------------------ small linear algebra
def vadd(a, b): return (a[0] + b[0], a[1] + b[1], a[2] + b[2])
def vsub(a, b): return (a[0] - b[0], a[1] - b[1], a[2] - b[2])
def vmul(a, s): return (a[0] * s, a[1] * s, a[2] * s)
def dot(a, b): return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
def vlen(a): return math.sqrt(dot(a, a))
def cross(a, b): return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])
def norm(a):
    l = vlen(a)
    return vmul(a, 1.0 / l) if l > 0 else a


IDENT = ((1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0), (0.0, 0.0, 0.0))


def xf(F, p):
    X, Y, Z, O = F
    return (X[0] * p[0] + Y[0] * p[1] + Z[0] * p[2] + O[0],
            X[1] * p[0] + Y[1] * p[1] + Z[1] * p[2] + O[1],
            X[2] * p[0] + Y[2] * p[1] + Z[2] * p[2] + O[2])


def xn(F, n):
    return vsub(xf(F, n), F[3])


def compose(F, G):
    """F * G (G is local to F). The game's helpers (rotX/Y/Z 0x387578.., translate 0x387898,
    basis 0x387c90) all post-multiply in this sense: M_new = M * Local (column convention)."""
    return (xn(F, G[0]), xn(F, G[1]), xn(F, G[2]), xf(F, G[3]))


def trans(v):
    return IDENT[:3] + (tuple(v),)


def rot_x(a):
    c, s = math.cos(a), math.sin(a)
    return ((1.0, 0.0, 0.0), (0.0, c, s), (0.0, -s, c), (0.0, 0.0, 0.0))


def rot_y(a):   # [code 0x387a00]: X' = cX - sZ, Z' = sX + cZ
    c, s = math.cos(a), math.sin(a)
    return ((c, 0.0, -s), (0.0, 1.0, 0.0), (s, 0.0, c), (0.0, 0.0, 0.0))


def rot_z(a):
    c, s = math.cos(a), math.sin(a)
    return ((c, s, 0.0), (-s, c, 0.0), (0.0, 0.0, 1.0), (0.0, 0.0, 0.0))


def rot_zyx(e):
    """Motion Euler triple (x, y, z): calls rotZ(z), rotY(y), rotX(x) = Rz*Ry*Rx."""
    return compose(compose(rot_z(e[2]), rot_y(e[1])), rot_x(e[0]))


def game_angle(rad):
    """Motion radians -> the 16-bit angle the game actually uses (int(v*65536/6.28318))."""
    i = int(rad * 65536.0 / 6.28318) & 0xFFFF
    return (i - 0x10000 if i & 0x8000 else i) * ANG


# ------------------------------------------------------------------ skeleton
def skeleton_offsets(char, elf_path=ELF_PATH):
    d = open(elf_path, "rb").read()
    off = lambda va: va - 0x3C6000 + 0x1C7000
    base = struct.unpack_from("<I", d, off(SKEL_PTR_TABLE_VA + 4 * char))[0]
    return [struct.unpack_from("<3f", d, off(base + 16 * i)) for i in range(23)]


def limb_lengths(t, li):
    up, lo, en, par, j, side = IK_LIMBS[li]
    k = 0 if li < 2 else 1
    return abs(t[lo][k]), abs(t[en][k])


# ------------------------------------------------------------------ the pose
def pose(t, s, exact_angles=False, info=None, retarget=None, wings=False):
    """t = 23 skeleton offsets (skeleton_offsets), s = motion_ref sample dict.
    Returns {bone: frame}. If `info` is a dict, per-limb IK diagnostics are stored in it.
    retarget: optional reference skeleton (skeleton_offsets(21)); reproduces the game's
    conditional joint-offset correction (0x2a004c, only active for some move types)."""
    A = (lambda v: tuple(game_angle(x) for x in v)) if exact_angles else (lambda v: tuple(v))
    W = {}
    root = s["root_pos"]
    # 0x29f300: M = T(player_pos) * Ry(player_yaw) [targets/poles built here] * T(0, root.y, 0)
    # root.x/z are moved into the player position by the motion code (inferred), so in
    # character space the base matrix is T(root).
    base = trans((0.0, 0.0, 0.0))                 # T(player_pos) * Ry(yaw), = identity here
    body = compose(trans((root[0], 0.0, root[2])), trans((0.0, root[1], 0.0)))
    # Track groups -> pose fields [code 0x29ed38]: rotA (tracks 3-5) -> pose+0x30,
    # rotB (6-8) -> pose+0x10, rotC (9-11) -> pose+0x20.
    # 0x29fb78: pelvis = body * R(pose+0x30 = rotA); chest = pelvis * T(t0) * R(pose+0x10 = rotB)
    W[2] = compose(body, rot_zyx(A(s["rotA"])))
    W[0] = compose(compose(W[2], trans(t[0])), rot_zyx(A(s["rotB"])))
    # 0x29be40 (motion-driven head mode): head = chest * T(t1) * R(pose+0x20 = rotC)
    W[1] = compose(compose(W[0], trans(t[1])), rot_zyx(A(s["rotC"])))
    # eyes: procedural look-at in game (0x29cd20); here head-aligned [inferred]
    for e in (15, 16):
        W[e] = compose(W[1], trans(t[e]))
    # Tengu wings (wings=True only for Tengu, char 17; other tables hold no wing data):
    # physics-driven in game; rest offsets from chest [inferred]
    if wings:
        for a, b, c in ((17, 18, 19), (20, 21, 22)):
            W[a] = compose(W[0], trans(t[a]))
            W[b] = compose(W[a], trans(t[b]))
            W[c] = compose(W[b], trans(t[c]))
    for li, (up, lo, en, par, j, side) in enumerate(IK_LIMBS):
        L1, L2 = limb_lengths(t, li)
        reach = L1 + L2
        pos = s["limb%d_pos" % li]
        # 0x29f798: target = base * pos (world point), hinge axis = base-rotated spherical dir
        target = vadd(xf(base, pos), (root[0], 0.0, root[2]))
        a1, a2 = A(s["limb%d_aux" % li])
        pole = xn(base, (math.cos(a1) * math.sin(a2), -math.sin(a1), math.cos(a1) * math.cos(a2)))
        # 0x29fb78: shoulder / hip joint = parent matrix * t[j]
        P0 = xf(W[par], t[j])
        if retarget is not None:
            # 0x2a004c: target.xz += (P0 - parent * ref[j]).xz
            q = vsub(P0, xf(W[par], retarget[j]))
            target = (target[0] + q[0], target[1], target[2] + q[2])
        # 0x2a2c10: two-bone IK
        d = vsub(target, P0)
        dsq = dot(d, d) + IK_EPS
        dist = math.sqrt(dsq)
        clamped = False
        if reach < dist:
            target = vadd(P0, vmul(d, reach / dist))
            ta = tb = 0.0
            clamped = True
        elif IK_EPS < dist:
            ca = (dsq + L1 * L1 - L2 * L2) / (2.0 * dist * L1)
            cb = (dsq + L2 * L2 - L1 * L1) / (2.0 * dist * L2)
            ta = math.atan2(math.sqrt(max(0.0, 1.0 - ca * ca)), ca)   # 0x37ff78 = acos
            tb = math.atan2(math.sqrt(max(0.0, 1.0 - cb * cb)), cb)
        else:
            ta = tb = math.pi / 2
        if side < 0:
            ta, tb = -ta, -tb
        Z = norm(d)
        Y = norm(vsub(pole, vmul(Z, dot(pole, Z))))
        X = cross(Y, Z)
        upper = compose((X, Y, Z, P0), rot_y(ta))
        lower = compose(compose(upper, trans((0.0, 0.0, L1))), rot_y(math.pi - ta - tb))
        # 0x2a2fbc: end = T(target) * Ry(player_yaw) * R(limb rot)   (character-space absolute)
        endf = compose(compose(trans(target), base[:3] + ((0.0, 0.0, 0.0),)),
                       rot_zyx(A(s["limb%d_rot" % li])))
        W[up], W[lo], W[en] = upper, lower, endf
        if info is not None:
            wrist = xf(lower, (0.0, 0.0, -L2))
            info[li] = dict(P0=P0, target=s_target(s, li), used_target=target, clamped=clamped,
                            dist=math.sqrt(dot(d, d)), reach=reach, wrist=wrist,
                            L1=L1, L2=L2, elbow=lower[3])
    return W


def s_target(s, li):
    r, p = s["root_pos"], s["limb%d_pos" % li]
    return (r[0] + p[0], p[1], r[2] + p[2])


# ------------------------------------------------------------------ check
CHECK_FILES = [("kasumi", 5), ("ayane", 13), ("hika", 7), ("bass", 9), ("tina", 1), ("janlee", 2),
               ("tengu", 17)]


def rot_angle(F, G):
    # angle of F^T G
    tr = sum(dot(F[i], G[i]) for i in range(3))
    return math.degrees(math.acos(max(-1.0, min(1.0, (tr - 1) / 2))))


REF_CHAR = 21   # ptr[21] == ptr[22] == 0x54BB60: reference skeleton (15 valid entries)


def check_one(d, tab, t, offs):
    n = 0; out = [0] * 4; out2 = [0] * 4; err = [0.0] * 4; err_in = [0.0] * 4; n_in = [0] * 4
    errmax = [0.0] * 4; over = [0.0] * 4; blen = 0.0
    for off in offs:
        m = motion_ref.Motion(d, off)
        for f in range(m.frames):
            info = {}
            W = pose(t, m.sample(f), info=info)
            n += 1
            for li in range(4):
                q = info[li]
                o = q["dist"] - q["reach"]
                if q["clamped"]:
                    out[li] += 1
                    over[li] = max(over[li], o)
                    if o > 0.02:
                        out2[li] += 1
                e = vlen(vsub(q["wrist"], q["target"]))
                err[li] += e
                errmax[li] = max(errmax[li], e)
                if not q["clamped"]:
                    err_in[li] += e
                    n_in[li] += 1
                up, lo, en, par, j, side = IK_LIMBS[li]
                blen = max(blen, abs(vlen(vsub(W[lo][3], W[up][3])) - q["L1"]),
                           abs(vlen(vsub(q["wrist"], W[lo][3])) - q["L2"]),
                           vlen(vsub(W[up][3], xf(W[par], t[j]))))
            blen = max(blen, abs(vlen(vsub(W[0][3], W[2][3])) - vlen(t[0])),
                       abs(vlen(vsub(W[1][3], W[0][3])) - vlen(t[1])))
    return n, out, out2, over, err, err_in, n_in, errmax, blen


def check(files):
    print("IK limb: 0=R arm 1=L arm 2=R leg 3=L leg.  out = target farther than L1+L2 from the "
          "shoulder/hip (game clamps: straight limb); out>2cm = overshoot above 2 cm.")
    print("|w-T| = distance between the IK chain's wrist/ankle and the decoded target "
          "(all frames / in-reach frames only).")
    ref = skeleton_offsets(REF_CHAR)[:15] + [(0.0, 0.0, 0.0)] * 8
    for name, ch in files:
        path = os.path.join(BIN_DIR, name + ".mot")
        d = open(path, "rb").read()
        tab = motion_ref.motion_table(d, path)
        offs = sorted(set(o for _, o in tab if o + 176 <= len(d)))
        for label, t in (("own skeleton %d" % ch, skeleton_offsets(ch)), ("ref skeleton 0x54bb60", ref)):
            n, out, out2, over, err, err_in, n_in, errmax, blen = check_one(d, tab, t, offs)
            print("%-7s %-22s %3d motions %6d frames, max bone-length error %.1e" % (
                name, label, len(offs), n, blen))
            for li in range(4):
                print("   limb %d: out %6.2f%%  out>2cm %6.2f%%  max overshoot %.3f   |w-T| mean %.4f "
                      "(in-reach %.4f) max %.4f" % (
                          li, 100.0 * out[li] / n, 100.0 * out2[li] / n, over[li], err[li] / n,
                          err_in[li] / max(1, n_in[li]), errmax[li]))
        t = skeleton_offsets(ch)
        m0 = motion_ref.Motion(d, dict(tab)[0])
        Wa = pose(t, m0.sample(0))
        Wb = pose(t, m0.sample(m0.frames - 1))
        lp = max(vlen(vsub(Wa[b][3], Wb[b][3])) for b in range(15))
        la = max(rot_angle(Wa[b], Wb[b]) for b in range(15))
        print("   stance loop (slot 0, frame 0 vs %d, own skeleton): max bone origin diff %.4f, "
              "max bone rotation diff %.2f deg" % (m0.frames - 1, lp, la))
    return 0


def main(argv):
    if len(argv) >= 2 and argv[1] == "--check":
        files = CHECK_FILES
        if len(argv) > 2:
            files = [(a.split(":")[0], int(a.split(":")[1])) for a in argv[2:]]
        return check(files)
    if len(argv) < 4:
        print(__doc__)
        return 1
    path, slot, frame = argv[1], int(argv[2], 0), int(argv[3])
    stem = os.path.basename(path).split(".")[0]
    ch = dict(CHECK_FILES).get(stem, 5)
    d = open(path, "rb").read()
    m = motion_ref.Motion(d, dict(motion_ref.motion_table(d, path))[slot])
    W = pose(skeleton_offsets(ch), m.sample(frame), wings=(ch == 17))
    for b in sorted(W):
        X, Y, Z, O = W[b]
        print("%2d O=(%7.4f %7.4f %7.4f) X=(%6.3f %6.3f %6.3f) Y=(%6.3f %6.3f %6.3f) Z=(%6.3f %6.3f %6.3f)" % (
            (b,) + O + X + Y + Z))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
