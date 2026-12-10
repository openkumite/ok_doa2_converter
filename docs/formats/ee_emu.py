"""Minimal R5900 (EE) user-mode interpreter used by stage_objects_ref.py to run DOA2 stage code offline.
Integer core + COP1 (single) + COP2 macro mode (VU0) + the MMI ops the game uses.
Pure Python. Unknown opcodes raise EmuError."""
import os
import struct

ELF = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '..', 'work', 'raw', 'SLPS_250.26')
M64 = (1 << 64) - 1
M128 = (1 << 128) - 1
GP = 0x0067f570
FLT_MAX = 3.4028234663852886e38

_pf = struct.Struct('<f')
_pI = struct.Struct('<I')


def b2f(b):
    return _pf.unpack(_pI.pack(b & 0xffffffff))[0]


def f2b(f):
    if f != f:
        f = FLT_MAX
    if f > FLT_MAX:
        f = FLT_MAX
    elif f < -FLT_MAX:
        f = -FLT_MAX
    return _pI.unpack(_pf.pack(f))[0]


def fr(f):  # round to f32 (with PS2-like clamping)
    if f != f:
        return FLT_MAX
    if f > FLT_MAX:
        return FLT_MAX
    if f < -FLT_MAX:
        return -FLT_MAX
    return _pf.unpack(_pf.pack(f))[0]


def sx32(v):
    v &= 0xffffffff
    return (v - (1 << 32) if v & 0x80000000 else v) & M64


def s32(v):
    v &= 0xffffffff
    return v - (1 << 32) if v & 0x80000000 else v


def s64(v):
    v &= M64
    return v - (1 << 64) if v >> 63 else v


def s16(v):
    v &= 0xffff
    return v - 0x10000 if v & 0x8000 else v


class EmuError(Exception):
    pass


class Stop(Exception):
    pass


class Mem:
    def __init__(self):
        self.ram = bytearray(32 << 20)
        self.spr = bytearray(16 << 10)
        self.hw = {}
        D = open(ELF, 'rb').read()
        phoff = struct.unpack_from('<I', D, 0x1c)[0]
        n = struct.unpack_from('<H', D, 0x2c)[0]
        for i in range(n):
            t, off, va, pa, fsz, msz, fl, al = struct.unpack_from('<8I', D, phoff + 32 * i)
            if t == 1 and fsz:
                self.ram[va:va + fsz] = D[off:off + fsz]
        self.watch = None  # optional callback(addr, size) on writes
        self.rwatch = None

    def _loc(self, a):
        a &= 0xffffffff
        if 0x70000000 <= a < 0x70004000:
            return self.spr, a - 0x70000000
        if 0x10000000 <= a < 0x14000000 or a >= 0xb0000000 and a < 0xc0000000:
            return None, a
        p = a & 0x1fffffff
        if p < (32 << 20):
            return self.ram, p
        return None, a

    def rd(self, a, n):
        if self.rwatch:
            self.rwatch(a & 0xffffffff, n)
        buf, o = self._loc(a)
        if buf is None:
            return self.hw.get((a & 0xffffffff, n), 0)
        if n == 4:
            return _pI.unpack_from(buf, o)[0]
        return int.from_bytes(buf[o:o + n], 'little')

    def wr(self, a, n, v):
        buf, o = self._loc(a)
        if buf is None:
            return
        if self.watch:
            self.watch(a & 0xffffffff, n, buf, o)
        buf[o:o + n] = (v & ((1 << (8 * n)) - 1)).to_bytes(n, 'little')

    def r32(self, a):
        return self.rd(a, 4)

    def rf(self, a):
        return b2f(self.rd(a, 4))

    def wf(self, a, f):
        self.wr(a, 4, f2b(f))

    def cstr(self, a):
        s = bytearray()
        while True:
            c = self.rd(a, 1)
            if not c:
                return s.decode('latin1')
            s.append(c)
            a += 1


BC = 'xyzw'


