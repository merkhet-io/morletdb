"""Summarise abba.py records (development diagnostic, decides nothing).

usage: summarize.py FILE.jsonl [OP] [CONFIGS...]

Per configuration: section 7's statistics applied per block (run = best of its passes, commit = best of its runs,
ratio = B / A), plus the ratio of the median run speeds, the pair ratios, the median of all pass speeds per arm,
and each arm's pass speeds. Also the load range of the passes.
"""
import json
import statistics as st
import sys

fn = sys.argv[1]
op = sys.argv[2] if len(sys.argv) > 2 else 'decode'
recs = [json.loads(l) for l in open(fn)]
configs = sys.argv[3:] or [c for c in ('G1', 'G1+6', 'G21', 'G21+6') if c in recs[0]['result']]
loads = [r['load1'] for r in recs]
print(f'{fn}: {len(recs)} passes, load1 {min(loads):.2f}-{max(loads):.2f} '
      f'(median {st.median(loads):.2f}), {sum(not r["load_ok"] for r in recs)} passes started at load >= bound')
key = f'{op}_msamples_s'
for c in configs:
    blocks = sorted({r['block'] for r in recs})
    allp = {'A': [], 'B': []}
    for b in blocks:
        runs = {}
        for r in recs:
            if r['block'] != b:
                continue
            runs.setdefault((r['run'], r['arm']), []).append(r['result'][c][key])
            allp[r['arm']].append(r['result'][c][key])
        order = sorted(runs)
        best = {k: max(v) for k, v in runs.items()}
        a = [best[k] for k in order if k[1] == 'A']
        bb = [best[k] for k in order if k[1] == 'B']
        # runs per block: A B B A -> pairs (B1/A1, B2/A2)
        pairs = [bb[0] / a[0], bb[1] / a[1]]
        print(f'  {c} {op} block {b}: A best {max(a):.3f} B best {max(bb):.3f} ratio {max(bb) / max(a):.4f} '
              f'median-run ratio {st.median(bb) / st.median(a):.4f} pairs {", ".join(f"{p:.4f}" for p in pairs)}')
    ma, mb = st.median(allp['A']), st.median(allp['B'])
    print(f'  {c} {op} all passes: A median {ma:.3f} (min {min(allp["A"]):.3f} max {max(allp["A"]):.3f}), '
          f'B median {mb:.3f} (min {min(allp["B"]):.3f} max {max(allp["B"]):.3f}), median ratio {mb / ma:.4f}, '
          f'best ratio {max(allp["B"]) / max(allp["A"]):.4f}')
