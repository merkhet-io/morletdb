#!/usr/bin/env python3
"""Command line for the MorletDB metric bridge (#639). The database comes from the usual libpq environment
(PGHOST, PGDATABASE, ...) or --dsn.

  cli.py install
  cli.py register COLLECTION RECORDING ASSET CHANNEL [--window-samples N]
  cli.py drain SOURCE_ID [--max-windows N]          publish complete windows (one transaction each)
  cli.py add-sink NAME postgres [TARGET_TABLE]      default target: morlet_bridge.metrics
  cli.py add-sink NAME postgres --remote-dsn-env VAR [schema.table]
                                                    a table on another server (e.g. TimescaleDB); its connection
                                                    string is read from $VAR at delivery, never stored
  cli.py install-target NAME                        create a remote sink's target table if missing
  cli.py add-sink NAME line [--measurement M] [--tag KEY=VALUE ...]
  cli.py add-sink NAME influx --url URL (--db DB | --org ORG --bucket B) [--measurement M] [--tag KEY=VALUE ...]
                                                    InfluxDB 1.x/3: --db; 2.x: --org and --bucket; credentials from
                                                    INFLUX_TOKEN or INFLUX_USERNAME/INFLUX_PASSWORD
  cli.py verify NAME [--limit N]                    read the newest delivered rows back (InfluxDB or PostgreSQL)
                                                    and compare them with the ledger
  cli.py run [--interval S] [--once]                publish new windows of every source and deliver to every
                                                    postgres and influx sink, in a loop
  cli.py deliver NAME [--limit N]                   PostgreSQL sink, exactly once
  cli.py lines NAME [--limit N]                     line protocol to stdout once, at least once (flushed before
                                                    the delivery is recorded)
  cli.py telegraf NAME [--drain-all] [--signal stdin|none] [--interval S]
                                                    long-running Telegraf execd input
  cli.py status [SOURCE_ID | --sink NAME]
"""
import argparse
import json
import os
from pathlib import Path
import sys
import time

import psycopg

sys.path.insert(0, str(Path(__file__).resolve().parent))
from morlet_bridge import SCHEMA_VERSION, Bridge  # noqa: E402


def connect(dsn):
    return psycopg.connect(dsn or "", autocommit=True,
                           options="-c statement_timeout=60000 -c lock_timeout=10000")


def drain_all(b, max_windows):
    total = 0
    for s in b.all("SELECT source_id FROM morlet_bridge.sources ORDER BY source_id"):
        try:
            total += b.drain(s["source_id"], max_windows)["published_windows"]
        except (ValueError, psycopg.Error) as exc:  # a failing source stops only itself; Telegraf logs stderr
            print(f"morlet-bridge: source {s['source_id']}: {exc}", file=sys.stderr, flush=True)
    return total


def telegraf(b, name, drain, signal, interval, max_windows):
    """Telegraf `execd` input. With signal "stdin", Telegraf writes a newline at each collection interval and the
    bridge answers with the pending points; with "none", the bridge writes on its own every `interval` seconds.
    Telegraf does not acknowledge receipt to an input, so a point written just before a crash can be written
    again; InfluxDB then overwrites it with the same values."""
    def emit(text):
        sys.stdout.write(text)
        sys.stdout.flush()

    while True:
        if signal == "stdin":
            if not sys.stdin.readline():
                return 0                       # Telegraf closed our stdin: stop
        if drain:
            drain_all(b, max_windows)
        while b.lines(name, emit, limit=5000):
            pass
        if signal == "none":
            time.sleep(interval)


def run(b, interval, max_windows, once):
    """Publish and deliver until stopped: the bridge as one service next to InfluxDB or TimescaleDB. A failing source or
    sink is logged and retried on the next round; it does not stop the others."""
    while True:
        drain_all(b, max_windows)
        for s in b.all("SELECT name FROM morlet_bridge.sinks WHERE kind IN ('postgres', 'influx') ORDER BY name"):
            try:
                while b.deliver(s["name"], 5000):
                    pass
            except Exception as exc:                  # noqa: BLE001 - logged, retried next round
                print(f"morlet-bridge: sink {s['name']}: {exc}", file=sys.stderr, flush=True)
        if once:
            return 0
        time.sleep(interval)