class CPU:
    def __init__(self, mem):
        self.m = mem
        self.r = [0] * 32
        self.hi = self.lo = self.hi1 = self.lo1 = 0
        self.sa = 0
        self.f = [0] * 32      # raw bits
        self.facc = 0.0
        self.fcc = False
        self.vf = [[0.0, 0.0, 0.0, 0.0] for _ in range(32)]
        self.vf[0] = [0.0, 0.0, 0.0, 1.0]
        self.vi = [0] * 32
        self.acc = [0.0] * 4
        self.Q = 0.0
        self.I = 0.0
        self.pc = 0
        self.cache = {}
        self.hooks = {}        # addr -> fn(cpu) ; must set pc (usually to ra)
        self.count = 0
        self.cop0count = 0
        self.r[28] = GP

    # ---------------- helpers
    def gr(self, i):
        return self.r[i] & M64

    def sr(self, i, v):
        if i:
            self.r[i] = (self.r[i] & ~M64 & M128) | (v & M64)

    def sr128(self, i, v):
        if i:
            self.r[i] = v & M128

    def ff(self, i):
        return b2f(self.f[i])

    def sf(self, i, x):
        self.f[i] = f2b(x)

    def call(self, addr, args=(), fargs=(), budget=50_000_000, sp=None):
        """call a function; returns v0"""
        for i, a in enumerate(args):
            self.sr(4 + i, a & M64 if a >= 0 else a & M64)
        for i, a in enumerate(fargs):
            self.sf(12 + i, a)
        if sp is not None:
            self.r[29] = sp
        RET = 0x00000ff0
        self.r[31] = RET
        self.pc = addr
        self.run(RET, budget)
        return self.gr(2)

    def run(self, stop_pc, budget):
        cache = self.cache
        hooks = self.hooks
        n = 0
        while True:
            pc = self.pc
            if pc == stop_pc:
                self.count += n
                return
            h = hooks.get(pc)
            if h is not None:
                h(self)
                continue
            fn = cache.get(pc)
            if fn is None:
                fn = self.decode(pc)
                cache[pc] = fn
            t = fn()
            n += 1
            if t is None:
                self.pc = pc + 4
            else:
                tgt, ex = t
                if ex:
                    d = cache.get(pc + 4)
                    if d is None:
                        d = self.decode(pc + 4)
                        cache[pc + 4] = d
                    if d() is not None:
                        raise EmuError('branch in delay slot at %x' % (pc + 4))
                    n += 1
                self.pc = tgt
            if n > budget:
                self.count += n
                raise Stop('budget exceeded at %x' % self.pc)

    # ---------------- decoder
    def decode(self, pc):
        w = self.m.r32(pc)
        op = w >> 26
        rs = (w >> 21) & 31
        rt = (w >> 16) & 31
        rd = (w >> 11) & 31
        sa = (w >> 6) & 31
        fn = w & 63
        imm = w & 0xffff
        si = s16(imm)
        c = self
        R = self.r
        m = self.m
        if w == 0:
            return lambda: None
        if op == 0:
            return self.dec_special(pc, w, rs, rt, rd, sa, fn)
        if op == 1:
            tgt = (pc + 4 + 4 * si) & 0xffffffff
            nt = (pc + 8, False)
            ntd = (pc + 8, True)
            if rt in (0, 2, 0x10, 0x12):  # bltz family
                lk = rt & 2
                link = rt & 0x10

                def f():
                    if link:
                        c.sr(31, pc + 8)
                    if s64(R[rs]) < 0:
                        return (tgt, True)
                    return nt if lk else ntd
                return f
            if rt in (1, 3, 0x11, 0x13):
                lk = rt & 2
                link = rt & 0x10

                def f():
                    if link:
                        c.sr(31, pc + 8)
                    if s64(R[rs]) >= 0:
                        return (tgt, True)
                    return nt if lk else ntd
                return f
            raise EmuError('regimm %x at %x' % (w, pc))
        if op == 2 or op == 3:
            tgt = ((pc + 4) & 0xf0000000) | ((w & 0x3ffffff) << 2)
            if op == 3:
                def f():
                    c.sr(31, pc + 8)
                    return (tgt, True)
            else:
                def f():
                    return (tgt, True)
            return f
        if op in (4, 5, 6, 7, 0x14, 0x15, 0x16, 0x17):
            tgt = (pc + 4 + 4 * si) & 0xffffffff
            lk = op >= 0x14
            nt = (pc + 8, False) if lk else (pc + 8, True)
            k = op & 3
            if k == 0:
                def f():
                    return (tgt, True) if (R[rs] & M64) == (R[rt] & M64) else nt
            elif k == 1:
                def f():
                    return (tgt, True) if (R[rs] & M64) != (R[rt] & M64) else nt
            elif k == 2:
                def f():
                    return (tgt, True) if s64(R[rs]) <= 0 else nt
            else:
                def f():
                    return (tgt, True) if s64(R[rs]) > 0 else nt
            return f
        if op == 8 or op == 9:
            def f():
                c.sr(rt, sx32(R[rs] + si))
            return f
        if op == 0x18 or op == 0x19:
            def f():
                c.sr(rt, R[rs] + si)
            return f
        if op == 0xa:
            def f():
                c.sr(rt, 1 if s64(R[rs]) < si else 0)
            return f
        if op == 0xb:
            sv = si & M64

            def f():
                c.sr(rt, 1 if (R[rs] & M64) < sv else 0)
            return f
        if op == 0xc:
            def f():
                c.sr(rt, R[rs] & imm)
            return f
        if op == 0xd:
            def f():
                c.sr(rt, (R[rs] & M64) | imm)
            return f
        if op == 0xe:
            def f():
                c.sr(rt, (R[rs] & M64) ^ imm)
            return f
        if op == 0xf:
            v = sx32(imm << 16)

            def f():
                c.sr(rt, v)
            return f
        # loads/stores
        if op in (0x20, 0x21, 0x23, 0x24, 0x25, 0x27, 0x37):
            n = {0x20: 1, 0x21: 2, 0x23: 4, 0x24: 1, 0x25: 2, 0x27: 4, 0x37: 8}[op]
            sign = op in (0x20, 0x21, 0x23)
            bits = 8 * n

            def f():
                v = m.rd((R[rs] + si) & 0xffffffff, n)
                if sign and v >> (bits - 1):
                    v -= 1 << bits
                c.sr(rt, v)
            return f
        if op in (0x28, 0x29, 0x2b, 0x3f):
            n = {0x28: 1, 0x29: 2, 0x2b: 4, 0x3f: 8}[op]

            def f():
                m.wr((R[rs] + si) & 0xffffffff, n, R[rt])
            return f
        if op == 0x1e:  # lq
            def f():
                a = (R[rs] + si) & 0xfffffff0
                c.sr128(rt, m.rd(a, 8) | (m.rd(a + 8, 8) << 64))
            return f
        if op == 0x1f:  # sq
            def f():
                a = (R[rs] + si) & 0xfffffff0
                v = R[rt]
                m.wr(a, 8, v)
                m.wr(a + 8, 8, v >> 64)
            return f
        if op in (0x22, 0x26, 0x1a, 0x1b, 0x2a, 0x2e, 0x2c, 0x2d):
            return self.dec_unaligned(op, rs, rt, si)
        if op == 0x31:  # lwc1
            def f():
                c.f[rt] = m.rd((R[rs] + si) & 0xffffffff, 4)
            return f
        if op == 0x39:
            def f():
                m.wr((R[rs] + si) & 0xffffffff, 4, c.f[rt])
            return f
        if op == 0x36:  # lqc2
            def f():
                a = (R[rs] + si) & 0xfffffff0
                if rt:
                    c.vf[rt] = [m.rf(a), m.rf(a + 4), m.rf(a + 8), m.rf(a + 12)]
            return f
        if op == 0x3e:
            def f():
                a = (R[rs] + si) & 0xfffffff0
                v = c.vf[rt]
                for i in range(4):
                    m.wf(a + 4 * i, v[i])
            return f
        if op == 0x2f:  # cache
            return lambda: None
        if op == 0x33:  # pref
            return lambda: None
        if op == 0x10:
            return self.dec_cop0(w, rs, rt, rd)
        if op == 0x11:
            return self.dec_cop1(pc, w, rs, rt, rd, sa, fn, si)
        if op == 0x12:
            return self.dec_cop2(pc, w, rs, rt, rd, si)
        if op == 0x1c:
            return self.dec_mmi(w, rs, rt, rd, sa, fn)
        raise EmuError('op %02x w=%08x at %x' % (op, w, pc))

    def dec_unaligned(self, op, rs, rt, si):
        c = self
        R = self.r
        m = self.m
        if op in (0x22, 0x26):  # lwl lwr
            def f():
                a = (R[rs] + si) & 0xffffffff
                al = a & ~3
                sh = a & 3
                memw = m.rd(al, 4)
                old = R[rt] & 0xffffffff
                if op == 0x22:
                    mask = (0x00ffffff, 0x0000ffff, 0x000000ff, 0)[sh]
                    v = (old & mask) | ((memw << (24 - 8 * sh)) & 0xffffffff)
                else:
                    mask = (0, 0xff000000, 0xffff0000, 0xffffff00)[sh]
                    v = (old & mask) | (memw >> (8 * sh))
                c.sr(rt, sx32(v))
            return f
        if op in (0x1a, 0x1b):  # ldl ldr
            def f():
                a = (R[rs] + si) & 0xffffffff
                al = a & ~7
                sh = a & 7
                memw = m.rd(al, 8)
                old = R[rt] & M64
                if op == 0x1a:
                    keep = (1 << (8 * (7 - sh))) - 1
                    v = (old & keep) | ((memw << (8 * (7 - sh))) & M64)
                else:
                    keep = (M64 << (8 * (8 - sh))) & M64 if sh else 0
                    v = (old & keep) | (memw >> (8 * sh))
                c.sr(rt, v)
            return f
        if op in (0x2a, 0x2e):  # swl swr
            def f():
                a = (R[rs] + si) & 0xffffffff
                al = a & ~3
                sh = a & 3
                memw = m.rd(al, 4)
                v = R[rt] & 0xffffffff
                if op == 0x2a:
                    mask = (0xffffff00, 0xffff0000, 0xff000000, 0)[sh]
                    nv = (memw & mask) | (v >> (24 - 8 * sh))
                else:
                    mask = (0, 0xff, 0xffff, 0xffffff)[sh]
                    nv = (memw & mask) | ((v << (8 * sh)) & 0xffffffff)
                m.wr(al, 4, nv)
            return f
        if op in (0x2c, 0x2d):  # sdl sdr
            def f():
                a = (R[rs] + si) & 0xffffffff
                al = a & ~7
                sh = a & 7
                memw = m.rd(al, 8)
                v = R[rt] & M64
                if op == 0x2c:
                    keep = (M64 << (8 * (sh + 1))) & M64 if sh < 7 else 0
                    nv = (memw & keep) | (v >> (8 * (7 - sh)))
                else:
                    keep = (1 << (8 * sh)) - 1
                    nv = (memw & keep) | ((v << (8 * sh)) & M64)
                m.wr(al, 8, nv)
            return f

    def dec_special(self, pc, w, rs, rt, rd, sa, fn):
        c = self
        R = self.r
        if fn == 0:
            return lambda: c.sr(rd, sx32((R[rt] & 0xffffffff) << sa))
        if fn == 2:
            return lambda: c.sr(rd, sx32((R[rt] & 0xffffffff) >> sa))
        if fn == 3:
            return lambda: c.sr(rd, sx32(s32(R[rt]) >> sa))
        if fn == 4:
            return lambda: c.sr(rd, sx32((R[rt] & 0xffffffff) << (R[rs] & 31)))
        if fn == 6:
            return lambda: c.sr(rd, sx32((R[rt] & 0xffffffff) >> (R[rs] & 31)))
        if fn == 7:
            return lambda: c.sr(rd, sx32(s32(R[rt]) >> (R[rs] & 31)))
        if fn == 8:
            def f():
                return (R[rs] & 0xffffffff, True)
            return f
        if fn == 9:
            def f():
                t = R[rs] & 0xffffffff
                c.sr(rd, pc + 8)
                return (t, True)
            return f
        if fn == 0xa:
            def f():
                if (R[rt] & M64) == 0:
                    c.sr(rd, R[rs])
            return f
        if fn == 0xb:
            def f():
                if (R[rt] & M64) != 0:
                    c.sr(rd, R[rs])
            return f
        if fn in (0xc, 0xd, 0xf):  # syscall, break, sync
            return lambda: None
        if fn == 0x10:
            return lambda: c.sr(rd, c.hi)
        if fn == 0x11:
            def f():
                c.hi = R[rs] & M64
            return f
        if fn == 0x12:
            return lambda: c.sr(rd, c.lo)
        if fn == 0x13:
            def f():
                c.lo = R[rs] & M64
            return f
        if fn == 0x28:  # mfsa
            return lambda: c.sr(rd, c.sa)
        if fn == 0x29:
            def f():
                c.sa = R[rs] & 0xff
            return f
        if fn in (0x14, 0x16, 0x17):
            if fn == 0x14:
                return lambda: c.sr(rd, ((R[rt] & M64) << (R[rs] & 63)) & M64)
            if fn == 0x16:
                return lambda: c.sr(rd, (R[rt] & M64) >> (R[rs] & 63))
            return lambda: c.sr(rd, (s64(R[rt]) >> (R[rs] & 63)) & M64)
        if fn == 0x18 or fn == 0x19:
            signed = fn == 0x18

            def f():
                if signed:
                    p = s32(R[rs]) * s32(R[rt])
                else:
                    p = (R[rs] & 0xffffffff) * (R[rt] & 0xffffffff)
                c.lo = sx32(p)
                c.hi = sx32(p >> 32)
                c.sr(rd, c.lo)
            return f
        if fn == 0x1a or fn == 0x1b:
            signed = fn == 0x1a

            def f():
                if signed:
                    a, b = s32(R[rs]), s32(R[rt])
                else:
                    a, b = R[rs] & 0xffffffff, R[rt] & 0xffffffff
                if b == 0:
                    c.lo = sx32(-1 if a >= 0 else 1)
                    c.hi = sx32(a)
                    return
                q = abs(a) // abs(b)
                if (a < 0) != (b < 0):
                    q = -q
                r = a - q * b
                c.lo = sx32(q)
                c.hi = sx32(r)
            return f
        if fn in (0x20, 0x21):
            return lambda: c.sr(rd, sx32(R[rs] + R[rt]))
        if fn in (0x22, 0x23):
            return lambda: c.sr(rd, sx32(R[rs] - R[rt]))
        if fn == 0x24:
            return lambda: c.sr(rd, R[rs] & R[rt])
        if fn == 0x25:
            return lambda: c.sr(rd, (R[rs] | R[rt]) & M64)
        if fn == 0x26:
            return lambda: c.sr(rd, (R[rs] ^ R[rt]) & M64)
        if fn == 0x27:
            return lambda: c.sr(rd, ~(R[rs] | R[rt]) & M64)
        if fn == 0x2a:
            return lambda: c.sr(rd, 1 if s64(R[rs]) < s64(R[rt]) else 0)
        if fn == 0x2b:
            return lambda: c.sr(rd, 1 if (R[rs] & M64) < (R[rt] & M64) else 0)
        if fn in (0x2c, 0x2d):
            return lambda: c.sr(rd, R[rs] + R[rt])
        if fn in (0x2e, 0x2f):
            return lambda: c.sr(rd, R[rs] - R[rt])
        if fn == 0x38:
            return lambda: c.sr(rd, (R[rt] << sa) & M64)
        if fn == 0x3a:
            return lambda: c.sr(rd, (R[rt] & M64) >> sa)
        if fn == 0x3b:
            return lambda: c.sr(rd, (s64(R[rt]) >> sa) & M64)
        if fn == 0x3c:
            return lambda: c.sr(rd, (R[rt] << (sa + 32)) & M64)
        if fn == 0x3e:
            return lambda: c.sr(rd, (R[rt] & M64) >> (sa + 32))
        if fn == 0x3f:
            return lambda: c.sr(rd, (s64(R[rt]) >> (sa + 32)) & M64)
        raise EmuError('special fn %02x w=%08x at %x' % (fn, w, pc))

    def dec_cop0(self, w, rs, rt, rd):
        c = self
        if rs == 0:  # mfc0
            def f():
                c.cop0count += 1000
                c.sr(rt, sx32(c.cop0count) if rd == 9 else 0)
            return f
        return lambda: None

    def dec_cop1(self, pc, w, rs, rt, rd, sa, fn, si):
        c = self
        R = self.r
        F = self.f
        if rs == 0:
            return lambda: c.sr(rt, sx32(F[rd]))
        if rs == 4:
            def f():
                F[rd] = R[rt] & 0xffffffff
            return f
        if rs == 2:  # cfc1
            return lambda: c.sr(rt, (1 << 23) if c.fcc else 0)
        if rs == 6:
            return lambda: None
        if rs == 8:
            tgt = (pc + 4 + 4 * si) & 0xffffffff
            want = bool(rt & 1)
            lk = bool(rt & 2)
            nt = (pc + 8, not lk)

            def f():
                return (tgt, True) if c.fcc == want else nt
            return f
        if rs == 0x14:  # cvt.s.w
            def f():
                c.sf(sa, float(s32(F[rd])))
            return f
        if rs != 0x10:
            raise EmuError('cop1 %08x at %x' % (w, pc))
        fs, ft, fd = rd, rt, sa
        g = self.ff
        st = self.sf
        if fn == 0:
            return lambda: st(fd, g(fs) + g(ft))
        if fn == 1:
            return lambda: st(fd, g(fs) - g(ft))
        if fn == 2:
            return lambda: st(fd, g(fs) * g(ft))
        if fn == 3:
            def f():
                b = g(ft)
                a = g(fs)
                if b == 0:
                    st(fd, FLT_MAX if (a >= 0) == (str(b)[0] != '-') else -FLT_MAX)
                else:
                    st(fd, a / b)
            return f
        if fn == 4:
            return lambda: st(fd, abs(g(ft)) ** 0.5)
        if fn == 5:
            return lambda: st(fd, abs(g(fs)))
        if fn == 6:
            def f():
                F[fd] = F[fs]
            return f
        if fn == 7:
            def f():
                F[fd] = F[fs] ^ 0x80000000
            return f
        if fn == 0x16:  # rsqrt.s fd = fs / sqrt(ft)
            def f():
                b = abs(g(ft)) ** 0.5
                st(fd, g(fs) / b if b else FLT_MAX)
            return f
        if fn == 0x18:  # adda
            def f():
                c.facc = fr(g(fs) + g(ft))
            return f
        if fn == 0x19:
            def f():
                c.facc = fr(g(fs) - g(ft))
            return f
        if fn == 0x1a:
            def f():
                c.facc = fr(g(fs) * g(ft))
            return f
        if fn == 0x1c:
            return lambda: st(fd, c.facc + g(fs) * g(ft))
        if fn == 0x1d:
            return lambda: st(fd, c.facc - g(fs) * g(ft))
        if fn == 0x1e:  # madda
            def f():
                c.facc = fr(c.facc + g(fs) * g(ft))
            return f
        if fn == 0x1f:
            def f():
                c.facc = fr(c.facc - g(fs) * g(ft))
            return f
        if fn == 0x24:  # cvt.w.s (truncate)
            def f():
                x = g(fs)
                if x >= 2147483647:
                    v = 0x7fffffff
                elif x <= -2147483648:
                    v = 0x80000000
                else:
                    v = int(x) & 0xffffffff
                F[fd] = v
            return f
        if fn == 0x28:
            return lambda: st(fd, max(g(fs), g(ft)))
        if fn == 0x29:
            return lambda: st(fd, min(g(fs), g(ft)))
        if fn == 0x30:
            def f():
                c.fcc = False
            return f
        if fn == 0x32:
            def f():
                c.fcc = g(fs) == g(ft)
            return f
        if fn == 0x34:
            def f():
                c.fcc = g(fs) < g(ft)
            return f
        if fn == 0x36:
            def f():
                c.fcc = g(fs) <= g(ft)
            return f
        raise EmuError('cop1.s fn %02x w=%08x at %x' % (fn, w, pc))

    # ---------------- COP2 (VU0 macro)
    def dec_cop2(self, pc, w, rs, rt, rd, si):
        c = self
        R = self.r
        if rs == 1:  # qmfc2
            def f():
                v = c.vf[rd]
                c.sr128(rt, f2b(v[0]) | (f2b(v[1]) << 32) | (f2b(v[2]) << 64) | (f2b(v[3]) << 96))
            return f
        if rs == 5:  # qmtc2
            def f():
                if rd:
                    x = R[rt]
                    c.vf[rd] = [b2f(x), b2f(x >> 32), b2f(x >> 64), b2f(x >> 96)]
            return f
        if rs == 2:  # cfc2
            def f():
                if rd < 16:
                    c.sr(rt, c.vi[rd] & 0xffff)
                elif rd == 21:
                    c.sr(rt, sx32(f2b(c.I)))
                elif rd == 22:
                    c.sr(rt, sx32(f2b(c.Q)))
                else:
                    c.sr(rt, c.vi[rd] & 0xffffffff)
            return f
        if rs == 6:  # ctc2
            def f():
                if rd == 21:
                    c.I = b2f(R[rt])
                elif rd == 22:
                    c.Q = b2f(R[rt])
                elif 0 < rd < 16:
                    c.vi[rd] = R[rt] & 0xffff
                elif rd >= 16:
                    c.vi[rd] = R[rt] & 0xffffffff
            return f
        if rs == 8:  # bc2x
            tgt = (pc + 4 + 4 * si) & 0xffffffff
            want = bool(rt & 1)
            lk = bool(rt & 2)
            nt = (pc + 8, not lk)

            def f():
                return (tgt, True) if (False == want) else nt
            return f
        if not (w >> 25) & 1:
            raise EmuError('cop2 %08x at %x' % (w, pc))
        return self.dec_vu(pc, w)

    def dec_vu(self, pc, w):
        c = self
        dest = [i for i in range(4) if (w >> (24 - i)) & 1]
        ft = (w >> 16) & 31
        fs = (w >> 11) & 31
        fd = (w >> 6) & 31
        fn = w & 63
        V = self.vf

        def wr(d, vals):
            if d == 0:
                return
            v = V[d]
            for i in dest:
                v[i] = fr(vals[i])

        if fn < 0x3c:
            if fn < 0x1c:  # bc ops
                grp = fn >> 2
                bc = fn & 3

                def f():
                    a = V[fs]
                    b = V[ft][bc]
                    if grp == 0:
                        r = [a[i] + b for i in range(4)]
                    elif grp == 1:
                        r = [a[i] - b for i in range(4)]
                    elif grp == 2:
                        r = [c.acc[i] + a[i] * b for i in range(4)]
                    elif grp == 3:
                        r = [c.acc[i] - a[i] * b for i in range(4)]
                    elif grp == 4:
                        r = [max(a[i], b) for i in range(4)]
                    elif grp == 5:
                        r = [min(a[i], b) for i in range(4)]
                    else:
                        r = [a[i] * b for i in range(4)]
                    wr(fd, r)
                return f
            name = fn
            if name in (0x1c, 0x1d, 0x1e, 0x1f, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27):
                # q / i variants: mulq maxi muli minii addq maddq addi maddi subq msubq subi msubi
                def f():
                    a = V[fs]
                    q = c.Q
                    I = c.I
                    if name == 0x1c:
                        r = [x * q for x in a]
                    elif name == 0x1d:
                        r = [max(x, I) for x in a]
                    elif name == 0x1e:
                        r = [x * I for x in a]
                    elif name == 0x1f:
                        r = [min(x, I) for x in a]
                    elif name == 0x20:
                        r = [x + q for x in a]
                    elif name == 0x21:
                        r = [c.acc[i] + a[i] * q for i in range(4)]
                    elif name == 0x22:
                        r = [x + I for x in a]
                    elif name == 0x23:
                        r = [c.acc[i] + a[i] * I for i in range(4)]
                    elif name == 0x24:
                        r = [x - q for x in a]
                    elif name == 0x25:
                        r = [c.acc[i] - a[i] * q for i in range(4)]
                    elif name == 0x26:
                        r = [x - I for x in a]
                    else:
                        r = [c.acc[i] - a[i] * I for i in range(4)]
                    wr(fd, r)
                return f
            if name in (0x28, 0x29, 0x2a, 0x2b, 0x2c, 0x2d, 0x2f):
                def f():
                    a = V[fs]
                    b = V[ft]
                    if name == 0x28:
                        r = [a[i] + b[i] for i in range(4)]
                    elif name == 0x29:
                        r = [c.acc[i] + a[i] * b[i] for i in range(4)]
                    elif name == 0x2a:
                        r = [a[i] * b[i] for i in range(4)]
                    elif name == 0x2b:
                        r = [max(a[i], b[i]) for i in range(4)]
                    elif name == 0x2c:
                        r = [a[i] - b[i] for i in range(4)]
                    elif name == 0x2d:
                        r = [c.acc[i] - a[i] * b[i] for i in range(4)]
                    else:
                        r = [min(a[i], b[i]) for i in range(4)]
                    wr(fd, r)
                return f
            if name == 0x2e:  # opmsub fd = acc - fs.yzx*ft.zxy  (xyz)
                def f():
                    a = V[fs]
                    b = V[ft]
                    r = [c.acc[0] - a[1] * b[2], c.acc[1] - a[2] * b[0], c.acc[2] - a[0] * b[1], 0.0]
                    if fd:
                        for i in range(3):
                            V[fd][i] = fr(r[i])
                return f
            vi = self.vi
            it, is_, id_ = ft & 15, fs & 15, fd & 15
            imm5 = fd if fd < 16 else fd - 32
            if name == 0x30:
                def f():
                    if id_:
                        vi[id_] = (vi[is_] + vi[it]) & 0xffff
                return f
            if name == 0x31:
                def f():
                    if id_:
                        vi[id_] = (vi[is_] - vi[it]) & 0xffff
                return f
            if name == 0x32:
                def f():
                    if it:
                        vi[it] = (vi[is_] + imm5) & 0xffff
                return f
            if name == 0x34:
                def f():
                    if id_:
                        vi[id_] = vi[is_] & vi[it]
                return f
            if name == 0x35:
                def f():
                    if id_:
                        vi[id_] = vi[is_] | vi[it]
                return f
            if name in (0x38, 0x39):
                raise EmuError('vcallms at %x' % pc)
            raise EmuError('vu fn %02x at %x' % (fn, pc))
        op = ((w >> 6) & 31) << 2 | (w & 3)
        if op < 0x10 or 0x18 <= op < 0x1c:  # acc bc
            if op < 0x10:
                grp = op >> 2
            else:
                grp = 4
            bc = op & 3

            def f():
                a = V[fs]
                b = V[ft][bc]
                acc = c.acc
                for i in dest:
                    if grp == 0:
                        acc[i] = fr(a[i] + b)
                    elif grp == 1:
                        acc[i] = fr(a[i] - b)
                    elif grp == 2:
                        acc[i] = fr(acc[i] + a[i] * b)
                    elif grp == 3:
                        acc[i] = fr(acc[i] - a[i] * b)
                    else:
                        acc[i] = fr(a[i] * b)
            return f
        if op in (0x10, 0x11, 0x12, 0x13):  # itof0/4/12/15
            sh = (0, 4, 12, 15)[op - 0x10]

            def f():
                a = V[fs]
                r = [s32(f2b(x)) / (1 << sh) for x in a]
                if ft:
                    for i in dest:
                        V[ft][i] = fr(r[i])
            return f
        if op in (0x14, 0x15, 0x16, 0x17):
            sh = (0, 4, 12, 15)[op - 0x14]

            def f():
                a = V[fs]
                if ft:
                    for i in dest:
                        x = a[i] * (1 << sh)
                        x = max(min(x, 2147483647), -2147483648)
                        V[ft][i] = b2f(int(x) & 0xffffffff)
            return f
        if op in (0x1c, 0x1e, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x2c, 0x2d):
            def f():
                a = V[fs]
                b = V[ft]
                acc = c.acc
                q = c.Q
                I = c.I
                for i in dest:
                    if op == 0x1c:
                        acc[i] = fr(a[i] * q)
                    elif op == 0x1e:
                        acc[i] = fr(a[i] * I)
                    elif op == 0x20:
                        acc[i] = fr(a[i] + q)
                    elif op == 0x21:
                        acc[i] = fr(acc[i] + a[i] * q)
                    elif op == 0x22:
                        acc[i] = fr(a[i] + I)
                    elif op == 0x23:
                        acc[i] = fr(acc[i] + a[i] * I)
                    elif op == 0x24:
                        acc[i] = fr(a[i] - q)
                    elif op == 0x25:
                        acc[i] = fr(acc[i] - a[i] * q)
                    elif op == 0x26:
                        acc[i] = fr(a[i] - I)
                    elif op == 0x27:
                        acc[i] = fr(acc[i] - a[i] * I)
                    elif op == 0x28:
                        acc[i] = fr(a[i] + b[i])
                    elif op == 0x29:
                        acc[i] = fr(acc[i] + a[i] * b[i])
                    elif op == 0x2a:
                        acc[i] = fr(a[i] * b[i])
                    elif op == 0x2c:
                        acc[i] = fr(a[i] - b[i])
                    else:
                        acc[i] = fr(acc[i] - a[i] * b[i])
            return f
        if op == 0x1d:  # abs
            def f():
                if ft:
                    for i in dest:
                        V[ft][i] = abs(V[fs][i])
            return f
        if op == 0x1f:  # clip
            return lambda: None
        if op == 0x2e:  # opmula acc = fs.yzx * ft.zxy
            def f():
                a = V[fs]
                b = V[ft]
                c.acc[0] = fr(a[1] * b[2])
                c.acc[1] = fr(a[2] * b[0])
                c.acc[2] = fr(a[0] * b[1])
            return f
        if op == 0x2f or op == 0x2f:  # nop
            return lambda: None
        if op == 0x30:  # move
            def f():
                if ft:
                    s = V[fs][:]
                    for i in dest:
                        V[ft][i] = s[i]
            return f
        if op == 0x31:  # mr32
            def f():
                if ft:
                    s = V[fs]
                    r = [s[1], s[2], s[3], s[0]]
                    for i in dest:
                        V[ft][i] = r[i]
            return f
        vi = self.vi
        if op in (0x34, 0x35, 0x36, 0x37):  # lqi sqi lqd sqd
            is_ = fs & 15
            it = ft & 15
            m = self.m

            def f():
                if op == 0x34:  # lqi ft, (is++)
                    a = vi[is_] * 16
                    if ft:
                        V[ft] = [m.rf(0x11004000 + a + 4 * i) for i in range(4)]
                    vi[is_] = (vi[is_] + 1) & 0xffff
                else:
                    raise EmuError('vu mem op at %x' % pc)
            return f
        if op in (0x38, 0x39, 0x3a):  # div sqrt rsqrt
            fsf = (w >> 21) & 3
            ftf = (w >> 23) & 3

            def f():
                a = V[fs][fsf]
                b = V[ft][ftf]
                if op == 0x38:
                    c.Q = fr(a / b) if b else (FLT_MAX if a >= 0 else -FLT_MAX)
                elif op == 0x39:
                    c.Q = fr(abs(b) ** 0.5)
                else:
                    s = abs(b) ** 0.5
                    c.Q = fr(a / s) if s else FLT_MAX
            return f
        if op == 0x3b:
            return lambda: None
        if op == 0x3c:  # mtir it, fs.fsf
            fsf = (w >> 21) & 3
            it = ft & 15

            def f():
                if it:
                    vi[it] = f2b(V[fs][fsf]) & 0xffff
            return f
        if op == 0x3d:  # mfir ft, is
            is_ = fs & 15

            def f():
                if ft:
                    v = vi[is_]
                    v = v - 0x10000 if v & 0x8000 else v
                    for i in dest:
                        V[ft][i] = b2f(v & 0xffffffff)
            return f
        if op in (0x3e, 0x3f):  # ilwr iswr
            return lambda: None
        if op in (0x40, 0x41, 0x42, 0x43):  # rnext rget rinit rxor
            def f():
                if op in (0x40, 0x41) and ft:
                    for i in dest:
                        V[ft][i] = 1.5
            return f
        raise EmuError('vu op %02x w=%08x at %x' % (op, w, pc))

    # ---------------- MMI
    def dec_mmi(self, w, rs, rt, rd, sa, fn):
        c = self
        R = self.r
        if fn == 0x18:  # mult1? no: fn 0x18 = MULT1
            def f():
                p = s32(R[rs]) * s32(R[rt])
                c.lo1 = sx32(p)
                c.hi1 = sx32(p >> 32)
                c.sr(rd, c.lo1)
            return f
        if fn == 0x19:
            def f():
                p = (R[rs] & 0xffffffff) * (R[rt] & 0xffffffff)
                c.lo1 = sx32(p)
                c.hi1 = sx32(p >> 32)
                c.sr(rd, c.lo1)
            return f
        if fn in (0x1a, 0x1b):  # div1 divu1
            signed = fn == 0x1a

            def f():
                if signed:
                    a, b = s32(R[rs]), s32(R[rt])
                else:
                    a, b = R[rs] & 0xffffffff, R[rt] & 0xffffffff
                if b == 0:
                    c.lo1 = sx32(-1)
                    c.hi1 = sx32(a)
                    return
                q = abs(a) // abs(b)
                if (a < 0) != (b < 0):
                    q = -q
                c.lo1 = sx32(q)
                c.hi1 = sx32(a - q * b)
            return f
        if fn == 0x00 or fn == 0x20:  # madd / madd1
            one = fn == 0x20

            def f():
                if one:
                    acc = ((c.hi1 & 0xffffffff) << 32) | (c.lo1 & 0xffffffff)
                else:
                    acc = ((c.hi & 0xffffffff) << 32) | (c.lo & 0xffffffff)
                acc = (acc + s32(R[rs]) * s32(R[rt])) & M64
                lo, hi = sx32(acc), sx32(acc >> 32)
                if one:
                    c.lo1, c.hi1 = lo, hi
                else:
                    c.lo, c.hi = lo, hi
                c.sr(rd, lo)
            return f
        if fn == 0x10:
            return lambda: c.sr(rd, c.hi1)
        if fn == 0x12:
            return lambda: c.sr(rd, c.lo1)
        if fn == 0x11:
            def f():
                c.hi1 = R[rs] & M64
            return f
        if fn == 0x13:
            def f():
                c.lo1 = R[rs] & M64
            return f
        if fn == 0x04:  # plzcw
            def f():
                out = 0
                for k in range(2):
                    x = (R[rs] >> (32 * k)) & 0xffffffff
                    sb = x >> 31
                    n = 0
                    for b in range(30, -1, -1):
                        if ((x >> b) & 1) == sb:
                            n += 1
                        else:
                            break
                    out |= n << (32 * k)
                c.sr(rd, out)
            return f

        def words(x):
            return [(x >> (32 * i)) & 0xffffffff for i in range(4)]

        def pack(ws):
            v = 0
            for i, x in enumerate(ws):
                v |= (x & 0xffffffff) << (32 * i)
            return v
        if fn == 0x08:  # MMI0
            if sa == 0x00:  # paddw
                return lambda: c.sr128(rd, pack([a + b for a, b in zip(words(R[rs]), words(R[rt]))]))
            if sa == 0x01:  # psubw
                return lambda: c.sr128(rd, pack([a - b for a, b in zip(words(R[rs]), words(R[rt]))]))
            if sa == 0x12:  # pextlw
                def f():
                    a, b = words(R[rs]), words(R[rt])
                    c.sr128(rd, pack([b[0], a[0], b[1], a[1]]))
                return f
            if sa == 0x16:  # pextlh
                def f():
                    a, b = R[rs], R[rt]
                    v = 0
                    for i in range(4):
                        v |= ((b >> (16 * i)) & 0xffff) << (32 * i)
                        v |= ((a >> (16 * i)) & 0xffff) << (32 * i + 16)
                    c.sr128(rd, v)
                return f
            if sa == 0x1a:  # pextlb
                def f():
                    a, b = R[rs], R[rt]
                    v = 0
                    for i in range(8):
                        v |= ((b >> (8 * i)) & 0xff) << (16 * i)
                        v |= ((a >> (8 * i)) & 0xff) << (16 * i + 8)
                    c.sr128(rd, v)
                return f
        if fn == 0x28:  # MMI1
            if sa == 0x12:  # pextuw
                def f():
                    a, b = words(R[rs]), words(R[rt])
                    c.sr128(rd, pack([b[2], a[2], b[3], a[3]]))
                return f
        if fn == 0x09:  # MMI2
            if sa == 0x0e:  # pcpyld
                return lambda: c.sr128(rd, ((R[rs] & M64) << 64) | (R[rt] & M64))
            if sa == 0x12:  # pand
                return lambda: c.sr128(rd, R[rs] & R[rt])
            if sa == 0x13:  # pxor
                return lambda: c.sr128(rd, R[rs] ^ R[rt])
            if sa == 0x08:  # pmfhi
                return lambda: c.sr128(rd, (c.hi & M64) | ((c.hi1 & M64) << 64))
            if sa == 0x09:  # pmflo
                return lambda: c.sr128(rd, (c.lo & M64) | ((c.lo1 & M64) << 64))
        if fn == 0x29:  # MMI3
            if sa == 0x12:  # por
                return lambda: c.sr128(rd, R[rs] | R[rt])
            if sa == 0x13:  # pnor
                return lambda: c.sr128(rd, ~(R[rs] | R[rt]) & M128)
            if sa == 0x0e:  # pcpyud
                return lambda: c.sr128(rd, (R[rs] >> 64) | ((R[rt] >> 64) << 64))
            if sa == 0x1b:  # pcpyh
                def f():
                    x = R[rt]
                    lo = x & 0xffff
                    hi = (x >> 64) & 0xffff
                    v = 0
                    for i in range(4):
                        v |= lo << (16 * i)
                        v |= hi << (64 + 16 * i)
                    c.sr128(rd, v)
                return f
            if sa == 0x08:  # pmthi
                def f():
                    c.hi = R[rs] & M64
                    c.hi1 = (R[rs] >> 64) & M64
                return f
            if sa == 0x09:
                def f():
                    c.lo = R[rs] & M64
                    c.lo1 = (R[rs] >> 64) & M64
                return f
        if fn == 0x30:  # pmfhl
            def f():
                if sa == 0:
                    c.sr128(rd, (c.lo & 0xffffffff) | ((c.hi & 0xffffffff) << 32) | ((c.lo1 & 0xffffffff) << 64) | ((c.hi1 & 0xffffffff) << 96))
                else:
                    raise EmuError('pmfhl sa %d' % sa)
            return f
        raise EmuError('mmi fn %02x sa %02x w=%08x' % (fn, sa, w))
