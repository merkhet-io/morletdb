"""The embedded edition (#351). Needs the morlet-sqlite library: MORLETDB_SQLITE_LIB or a platform wheel; set
MORLET_SDK_REQUIRE_SQLITE=1 to fail instead of skipping without it."""
import os
import sqlite3
import tempfile
import unittest
from datetime import datetime, timezone
from pathlib import Path

import numpy as np

import morletdb

try:
    morletdb._local._lib()
    MISSING = None
except morletdb.UnsupportedError as e:
    MISSING = str(e)
    if os.environ.get("MORLET_SDK_REQUIRE_SQLITE") == "1":
        raise


@unittest.skipIf(MISSING, f"morlet-sqlite library not available: {MISSING}")
class LocalStoreTest(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.path = Path(self.dir.name) / "line3.morlet"

    def tearDown(self):
        self.dir.cleanup()

    def test_ingest_read_stats_and_reopen(self):
        x = np.round(np.sin(np.arange(600_000) / 9.0) * 3000) * (100 / 32768)
        start = datetime(2026, 3, 1, 8, 0, tzinfo=timezone.utc)
        with morletdb.open(self.path) as db:
            rec = db.ingest("pump-7/accel-x", x, sample_rate_hz=25_600, channel="accel-x", unit="m/s^2",
                            start_time=start, metadata={"asset": "pump-7"}, sample_quantum=100 / 32768)
            self.assertEqual((rec.samples, rec.channel, rec.unit, rec.metadata["asset"]),
                             (600_000, "accel-x", "m/s^2", "pump-7"))
            self.assertEqual(rec.start_time, start)
            self.assertEqual(db.read("pump-7/accel-x", 40_960, 45_056).samples.tobytes(), x[40_960:45_056].tobytes())
            st = db.stats("pump-7/accel-x", 1000, 300_000)
            part = x[1000:300_000]
            self.assertEqual((st.sample_count, st.min, st.max), (299_000, part.min(), part.max()))
            self.assertAlmostEqual(st.mean, part.mean(), delta=1e-12)
            self.assertEqual(db.append("pump-7/accel-x", 600_000, x[:10]), 600_010)
            self.assertEqual(db.append("pump-7/accel-x", 600_000, x[:10]), 600_010)      # identical replay
            with self.assertRaises(morletdb.ConflictError):
                db.append("pump-7/accel-x", 0, x[:10] + 1)
            with self.assertRaises(morletdb.InvalidInputError):
                db.read("pump-7/accel-x", 0, 700_000)
            with self.assertRaises(morletdb.NotFoundError):
                db.stats("missing", 0, 10)
            with self.assertRaises(morletdb.InvalidInputError):
                db.append("pump-7/accel-x", 600_010, [np.nan])
        with morletdb.open(self.path, durability="normal") as db:
            self.assertEqual([r.recording_id for r in db.recordings()], ["pump-7/accel-x"])
            self.assertEqual(db.read("pump-7/accel-x", 0, 600_000).samples.tobytes(), x.tobytes())

    def test_a_nul_in_a_c_string_is_refused_before_any_change(self):
        # #675: the C ABI ends a string at NUL, so "target\0different" named the existing recording "target".
        with morletdb.open(self.path) as db:
            db.ingest("target", [1., 2.], sample_rate_hz=1, channel="x", unit="g")
            for call in (lambda: db.append("target\0different", 2, [3.]),
                         lambda: db.append_chunks("target\0different", 2, [3.], [1]),
                         lambda: db.read("target\0different", 0, 2),
                         lambda: db.stats("target\0different", 0, 2),
                         lambda: db.ingest("new\0id", [1.], sample_rate_hz=1, channel="x", unit="g"),
                         lambda: db.ingest("new", [1.], sample_rate_hz=1, channel="accel\0wrong", unit="g"),
                         lambda: db.ingest_empty("new", sample_rate_hz=1, channel="x", unit="g\0other")):
                with self.assertRaisesRegex(morletdb.InvalidInputError, "NUL"):
                    call()
            self.assertEqual([r.recording_id for r in db.recordings()], ["target"])
            self.assertEqual(db.read("target", 0, 2).samples.tolist(), [1., 2.])
            # Unicode stays supported, and a NUL inside JSON metadata round-trips as an escaped character
            rec = db.ingest("pumpe-7/beschleunigung-ä", [1.], sample_rate_hz=1, channel="ä", unit="m/s²",
                            metadata={"note": "a\0b"})
            self.assertEqual((rec.channel, rec.unit, rec.metadata["note"]), ("ä", "m/s²", "a\0b"))
            with self.assertRaisesRegex(morletdb.InvalidInputError, "surrogate"):
                db.read("lone-\ud800", 0, 1)
        with self.assertRaisesRegex(morletdb.InvalidInputError, "NUL"):
            morletdb.open(str(self.path) + "\0other")

        class Labelled(os.PathLike):            # str() differs from the path actually opened
            def __init__(self, p):
                self.p = p

            def __fspath__(self):
                return self.p

            def __str__(self):
                return "somewhere-else"
        with morletdb.open(Labelled(str(self.path))) as db:
            self.assertEqual((db.path, db.recording("target").collection), (str(self.path), str(self.path)))

    def test_sample_coordinates_outside_int64_are_refused(self):
        # #676: ctypes wrapped 2**64 + 2 to 2, so the append landed at sample 2 and the read returned [0, 2).
        with morletdb.open(self.path) as db:
            db.ingest("target", [1., 2.], sample_rate_hz=1, channel="x", unit="g")
            bad = (2**64 + 2, 2**64, 2**63, -1, -2**63, -2**63 - 1, True, 1.0, "2")
            for v in bad:
                for call in (lambda: db.append("target", v, [3.]), lambda: db.append_chunks("target", v, [3.], [1]),
                             lambda: db.read("target", v, 2), lambda: db.read("target", 0, v),
                             lambda: db.stats("target", v, 2), lambda: db.stats("target", 0, v)):
                    with self.assertRaises(morletdb.InvalidInputError, msg=repr(v)):
                        call()
            # the end of an append must fit too
            with self.assertRaisesRegex(morletdb.InvalidInputError, "len"):
                db.append("target", 2**63 - 1, [3.])
            # a huge but representable end is refused before allocating
            with self.assertRaisesRegex(morletdb.InvalidInputError, "past the end"):
                db.read("target", 0, 1 << 24)
            with self.assertRaisesRegex(morletdb.InvalidInputError, "at most"):
                db.read("target", 0, 2**63 - 1)
            self.assertEqual(db.recording("target").samples, 2)
            self.assertEqual(db.read("target", 0, 2).samples.tolist(), [1., 2.])
            # valid coordinates, numpy integers and identical retries still work
            self.assertEqual(db.append("target", np.int64(2), [3.]), 3)
            self.assertEqual(db.append("target", 2, [3.]), 3)
            iv = db.read("target", np.uint32(1), 3)
            self.assertEqual((iv.ref.start_sample, iv.ref.end_sample, iv.samples.tolist()), (1, 3, [2., 3.]))
            self.assertEqual(type(iv.ref.start_sample), int)

    def test_a_foreign_file_is_refused(self):
        other = Path(self.dir.name) / "other.db"
        c = sqlite3.connect(other)
        c.execute("CREATE TABLE t(x)")
        c.commit()
        c.close()
        with self.assertRaisesRegex(morletdb.InvalidInputError, "not a MorletDB file"):
            morletdb.open(other)


if __name__ == "__main__":
    unittest.main()
