#!/usr/bin/env python3
"""B10 arm M-srv and the M retrieval arms (PROTOCOL.md), run in the client container against the MorletDB server.

  python msrv.py setup | load-a | load-b TIER | ranks | reads-a | search TIER | r6 | storage NAME
"""
import json
import os
import sys
import time

import numpy as np
import psycopg
from psycopg.types.json import Jsonb

import morletdb
import b10common as c

DSN = os.environ.get("B10_DSN", "host=b10-morletdb user=morlet dbname=morlet")
A, B = "public.a", "public.b"


def client(autocommit=False):
    """The SDK client. It commits only as a context manager, so writers commit explicitly (one transaction per
    recording, inside the timed region) and readers use autocommit, so no transaction stays open while timing."""
    return morletdb.Client.connect(DSN, autocommit=autocommit)


def conn():
    return psycopg.connect(DSN, autocommit=True)


def setup():
    with conn() as k:
        k.execute("CREATE EXTENSION IF NOT EXISTS pg_morlet")
        k.execute("CREATE EXTENSION IF NOT EXISTS vector")
        versions = dict(k.execute("SELECT extname, extversion FROM pg_extension").fetchall())
        info = {"extensions": versions, "server": k.execute("SHOW server_version").fetchone()[0],
                "collation": k.execute("SELECT datcollate FROM pg_database WHERE datname = current_database()").fetchone()[0],
                "settings": dict(k.execute("SELECT name, setting FROM pg_settings WHERE name IN ('shared_buffers', "
                                           "'max_parallel_workers_per_gather', 'synchronous_commit', 'work_mem', "
                                           "'effective_cache_size', 'jit')").fetchall())}
    cl = client()
    cl.create_collection(A, searchable=False)
    cl.create_collection(B, searchable=True)
    cl.connection.commit()
    cl.connection.close()
    c.save("msrv_setup.json", info)
    print(json.dumps(info))


def load_a():
    m = c.manifest()["set_a"]
    data = {a["k"]: c.load_a(a["k"]) for a in m["acquisitions"]}   # in memory first: file reading is not timed
    cl = client()
    t = time.perf_counter()
    for a in m["acquisitions"]:
        for ch, x in data[a["k"]].items():
            cl.ingest(A, c.rid_a(a, ch), x, sample_rate_hz=m["rates"][ch], channel=ch, unit=m["units"][ch],
                      start_time=a["start_ns"], sample_quantum=m["quantum"][ch], search_window=None,
                      metadata={"acquisition": a["acquisition"], "condition": a["condition"], "bearing": a["bearing"]})
            cl.connection.commit()
    c.save("msrv_load_a.json", {"load_s": time.perf_counter() - t, "recordings": 7 * len(m["acquisitions"])})


def load_b(tier):
    """Append the files that complete `tier`, build their envelopes, and at T0 enable probe search."""
    mb = c.manifest()["set_b"]
    cl = client()
    with conn() as k:
        have = {r for (r,) in k.execute("SELECT recording_id FROM public.b")}
    todo = [f for f in mb["files"] if c.in_tier(f, tier) and c.rid_b(f) not in have]
    data = {f["i"]: c.load_b(f["i"]) for f in todo}
    res = {"tier": tier, "files_added": len(todo), "load_host_start": c.host_load()}
    t = time.perf_counter()
    for f in todo:
        cl.ingest(B, c.rid_b(f), data[f["i"]], sample_rate_hz=mb["rate"], channel=mb["channel"], unit=mb["unit"],
                  sample_quantum=mb["quantum"], search_window=None,
                  metadata={"condition": f["condition"], "bearing": f["bearing"], "file": f["i"],
                            **{k2: v for k2, v in f["tiers"].items()}})
        cl.connection.commit()
    res["load_s"] = time.perf_counter() - t
    del data
    t = time.perf_counter()
    built = 0
    for f in todo:
        built += cl.build_search_index(B, c.rid_b(f), window=c.WINDOW, stride=c.STRIDE)
        cl.connection.commit()
    res["envelope_build_s"], res["windows_built"] = time.perf_counter() - t, built
    if tier == "t0":
        with conn() as k:
            t = time.perf_counter()
            k.execute("SELECT morlet_enable_envelope_probes(%s::regclass, %s)", (B, c.WINDOW))
            res["probe_enable_s"] = time.perf_counter() - t
    with conn() as k:
        res["windows_total"] = k.execute("SELECT count(*) FROM public.b_envelopes WHERE window_size = %s",
                                         (c.WINDOW,)).fetchone()[0]
        res["probe_rows"] = k.execute("SELECT count(*) FROM public.b_probes_4096").fetchone()[0]
        res["probe_backlog"] = k.execute("SELECT * FROM morlet_collection_status(%s::regclass)", (B,)).fetchall()
    res["load_host_end"] = c.host_load()
    c.save(f"msrv_load_b_{tier}.json", res)
    print(json.dumps({k2: v for k2, v in res.items() if k2 != "probe_backlog"}, default=str))


