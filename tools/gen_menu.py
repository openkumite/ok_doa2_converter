#!/usr/bin/env python3
"""Capture the DOA2 Hardcore menus by running the game (docs/formats/menu_ref.py) and write
work/menu/menu.json.  See docs/formats/menu.md.

    python3 -I tools/gen_menu.py [-j JOBS] [--max-states N] [--png] [--fresh]

Steps (all cached in work/menu/cache, so an interrupted run resumes):
  1. boot to the title in English (USA language byte), snapshot;
  2. title: record the logo sequence until the game switches to the attract demo; probe START;
  3. breadth-first exploration from the mode-select root and from the stage-select root (reached through
     SPARRING > SINGLE > two character confirms): every state is a settled screen, identified by the
     sprites that stay put over 64 frames plus scene / menu-state bytes; every input is tried from
     every state, recording where it leads, the sound effect and the music it starts;
  4. capture one loop period (or 180 frames) of every state;
  5. assemble menu.json (screens, transitions, sfx, links, music) and, with --png, render the first
     frame of every state with the software compositor into work/menu/png/.
"""
import json
import os
import sys
import time
from concurrent.futures import ProcessPoolExecutor

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..'))
sys.path.insert(0, os.path.join(ROOT, 'docs', 'formats'))
import menu_ref as R     # noqa: E402

OUT = os.path.join(ROOT, 'work', 'menu')
CACHE = os.path.join(OUT, 'cache')
SNAPS = os.path.join(CACHE, 'snaps')
INPUTS = ['up', 'down', 'left', 'right', 'circle', 'cross', 'start']
MODE_ITEMS = ['STORY', 'TIME ATTACK', 'SURVIVAL', 'TAG BATTLE', 'TEAM BATTLE', 'VERSUS', 'SPARRING', 'WATCH',
              'UPS', 'BATTLE REC.', 'cursor 10', 'OPTIONS']
INPUT_NAMES = {'circle': 'confirm', 'cross': 'cancel'}       # Japanese build: O confirms, X cancels


def log(*a):
    print(time.strftime('%H:%M:%S'), *a, flush=True)


# ------------------------------------------------------------------------------------- worker functions
def _probe(args):
    snap, inp = args
    try:
        return R.probe(snap, inp, SNAPS)
    except Exception as e:      # noqa: BLE001
        return {'error': repr(e), 'input': inp}


def _capture(args):
    h, snap = args
    try:
        return h, R.capture(snap)
    except Exception as e:      # noqa: BLE001
        return h, {'error': repr(e)}


def _script(snap, steps, until=None, extra=('circle', 8)):
    """Apply the inputs in steps (each followed by settling), then keep pressing extra[0] (at most
    extra[1] times) until until(result) holds; returns the last probe result."""
    r = None
    for inp in steps:
        r = R.probe(snap, inp, SNAPS)
        snap = r['snap']
    for _ in range(extra[1]):
        if until is None or until(r):
            break
        r = R.probe(snap, extra[0], SNAPS)
        snap = r['snap']
    return r


# ------------------------------------------------------------------------------------- exploration
def explore(states, roots, ex, max_states):
    mark_leaves(states)
    queue = [h for h in roots if not states[h].get('done') and not states[h].get('external')]
    queue += [h for h, s in states.items() if not s.get('done') and not s.get('external') and not s.get('leaf')
              and h not in queue]
    t0 = time.time()
    while queue and len(states) < max_states:
        batch, queue = queue[:3], queue[3:]
        jobs = [(h, inp) for h in batch for inp in INPUTS if inp not in states[h]['trans']]
        for (h, inp), res in zip(jobs, ex.map(_probe, [(states[h]['snap'], inp) for h, inp in jobs])):
            st = states[h]
            if 'error' in res:
                st['trans'][inp] = {'error': res['error']}
                log('ERROR', h, inp, res['error'])
                continue
            to = res['hash']
            st['trans'][inp] = {k: res.get(k) for k in ('events', 'loads', 'settled', 'frames_to_settle', 'stage')}
            st['trans'][inp]['to'] = to
            if to not in states:
                leaf = is_value_change(st, inp, res)
                states[to] = {'hash': to, 'info': res['info'], 'snap': res['snap'], 'static': res['static'],
                              'external': res['external'], 'trans': {}, 'parent': [h, inp], 'leaf': leaf}
                if not res['external'] and not leaf:
                    queue.append(to)
            log('%5.0fs %s --%s--> %s %s %s' % (time.time() - t0, h, inp, to, res['info'],
                res['external'] or ''))
        for h in batch:
            states[h]['done'] = True
        json.dump(states, open(os.path.join(CACHE, 'states.json'), 'w'))
    return states


