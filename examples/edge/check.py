#!/usr/bin/env python3
"""End-to-end check of examples/edge, run on the host while `docker compose up` is running (needs psycopg, numpy):

  python examples/edge/check.py

1. Collector 2 (Telegraf, slow tags): speed, load and state of pump-A are in InfluxDB, with the test server's
   value ranges and states, and with source timestamps: the server writes a new value at each change, so two
   consecutive points of one tag never repeat a value (Telegraf's own gather timestamps would repeat it every second).
2. Collector 1 (MorletDB, waveform): every stored sample equals the test server's signal, bit for bit, and each
   recording is contiguous from its first block.
3. Bridge: every metric handed to Telegraf is in InfluxDB as the bridge wrote it: the same timestamp, tags and set
   of fields, floats bit for bit (the expected point is the bridge's own line protocol, parsed with the importer's
   exact reader). This is what this run observed; through Telegraf, delivery beyond the handoff is best effort.
4. Together: both collectors' data carry asset=pump-A, and for the window with the highest RMS, InfluxDB has the
   speed readings from the same second, so a trend and its waveform can be put side by side.
"""
import csv
import io
import json
from pathlib import Path
import struct
import sys
import time
import urllib.request

import numpy as np
import psycopg
import psycopg.rows

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "collectors" / "opcua"))
import signal_model as sm  # noqa: E402

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools" / "bridge"))
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools" / "ingest"))
from morlet_bridge import line  # noqa: E402
import influx_lp  # noqa: E402

PG = "host=127.0.0.1 port=54334 dbname=plant user=morlet password=edge-demo-only"
INFLUX, TOKEN = "http://127.0.0.1:8087", "edge-demo-only-token"
STATS = ("minimum", "maximum", "mean", "rms")
SINK_TAGS = {"site": "edge-demo"}
FLUX_COLUMNS = {"", "result", "table"}             # Flux's own columns; "_"-columns are InfluxDB's; the rest are tags                  # as follow.py defines the Telegraf sink
STATES = {"Running", "Setup", "Stopped"}           # the test server's states
LEDGER = """SELECT l.*, s.asset, s.channel, s.calculation, s.collection, s.recording_id, s.interpretation_revision
    FROM morlet_bridge.ledger l JOIN morlet_bridge.sources s USING (source_id)
    JOIN morlet_bridge.deliveries d USING (ledger_id) JOIN morlet_bridge.sinks k
      ON k.sink_id = d.sink_id AND k.name = 'telegraf'"""


def flux(query):
    req = urllib.request.Request(f"{INFLUX}/api/v2/query?org=plant", data=json.dumps(
        {"query": query, "dialect": {"annotations": ["datatype"], "header": True}}).encode(),
        headers={"Authorization": f"Token {TOKEN}", "Content-Type": "application/json", "Accept": "application/csv"})
    with urllib.request.urlopen(req, timeout=60) as r:
        text = r.read().decode()
    rows, types, header = [], None, None
    for row in csv.reader(io.StringIO(text)):
        if not row or not any(row):
            types = header = None
            continue
        if row[0] == "#datatype":
            types = row
            continue
        if header is None:
            header = row
            continue
        r = dict(zip(header, row))
        kind = types[header.index("_value")]
        r["_value"] = float(r["_value"]) if kind == "double" else int(r["_value"]) if kind == "long" else r["_value"]
        r["_ns"] = iso_ns(r["_time"])
        rows.append(r)
    return rows


def iso_ns(s):
    from datetime import datetime, timezone
    head, _, frac = s.rstrip("Z").partition(".")
    return int(datetime.fromisoformat(head).replace(tzinfo=timezone.utc).timestamp()) * 10 ** 9 + int(frac.ljust(9, "0") or 0)


def slow_points():
    rows = flux('from(bucket: "machines") |> range(start: -1h) |> filter(fn: (r) => r._measurement == "machine")')
    return rows, {f: sorted((r for r in rows if r["_field"] == f), key=lambda r: r["_ns"]) for f in ("speed", "load", "state")}


def bridge_points():
    """{(asset, time_ns): {field: value}} of the bridge's measurement in InfluxDB, all fields with their types."""
    out = {}
    for r in flux('from(bucket: "machines") |> range(start: -1h) |> filter(fn: (r) => r._measurement == "vibration")'):
        tags = tuple(sorted((k, v) for k, v in r.items() if k not in FLUX_COLUMNS and not k.startswith("_")))
        out.setdefault((tags, r["_ns"]), {})[r["_field"]] = r["_value"]
    return out


def expected(r):
    """The point the bridge wrote for ledger row r, parsed like InfluxDB's answer: (key, {field: value})."""
    series = influx_lp.read_series(io.StringIO(line("vibration", r, SINK_TAGS) + "\n"))
    fields, key = {}, None
    for (_, tags, field), sr in series.items():
        key = (tags, sr.times[0])
        fields[field] = sr.values[0]
    return key, fields


def same(a, b):
    return struct.pack("<d", a) == struct.pack("<d", b) if isinstance(a, float) and isinstance(b, float) else (
        type(a) is type(b) and a == b)


