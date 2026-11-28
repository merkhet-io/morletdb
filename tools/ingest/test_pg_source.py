"""pg_source: reading signals from a PostgreSQL table exactly, read-only, in slices. Needs
MORLET_MCP_TEST_DATABASE_URL (a database where the role may create schemas and roles). When the database has the
timescaledb extension available, the same tables are made hypertables with small chunks, so the reads also cross
chunk boundaries; otherwise they are ordinary tables. Set MORLET_TEST_REQUIRE_TIMESCALEDB=1 to fail instead of
falling back to ordinary tables (CI has no TimescaleDB, so the hypertable runs are by hand, against
tools/bridge/timescale's test image). The trial end to end on such a table is in test_morlet_trial.py.
"""
import os
from pathlib import Path
import secrets
import struct
import tempfile
import unittest

import influx_lp
import influx_source
import pg_source

URL = os.environ.get("MORLET_MCP_TEST_DATABASE_URL")
T0_US = 1767225600 * 1_000_000            # 2026-01-01T00:00:00Z
T0 = T0_US * 1000


@unittest.skipUnless(URL, "needs MORLET_MCP_TEST_DATABASE_URL")
class Source(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        import psycopg
        cls.psycopg = psycopg
        cls.schema = "pgsrc_" + secrets.token_hex(4)
        cls.reader = "pgsrc_reader_" + secrets.token_hex(3)
        cls.pw = secrets.token_hex(12)
        with psycopg.connect(URL, autocommit=True) as c:
            ts = c.execute("SELECT count(*) FROM pg_available_extensions WHERE name = 'timescaledb'").fetchone()[0]
            if os.environ.get("MORLET_TEST_REQUIRE_TIMESCALEDB") and not ts:
                raise AssertionError("MORLET_TEST_REQUIRE_TIMESCALEDB is set, but the server has no timescaledb")
            if ts:
                c.execute("CREATE EXTENSION IF NOT EXISTS timescaledb")
            cls.hyper = bool(ts)
            s = cls.schema
            c.execute(f'CREATE SCHEMA "{s}"')
            cls.addClassCleanup(cls._drop, f'DROP SCHEMA IF EXISTS "{s}" CASCADE')
            # narrow: timestamptz at 250 us (4 kHz), two sensors, a negative zero, a gap, values on a 1e-5 grid
            c.execute(f'CREATE TABLE "{s}".vib (time timestamptz NOT NULL, sensor_id text NOT NULL, value float8)')
            c.execute(f"""INSERT INTO "{s}".vib SELECT timestamptz '2026-01-01 00:00:00+00' + n * interval '250 microseconds',
                sid, CASE WHEN n = 0 THEN '-0'::float8 ELSE round((0.4 * sin(n / 12.7))::numeric, 5)::float8 END
                FROM generate_series(0, 7999) n, (VALUES ('a'), ('b, c')) v(sid) WHERE n NOT BETWEEN 4000 AND 4099""")
            # wide: integer ns time at 2 kHz; real, float8 (a NaN), integer and numeric columns
            c.execute(f'CREATE TABLE "{s}".axes (t bigint NOT NULL, device text, ax real, ay float8, az integer, temp numeric)')
            c.execute(f"""INSERT INTO "{s}".axes SELECT {T0} + n::bigint * 500000, 'press 7', sin(n / 9.0)::real,
                CASE WHEN n = 77 THEN 'NaN'::float8 ELSE cos(n / 9.0) * 1e-3 + 1e-12 END, (n % 2000) - 1000, 21.5
                FROM generate_series(0, 3999) n""")
            # naive timestamps (read as UTC) and one row exactly on a slice boundary
            c.execute(f'CREATE TABLE "{s}".naive (ts timestamp NOT NULL, v float8)')
            c.execute(f"""INSERT INTO "{s}".naive SELECT timestamp '2026-01-01 00:00:00' + n * interval '1 millisecond', n
                FROM generate_series(0, 2999) n""")
            if cls.hyper:
                c.execute(f"""SELECT create_hypertable('"{s}".vib', by_range('time', interval '500 milliseconds'), migrate_data => true)""")
                c.execute(f"""SELECT create_hypertable('"{s}".axes', by_range('t', 500000000::bigint), migrate_data => true)""")
            # timestamp(3): a type modifier must not hide the timestamp type
            c.execute(f'CREATE TABLE "{s}".prec (time timestamp(3) with time zone NOT NULL, v float8)')
            c.execute(f"""INSERT INTO "{s}".prec SELECT timestamptz '2026-01-01 00:00:00+00' + n * interval '1 millisecond', n
                FROM generate_series(0, 999) n""")
            # a series without a tag value (NULL) that has a NaN: refused whole, earlier rows included
            c.execute(f'CREATE TABLE "{s}".nulltag (time timestamptz NOT NULL, sensor text, value float8)')
            c.execute(f"""INSERT INTO "{s}".nulltag SELECT timestamptz '2026-01-01 00:00:00+00' + n * interval '1 millisecond',
                s, CASE WHEN s IS NULL AND n = 900 THEN 'NaN'::float8 ELSE n END
                FROM generate_series(0, 999) n, (VALUES (NULL), ('x')) v(s)""")
            # NULL and empty identities (#658), interleaved and at overlapping times, with a composite identity, a NaN in
            # an ambiguous series, and a well-named series that must survive whole
            c.execute(f'CREATE TABLE "{s}".blank (time bigint NOT NULL, sensor text, line text, value float8)')
            c.execute(f"""INSERT INTO "{s}".blank VALUES (0, NULL, 'l1', 1), (1000000, '', 'l1', 2), (2000000, NULL, 'l1', 3),
                (3000000, '', 'l1', 4), (0, 'y', 'l1', 10), (1000000, 'y', 'l1', 11), (2000000, 'y', 'l1', 12),
                (3000000, 'y', 'l1', 13), (0, 'z', NULL, 5), (0, 'z', '', 6), (1000000, 'z', '', 'NaN')""")
            c.execute(f'CREATE ROLE "{cls.reader}" LOGIN PASSWORD \'{cls.pw}\'')
            cls.addClassCleanup(cls._drop, f'DROP ROLE IF EXISTS "{cls.reader}"')
            cls.addClassCleanup(cls._drop, f'DROP OWNED BY "{cls.reader}"')
            c.execute(f'GRANT USAGE ON SCHEMA "{s}" TO "{cls.reader}"')
            c.execute(f'GRANT SELECT ON ALL TABLES IN SCHEMA "{s}" TO "{cls.reader}"')
        cls.dsn = psycopg.conninfo.make_conninfo(URL, user=cls.reader, password=cls.pw)

    @classmethod
    def _drop(cls, statement):
        with cls.psycopg.connect(URL, autocommit=True) as c:
            c.execute(statement)

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.out = Path(self.dir.name) / "source.lp"

    def fetch(self, table, *args, **kw):
        kw.setdefault("pause_s", 0)
        return pg_source.fetch(self.dsn, self.out, f"{self.schema}.{table}", *args, **kw)

    def series(self, precision):
        with open(self.out) as f:
            return influx_lp.read_series(f, precision)

    def direct(self, query):
        with self.psycopg.connect(URL) as c:
            return c.execute(query).fetchall()

    def test_narrow_timestamptz_table_is_read_exactly(self):
        prov = self.fetch("vib", "time", ["value"], ["sensor_id"], T0 - 10 ** 9, T0 + 3 * 10 ** 9, slice_s=0.3)
        self.assertEqual((prov["precision"], prov["hypertable"], prov["points"]), ("us", self.hyper, 15800))
        got = self.series("us")
        for sid in ("a", "b, c"):
            s = got[("vib", (("sensor_id", sid),), "value")]
            want = self.direct(f"""SELECT (extract(epoch FROM time) * 1000000)::bigint * 1000, value FROM "{self.schema}".vib
                WHERE sensor_id = '{sid.replace("'", "''")}' ORDER BY time""")
            self.assertEqual(s.times, [t for t, _ in want])
            self.assertEqual([struct.pack("<d", v) for v in s.values], [struct.pack("<d", v) for _, v in want])
        self.assertEqual(struct.pack("<d", got[("vib", (("sensor_id", "a"),), "value")].values[0]), struct.pack("<d", -0.0))

    def test_wide_integer_time_table_keeps_types_and_reports_what_it_leaves_out(self):
        prov = self.fetch("axes", "t", ["ax", "ay", "az", "temp"], ["device"], T0, T0 + 2 * 10 ** 9, slice_s=0.7)
        self.assertEqual(prov["precision"], "ns")
        self.assertIn("temp", prov["left_out_columns"])
        self.assertEqual(list(prov["refused_series"]), ["ay {'device': 'press 7'}"])
        got = self.series("ns")
        self.assertEqual({k[2] for k in got}, {"ax", "az"})                   # ay refused whole, not in part
        want = self.direct(f'SELECT t, ax, az FROM "{self.schema}".axes ORDER BY t')
        ax, az = got[("axes", (("device", "press 7"),), "ax")], got[("axes", (("device", "press 7"),), "az")]
        self.assertEqual((ax.kind, az.kind), ("float", "integer"))
        self.assertEqual(ax.times, [r[0] for r in want])
        self.assertEqual([struct.pack("<d", v) for v in ax.values], [struct.pack("<d", r[1]) for r in want])
        self.assertEqual(az.values, [r[2] for r in want])

    def test_naive_timestamps_and_slice_boundaries_neither_lose_nor_repeat_rows(self):
        for slice_s in (0.001, 0.25, 1.0, 10.0):                              # 1 ms rows: boundaries on rows
            with self.subTest(slice_s=slice_s):
                prov = self.fetch("naive", "ts", ["v"], [], T0, T0 + 3 * 10 ** 9, slice_s=slice_s)
                s = self.series("us")[("naive", (), "v")]
                self.assertEqual(s.values, [float(n) for n in range(3000)])
                self.assertEqual(s.times, [T0 + n * 1_000_000 for n in range(3000)])
                self.assertEqual(prov["lines"], 3000)

    def test_the_source_session_is_read_only_even_for_a_role_that_could_write(self):
        prov = pg_source.fetch(URL, self.out, f"{self.schema}.naive", "ts", ["v"], [], T0, T0 + 10 ** 9, pause_s=0)
        self.assertEqual(prov["read_only"], "on")                 # the owner's session, made read-only by fetch
        self.assertEqual(self.direct(f'SELECT count(*) FROM "{self.schema}".naive')[0][0], 3000)

    def test_type_modifiers_and_refused_series_without_a_tag_value(self):
        prov = self.fetch("prec", "time", ["v"], [], T0, T0 + 10 ** 9)
        self.assertEqual((prov["time_type"], prov["lines"]), ("timestamp with time zone", 1000))
        prov = self.fetch("nulltag", "time", ["value"], ["sensor"], T0, T0 + 10 ** 9, slice_s=0.1)
        self.assertEqual(list(prov["refused_series"]), ["value {}"])
        got = self.series("us")
        self.assertEqual(list(got), [("nulltag", (("sensor", "x"),), "value")])   # the untagged series is gone whole
        self.assertEqual((prov["lines"], prov["points"]), (1000, 1000))

    def test_null_and_empty_identities_are_refused_not_merged(self):
        prov = self.fetch("blank", "time", ["value"], ["sensor", "line"], 0, 4_000_000, time_unit="ns")
        self.assertEqual(sorted(prov["refused_series"]), ["value {'line': 'l1'}", "value {'sensor': 'z'}"])
        self.assertTrue(all("NULL or empty" in r for r in prov["refused_series"].values()))
        got = self.series("ns")
        self.assertEqual(list(got), [("blank", (("line", "l1"), ("sensor", "y")), "value")])
        self.assertEqual(got[("blank", (("line", "l1"), ("sensor", "y")), "value")].values, [10.0, 11.0, 12.0, 13.0])

    def test_refusals_are_clear_and_keep_nothing(self):
        cases = [(("nosuch", "time", ["value"], []), "not found"),
                 (("vib", "nosuch", ["value"], []), "not in"),
                 (("vib", "sensor_id", ["value"], []), "use timestamptz"),
                 (("axes", "t", ["temp"], []), "none of the value columns"),
                 (("vib", "time", [], []), "at least one value column")]
        for args, why in cases:
            with self.subTest(args=args), self.assertRaisesRegex(influx_source.SourceError, why):
                self.fetch(args[0], *args[1:], T0, T0 + 10 ** 9)
        with self.assertRaisesRegex(influx_source.SourceError, "more than 10 points"):
            self.fetch("vib", "time", ["value"], ["sensor_id"], T0, T0 + 10 ** 9, slice_s=0.001, max_points=10)
        self.assertFalse(self.out.exists())
        self.assertFalse(Path(f"{self.out}.partial").exists())


if __name__ == "__main__":
    unittest.main()
