"""Byte identity of a fix against the B9 baseline (B9.2 diagnosis): for each FILE, `b9codec hash FILE` with the
baseline binary and with the fix binary (every chunk of the four configurations is also decoded and compared by
`to_bits`), compared with each other and with B9's recorded macOS/arm64 baseline hashes where they exist.

usage: hash_check.py OUT.jsonl BASELINE_BIN FIX_BIN RECORDED.jsonl[,RECORDED.jsonl...] FILE...
"""
import hashlib
import json
import os
import subprocess
import sys

out, base, fix, recorded = sys.argv[1:5]
files = sys.argv[5:]
rec = {}
for fn in recorded.split(','):
    for line in open(fn):
        r = json.loads(line)
        if r.get('platform') == 'macos-arm64' and r.get('arm') == 'baseline':
            rec[r['hash']['file']] = r['hash']
CONFIGS = ('G1', 'G1+6', 'G21', 'G21+6')


def sha(p):
    with open(p, 'rb') as fh:
        return hashlib.sha256(fh.read()).hexdigest()


bad = 0
with open(out, 'w') as fo:
    fo.write(json.dumps({'baseline_bin': base, 'baseline_sha256': sha(base), 'fix_bin': fix,
                         'fix_sha256': sha(fix)}) + '\n')
    for f in files:
        h = {arm: json.loads(subprocess.check_output([b, 'hash', f])) for arm, b in (('baseline', base), ('fix', fix))}
        name = '/'.join(f.split('/')[-3:])
        row = {'input': name, 'input_sha256': sha(f), 'chunks': h['fix']['chunks'], 'samples': h['fix']['samples']}
        for c in CONFIGS:
            a, b = h['baseline'][c]['sha256'], h['fix'][c]['sha256']
            r = rec.get(f, {}).get(c, {}).get('sha256')
            ok = a == b and (r is None or r == b)
            bad += not ok
            row[c] = {'fix': b, 'baseline': a, 'b9_recorded_baseline': r, 'equal': ok}
        fo.write(json.dumps(row) + '\n')
        print(name, row['chunks'], ' '.join(f"{c}:{'=' if row[c]['equal'] else 'DIFF'}"
                                            f"{'(rec)' if row[c]['b9_recorded_baseline'] else ''}" for c in CONFIGS),
              flush=True)
print('differences:', bad)
sys.exit(1 if bad else 0)