def verify(b, name, limit, max_points=10_000_000):
    """PostgreSQL sinks: Bridge.verify_postgres. InfluxDB sinks: read the newest `limit` delivered points back
    (with the trial's exact readers) and compare each with the point the bridge writes for its ledger row: the same set of fields, floats bit for bit,
    integers and strings exactly. Other series in the same measurement and time range are read but not compared;
    `max_points` bounds the read."""
    if b._sink(name)["kind"] == "postgres":
        return b.verify_postgres(name, limit)
    import io
    import tempfile
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "ingest"))
    import influx_lp
    import influx_source
    from morlet_bridge import line
    sink, rows = b.delivered_rows(name, limit)
    if sink["kind"] != "influx":
        raise SystemExit("verify is for influx and postgres sinks")
    if not rows:
        return {"sink": name, "checked": 0, "missing": 0, "differing": 0, "examples": [], "ok": True}
    o = sink["options"]
    measurement = o.get("measurement", "morlet_metric")
    with tempfile.TemporaryDirectory() as d:
        path = os.path.join(d, "readback.lp")
        try:
            influx_source.fetch(o["url"], path, measurement, min(r["time_ns"] for r in rows),
                                max(r["time_ns"] for r in rows) + 1, db=o.get("db"), org=o.get("org"),
                                bucket=o.get("bucket"), slice_s=86400.0, pause_s=0, max_points=max_points)
        except influx_source.SourceError as exc:
            raise SystemExit(f"verify {name}: reading InfluxDB failed: {exc}") from None
        with open(path) as f:
            got = points(influx_lp.read_series(f))
    missing, differing, examples = 0, 0, []
    for r in rows:
        (key, want), = points(influx_lp.read_series(io.StringIO(line(measurement, r, o.get("tags", {})) + "\n"))).items()
        have = got.get(key)
        if have is None:
            missing += 1
            examples.append({"ledger_id": r["ledger_id"], "problem": "missing"})
            continue
        bad = sorted(k for k in want.keys() | have.keys() if repr(have.get(k)) != repr(want.get(k)))
        if bad:
            differing += 1
            examples.append({"ledger_id": r["ledger_id"], "problem": "differs", "fields": bad})
    return {"sink": name, "checked": len(rows), "missing": missing, "differing": differing, "examples": examples[:10],
            "ok": not missing and not differing}


