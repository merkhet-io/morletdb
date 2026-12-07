#!/usr/bin/env python3
"""B10 retrieval arms T-exact and T-ann, and gates 2-4 (PROTOCOL.md), run in the harness container.

  python retr.py export TIER     envelopes from the MorletDB server into TileDB arrays; gates 2 and 3
  python retr.py exact TIER      T-exact (threads 1, 3, 8); gate 4 against M-exact
  python retr.py ann TIER        T-ann: TileDB-Vector-Search IVF_FLAT and VAMANA, stage 1 + exact re-ranking

The envelope array stores each window's stored form (`xc-envelope-f16-v1`: version byte + binary16 values) as a
row of bytes, as MorletDB stores it, so the scorer reads TileDB's output without conversion.
"""
import json
import os
import shutil
import sys
import time
from pathlib import Path

import numpy as np
import psycopg
import tiledb

import b10common as c

DSN = os.environ.get("B10_DSN", "host=b10-morletdb user=morlet dbname=morlet")
WORK = Path("/work/retr")
ENV_FILTERS = {"Zstd(19)": [], "Delta, Zstd(19)": ["DeltaFilter"], "DoubleDelta, Zstd(19)": ["DoubleDeltaFilter"],
               "BitWidthReduction, Zstd(19)": ["BitWidthReductionFilter"], "ByteShuffle, Zstd(19)": ["ByteShuffleFilter"]}
THREADS = (1, 3, 8)
IVF_NPROBE, VAMANA_L, KPRIME, K_MAX = (8, 32, 128), (50, 200), (100, 300, 1000), 10000


def fl(names):
    return tiledb.FilterList([getattr(tiledb, f)() for f in names] + [tiledb.ZstdFilter(level=19)])


def write_env(uri, env, filt):
    n, w = env.shape
    dom = tiledb.Domain(tiledb.Dim(name="w", domain=(0, n - 1), tile=min(1024, n), dtype=np.uint64),
                        tiledb.Dim(name="b", domain=(0, w - 1), tile=w, dtype=np.uint64))
    tiledb.Array.create(uri, tiledb.ArraySchema(domain=dom, sparse=False, cell_order="row-major",
                                                tile_order="row-major",
                                                attrs=[tiledb.Attr(name="e", dtype=np.uint8, filters=fl(filt))]))
    with tiledb.open(uri, "w") as A:
        A[:, :] = env
    tiledb.consolidate(uri)
    tiledb.vacuum(uri)


def dir_bytes(p):
    return sum(f.stat().st_size for f in Path(p).rglob("*") if f.is_file())


def windows_meta(tier):
    """Rows in (recording_id, start) order as the server returns them; per row the recording index and start."""
    w = json.loads((WORK / tier / "windows.json").read_text())
    return w["names"], np.asarray(w["rec"], dtype=np.int64), np.asarray(w["start"], dtype=np.int64)


