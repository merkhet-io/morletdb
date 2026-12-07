#!/usr/bin/env python3
"""B10 arms TDB-f and TDB-i (PROTOCOL.md, "Storage and reads"), run in the harness container.

  python tdb.py f a|b       every declared TDB-f member on Set A or Set B (T2): write, settle, size, gate 1, reads
  python tdb.py i           TDB-i on Set B (T2): exact digitizer counts of vibration_1 in int64, B2's TDB-i set

Each member is written, consolidated and vacuumed, measured, checked bit for bit, read (Set A: R1-R3; Set B: R6)
and deleted before the next. L1 arrays are written in blocks of rows and then consolidated into one fragment.
"""
import json
import shutil
import sys
import time
from pathlib import Path

import numpy as np
import tiledb

import b10common as c

WORK = Path("/work/tdb")
TILES = (4096, 32768, 262144)
TDB_F = {"Zstd(19)": ([], 19), "ByteShuffle, Zstd(19)": (["ByteShuffleFilter"], 19),
         "BitShuffle, Zstd(19)": (["BitShuffleFilter"], 19), "XOR, Zstd(19)": (["XORFilter"], 19),
         "ByteShuffle, Zstd(3)": (["ByteShuffleFilter"], 3)}
TDB_I = {"Zstd(19)": [], "Delta, Zstd(19)": ["DeltaFilter"], "DoubleDelta, Zstd(19)": ["DoubleDeltaFilter"],
         "BitWidthReduction, Zstd(19)": ["BitWidthReductionFilter"], "ByteShuffle, Zstd(19)": ["ByteShuffleFilter"]}
BLOCK_ROWS = 64


def filters(names, level):
    return tiledb.FilterList([getattr(tiledb, f)() for f in names] + [tiledb.ZstdFilter(level=level)])


def create_1d(uri, n, tile, fl, dtype=np.float64):
    dom = tiledb.Domain(tiledb.Dim(name="i", domain=(0, n - 1), tile=min(tile, n), dtype=np.uint64))
    tiledb.Array.create(uri, tiledb.ArraySchema(domain=dom, sparse=False,
                                                attrs=[tiledb.Attr(name="v", dtype=dtype, filters=fl)]))


def create_2d(uri, rows, cols, tile, fl):
    dom = tiledb.Domain(tiledb.Dim(name="f", domain=(0, rows - 1), tile=1, dtype=np.uint64),
                        tiledb.Dim(name="i", domain=(0, cols - 1), tile=min(tile, cols), dtype=np.uint64))
    tiledb.Array.create(uri, tiledb.ArraySchema(domain=dom, sparse=False,
                                                attrs=[tiledb.Attr(name="v", dtype=np.float64, filters=fl)]))


def settle(uri):
    tiledb.consolidate(uri)
    tiledb.vacuum(uri)


def sizes(root):
    """Attribute data files (raw samples) against everything else (fragment metadata, schema, commits, array
    metadata), over every array under `root`."""
    raw = meta = 0
    for p in root.rglob("*"):
        if p.is_file():
            if p.parent.parent.name == "__fragments" and p.name.startswith("a") and p.suffix == ".tdb":
                raw += p.stat().st_size
            else:
                meta += p.stat().st_size
    return {"raw": raw, "metadata": meta}


