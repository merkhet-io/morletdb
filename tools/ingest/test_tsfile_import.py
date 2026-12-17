"""The Apache TsFile reader of morlet_import.py (#724) on files written with the tsfile package (no database).

Needs `python -m pip install -r requirements-tsfile.txt`; CI installs it and fails if these tests are skipped."""
import argparse
import math
import struct
import tempfile
import unittest
from fractions import Fraction
from pathlib import Path

import numpy as np

import morlet_import as mi

try:
    import tsfile as tsf
except ImportError:                       # pragma: no cover - CI installs it
    tsf = None


def opts(**kw):
    base = dict(format=None, rate=None, time_column=None, unit=None, prefix="", extractor=None, context_columns=None,
                time_origin=None, anchor_tolerance_s=None, no_anchors=False, precision="us", min_rate=100.0,
                max_points=None)
    base.update(kw)
    return argparse.Namespace(**base)


def bits(x):
    return struct.pack("<d", float(x))


def mapped(anchors, n, rate):
    """The UTC time of sample n by the server's rule (morlet_sample_utc): linear between the two anchors of a block,
    after a block's last anchor at the nominal rate; and the uncertainty there."""
    i = max(j for j, a in enumerate(anchors) if a[0] <= n)
    k, tk, uk, _ = anchors[i]
    if i + 1 < len(anchors) and not anchors[i + 1][3]:
        k2, tk2, uk2, _ = anchors[i + 1]
        lam = Fraction(n - k, k2 - k)
        return tk + lam * (tk2 - tk), (1 - lam) * uk + lam * uk2
    return tk + (n - k) * Fraction(1_000_000_000) / Fraction(repr(float(rate))), Fraction(uk)


