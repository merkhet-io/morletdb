"""B10 shared helpers (run inside the harness and client containers): staged data, manifests, plans, timing,
the scorer shim, and the exclusion and suppression rules of `morlet_search_envelope_interval`."""
import ctypes
import hashlib
import json
import os
import time
from pathlib import Path

import numpy as np

STAGE = Path(os.environ.get("B10_STAGE", "/stage"))
RESULTS = Path(os.environ.get("B10_RESULTS", "/results"))
WINDOW, STRIDE, LAG_FRACTION, TOP = 4096, 2048, 0.075, 10
TIERS = ("t0", "t1", "t2")
FILTERS = {"F0": {}, "F1": {"condition": "N15_M07_F10"}, "F2": {"bearing": "K001"}}


def manifest():
    return json.loads((STAGE / "manifest.json").read_text())


def queries():
    return json.loads((STAGE / "queries.json").read_text())["queries"]


def sha(x):
    return hashlib.sha256(np.ascontiguousarray(x, dtype="<f8").tobytes()).hexdigest()


def load_b(i):
    return np.load(STAGE / "b" / f"{i}.npy")


def load_a(k):
    with np.load(STAGE / "a" / f"{k}.npz") as z:
        return {c: z[c] for c in z.files}


def rid_b(f):
    """Set B recording ID: the file stem (vibration_1 is the only channel)."""
    return f["stem"]


def rid_a(acq, channel):
    """Set A recording ID, as B3's: `<acquisition>.<channel>`."""
    return f"{acq['acquisition']}.{channel}"


def in_tier(f, tier):
    return f["tiers"][tier]


def eligible(f, flt):
    return all(f[k] == v for k, v in FILTERS[flt].items())


def windows_of(n):
    return range(0, n - WINDOW + 1, STRIDE)


def read_plan(acqs, seed=20261102):
    """B3's read plan (tsdb_b3/common.py read_plan), R1-R3: the same draws in the same order, on Set A."""
    rng = np.random.default_rng(seed)
    n_of = lambda a: a["channels"]["vibration_1"]["samples"]

    def pairs(length, count, pool):
        out = []
        for _ in range(count):
            a = acqs[int(rng.choice(pool))]
            out.append((a["k"], int(rng.integers(0, n_of(a) - length))))
        return out
    allk = list(range(len(acqs)))
    return {"R1": {"length": 4096, "channels": ["vibration_1"], "pairs": pairs(4096, 20, allk)},
            "R2": {"length": 128000, "channels": ["vibration_1"], "pairs": pairs(128000, 20, allk)},
            "R3": {"length": 64000, "channels": ["vibration_1", "phase_current_1", "phase_current_2"],
                   "pairs": pairs(64000, 20, allk)}}


def pcts(xs):
    xs = np.asarray(xs, dtype=float)
    return {"n": int(xs.size), "p50_ms": round(float(np.percentile(xs, 50)) * 1000, 3),
            "p95_ms": round(float(np.percentile(xs, 95)) * 1000, 3), "max_ms": round(float(xs.max()) * 1000, 3)}


def timed_reps(fn, reps=50):
    """One untimed run, then `reps` timed runs (PROTOCOL.md "C", warm cache). Returns (seconds list, result)."""
    out = fn()
    ts = []
    for _ in range(reps):
        t = time.perf_counter()
        out = fn()
        ts.append(time.perf_counter() - t)
    return ts, out


def host_load():
    try:
        return os.getloadavg()
    except OSError:
        return None


def save(name, obj):
    RESULTS.mkdir(parents=True, exist_ok=True)
    (RESULTS / name).write_text(json.dumps(obj, indent=1, default=str))


class Scorer:
    """The scorer shim (scorer/src/lib.rs): morlet-core's envelope, stored encoding and distance."""

    def __init__(self, path=os.environ.get("B10_SCORER", "/opt/b10/libb10_scorer.so")):
        L = ctypes.CDLL(path)
        L.b10_envelope.restype = L.b10_encode.restype = ctypes.c_ssize_t
        L.b10_score.restype = ctypes.c_int
        P = ctypes.c_void_p
        L.b10_envelope.argtypes = [P, ctypes.c_size_t, P, ctypes.c_size_t]
        L.b10_encode.argtypes = [P, ctypes.c_size_t, P, ctypes.c_size_t]
        L.b10_score.argtypes = [P, ctypes.c_size_t, P, ctypes.c_size_t, ctypes.c_size_t, ctypes.c_size_t,
                                ctypes.c_size_t, P]
        L.b10_decode_f32.restype = ctypes.c_int
        L.b10_decode_f32.argtypes = [P, ctypes.c_size_t, ctypes.c_size_t, ctypes.c_size_t, P]
        self.L = L

    def decode_f32(self, stored, m):
        stored = np.ascontiguousarray(stored, dtype=np.uint8)
        out = np.empty((stored.shape[0], m), dtype=np.float32)
        if self.L.b10_decode_f32(stored.ctypes.data, stored.shape[0], stored.shape[1], m, out.ctypes.data):
            raise ValueError("decode failed")
        return out

    def envelope(self, x):
        x = np.ascontiguousarray(x, dtype="<f8")
        out = np.empty(x.size, dtype="<f8")
        n = self.L.b10_envelope(x.ctypes.data, x.size, out.ctypes.data, out.size)
        if n < 0:
            raise ValueError("envelope failed")
        return out[:n].copy()

    def encode(self, x):
        x = np.ascontiguousarray(x, dtype="<f8")
        out = np.empty(2 * x.size + 16, dtype=np.uint8)
        n = self.L.b10_encode(x.ctypes.data, x.size, out.ctypes.data, out.size)
        if n < 0:
            raise ValueError("encode failed")
        return out[:n].tobytes()

    def score(self, q, stored, threads=1):
        """Distances of `stored` (count x width uint8, the stored form) to query envelope `q`."""
        q = np.ascontiguousarray(q, dtype="<f8")
        stored = np.ascontiguousarray(stored, dtype=np.uint8)
        out = np.empty(stored.shape[0], dtype="<f8")
        lag = int(np.floor(LAG_FRACTION * q.size))
        rc = self.L.b10_score(q.ctypes.data, q.size, stored.ctypes.data, stored.shape[0], stored.shape[1], lag,
                              threads, out.ctypes.data)
        if rc:
            raise ValueError("scoring failed")
        return out


def rank_suppress(dist, rec, start, names, rank, src_rec, src_start):
    """`morlet_search_envelope_interval`'s ordering, exclusion and suppression on scored windows: order by
    (distance, recording ID, start sample); skip windows of the source recording that overlap the query interval;
    skip a window overlapping an already returned window of the same recording; stop at TOP. `rec` holds recording
    indexes into `names` (IDs); `rank[r]` is recording r's position in the server's `ORDER BY recording_id`
    (its collation), exported once by the client, so ties order as PostgreSQL orders them. Returns
    [(recording ID, start)]."""
    order = np.lexsort((start, rank[rec], dist))
    out, taken = [], {}
    for j in order:
        r, s = int(rec[j]), int(start[j])
        if r == src_rec and s < src_start + WINDOW and s + WINDOW > src_start:
            continue
        if any(s < t + WINDOW and s + WINDOW > t for t in taken.get(r, ())):
            continue
        taken.setdefault(r, []).append(s)
        out.append((names[r], s))
        if len(out) == TOP:
            break
    return out
