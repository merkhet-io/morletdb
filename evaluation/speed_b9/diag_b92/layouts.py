"""G21 chunk codings per input (development diagnostic): runs `b92tool layout` on each FILE and prints the counts
grouped by version / correction mode / index predictor (LPC orders binned by the kernel's window P = 8, 16, 24, 32).

usage: layouts.py B92TOOL FILE...
"""
import collections
import json
import subprocess
import sys

tool = sys.argv[1]
for f in sys.argv[2:]:
    d = json.loads(subprocess.check_output([tool, 'layout', f]))
    agg = collections.Counter()
    for k, v in d['G21'].items():
        p = k.split('/')
        if len(p) > 2 and p[2].startswith('lpc'):
            order = int(p[2][3:])
            p[2] = f'lpcP{8 * ((order + 7) // 8)}'
        agg['/'.join(p[:3])] += v
    print(f.split('/')[-1], d['chunks'], dict(sorted(agg.items(), key=lambda x: -x[1])))
