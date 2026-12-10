#!/usr/bin/env python3
"""Tables the Gameplay tab needs next to the emulator (docs/formats/game.md):

    python3 -I tools/gen_game_meta.py        # -> work/game/game.json

  paths   host file table of the executable (index -> path under work/files), the index the game's
          IOP file commands use
  bgm     BGM id (bgm_play 0x2B51F8) -> music file stem (sound/*.int -> out/music/<stem>.ogg)
  se      SE id (se_play 0x2B68A8) -> {bank, index (Vagi), layers}: out/audio/bank/<bank>/<bank>_NNN.ogg
  banks   per sound bank: program -> [[note lo, note hi, [Vagi]]] for the sound-queue note-ons
  bones   bone names in the order of the per-player bone matrix arrays (0x4A2D50 + player * 0x5C0)
"""
import json
import os
import sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..'))
sys.path.insert(0, os.path.join(ROOT, 'docs', 'formats'))
import menu_ref as R     # noqa: E402

BONES = ["chest", "head", "pelvis", "foot_L", "forearm_L", "hand_L", "thigh_L", "shin_L", "upperarm_L", "foot_R",
         "forearm_R", "hand_R", "thigh_R", "shin_R", "upperarm_R", "eye_L", "eye_R", "wing1_L", "wing2_L", "wing3_L",
         "wing1_R", "wing2_R", "wing3_R"]


def banks():
    """sound/<bank>.hd -> per program: [[note lo, note hi, [Vagi, ...]], ...] (Vagi = sample index of the
    converted bank, out/audio/bank/<bank>/<bank>_NNN.ogg)."""
    out = {}
    sdir = os.path.join(ROOT, 'work', 'files', 'sound')
    for f in sorted(os.listdir(sdir)):
        if not f.endswith('.hd'):
            continue
        try:
            progs, sset, smpl = R.hd_programs(os.path.join(sdir, f))
        except Exception:      # noqa: BLE001
            continue
        out[f[:-3]] = [[[lo, hi, sorted(set(smpl[x] for x in sset[ss] if x < len(smpl) and smpl[x] is not None))]
                        for ss, lo, hi in prog if ss < len(sset)] for prog in progs]
    return out


def main():
    out = os.path.join(ROOT, 'work', 'game')
    os.makedirs(out, exist_ok=True)
    meta = {
        'paths': R.PATHS,
        'bgm': {i: R.bgm_file(i) for i in range(47) if R.bgm_file(i)},
        'se': {i: s for i in range(79) for s in [R.se_sound(i)] if s['index'] is not None},
        'bones': BONES,
        'banks': banks(),
    }
    json.dump(meta, open(os.path.join(out, 'game.json'), 'w'))
    print('wrote', os.path.join(out, 'game.json'), len(meta['paths']), 'paths', len(meta['bgm']), 'bgm', len(meta['se']), 'se')


if __name__ == '__main__':
    main()
