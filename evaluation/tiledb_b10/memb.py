#!/usr/bin/env python3
"""B10 arm M-emb (PROTOCOL.md): MorletDB's embedded edition (SDK 0.1.0b8 wheel, file format 2, durability FULL),
run in the harness container. Storage and reads only.

  python memb.py load | reads | storage        (reads covers R1-R3 and R6)
"""
import json
import os
import sqlite3
import sys
import time

import numpy as np

import morletdb
import b10common as c

DIR = os.environ.get("B10_EMB", "/work/emb")
PATHS = {"a": f"{DIR}/a.morlet", "b": f"{DIR}/b.morlet"}     # one file per set, so storage is per set


def load():
    os.makedirs(DIR, exist_ok=True)
    for p in PATHS.values():
        for s in ("", "-wal", "-shm"):
            if os.path.exists(p + s):
                os.remove(p + s)
    m = c.manifest()
    ma, mb = m["set_a"], m["set_b"]
    res = {"host_start": c.host_load()}
    st = morletdb.open(PATHS["a"], "full")
    res["format"] = st.format_version
    data = {a["k"]: c.load_a(a["k"]) for a in ma["acquisitions"]}
    t = time.perf_counter()
    for a in ma["acquisitions"]:
        for ch, x in data[a["k"]].items():
            st.ingest(c.rid_a(a, ch), x, sample_rate_hz=ma["rates"][ch], channel=ch, unit=ma["units"][ch],
                      start_time=a["start_ns"], sample_quantum=ma["quantum"][ch],
                      metadata={"set": "a", "acquisition": a["acquisition"], "condition": a["condition"],
                                "bearing": a["bearing"]})
    res["load_a_s"] = time.perf_counter() - t
    st.close()
    del data
    st = morletdb.open(PATHS["b"], "full")
    t_b, n = 0.0, 0
    for lo in range(0, len(mb["files"]), 310):           # Set B in eight batches in memory (file reading untimed)
        part = mb["files"][lo:lo + 310]
        data = {f["i"]: c.load_b(f["i"]) for f in part}
        t = time.perf_counter()
        for f in part:
            st.ingest(c.rid_b(f), data[f["i"]], sample_rate_hz=mb["rate"], channel=mb["channel"], unit=mb["unit"],
                      sample_quantum=mb["quantum"],
                      metadata={"set": "b", "condition": f["condition"], "bearing": f["bearing"], "file": f["i"]})
        t_b += time.perf_counter() - t
        n += len(part)
    res["load_b_s"], res["files_b"] = t_b, n
    st.close()
    res["host_end"] = c.host_load()
    c.save("memb_load.json", res)
    print(json.dumps(res))


def gate1(sa, st):
    m = c.manifest()
    bad = []
    for a in m["set_a"]["acquisitions"]:
        for ch, spec in a["channels"].items():
            n = spec["samples"]
            x = np.concatenate([sa.read(c.rid_a(a, ch), s, min(s + 32768, n)).samples for s in range(0, n, 32768)])
            if c.sha(x) != spec["sha256"]:
                bad.append(c.rid_a(a, ch))
    for f in m["set_b"]["files"]:
        n = f["samples"]
        x = np.concatenate([st.read(c.rid_b(f), s, min(s + 32768, n)).samples for s in range(0, n, 32768)])
        if c.sha(x) != f["sha256"]:
            bad.append(c.rid_b(f))
    return bad


def reads():
    ma = c.manifest()["set_a"]
    acqs = {a["k"]: a for a in ma["acquisitions"]}
    sa, st = morletdb.open(PATHS["a"], "full"), morletdb.open(PATHS["b"], "full")
    res = {"gate1_mismatches": gate1(sa, st), "host_start": c.host_load()}

    def rd(rid, s, e):        # split at 32,768 samples: a mistaken limit (the SDK's is 16,777,216); see RESULTS.md
        return np.concatenate([sa.read(rid, a, min(a + 32768, e)).samples for a in range(s, e, 32768)])
    for name, spec in c.read_plan(ma["acquisitions"]).items():
        times = []
        for k, s in spec["pairs"]:
            a = acqs[k]
            ts, out = c.timed_reps(lambda: [rd(c.rid_a(a, ch), s, s + spec["length"]) for ch in spec["channels"]])
            want = c.load_a(k)
            assert all(np.array_equal(o.view("u8"), want[ch][s:s + spec["length"]].view("u8"))
                       for o, ch in zip(out, spec["channels"]))
            times += ts
        res[name] = c.pcts(times)
    ref = json.loads((c.RESULTS / "msrv_search_t2.json").read_text())["arms"]["M-exact"]["F0"]["results"]
    stems = {f["stem"]: f for f in c.manifest()["set_b"]["files"]}
    times = []
    for rows in ref:
        ts, out = c.timed_reps(lambda: [st.read(r[0], r[1], r[1] + 4096).samples for r in rows])
        for o, r in zip(out, rows):
            assert np.array_equal(o.view("u8"), c.load_b(stems[r[0]]["i"])[r[1]:r[1] + 4096].view("u8"))
        times += ts
    res["R6"] = c.pcts(times)
    sa.close()
    st.close()
    res["host_end"] = c.host_load()
    c.save("memb_reads.json", res)
    print(json.dumps(res))


def storage():
    """Per set: file bytes after a checkpoint, and bytes per table and index (SQLite dbstat)."""
    out = {}
    for name, p in PATHS.items():
        morletdb.open(p, "full").close()
        k = sqlite3.connect(p)
        k.execute("PRAGMA wal_checkpoint(TRUNCATE)")
        try:
            rows = k.execute("SELECT name, sum(pgsize) FROM dbstat GROUP BY name").fetchall()
        except sqlite3.OperationalError as e:
            rows = [("dbstat unavailable", str(e))]
        kinds = dict(k.execute("SELECT name, type FROM sqlite_master").fetchall())
        k.close()
        out[name] = {"file_bytes": os.path.getsize(p),
                     "wal_bytes": os.path.getsize(p + "-wal") if os.path.exists(p + "-wal") else 0,
                     "objects": [{"name": n, "bytes": b, "type": kinds.get(n)} for n, b in rows]}
    c.save("memb_storage.json", out)
    print(json.dumps(out))


if __name__ == "__main__":
    {"load": load, "reads": reads, "storage": storage}[sys.argv[1]]()