def is_value_change(parent, inp, child):
    """In the option pages (menu state 4) left/right/confirm/start that only rewrite a few draws (a value
    and its highlight) change a setting; such states are captured but not expanded, so combinations of
    settings are not enumerated."""
    if inp not in ('left', 'right', 'circle', 'start'):
        return False
    if not (child['info']['scene'] == 0 and parent['info']['scene'] == 0 and
            child['info']['menu_state'] == 4 and parent['info']['menu_state'] == 4):
        return False
    if inp in ('left', 'right'):
        return True
    a = set(json.dumps(x) for x in parent['static'])
    b = set(json.dumps(x) for x in child['static'])
    return len(a ^ b) <= 0.3 * max(len(a), len(b), 1)


def mark_leaves(states):
    """Re-apply is_value_change to states found before (cached exploration)."""
    for h, st in states.items():
        p = st.get('parent')
        if p and p[0] in states and not st.get('leaf') and not st.get('done'):
            if is_value_change(states[p[0]], p[1], st):
                st['leaf'] = True


def root_state(states, res, name):
    h = res['hash']
    if h not in states:
        states[h] = {'hash': h, 'info': res['info'], 'snap': res['snap'], 'static': res['static'],
                     'external': res['external'], 'trans': {}, 'parent': None, 'leaf': False}
    states[h]['root'] = name
    return h


# ------------------------------------------------------------------------------------- assembly
def screen_of(st):
    info = st['info']
    if info['scene'] == 2:
        return 'title'
    return R.MENU_STATES.get(info['menu_state'], 'menu%d' % info['menu_state'])


def name_states(states):
    names = {}
    per = {}
    order = sorted(states, key=lambda h: (screen_of(states[h]), depth(states, h), h))
    for h in order:
        st = states[h]
        if st.get('external'):
            continue
        sc = screen_of(st)
        if sc == 'title':                    # the title is one timed sequence (screens['title'])
            names[h] = 'title'
            continue
        k = per.get(sc, 0)
        per[sc] = k + 1
        names[h] = '%s/%02d' % (sc, k)
    return names


def depth(states, h):
    d = 0
    while states[h].get('parent') and d < 100:
        h = states[h]['parent'][0]
        d += 1
    return d


def sfx_of(events):
    for e in events:
        if e[1] == 'se':
            return R.se_sound(e[2][0])
    return None


def stage_link(loads):
    for p in loads:
        if p.startswith('dat/stage/stage') and p.endswith('.psp'):
            return int(p[len('dat/stage/stage'):len('dat/stage/stage') + 2])
    return None


