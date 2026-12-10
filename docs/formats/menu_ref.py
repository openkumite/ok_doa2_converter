#!/usr/bin/env python3
"""DOA2 Hardcore (SLPS_250.26) menus: run the whole game in the pure-Python EE emulator and capture
what the menus draw, play and do on pad input.  See menu.md.

Building blocks (used by tools/gen_menu.py):
  Machine   boots the real executable from its entry point (main 0x2BA290) with a few library calls
            replaced (IOP RPC, SIF, libmc, libpad, VSync, DMA kicks).  One Machine.step() = one game frame.
            File loads requested over the IOP RPC (command 0xC00) are served from work/files.
  GS / VIF  the frame's GIF packets are rebuilt from the two places the game sends them:
            PATH3 = the GIF DMA channel chain (0x1000A000), PATH2 = VIF1 DIRECT/DIRECTHL inside the MFIFO
            kicks (0x2AEBB0).  A small GS register interpreter turns them into primitives; texture
            uploads (IMAGE transfers) are traced back to the tgs chunk in RAM they came from, so every
            textured primitive is labelled with its sprite sheet and image ordinal.
  Runner    snapshot/restore + per-frame records; settle / identity / probe / capture for the explorer.

    python3 -I menu_ref.py boot OUTDIR          boot to the title, write title.snap (and memcard snaps)
    python3 -I menu_ref.py render SNAP OUT.png  render the next frame of a snapshot with the compositor
"""
import collections
import hashlib
import json
import os
import pickle
import struct
import sys
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import ee_emu        # noqa: E402

ROOT = os.path.abspath(os.path.join(HERE, '..', '..'))
FILES = ROOT + '/work/files/'
ELF = ROOT + '/work/raw/SLPS_250.26'
SPRITE_PNG = ROOT + '/out/images/sprite'

# ----------------------------------------------------------------------------------------------- addresses
MAIN = 0x2BA290
SCENE = 0x67B373          # u8 main-task scene (jump table 0x656220): 0 menus, 1 game, 2 boot/title, 3, 4
TITLE_STATE = 0x67B38C    # u8 title sub-state (jump table 0x638260): 1 logo, 5 attract demo with PRESS START
MENU_CTX = 0x5E32E0       # menu controller context (task 0x2DD1B8)
MENU_STATE = 0x5E3608     # u8 = MENU_CTX+0x328, handler table 0x5E3230[13]
MODE_CURSOR = 0x5E360D    # u8 = MENU_CTX+0x32D, mode-select cursor (0..10)
LANG = 0x4A6E2E           # u8 = 0x4A61C8+0xC66: 0 jpn, 1 usa, 2 fra, 3 ger, 4 ita, 5 esp
BGM_CUR = 0x5C28A4        # s32 current BGM id (0x5C2890+0x14, written by bgm_play 0x2B51F8); -1 = none
BGM_TABLE = 0x5C1B00      # u32[] BGM id -> host file index (sound/*.int)
STAGE_SLOT = 0x67B1CE     # u8 current stage slot (stage.md 7.1)
STAGE_OF_SLOT = 0x67B160  # u8 stage number per slot
TASKS = 0x681100          # 18 x {u16 state, u16 wait, u32 sp} (coroutine scheduler 0x200100)

MENU_STATES = {0: 'mode_select', 1: 'character_select', 2: 'stage_select', 3: 'tag_entry_select',
               4: 'options', 5: 'menu5', 6: 'sparring_entry_select', 7: 'battle_rec_select', 8: 'menu8',
               9: 'menu9', 10: 'menu10', 11: 'menu11', 12: 'menu12'}

# pad bits as the game stores them (u16 = ~(data[2] << 8 | data[3]) of the libpad buffer)
BTN = {'select': 0x0100, 'l3': 0x0200, 'r3': 0x0400, 'start': 0x0800, 'up': 0x1000, 'right': 0x2000,
       'down': 0x4000, 'left': 0x8000, 'l2': 0x0001, 'r2': 0x0002, 'l1': 0x0004, 'r1': 0x0008,
       'triangle': 0x0010, 'circle': 0x0020, 'cross': 0x0040, 'square': 0x0080}

INIT_STUBS = (0x2B8850,   # SIF / IOP reboot and module loading
              0x2B4FA0,   # display / CD init
              0x2B87E8,   # SIF RPC init
              0x2B50A8,   # sound driver RPC bind + bank upload
              0x3BEC88)   # sceSifInitRpc
CHUNK_DRAW = (0x2AE890, 0x2AF298, 0x2AF468, 0x2AF5F8, 0x2AFB58, 0x2AFD20)   # psp chunk draw entries


def _elf():
    return open(ELF, 'rb').read()


def path_table():
    D = _elf()
    out = []
    for i in range(1722):
        z, p = struct.unpack_from('<II', D, 0x50B6D0 - 0x3C6000 + 0x1C7000 + 8 * i)
        o = p - 0x3C6000 + 0x1C7000
        out.append(D[o:D.index(b'\0', o)].decode('latin1').split(':', 1)[1])
    return out


PATHS = path_table()


def bgm_file(bgm_id):
    """BGM id -> sound/*.int base name (static table in .data)."""
    if bgm_id is None or bgm_id < 0 or bgm_id >= 47:
        return None
    D = _elf()
    idx = struct.unpack_from('<I', D, BGM_TABLE - 0x3C6000 + 0x1C7000 + 4 * bgm_id)[0]
    p = PATHS[idx] if 0 < idx < len(PATHS) else None
    return p.split('/')[-1][:-4] if p and p.endswith('.int') else None


def tgs_chunks(d):
    """(start, end, class misc&3, image ordinal) per tgs chunk."""
    n = struct.unpack_from('<I', d, 8)[0]
    offs = [struct.unpack_from('<I', d, 0x30 + 4 * k)[0] for k in range(n)]
    res = []
    img = -1
    for k, o in enumerate(offs):
        misc = struct.unpack_from('<I', d, o)[0]
        if misc & 3 == 0:
            img += 1
        res.append((o, offs[k + 1] if k + 1 < n else len(d), misc & 3, img))
    return res


