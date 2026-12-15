#!/usr/bin/env python3
"""B10 analysis (PROTOCOL.md "Measures" and "Expectations and decision rules"): reads results/*.json and prints
the tables for RESULTS.md. Run on the host: B10_STAGE=<stage> python3 analyze.py > results/summary.md
"""
import json
import os
from pathlib import Path

R = Path(__file__).resolve().parent / "results"
TIERS, FILTERS = ("t0", "t1", "t2"), ("F0", "F1", "F2")


def j(name):
    return json.loads((R / name).read_text())


def mb(b):
    return f"{b / 1e6:,.1f}"


def lat(d):
    return f"{d['p50_ms']:.2f} / {d['p95_ms']:.2f}"


def smaller(a, b):
    """B3's rule: a statement only when the difference is at least 10%."""
    if a <= 0.9 * b:
        return "smaller"
    if b <= 0.9 * a:
        return "larger"
    return "within 10%"


def faster(a, b):
    """a, b: latency dicts; faster only if >= 10% in both p50 and p95."""
    if a["p50_ms"] <= 0.9 * b["p50_ms"] and a["p95_ms"] <= 0.9 * b["p95_ms"]:
        return "faster"
    if b["p50_ms"] <= 0.9 * a["p50_ms"] and b["p95_ms"] <= 0.9 * a["p95_ms"]:
        return "slower"
    return "no claim"


def sample_counts():
    """Samples per set, from the stage manifest (path in B10_STAGE), or results/sample_counts.json without it."""
    if not os.environ.get("B10_STAGE"):
        d = j("sample_counts.json")
        return {"a": d["a"], "b": d["b"]}
    m = json.loads((Path(os.environ["B10_STAGE"]) / "manifest.json").read_text())
    a = sum(ch["samples"] for acq in m["set_a"]["acquisitions"] for ch in acq["channels"].values())
    return {"a": a, "b": sum(f["samples"] for f in m["set_b"]["files"])}


out = []
p = out.append

# ---------------- A. storage ----------------
sa, sb = j("msrv_storage_a.json"), j("msrv_storage_b_t2.json")
emb = j("memb_storage.json")
ta, tb = j("tdb_f_a.json")["members"], j("tdb_f_b.json")["members"]
counts = sample_counts()


def srv(st, prefix):
    rel = {r["name"]: r for r in st["relations"]}
    ch = rel[f"{prefix}_chunks"]
    # msrv.py's `toast` is pg_total_relation_size of the TOAST table: only its heap holds samples
    # (results/msrv_toast_indexes.json, measured on the settled database after the run)
    ti = json.loads((R / "msrv_toast_indexes.json").read_text())[f"{prefix}_chunks"]
    if ti["toast_total"] != ch["toast"]:
        raise SystemExit("TOAST correction does not belong to this storage snapshot")
    raw = ch["heap"] + ti["toast_heap"]
    # the TOAST table's index and its free-space/visibility maps are metadata
    meta = ch["indexes"] + (ch["toast"] - ti["toast_heap"]) + rel[prefix]["heap"] + rel[prefix]["indexes"]
    out = {"raw": raw, "meta": meta}
    if f"{prefix}_envelopes" in rel and rel[f"{prefix}_envelopes"]["heap"] > 8192:
        e = rel[f"{prefix}_envelopes"]
        out["envelopes"] = e["heap"] + e["toast"] + e["indexes"]
        pr = rel.get(f"{prefix}_probes_4096")
        if pr:
            hnsw = next(i["bytes"] for i in st["indexes"] if i["name"] == f"{prefix}_probes_4096_v_idx")
            out["probes_table"] = pr["heap"] + pr["toast"] + pr["indexes"] - hnsw
            out["hnsw"] = hnsw
    return out


def embs(name):
    objs = {o["name"]: o for o in emb[name]["objects"]}
    raw = objs["chunks"]["bytes"]
    return {"raw": raw, "meta": emb[name]["file_bytes"] - raw, "file": emb[name]["file_bytes"]}


