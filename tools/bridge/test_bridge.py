"""Metric bridge (#639). Line-protocol encoding runs without a database. The rest needs MORLET_BRIDGE_TEST_DSN: a
PostgreSQL server with pg_morlet SQL 0.3.18 or later where the role may create databases and roles; each test
gets its own database.

  MORLET_BRIDGE_TEST_DSN='host=localhost port=28817 dbname=postgres' python -m unittest discover -s tools/bridge
"""
import base64
import hashlib
import io
import json
import math
import os
from pathlib import Path
import secrets
import struct
import subprocess
import sys
import threading
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from morlet_bridge import Bridge, line  # noqa: E402

DSN = os.environ.get("MORLET_BRIDGE_TEST_DSN")
T0 = 1767225600000000000
VALUES = [-0.0, 1.0, -1.0, 2.0] * 256          # mean 0.5, RMS sqrt(1.5), min -1, max 2, signed zero first
RAW = struct.pack("<1024d", *VALUES)


def row(**kw):
    r = {"asset": "pump A", "channel": "vib,x", "calculation": "interval-stats-v1", "minimum": -1.0,
         "maximum": 2.0, "mean": 0.1, "rms": 1.2247448713915890, "sample_count": 1024, "start_sample": 0,
         "end_sample": 1024, "ledger_id": 7, "end_time_ns": T0 + 10 ** 9, "recording_id": 'r"1',
         "collection": "public.signals", "interpretation_revision": None, "time_ns": T0}
    r.update(kw)
    return r


class LineProtocol(unittest.TestCase):
    def test_tags_fields_and_timestamp(self):
        self.assertEqual(
            line("morlet metric", row()),
            'morlet\\ metric,asset=pump\\ A,calculation=interval-stats-v1,channel=vib\\,x '
            'minimum=-1.0,maximum=2.0,mean=0.1,rms=1.224744871391589,sample_count=1024i,start_sample=0i,'
            'end_sample=1024i,ledger_id=7i,end_time_ns=1767225601000000000i,recording_id="r\\"1",'
            'collection="public.signals" 1767225600000000000')

    def test_floats_round_trip_and_nonfinite_values_are_named_not_written(self):
        for v in (0.1, -0.0, 5e-324, 1.7976931348623157e308, math.sqrt(1.5)):
            text = line("m", row(mean=v))
            written = text.split("mean=")[1].split(",")[0]
            self.assertEqual(struct.pack("<d", float(written)), struct.pack("<d", v))
        text = line("m", row(rms=float("nan"), maximum=float("inf"), interpretation_revision=2))
        self.assertNotIn("rms=", text)
        self.assertNotIn("maximum=", text)
        self.assertIn('nonfinite="maximum,rms"', text)
        self.assertIn("interpretation_revision=2i", text)

    def test_fixed_sink_tags_are_sorted_with_the_series_tags(self):
        self.assertTrue(line("m", row(), {"site": "plant a", "zone": "3"}).startswith(
            "m,asset=pump\\ A,calculation=interval-stats-v1,channel=vib\\,x,site=plant\\ a,zone=3 "))


class DatabaseBase(unittest.TestCase):
    """Helpers: a fresh database per test with pg_morlet, the bridge and recording "a"."""
    @classmethod
    def setUpClass(cls):
        import psycopg
        cls.psycopg = psycopg

    def connect(self, db=None, **kw):
        dsn = self.psycopg.conninfo.make_conninfo(DSN, **({"dbname": db} if db else {}), **kw)
        return self.psycopg.connect(dsn, autocommit=True, options="-c statement_timeout=30000 -c lock_timeout=10000")

    def setUp(self):
        from psycopg import sql
        from psycopg.types.json import Jsonb
        self.sql, self.Jsonb = sql, Jsonb
        self.db = "bridge_" + secrets.token_hex(5)
        with self.connect() as c:
            c.execute(sql.SQL("CREATE DATABASE {}").format(sql.Identifier(self.db)))
        self.dsn = self.psycopg.conninfo.make_conninfo(DSN, dbname=self.db)
        self.c = self.connect(self.db)
        self.c.execute("CREATE EXTENSION pg_morlet")
        self.c.execute("SELECT morlet_create_stream_collection('public','signals')")
        self.b = Bridge(self.c)
        self.b.install()
        self.start("a")
        self.append("a", 0)
        with self.b.transaction():
            self.sid = self.b.register("public.signals", "a", "pump-A", "vib-x", 1024)
        self.roles = []

    def tearDown(self):
        self.c.close()
        with self.connect() as c:
            c.execute(self.sql.SQL("DROP DATABASE {} WITH (FORCE)").format(self.sql.Identifier(self.db)))
            for r in self.roles:
                c.execute(self.sql.SQL("DROP ROLE IF EXISTS {}").format(self.sql.Identifier(r)))

    def start(self, rid, rate=1024, ns=T0):
        self.c.execute("SELECT morlet_start_recording('signals',%s,%s,'vibration','g',%s,extractor=>'none')",
                       (rid, rate, self.Jsonb({"start_ns": ns})))

    def append(self, rid, offset, values=VALUES):
        self.c.execute("SELECT morlet_append_chunk('signals',%s,%s,%s::float8[])", (rid, offset, values))

    def scalar(self, q, args=()):
        return self.c.execute(q, args).fetchone()[0]