# ----------------------------------------------------------------------------------------------- CPU
class CPU(ee_emu.CPU):
    """ee_emu.CPU plus the few EE ops the menus need: VCALLMS/VCALLMSR (VU0 micro subroutines; skipped,
    counted), MTSAB/MTSAH + QFSRV, and the lane-wise MMI0/MMI1 add/sub/compare/min/max families."""
    vcall = collections.Counter()

    def dec_vu(self, pc, w):
        if (w & 63) in (0x38, 0x39):
            def f():
                CPU.vcall[pc] += 1
            return f
        return ee_emu.CPU.dec_vu(self, pc, w)

    def decode(self, pc):
        w = self.m.r32(pc)
        R = self.r
        if w >> 26 == 1 and ((w >> 16) & 31) in (0x18, 0x19):      # MTSAB / MTSAH
            rs = (w >> 21) & 31
            imm = w & 0xffff
            if (w >> 16) & 31 == 0x18:
                def f():
                    self.sa = ((R[rs] & 15) ^ (imm & 15)) * 8
            else:
                def f():
                    self.sa = ((R[rs] & 7) ^ (imm & 7)) * 16
            return f
        if w >> 26 == 0x1c and (w & 63) == 0x28 and ((w >> 6) & 31) == 0x1b:     # QFSRV
            rs, rt, rd = (w >> 21) & 31, (w >> 16) & 31, (w >> 11) & 31

            def f():
                self.sr128(rd, (((R[rs] & ee_emu.M128) << 128) | (R[rt] & ee_emu.M128)) >> self.sa)
            return f
        if w >> 26 == 0x1c and (w & 63) in (0x08, 0x28):
            f = self._lane_op(w)
            if f is not None:
                return f
        return ee_emu.CPU.decode(self, pc)

    _LANE = {(0x08, 0x02): ('cgt', 32), (0x08, 0x03): ('max', 32), (0x08, 0x04): ('add', 16),
             (0x08, 0x05): ('sub', 16), (0x08, 0x06): ('cgt', 16), (0x08, 0x07): ('max', 16),
             (0x08, 0x08): ('add', 8), (0x08, 0x09): ('sub', 8), (0x08, 0x0a): ('cgt', 8),
             (0x08, 0x10): ('adds', 32), (0x08, 0x11): ('subs', 32), (0x08, 0x14): ('adds', 16),
             (0x08, 0x15): ('subs', 16), (0x08, 0x18): ('adds', 8), (0x08, 0x19): ('subs', 8),
             (0x28, 0x01): ('abs', 32), (0x28, 0x02): ('ceq', 32), (0x28, 0x03): ('min', 32),
             (0x28, 0x05): ('abs', 16), (0x28, 0x06): ('ceq', 16), (0x28, 0x07): ('min', 16),
             (0x28, 0x0a): ('ceq', 8), (0x28, 0x10): ('addu', 32), (0x28, 0x11): ('subu', 32),
             (0x28, 0x14): ('addu', 16), (0x28, 0x15): ('subu', 16), (0x28, 0x18): ('addu', 8),
             (0x28, 0x19): ('subu', 8)}

    def _lane_op(self, w):
        k = self._LANE.get((w & 63, (w >> 6) & 31))
        if k is None:
            return None
        op, bits = k
        rs, rt, rd = (w >> 21) & 31, (w >> 16) & 31, (w >> 11) & 31
        R = self.r
        n = 128 // bits
        mask = (1 << bits) - 1
        half = 1 << (bits - 1)

        def sx(v):
            return v - (1 << bits) if v & half else v

        def f():
            a, b, out = R[rs], R[rt], 0
            for i in range(n):
                x = (a >> (bits * i)) & mask
                y = (b >> (bits * i)) & mask
                if op == 'add':
                    r = x + y
                elif op == 'sub':
                    r = x - y
                elif op == 'cgt':
                    r = mask if sx(x) > sx(y) else 0
                elif op == 'ceq':
                    r = mask if x == y else 0
                elif op == 'max':
                    r = x if sx(x) >= sx(y) else y
                elif op == 'min':
                    r = x if sx(x) <= sx(y) else y
                elif op == 'abs':
                    r = min(abs(sx(y)), half - 1)
                elif op == 'adds':
                    r = max(-half, min(half - 1, sx(x) + sx(y)))
                elif op == 'subs':
                    r = max(-half, min(half - 1, sx(x) - sx(y)))
                elif op == 'addu':
                    r = min(mask, x + y)
                else:
                    r = max(0, x - y)
                out |= (r & mask) << (bits * i)
            self.sr128(rd, out)
        return f


class Frame(Exception):
    pass


# ----------------------------------------------------------------------------------------------- GS
def _f32(x):
    return struct.unpack('<f', struct.pack('<I', x & 0xffffffff))[0]


