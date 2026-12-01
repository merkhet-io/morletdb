#!/usr/bin/env python3
"""Generates the MorletDB file format 1 test corpus (docs/file-format.md): corpus.morlet with one recording per
case, and expected.json with each case's sample count, the SHA-256 of its samples as little-endian float64, and
its first values. SHA256SUMS covers both files. Written with the
reference writer (morletdb.open, the morlet-sqlite library); deterministic. Run from this directory:

    MORLETDB_SQLITE_LIB=.../libmorlet_sqlite.dylib PYTHONPATH=../../sdk/python/src python generate.py [1|2]

With 2 it writes the file format 2 corpus into ../morlet-file-2 instead: the same cases in a format-2 file, plus a
retention policy, a pin, one logged deletion and two triggered captures, so that the format-2 tables hold rows. A committed corpus is never
regenerated to hide a failure; this script documents how it was made.
"""
import hashlib
import json
import sqlite3
import sys
from contextlib import closing
from pathlib import Path

import numpy as np

import morletdb

HERE = Path(__file__).resolve().parent
rng = np.random.default_rng(20261109)
i = np.arange(20_000)
CASES = {
    # name: (samples, quantum, chunk lengths or chunk size, description)
    "adc-counts-div": (np.round(3000 * np.sin(i / 37.0) + rng.normal(0, 4, i.size)) / 512, 1 / 512, 4096,
                       "ADC counts on a 1/512 grid (grid, mode 1 = k / scale)"),
    "decimal-mul": (np.round(rng.normal(0, 50, 9000)) * 0.3, 0.3, 4096,
                    "multiples of 0.3, not exact in binary (grid, mode 0 = k * scale, last-place corrections)"),
    "calibrated-offset": (273.15 + np.round(rng.normal(0, 200, 6000)) * 0.0625, 1.0, 3000,
                          "an offset grid detected from the data: 273.15 + k / 16 (version 3)"),
    "float-noise": (rng.normal(0, 1, 5000), 1.0, 2500, "values on no grid (float bits)"),
    "raw-bits": (np.frombuffer(rng.integers(0, 2**62, 3000, dtype=np.int64).astype("<i8").tobytes(), "<f8")
                 .copy() % 1e9 * np.where(rng.random(3000) < 0.5, -1, 1), 1.0, 3000,
                 "incompressible values (float bits or raw, whichever is smaller)"),
    "edge-values": (np.array([0.0, -0.0, 1e9, -1e9, 5e-324, -5e-324, 1.0, 1.0, 1.0] * 400), 1.0, [1, 32, 3567],
                    "zero and negative zero, the amplitude limits, subnormals, repeats; chunks of 1, 32, 3567"),
    "constant-long": (np.full(32768 + 5, 42.5), 0.5, 32768, "one full 32,768-sample chunk and a short one"),
    "no-summaries": (np.round(np.cos(i[:8192] / 5.0) * 100) / 4, 0.25, 1024,
                     "chunks whose summary is NULL (as a writer without summaries leaves them)"),
}


NOW_NS = 1_800_000_000 * 10**9   # fixed, so that format 2 is deterministic
# the server's capture setup A (extensions/pg_morlet capture tests), for the format-2 capture tables
CAPTURE_SETUP = {"trigger": {"source": "ia", "level": "-1.5", "edge": "rising", "hysteresis": "0.05"},
                 "roles": {"vib": {"unit": "g", "rate_hz": "25600", "pretrigger_samples": 8, "buffer_samples": 32},
                           "ia": {"rate_hz": "8000", "quantum": "0.001", "unit": "A", "channel": "I phase A",
                                  "buffer_samples": 16, "pretrigger_samples": 4}},
                 "buffer_note": "line1\nline2 \"q\" \u00b5"}


