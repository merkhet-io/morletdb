"""The PostgreSQL sink on a separate TimescaleDB server (#654): MorletDB on one server, metrics delivered into a
hypertable on another, which has TimescaleDB and no MorletDB. Needs MORLET_BRIDGE_TEST_DSN (the MorletDB side, as
test_bridge.py) and MORLET_BRIDGE_REMOTE_TIMESCALE_DSN (a disposable TimescaleDB server, for example
timescale/timescaledb-ha:pg17; the test creates and drops its own database there):

  docker run -d --name ts -e POSTGRES_PASSWORD=... -p 127.0.0.1:28945:5432 timescale/timescaledb-ha:pg17
  cd tools/bridge
  MORLET_BRIDGE_TEST_DSN='host=localhost port=28817 dbname=postgres' \\
  MORLET_BRIDGE_REMOTE_TIMESCALE_DSN='host=127.0.0.1 port=28945 user=postgres dbname=postgres password=...' \\
    python -m unittest test_bridge_timescale_remote
"""
import math
import os
from pathlib import Path
import secrets
import struct
import sys
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import cli  # noqa: E402
from test_bridge import DSN, DatabaseBase  # noqa: E402

REMOTE = os.environ.get("MORLET_BRIDGE_REMOTE_TIMESCALE_DSN")
DAY_NS = 86_400_000_000_000


@unittest.skipUnless(DSN and REMOTE, "needs MORLET_BRIDGE_TEST_DSN and MORLET_BRIDGE_REMOTE_TIMESCALE_DSN")
class RemoteHypertable(DatabaseBase):
    def setUp(self):
        super().setUp()
        import psycopg
        self.rdb = "bridge_remote_" + secrets.token_hex(4)
        with psycopg.connect(REMOTE, autocommit=True) as c:
            c.execute(f'CREATE DATABASE "{self.rdb}"')
        self.addCleanup(self.drop_remote)
        self.rdsn = psycopg.conninfo.make_conninfo(REMOTE, dbname=self.rdb)
        env = mock.patch.dict(os.environ, {"MORLET_SINK_TS_DSN": self.rdsn})
        env.start()
        self.addCleanup(env.stop)
        self.r = psycopg.connect(self.rdsn, autocommit=True)
        self.addCleanup(self.r.close)
        self.r.execute("CREATE EXTENSION IF NOT EXISTS timescaledb")
        self.assertIsNone(self.r.execute("SELECT to_regproc('morlet_append_chunk')").fetchone()[0])  # no MorletDB here

    def drop_remote(self):
        import psycopg
        with psycopg.connect(REMOTE, autocommit=True) as c:
            c.execute(f'DROP DATABASE IF EXISTS "{self.rdb}" WITH (FORCE)')

    def test_delivery_into_a_hypertable_on_another_server(self):
        # three recordings a day apart, so the windows land in three daily chunks
        for i, rid in enumerate(("d0", "d1", "d2")):
            self.start(rid, ns=1767225600000000000 + i * DAY_NS)
            self.append(rid, 0)
            self.append(rid, 1024, [-0.0] * 1024)
            with self.b.transaction():
                sid = self.b.register("public.signals", rid, f"pump-{i}", "vib-x", 1024)
            self.b.drain(sid, 10)
        self.b.add_sink("ts", "postgres", "plant.metrics", {"remote_dsn_env": "MORLET_SINK_TS_DSN"})
        self.b.install_target("ts")
        self.r.execute("SELECT create_hypertable('plant.metrics', by_range('time_ns', %s::bigint))", (DAY_NS,))
        self.assertEqual(self.b.deliver("ts", 4), 4)                     # in two batches
        self.assertEqual(self.b.deliver("ts"), 2)
        self.assertEqual(self.b.deliver("ts"), 0)
        self.assertEqual(self.r.execute("SELECT count(*) FROM show_chunks('plant.metrics')").fetchone()[0], 3)
        got = self.r.execute("SELECT ledger_id, minimum FROM plant.metrics ORDER BY ledger_id").fetchall()
        ledger = self.b.all("SELECT ledger_id, minimum FROM morlet_bridge.ledger "
                            "WHERE ledger_id IN (SELECT ledger_id FROM morlet_bridge.deliveries) ORDER BY ledger_id")
        self.assertEqual([(i, struct.pack("<d", m)) for i, m in got],
                         [(r["ledger_id"], struct.pack("<d", r["minimum"])) for r in ledger])
        self.assertTrue(any(math.copysign(1, m) == -1 and m == 0 for _, m in got))
        self.assertTrue(cli.verify(self.b, "ts", 100)["ok"])

        # compress the chunks, then simulate a crash after the remote commit: the redelivery into compressed
        # chunks finds identical rows and records them, without duplicates
        self.r.execute("ALTER TABLE plant.metrics SET (timescaledb.compress, timescaledb.compress_segmentby = 'asset')")
        self.r.execute("SELECT compress_chunk(c) FROM show_chunks('plant.metrics') c")
        self.c.execute("DELETE FROM morlet_bridge.deliveries")
        self.assertEqual(self.b.deliver("ts"), 6)
        self.assertEqual(self.r.execute("SELECT count(*) FROM plant.metrics").fetchone()[0], 6)
        self.assertTrue(cli.verify(self.b, "ts", 100)["ok"])

        # a changed value in a compressed chunk is found by verify and stops a redelivery
        self.r.execute("UPDATE plant.metrics SET rms = rms + 1 WHERE ledger_id = (SELECT min(ledger_id) FROM plant.metrics)")
        report = cli.verify(self.b, "ts", 100)
        self.assertEqual((report["ok"], report["examples"][0]["fields"]), (False, ["rms"]))
        self.c.execute("DELETE FROM morlet_bridge.deliveries")
        with self.assertRaisesRegex(ValueError, "remote rows differ"):
            self.b.deliver("ts")
        self.assertEqual(self.b.sink_status("ts")["pending"], 6)


if __name__ == "__main__":
    unittest.main()