class GS:
    """Minimal GS register interpreter: GIF register writes -> primitive records."""

    def __init__(self, resolve_upload):
        self.r = {}
        self.prim = 0
        self.q = 1.0
        self.rgba = (128, 128, 128, 128)
        self.uv = (0.0, 0.0)
        self.st = (0.0, 0.0)
        self.verts = []
        self.out = []
        self.vram = {}                    # base pointer of an upload -> upload info (incl. owner)
        self.xyoff = {0: (0, 0), 1: (0, 0)}
        self.resolve_upload = resolve_upload
        self.path = 3

    def write(self, addr, v):
        if addr == 0x00:
            self.prim = v & 0x7ff
            self.verts = []
        elif addr == 0x01:
            self.rgba = (v & 0xff, (v >> 8) & 0xff, (v >> 16) & 0xff, (v >> 24) & 0xff)
            self.q = _f32(v >> 32)
        elif addr == 0x02:
            self.st = (_f32(v), _f32(v >> 32))
        elif addr == 0x03:
            self.uv = ((v & 0x3fff) / 16.0, ((v >> 16) & 0x3fff) / 16.0)
        elif addr in (0x04, 0x05, 0x0c, 0x0d):
            z = (v >> 32) & (0xffffff if addr in (0x04, 0x0c) else 0xffffffff)
            self.vertex((v & 0xffff) / 16.0, ((v >> 16) & 0xffff) / 16.0, addr in (0x04, 0x05), z)
        else:
            self.r[addr] = v
            if addr in (0x18, 0x19):
                self.xyoff[addr - 0x18] = ((v & 0xffff) / 16.0, ((v >> 32) & 0xffff) / 16.0)

    def packed(self, reg, a, b):
        if reg == 0x1:
            self.rgba = (a & 0xff, (a >> 32) & 0xff, b & 0xff, (b >> 32) & 0xff)
        elif reg == 0x2:
            self.st = (_f32(a), _f32(a >> 32))
            self.q = _f32(b)
        elif reg == 0x3:
            self.uv = ((a & 0x3fff) / 16.0, ((a >> 32) & 0x3fff) / 16.0)
        elif reg in (0x4, 0x5):
            z = (b >> 4) & 0xffffff if reg == 0x4 else b & 0xffffffff
            self.vertex((a & 0xffff) / 16.0, ((a >> 32) & 0xffff) / 16.0, not (b >> 47) & 1, z)
        elif reg == 0xe:
            self.write(b & 0xff, a)
        elif reg == 0xf:
            pass
        else:
            self.write(reg, a)

    def vertex(self, x, y, kick, z=0):
        p = self.prim
        typ = p & 7
        ox, oy = self.xyoff[(p >> 9) & 1]
        ox, oy = int(ox), int(oy)          # drop the per-field half-line offset (interlace)
        self.verts.append((x - ox, y - oy, self.uv, self.st, self.q, self.rgba, z))
        need = {0: 1, 1: 2, 2: 2, 3: 3, 4: 3, 5: 3, 6: 2}.get(typ, 1)
        if len(self.verts) >= need:
            if kick:
                self.emit(typ, self.verts[-need:])
            if typ in (0, 1, 3, 6, 7):
                self.verts = []
            elif typ == 2:
                self.verts = self.verts[-1:]
            elif typ == 4:
                self.verts = self.verts[-2:]
            elif typ == 5:
                self.verts = [self.verts[0], self.verts[-1]]

    def emit(self, typ, vs):
        p = self.prim
        ctx = (p >> 9) & 1
        r = self.r
        self.out.append({'type': typ, 'prim': p, 'v': vs, 'path': self.path,
                         'tex0': r.get(0x06 + ctx), 'alpha': r.get(0x42 + ctx), 'test': r.get(0x47 + ctx),
                         'tex1': r.get(0x14 + ctx), 'clamp': r.get(0x08 + ctx), 'scissor': r.get(0x40 + ctx),
                         'fba': r.get(0x4a + ctx), 'pabe': r.get(0x49), 'texa': r.get(0x3b),
                         'frame': r.get(0x4c + ctx)})

    def image(self, src):
        bb = self.r.get(0x50, 0)
        dbp = (bb >> 32) & 0x3fff
        self.vram[dbp] = {'dbp': dbp, 'src': src, 'owner': self.resolve_upload(src) if src is not None else None}

    def feed(self, segs):
        """segs: [(ram address or None, bytes)] forming one GIF stream."""
        data = b''.join(b for a, b in segs)
        starts = []
        off = 0
        for a, b in segs:
            starts.append((off, a, len(b)))
            off += len(b)

        def addr_of(o):
            for s, a, n in starts:
                if s <= o < s + n:
                    return None if a is None else a + (o - s)
            return None
        o = 0
        L = len(data)
        while o + 16 <= L:
            lo, hi = struct.unpack_from('<QQ', data, o)
            tag_o = o
            o += 16
            nloop = lo & 0x7fff
            pre = (lo >> 46) & 1
            prim = (lo >> 47) & 0x7ff
            flg = (lo >> 58) & 3
            nreg = (lo >> 60) & 15 or 16
            regs = [(hi >> (4 * i)) & 15 for i in range(nreg)]
            if flg == 0:
                if pre:
                    self.write(0, prim)
                for _ in range(nloop):
                    for rg in regs:
                        if o + 16 > L:
                            return
                        a, b = struct.unpack_from('<QQ', data, o)
                        o += 16
                        self.packed(rg, a, b)
            elif flg == 1:
                if pre:
                    self.write(0, prim)
                n = nloop * nreg
                if o + 8 * n > L:
                    return
                for i, v in enumerate(struct.unpack_from('<%dQ' % n, data, o)):
                    rg = regs[i % nreg]
                    if rg not in (0xe, 0xf):
                        self.write(rg, v)
                o = (o + 8 * n + 15) & ~15
            else:
                self.image(addr_of(tag_o))
                o += 16 * nloop