@unittest.skipUnless(DSN, "needs MORLET_BRIDGE_TEST_DSN")
class Database(DatabaseBase):
    # ---- publication
    def test_publication_is_exact_atomic_and_retry_safe(self):
        with self.b.transaction():
            lid = self.b.publish(self.sid, 0, 1024)
            self.assertEqual(self.b.publish(self.sid, 0, 1024), lid)            # identical retry: no-op
        r = self.b.one("SELECT * FROM morlet_bridge.ledger")
        self.assertEqual((r["time_ns"], r["end_time_ns"], r["sample_count"], r["minimum"], r["maximum"], r["mean"]),
                         (T0, T0 + 10 ** 9, 1024, -1.0, 2.0, 0.5))
        self.assertAlmostEqual(r["rms"], math.sqrt(1.5), places=15)
        self.assertEqual(r["source_sha256"], hashlib.sha256(RAW).hexdigest())   # signed zero included
        self.assertIsNone(r["provenance"]["interpretation_revision"])
        with self.assertRaises(self.psycopg.errors.DivisionByZero):
            with self.b.transaction():
                self.append("a", 1024)
                self.b.publish(self.sid, 1024, 2048)
                self.c.execute("SELECT 1/0")
        self.assertEqual(self.scalar("SELECT (checkpoint->>'end')::bigint FROM signals"), 1024)
        self.assertEqual(self.scalar("SELECT count(*) FROM morlet_bridge.ledger"), 1)
        for change in ("rms = 99", "time_ns = time_ns + 1", "source_sha256 = repeat('0', 64)",
                       "provenance = provenance || '{\"calculation\": \"other\"}'"):
            with self.subTest(change=change):
                self.c.execute("BEGIN")
                self.c.execute(f"UPDATE morlet_bridge.ledger SET {change}")
                self.c.execute("COMMIT")
                with self.assertRaisesRegex(ValueError, "conflicting metric retry"):
                    with self.b.transaction():
                        self.b.publish(self.sid, 0, 1024)
                self.c.execute("DELETE FROM morlet_bridge.points")      # its downstream identity goes with it
                self.c.execute("DELETE FROM morlet_bridge.ledger")
                with self.b.transaction():
                    self.b.publish(self.sid, 0, 1024)
        with self.assertRaises(self.psycopg.errors.CheckViolation):
            self.c.execute("UPDATE morlet_bridge.ledger SET sample_count = 1000")

    def test_the_generated_end_is_not_specification(self):
        # #698: end_sample is progress. A source registered with it (an earlier bridge after the extension update)
        # stays usable; a plain column of the same name would be specification. Before SQL 0.3.21 the collection
        # gets the same column here: the bridge leaves out every stored generated column, whatever the SQL version.
        if not self.scalar("SELECT count(*) FROM pg_attribute WHERE attrelid = 'signals'::regclass "
                           "AND attname = 'end_sample' AND attgenerated = 's'"):
            self.c.execute("ALTER TABLE signals ADD COLUMN end_sample bigint "
                           "GENERATED ALWAYS AS ((checkpoint->>'end')::bigint) STORED")
        spec = self.b.one("SELECT specification FROM morlet_bridge.sources WHERE source_id = %s", (self.sid,))
        self.assertNotIn("end_sample", spec["specification"])
        self.c.execute("UPDATE morlet_bridge.sources SET specification = specification || '{\"end_sample\": 0}'")
        self.append("a", 1024)
        with self.b.transaction():
            self.b.publish(self.sid, 0, 1024)
        with self.b.transaction():
            self.assertEqual(self.b.register("public.signals", "a", "pump-A", "vib-x", 1024), self.sid)
        self.c.execute("ALTER TABLE signals DROP COLUMN end_sample")
        self.c.execute("ALTER TABLE signals ADD COLUMN end_sample bigint")
        with self.assertRaisesRegex(ValueError, "specification or time axis changed"):
            with self.b.transaction():
                self.b.publish(self.sid, 1024, 2048)

    def test_partial_misaligned_and_outside_publications_are_refused(self):
        self.append("a", 1024)
        for start, end in ((0, 512), (512, 1536), (0, 2048), (2048, 3072)):
            with self.subTest(start=start, end=end), self.assertRaises(ValueError):
                with self.b.transaction():
                    self.b.publish(self.sid, start, end)
        with self.assertRaisesRegex(ValueError, "bridge.transaction"):
            self.b.publish(self.sid, 0, 1024)

    def test_drain_resumes_after_a_terminated_writer(self):
        for k in range(1, 4):
            self.append("a", 1024 * k)
        self.assertEqual(self.b.drain(self.sid, 1)["processed_end"], 1024)
        killer = self.connect(self.db)
        pid = self.scalar("SELECT pg_backend_pid()")
        with self.assertRaises(self.psycopg.OperationalError):
            with self.b.transaction():
                self.b.publish(self.sid, 1024, 2048)
                killer.execute("SELECT pg_terminate_backend(%s)", (pid,))
                self.c.execute("SELECT 1")
        killer.close()
        self.c = self.connect(self.db)
        self.b = Bridge(self.c)
        self.assertEqual(self.scalar("SELECT count(*) FROM morlet_bridge.ledger"), 1)
        st = self.b.drain(self.sid, 10)
        self.assertEqual((st["published_windows"], st["processed_end"], st["complete"]), (3, 4096, True))
        self.assertEqual(self.scalar("SELECT array_agg(start_sample ORDER BY start_sample) FROM morlet_bridge.ledger"),
                         [0, 1024, 2048, 3072])

    def test_anchored_time_and_a_changed_time_axis(self):
        self.c.execute("SELECT morlet_enable_time_anchors('signals')")
        self.start("anch")
        self.append("anch", 0)
        anchors = [{"recording_id": "anch", "sample_offset": n, "utc_ns": T0 + n * 1000000 + 3,
                    "uncertainty_ns": 1, "source": "synthetic"} for n in (0, 1024)]
        self.c.execute("SELECT morlet_add_time_anchors('signals','b1',%s)", (self.Jsonb(anchors),))
        with self.b.transaction():
            sid = self.b.register("public.signals", "anch", "pump-A", "vib-y", 1024)
        self.b.drain(sid, 1)
        r = self.b.one("SELECT * FROM morlet_bridge.ledger WHERE source_id = %s", (sid,))
        self.assertEqual((r["time_ns"], r["end_time_ns"]), (T0 + 3, T0 + 1024 * 1000000 + 3))
        self.assertNotEqual(r["provenance"]["time_axis_version"], "start+rate")
        self.c.execute("SELECT morlet_add_time_anchors('signals','b2',%s)", (self.Jsonb(
            [{"recording_id": "anch", "sample_offset": 512, "utc_ns": T0 + 512 * 1000000 + 9,
              "uncertainty_ns": 1, "source": "synthetic"}]),))
        with self.assertRaisesRegex(ValueError, "time axis changed"):
            self.b.drain(sid, 1)

    def test_an_interpretation_correction_stops_publication(self):
        self.c.execute("SELECT morlet_enable_interpretation('signals')")
        self.start("cal")
        self.append("cal", 0)
        with self.b.transaction():
            sid = self.b.register("public.signals", "cal", "pump-A", "vib-z", 1024)
        self.b.drain(sid, 1)
        self.assertEqual(self.scalar("SELECT interpretation_revision FROM morlet_bridge.sources WHERE source_id=%s",
                                     (sid,)), 0)
        self.assertEqual(self.scalar("SELECT provenance->'interpretation_revision' FROM morlet_bridge.ledger "
                                     "WHERE source_id=%s", (sid,)), 0)
        self.append("cal", 1024)
        self.c.execute("SELECT morlet_correct_interpretation('signals','cal','m/s^2','{\"gain\":9.81}','test')")
        with self.assertRaisesRegex(ValueError, "need review"):
            self.b.drain(sid, 1)
        self.assertEqual(self.scalar("SELECT count(*) FROM morlet_bridge.ledger WHERE source_id=%s", (sid,)), 1)

    def test_a_reverted_correction_still_stops_publication(self):
        # #620: after a correction and its reversal the specification looks unchanged, but the revision moved on
        self.c.execute("SELECT morlet_enable_interpretation('signals')")
        self.c.execute("SELECT morlet_start_recording('signals','rev',1024,'vibration','g',%s,extractor=>'none')",
                       (self.Jsonb({"start_ns": T0, "calibration": {"gain": 1}}),))
        self.append("rev", 0)
        with self.b.transaction():
            sid = self.b.register("public.signals", "rev", "pump-A", "vib-r", 1024)
        spec = self.scalar("SELECT specification FROM morlet_bridge.sources WHERE source_id=%s", (sid,))
        self.c.execute("SELECT morlet_correct_interpretation('signals','rev','g','{\"gain\":2}','wrong gain')")
        self.c.execute("SELECT morlet_correct_interpretation('signals','rev','g','{\"gain\":1}','reverted')")
        self.assertEqual(self.b.source("public.signals", "rev")[1], spec)      # the specification is back
        with self.assertRaisesRegex(ValueError, "interpretation revision changed"):
            self.b.drain(sid, 1)

    def test_sources_with_row_security_are_refused(self):
        self.c.execute("SELECT morlet_create_stream_collection('public','tenant')")
        self.c.execute("SELECT morlet_enable_row_security('tenant')")
        self.c.execute("SELECT morlet_create_stream_collection('public','owned')")
        self.c.execute("ALTER TABLE owned ENABLE ROW LEVEL SECURITY")
        self.c.execute("SELECT morlet_create_stream_collection('public','labels_only')")
        self.c.execute("ALTER TABLE labels_only_segments ENABLE ROW LEVEL SECURITY")
        for coll in ("public.tenant", "public.owned", "public.labels_only"):
            with self.subTest(coll=coll), self.assertRaisesRegex(ValueError, "row security"):
                with self.b.transaction():
                    self.b.register(coll, "x", "pump-A", "vib", 1024)

    def test_two_recordings_never_publish_one_series_at_the_same_time(self):
        self.start("twin")                               # same start time as "a"
        self.append("twin", 0)
        with self.b.transaction():
            twin = self.b.register("public.signals", "twin", "pump-A", "vib-x", 1024)   # same asset and channel
            other = self.b.register("public.signals", "twin", "pump-A", "vib-x", 1024)
        self.assertEqual(twin, other)
        self.b.drain(self.sid, 1)
        with self.assertRaisesRegex(ValueError, "would replace it downstream"):
            self.b.drain(twin, 1)
        self.start("later", ns=T0 + 7)                   # same series, another time: fine
        self.append("later", 0)
        with self.b.transaction():
            later = self.b.register("public.signals", "later", "pump-A", "vib-x", 1024)
        self.assertEqual(self.b.drain(later, 1)["published_windows"], 1)

    # ---- one-shot line output (#659)
    def test_lines_are_flushed_before_their_delivery_is_recorded(self):
        self.b.add_sink("pipe", "line")
        self.b.drain(self.sid, 1)
        code = ("import os, sys; sys.path.insert(0, %r); import cli; "
                "cli.main(['--dsn', os.environ['BRIDGE_TEST_CHILD_DSN'], 'lines', 'pipe']); os._exit(0)"
                ) % str(Path(__file__).resolve().parent)                  # the DSN stays off the command line
        out = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, timeout=60,
                             env={**os.environ, "BRIDGE_TEST_CHILD_DSN": self.dsn})
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertEqual(len(out.stdout.splitlines()), 1)              # written out although the process skipped
        self.assertEqual(self.b.sink_status("pipe")["delivered"], 1)   # Python's final flush

    def test_a_failed_flush_leaves_the_lines_pending(self):
        self.b.add_sink("pipe", "line")
        self.b.drain(self.sid, 1)
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        import cli
        from unittest import mock

        class Broken(io.StringIO):
            def flush(self):
                raise BrokenPipeError("the reader went away")
        with mock.patch.object(sys, "stdout", Broken()), self.assertRaises(BrokenPipeError):
            cli.main(["--dsn", self.dsn, "lines", "pipe"])
        self.assertEqual(self.b.sink_status("pipe")["pending"], 1)

    # ---- downstream identity under concurrency and clock resets (#657)
    def twin_sources(self):
        self.start("twin")                               # same start time and rate as "a"
        self.append("twin", 0)
        with self.b.transaction():
            twin = self.b.register("public.signals", "twin", "pump-A", "vib-x", 1024)
        return twin

    def test_overlapping_snapshots_cannot_both_publish_one_point(self):
        twin = self.twin_sources()
        other = Bridge(self.connect(self.db))
        self.addCleanup(other.conn.close)
        with self.assertRaisesRegex(ValueError, "would replace it downstream"):
            with other.transaction():
                other.one("SELECT count(*) AS n FROM morlet_bridge.ledger")  # B's snapshot, before A commits
                with self.b.transaction():                                  # A publishes and commits
                    self.b.publish(self.sid, 0, 1024)
                other.publish(twin, 0, 1024)                                # B cannot see A's ledger row
        self.assertEqual(self.scalar("SELECT count(*) FROM morlet_bridge.ledger"), 1)
        self.assertEqual(self.scalar("SELECT count(*) FROM morlet_bridge.points"), 1)

    def test_concurrent_publications_wait_and_the_second_is_refused(self):
        twin = self.twin_sources()
        other = Bridge(self.connect(self.db))
        self.addCleanup(other.conn.close)
        done = {}

        def second():
            try:
                with other.transaction():
                    other.publish(twin, 0, 1024)
                done["ok"] = True
            except ValueError as exc:
                done["error"] = str(exc)
        with self.b.transaction():
            self.b.publish(self.sid, 0, 1024)                 # claimed, not yet committed
            t = threading.Thread(target=second)
            t.start()
            t.join(1.0)
            self.assertTrue(t.is_alive())                    # the second waits on the key
        t.join(30)
        self.assertIn("would replace it downstream", done.get("error", ""))
        self.assertEqual(self.scalar("SELECT count(*) FROM morlet_bridge.ledger"), 1)

    def test_a_clock_reset_cannot_publish_two_windows_at_one_time(self):
        self.c.execute("SELECT morlet_enable_time_anchors('signals')")
        self.start("reset")
        self.append("reset", 0)
        self.append("reset", 1024)
        self.append("reset", 2048)
        anchors = [{"recording_id": "reset", "sample_offset": n, "utc_ns": t, "uncertainty_ns": 1,
                    "source": "synthetic", "break_before": brk}
                   for n, t, brk in ((0, T0, False), (1024, T0 + 10 ** 9, False), (2048, T0, True),
                                     (3072, T0 + 10 ** 9, False))]
        self.c.execute("SELECT morlet_add_time_anchors('signals','reset',%s)", (self.Jsonb(anchors),))
        with self.b.transaction():
            sid = self.b.register("public.signals", "reset", "pump-B", "vib-x", 1024)
        with self.b.transaction():
            self.b.publish(sid, 0, 1024)
        with self.assertRaisesRegex(ValueError, r"recording reset \(sample 0\) already holds"):
            with self.b.transaction():
                self.b.publish(sid, 2048, 3072)                # the same time after the reset
        with self.b.transaction():                             # the identical retry is still a no-op
            self.assertEqual(self.b.publish(sid, 0, 1024), 1)
        self.assertEqual(self.scalar("SELECT count(*) FROM morlet_bridge.ledger WHERE source_id = %s", (sid,)), 1)

    def make_version_1(self):
        """The bridge schema as installed before #657: no morlet_bridge.points, schema version 1."""
        self.c.execute("DROP TABLE morlet_bridge.points")
        self.c.execute("ALTER TABLE morlet_bridge.config DROP CONSTRAINT config_schema_version_check")
        self.c.execute("UPDATE morlet_bridge.config SET schema_version = 1")
        self.c.execute("""ALTER TABLE morlet_bridge.config
            ADD CONSTRAINT config_schema_version_check CHECK (schema_version = 1)""")

    def test_schemas_before_657_are_upgraded_and_existing_collisions_stop_publication(self):
        self.append("a", 1024)
        self.b.drain(self.sid, 1)
        self.make_version_1()
        fresh = Bridge(self.connect(self.db))
        self.addCleanup(fresh.conn.close)
        self.assertEqual(fresh.drain(self.sid, 1)["published_windows"], 1)
        self.assertEqual(self.scalar("SELECT schema_version FROM morlet_bridge.config"), 2)
        self.assertEqual(self.scalar("SELECT count(*) FROM morlet_bridge.points"), 2)     # backfilled, then claimed
        # an old schema in which the bug already let two rows share an identity
        twin = self.twin_sources()
        self.make_version_1()
        self.c.execute("""INSERT INTO morlet_bridge.ledger (source_id, start_sample, end_sample, time_ns, end_time_ns,
            sample_count, minimum, maximum, mean, rms, source_sha256, payload_sha256, provenance)
            SELECT %s, start_sample, end_sample, time_ns, end_time_ns, sample_count, minimum, maximum, mean, rms,
              source_sha256, payload_sha256, provenance FROM morlet_bridge.ledger WHERE ledger_id = 1""", (twin,))
        fresh = Bridge(self.connect(self.db))
        self.addCleanup(fresh.conn.close)
        self.append("a", 2048)
        with self.assertRaisesRegex(ValueError, "share a downstream identity .*ledger_ids 1,3"):
            fresh.drain(self.sid, 1)
        self.assertEqual(self.scalar("SELECT schema_version FROM morlet_bridge.config"), 1)
        self.assertIsNone(self.scalar("SELECT to_regclass('morlet_bridge.points')"))

    def test_two_first_publications_on_an_old_schema_upgrade_once(self):
        self.twin_sources()
        self.start("other", ns=T0 + 7)
        self.append("other", 0)
        with self.b.transaction():
            other_sid = self.b.register("public.signals", "other", "pump-C", "vib-x", 1024)
        self.make_version_1()
        bridges = [Bridge(self.connect(self.db)) for _ in range(2)]
        for x in bridges:
            self.addCleanup(x.conn.close)
        errors, barrier = [], threading.Barrier(2)

        def run(x, sid):
            try:
                barrier.wait()
                x.drain(sid, 1)
            except Exception as exc:                   # noqa: BLE001 - collected for the assertion
                errors.append(repr(exc))
        threads = [threading.Thread(target=run, args=a) for a in ((bridges[0], self.sid), (bridges[1], other_sid))]
        for t in threads:
            t.start()
        for t in threads:
            t.join(60)
        self.assertEqual(errors, [])
        self.assertEqual(self.scalar("SELECT count(*) FROM morlet_bridge.points"), 2)
        self.assertEqual(self.scalar("SELECT schema_version FROM morlet_bridge.config"), 2)

    def test_the_upgrade_waits_for_old_writers_in_flight_and_claims_their_rows(self):
        twin = self.twin_sources()
        self.b.drain(self.sid, 1)
        self.make_version_1()
        old = self.connect(self.db)                    # a version-1 writer in the middle of a publication:
        self.addCleanup(old.close)                     # it has checked the version, not yet written its row
        old.autocommit = False
        old.execute("SET lock_timeout = '20s'")
        old.execute("SELECT schema_version FROM morlet_bridge.config")      # as _write_context does
        new = Bridge(self.connect(self.db))
        self.addCleanup(new.conn.close)
        errors = []

        def upgrade():
            try:
                with new.transaction():
                    pass
            except Exception as exc:                   # noqa: BLE001 - collected for the assertion
                errors.append(repr(exc))
        t = threading.Thread(target=upgrade)
        t.start()
        t.join(1.5)
        self.assertTrue(t.is_alive())                  # waits for the old writer
        old.execute("""INSERT INTO morlet_bridge.ledger (source_id, start_sample, end_sample, time_ns, end_time_ns,
            sample_count, minimum, maximum, mean, rms, source_sha256, payload_sha256, provenance)
            SELECT %s, start_sample, end_sample, time_ns + 5, end_time_ns + 5, sample_count, minimum, maximum, mean,
              rms, source_sha256, payload_sha256, provenance FROM morlet_bridge.ledger WHERE ledger_id = 1""", (twin,))
        old.commit()                                   # the old writer finishes normally
        t.join(30)
        self.assertEqual(errors, [])
        self.assertEqual(self.scalar("SELECT count(*) FROM morlet_bridge.ledger"), 2)
        self.assertEqual(self.scalar("SELECT count(*) FROM morlet_bridge.points"), 2)    # its row is claimed too
        self.assertEqual(self.scalar("SELECT schema_version FROM morlet_bridge.config"), 2)

    def test_an_older_writer_refuses_to_publish_on_the_upgraded_schema(self):
        from unittest import mock
        import morlet_bridge
        old = Bridge(self.connect(self.db))
        self.addCleanup(old.conn.close)
        with mock.patch.object(morlet_bridge, "SCHEMA_VERSION", 1), \
                self.assertRaisesRegex(ValueError, "unsupported bridge schema version"):
            old.drain(self.sid, 1)
        self.assertEqual(self.scalar("SELECT count(*) FROM morlet_bridge.ledger"), 0)

    def test_a_caught_refusal_keeps_no_unclaimed_ledger_row(self):
        twin = self.twin_sources()
        with self.b.transaction():
            self.b.publish(self.sid, 0, 1024)
        with self.b.transaction():                     # the caller swallows the refusal and commits
            try:
                self.b.publish(twin, 0, 1024)
            except ValueError:
                pass
        self.assertEqual(self.scalar("SELECT count(*) FROM morlet_bridge.ledger"), 1)
        self.assertEqual(self.scalar("SELECT count(*) FROM morlet_bridge.points"), 1)

    # ---- sinks
    def test_postgres_sink_is_exactly_once_and_reports_a_changed_copy(self):
        self.append("a", 1024)
        self.b.drain(self.sid, 10)
        self.b.add_sink("pg", "postgres")
        self.assertEqual(self.b.deliver("pg"), 2)
        self.assertEqual(self.b.deliver("pg"), 0)
        self.assertEqual(self.scalar("SELECT count(*) FROM morlet_bridge.metrics"), 2)
        m = self.b.one("SELECT * FROM morlet_bridge.metrics ORDER BY time_ns LIMIT 1")
        self.assertEqual((m["recording_id"], m["start_sample"], m["end_sample"], m["asset"], m["channel"], m["mean"]),
                         ("a", 0, 1024, "pump-A", "vib-x", 0.5))
        self.assertEqual(self.b.sink_status("pg")["pending"], 0)
        # a copy that differs from the ledger is reported, not silently kept
        self.append("a", 2048)
        self.b.drain(self.sid, 10)
        lid = self.scalar("SELECT max(ledger_id) FROM morlet_bridge.ledger")
        t = self.scalar("SELECT time_ns FROM morlet_bridge.ledger WHERE ledger_id=%s", (lid,))
        self.c.execute("""INSERT INTO morlet_bridge.metrics (ledger_id,time_ns,end_time_ns,asset,channel,calculation,
            collection,recording_id,start_sample,end_sample,sample_count,minimum,maximum,mean,rms)
            VALUES (%s,%s,1,'x','x','x','x','x',0,1,1,0,0,0,0)""", (lid, t))
        with self.assertRaisesRegex(ValueError, "differs from the ledger"):
            self.b.deliver("pg")
        self.assertIn("differs", self.b.sink_status("pg")["last_error"])
        self.assertEqual(self.b.sink_status("pg")["pending"], 1)

    def test_concurrent_deliveries_deliver_each_row_once(self):
        for k in range(1, 8):
            self.append("a", 1024 * k)
        self.b.drain(self.sid, 10)
        self.b.add_sink("pg", "postgres")
        counts, errors = [], []

        def run():
            try:
                with self.connect(self.db) as c:
                    counts.append(Bridge(c).deliver("pg", limit=3))
            except Exception as exc:                    # noqa: BLE001 - reported below
                errors.append(exc)
        for _ in range(3):
            ts = [threading.Thread(target=run) for _ in range(4)]
            [t.start() for t in ts]
            [t.join() for t in ts]
        self.assertEqual(errors, [])
        self.assertEqual(sum(counts), 8)
        self.assertEqual(self.scalar("SELECT count(*) FROM morlet_bridge.metrics"), 8)

    def test_line_sink_is_at_least_once(self):
        self.append("a", 1024)
        self.b.drain(self.sid, 10)
        self.b.add_sink("influx", "line", options={"measurement": "vibration"})
        for bad in ({"tags": {"asset": "x"}}, {"tags": {"site": ""}}, {"tags": ["site"]}, {"tags": {"_field": "x"}},
                    {"tags": {"time": "x"}}, {"tags": {"site": "a\nb"}}, {"tags": {"si\nte": "a"}},
                    {"tags": {"mean": "x"}}, {"tags": {"recording_id": "x"}}, {"tags": {"ledger_id": "x"}}):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                self.b.add_sink("bad", "line", options=bad)

        def fail(_text):
            raise OSError("pipe closed")
        with self.assertRaises(OSError):
            self.b.lines("influx", fail)
        self.assertEqual(self.b.sink_status("influx")["pending"], 2)        # nothing recorded as delivered
        out = []
        self.assertEqual(self.b.lines("influx", out.append), 2)
        self.assertEqual(self.b.lines("influx", out.append), 0)
        points = "".join(out).splitlines()
        self.assertEqual(len(points), 2)
        self.assertTrue(points[0].startswith("vibration,asset=pump-A,calculation=interval-stats-v1,channel=vib-x "))
        self.assertTrue(points[0].endswith(f" {T0}"))
        self.assertIn("mean=0.5,", points[0])
        self.assertIn('recording_id="a"', points[0])

    def test_telegraf_execd_answers_each_signal_and_stops_at_eof(self):
        self.append("a", 1024)
        self.b.add_sink("telegraf", "line")
        cli = Path(__file__).with_name("cli.py")
        p = subprocess.Popen([sys.executable, "-I", str(cli), "--dsn", self.dsn, "telegraf", "telegraf", "--drain-all"],
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        p.stdin.write("\n")
        p.stdin.flush()
        first = [p.stdout.readline(), p.stdout.readline()]
        p.stdin.close()
        self.assertEqual(p.wait(timeout=30), 0, p.stderr.read())
        self.assertTrue(all(x.startswith("morlet_metric,asset=pump-A") for x in first), first)
        self.assertEqual(self.b.sink_status("telegraf")["pending"], 0)

    def test_cli_refuses_contradictory_or_unsafe_arguments(self):
        cli = Path(__file__).with_name("cli.py")
        for args in (["telegraf", "x", "--signal", "none", "--interval", "0"], ["add-sink", "x", "postgres",
                     "--measurement", "m"], ["status", "0", "--sink", "x"],
                     ["add-sink", "x", "line", "--tag", "site=a", "--tag", "site=b"],
                     ["add-sink", "x", "line", "--tag", "=x"]):
            with self.subTest(args=args):
                p = subprocess.run([sys.executable, "-I", str(cli), "--dsn", self.dsn, *args], capture_output=True,
                                   text=True, timeout=30)
                self.assertEqual(p.returncode, 2, p.stderr)
        p = subprocess.run([sys.executable, "-I", str(cli), "--dsn", self.dsn, "status", "0"], capture_output=True,
                           text=True, timeout=30)
        self.assertIn("source registration unavailable", p.stderr)          # 0 is a source ID, not "all"

    def test_metric_readers_need_their_own_grant_and_get_no_waveform_access(self):
        self.b.drain(self.sid, 10)
        self.b.add_sink("pg", "postgres")
        self.b.deliver("pg")
        reader, other = "bridge_reader_" + secrets.token_hex(3), "bridge_other_" + secrets.token_hex(3)
        pw = secrets.token_hex(12)
        for r in (reader, other):
            self.c.execute(self.sql.SQL("CREATE ROLE {} LOGIN PASSWORD {}").format(self.sql.Identifier(r),
                                                                                 self.sql.Literal(pw)))
            self.roles.append(r)
        self.c.execute(self.sql.SQL("GRANT USAGE ON SCHEMA morlet_bridge TO {}").format(self.sql.Identifier(reader)))
        self.c.execute(self.sql.SQL("GRANT SELECT ON morlet_bridge.metrics TO {}").format(self.sql.Identifier(reader)))
        with self.connect(self.db, user=reader, password=pw) as c:
            self.assertEqual(c.execute("SELECT count(*) FROM morlet_bridge.metrics").fetchone()[0], 1)
            for q in ("SELECT count(*) FROM morlet_bridge.ledger", "SELECT count(*) FROM signals",
                      "SELECT count(*) FROM signals_chunks"):
                with self.subTest(q=q), self.assertRaises(self.psycopg.errors.InsufficientPrivilege):
                    c.execute(q)
        with self.connect(self.db, user=other, password=pw) as c:
            with self.assertRaises(self.psycopg.errors.InsufficientPrivilege):
                c.execute("SELECT count(*) FROM morlet_bridge.metrics")


@unittest.skipUnless(DSN, "needs MORLET_BRIDGE_TEST_DSN")
class RemotePostgresSink(DatabaseBase):
    """A PostgreSQL sink on another server (#654). The "remote" is a second database on the test cluster, reached
    through its own connection string, as a separate server would be."""
    def setUp(self):
        super().setUp()
        self.rdb = "remote_" + secrets.token_hex(5)
        with self.connect() as c:
            c.execute(self.sql.SQL("CREATE DATABASE {}").format(self.sql.Identifier(self.rdb)))
        self.addCleanup(self.drop_remote)
        self.rdsn = self.psycopg.conninfo.make_conninfo(DSN, dbname=self.rdb)
        from unittest import mock
        env = mock.patch.dict(os.environ, {"MORLET_SINK_TRENDS_DSN": self.rdsn})
        env.start()
        self.addCleanup(env.stop)
        self.append("a", 1024)
        self.append("a", 2048, [-0.0] * 1024)            # a window whose minimum, maximum and mean are -0.0
        self.b.drain(self.sid, 10)
        self.b.add_sink("trends", "postgres", "trends.metrics", {"remote_dsn_env": "MORLET_SINK_TRENDS_DSN"})
        self.b.install_target("trends")
        self.r = self.connect(self.rdb)
        self.addCleanup(self.r.close)

    def drop_remote(self):
        with self.connect() as c:
            c.execute(self.sql.SQL("DROP DATABASE IF EXISTS {} WITH (FORCE)").format(self.sql.Identifier(self.rdb)))

    def remote_rows(self):
        return self.r.execute("SELECT ledger_id, minimum, maximum, mean, rms FROM trends.metrics ORDER BY ledger_id"
                              ).fetchall()

    def test_delivers_bit_exactly_once_and_retries_are_no_ops(self):
        self.assertEqual(self.b.deliver("trends"), 3)
        self.assertEqual(self.b.deliver("trends"), 0)
        got = self.remote_rows()
        ledger = self.b.all("SELECT ledger_id, minimum, maximum, mean, rms FROM morlet_bridge.ledger ORDER BY ledger_id")
        self.assertEqual([tuple(struct.pack("<d", x) for x in g[1:]) for g in got],
                         [tuple(struct.pack("<d", r[k]) for k in ("minimum", "maximum", "mean", "rms")) for r in ledger])
        self.assertEqual(math.copysign(1, got[2][1]), -1.0)            # negative zero arrived as negative zero
        self.assertEqual(cli_verify(self.b, "trends")["ok"], True)
        self.assertNotIn(self.rdsn, json.dumps(self.b.one("SELECT options FROM morlet_bridge.sinks "
                                                          "WHERE name = 'trends'")["options"]))

    def test_crash_after_the_remote_commit_is_recorded_on_the_next_round(self):
        self.assertEqual(self.b.deliver("trends"), 3)
        # the state after a crash between the remote commit and the local one: remote rows, no local record
        self.c.execute("DELETE FROM morlet_bridge.deliveries")
        self.assertEqual(self.b.deliver("trends"), 3)
        self.assertEqual(len(self.remote_rows()), 3)
        self.assertEqual(self.b.sink_status("trends")["pending"], 0)

    def test_a_differing_remote_row_is_reported_and_nothing_is_recorded(self):
        self.assertEqual(self.b.deliver("trends"), 3)
        self.r.execute("UPDATE trends.metrics SET minimum = 0.0 WHERE minimum = 0")   # -0.0 -> +0.0, equal by value
        report = cli_verify(self.b, "trends")
        self.assertEqual((report["ok"], report["differing"], report["examples"][0]["fields"]), (False, 1, ["minimum"]))
        self.c.execute("DELETE FROM morlet_bridge.deliveries")
        with self.assertRaisesRegex(ValueError, "remote rows differ"):
            self.b.deliver("trends")
        self.assertEqual(self.b.sink_status("trends")["pending"], 3)
        self.assertIn("remote rows differ", self.b.sink_status("trends")["last_error"])
        self.assertEqual(math.copysign(1, self.remote_rows()[2][1]), 1.0)  # the remote row was not overwritten

    def test_a_failed_batch_leaves_no_rows_on_the_remote(self):
        ledger2 = self.b.one("SELECT * FROM morlet_bridge.ledger WHERE ledger_id = 2")
        self.r.execute("INSERT INTO trends.metrics (ledger_id, time_ns, end_time_ns, asset, channel, calculation, "
                       "collection, recording_id, start_sample, end_sample, sample_count, minimum, maximum, mean, rms) "
                       "VALUES (2, %s, 0, 'x', 'x', 'x', 'x', 'x', 0, 0, 0, 9, 9, 9, 9)", (ledger2["time_ns"],))
        with self.assertRaisesRegex(ValueError, "ledger_id 2"):
            self.b.deliver("trends")
        self.assertEqual([g[0] for g in self.remote_rows()], [2])           # rows 1 and 3 were rolled back too

    def test_missing_variable_missing_key_and_bad_definitions(self):
        from unittest import mock
        with mock.patch.dict(os.environ):
            os.environ.pop("MORLET_SINK_TRENDS_DSN")
            with self.assertRaisesRegex(ValueError, "set MORLET_SINK_TRENDS_DSN"):
                self.b.deliver("trends")
        self.r.execute("CREATE TABLE trends.nokey (LIKE trends.metrics)")
        self.b.add_sink("nokey", "postgres", "trends.nokey", {"remote_dsn_env": "MORLET_SINK_TRENDS_DSN"})
        with self.assertRaises(self.psycopg.Error):
            self.b.deliver("nokey")
        self.assertIn("ON CONFLICT", self.b.sink_status("nokey")["last_error"])
        self.assertEqual(self.r.execute("SELECT count(*) FROM trends.nokey").fetchone()[0], 0)
        for target, opts in (("trends.metrics", {"remote_dsn_env": "lower"}),
                             ("trends.metrics", {"remote_dsn_env": "X", "dsn": "host=h"}),
                             ("Trends.Metrics", {"remote_dsn_env": "X"}), ("metrics", {"remote_dsn_env": "X"}),
                             ('trends."m;x"', {"remote_dsn_env": "X"}), ("trends.metrics\n", {"remote_dsn_env": "X"}),
                             ("trends.metrics", {"remote_dsn_env": "X\n"}), ("trends.metrics", {"remote_dsn_env": ""})):
            with self.subTest(target=target, opts=opts), self.assertRaises(ValueError):
                self.b.add_sink("bad", "postgres", target, opts)

    def test_a_role_with_only_insert_select_and_temp_on_the_remote_is_enough(self):
        role = "bridge_writer_" + secrets.token_hex(4)
        with self.connect() as c:
            pw = secrets.token_hex(16)                 # servers that require a password (the release image) need one
            c.execute(self.sql.SQL("CREATE ROLE {} LOGIN PASSWORD {}").format(self.sql.Identifier(role),
                                                                             self.sql.Literal(pw)))
        q = self.sql.Identifier

        def drop_role():                               # its grants live in the remote database: remove them first
            self.r.execute(self.sql.SQL("DROP OWNED BY {}").format(q(role)))
            self.r.execute(self.sql.SQL("REVOKE ALL ON DATABASE {} FROM {}").format(q(self.rdb), q(role)))
            with self.connect() as c:
                c.execute(self.sql.SQL("DROP ROLE {}").format(q(role)))
        self.addCleanup(drop_role)
        self.r.execute(self.sql.SQL("REVOKE ALL ON DATABASE {} FROM PUBLIC").format(q(self.rdb)))
        self.r.execute(self.sql.SQL("GRANT CONNECT, TEMPORARY ON DATABASE {} TO {}").format(q(self.rdb), q(role)))
        self.r.execute(self.sql.SQL("GRANT USAGE ON SCHEMA trends TO {}").format(q(role)))
        self.r.execute(self.sql.SQL("GRANT INSERT, SELECT ON trends.metrics TO {}").format(q(role)))
        from unittest import mock
        with mock.patch.dict(os.environ, {"MORLET_SINK_TRENDS_DSN": self.psycopg.conninfo.make_conninfo(
                self.rdsn, user=role, password=pw)}):
            self.assertEqual(self.b.deliver("trends"), 3)
            self.assertTrue(cli_verify(self.b, "trends")["ok"])
        self.assertEqual(len(self.remote_rows()), 3)
        self.r.execute(self.sql.SQL("REVOKE TEMPORARY ON DATABASE {} FROM {}").format(q(self.rdb), q(role)))
        self.c.execute("DELETE FROM morlet_bridge.deliveries")
        with mock.patch.dict(os.environ, {"MORLET_SINK_TRENDS_DSN": self.psycopg.conninfo.make_conninfo(
                self.rdsn, user=role, password=pw)}), self.assertRaises(self.psycopg.Error):
            self.b.deliver("trends")                   # without TEMPORARY the batch cannot be staged

    def test_verify_reads_a_local_postgres_sink_back_too(self):
        self.b.add_sink("local", "postgres")
        self.assertEqual(self.b.deliver("local"), 3)
        self.assertTrue(cli_verify(self.b, "local")["ok"])
        self.c.execute("UPDATE morlet_bridge.metrics SET minimum = 0.0 WHERE minimum = 0")    # -0.0 -> +0.0
        self.c.execute("DELETE FROM morlet_bridge.metrics WHERE ledger_id = 1")
        report = cli_verify(self.b, "local")
        self.assertEqual((report["missing"], report["differing"]), (1, 1))
        self.assertIn({"ledger_id": 3, "problem": "differs", "fields": ["minimum"]}, report["examples"])

    def test_cli_refuses_an_empty_variable_name_instead_of_making_a_local_sink(self):
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        import cli
        import contextlib
        import io
        with contextlib.redirect_stdout(io.StringIO()), self.assertRaisesRegex(ValueError, "environment variable name"):
            cli.main(["--dsn", self.dsn, "add-sink", "empty", "postgres", "--remote-dsn-env", "", "trends.metrics"])
        self.assertIsNone(self.b.one("SELECT 1 AS x FROM morlet_bridge.sinks WHERE name = 'empty'"))

    def test_remote_target_has_the_columns_of_the_local_metrics_table(self):
        q = ("SELECT column_name, data_type, is_nullable FROM information_schema.columns "
             "WHERE table_schema = %s AND table_name = 'metrics' ORDER BY ordinal_position")
        self.assertEqual(self.r.execute(q, ("trends",)).fetchall(),
                         [tuple(r.values()) for r in self.b.all(q, ("morlet_bridge",))])


def cli_verify(b, name):
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import cli
    return cli.verify(b, name, 100)


class FakeInflux:
    """A local HTTP server answering like InfluxDB 1.8, 2.7 or 3 for writes: /ping with its version, then records
    each write's path, query, auth header and body; `fail` makes the next writes answer 500."""
    def __init__(self, version):
        import http.server
        import threading
        fake = self
        self.version, self.writes, self.fail = version, [], 0

        class H(http.server.BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def _reply(self, code, body=b""):
                self.send_response(code)
                self.send_header("X-Influxdb-Version", fake.version)
                self.end_headers()
                self.wfile.write(body)

            def do_GET(self):
                if not self.path.startswith("/ping"):
                    return self._reply(404)
                if fake.version.startswith("3") and self.headers.get("Authorization") != "Bearer secret-token":
                    return self._reply(401, b'{"error":"unauthorized"}')   # like InfluxDB 3
                self._reply(204)

            def do_POST(self):
                body = self.rfile.read(int(self.headers["Content-Length"])).decode()
                if fake.fail:
                    fake.fail -= 1
                    return self._reply(500, b'{"error":"busy"}')
                fake.writes.append((self.path, self.headers.get("Authorization"), body))
                self._reply(204)
        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}"

    def close(self):
        self.server.shutdown()


@unittest.skipUnless(DSN, "needs MORLET_BRIDGE_TEST_DSN")
class InfluxSink(DatabaseBase):
    def setUp(self):
        super().setUp()
        self.append("a", 1024)
        self.b.drain(self.sid, 10)

    def fake(self, version):
        f = FakeInflux(version)
        self.addCleanup(f.close)
        return f

    def test_each_version_gets_its_endpoint_and_credentials_only_in_the_header(self):
        from unittest import mock
        for version, opts, path, scheme in (
                ("1.8.10", {"db": "plant"}, "/write?db=plant&precision=n", "Token"),
                ("v2.7.12", {"org": "o", "bucket": "b"}, "/api/v2/write?org=o&bucket=b&precision=ns", "Token"),
                ("3.12.3", {"db": "plant"}, "/api/v3/write_lp?db=plant&precision=nanosecond", "Bearer")):
            with self.subTest(version=version):
                f = self.fake(version)
                name = "i" + version.replace(".", "").replace("v", "")
                self.b.add_sink(name, "influx", options={"url": f.url, "measurement": "vibration", **opts})
                with mock.patch.dict(os.environ, {"INFLUX_TOKEN": "secret-token"}, clear=False):
                    self.assertEqual(self.b.deliver(name), 2)
                    self.assertEqual(self.b.deliver(name), 0)
                (wpath, auth, body), = f.writes
                self.assertEqual((wpath, auth), (path, f"{scheme} secret-token"))
                self.assertEqual(len(body.splitlines()), 2)
                self.assertTrue(body.startswith("vibration,asset=pump-A,calculation=interval-stats-v1,channel=vib-x "))
                self.assertNotIn("secret-token", json.dumps(self.b.one("SELECT options FROM morlet_bridge.sinks "
                                                                       "WHERE name = %s", (name,))["options"]))

    def test_nothing_is_recorded_until_influxdb_acknowledges(self):
        f = self.fake("v2.7.12")
        self.b.add_sink("i", "influx", options={"url": f.url, "org": "o", "bucket": "b"})
        f.fail = 1
        from morlet_bridge import InfluxError
        with self.assertRaisesRegex(InfluxError, "500"):
            self.b.deliver("i")
        st = self.b.sink_status("i")
        self.assertEqual((st["pending"], "500" in st["last_error"]), (2, True))
        self.assertEqual(self.b.deliver("i"), 2)                   # the next attempt delivers both
        self.assertEqual((self.b.sink_status("i")["pending"], self.b.sink_status("i")["last_error"]), (0, None))

    def test_user_and_password_go_as_basic_to_1x_only(self):
        from unittest import mock
        from morlet_bridge import InfluxError
        env = {"INFLUX_USERNAME": "writer", "INFLUX_PASSWORD": "pw"}
        f1, f2 = self.fake("1.8.10"), self.fake("v2.7.12")
        self.b.add_sink("one", "influx", options={"url": f1.url, "db": "plant"})
        self.b.add_sink("two", "influx", options={"url": f2.url, "org": "o", "bucket": "b"})
        with mock.patch.dict(os.environ, env):                  # restores the whole environment afterwards
            os.environ.pop("INFLUX_TOKEN", None)
            self.assertEqual(self.b.deliver("one"), 2)
            with self.assertRaisesRegex(InfluxError, "needs a token"):
                self.b.deliver("two")
        self.assertEqual(f1.writes[0][1], "Basic " + base64.b64encode(b"writer:pw").decode())
        self.assertEqual(f2.writes, [])

    def test_options_for_another_version_are_a_sink_error_not_a_crash(self):
        from morlet_bridge import InfluxError
        f = self.fake("v2.7.12")
        self.b.add_sink("i", "influx", options={"url": f.url, "db": "plant"})      # 1.x/3 options, a 2.x server
        with self.assertRaisesRegex(InfluxError, "needs org and bucket"):
            self.b.deliver("i")
        self.assertIn("needs org and bucket", self.b.sink_status("i")["last_error"])

    def test_bad_influx_sink_definitions_are_refused(self):
        for opts in ({"url": "http://u:p@host:8086", "db": "x"}, {"url": "ftp://host", "db": "x"},
                     {"url": "http://host:8086"}, {"url": "http://host:8086", "org": "o"},
                     {"url": "http://host:8086/?token=x", "db": "x"}):
            with self.subTest(opts=opts), self.assertRaises(ValueError):
                self.b.add_sink("bad", "influx", options=opts)


if __name__ == "__main__":
    unittest.main()
