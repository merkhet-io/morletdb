#!/usr/bin/env python3
"""MorletDB metric bridge (#639), experimental: publish interval metrics with exact provenance, then deliver them.

MorletDB keeps the raw samples and a ledger of every published metric. Sinks are copies of the ledger:
- a PostgreSQL table in the same database (an ordinary table or a TimescaleDB hypertable), delivered in the
  ledger's transaction, so exactly once;
- InfluxDB 1.x, 2.x or 3 directly over HTTP: a batch is recorded as delivered only after InfluxDB acknowledged it
  (at least once; a repeated point overwrites itself, since InfluxDB identifies it by measurement, tags and time);
- line protocol for Telegraf (`execd` input), handed over at least once, best effort beyond Telegraf.

All writes use the caller's privileges. A database is one trust domain: sources with row security are refused,
because the ledger and its sinks do not inherit recording policies. The publication core is adapted from the
TimescaleDB prototype in #638.
"""
from contextlib import contextmanager
import base64
import hashlib
import json
import math
import os
import re
from pathlib import Path
import urllib.error
import urllib.parse
import urllib.request

import psycopg
from psycopg import sql
from psycopg.pq import TransactionStatus
from psycopg.rows import dict_row
from psycopg.types.json import Jsonb

SCHEMA_VERSION = 2          # 2: morlet_bridge.points (#657); older writers refuse to publish on it
CALCULATION = "interval-stats-v1"
STATS = ("minimum", "maximum", "mean", "rms")
# The columns a PostgreSQL sink target holds, with their types (as morlet_bridge.metrics in schema.sql)
METRIC_COLUMNS = (("ledger_id", "bigint NOT NULL"), ("time_ns", "bigint NOT NULL"), ("end_time_ns", "bigint NOT NULL"),
                  ("asset", "text NOT NULL"), ("channel", "text NOT NULL"), ("calculation", "text NOT NULL"),
                  ("collection", "text NOT NULL"), ("recording_id", "text NOT NULL"),
                  ("start_sample", "bigint NOT NULL"), ("end_sample", "bigint NOT NULL"),
                  ("sample_count", "bigint NOT NULL"), *((k, "float8 NOT NULL") for k in STATS),
                  ("interpretation_revision", "integer"))
COLS = tuple(c for c, _ in METRIC_COLUMNS)
REMOTE_TARGET = re.compile(r"\A[a-z_][a-z0-9_]{0,62}\.[a-z_][a-z0-9_]{0,62}\Z")
ENV_NAME = re.compile(r"\A[A-Z_][A-Z0-9_]{0,127}\Z")
MAX_WINDOW = 1048576
# A sink's fixed tags may not reuse the series tags, the fields line() writes, or InfluxDB's reserved `time`.
POINT_FIELDS = (*STATS, "sample_count", "start_sample", "end_sample", "ledger_id", "end_time_ns", "recording_id",
                "collection", "interpretation_revision", "nonfinite")
RESERVED_TAG_KEYS = frozenset(("asset", "calculation", "channel", "time", *POINT_FIELDS))


def digest(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False,
                                     default=str).encode()).hexdigest()


def integer(value, name):
    if isinstance(value, bool) or not isinstance(value, int):
        raise ValueError(f"{name} must be an integer")
    return value


def finite_or_none(x):
    return x if x is not None and math.isfinite(x) else None