def assemble(states, caps, title_cap, title_info):
    names = name_states(states)
    names_ext = {}
    out = {'framebuffer': [640, 448],
           'notes': {
               'coordinates': 'display pixels of the 640x448 interlaced frame; the GS draws each field at '
                              '640x224 (XYOFFSET 1728,1936) and every y here is field y * 2',
               'rgba': 'raw GS vertex colour, 128 = 1.0 (0x80); alpha 128 = opaque',
               'blend': 'GS ALPHA: alpha = (Cs-Cd)*As+Cd, add = Cs*As+Cd, *_fix use FIX/128 instead of As, '
                        'none = opaque',
               'tfx': 'modulate: texel * rgba / 128 (colour and, when tcc=1, alpha)',
               'uv': 'texel coordinates in the sheet image (sprite_NNN.png), u0,v0 at rect x0,y0',
               'frames': 'run-length coded: frame i is shown for durations[i] ticks at fps',
               'path': 'path=2 marks primitives sent through VIF1 DIRECT (others came through the GIF channel)',
               'inputs': 'confirm = circle, cancel = cross (Japanese build)',
               'language': 'USA (byte 0x4A6E2E = 1)'},
           'screens': {}, 'transitions': {}, 'sfx': {}, 'links': {}, 'external': {}}
    for h, st in states.items():
        if st.get('external'):
            names_ext[h] = 'external:' + st['external']
    allnames = dict(names, **names_ext)
    # title
    out['screens']['title'] = {
        'name': 'title (DOA2 HARDCORE logo)', 'music': R.bgm_file(title_cap.get('bgm_id')),
        'frames': title_cap['frames'], 'durations': title_cap['durations'], 'fps': 60, 'loop': False,
        'timeout': {'after_frames': title_cap['period'], 'to': 'external:attract_demo'},
        'background_3d': title_cap['background_3d'], 'game_state': {'scene': 2, 'title_state': 1}}
    out['transitions']['title'] = {}
    out['sfx']['title'] = {}
    for inp, t in title_info.items():
        tgt = allnames.get(t['to'])
        if tgt:
            out['transitions']['title'][INPUT_NAMES.get(inp, inp)] = tgt
            s = sfx_of(t['events'])
            if s:
                out['sfx']['title'][INPUT_NAMES.get(inp, inp)] = s
    for h, nm in sorted(names.items(), key=lambda x: x[1]):
        if nm == 'title':
            continue
        st = states[h]
        cap = caps.get(h) or {}
        if 'frames' not in cap:
            continue
        scr = {'name': nm.split('/')[0].replace('_', ' '), 'music': R.bgm_file(cap.get('bgm_id')),
               'bgm_id': cap.get('bgm_id'), 'frames': cap['frames'], 'durations': cap['durations'],
               'fps': 60, 'loop': cap['loop'], 'period': cap['period'],
               'game_state': cap['info'], 'background_3d': cap['background_3d'], 'state_hash': h}
        if st.get('leaf'):
            scr['note'] = 'value-change state (reached with left/right inside an options page); not expanded'
        if st['info']['scene'] == 0 and st['info']['menu_state'] == 0:
            cur = R.Machine().load(st['snap']).u8(R.MODE_CURSOR)
            scr['mode_cursor'] = cur
            scr['name'] = 'mode select: ' + (MODE_ITEMS[cur] if cur < len(MODE_ITEMS) else 'cursor %d' % cur)
        out['screens'][nm] = scr
        tr, sfx = {}, {}
        for inp, t in st['trans'].items():
            if 'to' not in t:
                continue
            tgt = allnames.get(t['to'])
            key = INPUT_NAMES.get(inp, inp)
            if tgt and tgt != nm:
                tr[key] = tgt
            s = sfx_of(t['events'])
            if s:
                sfx[key] = s
            if tgt == 'external:gameplay':
                sn = t.get('stage')
                if sn is None:
                    sn = stage_link(t.get('loads', []))
                if sn is None:          # the stage previewed in 3D is the one the fight loads (checked on 2)
                    sn = stage_link(list(cap.get('background_3d', {})))
                if sn is not None:
                    out['links'][nm] = {'stage': sn}
            bg = [e for e in t['events'] if e[1] == 'bgm']
            if bg:
                tr.setdefault('_music_on_' + key, R.bgm_file(bg[-1][2][0]))
        out['transitions'][nm] = tr
        if sfx:
            out['sfx'][nm] = sfx
    for h, nm in names_ext.items():
        out['external'][nm] = {'reached_from': [allnames.get(states[h]['parent'][0]), states[h]['parent'][1]]
                               if states[h].get('parent') else None}
    return out