def main(fmt=1):
    if fmt not in (1, 2):           # before any file is touched
        raise SystemExit("usage: generate.py [1|2]")
    out = HERE if fmt == 1 else HERE.parent / "morlet-file-2"
    out.mkdir(exist_ok=True)
    f = out / "corpus.morlet"
    for p in (f, Path(f"{f}-wal"), Path(f"{f}-shm")):
        p.unlink(missing_ok=True)
    expected = {}
    with morletdb.open(f, file_format=fmt) as db:
        for name, (x, q, layout, desc) in CASES.items():
            x = np.asarray(x, dtype="<f8")
            db.ingest_empty(name, sample_rate_hz=1000.0, channel=name, unit="", sample_quantum=q,
                            metadata={"description": desc})
            lengths = layout if isinstance(layout, list) else [min(layout, x.size - s) for s in range(0, x.size, layout)]
            db.append_chunks(name, 0, x, lengths)
            expected[name] = {"description": desc, "samples": int(x.size),
                              "sha256_float64le": hashlib.sha256(x.tobytes()).hexdigest(),
                              "first": [repr(float(v)) for v in x[:4]]}
        if fmt == 2:
            db.ingest("expired", np.arange(100.0), sample_rate_hz=1000.0, channel="expired", unit="",
                      start_time=NOW_NS - 400 * 86_400 * 10**9)
            db.pin("edge-values", "the amplitude limits", now=NOW_NS)
            db.set_retention_policy({"schema": "morlet-retention/1", "keep": [{"metadata": {"description": desc}}],
                                     "rules": [{"name": "year", "match": {}, "max_age_s": 365 * 86_400,
                                                "min_keep": 0}]}, set_by="generate.py", now=NOW_NS)
            assert [d["recording_id"] for d in db.apply_retention(now=NOW_NS)["deletions"]] == ["expired"]
            # two triggered captures (#688) with one missed in between, in the server's setup A
            db.create_capture_series("axis-3", machine="M7", provenance={"vendor": "v", "firmware": "1.2"},
                                     now=NOW_NS)
            ia = np.round(np.arange(16) * 0.001, 3)
            vib = np.sin(np.arange(32))
            for seq in (7, 9):
                t = NOW_NS - 86_400 * 10**9 + seq * 10**9
                assert db.append_capture("axis-3", epoch="boot-1", seq=seq, trigger_utc_ns=t,
                                         trigger_uncertainty_ns=1000, clock_source="controller", trigger_sample=4,
                                         setup=CAPTURE_SETUP, samples={"ia": ia, "vib": vib}, now=NOW_NS)
            with closing(sqlite3.connect(f)) as c:
                members = c.execute("SELECT m.recording_id, m.role FROM acquisition_members m "
                                    "ORDER BY m.recording_id").fetchall()
            for rid, role in members:
                x = np.asarray(ia if role == "ia" else vib, dtype="<f8")
                expected[rid] = {"description": f"capture role {role}", "samples": int(x.size),
                                 "sha256_float64le": hashlib.sha256(x.tobytes()).hexdigest(),
                                 "first": [repr(float(v)) for v in x[:4]]}
    with closing(sqlite3.connect(f)) as c:
        c.execute("UPDATE chunks SET summary=NULL WHERE recording_id='no-summaries'")
        c.commit()
        c.execute("PRAGMA wal_checkpoint(TRUNCATE)")
        c.execute("PRAGMA journal_mode=DELETE")    # one self-contained file in the repository
        c.execute("VACUUM")
    (out / "expected.json").write_text(json.dumps(expected, indent=1) + "\n")
    files = ["corpus.morlet", "expected.json"]
    (out / "SHA256SUMS").write_text("".join(f"{hashlib.sha256((out / n).read_bytes()).hexdigest()}  {n}\n"
                                            for n in files))
    print("wrote", ", ".join(str(out / n) for n in files))


if __name__ == "__main__":
    if len(sys.argv) > 2 or (len(sys.argv) == 2 and sys.argv[1] not in ("1", "2")):
        raise SystemExit("usage: generate.py [1|2]")
    main(int(sys.argv[1]) if len(sys.argv) == 2 else 1)