def ranks():
    """Recording order under the server's collation, for the T arms' tie order."""
    with conn() as k:
        ids = [r for (r,) in k.execute("SELECT recording_id FROM public.b ORDER BY recording_id")]
    c.save("ranks_b.json", ids)


def check_set_a(rd):
    """Gate 1 for Set A: every channel of every acquisition read back in full, bit for bit."""
    m = c.manifest()["set_a"]
    bad = []
    for a in m["acquisitions"]:
        for ch, spec in a["channels"].items():
            n = spec["samples"]
            x = np.concatenate([rd(a, ch, s, min(s + 32768, n)) for s in range(0, n, 32768)])
            if c.sha(x) != spec["sha256"] or not np.array_equal(np.signbit(x), np.signbit(x)):
                bad.append(c.rid_a(a, ch))
    return bad


def reads_a():
    m = c.manifest()["set_a"]
    acqs = {a["k"]: a for a in m["acquisitions"]}
    cl = client(autocommit=True)
    rd = lambda a, ch, s, e: cl.read(A, c.rid_a(a, ch), s, e).samples
    res = {"gate1_mismatches": check_set_a(rd), "host_start": c.host_load()}
    for name, spec in c.read_plan(m["acquisitions"]).items():
        times = []
        for k, s in spec["pairs"]:
            a = acqs[k]
            ts, out = c.timed_reps(lambda: [cl.read(A, c.rid_a(a, ch), s, s + spec["length"]).samples
                                            for ch in spec["channels"]])
            want = c.load_a(k)
            assert all(np.array_equal(o.view("u8"), want[ch][s:s + spec["length"]].view("u8"))
                       for o, ch in zip(out, spec["channels"]))
            times += ts
        res[name] = c.pcts(times)
    res["host_end"] = c.host_load()
    c.save("msrv_reads_a.json", res)
    print(json.dumps(res))


def check_set_b(cl):
    mb = c.manifest()["set_b"]
    bad = []
    for f in mb["files"]:
        n = f["samples"]
        x = np.concatenate([cl.read(B, c.rid_b(f), s, min(s + 32768, n)).samples for s in range(0, n, 32768)])
        if c.sha(x) != f["sha256"]:
            bad.append(c.rid_b(f))
    return bad


SEARCH = ("SELECT recording_id, start_sample, distance FROM morlet_search_envelope_interval(%s::regclass, %s, %s, %s, "
          "%s, 10, 0.075, true, true, 1000000)")
PROBE = ("SELECT recording_id, start_sample, distance FROM morlet_search_envelope_probes(%s::regclass, %s, %s, %s, "
         "%s, 10, 0.075, true, true, %s)")


