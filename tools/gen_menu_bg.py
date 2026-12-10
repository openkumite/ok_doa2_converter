#!/usr/bin/env python3
"""Capture the 3D backgrounds behind the DOA2 Hardcore menus (docs/formats/menu.md section 10) and add
them to work/menu/menu.json.

    python3 -I tools/gen_menu_bg.py [-j JOBS] [--frames N]

Needs a finished tools/gen_menu.py run (work/menu/menu.json and the state snapshots in work/menu/cache).

For every menu screen that draws a psp stage behind its sprites, the game is resumed from a snapshot
and run: the screens drawn over the menu scene (stage02: mode select, options, entry selects) share one
continuous camera recorded from mode select (--long frames; it loops every 3420 frames with one cut),
the title and every stage select preview get their own track (390 / --frames frames). Each frame records what the game's own camera code wrote:
eye 0x67B310, target 0x67B320 and vertical field of view 0x67B330 (degrees); the view matrix the game
builds from them (0x4A1690) is a plain look-at with world up +Y, and the projection (0x4A16D0) has
the same field of view. It also records the most common VU0 draw matrix of the frame (the stage frame
W: world = file * W), which places the converted stage glb (file coordinates) in the game world.

Tracks with identical start and length are merged; tracks that repeat are cut to one period.

Writes menu.json "backgrounds": {key: {"stage": "stageNN", "W": [16 floats, row vectors],
"fps": 60, "eye": [[x,y,z]...], "tgt": [...], "fov": [...], "loop": bool, "period", "shared": bool,
"screens"}} and
"bg": key on every screen that has one.
"""
import argparse
import json
import os
import re
import struct
import sys
import time
from collections import Counter
from concurrent.futures import ProcessPoolExecutor

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..'))
sys.path.insert(0, os.path.join(ROOT, 'docs', 'formats'))
import menu_ref as R     # noqa: E402

OUT = os.path.join(ROOT, 'work', 'menu')
CACHE = os.path.join(OUT, 'cache')
CAM_EYE, CAM_TGT, CAM_FOV = 0x67B310, 0x67B320, 0x67B330


def log(*a):
    print(time.strftime('%H:%M:%S'), *a, flush=True)


def track(args):
    """Run `frames` frames from `snap`; returns per-frame camera and stage frame."""
    snap, frames = args
    try:
        r = R.Runner(snap)
        M = r.M
        mats = []
        orig = M._chunk_draw

        def hook(c):
            mats.append(tuple(round(float(x), 4) for i in range(4) for x in c.vf[24 + i]))
            return orig(c)
        for a in R.CHUNK_DRAW:
            M.c.hooks[a] = hook
        f = lambda a: struct.unpack('<f', struct.pack('<I', M.u32(a)))[0]   # noqa: E731
        out = []
        for _ in range(frames):
            mats.clear()
            M.buttons = 0
            M.step()
            bg = M.background_3d()
            W = Counter(mats).most_common(1)
            out.append({'eye': [round(f(CAM_EYE + 4 * k), 4) for k in range(3)],
                        'tgt': [round(f(CAM_TGT + 4 * k), 4) for k in range(3)],
                        'fov': round(f(CAM_FOV), 3),
                        'psp': max(bg, key=bg.get) if bg else None,
                        'W': list(W[0][0]) if W else None})
        return snap, out
    except Exception as e:      # noqa: BLE001
        return snap, {'error': repr(e)}


def period(seq, min_p=30):
    """Smallest p with seq[i] == seq[i+p] over the last p frames (camera positions), or None."""
    n = len(seq)
    for p in range(min_p, n // 2 + 1):
        if all(abs(a - b) < 2e-3 for i in range(n - 2 * p, n - p) for a, b in zip(seq[i], seq[i + p])):
            return p
    return None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('-j', type=int, default=os.cpu_count())
    ap.add_argument('--frames', type=int, default=900, help='frames per stage select preview')
    ap.add_argument('--long', type=int, default=7200, help='frames for the shared menu scene (loop ~3420)')
    a = ap.parse_args()
    mpath = os.path.join(OUT, 'menu.json')
    menu = json.load(open(mpath))
    states = json.load(open(os.path.join(CACHE, 'states.json')))
    # The menu screens drawn over one stage (mode select, options, entry selects: stage02) share the
    # camera of one continuous scene: record it once from mode select, long enough to find its loop.
    # Title and stage select previews get a track from their own snapshot.
    def psp_of(sc):
        b = sc.get('background_3d') or {}
        return max(b, key=lambda k: b[k] if isinstance(b[k], (int, float)) else len(b[k])) if b else None
    shared_psp = psp_of(menu['screens'].get('mode_select/00', {}))
    jobs, frames = {}, {}
    for name, sc in menu['screens'].items():
        psp = psp_of(sc)
        if not psp:
            continue
        if name == 'title':
            snap, n = os.path.join(CACHE, 'title.snap'), 390
        elif psp == shared_psp and not name.startswith('stage_select/'):
            snap, n = states[menu['screens']['mode_select/00']['state_hash']]['snap'], a.long
        else:
            st = states.get(sc.get('state_hash'))
            if not st:
                log('no snapshot for', name)
                continue
            snap, n = st['snap'], a.frames
        jobs.setdefault(snap, []).append(name)
        frames[snap] = n
    log(len(jobs), 'snapshots to run')
    tracks = {}
    with ProcessPoolExecutor(a.j) as ex:
        for snap, out in ex.map(track, [(s_, frames[s_]) for s_ in sorted(jobs, key=lambda k: -frames[k])]):
            if isinstance(out, dict):
                log('failed', jobs[snap], out['error'])
                continue
            tracks[snap] = out
    bgs, by_sig = {}, {}
    for snap, out in tracks.items():
        out = [o for o in out if o['psp']]
        if not out:
            continue
        psp = Counter(o['psp'] for o in out).most_common(1)[0][0]
        out = [o for o in out if o['psp'] == psp]
        m = re.search(r'stage(\d\d)\.psp$', psp)
        if not m:
            continue
        stage = 'stage' + m.group(1)
        W = Counter(tuple(o['W']) for o in out if o['W']).most_common(1)[0][0]
        title = snap.endswith('title.snap')
        shared = len(jobs[snap]) > 1 and not title
        cams = [o['eye'] + o['tgt'] for o in out]
        p = None if title else period(cams)
        if p:
            out = out[-p:]
        sig = (stage, tuple(round(x, 3) for x in out[0]['eye'] + out[0]['tgt']), len(out))
        key = by_sig.get(sig)
        if key is None:
            key = 'menu' if shared else '%s_%d' % (stage, sum(1 for k in bgs if k.startswith(stage)))
            by_sig[sig] = key
            # without a period found the track still wraps (one cut at the end), except the title,
            # which hands over to the attract demo
            bgs[key] = {'stage': stage, 'W': list(W), 'fps': 60, 'loop': not title, 'period': p, 'shared': shared,
                        'eye': [o['eye'] for o in out], 'tgt': [o['tgt'] for o in out],
                        'fov': [o['fov'] for o in out], 'screens': []}
        for name in jobs[snap]:
            menu['screens'][name]['bg'] = key
            bgs[key]['screens'].append(name)
    menu['backgrounds'] = bgs
    for k, b in bgs.items():
        log(k, b['stage'], 'frames', len(b['eye']), 'loop', b['loop'], 'screens', len(b['screens']))
    json.dump(menu, open(mpath, 'w'), separators=(',', ':'))
    log('wrote', mpath)


if __name__ == '__main__':
    main()