p("## A. Storage\n")
for set_, s_srv, s_emb, tmem in (("a", srv(sa, "a"), embs("a"), ta), ("b", srv(sb, "b"), embs("b"), tb)):
    n = counts[set_]
    canon = 8 * n
    p(f"### Set {set_.upper()} ({n:,} samples, canonical float64 {mb(canon)} MB)\n")
    p("| Arm | Raw MB | Raw ratio to float64 | Metadata + indexes MB | Samples + metadata MB (no search structures) |")
    p("|---|---:|---:|---:|---:|")
    p(f"| M-srv | {mb(s_srv['raw'])} | {s_srv['raw'] / canon:.3f} | {mb(s_srv['meta'])} | {mb(s_srv['raw'] + s_srv['meta'])} |")
    p(f"| M-emb | {mb(s_emb['raw'])} | {s_emb['raw'] / canon:.3f} | {mb(s_emb['meta'])} | {mb(s_emb['file'])} |")
    best = min(tmem, key=lambda m: m["raw"])
    bestt = min(tmem, key=lambda m: m["raw"] + m["metadata"])
    for lab, m in (("TDB-f best raw", best), ("TDB-f best total", bestt)):
        p(f"| {lab} ({m['layout']}, tile {m['tile']}, {m['filters']}) | {mb(m['raw'])} | {m['raw'] / canon:.3f} | "
          f"{mb(m['metadata'])} | {mb(m['raw'] + m['metadata'])} |")
    p("")
    p(f"M-srv raw against TDB-f best raw: {smaller(s_srv['raw'], best['raw'])} "
      f"({s_srv['raw'] / best['raw'] - 1:+.1%}). M-emb raw against TDB-f best raw: "
      f"{smaller(s_emb['raw'], best['raw'])} ({s_emb['raw'] / best['raw'] - 1:+.1%}).\n")
    p("<details><summary>Every TDB-f member</summary>\n")
    p("| Layout | Tile | Filters | Raw MB | Metadata MB | Load s | Gate 1 |")
    p("|---|---:|---|---:|---:|---:|---|")
    for m in tmem:
        p(f"| {m['layout']} | {m['tile']} | {m['filters']} | {mb(m['raw'])} | {mb(m['metadata'])} | {m['load_s']:.1f} | "
          f"{'pass' if not m['gate1_mismatches'] else 'FAIL'} |")
    p("\n</details>\n")
    if set_ == "b":
        exp = j("retr_export_t2.json")
        ann = j("retr_ann_t2.json")["indexes"]
        p("Set B search structures at T2:\n")
        p("| Structure | MB |")
        p("|---|---:|")
        p(f"| MorletDB envelope table + indexes | {mb(s_srv['envelopes'])} |")
        p(f"| MorletDB probe table (without HNSW) | {mb(s_srv['probes_table'])} |")
        p(f"| MorletDB HNSW index | {mb(s_srv['hnsw'])} |")
        p(f"| TileDB envelope array ({exp['filter']}) | {mb(exp['env_array_bytes'])} |")
        for k, v in ann.items():
            p(f"| TileDB-Vector-Search {k} | {mb(v['bytes'])} |")
        p(f"\nWAL after settling (not in totals): {mb(sb['wal_bytes'])} MB.\n")

# ---------------- B. build times ----------------
p("## B. Build times (one run each)\n")
la, lb = j("msrv_load_a.json"), {t: j(f"msrv_load_b_{t}.json") for t in TIERS}
ml = j("memb_load.json")
p("| What | Seconds |")
p("|---|---:|")
p(f"| M-srv load Set A | {la['load_s']:.1f} |")
for t in TIERS:
    p(f"| M-srv load Set B {t} (+{lb[t]['files_added']} files) | {lb[t]['load_s']:.1f} |")
    p(f"| M-srv envelope build {t} ({lb[t]['windows_built']:,} windows) | {lb[t]['envelope_build_s']:.1f} |")
p(f"| M-srv probe enable (t0) | {lb['t0']['probe_enable_s']:.1f} |")
p(f"| M-emb load Set A | {ml['load_a_s']:.1f} |")
p(f"| M-emb load Set B | {ml['load_b_s']:.1f} |")
for set_, tmem in (("A", ta), ("B", tb)):
    f = min(tmem, key=lambda m: m["load_s"])
    p(f"| TDB-f fastest load Set {set_} ({f['layout']}, {f['tile']}, {f['filters']}) | {f['load_s']:.1f} |")
for t in TIERS:
    e = j(f"retr_export_{t}.json")
    ix = j(f"retr_ann_{t}.json")["indexes"]
    p(f"| TileDB envelope array write {t} | {e['write_s']:.1f} |")
    for k, v in ix.items():
        p(f"| TileDB-Vector-Search {k} build {t} | {v['build_s']:.1f} |")
p("")

# ---------------- C. reads ----------------
p("## C. Interval reads (ms, p50 / p95)\n")
ra, me = j("msrv_reads_a.json"), j("memb_reads.json")
r6 = j("msrv_r6.json")["R6"]
p("| Arm | R1 | R2 | R3 | R6 |")
p("|---|---|---|---|---|")
p(f"| M-srv (client container) | {lat(ra['R1'])} | {lat(ra['R2'])} | {lat(ra['R3'])} | {lat(r6)} |")
p(f"| M-emb | {lat(me['R1'])} | {lat(me['R2'])} | {lat(me['R3'])} | {lat(me['R6'])} |")
bestA = {r: min(ta, key=lambda m: m[r]["p95_ms"]) for r in ("R1", "R2", "R3")}
bestB = min(tb, key=lambda m: m["R6"]["p95_ms"])
p(f"| TDB-f best per read | {lat(bestA['R1']['R1'])} | {lat(bestA['R2']['R2'])} | {lat(bestA['R3']['R3'])} | "
  f"{lat(bestB['R6'])} |")
p("")
for r in ("R1", "R2", "R3"):
    m = bestA[r]
    p(f"- {r}: best TDB-f member {m['layout']}, tile {m['tile']}, {m['filters']}. M-emb against it: "
      f"{faster(me[r], m[r])}; M-srv against it: {faster(ra[r], m[r])}.")