def search(tier):
    """M-exact (screen off), M-screen (release default) and M-probe (per_probe 50, 200) for every query and filter
    level: every query once untimed, then once timed (PROTOCOL.md "D")."""
    mb = c.manifest()["set_b"]
    files = {f["i"]: f for f in mb["files"]}
    qs = c.queries()
    res = {"tier": tier, "host_start": c.host_load(), "arms": {}}
    arms = {"M-exact": ("off", SEARCH, None), "M-screen": ("on", SEARCH, None),
            "M-probe-50": ("on", PROBE, 50), "M-probe-200": ("on", PROBE, 200)}
    with conn() as k:
        if tier == "t0":
            res["gate_check"] = "first tier"
        for arm, (screen, sql, per) in arms.items():
            k.execute(f"SET morlet.exact_screen = {screen}")
            out = {}
            for flt, cond in c.FILTERS.items():
                fcond = {**cond, tier: True}
                rows, times = [], []
                for q in qs:
                    args = (B, c.rid_b(files[q["i"]]), q["start"], q["start"] + c.WINDOW, Jsonb(fcond))
                    args = args + ((per,) if per else ())
                    k.execute(sql, args).fetchall()
                    t = time.perf_counter()
                    r = k.execute(sql, args).fetchall()
                    times.append(time.perf_counter() - t)
                    rows.append([[a, int(b), float(d)] for a, b, d in r])
                out[flt] = {"latency": c.pcts(times), "times_s": times, "results": rows}
            res["arms"][arm] = out
            print(arm, {f: v["latency"] for f, v in out.items()}, flush=True)
        k.execute("RESET morlet.exact_screen")
    ref = res["arms"]["M-exact"]
    for arm, out in res["arms"].items():
        for flt, v in out.items():
            rec = [len({(a, s) for a, s, _ in got} & {(a, s) for a, s, _ in want}) / max(1, len(want))
                   for got, want in zip(v["results"], ref[flt]["results"])]
            v["recall_at_10"] = float(np.mean(rec))
            v["recall_min"] = float(np.min(rec))
            v["equal_to_exact"] = all([(a, s) for a, s, _ in g] == [(a, s) for a, s, _ in w]
                                      for g, w in zip(v["results"], ref[flt]["results"]))
    res["host_end"] = c.host_load()
    c.save(f"msrv_search_{tier}.json", res)


def r6():
    """R6 match fetch: per query, the 10 intervals of M-exact's top 10 at T2/F0 in one statement."""
    ref = json.loads((c.RESULTS / "msrv_search_t2.json").read_text())["arms"]["M-exact"]["F0"]["results"]
    mb = {f["stem"]: f for f in c.manifest()["set_b"]["files"]}
    sql = ("SELECT morlet_read_interval_raw(%s::regclass, t.r, t.s, t.s + 4096) FROM unnest(%s::text[], %s::bigint[]) "
           "WITH ORDINALITY AS t(r, s, o) ORDER BY t.o")
    times = []
    with conn() as k:
        for rows in ref:
            ids, starts = [r[0] for r in rows], [r[1] for r in rows]
            fn = lambda: k.execute(sql, (B, ids, starts), binary=True).fetchall()
            ts, out = c.timed_reps(fn)
            for (raw,), rid, s in zip(out, ids, starts):
                assert np.array_equal(np.frombuffer(raw, "<u8"), c.load_b(mb[rid]["i"])[s:s + 4096].view("u8"))
            times += ts
    c.save("msrv_r6.json", {"R6": c.pcts(times), "queries": len(ref)})


def storage(name):
    """Settled sizes (CHECKPOINT; VACUUM (ANALYZE)) of every relation in public, heap, TOAST and indexes, and WAL."""
    with conn() as k:
        k.execute("VACUUM (ANALYZE)")
        k.execute("CHECKPOINT")
        rels = k.execute("""SELECT c.relname, c.relkind, pg_relation_size(c.oid),
                                   coalesce(pg_total_relation_size(c.reltoastrelid), 0),
                                   pg_indexes_size(c.oid)
                            FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
                            WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p')""").fetchall()
        idx = k.execute("""SELECT i.relname, t.relname, pg_relation_size(i.oid) FROM pg_index x
                           JOIN pg_class i ON i.oid = x.indexrelid JOIN pg_class t ON t.oid = x.indrelid
                           JOIN pg_namespace n ON n.oid = t.relnamespace WHERE n.nspname = 'public'""").fetchall()
        wal = k.execute("SELECT coalesce(sum(size), 0) FROM pg_ls_waldir()").fetchone()[0]
        db = k.execute("SELECT pg_database_size(current_database())").fetchone()[0]
    out = {"relations": [{"name": r[0], "heap": r[2], "toast": r[3], "indexes": r[4]} for r in rels],
           "indexes": [{"name": i[0], "table": i[1], "bytes": i[2]} for i in idx], "wal_bytes": int(wal),
           "database_bytes": db}
    c.save(f"msrv_storage_{name}.json", out)
    print(json.dumps(out))


def gate_b():
    bad = check_set_b(client(autocommit=True))
    c.save("msrv_gate1_b.json", {"mismatches": bad})
    print("Set B gate 1 mismatches:", len(bad))


if __name__ == "__main__":
    cmd, *args = sys.argv[1:]
    {"setup": setup, "load-a": load_a, "load-b": load_b, "ranks": ranks, "reads-a": reads_a, "search": search,
     "r6": r6, "storage": storage, "gate-b": gate_b}[cmd](*args)