@unittest.skipUnless(tsf, "needs the tsfile package (requirements-tsfile.txt)")
class TsFileImport(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())

    def table_file(self):
        """Table model, microsecond timestamps: two devices (tag ch) of INT32 counts at 10 kHz with jitter and a gap;
        a DOUBLE field with full-precision values on device a only; a BOOLEAN field; a 1 Hz slow field."""
        p = self.tmp / "plc.tsfile"
        cols = [tsf.ColumnSchema("line", tsf.TSDataType.STRING, tsf.ColumnCategory.TAG),
                tsf.ColumnSchema("ch", tsf.TSDataType.STRING, tsf.ColumnCategory.TAG),
                tsf.ColumnSchema("counts", tsf.TSDataType.INT32, tsf.ColumnCategory.FIELD),
                tsf.ColumnSchema("x", tsf.TSDataType.DOUBLE, tsf.ColumnCategory.FIELD),
                tsf.ColumnSchema("ok", tsf.TSDataType.BOOLEAN, tsf.ColumnCategory.FIELD),
                tsf.ColumnSchema("temp", tsf.TSDataType.FLOAT, tsf.ColumnCategory.FIELD)]
        rng = np.random.default_rng(724)
        n = 3000
        base = 1_789_000_000_000_000                       # microseconds since 1970
        times = [base + 100 * i + int(rng.integers(-3, 4)) + (50_000 if i >= 2000 else 0) for i in range(n)]
        self.times = times
        self.counts = {c: [int(v) for v in rng.integers(-2048, 2048, n)] for c in ("a", "b")}
        self.x = rng.normal(0, 1, n).tolist()
        w = tsf.TsFileTableWriter(str(p), tsf.TableSchema("plc", cols))
        t = tsf.Tablet(["line", "ch", "counts", "x", "ok", "temp"],
                       [c.get_data_type() for c in cols], 2 * n)
        k = 0
        for ch in ("a", "b"):
            for i in range(n):
                t.add_timestamp(k, times[i])
                t.add_value_by_index(0, k, "L1")
                t.add_value_by_index(1, k, ch)
                t.add_value_by_index(2, k, self.counts[ch][i])
                if ch == "a":
                    t.add_value_by_index(3, k, self.x[i])
                t.add_value_by_index(4, k, bool(i % 2))
                if i % 10000 == 0 or i == n - 1:      # two points about 0.3 s apart: a trend, not a waveform
                    t.add_value_by_index(5, k, 21.5)
                k += 1
        w.write_table(t)
        w.close()
        return p

    def test_table_model_counts_doubles_skips_and_anchors(self):
        recs = mi.recordings(self.table_file(), opts())
        by = {(r.metadata["tags"]["ch"], r.metadata["measurement"]): r for r in recs}
        self.assertEqual(sorted(by), [("a", "counts"), ("a", "x"), ("b", "counts")])
        for ch in ("a", "b"):
            r = by[(ch, "counts")]
            self.assertEqual(r.samples.tolist(), [float(v) for v in self.counts[ch]])
            self.assertEqual((r.quantum, r.unit), (1.0, "counts"))
            self.assertAlmostEqual(r.rate, 10_000, delta=1)
            self.assertEqual(r.metadata["tags"], {"line": "L1", "ch": ch})
            self.assertEqual((r.metadata["model"], r.metadata["table"], r.metadata["data_type"]),
                             ("table", "plc", "INT32"))
            self.assertEqual(r.metadata["timestamp_precision"], "us")
            self.assertEqual((r.metadata["encoding"], r.metadata["compression"]), ("TS_2DIFF", "LZ4"))
            # every original timestamp is within the reported uncertainty of the anchor mapping
            self.assertEqual(r.times_ns, [t * 1000 for t in self.times])
            self.assertGreaterEqual(r.metadata["time_axis"]["blocks"], 2)       # the 50 ms gap breaks the line
            for n, tn in enumerate(r.times_ns):
                at, u = mapped(r.anchors, n, r.rate)
                self.assertLessEqual(abs(tn - at), u, n)
        x = by[("a", "x")]
        self.assertEqual(len(x.samples), len(self.x))
        self.assertTrue(all(bits(a) == bits(b) for a, b in zip(self.x, x.samples)))
        self.assertEqual(x.unit, "unknown")
        reasons = {s["series"]: s["reason"] for s in mi.SKIPPED[str(self.tmp / "plc.tsfile")]}
        self.assertIn("BOOLEAN", reasons["plc.ok"])
        self.assertTrue(any("below --min-rate" in why for name, why in reasons.items() if name.endswith(".temp")))
        self.assertNotEqual(by[("a", "counts")].recording_id, by[("b", "counts")].recording_id)

    def test_precision_is_required_and_max_points_is_kept(self):
        p = self.table_file()
        with self.assertRaisesRegex(ValueError, "--precision"):
            mi.recordings(p, opts(precision=None))
        with self.assertRaisesRegex(ValueError, "more than --max-points 1000"):
            mi.recordings(p, opts(max_points=1000))
        # 6,000 counts, 3,000 x and 4 temp points (2 per device) are kept; the null x and temp cells of the 6,000 rows do not count
        self.assertEqual(len(mi.recordings(p, opts(max_points=9004))), 3)
        with self.assertRaisesRegex(ValueError, "more than --max-points 9003"):
            mi.recordings(p, opts(max_points=9003))
        for bad in (0, -1):
            with self.assertRaisesRegex(ValueError, "--max-points must be"):
                mi.recordings(p, opts(max_points=bad))

    def tree_file(self, series):
        """Tree model, millisecond timestamps at 1 kHz: series is [(measurement, type, encoding, values)]."""
        p = self.tmp / "tree.tsfile"
        w = tsf.TsFileWriter(str(p))
        for m, dt, enc, _ in series:
            w.register_timeseries("root.plc.d1", tsf.TimeseriesSchema(m, dt, enc, tsf.Compressor.LZ4))
        for m, dt, _, values in series:
            t = tsf.Tablet([m], [dt], len(values))
            t.set_table_name("root.plc.d1")
            for i, v in enumerate(values):
                t.add_timestamp(i, 1_789_000_000_000 + i)
                t.add_value_by_index(0, i, v)
            w.write_tablet(t)
        w.close()
        return p

    def test_tree_model_exact_floats_encoding_notes_and_refusals(self):
        rng = np.random.default_rng(1)
        exact = rng.normal(0, 1000, 500).tolist() + [-0.0, 5e-324]
        rounded = rng.normal(0, 1000, 502).tolist()
        nan = rng.normal(0, 1, 502).tolist()
        nan[7] = float("nan")
        T = tsf.TSDataType
        E = tsf.TSEncoding
        p = self.tree_file([("v", T.DOUBLE, E.GORILLA, exact), ("r", T.DOUBLE, E.TS_2DIFF, rounded),
                            ("n", T.DOUBLE, E.GORILLA, nan), ("big", T.INT64, E.TS_2DIFF, [2 ** 53 + 1] * 502),
                            ("f", T.FLOAT, E.GORILLA, [float(np.float32(v)) for v in exact[:502]])])
        recs = {r.metadata["measurement"]: r for r in mi.recordings(p, opts(precision="ms"))}
        self.assertEqual(sorted(recs), ["f", "r", "v"])
        v = recs["v"]
        self.assertEqual(len(v.samples), len(exact))
        self.assertTrue(all(bits(a) == bits(b) for a, b in zip(exact, v.samples)))       # -0.0 and subnormal too
        self.assertEqual((v.metadata["model"], v.metadata["device"], v.metadata["encoding"]),
                         ("tree", "root.plc.d1", "GORILLA"))
        self.assertAlmostEqual(v.rate, 1000, delta=0.01)
        self.assertNotIn("encoding_note", v.metadata)
        self.assertIn("TS_2DIFF", recs["r"].metadata["encoding_note"])
        f = recs["f"]
        self.assertEqual(len(f.samples), 502)
        self.assertTrue(all(bits(np.float32(a)) == bits(b) for a, b in zip(exact[:502], f.samples)))
        reasons = {s["series"]: s["reason"] for s in mi.SKIPPED[str(p)]}
        self.assertIn("NaN", reasons["root.plc.d1.n"])
        self.assertIn("2^53", reasons["root.plc.d1.big"])

    def test_conflicting_repeated_timestamp_is_refused(self):
        p = self.tmp / "dup.tsfile"
        w = tsf.TsFileTableWriter(str(p), tsf.TableSchema("t", [tsf.ColumnSchema("v", tsf.TSDataType.INT32,
                                                                                    tsf.ColumnCategory.FIELD)]),
                                  allow_non_decreasing_timestamps=True)
        values = list(range(600))
        times = [i * 100 for i in range(600)]
        times[300] = times[299]                           # same timestamp, another value
        t = tsf.Tablet(["v"], [tsf.TSDataType.INT32], 600)
        for i in range(600):
            t.add_timestamp(i, times[i])
            t.add_value_by_index(0, i, values[i])
        w.write_table(t)
        w.close()
        # the setting is process-wide in tsfile 2.5.1: switch it back for the other tests
        tsf.TsFileWriter(str(self.tmp / "reset.tsfile"), 128 * 1024 * 1024, False).close()
        self.assertEqual(mi.recordings(p, opts()), [])
        reasons = {s["series"]: s["reason"] for s in mi.SKIPPED[str(p)]}
        self.assertIn("two values at timestamp", reasons["t.v"])


if __name__ == "__main__":
    unittest.main()