p(f"- R6: best TDB-f member {bestB['layout']}, tile {bestB['tile']}, {bestB['filters']}. M-emb against it: "
  f"{faster(me['R6'], bestB['R6'])}; M-srv against it: {faster(r6, bestB['R6'])}.\n")

# ---------------- D. retrieval ----------------
p("## D. Retrieval\n")
ms = {t: j(f"msrv_search_{t}.json")["arms"] for t in TIERS}
te = {t: j(f"retr_exact_{t}.json")["members"] for t in TIERS}
ta_ = {t: j(f"retr_ann_{t}.json")["members"] for t in TIERS}
p("### Exhaustive (ms, p50 / p95; all equal M-exact's top 10 unless marked)\n")
p("| Tier | Filter | M-exact | M-screen | T-exact 1 thread | T-exact 3 threads | T-exact 8 threads |")
p("|---|---|---|---|---|---|---|")
x2 = []
for t in TIERS:
    for f in FILTERS:
        row = [lat(ms[t]["M-exact"][f]["latency"]),
               lat(ms[t]["M-screen"][f]["latency"]) + ("" if ms[t]["M-screen"][f]["equal_to_exact"] else " (≠)")]
        for th in ("threads=1", "threads=3", "threads=8"):
            v = te[t][th][f]
            row.append(lat(v["latency"]) + ("" if v["gate4_equal_to_m_exact"] else " (≠)"))
            x2.append(v["latency"]["p95_ms"] <= 2 * ms[t]["M-exact"][f]["latency"]["p95_ms"])
        p(f"| {t} | {f} | " + " | ".join(row) + " |")
p("")


def matched(members, level):
    """members: {name: {flt: {...}}}; fastest by p95 reaching recall >= level, per filter."""
    best = {}
    for name, v in members.items():
        for f, r in v.items():
            if r["recall_at_10"] >= level:
                if f not in best or r["latency"]["p95_ms"] < best[f][1]["latency"]["p95_ms"]:
                    best[f] = (name, r)
    return best


p("### At matched recall (fastest member by p95 reaching recall@10 ≥ level)\n")
p("| Tier | Filter | Level | MorletDB member | MorletDB p50 / p95 | TileDB member | TileDB p50 / p95 | MorletDB against TileDB |")
p("|---|---|---|---|---|---|---|---|")
for t in TIERS:
    mm = {k: v for k, v in ms[t].items()}
    tm = {**{f"T-exact {k}": {f: {**r, "recall_at_10": 1.0 if r["gate4_equal_to_m_exact"] else r["recall_at_10"]}
                                 for f, r in v.items()} for k, v in te[t].items()},
          **{f"T-ann {k}": v for k, v in ta_[t].items()}}
    for level in (0.95, 0.99):
        bm, bt = matched(mm, level), matched(tm, level)
        for f in FILTERS:
            a, b = bm.get(f), bt.get(f)
            cmp_ = faster(a[1]["latency"], b[1]["latency"]) if a and b else "n/a"
            p(f"| {t} | {f} | {level} | {a[0] if a else 'never'} | {lat(a[1]['latency']) if a else '—'} | "
              f"{b[0] if b else 'never'} | {lat(b[1]['latency']) if b else '—'} | {cmp_} |")
p("")
p("### Approximate arms: recall@10 and latency at T2\n")
p("| Arm | F0 recall | F0 p50 / p95 | F1 recall | F1 p50 / p95 | F2 recall | F2 p50 / p95 |")
p("|---|---:|---|---:|---|---:|---|")
for arm in ("M-probe-50", "M-probe-200"):
    v = ms["t2"][arm]
    p(f"| {arm} | " + " | ".join(f"{v[f]['recall_at_10']:.3f} | {lat(v[f]['latency'])}" for f in FILTERS) + " |")
for name, v in ta_["t2"].items():
    p(f"| T-ann {name} | " + " | ".join(f"{v[f]['recall_at_10']:.3f} | {lat(v[f]['latency'])}" for f in FILTERS) + " |")
p("")

# ---------------- expectations ----------------
p("## Expectations\n")
best_b = min(tb, key=lambda m: m["raw"])
x1 = srv(sb, "b")["raw"] <= best_b["raw"]
p(f"- **X1** (M-srv raw ≤ TDB-f best raw on Set B): {'met' if x1 else 'not met'} "
  f"({mb(srv(sb, 'b')['raw'])} MB against {mb(best_b['raw'])} MB).")
p(f"- **X2** (T-exact p95 within 2× M-exact p95 at every tier, filter and thread count): "
  f"{'met' if all(x2) else 'not met'} ({sum(x2)}/{len(x2)} cells).")
f0_t = any(v["F0"]["recall_at_10"] >= 0.95 for v in ta_["t2"].values())
f0_m = any(ms["t2"][a]["F0"]["recall_at_10"] >= 0.95 for a in ("M-probe-50", "M-probe-200"))
p(f"- **X3** (some T-ann and some M-probe member reach recall@10 ≥ 0.95 at T2/F0): "
  f"{'met' if f0_t and f0_m else 'not met'} (T-ann: {'yes' if f0_t else 'no'}, M-probe: {'yes' if f0_m else 'no'}).")
print("\n".join(out))
