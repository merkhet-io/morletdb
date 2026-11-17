"""B9.2 diagnosis (development diagnostic, decides nothing): A-B-B-A interleaved passes of a harness binary.

usage: abba.py OUT.jsonl BLOCKS PASSES_PER_RUN FILE A_BIN B_BIN [LOADMAX] [MAXWAIT_S] [-- ARGS...]

Each block is A B B A; each run is PASSES separate processes of `BIN speed 1 FILE` (or `BIN ARGS... FILE` after
`--`). Before each pass it waits until the 1-minute load is below LOADMAX (default 3.0) and no build, test or
benchmark process uses more than 5% CPU, at most MAXWAIT_S (default 600) seconds, then runs anyway; the load,
the wait and whether the bound was met are recorded with every pass. No nice or taskpolicy.
"""
import hashlib
import json
import os
import subprocess
import sys
import time

argv = sys.argv[1:]
extra = None
if '--' in argv:
    extra = argv[argv.index('--') + 1:]
    argv = argv[:argv.index('--')]
out, blocks, passes, f, a, b = argv[0], int(argv[1]), int(argv[2]), argv[3], argv[4], argv[5]
loadmax = float(argv[6]) if len(argv) > 6 else 3.0
maxwait = float(argv[7]) if len(argv) > 7 else 600.0


def sha(p):
    with open(p, 'rb') as fh:
        return hashlib.sha256(fh.read()).hexdigest()


bins = {'A': (a, sha(a)), 'B': (b, sha(b))}
NAMES = ('cargo', 'rustc', 'clang', 'kani', 'cbmc', 'b9codec', 'b8codec', 'b92tool', 'ld', 'cc1')


def load1():
    return float(subprocess.check_output(['sysctl', '-n', 'vm.loadavg']).split()[1])


def busy():
    hits = []
    for line in subprocess.check_output(['ps', '-Ao', 'pcpu=,comm=']).decode().splitlines():
        line = line.strip()
        if not line:
            continue
        pc, comm = line.split(None, 1)
        base = os.path.basename(comm)
        if (base in NAMES or base.startswith('fuzz_') or 'fuzz' in base) and float(pc) > 5:
            hits.append(f'{base}:{pc}')
    return hits


with open(out, 'a') as fo:
    run = 0
    for blk in range(blocks):
        for arm in 'ABBA':
            run += 1
            for p in range(passes):
                t0 = time.time()
                while True:
                    l, bz = load1(), busy()
                    if (l < loadmax and not bz) or time.time() - t0 > maxwait:
                        break
                    time.sleep(5)
                waited = time.time() - t0
                start = time.strftime('%Y-%m-%dT%H:%M:%S%z')
                cmd = [bins[arm][0]] + (extra if extra is not None else ['speed', '1']) + [f]
                r = subprocess.run(cmd, capture_output=True, text=True, check=True)
                rec = {'block': blk + 1, 'run': run, 'arm': arm, 'pass': p, 'binary_sha256': bins[arm][1],
                       'start': start, 'load1': l, 'waited_s': round(waited, 1), 'busy_before': bz,
                       'load_ok': l < loadmax, 'busy_after': busy(), 'result': json.loads(r.stdout)}
                fo.write(json.dumps(rec) + '\n')
                fo.flush()
