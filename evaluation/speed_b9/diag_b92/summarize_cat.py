"""Summarise abba.py records of `b92tool decode 1 CONFIG FILE` (development diagnostic, decides nothing).

usage: summarize_cat.py FILE.jsonl [GROUP]

Per category (GROUP=window bins LPC orders by kernel window P = 8, 16, 24, 32; GROUP=order keeps each order),
the best (smallest) and the median summed decode time of each arm over all its passes, in ns per sample, and
B/A as a speed ratio (A time / B time). Also the total.
"""
import collections
import json
import statistics
import sys

fn = sys.argv[1]
group = sys.argv[2] if len(sys.argv) > 2 else 'window'
recs = [json.loads(l) for l in open(fn)]


def cat(k):
    p = k.split('/')
    if group == 'window' and len(p) > 2 and p[2].startswith('lpc'):
        p[2] = f'lpcP{8 * ((int(p[2][3:]) + 7) // 8)}'
    return '/'.join(p[:3])


best = collections.defaultdict(dict)
allt = collections.defaultdict(lambda: collections.defaultdict(list))
samples = {}
for r in recs:
    res = r['result']
    per = collections.defaultdict(float)
    cnt = collections.Counter()
    for k, v in res['per'].items():
        per[cat(k)] += v['s']
        cnt[cat(k)] += v['samples']
    samples.update(cnt)
    per['TOTAL'] = res['decode_s']
    samples['TOTAL'] = res['samples']
    for k, t in per.items():
        b = best[k]
        b[r['arm']] = min(b.get(r['arm'], 1e9), t)
        allt[k][r['arm']].append(t)
loads = [r['load1'] for r in recs]
print(f'{fn}: {len(recs)} passes, load1 {min(loads):.2f}-{max(loads):.2f}, file {recs[0]["result"]["file"].split("/")[-1]} '
      f'config {recs[0]["result"]["config"]}')
for k in sorted(best, key=lambda k: -samples[k]):
    a, b = best[k].get('A'), best[k].get('B')
    n = samples[k]
    ma, mb = (statistics.median(allt[k][x]) for x in 'AB')
    print(f'  {k:16s} {n:>8d} samples  best: A {a / n * 1e9:6.3f} B {b / n * 1e9:6.3f} ns/sample, ratio {a / b:.4f}; '
          f'median: A {ma / n * 1e9:6.3f} B {mb / n * 1e9:6.3f}, ratio {ma / mb:.4f}')