class Bridge:
    def __init__(self, connection):
        self.conn = connection
        self._publishing = False

    # ---- helpers
    def one(self, query, params=()):
        with self.conn.cursor(row_factory=dict_row) as cur:
            cur.execute(query, params)
            return cur.fetchone()

    def all(self, query, params=()):
        with self.conn.cursor(row_factory=dict_row) as cur:
            cur.execute(query, params)
            return cur.fetchall()

    @contextmanager
    def transaction(self):
        """One repeatable-read snapshot for source, provenance, ledger and progress. The caller may append
        samples inside it, so the waveform and its metric commit or roll back together."""
        if self.conn.info.transaction_status != TransactionStatus.IDLE or not self.conn.autocommit:
            raise ValueError("bridge.transaction needs an idle autocommit connection")
        self._upgrade()                       # its own short transaction, before the publication snapshot
        with self.conn.transaction():
            self.conn.execute("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            self.conn.execute("SET LOCAL statement_timeout = 30000")
            self._publishing = True
            try:
                yield self
            finally:
                self._publishing = False

    def _write_context(self):
        if not self._publishing or self.conn.info.transaction_status != TransactionStatus.INTRANS:
            raise ValueError("use bridge.transaction() for publication")
        version = self.one("SELECT schema_version FROM morlet_bridge.config")["schema_version"]
        if version != SCHEMA_VERSION:
            raise ValueError("unsupported bridge schema version")

    def install(self):
        """Fresh installation of the bridge schema. Changes no existing tables or grants."""
        if self.conn.info.transaction_status != TransactionStatus.IDLE:
            raise ValueError("install needs an idle connection")
        with self.conn.transaction():
            self.conn.execute(Path(__file__).with_name("schema.sql").read_text())

    # ---- sources
    def source(self, collection, recording):
        """(qualified collection, specification, time-axis version, interpretation revision, received end)."""
        # Row security on the collection (set by its owner) or on any of its companions `<collection>_*`
        # (morlet_enable_row_security); a table that merely shares the prefix also counts, erring on refusal.
        rel = self.one("""SELECT n.nspname, c.relname, format('%%I.%%I', n.nspname, c.relname) AS qualified,
            c.relrowsecurity OR EXISTS (SELECT 1 FROM pg_class k WHERE k.relnamespace = n.oid AND k.relrowsecurity
              AND left(k.relname, length(c.relname) + 1) = c.relname || '_') AS relrowsecurity
            FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
            WHERE c.oid = to_regclass(%s) AND c.relkind = 'r'""", (collection,))
        if not rel:
            raise ValueError("source collection unavailable")
        if rel["relrowsecurity"]:
            raise ValueError("sources with row security are unsupported: use one database per trust domain")
        row = self.one(sql.SQL("SELECT * FROM {} WHERE recording_id = %s").format(
            sql.Identifier(rel["nspname"], rel["relname"])), (recording,))
        if not row:
            raise ValueError("source recording unavailable")
        spec = json.loads(json.dumps({k: v for k, v in row.items() if k not in self._derived(rel["qualified"])},
                                     default=str))
        axis = self.one("SELECT public.morlet_time_axis_version(%s::regclass, %s) AS v",
                        (rel["qualified"], recording))["v"]
        return rel["qualified"], spec, axis, self._revision(rel["qualified"], recording), int(row["checkpoint"]["end"])

    def _derived(self, collection):
        """Columns that are progress or derived, not specification: the checkpoint and stored generated columns (the
        recording end, end_sample, from SQL 0.3.21, #698). A plain column of any name stays in the specification."""
        rows = self.all("""SELECT a.attname FROM pg_attribute a WHERE a.attrelid = to_regclass(%s)
            AND a.attnum > 0 AND NOT a.attisdropped AND a.attgenerated <> ''""", (collection,))
        return {"checkpoint"} | {r["attname"] for r in rows}

    def _same_spec(self, collection, stored, spec):
        """A stored specification matches when it equals the current one without derived columns: a source registered
        by an earlier bridge after the extension update holds end_sample, which is progress, not a change."""
        derived = self._derived(collection)
        return isinstance(stored, dict) and {k: v for k, v in stored.items() if k not in derived} == spec

    def _revision(self, collection, recording):
        """The interpretation revision (#600), None when the collection tracks no history. History that exists but
        cannot be read completely (SQL before 0.3.18, missing privileges, other row policies) is refused: a metric
        must not claim a revision it cannot know (#608)."""
        tracked = self.one("""SELECT to_regprocedure('public.morlet_interpretation_relation(regclass)') IS NOT NULL
            AND public.morlet_interpretation_relation(%s::regclass) IS NOT NULL AS t""", (collection,))["t"]
        if not tracked:
            return None
        ok = self.one("""SELECT to_regprocedure('public.morlet_interpretation_history_complete(regclass)') IS NOT NULL
            AND has_function_privilege('public.morlet_interpretation_revisions(regclass,text[])', 'EXECUTE') AS ok""")
        row = self.one("SELECT revision FROM public.morlet_interpretation_revisions(%s::regclass, ARRAY[%s])",
                       (collection, recording)) if ok["ok"] else None
        if row is None:
            raise ValueError("interpretation history is not completely readable; its revision cannot be recorded")
        return row["revision"]

    def register(self, collection, recording, asset, channel, window_samples=4096):
        self._write_context()
        integer(window_samples, "window_samples")
        if not 1 <= window_samples <= MAX_WINDOW:
            raise ValueError(f"window_samples must be in 1..{MAX_WINDOW}")
        for name, v in (("asset", asset), ("channel", channel)):
            if not isinstance(v, str) or not v:
                raise ValueError(f"{name} must be a nonempty string")
        qualified, spec, axis, revision, _ = self.source(collection, recording)
        self.conn.execute("""INSERT INTO morlet_bridge.sources (collection, recording_id, asset, channel,
            window_samples, calculation, specification, time_axis_version, interpretation_revision)
            VALUES (%s, %s, %s, %s, %s, %s, %s, %s, %s) ON CONFLICT DO NOTHING""",
            (qualified, recording, asset, channel, window_samples, CALCULATION, Jsonb(spec), axis, revision))
        row = self.one("""SELECT * FROM morlet_bridge.sources
            WHERE collection = %s AND recording_id = %s AND calculation = %s FOR UPDATE""",
            (qualified, recording, CALCULATION))
        if (row["asset"], row["channel"], row["window_samples"], row["time_axis_version"],
                row["interpretation_revision"]) != (asset, channel, window_samples, axis, revision) \
                or not self._same_spec(qualified, row["specification"], spec):
            raise ValueError("conflicting source registration")
        return row["source_id"]

    def _registered(self, source_id):
        row = self.one("SELECT * FROM morlet_bridge.sources WHERE source_id = %s", (source_id,))
        if not row:
            raise ValueError("source registration unavailable")
        _, spec, axis, revision, received = self.source(row["collection"], row["recording_id"])
        if not self._same_spec(row["collection"], row["specification"], spec) or axis != row["time_axis_version"]:
            raise ValueError("source specification or time axis changed; earlier metrics need review")
        if revision != row["interpretation_revision"]:
            raise ValueError("interpretation revision changed (a unit or calibration correction); earlier metrics "
                             "need review")
        return row, received

    def _time(self, row, sample):
        if row["time_axis_version"] == "start+rate":
            origin = row["specification"]["metadata"].get("start_ns")
            integer(origin, "recording metadata.start_ns")
            return self.all("""SELECT public.morlet_sample_time_ns(%s, %s, %s) AS utc_ns,
                NULL::numeric AS uncertainty_ns, 'start+rate' AS basis, 0 AS segment""",
                (row["specification"]["sample_rate_hz"], origin, sample))
        return self.all("SELECT * FROM public.morlet_sample_utc(%s::regclass, %s, %s)",
                        (row["collection"], row["recording_id"], sample))

    # ---- publication
    def publish(self, source_id, start, end):
        """Publish one complete, aligned window from the stored samples; callers cannot supply values."""
        self._write_context()
        integer(start, "start")
        integer(end, "end")
        row, received = self._registered(source_id)
        if start < 0 or end <= start or end > received:
            raise ValueError("interval must lie within the samples received")
        if start % row["window_samples"] or end - start != row["window_samples"]:
            raise ValueError("publication must use one complete, aligned registered window")
        self.conn.execute("SELECT 1 FROM morlet_bridge.sources WHERE source_id = %s FOR UPDATE", (source_id,))
        a, b = self._time(row, start), self._time(row, end)
        if len(a) != 1 or len(b) != 1 or a[0]["segment"] != b[0]["segment"]:
            raise ValueError("missing or ambiguous time, or the interval crosses a clock break")
        t0, t1 = a[0]["utc_ns"], b[0]["utc_ns"]
        if any(v != v.to_integral_value() or not -(2 ** 63) <= v < 2 ** 63 for v in (t0, t1)) or t1 <= t0:
            raise ValueError("interval endpoints must be increasing, exact bigint nanoseconds; nothing is rounded")
        args = (row["collection"], row["recording_id"], start, end)
        raw = bytes(self.one("SELECT public.morlet_read_interval_raw(%s::regclass, %s, %s, %s) AS raw", args)["raw"])
        st = self.one("SELECT * FROM public.morlet_interval_stats(%s::regclass, %s, %s, %s)", args)
        if len(raw) != 8 * (end - start) or st["sample_count"] != end - start:
            raise ValueError("incomplete source interval")
        values = {"minimum": st["min"], "maximum": st["max"], "mean": st["mean"], "rms": st["rms"]}
        source_sha = hashlib.sha256(raw).hexdigest()
        provenance = {"start": a[0], "end": b[0], "time_axis_version": row["time_axis_version"],
                      "interpretation_revision": row["interpretation_revision"], "calculation": CALCULATION}
        provenance = json.loads(json.dumps(provenance, default=str))
        payload = digest({"source_sha256": source_sha, "values": {k: repr(v) for k, v in values.items()},
                          "provenance": provenance, "specification": row["specification"]})
        # the ledger row and its downstream claim commit together or not at all, also when a caller catches the
        # refusal and commits the rest of its transaction
        with self.conn.transaction():
            self.conn.execute("""INSERT INTO morlet_bridge.ledger (source_id, start_sample, end_sample, time_ns,
                end_time_ns, sample_count, minimum, maximum, mean, rms, source_sha256, payload_sha256, provenance)
                VALUES (%s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s) ON CONFLICT DO NOTHING""",
                (source_id, start, end, int(t0), int(t1), st["sample_count"], *(values[k] for k in STATS),
                 source_sha, payload, Jsonb(provenance)))
            led = self.one("""SELECT * FROM morlet_bridge.ledger
                WHERE source_id = %s AND start_sample = %s AND end_sample = %s FOR UPDATE""", (source_id, start, end))
            expected = {"time_ns": int(t0), "end_time_ns": int(t1), "sample_count": st["sample_count"],
                        "source_sha256": source_sha, "payload_sha256": payload, "provenance": provenance, **values}
            # floats by repr, so -0.0 and 0.0 or NaN payloads count as different; provenance (jsonb) by value
            if any((led[k] != v) if k == "provenance" else (repr(led[k]) != repr(v)) for k, v in expected.items()):
                raise ValueError("conflicting metric retry: the source or the calculated payload changed")
            self._claim_point(row, int(t0), led["ledger_id"])
        return led["ledger_id"]

    def _claim_point(self, row, time_ns, ledger_id):
        """Downstream identity (#657): a line-protocol store keeps one point per measurement, tags (asset, channel,
        calculation) and timestamp, so a second ledger row at the same identity would replace the first there. The
        primary key of morlet_bridge.points refuses it, whether it comes from another recording, another interval of
        the same recording (a clock reset) or a concurrent transaction whose snapshot cannot see the first. An
        identical retry finds its own ledger row and is a no-op."""
        key = (row["asset"], row["channel"], row["calculation"], time_ns)
        own = self.one("""SELECT ledger_id FROM morlet_bridge.points
            WHERE asset = %s AND channel = %s AND calculation = %s AND time_ns = %s""", key)
        if own and own["ledger_id"] == ledger_id:
            return
        clash = None if own is None else self.one("""SELECT s.recording_id, l.start_sample FROM morlet_bridge.ledger l
            JOIN morlet_bridge.sources s USING (source_id) WHERE l.ledger_id = %s""", (own["ledger_id"],))
        if clash is None:
            try:
                with self.conn.transaction():                       # a savepoint, so the error stays catchable
                    self.conn.execute("""INSERT INTO morlet_bridge.points (asset, channel, calculation, time_ns,
                        ledger_id) VALUES (%s, %s, %s, %s, %s)""", (*key, ledger_id))
                return
            except (psycopg.errors.UniqueViolation, psycopg.errors.SerializationFailure):
                clash = {"recording_id": "a concurrent publication", "start_sample": None}
        where = (f"recording {clash['recording_id']} (sample {clash['start_sample']})" if clash["start_sample"]
                 is not None else clash["recording_id"])
        raise ValueError(f"{where} already holds asset {row['asset']!r}, channel {row['channel']!r}, calculation "
                         f"{row['calculation']!r} at {time_ns} ns; a second point there would replace it downstream")

    def _upgrade(self):
        """Schema version 1 (before #657) to 2, in its own READ COMMITTED transaction before any publication snapshot,
        so a concurrent first publication waits on the lock and then sees the new version. It creates
        morlet_bridge.points, claims the identities of existing ledger rows and sets version 2, which older writers
        refuse to publish on. If existing rows already collide, publication stops until they are reviewed:
        downstream, one of them has replaced the other."""
        if getattr(self, "_schema_current", False):
            return
        with self.conn.transaction():
            self.conn.execute("SELECT pg_advisory_xact_lock(hashtextextended('morlet-bridge-upgrade-657', 0))")
            version = self.one("SELECT schema_version FROM morlet_bridge.config")["schema_version"]
            if version == 1:
                # every publication reads config in its transaction (_write_context), so this waits for version-1
                # writers in flight, whose ledger rows the backfill must include, and holds new ones until version 2
                self.conn.execute("LOCK TABLE morlet_bridge.config IN ACCESS EXCLUSIVE MODE")
                version = self.one("SELECT schema_version FROM morlet_bridge.config")["schema_version"]
            if version == 1:
                clashes = self.all("""SELECT array_agg(l.ledger_id ORDER BY l.ledger_id) AS ledger_ids
                    FROM morlet_bridge.ledger l JOIN morlet_bridge.sources s USING (source_id)
                    GROUP BY s.asset, s.channel, s.calculation, l.time_ns HAVING count(*) > 1 ORDER BY 1 LIMIT 10""")
                if clashes:
                    raise ValueError("existing ledger rows share a downstream identity (asset, channel, calculation, "
                                     "time), so one replaced the other downstream (#657): ledger_ids "
                                     + "; ".join(",".join(map(str, c["ledger_ids"])) for c in clashes)
                                     + ". Review them before publishing again")
                ddl = Path(__file__).with_name("schema.sql").read_text()
                at = ddl.index("CREATE TABLE morlet_bridge.points")
                self.conn.execute(ddl[at:ddl.index(";", at) + 1])
                self.conn.execute("""INSERT INTO morlet_bridge.points (asset, channel, calculation, time_ns, ledger_id)
                    SELECT s.asset, s.channel, s.calculation, l.time_ns, l.ledger_id FROM morlet_bridge.ledger l
                    JOIN morlet_bridge.sources s USING (source_id)""")
                self.conn.execute("REVOKE ALL ON morlet_bridge.points FROM PUBLIC")
                self.conn.execute("ALTER TABLE morlet_bridge.config DROP CONSTRAINT config_schema_version_check")
                self.conn.execute("UPDATE morlet_bridge.config SET schema_version = 2")
                self.conn.execute("""ALTER TABLE morlet_bridge.config
                    ADD CONSTRAINT config_schema_version_check CHECK (schema_version = 2)""")
            elif version != SCHEMA_VERSION:
                return                        # newer or unknown: _write_context refuses to publish
        self._schema_current = True

    def drain(self, source_id, max_windows=100):
        """Publish complete windows after the source's progress, one transaction each. Restart-safe and bounded."""
        integer(max_windows, "max_windows")
        if not 1 <= max_windows <= 10000:
            raise ValueError("max_windows must be in 1..10000")
        done = 0
        for _ in range(max_windows):
            with self.transaction():
                row, received = self._registered(source_id)
                start = row["processed_end"]
                end = start + row["window_samples"]
                if end > received:
                    break
                self.publish(source_id, start, end)
                self.conn.execute("UPDATE morlet_bridge.sources SET processed_end = %s WHERE source_id = %s",
                                  (end, source_id))
            done += 1
        return {"published_windows": done, **self.status(source_id)}

    def status(self, source_id):
        row, received = self._registered(source_id)
        complete = received // row["window_samples"] * row["window_samples"]
        return {"source_id": source_id, "received_end": received, "processed_end": row["processed_end"],
                "pending_complete_samples": complete - row["processed_end"],
                "partial_tail_samples": received - complete, "complete": complete == row["processed_end"]}

    # ---- sinks
    def add_sink(self, name, kind, target=None, options=None):
        remote = kind == "postgres" and "remote_dsn_env" in (options or {})
        if remote:
            # a table on another PostgreSQL server; its connection string is read from this environment variable
            # at delivery time and never stored here
            target = target or "morlet_bridge.metrics"
            if set(options) != {"remote_dsn_env"} or not ENV_NAME.match(str(options["remote_dsn_env"])):
                raise ValueError("a remote postgres sink takes only remote_dsn_env, an environment variable name "
                                 "such as MORLET_SINK_TRENDS_DSN")
            if not REMOTE_TARGET.match(target):
                raise ValueError("a remote target must be schema.table in lower case (unquoted identifiers)")
        elif kind == "postgres":
            target = target or "morlet_bridge.metrics"
            rel = self.one("SELECT format('%%I.%%I', n.nspname, c.relname) AS q FROM pg_class c "
                           "JOIN pg_namespace n ON n.oid = c.relnamespace WHERE c.oid = to_regclass(%s)", (target,))
            if not rel:
                raise ValueError("sink target table unavailable")
            target = rel["q"]
        elif kind not in ("line", "influx") or target is not None:
            raise ValueError("kind must be 'postgres' (with a target table), 'line' or 'influx'")
        else:
            if kind == "influx":
                o = options or {}
                u = urllib.parse.urlsplit(o.get("url", ""))
                if u.scheme not in ("http", "https") or not u.hostname or u.username or u.password or u.query:
                    raise ValueError("an influx sink needs url http(s)://host:port, without credentials or query "
                                     "(credentials come from INFLUX_TOKEN or INFLUX_USERNAME/INFLUX_PASSWORD)")
                if not (o.get("db") or (o.get("org") and o.get("bucket"))):
                    raise ValueError("an influx sink needs db (InfluxDB 1.x and 3) or org and bucket (2.x)")
                self._allow_influx_kind()
            tags = (options or {}).get("tags", {})
            if not isinstance(tags, dict) or any(
                    not isinstance(k, str) or not isinstance(v, str) or not k or not v or "\n" in k + v or "\r" in k + v
                    or k in RESERVED_TAG_KEYS or k.startswith("_") for k, v in tags.items()):
                raise ValueError("line sink tags must map nonempty strings without line breaks to nonempty strings; "
                                 "the series tags, the point's field names, time and keys starting with _ "
                                 "(reserved by InfluxDB) are not allowed")
        self.conn.execute("""INSERT INTO morlet_bridge.sinks (name, kind, target, options) VALUES (%s, %s, %s, %s)
            ON CONFLICT (name) DO NOTHING""", (name, kind, target, Jsonb(options or {})))
        row = self.one("SELECT * FROM morlet_bridge.sinks WHERE name = %s", (name,))
        if (row["kind"], row["target"], row["options"]) != (kind, target, options or {}):
            raise ValueError("conflicting sink definition")
        return row["sink_id"]

    def _allow_influx_kind(self):
        """Schemas installed from main before the influx sink existed allow only postgres and line sinks."""
        check = self.one("""SELECT pg_get_constraintdef(oid) AS d FROM pg_constraint
            WHERE conrelid = 'morlet_bridge.sinks'::regclass AND conname = 'sinks_kind_check'""")
        if check and "influx" not in check["d"]:
            self.conn.execute("ALTER TABLE morlet_bridge.sinks DROP CONSTRAINT sinks_kind_check, ADD CONSTRAINT "
                              "sinks_kind_check CHECK (kind IN ('postgres', 'line', 'influx'))")

    def _sink(self, name):
        row = self.one("SELECT * FROM morlet_bridge.sinks WHERE name = %s", (name,))
        if not row:
            raise ValueError(f"no sink {name!r}")
        return row

    PENDING = """SELECT l.*, s.asset, s.channel, s.calculation, s.collection, s.recording_id,
        s.interpretation_revision FROM morlet_bridge.ledger l JOIN morlet_bridge.sources s USING (source_id)
        WHERE NOT EXISTS (SELECT 1 FROM morlet_bridge.deliveries d WHERE d.sink_id = %s AND d.ledger_id = l.ledger_id)
        ORDER BY l.ledger_id LIMIT %s"""

    def deliver(self, name, limit=1000):
        """PostgreSQL sink: copy undelivered ledger rows into the target table and record their delivery in the
        same transaction. An existing target row must equal the ledger, so a changed copy is reported, not hidden.
        InfluxDB sink: write them over HTTP and record them after InfluxDB acknowledged the write."""
        sink = self._sink(name)
        if sink["kind"] == "influx":
            return self._deliver_influx(sink, limit)
        if sink["kind"] != "postgres":
            raise ValueError("deliver is for postgres and influx sinks; use lines() for a line sink")
        if "remote_dsn_env" in sink["options"]:
            return self._deliver_remote(sink, limit)
        resolved = self.one("SELECT format('%%I.%%I', n.nspname, c.relname) AS q FROM pg_class c JOIN pg_namespace n "
                            "ON n.oid = c.relnamespace WHERE c.oid = to_regclass(%s)", (sink["target"],))
        if not resolved or resolved["q"] != sink["target"]:
            raise ValueError(f"sink {name}: target table {sink['target']} unavailable")
        target = sql.SQL(resolved["q"])         # quoted by format('%I.%I') above
        cols = ("ledger_id", "time_ns", "end_time_ns", "asset", "channel", "calculation", "collection",
                "recording_id", "start_sample", "end_sample", "sample_count", *STATS, "interpretation_revision")
        try:
            with self.conn.transaction():
                self.conn.execute("SELECT pg_advisory_xact_lock(hashtextextended(%s, 0))",
                                  (f"morlet-bridge-sink-{sink['sink_id']}",))
                rows = self.all(self.PENDING, (sink["sink_id"], limit))
                for r in rows:
                    self.conn.execute(sql.SQL("INSERT INTO {} ({}) VALUES ({}) ON CONFLICT (time_ns, ledger_id) DO NOTHING")
                                      .format(target, sql.SQL(", ").join(map(sql.Identifier, cols)),
                                              sql.SQL(", ").join(sql.Placeholder() * len(cols))),
                                      [r[c] for c in cols])
                    got = self.one(sql.SQL("SELECT {} FROM {} WHERE time_ns = %s AND ledger_id = %s").format(
                        sql.SQL(", ").join(map(sql.Identifier, cols)), target), (r["time_ns"], r["ledger_id"]))
                    if any(repr(got[c]) != repr(r[c]) for c in cols):
                        raise ValueError(f"sink {name}: target row {r['ledger_id']} differs from the ledger")
                    self.conn.execute("INSERT INTO morlet_bridge.deliveries (sink_id, ledger_id) VALUES (%s, %s)",
                                      (sink["sink_id"], r["ledger_id"]))
                if rows:
                    self.conn.execute("UPDATE morlet_bridge.sinks SET last_delivery_at = clock_timestamp() "
                                      "WHERE sink_id = %s", (sink["sink_id"],))
        except (ValueError, psycopg.Error) as exc:
            self._error(sink["sink_id"], exc)
            raise
        return len(rows)

    # ---- PostgreSQL sink on another server (#654)
    def remote(self, sink):
        """A connection to a remote sink's server, from the environment variable the sink names."""
        var = sink["options"]["remote_dsn_env"]
        dsn = os.environ.get(var)
        if not dsn:
            raise ValueError(f"sink {sink['name']}: set {var} to the target server's connection string")
        return psycopg.connect(dsn, autocommit=True, connect_timeout=10, application_name="morlet-bridge",
                               options="-c statement_timeout=60000 -c lock_timeout=10000", row_factory=dict_row)

    @staticmethod
    def _target_sql(target):
        schema, table = target.split(".")
        return sql.Identifier(schema, table)

    def install_target(self, name):
        """Create the remote sink's target table (and its schema) if missing, with the columns and key of
        morlet_bridge.metrics. An existing table is left as it is."""
        sink = self._sink(name)
        if sink["kind"] != "postgres" or "remote_dsn_env" not in sink["options"]:
            raise ValueError("install-target is for remote postgres sinks")
        schema = sink["target"].split(".")[0]
        t = self._target_sql(sink["target"])
        cols = sql.SQL(", ").join(sql.SQL("{} {}").format(sql.Identifier(c), sql.SQL(ty)) for c, ty in METRIC_COLUMNS)
        with self.remote(sink) as rc, rc.transaction():
            rc.execute(sql.SQL("CREATE SCHEMA IF NOT EXISTS {}").format(sql.Identifier(schema)))
            rc.execute(sql.SQL("CREATE TABLE IF NOT EXISTS {} ({}, PRIMARY KEY (time_ns, ledger_id))").format(t, cols))
            rc.execute(sql.SQL("CREATE INDEX IF NOT EXISTS {} ON {} (ledger_id)").format(
                sql.Identifier(sink["target"].split(".")[1] + "_ledger_id_idx"), t))
            rc.execute(sql.SQL("CREATE INDEX IF NOT EXISTS {} ON {} (asset, channel, time_ns)").format(
                sql.Identifier(sink["target"].split(".")[1] + "_asset_channel_time_ns_idx"), t))
        return {"sink": name, "target": sink["target"]}

    def _deliver_remote(self, sink, limit):
        """Effectively once: the pending rows are copied into the remote table in one remote transaction (existing
        identical rows kept), every row is compared with the ledger, floats by their bits, and only after the remote
        commit is the delivery recorded here. After a crash in between, the next round finds identical rows and just
        records them; a differing row fails the whole batch and is reported, never overwritten."""
        t = self._target_sql(sink["target"])
        names = sql.SQL(", ").join(map(sql.Identifier, COLS))
        differs = sql.SQL(" OR ").join(
            sql.SQL("float8send(t.{c}) IS DISTINCT FROM float8send(i.{c})" if c in STATS
                    else "t.{c} IS DISTINCT FROM i.{c}").format(c=sql.Identifier(c)) for c in COLS)
        try:
            with self.conn.transaction():
                self.conn.execute("SELECT pg_advisory_xact_lock(hashtextextended(%s, 0))",
                                  (f"morlet-bridge-sink-{sink['sink_id']}",))
                rows = self.all(self.PENDING, (sink["sink_id"], limit))
                if not rows:
                    return 0
                with self.remote(sink) as rc:
                    with rc.transaction():
                        rc.execute(sql.SQL("CREATE TEMP TABLE morlet_bridge_incoming ({}) ON COMMIT DROP").format(
                            sql.SQL(", ").join(sql.SQL("{} {}").format(sql.Identifier(c), sql.SQL(ty))
                                               for c, ty in METRIC_COLUMNS)))
                        with rc.cursor().copy(sql.SQL("COPY morlet_bridge_incoming ({}) FROM STDIN").format(names)) as cp:
                            for r in rows:
                                cp.write_row([r[c] for c in COLS])
                        rc.execute(sql.SQL("INSERT INTO {} ({}) SELECT {} FROM morlet_bridge_incoming "
                                           "ON CONFLICT (time_ns, ledger_id) DO NOTHING").format(t, names, names))
                        bad = rc.execute(sql.SQL(
                            "SELECT i.ledger_id, t.ledger_id IS NULL AS missing FROM morlet_bridge_incoming i "
                            "LEFT JOIN {} t ON t.time_ns = i.time_ns AND t.ledger_id = i.ledger_id "
                            "WHERE t.ledger_id IS NULL OR {} ORDER BY i.ledger_id LIMIT 10").format(t, differs)).fetchall()
                        if bad:
                            raise ValueError(f"sink {sink['name']}: remote rows differ from the ledger (ledger_id "
                                             f"{', '.join(str(b['ledger_id']) for b in bad)}); nothing was delivered")
                for r in rows:                                   # the remote transaction has committed
                    self.conn.execute("""INSERT INTO morlet_bridge.deliveries (sink_id, ledger_id) VALUES (%s, %s)
                        ON CONFLICT DO NOTHING""", (sink["sink_id"], r["ledger_id"]))
                self.conn.execute("UPDATE morlet_bridge.sinks SET last_delivery_at = clock_timestamp(), "
                                  "last_error = NULL WHERE sink_id = %s", (sink["sink_id"],))
        except (ValueError, psycopg.Error) as exc:
            self._error(sink["sink_id"], exc)
            raise
        return len(rows)

    def verify_postgres(self, name, limit=1000):
        """Read the newest `limit` delivered rows of a postgres sink (local or remote) back from its target table and
        compare every column with the ledger, floats by their bits."""
        sink, rows = self.delivered_rows(name, limit)
        if sink["kind"] != "postgres":
            raise ValueError("verify_postgres is for postgres sinks")
        out = {"sink": name, "checked": len(rows), "missing": 0, "differing": 0, "examples": []}
        if rows:
            remote = "remote_dsn_env" in sink["options"]
            t = self._target_sql(sink["target"]) if remote else sql.SQL(sink["target"])   # local: quoted at add_sink
            # floats as their eight bytes (float8send) on both sides: text would hide NaN payloads
            def select(source):
                return sql.SQL("SELECT {} FROM {} WHERE ledger_id = ANY(%s)").format(sql.SQL(", ").join(
                    sql.SQL("float8send({c}) AS {c}" if c in STATS else "{c}").format(c=sql.Identifier(c))
                    for c in COLS), source)
            ids = [r["ledger_id"] for r in rows]
            if remote:
                with self.remote(sink) as rc:
                    got = rc.execute(select(t), (ids,)).fetchall()
            else:
                got = self.all(select(t), (ids,))
            bits = {b["ledger_id"]: b for b in self.all(select(sql.SQL(
                "(SELECT l.*, s.asset, s.channel, s.calculation, s.collection, s.recording_id, s.interpretation_revision FROM "
                "morlet_bridge.ledger l JOIN morlet_bridge.sources s USING (source_id)) x")), (ids,))}
            have = {(g["time_ns"], g["ledger_id"]): g for g in got}
            for r in rows:
                r = {**r, **{c: bits[r["ledger_id"]][c] for c in STATS}}
                g = have.get((r["time_ns"], r["ledger_id"]))
                if g is None:
                    out["missing"] += 1
                    out["examples"].append({"ledger_id": r["ledger_id"], "problem": "missing"})
                    continue
                bad = [c for c in COLS if repr(g[c]) != repr(r[c])]
                if bad:
                    out["differing"] += 1
                    out["examples"].append({"ledger_id": r["ledger_id"], "problem": "differs", "fields": bad})
        out["examples"] = out["examples"][:10]
        out["ok"] = not out["missing"] and not out["differing"]
        return out

    def _error(self, sink_id, exc):
        if self.conn.info.transaction_status == TransactionStatus.IDLE:
            self.conn.execute("UPDATE morlet_bridge.sinks SET last_error = %s, last_error_at = clock_timestamp() "
                              "WHERE sink_id = %s", (str(exc)[:500], sink_id))

    def lines(self, name, write, limit=1000):
        """Line-protocol sink: write undelivered rows with `write(text)`, then record them as delivered. If the
        process stops in between, the rows are written again on the next call (at least once)."""
        sink = self._sink(name)
        if sink["kind"] != "line":
            raise ValueError("lines is for line sinks")
        measurement = sink["options"].get("measurement", "morlet_metric")
        extra = sink["options"].get("tags", {})
        rows = self.all(self.PENDING, (sink["sink_id"], limit))
        if not rows:
            return 0
        write("".join(line(measurement, r, extra) + "\n" for r in rows))
        with self.conn.transaction():
            for r in rows:
                self.conn.execute("""INSERT INTO morlet_bridge.deliveries (sink_id, ledger_id) VALUES (%s, %s)
                    ON CONFLICT DO NOTHING""", (sink["sink_id"], r["ledger_id"]))
            self.conn.execute("UPDATE morlet_bridge.sinks SET last_delivery_at = clock_timestamp(), last_error = NULL "
                              "WHERE sink_id = %s", (sink["sink_id"],))
        return len(rows)

    def _deliver_influx(self, sink, limit):
        o = sink["options"]
        measurement = o.get("measurement", "morlet_metric")
        rows = self.all(self.PENDING, (sink["sink_id"], limit))
        if not rows:
            return 0
        body = "".join(line(measurement, r, o.get("tags", {})) + "\n" for r in rows).encode()
        try:
            influx_write(o, body)
        except InfluxError as exc:
            self._error(sink["sink_id"], exc)
            raise
        with self.conn.transaction():                  # only after InfluxDB acknowledged the batch
            for r in rows:
                self.conn.execute("""INSERT INTO morlet_bridge.deliveries (sink_id, ledger_id) VALUES (%s, %s)
                    ON CONFLICT DO NOTHING""", (sink["sink_id"], r["ledger_id"]))
            self.conn.execute("UPDATE morlet_bridge.sinks SET last_delivery_at = clock_timestamp(), last_error = NULL "
                              "WHERE sink_id = %s", (sink["sink_id"],))
        return len(rows)

    def delivered_rows(self, name, limit):
        """The newest `limit` rows delivered to a sink, with what a point carries, for verification."""
        sink = self._sink(name)
        return sink, self.all(self.PENDING.replace("WHERE NOT EXISTS", "WHERE EXISTS").replace(
            "ORDER BY l.ledger_id LIMIT %s", "ORDER BY l.ledger_id DESC LIMIT %s"), (sink["sink_id"], limit))

    def sink_status(self, name):
        sink = self._sink(name)
        r = self.one("""SELECT (SELECT count(*) FROM morlet_bridge.ledger) AS published,
            (SELECT count(*) FROM morlet_bridge.deliveries WHERE sink_id = %s) AS delivered""", (sink["sink_id"],))
        return {"sink": name, "kind": sink["kind"], "published": r["published"], "delivered": r["delivered"],
                "pending": r["published"] - r["delivered"], "last_delivery_at": sink["last_delivery_at"],
                "last_error": sink["last_error"], "last_error_at": sink["last_error_at"]}


# ---- InfluxDB over HTTP (credentials from the environment only)
class InfluxError(RuntimeError):
    pass


def _http(url, data=None, headers=None, timeout=30):
    req = urllib.request.Request(url, data=data, headers=headers or {})
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            return r.status, {k.lower(): v for k, v in r.headers.items()}, r.read()
    except urllib.error.HTTPError as exc:
        raise InfluxError(f"InfluxDB answered {exc.code}: {exc.read()[:300].decode('utf-8', 'replace')}") from None
    except urllib.error.URLError as exc:
        raise InfluxError(f"cannot reach InfluxDB at {url.split('?')[0]}: {exc.reason}") from None


def influx_auth(major):
    """The Authorization header for InfluxDB `major`: 3 takes a token as Bearer, 2.x as Token, 1.x a token (as Token)
    or a user and password (Basic)."""
    token = os.environ.get("INFLUX_TOKEN")
    if token:
        return {"Authorization": f"{'Bearer' if major == '3' else 'Token'} {token}"}
    user = os.environ.get("INFLUX_USERNAME")
    if user and major == "1":
        cred = base64.b64encode(f"{user}:{os.environ.get('INFLUX_PASSWORD', '')}".encode()).decode()
        return {"Authorization": f"Basic {cred}"}
    if user:
        raise InfluxError(f"InfluxDB {major} needs a token in INFLUX_TOKEN; a user and password work only for 1.x")
    return {}


def influx_version(url):
    """The server's version from /ping. 1.x and 2.x answer without credentials; InfluxDB 3 answers 401 unless it
    gets a token, so on a 401 the ping is repeated with the token as Bearer."""
    try:
        _, headers, _ = _http(url.rstrip("/") + "/ping")
    except InfluxError as exc:
        token = os.environ.get("INFLUX_TOKEN")
        if "answered 401" not in str(exc) or not token:
            raise
        _, headers, _ = _http(url.rstrip("/") + "/ping", headers={"Authorization": f"Bearer {token}"})
    v = headers.get("x-influxdb-version", "").lstrip("v")
    if not v:
        raise InfluxError("no X-Influxdb-Version header from /ping: is this InfluxDB?")
    return v


def influx_write(options, body):
    """Write a line-protocol batch with nanosecond timestamps to the endpoint of the server's version: 1.x /write,
    2.x /api/v2/write, 3 /api/v3/write_lp. Raises InfluxError unless InfluxDB acknowledged the whole batch."""
    url = options["url"].rstrip("/")
    major = influx_version(url).split(".")[0]
    needed = {"1": ("db",), "2": ("org", "bucket"), "3": ("db",)}.get(major)
    if needed is None:
        raise InfluxError(f"InfluxDB {major} is not supported (1.x, 2.x and 3 are)")
    missing = [k for k in needed if not options.get(k)]
    if missing:
        raise InfluxError(f"the server is InfluxDB {major}; the sink needs {' and '.join(missing)}")
    if major == "1":
        target = "/write?" + urllib.parse.urlencode({"db": options["db"], "precision": "n"})
    elif major == "2":
        target = "/api/v2/write?" + urllib.parse.urlencode(
            {"org": options["org"], "bucket": options["bucket"], "precision": "ns"})
    else:
        target = "/api/v3/write_lp?" + urllib.parse.urlencode({"db": options["db"], "precision": "nanosecond"})
    status, _, _ = _http(url + target, data=body,
                         headers={**influx_auth(major), "Content-Type": "text/plain; charset=utf-8"})
    if status // 100 != 2:
        raise InfluxError(f"InfluxDB answered {status}")
    return major


# ---- InfluxDB line protocol (https://docs.influxdata.com/influxdb/v2/reference/syntax/line-protocol/)
def _escape_key(s):
    return s.replace("\\", "\\\\").replace(",", "\\,").replace("=", "\\=").replace(" ", "\\ ").replace("\n", "\\n")


def _escape_measurement(s):
    return s.replace("\\", "\\\\").replace(",", "\\,").replace(" ", "\\ ").replace("\n", "\\n")


def _string(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n") + '"'


def line(measurement, r, extra_tags=None):
    """One point per ledger row. Tags (indexed) are asset, channel and calculation, plus the sink's fixed
    extra_tags (such as site), so the series count does not grow with recordings; the recording, its interval and
    the ledger ID are fields, enough to open the
    original samples. Floats are written in Python's shortest round-trip form, so they parse back to the same
    float64; NaN and infinities have no line-protocol form and are left out and named in `nonfinite`."""
    # extra_tags: fixed per sink, e.g. {"site": "plant-a"}, so several MorletDB databases can share one bucket
    keys = {**(extra_tags or {}), **{k: str(r[k]) for k in ("asset", "calculation", "channel")}}
    tags = ",".join(f"{_escape_key(k)}={_escape_key(v)}" for k, v in sorted(keys.items()))
    fields, nonfinite = [], []
    for k in STATS:
        v = r[k]
        if v is None or not math.isfinite(v):
            nonfinite.append(k)
        else:
            fields.append(f"{k}={float(v)!r}")
    fields += [f"sample_count={int(r['sample_count'])}i", f"start_sample={int(r['start_sample'])}i",
               f"end_sample={int(r['end_sample'])}i", f"ledger_id={int(r['ledger_id'])}i",
               f"end_time_ns={int(r['end_time_ns'])}i", f"recording_id={_string(r['recording_id'])}",
               f"collection={_string(r['collection'])}"]
    if r.get("interpretation_revision") is not None:
        fields.append(f"interpretation_revision={int(r['interpretation_revision'])}i")
    if nonfinite:
        fields.append(f"nonfinite={_string(','.join(nonfinite))}")
    return f"{_escape_measurement(measurement)},{tags} {','.join(fields)} {int(r['time_ns'])}"