def main():
    ok = True
    # 1. slow tags through Telegraf
    for _ in range(40):                             # right after `docker compose up`, wait for the first minute
        slow, by_field = slow_points()
        if len(by_field["speed"]) >= 10:
            break
        time.sleep(3)
    speeds, loads, states = ([r["_value"] for r in by_field[f]] for f in ("speed", "load", "state"))
    repeats = sum(a["_value"] == b["_value"] for f in ("speed", "load")
                  for a, b in zip(by_field[f], by_field[f][1:]))
    s1 = (len(speeds) >= 10 and all(1480 <= v <= 1520 for v in speeds) and len(loads) >= 10
          and all(35 <= v <= 45 for v in loads) and states and set(states) <= STATES
          and {r.get("asset") for r in slow} == {"pump-A"} and repeats == 0)
    print(f"1. Telegraf, slow tags: speed {len(speeds)}, load {len(loads)}, state {len(states)} points, values in "
          f"range, states {sorted(set(states))}, assets {sorted({r.get('asset') for r in slow})}, repeated "
          f"values at consecutive timestamps {repeats} (source timestamps): {'ok' if s1 else 'FAIL'}")
    ok &= s1

    with psycopg.connect(PG, row_factory=psycopg.rows.dict_row) as c:
        # 2. waveform through the MorletDB collector
        recs = c.execute("""SELECT recording_id, (metadata->>'first_block')::bigint AS first,
            (checkpoint->>'end')::bigint AS n FROM public.machine ORDER BY 2""").fetchall()
        samples, s2 = 0, bool(recs)
        for r in recs:
            blocks = r["n"] // sm.BLOCK
            want = np.concatenate([sm.block(r["first"] + i) for i in range(blocks)]) if blocks else np.zeros(0)
            got = np.concatenate([np.asarray(c.execute(
                "SELECT samples FROM morlet_read_interval('public.machine'::regclass, %s, %s, %s)",
                (r["recording_id"], s, min(s + 32768, r["n"]))).fetchone()["samples"]) for s in range(0, r["n"], 32768)]
            ) if r["n"] else np.zeros(0)
            s2 &= r["n"] % sm.BLOCK == 0 and got.astype("<f8").tobytes() == want.astype("<f8").tobytes()
            samples += r["n"]
        print(f"2. MorletDB collector, waveform: {len(recs)} recording(s), {samples} samples at {sm.RATE:g} Hz, "
              f"identical to the source bit for bit: {'ok' if s2 else 'FAIL'}")
        ok &= s2

        # 3. the bridge's metrics in InfluxDB: wait for 20 handed rows, then fix the set and poll until all arrived
        for _ in range(30):
            handed = c.execute(LEDGER).fetchall()
            if len(handed) >= 20:
                break
            time.sleep(5)
    want = dict(expected(r) for r in handed)
    for _ in range(30):
        got = bridge_points()
        if all(set(got.get(k, ())) == set(f) for k, f in want.items()):
            break
        time.sleep(2)
    with psycopg.connect(PG, row_factory=psycopg.rows.dict_row) as c:    # read after InfluxDB: every point there is
        all_rows = c.execute(LEDGER.split("JOIN morlet_bridge.deliveries")[0]).fetchall()   # in the ledger by now
    ledger_keys = {expected(r)[0] for r in all_rows}
    extra = sum(k not in ledger_keys for k in got)    # a point (or series) no ledger row accounts for
    missing = sum(k not in got for k in want)
    differing = sum(k in got and (set(got[k]) != set(f) or not all(same(got[k][n], v) for n, v in f.items()))
                    for k, f in want.items())
    s3 = len(handed) >= 20 and not missing and not differing and not extra
    print(f"3. bridge: {len(handed)} window metrics handed to Telegraf, missing in InfluxDB {missing}, "
          f"differing (any field, field set or type) {differing}, not from the ledger {extra}: "
          f"{'ok' if s3 else 'FAIL'}")
    ok &= s3

    # 4. both collectors, one asset and one clock; fresh slow tags, and only windows they already cover
    s4 = False
    _, by_field = slow_points()
    newest = max((r["_ns"] for r in by_field["speed"]), default=0)
    covered = [r for r in handed if r["end_time_ns"] + 2 * 10 ** 9 <= newest]
    if covered:
        top = max(covered, key=lambda r: r["rms"])
        near = [r for r in by_field["speed"] if top["time_ns"] - 2 * 10 ** 9 <= r["_ns"] < top["end_time_ns"] + 2 * 10 ** 9]
        s4 = {r["asset"] for r in handed} == {"pump-A"} and bool(near)
        print(f"4. together: highest RMS {top['rms']:.4f} g in window {top['recording_id']} "
              f"[{top['start_sample']}, {top['end_sample']}); speed readings within 2 s: "
              f"{', '.join('%.1f' % r['_value'] for r in near[:5])} rpm: {'ok' if s4 else 'FAIL'}")
    else:
        print("4. together: no bridge window is covered by slow tags yet: FAIL")
    ok &= s4
    print("PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