def points(series):
    """{(tags, time_ns): {field: value}} from influx_lp.read_series output (one measurement)."""
    out = {}
    for (_, tags, field), s in series.items():
        for t, v in zip(s.times, s.values):
            out.setdefault((tags, t), {})[field] = v
    return out


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--dsn")
    sub = p.add_subparsers(dest="cmd", required=True)
    sub.add_parser("install")
    r = sub.add_parser("register")
    for a in ("collection", "recording", "asset", "channel"):
        r.add_argument(a)
    r.add_argument("--window-samples", type=int, default=4096)
    d = sub.add_parser("drain")
    d.add_argument("source_id", type=int)
    d.add_argument("--max-windows", type=int, default=100)
    a = sub.add_parser("add-sink")
    a.add_argument("name")
    a.add_argument("kind", choices=("postgres", "line", "influx"))
    a.add_argument("--url")
    a.add_argument("--db")
    a.add_argument("--org")
    a.add_argument("--bucket")
    a.add_argument("target", nargs="?")
    a.add_argument("--remote-dsn-env", help="postgres: the environment variable holding the remote connection string")
    it = sub.add_parser("install-target")
    it.add_argument("name")
    a.add_argument("--measurement")
    a.add_argument("--tag", action="append", default=[], metavar="KEY=VALUE",
                   help="fixed tag on every point of a line sink, e.g. site=plant-a (repeatable)")
    for c in ("deliver", "lines"):
        x = sub.add_parser(c)
        x.add_argument("name")
        x.add_argument("--limit", type=int, default=1000)
    v = sub.add_parser("verify")
    v.add_argument("name")
    v.add_argument("--limit", type=int, default=1000)
    r2 = sub.add_parser("run")
    r2.add_argument("--interval", type=float, default=10.0)
    r2.add_argument("--max-windows", type=int, default=100)
    r2.add_argument("--once", action="store_true")
    t = sub.add_parser("telegraf")
    t.add_argument("name")
    t.add_argument("--drain-all", action="store_true", help="publish new windows of every source first")
    t.add_argument("--signal", choices=("stdin", "none"), default="stdin")
    t.add_argument("--interval", type=float, default=10.0)
    t.add_argument("--max-windows", type=int, default=100)
    s = sub.add_parser("status")
    s.add_argument("source_id", type=int, nargs="?")
    s.add_argument("--sink")
    args = p.parse_args(argv)
    if args.cmd == "telegraf" and not args.interval > 0:
        p.error("--interval must be positive")
    if args.cmd == "add-sink" and args.kind == "postgres" and (args.measurement or args.tag):
        p.error("--measurement and --tag apply to line and influx sinks only")
    if args.cmd == "add-sink" and args.kind != "postgres" and args.remote_dsn_env is not None:
        p.error("--remote-dsn-env applies to postgres sinks only")
    if args.cmd == "add-sink" and args.kind != "influx" and (args.url or args.db or args.org or args.bucket):
        p.error("--url, --db, --org and --bucket apply to influx sinks only")
    if args.cmd == "run" and not args.interval > 0:
        p.error("--interval must be positive")
    if args.cmd == "status" and args.source_id is not None and args.sink:
        p.error("give a source ID or --sink, not both")

    with connect(args.dsn) as conn:
        b = Bridge(conn)
        if args.cmd == "install":
            b.install()
            out = f"installed morlet_bridge schema {SCHEMA_VERSION}"
        elif args.cmd == "register":
            with b.transaction():
                out = {"source_id": b.register(args.collection, args.recording, args.asset, args.channel,
                                               args.window_samples)}
        elif args.cmd == "drain":
            out = b.drain(args.source_id, args.max_windows)
        elif args.cmd == "add-sink":
            opts = {"measurement": args.measurement} if args.measurement else {}
            if args.kind == "influx":
                opts.update({k: getattr(args, k) for k in ("url", "db", "org", "bucket") if getattr(args, k)})
            if args.tag:
                if any("=" not in t or t.startswith("=") for t in args.tag):
                    p.error("--tag takes KEY=VALUE with a nonempty key")
                pairs = [t.split("=", 1) for t in args.tag]
                if len({k for k, _ in pairs}) != len(pairs):
                    p.error("--tag: each key once")
                opts["tags"] = dict(pairs)
            if args.kind == "line" and args.target:
                p.error("a line sink takes no target table")
            if args.remote_dsn_env is not None:
                opts["remote_dsn_env"] = args.remote_dsn_env
            out = {"sink_id": b.add_sink(args.name, args.kind, args.target, opts)}
        elif args.cmd == "install-target":
            out = b.install_target(args.name)
        elif args.cmd == "deliver":
            out = {"delivered": b.deliver(args.name, args.limit)}
        elif args.cmd == "lines":
            def write(text):
                # flushed before Bridge.lines records the delivery: a write or flush error leaves the rows pending
                sys.stdout.write(text)
                sys.stdout.flush()
            n = b.lines(args.name, write, args.limit)
            print(f"morlet-bridge: {n} points", file=sys.stderr)
            return 0
        elif args.cmd == "verify":
            out = verify(b, args.name, args.limit)
            print(json.dumps(out, indent=1, default=str))
            return 0 if out["ok"] else 1
        elif args.cmd == "run":
            return run(b, args.interval, args.max_windows, args.once)
        elif args.cmd == "telegraf":
            return telegraf(b, args.name, args.drain_all, args.signal, args.interval, args.max_windows)
        else:
            out = b.sink_status(args.sink) if args.sink else b.status(args.source_id) if args.source_id is not None else \
                [b.status(r["source_id"]) for r in b.all("SELECT source_id FROM morlet_bridge.sources")]
        print(out if isinstance(out, str) else json.dumps(out, indent=1, default=str))
    return 0


if __name__ == "__main__":
    sys.exit(main())