def main():
    args = sys.argv[1:]
    jobs = max(1, (os.cpu_count() or 4) - 2)
    max_states = 400
    if '-j' in args:
        jobs = int(args[args.index('-j') + 1])
    if '--max-states' in args:
        max_states = int(args[args.index('--max-states') + 1])
    os.makedirs(SNAPS, exist_ok=True)
    spath = os.path.join(CACHE, 'states.json')
    if '--fresh' in args and os.path.exists(spath):
        os.remove(spath)
    # 1. boot
    title = os.path.join(CACHE, 'title.snap')
    if not os.path.exists(title):
        log('booting')
        R.boot(CACHE, log)
    states = json.load(open(spath)) if os.path.exists(spath) else {}
    meta_path = os.path.join(CACHE, 'meta.json')
    meta = json.load(open(meta_path)) if os.path.exists(meta_path) else {}
    with ProcessPoolExecutor(jobs) as ex:
        # 2. title: logo sequence and START
        if 'title_cap' not in meta:
            log('title sequence')
            meta['title_cap'] = R.capture_sequence(title, lambda i: i['title_state'] != 1)
            json.dump(meta, open(meta_path, 'w'))
        if 'title_trans' not in meta:
            idle = os.path.join(CACHE, 'title_idle.snap')
            if not os.path.exists(idle):
                rr = R.Runner(title)
                for _ in range(120):
                    rr.step()
                rr.M.save(idle)
            res = list(ex.map(_probe, [(idle, inp) for inp in INPUTS]))
            meta['title_trans'] = {r['input']: {'to': r['hash'], 'events': r['events'], 'res': r} for r in res
                                   if 'error' not in r}
            json.dump(meta, open(meta_path, 'w'))
        roots = []
        for inp, t in meta['title_trans'].items():
            r = t['res']
            if r['info']['scene'] == 0 and not r['external']:
                roots.append(root_state(states, r, 'mode_select'))
        mode_root = roots[0]
        # stage select root: SPARRING > SINGLE > character (P1) > character (COM)
        if 'stage_root' not in meta:
            log('reaching stage select')
            r = _script(states[mode_root]['snap'], ['down', 'circle', 'circle'],
                        until=lambda r: r['info']['scene'] == 0 and r['info']['menu_state'] == 2)
            meta['stage_root'] = r
            json.dump(meta, open(meta_path, 'w'))
        if meta['stage_root']['info']['menu_state'] == 2:
            roots.append(root_state(states, meta['stage_root'], 'stage_select'))
        else:
            log('stage select not reached:', meta['stage_root']['info'])
        # 3. explore
        states = explore(states, roots, ex, max_states)
        # 4. capture
        caps_path = os.path.join(CACHE, 'captures.json')
        caps = json.load(open(caps_path)) if os.path.exists(caps_path) else {}
        todo = [(h, s['snap']) for h, s in states.items()
                if not s.get('external') and h not in caps and s['info']['scene'] != 2]
        log('capturing %d states' % len(todo))
        for i, (h, cap) in enumerate(ex.map(_capture, todo)):
            caps[h] = cap
            if i % 8 == 7:
                json.dump(caps, open(caps_path, 'w'))
        json.dump(caps, open(caps_path, 'w'))
    # 5. assemble
    title_info = {k: {'to': v['to'], 'events': v['events']} for k, v in meta['title_trans'].items()}
    menu = assemble(states, caps, meta['title_cap'], title_info)
    path = os.path.join(OUT, 'menu.json')
    json.dump(menu, open(path, 'w'), separators=(',', ':'))
    log('wrote %s: %d screens, %d bytes' % (path, len(menu['screens']), os.path.getsize(path)))
    if '--png' in args:
        pdir = os.path.join(OUT, 'png')
        os.makedirs(pdir, exist_ok=True)
        for nm, scr in menu['screens'].items():
            R.render(scr['frames'][0], os.path.join(pdir, nm.replace('/', '_') + '.png'))
        log('rendered %d PNGs to %s' % (len(menu['screens']), pdir))


if __name__ == '__main__':
    main()