def export(tier):
    out_dir = WORK / tier
    shutil.rmtree(out_dir, ignore_errors=True)
    out_dir.mkdir(parents=True)
    res = {"tier": tier, "host_start": c.host_load()}
    t = time.perf_counter()
    with psycopg.connect(DSN) as k:
        rows = k.execute("SELECT recording_id, start_sample, envelope FROM public.b_envelopes WHERE window_size = %s "
                         "ORDER BY recording_id, start_sample", (c.WINDOW,), binary=True).fetchall()
    res["export_s"] = time.perf_counter() - t
    names = sorted({r[0] for r in rows}, key=lambda x: x)       # index space only; order comes from ranks_b.json
    ix = {n: i for i, n in enumerate(names)}
    width = len(rows[0][2])
    env = np.empty((len(rows), width), dtype=np.uint8)
    for j, r in enumerate(rows):
        env[j] = np.frombuffer(r[2], dtype=np.uint8)
    rec = [ix[r[0]] for r in rows]
    start = [int(r[1]) for r in rows]
    (out_dir / "windows.json").write_text(json.dumps({"names": names, "rec": rec, "start": start}))
    res["windows"], res["width"] = len(rows), width
    # the envelope filter: the smallest of the declared set, chosen at T0 and kept for T1 and T2
    choice_file = WORK / "env_filter.json"
    if tier == "t0":
        trial = {}
        for name, f in ENV_FILTERS.items():
            uri = str(out_dir / f"trial_{len(trial)}")
            write_env(uri, env, f)
            trial[name] = dir_bytes(uri)
            shutil.rmtree(uri)
        best = min(trial, key=trial.get)
        choice_file.write_text(json.dumps({"filter": best, "trial_bytes": trial}))
        res["filter_trial_bytes"] = trial
    best = json.loads(choice_file.read_text())["filter"]
    t = time.perf_counter()
    write_env(str(out_dir / "env"), env, ENV_FILTERS[best])
    res["write_s"], res["filter"] = time.perf_counter() - t, best
    res["env_array_bytes"] = dir_bytes(out_dir / "env")
    # gate 2: TileDB returns the server's bytes; recomputed envelopes equal the stored ones
    with tiledb.open(str(out_dir / "env")) as A:
        back = A[:, :]["e"]
    res["gate2_tiledb_equal"] = bool(np.array_equal(back, env))
    sc = c.Scorer()
    files = {f["stem"]: f for f in c.manifest()["set_b"]["files"]}
    rng = np.random.default_rng(20261206)
    pick = rng.choice(len(rows), min(1000, len(rows)), replace=False)
    bad = 0
    for j in pick:
        x = c.load_b(files[names[rec[j]]]["i"])[start[j]:start[j] + c.WINDOW]
        bad += sc.encode(x) != env[j].tobytes()
    res["gate2_recompute_mismatches"] = int(bad)
    # gate 3: the shim's distance equals morlet_envelope_distance bit for bit; its query envelope equals SQL's
    qs = c.queries()
    bad_d = bad_q = 0
    lag = int(np.floor(c.LAG_FRACTION * (width - 1) // 2))
    with psycopg.connect(DSN) as k:
        for n in range(1000):
            q = qs[int(rng.integers(len(qs)))]
            j = int(rng.integers(len(rows)))
            x = c.load_b(q["i"])[q["start"]:q["start"] + c.WINDOW]
            qe = sc.envelope(x)
            sql_env = np.asarray(k.execute("SELECT morlet_envelope(%s::float8[])", (x.tolist(),)).fetchone()[0])
            bad_q += not np.array_equal(sql_env.view("u8"), qe.view("u8"))
            lag = int(np.floor(c.LAG_FRACTION * qe.size))
            d_sql = k.execute("SELECT morlet_envelope_distance(%s::float8[], %s::bytea, %s)",
                              (qe.tolist(), env[j].tobytes(), lag)).fetchone()[0]
            d = sc.score(qe, env[j:j + 1])[0]
            bad_d += np.float64(d_sql).view("u8") != np.float64(d).view("u8")
    res["gate3_distance_mismatches"], res["gate3_query_envelope_mismatches"] = int(bad_d), int(bad_q)
    res["host_end"] = c.host_load()
    c.save(f"retr_export_{tier}.json", res)
    print(json.dumps(res))


def context(tier):
    names, rec, start = windows_meta(tier)
    order = json.loads((c.RESULTS / "ranks_b.json").read_text())
    pos = {n: i for i, n in enumerate(order)}
    rank = np.asarray([pos[n] for n in names], dtype=np.int64)
    files = {f["stem"]: f for f in c.manifest()["set_b"]["files"]}
    elig = {}
    for flt in c.FILTERS:
        ok_rec = np.asarray([c.eligible(files[n], flt) for n in names])
        mask = ok_rec[rec]
        idx = np.flatnonzero(mask)
        # contiguous row ranges (rows are sorted by recording), inclusive bounds for TileDB multi_index
        brk = np.flatnonzero(np.diff(idx) != 1)
        lo = np.concatenate([[idx[0]], idx[brk + 1]])
        hi = np.concatenate([idx[brk], [idx[-1]]])
        elig[flt] = {"mask": mask, "idx": idx, "ranges": [slice(int(a), int(b)) for a, b in zip(lo, hi)]}
    qs = []
    for q in c.queries():
        f = next(v for v in files.values() if v["i"] == q["i"])
        qs.append((names.index(f["stem"]), q["start"], c.load_b(q["i"])[q["start"]:q["start"] + c.WINDOW]))
    ref = json.loads((c.RESULTS / f"msrv_search_{tier}.json").read_text())["arms"]["M-exact"]
    return names, rec, start, rank, elig, qs, ref


def recall(got, want):
    return len({tuple(g) for g in got} & {(w[0], w[1]) for w in want}) / max(1, len(want))


def exact(tier):
    names, rec, start, rank, elig, qs, ref = context(tier)
    sc = c.Scorer()
    res = {"tier": tier, "host_start": c.host_load(), "members": {}}
    A = tiledb.open(str(WORK / tier / "env"))
    for th in THREADS:
        mem = {}
        for flt in c.FILTERS:
            e = elig[flt]
            times, results = [], []
            for qi, (src, s0, x) in enumerate(qs):
                def run():
                    qe = sc.envelope(x)
                    stored = A.multi_index[e["ranges"], :]["e"]
                    d = sc.score(qe, stored, threads=th)
                    return c.rank_suppress(d, rec[e["idx"]], start[e["idx"]], names, rank, src, s0)
                run()
                t = time.perf_counter()
                got = run()
                times.append(time.perf_counter() - t)
                results.append([[r, int(s)] for r, s in got])
            want = ref[flt]["results"]
            mem[flt] = {"latency": c.pcts(times), "times_s": times, "results": results,
                        "gate4_equal_to_m_exact": all([tuple(g) for g in a] == [(w[0], w[1]) for w in b]
                                                      for a, b in zip(results, want)),
                        "recall_at_10": float(np.mean([recall(a, b) for a, b in zip(results, want)]))}
        res["members"][f"threads={th}"] = mem
        print(th, {f: (v["latency"], v["gate4_equal_to_m_exact"]) for f, v in mem.items()}, flush=True)
    A.close()
    res["host_end"] = c.host_load()
    c.save(f"retr_exact_{tier}.json", res)


def ann(tier):
    import tiledb.vector_search as vs
    names, rec, start, rank, elig, qs, ref = context(tier)
    sc = c.Scorer()
    A = tiledb.open(str(WORK / tier / "env"))
    env = A[:, :]["e"]
    m = (env.shape[1] - 1) // 2
    vecs = sc.decode_f32(env, m)
    res = {"tier": tier, "vector_search": getattr(vs, "__version__", None), "host_start": c.host_load(),
           "indexes": {}, "members": {}}
    idx_root = WORK / tier / "vs"
    shutil.rmtree(idx_root, ignore_errors=True)
    indexes = {}
    for kind in ("IVF_FLAT", "VAMANA"):
        uri = str(idx_root / kind)
        t = time.perf_counter()
        indexes[kind] = vs.ingestion.ingest(index_type=kind, index_uri=uri, input_vectors=vecs,
                                            external_ids=np.arange(len(vecs), dtype=np.uint64))
        res["indexes"][kind] = {"build_s": time.perf_counter() - t, "bytes": dir_bytes(uri)}
        print(kind, res["indexes"][kind], flush=True)
    del vecs

    def stage1(kind, p, kp, qe32):
        if kind == "IVF_FLAT":
            d, ids = indexes[kind].query(qe32[None, :], k=kp, nprobe=p)
        else:
            d, ids = indexes[kind].query(qe32[None, :], k=kp, l_search=max(p, kp))
        return ids[0][ids[0] != np.iinfo(np.uint64).max].astype(np.int64)

    members = [("IVF_FLAT", p) for p in IVF_NPROBE] + [("VAMANA", l) for l in VAMANA_L]
    for kind, p in members:
        for kp in KPRIME:
            key = f"{kind} {'nprobe' if kind == 'IVF_FLAT' else 'L'}={p} K'={kp}"
            mem = {}
            for flt in c.FILTERS:
                mask = elig[flt]["mask"]
                times, results, kused = [], [], []
                for src, s0, x in qs:
                    def run():
                        qe = sc.envelope(x)
                        qe32 = qe.astype(np.float32)
                        k_cur = kp
                        while True:
                            ids = stage1(kind, p, k_cur, qe32)
                            ok = ids[mask[ids]]
                            ok = ok[~((rec[ok] == src) & (start[ok] < s0 + c.WINDOW) & (start[ok] + c.WINDOW > s0))]
                            if len(ok) >= c.TOP or k_cur >= K_MAX:
                                break
                            k_cur = min(K_MAX, k_cur * 2)
                        ok = np.sort(ok)
                        stored = A.multi_index[[slice(int(i), int(i)) for i in ok], :]["e"] if len(ok) else env[:0]
                        d = sc.score(qe, stored) if len(ok) else np.empty(0)
                        return c.rank_suppress(d, rec[ok], start[ok], names, rank, src, s0), k_cur
                    run()
                    t = time.perf_counter()
                    got, k_cur = run()
                    times.append(time.perf_counter() - t)
                    results.append([[r, int(s)] for r, s in got])
                    kused.append(k_cur)
                want = ref[flt]["results"]
                rc = [recall(a, b) for a, b in zip(results, want)]
                mem[flt] = {"latency": c.pcts(times), "times_s": times, "results": results,
                            "recall_at_10": float(np.mean(rc)), "recall_min": float(np.min(rc)),
                            "k_prime_used_max": int(max(kused)), "k_prime_enlarged": int(sum(k > kp for k in kused))}
            res["members"][key] = mem
            print(key, {f: (round(v["recall_at_10"], 3), v["latency"]["p50_ms"]) for f, v in mem.items()}, flush=True)
            c.save(f"retr_ann_{tier}.json", res)
    A.close()
    res["host_end"] = c.host_load()
    c.save(f"retr_ann_{tier}.json", res)


if __name__ == "__main__":
    {"export": export, "exact": exact, "ann": ann}[sys.argv[1]](sys.argv[2])