# ----------------------------------------------------------------------------------------------- VIF1
def _unpack_words(cmd, num, wl, cl):
    vl, vn = cmd & 3, (cmd >> 2) & 3
    num = num or 256
    n = cl * (num // wl) + min(num % wl, cl) if wl > cl else num
    return (n * (vn + 1) * (32 >> vl) + 31) // 32


def vif_direct(words):
    """VIF1 word stream [(value, ram address)] -> GIF segments carried by DIRECT/DIRECTHL."""
    out = []
    wl = cl = 1
    i = 0
    n = len(words)
    while i < n:
        w = words[i][0]
        cmd, imm, num = (w >> 24) & 0x7f, w & 0xffff, (w >> 16) & 0xff
        i += 1
        if cmd == 0x01:
            wl, cl = (imm >> 8) & 0xff, imm & 0xff
        elif cmd == 0x20:
            i += 1
        elif cmd in (0x30, 0x31):
            i += 4
        elif cmd == 0x4a:
            i += (i & 1) + 2 * (num or 256)
        elif cmd in (0x50, 0x51):
            i = (i + 3) & ~3
            blk = words[i:i + 4 * (imm or 65536)]
            out.append((blk[0][1] if blk else None, b''.join(struct.pack('<I', x) for x, _ in blk)))
            i += 4 * (imm or 65536)
        elif cmd >= 0x60:
            i += _unpack_words(cmd, num, wl, cl)
    return out


# ----------------------------------------------------------------------------------------------- machine
class Machine:
    def __init__(self, log=None):
        self.log = log or (lambda s: None)
        m = self.m = ee_emu.Mem()
        c = self.c = CPU(m)
        c.r[29] = 0x694F00        # main thread stack (crt0 0x200008: SetupThread(stack 0x693200, size 0x2000))
        c.r[28] = ee_emu.GP
        self.frame = 0
        self.buttons = 0
        self.loaded = []          # (start, end, file index, tgs chunks or None)
        self.load_log = []        # every file loaded, in order
        self.rpc_log = []
        self.events = []          # (frame, kind, args, return address)
        self.gif = []             # this frame's GIF streams: ('chain'|'normal'|'vif', addr, data)
        self.chunk_draws = []
        self.caller = 0
        for a in INIT_STUBS + (0x3B68F0,):                   # + printf
            c.hooks[a] = self._ret0
        c.hooks[0x3BF2F8] = self._bind                       # sceSifBindRpc: mark client bound
        c.hooks[0x3BF4A8] = self._ret0                       # sceSifCallRpc
        c.hooks[0x3BF660] = self._ret0                       # sceSifCheckStatRpc
        c.hooks[0x2B6010] = self._rpc                        # game IOP command (files, sound)
        c.hooks[0x2AEBB0] = self._kick                       # scratchpad -> MFIFO packet kick
        c.hooks[0x3A60F0] = self._syncv                      # sceGsSyncV = end of frame
        c.hooks[0x3B2930] = self._mc_sync                    # sceMcSync: "no memory card"
        c.hooks[0x3B2A70] = self._ret0                       # sceMcGetInfo
        c.hooks[0x3B2BA8] = self._ret0                       # sceMcGetDir
        for a in CHUNK_DRAW:
            c.hooks[a] = self._chunk_draw
        c.hooks[0x3AC858] = lambda c: self._ret(1 if c.gr(4) == 0 else 0)   # scePadGetSlotMax
        c.hooks[0x3ABF88] = lambda c: self._ret(6)                          # scePadGetState: stable
        c.hooks[0x3AC260] = lambda c: self._ret(7 if c.gr(6) == 1 else 0)   # scePadInfoMode: DualShock
        c.hooks[0x3ABF40] = self._pad_read                                   # scePadRead
        sysret = {120: -1, 119: 1, 64: 1, -120: -1}
        for pc in range(0x3BC400, 0x3BCC90, 16):            # kernel syscall stubs
            w = m.r32(pc)
            if (w & 0xffff0000) == 0x24030000:
                c.hooks[pc] = self._mksys(sysret.get(ee_emu.s16(w & 0xffff), 0))
        self._wr = m.wr
        m.wr = self._memwr
        self._wrap(0x2B4848, None)
        for a, kind, n in ((0x2B68A8, 'se', 1), (0x2B6A08, 'se2', 2), (0x2B51F8, 'bgm', 1),
                           (0x2B5428, 'bgm_5428', 2), (0x2B59C0, 'bgm_59c0', 2), (0x2B5BB0, 'bgm_5bb0', 2)):
            self._wrap(a, self._evlog(kind, n))
        c.pc = MAIN
        c.r[31] = 0xff0

    # ---- stubs
    def _ret(self, v):
        self.c.sr(2, v & 0xffffffffffffffff)
        self.c.pc = self.c.gr(31) & 0xffffffff

    def _ret0(self, c):
        self._ret(0)

    def _mksys(self, v):
        return lambda c: self._ret(v)

    def _bind(self, c):
        self.m.wr(c.gr(4) + 0x24, 4, 0x12345678)
        self._ret(0)

    def _mc_sync(self, c):
        res = c.gr(6) & 0xffffffff
        if res:
            self.m.wr(res, 4, -11 & 0xffffffff)
        self._ret(1)

    def _pad_read(self, c):
        buf = c.gr(6) & 0xffffffff
        b = (~self.buttons) & 0xffff
        for i, x in enumerate(bytes([0, 0x73, b >> 8, b & 0xff, 0x80, 0x80, 0x80, 0x80]) + bytes(24)):
            self._wr(buf + i, 1, x)
        self._ret(32)

    def _chunk_draw(self, c):
        self.chunk_draws.append(c.gr(4) & 0xffffffff)
        c.pc = c.gr(31) & 0xffffffff

    def _syncv(self, c):
        self.frame += 1
        self._ret(self.frame & 1)
        raise Frame()

    def _wrap(self, addr, cb):
        c = self.c
        first = c.decode(addr)

        def h(c):
            if cb:
                cb(c)
            else:
                self.caller = c.gr(31) & 0xffffffff
            if first() is not None:
                raise ee_emu.EmuError('branch at wrapped entry %x' % addr)
            c.pc = addr + 4
        c.hooks[addr] = h

    def _evlog(self, kind, n):
        def cb(c):
            self.events.append((self.frame, kind, tuple(c.gr(4 + i) & 0xffffffff for i in range(n)),
                                c.gr(31) & 0xffffffff))
        return cb

    # ---- IOP
    def loadfile(self, idx, dst):
        p = PATHS[idx]
        d = open(FILES + p, 'rb').read()
        a = dst & 0x1ffffff
        self.m.ram[a:a + len(d)] = d
        ch = tgs_chunks(d) if d[:4] == b'tgs\0' else None
        self.load_log.append(p)
        self.loaded = [x for x in self.loaded if x[1] <= a or x[0] >= a + len(d)]
        self.loaded.append((a, a + len(d), idx, ch))
        self.log('  [f%d] load %d %s -> 0x%x (%d bytes, from 0x%x)' % (self.frame, idx, p, dst, len(d), self.caller))

    def owner(self, addr):
        """RAM address -> (file path, chunk, chunk class, image ordinal, offset in chunk)."""
        if addr is None:
            return None
        a = addr & 0x1ffffff
        for s, e, idx, ch in self.loaded:
            if s <= a < e:
                o = a - s
                if ch:
                    for k, (co, ce, cls, img) in enumerate(ch):
                        if co <= o < ce:
                            return (PATHS[idx], k, cls, img, o - co)
                return (PATHS[idx], None, None, None, o)
        return None

    def _rpc(self, c):
        cmd = c.gr(4) & 0xffffffff
        a1 = c.gr(5) & 0xffffffff
        m = self.m
        args = [m.r32(a1 + 4 * i) for i in range(6)] if 0x100000 <= a1 < 0x2000000 else [a1]
        self.rpc_log.append((self.frame, cmd, a1, args))
        if cmd == 0xC00:                                     # load file args[0] to args[1]
            self.loadfile(args[0], args[1])
            m.wr(args[2], 4, m.r32(args[2]) + 1)             # completion counter polled by 0x8C00
        elif cmd in (0xE01, 0xF01, 0xF81):                   # sound bank / stream to IOP RAM (0x2B4908): args
            m.wr(0x5C1640, 4, m.r32(0x5C1640) + 1)           # {file, flags, ..}; done = same completion counter
        self._ret(0)

    # ---- DMA
    def _kick(self, c):
        a0 = c.gr(4) & 0xffffffff
        a1 = c.gr(5) & 0xffffffff
        buf, o = self.m._loc(a0)
        self.gif.append(('vif', a0, bytes(buf[o:o + 16 * a1]) if buf is not None else b''))
        c.pc = c.gr(31) & 0xffffffff

    def _memwr(self, a, n, v):
        a &= 0xffffffff
        if 0x10000000 <= a < 0x14000000:
            m = self.m
            if a == 0x1000A000 and v & 0x100:              # GIF channel start
                if v & 4:
                    tadr = m.hw.get((0x1000A030, 4), 0)
                    self.gif.append(('chain', tadr, self.chain_segments(tadr)))
                else:
                    madr = m.hw.get((0x1000A010, 4), 0)
                    qwc = m.hw.get((0x1000A020, 4), 0)
                    self.gif.append(('normal', madr, [(madr, self.rd(madr, 16 * qwc))]))
            if (a & 0xfff) == 0 and 0x10008000 <= a <= 0x1000E000:
                v &= ~0x100                                  # DMA finishes at once
            m.hw[(a, 4)] = v & 0xffffffff
            return
        self._wr(a, n, v)

    def rd(self, a, n):
        a &= 0xffffffff
        if 0x70000000 <= a < 0x70004000:
            o = a - 0x70000000
            return bytes(self.m.spr[o:o + n])
        a &= 0x1ffffff
        return bytes(self.m.ram[a:a + n])

    def chain_segments(self, tadr, limit=100000):
        """GIF channel source chain -> [(address, data)]."""
        out = []
        stack = []
        a = tadr
        for _ in range(limit):
            t0 = struct.unpack('<Q', self.rd(a, 8))[0]
            qwc, tid = t0 & 0xffff, (t0 >> 28) & 7
            addr = (t0 >> 32) & 0x7fffffff
            if (t0 >> 63) & 1:
                addr |= 0x70000000
            if tid in (0, 3, 4):
                out.append((addr, self.rd(addr, 16 * qwc)))
                if tid == 0:
                    break
                a += 16
            else:
                out.append((a + 16, self.rd(a + 16, 16 * qwc)))
                if tid == 1:
                    a = a + 16 + 16 * qwc
                elif tid == 2:
                    a = addr
                elif tid == 5:
                    stack.append(a + 16 + 16 * qwc)
                    a = addr
                elif tid == 6 and stack:
                    a = stack.pop()
                else:
                    break
        return out

    def vif_words(self, kick):
        """One MFIFO kick (VIF1 source chain, TTE on) -> VIF word stream [(value, address)]."""
        words = []
        stack = []
        cur = ('k', 0)

        def rdq(cur, nq):
            if cur[0] == 'k':
                return kick[cur[1]:cur[1] + 16 * nq]
            return self.rd(cur[1], 16 * nq)
        for _ in range(100000):
            if cur is None or (cur[0] == 'k' and cur[1] + 16 > len(kick)):
                break
            t0, t1, t2, t3 = struct.unpack('<4I', rdq(cur, 1))
            qwc, tid = t0 & 0xffff, (t0 >> 28) & 7
            addr = t1 & 0x7fffffff | (0x70000000 if t1 >> 31 else 0)
            words += [(0, None), (0, None), (t2, None), (t3, None)]
            nxt = (cur[0], cur[1] + 16)
            if tid in (0, 3, 4):
                src, after = ('m', addr), nxt
            else:
                src, after = nxt, (nxt[0], nxt[1] + 16 * qwc)
                if tid == 5:
                    stack.append(after)
                    after = ('m', addr)
                elif tid == 6:
                    after = stack.pop() if stack else None
            b = rdq(src, qwc)
            for k in range(len(b) // 4):
                words.append((struct.unpack_from('<I', b, 4 * k)[0], src[1] + 4 * k if src[0] == 'm' else None))
            if tid == 0:
                break
            cur = after
        return words

    # ---- snapshots
    CPU_FIELDS = ('hi', 'lo', 'hi1', 'lo1', 'sa', 'facc', 'fcc', 'Q', 'I', 'pc', 'cop0count')

    def snapshot(self):
        c = self.c
        return {'ram': bytes(self.m.ram), 'spr': bytes(self.m.spr), 'hw': dict(self.m.hw),
                'r': list(c.r), 'f': list(c.f), 'vf': [list(v) for v in c.vf], 'vi': list(c.vi),
                'acc': list(c.acc), 'cpu': {k: getattr(c, k) for k in self.CPU_FIELDS},
                'frame': self.frame, 'loaded': list(self.loaded)}

    def restore(self, s):
        c = self.c
        self.m.ram[:] = s['ram']
        self.m.spr[:] = s['spr']
        self.m.hw = dict(s['hw'])
        c.r[:] = s['r']
        c.f[:] = s['f']
        for i, v in enumerate(s['vf']):          # in place: decoded closures hold the list objects
            c.vf[i] = list(v)
        c.vi[:] = s['vi']
        c.acc[:] = s['acc']
        for k, v in s['cpu'].items():
            setattr(c, k, v)
        self.frame = s['frame']
        self.loaded = [tuple(x) for x in s['loaded']]

    def save(self, path):
        s = self.snapshot()
        tmp = path + '.tmp'
        pickle.dump({k: (zlib.compress(v, 1) if isinstance(v, bytes) else v) for k, v in s.items()}, open(tmp, 'wb'))
        os.replace(tmp, path)

    def load(self, path):
        s = pickle.load(open(path, 'rb'))
        self.restore({k: (zlib.decompress(v) if isinstance(v, bytes) else v) for k, v in s.items()})
        return self

    # ---- run
    def step(self, budget=60_000_000):
        """Run one game frame (until the next VSync wait)."""
        self.gif = []
        self.chunk_draws = []
        try:
            self.c.run(0xff0, budget)
        except Frame:
            return True
        return False

    def gs_frame(self, gs=None):
        gs = gs or GS(self.owner)
        gs.out = []
        for kind, a, data in self.gif:
            if kind == 'vif':
                gs.path = 2
                for src, seg in vif_direct(self.vif_words(data)):
                    gs.feed([(src, seg)])
            else:
                gs.path = 3
                gs.feed(data)
        return gs

    def u8(self, a):
        return self.m.rd(a, 1)

    def u32(self, a):
        return self.m.r32(a)

    def s32(self, a):
        return ee_emu.s32(self.m.r32(a))

    def background_3d(self):
        """psp files whose chunks were drawn this frame (3D background), with draw counts."""
        cnt = collections.Counter()
        for p in self.chunk_draws:
            o = self.owner(p)
            cnt[o[0] if o else '?'] += 1
        return dict(cnt)

    def tasks(self):
        out = []
        for i in range(18):
            st = self.m.rd(TASKS + 8 * i, 2)
            if st:
                sp = self.m.r32(TASKS + 4 + 8 * i)
                out.append((i, st, self.m.r32(sp) if sp else 0))
        return out


# ----------------------------------------------------------------------------------------------- records
BLEND = {(0, 1, 0, 1): 'alpha', (0, 2, 0, 1): 'add', (2, 0, 0, 1): 'subtract',
         (0, 1, 2, 1): 'alpha_fix', (0, 2, 2, 1): 'add_fix'}


def sheet_name(path):
    return path[:-len('/sprite.tgs')] if path.endswith('/sprite.tgs') else path


def to_record(p, gs):
    """GS primitive -> menu draw record (GS field coordinates, 640x224)."""
    typ, prim = p['type'], p['prim']
    tex0 = p['tex0'] or 0
    vs = p['v']
    rec = {}
    if typ == 6:
        rec['rect'] = [vs[0][0], vs[0][1], vs[1][0], vs[1][1]]
    else:
        rec['prim'] = {0: 'point', 1: 'line', 2: 'linestrip', 3: 'tri', 4: 'tristrip', 5: 'trifan'}.get(typ, str(typ))
        rec['verts'] = [[v[0], v[1]] for v in vs]
        rec['vrgba'] = [list(v[5]) for v in vs]
    if (prim >> 4) & 1:
        tw, th = 1 << ((tex0 >> 26) & 15), 1 << ((tex0 >> 30) & 15)
        if (prim >> 8) & 1:
            uvs = [v[2] for v in vs]
        else:
            uvs = [(v[3][0] / (v[4] or 1) * tw, v[3][1] / (v[4] or 1) * th) for v in vs]
        if typ == 6:
            rec['uv'] = [uvs[0][0], uvs[0][1], uvs[1][0], uvs[1][1]]
        else:
            rec['vuv'] = [list(u) for u in uvs]
        up = gs.vram.get(tex0 & 0x3fff)
        own = up and up['owner']
        rec['sheet'] = sheet_name(own[0]) if own else None
        rec['image'] = own[3] if own else None
        if not own:
            rec['tbp'] = tex0 & 0x3fff
        if (tex0 >> 20) & 0x3f in (0x13, 0x14, 0x1b, 0x24, 0x2c):
            cu = gs.vram.get((tex0 >> 37) & 0x3fff)
            co = cu and cu['owner']
            if co and own and (co[0] != own[0] or co[3] != own[3]):
                rec['clut'] = {'sheet': sheet_name(co[0]), 'image': co[3]}
        rec['tfx'] = ['modulate', 'decal', 'highlight', 'highlight2'][(tex0 >> 35) & 3]
        rec['tcc'] = (tex0 >> 34) & 1
        rec['filter'] = 'linear' if p['tex1'] and (p['tex1'] >> 5) & 1 else 'nearest'
    rec['rgba'] = list(vs[-1][5])
    if (prim >> 6) & 1:
        a = p['alpha'] or 0
        k = (a & 3, (a >> 2) & 3, (a >> 4) & 3, (a >> 6) & 3)
        rec['blend'] = BLEND.get(k, 'abcd%d%d%d%d' % k)
        if k[2] == 2:
            rec['fix'] = (a >> 32) & 0xff
    else:
        rec['blend'] = 'none'
    sc = p['scissor']
    if sc is not None:
        s = [sc & 0x7ff, (sc >> 32) & 0x7ff, ((sc >> 16) & 0x7ff) + 1, ((sc >> 48) & 0x7ff) + 1]
        if s != [0, 0, 640, 224]:
            rec['scissor'] = s
    t = p['test']
    if t is not None and t & 1:
        rec['atest'] = {'method': (t >> 1) & 7, 'ref': (t >> 4) & 0xff, 'fail': (t >> 12) & 3}
    if t is not None and (t >> 16) & 1 and (t >> 17) & 3 != 1:
        rec['ztest'] = ['never', 'always', 'gequal', 'greater'][(t >> 17) & 3]
        rec['z'] = vs[-1][6]
    if p['path'] == 2:
        rec['path'] = 2
    return rec


def to_display(recs):
    """GS field space (640x224) -> display space (640x448): y * 2."""
    out = []
    for r in recs:
        o = dict(r)
        if 'rect' in o:
            x0, y0, x1, y1 = o['rect']
            o['rect'] = [round(x0, 4), round(y0 * 2, 4), round(x1, 4), round(y1 * 2, 4)]
        if 'verts' in o:
            o['verts'] = [[round(x, 4), round(y * 2, 4)] for x, y in o['verts']]
        if 'scissor' in o:
            s = o['scissor']
            o['scissor'] = [s[0], s[1] * 2, s[2], s[3] * 2]
        if 'uv' in o:
            o['uv'] = [round(v, 4) for v in o['uv']]
        if 'vuv' in o:
            o['vuv'] = [[round(v, 4) for v in u] for u in o['vuv']]
        out.append(o)
    return out


# ----------------------------------------------------------------------------------------------- explorer
class Runner:
    """A Machine restored from a snapshot, producing display-space draw records per frame."""

    def __init__(self, snap, log=None):
        self.M = Machine(log).load(snap)
        self.gs = None

    def step(self, buttons=0):
        self.M.buttons = buttons
        self.M.step()
        self.gs = self.M.gs_frame(self.gs)
        return to_display([to_record(p, self.gs) for p in self.gs.out])

    def info(self):
        M = self.M
        return {'scene': M.u8(SCENE), 'menu_state': M.u8(MENU_STATE), 'title_state': M.u8(TITLE_STATE)}


def _ekey(r):
    if 'rect' not in r:
        return None
    box = tuple(int(round(v)) for v in r['rect'])
    if r.get('sheet'):
        return (r['sheet'], r['image']) + box + tuple(int(round(v)) for v in r['uv'])
    if r.get('tbp') is not None:
        return None
    return ('rect', tuple(r['rgba']), r['blend']) + box


def fkey(recs):
    return frozenset(k for k in (_ekey(r) for r in recs) if k)


def settle(R, maxf=400, stable=30, leave=None):
    """Run until the static draw set is unchanged for `stable` frames; stop early when leave(info,
    recs) says the screen is out of scope (fight started, character select shown)."""
    import time
    t0 = time.time()
    last, run, n = None, 0, 0
    for n in range(1, maxf + 1):
        recs = R.step()
        if leave and leave(R.info(), recs):
            return n, 'left'
        if time.time() - t0 > 90:
            return n, 'timeout'
        k = fkey(recs)
        if k == last and any(r.get('sheet') for r in recs):
            run += 1
            if run >= stable:
                return n, True
        else:
            run = 0
        last = k
    return n, False


def identity(R, n=64):
    frames = [R.step() for _ in range(n)]
    return frames, frozenset.intersection(*[fkey(f) for f in frames])


def state_hash(info, static):
    sc = info['scene'] if info['scene'] != 2 else 2
    ms = info['menu_state'] if info['scene'] == 0 else -1
    return hashlib.sha1(repr((sc, ms, sorted(static, key=repr))).encode()).hexdigest()[:12]


def classify(frames, info):
    """None for an in-scope menu state, else the name of the out-of-scope screen it leads to."""
    sheets = set(r['sheet'] for f in frames for r in f if r.get('sheet'))
    if any('chr_sel' in s for s in sheets):
        return 'character_select'
    if info['scene'] == 1:
        return 'gameplay'
    if info['scene'] == 2 and info['title_state'] != 1:
        return 'attract_demo'
    if info['scene'] not in (0, 2):
        return 'scene%d' % info['scene']
    return None


def probe(snap, inp, snapdir, hold=2):
    """Press `inp` for `hold` frames in the state saved in `snap`, let the screen settle, identify it."""
    R = Runner(snap)
    M = R.M
    ne, nl, t0 = len(M.events), len(M.load_log), M.frame
    btn = BTN[inp]
    for _ in range(hold):
        R.step(btn)
    seen = {'fight': 0}

    def leave(info, recs):
        if any('chr_sel' in (r.get('sheet') or '') for r in recs):
            return True
        return info['scene'] == 1
    n, ok = settle(R, leave=leave)
    frames, static = identity(R, 8 if ok in ('left', 'timeout') else 64)
    info = R.info()
    h = state_hash(info, static)
    path = '%s/%s.snap' % (snapdir, h)
    if not os.path.exists(path):
        M.save(path)
    loads = M.load_log[nl:]
    stage = M.u8(STAGE_OF_SLOT + M.u8(STAGE_SLOT)) if info['scene'] == 1 else None
    return {'input': inp, 'hash': h, 'info': info, 'snap': path, 'settled': ok, 'frames_to_settle': hold + n,
            'stage': stage,
            'events': [(e[0] - t0, e[1], list(e[2])) for e in M.events[ne:]], 'loads': loads,
            'external': classify(frames, info), 'static': sorted(static, key=repr)}


def near(a, b, tc=0.5, tcol=2):
    """Frame equality up to float jitter (coordinates 0.5 px, colours 2 units)."""
    if len(a) != len(b):
        return False
    for x, y in zip(a, b):
        if x.keys() != y.keys():
            return False
        for k in x:
            u, v = x[k], y[k]
            if u == v:
                continue
            if k in ('rect', 'uv', 'verts', 'vuv', 'scissor'):
                fu = [q for p in u for q in p] if isinstance(u[0], list) else u
                fv = [q for p in v for q in p] if isinstance(v[0], list) else v
                if len(fu) != len(fv) or any(abs(p - q) > tc for p, q in zip(fu, fv)):
                    return False
            elif k == 'rgba':
                if any(abs(p - q) > tcol for p, q in zip(u, v)):
                    return False
            elif k == 'vrgba':
                if any(abs(p - q) > tcol for pu, pv in zip(u, v) for p, q in zip(pu, pv)):
                    return False
            else:
                return False
    return True


def find_period(frames, maxp):
    keys = [json.dumps(f, sort_keys=True) for f in frames]
    for P in range(1, maxp + 1):
        n = len(frames) - P
        bad = 0
        for i in range(n):
            if keys[i] != keys[i + P] and not near(frames[i], frames[i + P]):
                bad += 1
                if bad > 0.02 * n:
                    break
        if bad <= 0.02 * n:
            return P
    return None


def rle(frames):
    out, dur, last = [], [], None
    for f in frames:
        k = json.dumps(f, sort_keys=True)
        if out and k == last:
            dur[-1] += 1
        else:
            out.append(f)
            dur.append(1)
            last = k
    return out, dur


def capture(snap, maxp=180):
    """Record one loop period of a settled state (or maxp frames when it does not loop)."""
    R = Runner(snap)
    M = R.M
    ne = len(M.events)
    frames, bg = [], collections.Counter()
    for _ in range(2 * maxp):
        frames.append(R.step())
        for k, v in M.background_3d().items():
            bg[k] = max(bg[k], v)
    P = find_period(frames, maxp)
    seq = frames[:P] if P else frames[:maxp]
    out, dur = rle(seq)
    bgm = M.s32(BGM_CUR)
    return {'frames': out, 'durations': dur, 'loop': P is not None, 'period': P or len(seq),
            'bgm_id': bgm if bgm >= 0 else None, 'background_3d': dict(bg), 'info': R.info(),
            'events': [(e[0], e[1], list(e[2])) for e in M.events[ne:]]}


def capture_sequence(snap, until, maxf=1200):
    """Record frames until until(info) is true (non-looping timed sequences such as the title)."""
    R = Runner(snap)
    M = R.M
    frames, bg = [], collections.Counter()
    for _ in range(maxf):
        if until(R.info()):
            break
        frames.append(R.step())
        for k, v in M.background_3d().items():
            bg[k] = max(bg[k], v)
    out, dur = rle(frames)
    bgm = M.s32(BGM_CUR)
    return {'frames': out, 'durations': dur, 'loop': False, 'period': len(frames),
            'bgm_id': bgm if bgm >= 0 else None, 'background_3d': dict(bg), 'info': R.info(), 'events': []}


# ----------------------------------------------------------------------------------------------- sound
def hd_programs(path):
    """Sony .hd bank -> (prog -> [(sset, note lo, note hi)], sset -> [smpl], smpl -> vagi)."""
    d = open(path, 'rb').read()

    def chunk(tag):
        i = d.find(tag)
        mx = struct.unpack_from('<I', d, i + 12)[0]
        return i, struct.unpack_from('<%dI' % (mx + 1), d, i + 16)
    si, soffs = chunk(b'IECSlpmS')
    ti, toffs = chunk(b'IECStesS')
    pi, poffs = chunk(b'IECSgorP')
    smpl = [struct.unpack_from('<H', d, si + o)[0] if o != 0xffffffff else None for o in soffs]
    sset = []
    for o in toffs:
        if o == 0xffffffff:
            sset.append([])
            continue
        n = d[ti + o + 3]
        sset.append([struct.unpack_from('<H', d, ti + o + 4 + 2 * k)[0] for k in range(n)])
    progs = []
    for o in poffs:
        if o == 0xffffffff:
            progs.append([])
            continue
        sbo, nsplit, sz = struct.unpack_from('<IBB', d, pi + o)
        sp = []
        for k in range(nsplit):
            ss, lo, cf, hi = struct.unpack_from('<HBBB', d, pi + o + sbo + k * sz)
            sp.append((ss, lo, hi))
        progs.append(sp)
    return progs, sset, smpl


_SE_BANKS = None


def se_sound(se_id):
    """SE id (argument of se_play 0x2B68A8) -> {'bank', 'index'(Vagi), 'note'}.
    ids < 55 are sent to SE port 0 (sound/fight_se1, note id+12), 55..4095 to port 1 (fight_se2)."""
    global _SE_BANKS
    if _SE_BANKS is None:
        _SE_BANKS = {b: hd_programs(FILES + 'sound/%s.hd' % b) for b in ('fight_se1', 'fight_se2')}
    bank = 'fight_se1' if se_id < 55 else 'fight_se2'
    note = se_id + 12
    progs, sset, smpl = _SE_BANKS[bank]
    for ss, lo, hi in progs[0]:
        if lo <= note <= hi and ss < len(sset):
            vag = sorted(set(smpl[s] for s in sset[ss] if s < len(smpl) and smpl[s] is not None))
            if vag:
                r = {'bank': bank, 'index': vag[0], 'note': note, 'se_id': se_id}
                if len(vag) > 1:
                    r['layers'] = vag
                return r
    return {'bank': bank, 'index': None, 'note': note, 'se_id': se_id}


# ----------------------------------------------------------------------------------------------- compositor
def png_read(path):
    d = open(path, 'rb').read()
    o, idat = 8, b''
    while o < len(d):
        n, t = struct.unpack_from('>I4s', d, o)
        body = d[o + 8:o + 8 + n]
        o += 12 + n
        if t == b'IHDR':
            w, h, bd, ct = struct.unpack('>IIBB', body[:10])
        elif t == b'IDAT':
            idat += body
    raw = zlib.decompress(idat)
    bpp = {6: 4, 2: 3}[ct]
    stride = w * bpp
    out = bytearray(h * stride)
    prev = bytearray(stride)
    p = 0
    for y in range(h):
        f = raw[p]
        line = bytearray(raw[p + 1:p + 1 + stride])
        p += 1 + stride
        for i in range(stride):
            a = line[i - bpp] if i >= bpp else 0
            b = prev[i]
            c = prev[i - bpp] if i >= bpp else 0
            if f == 1:
                line[i] = (line[i] + a) & 255
            elif f == 2:
                line[i] = (line[i] + b) & 255
            elif f == 3:
                line[i] = (line[i] + (a + b) // 2) & 255
            elif f == 4:
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                line[i] = (line[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        out[y * stride:(y + 1) * stride] = line
        prev = line
    if ct == 2:
        out = bytearray(b''.join(bytes(out[3 * i:3 * i + 3]) + b'\xff' for i in range(w * h)))
    return w, h, bytes(out)


def png_write(path, w, h, rgba):
    def chunk(t, b):
        return struct.pack('>I', len(b)) + t + b + struct.pack('>I', zlib.crc32(t + b) & 0xffffffff)
    raw = b''.join(b'\0' + bytes(rgba[y * w * 4:(y + 1) * w * 4]) for y in range(h))
    open(path, 'wb').write(b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 6, 0, 0, 0)) +
                           chunk(b'IDAT', zlib.compress(raw, 6)) + chunk(b'IEND', b''))


_TEX = {}


def sheet_png(sheet, image):
    k = (sheet, image)
    if k not in _TEX:
        p = '%s/%s/sprite/sprite_%03d.png' % (SPRITE_PNG, sheet[len('dat/sprite/'):], image)
        _TEX[k] = png_read(p) if os.path.exists(p) else None
    return _TEX[k]


def render(recs, path=None, W=640, H=448):
    """Software compositor for display-space sprite records (sprites only; PS2 0x80 = 1.0)."""
    fb = [[0.0, 0.0, 0.0] for _ in range(W * H)]
    for r in recs:
        if 'rect' not in r:
            continue
        x0, y0, x1, y1 = r['rect']
        tex = sheet_png(r['sheet'], r['image']) if r.get('sheet') else None
        cr, cg, cb, ca = r['rgba']
        sc = r.get('scissor') or [0, 0, W, H]
        for Y in range(max(0, int(round(min(y0, y1))), sc[1]), min(H, int(round(max(y0, y1))), sc[3])):
            fy = (Y + 0.5 - y0) / ((y1 - y0) or 1)
            for X in range(max(0, int(round(min(x0, x1))), sc[0]), min(W, int(round(max(x0, x1))), sc[2])):
                if tex:
                    tw, th, px = tex
                    fx = (X + 0.5 - x0) / ((x1 - x0) or 1)
                    u = min(max(int(r['uv'][0] + fx * (r['uv'][2] - r['uv'][0])), 0), tw - 1)
                    v = min(max(int(r['uv'][1] + fy * (r['uv'][3] - r['uv'][1])), 0), th - 1)
                    o = 4 * (v * tw + u)
                    ta = px[o + 3] / 255.0
                    if r.get('tfx') == 'modulate':
                        col = [min(255, px[o] * cr / 128), min(255, px[o + 1] * cg / 128), min(255, px[o + 2] * cb / 128)]
                        A = min(1.0, ta * ca / 128) if r.get('tcc', 1) else ca / 128
                    else:
                        col = [px[o], px[o + 1], px[o + 2]]
                        A = ta
                    if r.get('atest') and A <= 0:
                        continue
                else:
                    col, A = [cr, cg, cb], ca / 128
                d = fb[Y * W + X]
                bl = r['blend']
                if bl == 'none':
                    d[:] = col
                elif bl == 'add':
                    d[:] = [min(255, d[i] + col[i] * A) for i in range(3)]
                elif bl == 'add_fix':
                    d[:] = [min(255, d[i] + col[i] * r.get('fix', 128) / 128) for i in range(3)]
                elif bl == 'alpha_fix':
                    f = r.get('fix', 128) / 128
                    d[:] = [d[i] + (col[i] - d[i]) * f for i in range(3)]
                else:
                    d[:] = [d[i] + (col[i] - d[i]) * A for i in range(3)]
    out = bytearray()
    for d in fb:
        out += bytes(max(0, min(255, int(x))) for x in d) + b'\xff'
    if path:
        png_write(path, W, H, out)
    return out


# ----------------------------------------------------------------------------------------------- boot
def boot(outdir, log=print):
    """Boot to the title in English. Writes title.snap (title logo, state 1, frame 480)."""
    M = Machine()
    for f in range(2000):
        if f == 3:
            M.m.wr(LANG, 1, 1)                      # USA language (as the OPTIONS / LANGUAGE setting)
        M.buttons = BTN['start'] if f in (400, 401, 402, 460, 461, 462) else 0   # TECMO logo, no-card notice
        M.step()
        if f > 460 and M.u8(TITLE_STATE) == 1:
            break
    M.save(outdir + '/title.snap')
    log('title.snap at frame %d, scene %d, title state %d' % (M.frame, M.u8(SCENE), M.u8(TITLE_STATE)))
    return outdir + '/title.snap'


def main():
    a = sys.argv[1:]
    if a and a[0] == 'boot':
        os.makedirs(a[1], exist_ok=True)
        boot(a[1])
    elif a and a[0] == 'render':
        R = Runner(a[1])
        render(R.step(), a[2])
        print(a[2], R.info())
    else:
        print(__doc__)


if __name__ == '__main__':
    main()
