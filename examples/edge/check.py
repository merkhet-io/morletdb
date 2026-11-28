#!/usr/bin/env python3
"""End-to-end check of examples/edge, run on the host while `docker compose up` is running (needs psycopg, numpy):

  python examples/edge/check.py

1. Collector 2 (Telegraf, slow tags): speed, load and state of pump-A are in InfluxDB, with source timestamps.
2. Collector 1 (MorletDB, waveform): every stored sample equals the test server's signal, bit for bit, and each
   recording is contiguous from its first block.
3. Bridge: every metric handed to Telegraf is in InfluxDB with the same values (bit for bit) and timestamp.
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

PG = "host=127.0.0.1 port=54334 dbname=plant user=morlet password=edge-demo-only"
INFLUX, TOKEN = "http://127.0.0.1:8087", "edge-demo-only-token"
STATS = ("minimum", "maximum", "mean", "rms")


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


def main():
    ok = True
    # 1. slow tags through Telegraf
    for _ in range(40):                             # right after `docker compose up`, wait for the first minute
        slow = flux('from(bucket: "machines") |> range(start: -1h) |> filter(fn: (r) => r._measurement == "machine")')
        if sum(r["_field"] == "speed" for r in slow) >= 10:
            break
        time.sleep(3)
    by_field = {f: [r for r in slow if r["_field"] == f] for f in ("speed", "load", "state")}
    speeds = [r["_value"] for r in by_field["speed"]]
    s1 = (len(speeds) >= 10 and all(1480 <= v <= 1520 for v in speeds) and {r.get("asset") for r in slow} == {"pump-A"}
          and len(by_field["load"]) > 0 and len(by_field["state"]) > 0)
    print(f"1. Telegraf, slow tags: speed {len(speeds)}, load {len(by_field['load'])}, state {len(by_field['state'])} "
          f"points, assets {sorted({r.get('asset') for r in slow})}: {'ok' if s1 else 'FAIL'}")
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

        # 3. the bridge's metrics in InfluxDB
        for _ in range(30):
            handed = c.execute("""SELECT l.*, s.asset, s.channel, s.calculation, s.recording_id FROM morlet_bridge.ledger l
                JOIN morlet_bridge.sources s USING (source_id) JOIN morlet_bridge.deliveries d USING (ledger_id)
                JOIN morlet_bridge.sinks k ON k.sink_id = d.sink_id AND k.name = 'telegraf'""").fetchall()
            if len(handed) >= 20:
                break
            time.sleep(5)
    time.sleep(6)                                   # one flush interval, so the last handover is written
    points = {}
    for r in flux('from(bucket: "machines") |> range(start: -1h) |> filter(fn: (r) => r._measurement == "vibration")'):
        points.setdefault((r["asset"], r["_ns"]), {})[r["_field"]] = r["_value"]
    missing = differing = 0
    for r in handed:
        p = points.get((r["asset"], r["time_ns"]))
        if p is None:
            missing += 1
        elif any(struct.pack("<d", p.get(k, float("nan"))) != struct.pack("<d", r[k]) for k in STATS):
            differing += 1
    s3 = len(handed) >= 20 and not missing and not differing
    print(f"3. bridge: {len(handed)} window metrics handed to Telegraf, missing in InfluxDB {missing}, "
          f"differing {differing}: {'ok' if s3 else 'FAIL'}")
    ok &= s3

    # 4. both collectors, one asset and one clock
    s4 = False
    if handed:
        top = max(handed, key=lambda r: r["rms"])
        near = [r for r in by_field["speed"] if top["time_ns"] - 2 * 10 ** 9 <= r["_ns"] < top["end_time_ns"] + 2 * 10 ** 9]
        s4 = {r["asset"] for r in handed} == {"pump-A"} and bool(near)
        print(f"4. together: highest RMS {top['rms']:.4f} g in window {top['recording_id']} "
              f"[{top['start_sample']}, {top['end_sample']}); speed readings within 2 s: "
              f"{', '.join('%.1f' % r['_value'] for r in near[:5])} rpm: {'ok' if s4 else 'FAIL'}")
    ok &= s4
    print("PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