class SetA:
    """Set A: L1 = one 2-D array per channel (acquisition, sample); L2 = one 1-D array per recording."""

    def __init__(self):
        self.m = c.manifest()["set_a"]
        self.acqs = self.m["acquisitions"]
        self.data = {a["k"]: c.load_a(a["k"]) for a in self.acqs}
        self.channels = list(self.m["units"])

    def write(self, root, layout, tile, fl):
        if layout == "L1":
            for ch in self.channels:
                lens = [self.data[a["k"]][ch].size for a in self.acqs]
                uri = str(root / ch)
                create_2d(uri, len(self.acqs), max(lens), tile, fl)
                with tiledb.open(uri, "w") as A:
                    for lo in range(0, len(self.acqs), BLOCK_ROWS):
                        blk = np.zeros((min(BLOCK_ROWS, len(self.acqs) - lo), max(lens)))
                        for j in range(blk.shape[0]):
                            x = self.data[self.acqs[lo + j]["k"]][ch]
                            blk[j, :x.size] = x
                        A[lo:lo + blk.shape[0], 0:max(lens)] = blk
                    A.meta["lengths"] = json.dumps(lens)
                settle(uri)
        else:
            for a in self.acqs:
                for ch in self.channels:
                    x = self.data[a["k"]][ch]
                    uri = str(root / c.rid_a(a, ch))
                    create_1d(uri, x.size, tile, fl)
                    with tiledb.open(uri, "w") as A:
                        A[:] = x
                    settle(uri)

    def opener(self, root, layout):
        arrays = {}

        def read(k, ch, s, e):
            if layout == "L1":
                A = arrays.get(ch) or arrays.setdefault(ch, tiledb.open(str(root / ch)))
                return A[k, s:e]["v"]
            key = c.rid_a(self.acqs[k], ch)
            A = arrays.get(key) or arrays.setdefault(key, tiledb.open(str(root / key)))
            return A[s:e]["v"]
        return read, arrays

    def check_and_read(self, root, layout):
        read, arrays = self.opener(root, layout)
        bad = [c.rid_a(a, ch) for a in self.acqs for ch in self.channels
               if c.sha(read(a["k"], ch, 0, a["channels"][ch]["samples"])) != a["channels"][ch]["sha256"]]
        out = {"gate1_mismatches": bad}
        for name, spec in c.read_plan(self.acqs).items():
            times = []
            for k, s in spec["pairs"]:
                ts, got = c.timed_reps(lambda: [read(k, ch, s, s + spec["length"]) for ch in spec["channels"]])
                assert all(np.array_equal(g.view("u8"), self.data[k][ch][s:s + spec["length"]].view("u8"))
                           for g, ch in zip(got, spec["channels"]))
                times += ts
            out[name] = c.pcts(times)
        for A in arrays.values():
            A.close()
        return out


class SetB:
    """Set B at T2: L1 = one 2-D array (file, sample); L2 = one 1-D array per file."""

    def __init__(self):
        self.files = c.manifest()["set_b"]["files"]
        self.stems = {f["stem"]: f for f in self.files}
        self.maxlen = max(f["samples"] for f in self.files)
        self.data = {f["i"]: c.load_b(f["i"]) for f in self.files}   # in memory first: file reading is not timed

    def write(self, root, layout, tile, fl):
        if layout == "L1":
            uri = str(root / "vibration_1")
            create_2d(uri, len(self.files), self.maxlen, tile, fl)
            with tiledb.open(uri, "w") as A:
                for lo in range(0, len(self.files), BLOCK_ROWS):
                    part = self.files[lo:lo + BLOCK_ROWS]
                    blk = np.zeros((len(part), self.maxlen))
                    for j, f in enumerate(part):
                        x = self.data[f["i"]]
                        blk[j, :x.size] = x
                    A[lo:lo + len(part), 0:self.maxlen] = blk
                A.meta["lengths"] = json.dumps([f["samples"] for f in self.files])
            settle(uri)
        else:
            for f in self.files:
                x = self.data[f["i"]]
                uri = str(root / c.rid_b(f))
                create_1d(uri, x.size, tile, fl)
                with tiledb.open(uri, "w") as A:
                    A[:] = x
                settle(uri)

    def check_and_read(self, root, layout):
        arrays = {}

        def read(stem, s, e):
            if layout == "L1":
                A = arrays.get("L1") or arrays.setdefault("L1", tiledb.open(str(root / "vibration_1")))
                return A[self.stems[stem]["i"], s:e]["v"]
            A = arrays.get(stem) or arrays.setdefault(stem, tiledb.open(str(root / stem)))
            return A[s:e]["v"]
        bad = [f["stem"] for f in self.files if c.sha(read(f["stem"], 0, f["samples"])) != f["sha256"]]
        for A in list(arrays.values()):
            A.close()
        arrays.clear()
        ref = json.loads((c.RESULTS / "msrv_search_t2.json").read_text())["arms"]["M-exact"]["F0"]["results"]
        times = []
        for rows in ref:
            ts, got = c.timed_reps(lambda: [read(r[0], r[1], r[1] + 4096) for r in rows])
            for g, r in zip(got, rows):
                assert np.array_equal(g.view("u8"), self.data[self.stems[r[0]]["i"]][r[1]:r[1] + 4096].view("u8"))
            times += ts
        for A in arrays.values():
            A.close()
        return {"gate1_mismatches": bad, "R6": c.pcts(times)}


