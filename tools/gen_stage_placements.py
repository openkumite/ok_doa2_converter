#!/usr/bin/env python3
"""Run the game's own stage code (docs/formats/stage_objects_ref.py, an EE emulator) for every
stage and write work/stage_placements/stageNN.json, which `doa2conv convert -p stage` uses to build
each stage in its normal state: which chunks are drawn and with which transform.

Usage: python3 -I tools/gen_stage_placements.py [-j JOBS] [STAGE ...]
"""
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..'))
REF = os.path.join(ROOT, 'docs', 'formats', 'stage_objects_ref.py')
OUT = os.path.join(ROOT, 'work', 'stage_placements')


def run(n):
    path = os.path.join(OUT, 'stage%02d.json' % n)
    r = subprocess.run([sys.executable, '-I', REF, str(n), '--no-alt', '--quiet', '--out', os.path.join(OUT, 'obj'), '--json', path],
                       capture_output=True, text=True, cwd=ROOT)
    tail = (r.stdout.strip().splitlines() or [''])[-1]
    return n, r.returncode, tail if r.returncode == 0 else (r.stderr.strip().splitlines() or ['?'])[-1]


def main():
    args = sys.argv[1:]
    jobs = os.cpu_count() or 4
    if '-j' in args:
        i = args.index('-j')
        jobs = int(args[i + 1])
        del args[i:i + 2]
    stages = [int(a) for a in args] or list(range(46))
    os.makedirs(OUT, exist_ok=True)
    bad = 0
    with ThreadPoolExecutor(jobs) as ex:
        for n, rc, msg in ex.map(run, stages):
            print('stage%02d %s %s' % (n, 'ok ' if rc == 0 else 'ERR', msg), flush=True)
            bad += rc != 0
    sys.exit(1 if bad else 0)


if __name__ == '__main__':
    main()
