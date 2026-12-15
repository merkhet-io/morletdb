#!/usr/bin/env python3
"""B10 workload (PROTOCOL.md, "Data" and "Queries"): manifests, staged arrays and the fixed query set.

  .venv-b3/bin/python evaluation/tiledb_b10/workload.py stage EXTRACTED_DIR STAGE_DIR

Reads the 2,480 Paderborn .mat files once and writes, under STAGE_DIR:
- `b/<i>.npy`: `vibration_1` of file i (sorted by path) as float64 little-endian, for Set B;
- `a/<k>.npz`: B3's seven channels of Set A acquisition k;
- `manifest.json`: Set A (B3's procedure; it must equal B3's committed manifest per channel) and Set B (per file:
  stem, metadata, tiers, sample count, SHA-256);
- `queries.json`: 50 random and 50 energetic T0 windows (numpy default_rng(20261205)).
Nothing here selects on the data beyond the queries' fixed rule.
"""
import hashlib
import json
import sys
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "tsdb_b3"))
import workload as b3  # noqa: E402  (B3's channels, quanta, rates, start times and .mat reader)

WINDOW, STRIDE, SEED = 4096, 2048, 20261205
VIB_RATE = 64000.0
VIB_QUANTUM = 100 / 32768


def sha(x):
    return hashlib.sha256(np.ascontiguousarray(x, dtype="<f8").tobytes()).hexdigest()


def meta_of(stem):
    """N15_M07_F10_K001_3 -> operating condition N15_M07_F10, bearing K001."""
    parts = stem.split("_")
    return {"stem": stem, "condition": "_".join(parts[:3]), "bearing": parts[3]}


def tiers_of(i):
    return {"t0": i % 20 == 0, "t1": i % 4 == 0, "t2": True}


def stage(extracted, out):
    extracted, out = Path(extracted), Path(out)
    files = sorted(extracted.glob("*/*.mat"))
    if len(files) != 2480:
        raise SystemExit(f"expected 2,480 files, found {len(files)}")
    (out / "a").mkdir(parents=True, exist_ok=True)
    (out / "b").mkdir(parents=True, exist_ok=True)
    b3m = json.loads((HERE.parent / "tsdb_b3/results/manifest.json").read_text())
    set_a, set_b = [], []
    for i, p in enumerate(files):
        data = b3.load(p)
        vib = data["vibration_1"]
        np.save(out / "b" / f"{i}.npy", vib)
        m = meta_of(p.stem)
        set_b.append({"i": i, **m, "tiers": tiers_of(i), "samples": int(vib.size), "sha256": sha(vib),
                      "rms_note": None})
        if i % 20 == 0:
            k = i // 20
            want = b3m["acquisitions"][k]
            if want["acquisition"] != p.stem:
                raise SystemExit(f"Set A {k}: {p.stem} is not B3's {want['acquisition']}")
            chans = {}
            for c in b3.UNITS:
                x = data[c]
                chans[c] = {"samples": int(x.size), "sha256": sha(x)}
                if chans[c] != {"samples": want["channels"][c]["samples"], "sha256": want["channels"][c]["sha256"]}:
                    raise SystemExit(f"Set A {k} {c}: differs from B3's manifest")
            np.savez(out / "a" / f"{k}.npz", **{c: data[c] for c in b3.UNITS})
            set_a.append({"k": k, "acquisition": p.stem, "start_ns": want["start_ns"], **m, "channels": chans})
        if i % 200 == 0:
            print(f"staged {i + 1}/2480", flush=True)
    groups = {c: g for g, s in b3.GROUPS.items() for c in s["channels"]}
    manifest = {"dataset": "Paderborn (Lessmeier et al. 2016), Zenodo 15845309", "window": WINDOW, "stride": STRIDE,
                "set_a": {"acquisitions": set_a, "rates": {c: b3.GROUPS[groups[c]]["rate"] for c in b3.UNITS},
                          "quantum": {c: b3.QUANTUM.get(c, 1.0) for c in b3.UNITS}, "units": b3.UNITS},
                "set_b": {"files": set_b, "channel": "vibration_1", "rate": VIB_RATE, "quantum": VIB_QUANTUM,
                          "unit": b3.UNITS["vibration_1"]}}
    for r in set_b:
        del r["rms_note"]
    (out / "manifest.json").write_text(json.dumps(manifest, indent=1))
    (out / "queries.json").write_text(json.dumps(queries(out, set_b), indent=1))
    print("manifest and queries written")


def queries(out, set_b):
    """R2's rule on Set B's T0 window grid: 50 random windows, then the 50 highest-RMS windows (RMS about the
    window mean), greedily skipping any that overlap a chosen window of the same recording."""
    rows = []
    for r in set_b:
        if r["tiers"]["t0"]:
            rows += [(r["i"], s) for s in range(0, r["samples"] - WINDOW + 1, STRIDE)]
    rng = np.random.default_rng(SEED)
    rand = [rows[j] for j in rng.choice(len(rows), 50, replace=False)]
    rms, cache = [], {}
    for i, s in rows:
        if i not in cache:
            cache = {i: np.load(out / "b" / f"{i}.npy")}
        x = cache[i][s:s + WINDOW]
        rms.append(float(np.sqrt(((x - x.mean()) ** 2).mean())))
    taken, energetic = list(rand), []
    for j in np.argsort(rms, kind="stable")[::-1]:
        i, s = rows[j]
        if any(ti == i and abs(s - ts) < WINDOW for ti, ts in taken + energetic):
            continue
        energetic.append((i, s))
        if len(energetic) == 50:
            break
    return {"seed": SEED, "grid_windows_t0": len(rows),
            "queries": [{"kind": "random", "i": int(i), "start": int(s)} for i, s in rand]
            + [{"kind": "energetic", "i": int(i), "start": int(s)} for i, s in energetic]}


if __name__ == "__main__":
    if sys.argv[1:2] == ["stage"]:
        stage(sys.argv[2], sys.argv[3])
    else:
        raise SystemExit(__doc__)