def run_f(which, start=0, stop=None):
    """Members in declared order; `start` resumes after members already saved, `stop` ends early (one member per
    process when memory has to be returned between members)."""
    ds = SetA() if which == "a" else SetB()
    out = {"set": which, "tiledb_py": tiledb.__version__, "tiledb_core": ".".join(map(str, tiledb.libtiledb.version())),
           "members": []}
    if start:
        out = json.loads((c.RESULTS / f"tdb_f_{which}.json").read_text())
        out["members"] = out["members"][:start]
    members = [(lay, tile, name) for lay in ("L1", "L2") for tile in TILES for name in TDB_F]
    for layout, tile, name in members[start:stop]:
        fs, level = TDB_F[name]
        root = WORK / f"f_{which}"
        shutil.rmtree(root, ignore_errors=True)
        root.mkdir(parents=True)
        h0 = c.host_load()
        t = time.perf_counter()
        ds.write(root, layout, tile, filters(fs, level))
        load_s = time.perf_counter() - t
        r = {"layout": layout, "tile": tile, "filters": name, "load_s": load_s, **sizes(root),
             "host_start": h0}
        r.update(ds.check_and_read(root, layout))
        r["host_end"] = c.host_load()
        out["members"].append(r)
        print(json.dumps({k: v for k, v in r.items() if not k.startswith("host")}), flush=True)
        c.save(f"tdb_f_{which}.json", out)
        shutil.rmtree(root, ignore_errors=True)


def run_i():
    files = c.manifest()["set_b"]["files"]
    q = 100 / 32768
    data = {f["i"]: c.load_b(f["i"]) for f in files}
    out = {"tiledb_py": tiledb.__version__, "layout": "L2", "tile": 4096, "members": []}
    for name, fs in TDB_I.items():
        root = WORK / "i_b"
        shutil.rmtree(root, ignore_errors=True)
        root.mkdir(parents=True)
        t, bad = 0.0, []
        for f in files:
            x = data[f["i"]]
            ints = np.rint(x / q).astype(np.int64)
            if not np.array_equal((ints * q).view("u8"), x.view("u8")):
                raise SystemExit(f"{f['stem']}: vibration_1 is not an exact multiple of 100/32768")
            uri = str(root / f["stem"])
            t0 = time.perf_counter()
            create_1d(uri, ints.size, 4096, filters(fs, 19), dtype=np.int64)
            with tiledb.open(uri, "w") as A:
                A[:] = ints
            settle(uri)
            t += time.perf_counter() - t0
            with tiledb.open(uri) as A:
                if not np.array_equal(A[:]["v"], ints):
                    bad.append(f["stem"])
        r = {"filters": name, "load_s": t, **sizes(root), "gate1_mismatches": bad}
        out["members"].append(r)
        print(json.dumps(r), flush=True)
        c.save("tdb_i_b.json", out)
        shutil.rmtree(root, ignore_errors=True)


if __name__ == "__main__":
    if sys.argv[1] == "f":
        run_f(sys.argv[2], *map(int, sys.argv[3:5]))
    else:
        run_i()
