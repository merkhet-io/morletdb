"""The embedded edition (#351). Needs the morlet-sqlite library: MORLETDB_SQLITE_LIB or a platform wheel; set
MORLET_SDK_REQUIRE_SQLITE=1 to fail instead of skipping without it."""
import itertools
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
# the storage guard (#689) is an addition to ABI 1; an older library lacks it
GUARD = not MISSING and all(hasattr(morletdb._local._lib(), "morlet_sqlite_" + f) for f in
                            ("open_guarded", "storage_status_json", "create_recording_and_append"))
# file format 2 and declarative retention (#689), also additions to ABI 1
FORMAT2 = not MISSING and all(hasattr(morletdb._local._lib(), "morlet_sqlite_" + f) for f in
                              ("open_with", "format_version", "upgrade_format", "set_retention_policy",
                               "retention_policy_json", "retention", "last_retention_json", "pin"))

# triggered captures in file format 2 (#688)
CAPTURES = not MISSING and all(hasattr(morletdb._local._lib(), "morlet_sqlite_" + f) for f in
                               ("create_capture_series", "append_capture", "capture_query"))


def noise(n, seed=7):
    """Incompressible samples (about 8 bytes each when encoded)."""
    return np.random.default_rng(seed).random(n)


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


class _CountingLib:
    """Stands in for the loaded library: counts the native calls, and can hide functions (an older library)."""

    def __init__(self, lib, hide=()):
        self.lib, self.hide, self.calls = lib, set(hide), {}

    def __getattr__(self, name):
        if name in self.hide:
            raise AttributeError(name)
        f = getattr(self.lib, name)

        def call(*args):
            self.calls[name] = self.calls.get(name, 0) + 1
            return f(*args)
        return call


@unittest.skipIf(MISSING, f"morlet-sqlite library not available: {MISSING}")
@unittest.skipUnless(not MISSING and hasattr(morletdb._local._lib(), "morlet_sqlite_recording_json"),
                     "morlet-sqlite library without recording_json (#716)")
class OneRecordingLookupTest(unittest.TestCase):
    """#716: read, ingest and recording look one recording up by its id instead of listing every recording in the
    file (morlet_sqlite_info_json), so their cost does not grow with the number of recordings."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.path = Path(self.dir.name) / "many.morlet"
        self.real = morletdb._local._lib()

    def tearDown(self):
        morletdb._local._LIB = self.real
        self.dir.cleanup()

    def counting(self, hide=()):
        morletdb._local._LIB = lib = _CountingLib(self.real, hide)
        return lib

    def fill(self, db):
        start = datetime(2026, 3, 1, 8, 0, tzinfo=timezone.utc)
        for i in range(20):
            db.ingest(f"r{i:02d}", np.arange(i + 1, dtype=np.float64), sample_rate_hz=100 + i, channel="x",
                      unit="g", start_time=start, metadata={"i": i})

    def test_read_ingest_and_recording_do_not_list_all_recordings(self):
        with morletdb.open(self.path) as db:
            self.fill(db)
            listed = {r.recording_id: r for r in db.recordings()}
            lib = self.counting()
            iv = db.read("r07", 2, 8)
            self.assertEqual((iv.samples.tolist(), iv.recording), ([2., 3., 4., 5., 6., 7.], listed["r07"]))
            self.assertEqual(db.recording("r13"), listed["r13"])
            rec = db.ingest("new", [-0.0, 1.0], sample_rate_hz=5, channel="y", unit="V", metadata={"k": "v"})
            self.assertEqual((rec.recording_id, rec.samples, rec.metadata), ("new", 2, {"k": "v"}))
            big = db.ingest("big", [1.0], sample_rate_hz=1, channel="z", unit="", metadata={"note": "é" * 5000})
            self.assertEqual(big.metadata["note"], "é" * 5000)       # larger than the first buffer
            with self.assertRaisesRegex(morletdb.InvalidInputError, "past the end"):
                db.read("r03", 0, 5)
            for missing in ("missing", "r07\0x", "lone-\ud800", 7):
                with self.assertRaises(morletdb.NotFoundError, msg=repr(missing)):
                    db.recording(missing)
            with self.assertRaises(morletdb.NotFoundError):
                db.read("missing", 0, 1)
            self.assertEqual(lib.calls.get("morlet_sqlite_info_json", 0), 0, lib.calls)
            self.assertGreaterEqual(lib.calls.get("morlet_sqlite_recording_json", 0), 4, lib.calls)
            morletdb._local._LIB = self.real
            self.assertEqual(db.recording("new"), {r.recording_id: r for r in db.recordings()}["new"])

    def test_an_older_library_falls_back_to_the_list(self):
        with morletdb.open(self.path) as db:
            self.fill(db)
            listed = {r.recording_id: r for r in db.recordings()}
            lib = self.counting(hide={"morlet_sqlite_recording_json"})
            self.assertEqual(db.read("r07", 2, 8).recording, listed["r07"])
            self.assertEqual(db.recording("r13"), listed["r13"])
            with self.assertRaises(morletdb.NotFoundError):
                db.recording("missing")
            self.assertGreaterEqual(lib.calls.get("morlet_sqlite_info_json", 0), 2, lib.calls)


@unittest.skipIf(MISSING, f"morlet-sqlite library not available: {MISSING}")
@unittest.skipUnless(GUARD, "this morlet-sqlite library has no storage guard (#689)")
@unittest.skipUnless(os.name == "posix", "the storage guard is Unix only")
class StorageGuardTest(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.path = Path(self.dir.name) / "line3.morlet"

    def tearDown(self):
        self.dir.cleanup()

    def _chunk_rows(self):
        c = sqlite3.connect(self.path)
        try:
            return c.execute("SELECT recording_id, start_sample, sample_count, encoded FROM chunks "
                             "ORDER BY 1, 2").fetchall()
        finally:
            c.close()

    def test_reserve_refuses_without_a_change(self):
        # #689: a reserve larger than any disk refuses every append; nothing changes and reads go on
        x = np.arange(10_000, dtype=np.float64)
        with morletdb.open(self.path) as db:
            db.ingest("r", x, sample_rate_hz=1000, channel="x", unit="V")
            st = db.storage_status()
            self.assertEqual(set(st), {"free_bytes", "total_bytes", "reserve_bytes", "file_bytes", "wal_bytes",
                                       "reusable_bytes", "state"})
            self.assertEqual((st["reserve_bytes"], st["state"]), (0, "ok"))
            self.assertTrue(0 < st["free_bytes"] <= st["total_bytes"] and st["file_bytes"] > 0)
        rows = self._chunk_rows()
        with morletdb.open(self.path, min_free_bytes=2**64 - 1) as db:
            with self.assertRaisesRegex(morletdb.StorageReserveError, r"^storage reserve reached: \d+ bytes free"):
                db.append("r", 10_000, x)
            with self.assertRaises(morletdb.StorageReserveError):
                db.append_chunks("r", 10_000, x, [5000, 5000])
            with self.assertRaises(morletdb.StorageReserveError):
                db.ingest("q", x, sample_rate_hz=1000, channel="x", unit="V")
            with self.assertRaises(morletdb.StorageReserveError):
                db.ingest_empty("q", sample_rate_hz=1000, channel="x", unit="V")
            self.assertEqual([r.recording_id for r in db.recordings()], ["r"])
            self.assertEqual(db.recording("r").samples, 10_000)
            self.assertEqual(db.read("r", 0, 10_000).samples.tobytes(), x.tobytes())
            self.assertEqual(db.append("r", 0, x), 10_000)            # an identical replay stays a no-op
            st = db.storage_status()
            self.assertEqual((st["reserve_bytes"], st["state"]), (2**64 - 1, "refusing"))
        self.assertEqual(self._chunk_rows(), rows)
        with morletdb.open(self.path, min_free_bytes=0, min_free_percent=0) as db:
            self.assertEqual(db.append("r", 10_000, x), 20_000)

    def test_percentage_reserve_from_the_current_free_space(self):
        # the reserve is set 50 kB below the free space; the append needs megabytes
        with morletdb.open(self.path) as db:
            db.ingest("r", [1.0], sample_rate_hz=1000, channel="x", unit="V")
            st = db.storage_status()
        pct = (st["free_bytes"] - 50_000) / st["total_bytes"] * 100
        with morletdb.open(self.path, min_free_percent=pct) as db:
            self.assertGreater(db.storage_status()["reserve_bytes"], st["free_bytes"] - 1_000_000)
            with self.assertRaises(morletdb.StorageReserveError):
                db.append("r", 1, noise(1_000_000))
            self.assertEqual(db.recording("r").samples, 1)

    def test_a_refused_ingest_leaves_no_recording(self):
        # the row alone fits above the reserve, the first batch of samples does not: nothing is created
        with morletdb.open(self.path) as db:
            free = db.storage_status()["free_bytes"]
        with morletdb.open(self.path, min_free_bytes=free - 100_000) as db:
            with self.assertRaises(morletdb.StorageReserveError):
                db.ingest("q", noise(1_000_000), sample_rate_hz=1000, channel="x", unit="V")
            self.assertEqual(db.recordings(), [])
        # with room, an ingest of several batches arrives whole
        x = noise(600_000)
        with morletdb.open(self.path, min_free_bytes=1) as db:
            self.assertEqual(db.ingest("q", x, sample_rate_hz=1000, channel="x", unit="V").samples, 600_000)
            self.assertEqual(db.read("q", 0, 600_000).samples.tobytes(), x.tobytes())

    def test_placement(self):
        # #689: a file on the same filesystem as a forbidden path is refused before it is created
        for forbid in ([self.dir.name], [Path(self.dir.name)], ["/dev", self.dir.name]):
            with self.assertRaisesRegex(morletdb.InvalidInputError, "same filesystem"):
                morletdb.open(self.path, forbid_filesystem_of=forbid)
            self.assertFalse(self.path.exists())
        # fail closed, as an I/O error rather than invalid input
        with self.assertRaisesRegex(morletdb.StorageIOError, "^storage I/O error: cannot read the filesystem"):
            morletdb.open(self.path, forbid_filesystem_of=[os.path.join(self.dir.name, "missing")])
        self.assertFalse(self.path.exists())
        if os.stat("/dev").st_dev != os.stat(self.dir.name).st_dev:
            with morletdb.open(self.path, forbid_filesystem_of=["/dev"]) as db:
                db.ingest("r", [1.0], sample_rate_hz=1, channel="x", unit="V")
        with morletdb.open(self.path, forbid_filesystem_of=[]) as db:
            self.assertEqual(db.storage_status()["state"], "ok")

    def test_arguments_are_checked(self):
        bad = [dict(min_free_bytes=-1), dict(min_free_bytes=2**64), dict(min_free_bytes=True),
               dict(min_free_bytes=1.5), dict(min_free_bytes="1"), dict(min_free_percent=-1),
               dict(min_free_percent=100), dict(min_free_percent=float("nan")), dict(min_free_percent=True),
               dict(min_free_percent="5"), dict(min_free_percent=1j), dict(min_free_percent=np.complex128(1)),
               dict(min_free_percent=np.complex64(5)), dict(forbid_filesystem_of="/"),
               dict(forbid_filesystem_of=Path("/")), dict(forbid_filesystem_of=[b"/"]),
               dict(forbid_filesystem_of=["/\0x"]), dict(forbid_filesystem_of=5)]
        for kw in bad:
            with self.assertRaises(morletdb.InvalidInputError, msg=repr(kw)):
                morletdb.open(self.path, **kw)
        self.assertFalse(self.path.exists())
        with morletdb.open(self.path, min_free_bytes=np.uint64(1), min_free_percent=np.float32(0.5)) as db:
            self.assertGreaterEqual(db.storage_status()["reserve_bytes"], 1)


@unittest.skipUnless(FORMAT2, "this morlet-sqlite library has no file format 2 (#689)")
class RetentionTest(unittest.TestCase):
    NOW = 1_800_000_000 * 10**9
    DAY = 86_400 * 10**9

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.path = Path(self.dir.name) / "r.morlet"

    def tearDown(self):
        self.dir.cleanup()

    def add(self, db, rid, days_old, **meta):
        db.ingest(rid, noise(2000, seed=len(rid)), sample_rate_hz=1000, channel="vib", unit="g",
                  start_time=self.NOW - days_old * self.DAY, metadata=meta)

    def test_formats(self):
        with morletdb.open(self.path) as db:
            self.assertEqual(db.format_version, 2)
        with sqlite3.connect(self.path) as c:
            self.assertEqual(c.execute("PRAGMA user_version").fetchone()[0], 2)
        old = Path(self.dir.name) / "one.morlet"
        with morletdb.open(old, file_format=1) as db:
            self.assertEqual(db.format_version, 1)
            self.add(db, "a", 3)
            with self.assertRaisesRegex(morletdb.InvalidInputError, "upgrade_format"):
                db.set_retention_policy({"schema": "morlet-retention/1", "rules": []})
            self.assertTrue(db.upgrade_format())
            self.assertFalse(db.upgrade_format())
            self.assertEqual(db.format_version, 2)
            self.assertEqual(len(db.read("a", 0, 2000).samples), 2000)
        for bad in (0, 3, True, "2"):
            with self.subTest(bad=bad), self.assertRaises(morletdb.InvalidInputError):
                morletdb.open(Path(self.dir.name) / "x.morlet", file_format=bad)

    def test_policy_plan_apply_and_pins(self):
        with morletdb.open(self.path) as db:
            for rid, age in (("a", 30), ("b", 20), ("c", 10)):
                self.add(db, rid, age)
            self.add(db, "keep-me", 40, retain=True)
            self.add(db, "pinned", 50)
            db.pin("pinned", "incident 1187")
            self.assertIsNone(db.retention_policy())
            self.assertEqual(db.apply_retention(now=self.NOW)["deletions"], [])     # no policy: nothing
            policy = {"schema": "morlet-retention/1", "keep": [{"metadata": {"retain": True}}],
                      "rules": [{"name": "vib", "match": {"channel": "vib"}, "max_age_s": 15 * 86_400}]}
            self.assertEqual(db.set_retention_policy(policy, set_by="ops", now=self.NOW), 1)
            self.assertEqual(db.retention_policy()["document"], policy)
            plan = db.plan_retention(now=self.NOW)
            self.assertEqual([d["recording_id"] for d in plan["deletions"]], ["a", "b"])
            self.assertFalse(plan["applied"])
            self.assertEqual(len(db.recordings()), 5)
            report = db.apply_retention(now=self.NOW)
            self.assertTrue(report["applied"])
            self.assertEqual(report["deleted_samples"], 4000)
            self.assertEqual(sorted(r.recording_id for r in db.recordings()), ["c", "keep-me", "pinned"])
            db.unpin("pinned")
            self.assertEqual([d["recording_id"] for d in db.apply_retention(now=self.NOW)["deletions"]], ["pinned"])
        with sqlite3.connect(self.path) as c:
            rows = c.execute("SELECT recording_id, rule, reason, samples FROM retention_log ORDER BY run_ns, "
                             "recording_id").fetchall()
        self.assertEqual(rows, [("a", "vib", "age", 2000), ("b", "vib", "age", 2000), ("pinned", "vib", "age", 2000)])

    def test_invalid_policies_and_arguments(self):
        with morletdb.open(self.path) as db:
            for bad in ({"rules": []}, {"schema": "morlet-retention/1", "rules": [{"name": "x", "match": {}}]},
                        {"schema": "morlet-retention/1", "rules": [{"name": "x", "match": {}, "max_age": 5}]},
                        {"schema": "morlet-retention/1", "rules": [], "x": float("nan")}, "not json", {1j: 2}):
                with self.subTest(bad=bad), self.assertRaises(morletdb.InvalidInputError):
                    db.set_retention_policy(bad)
            self.assertIsNone(db.retention_policy())
            with self.assertRaises(morletdb.NotFoundError):
                db.pin("missing", "x")
            for now in (True, 2**63, "today"):
                with self.subTest(now=now), self.assertRaises(morletdb.InvalidInputError):
                    db.plan_retention(now=now)


@unittest.skipIf(not CAPTURES, f"morlet-sqlite library without captures: {MISSING}")
class CaptureTest(unittest.TestCase):
    # the server's setup A and its fingerprint (extensions/pg_morlet capture tests)
    SETUP = {"trigger": {"source": "ia", "level": "-1.5", "edge": "rising", "hysteresis": "0.05"},
             "roles": {"vib": {"unit": "g", "rate_hz": "25600", "pretrigger_samples": 8, "buffer_samples": 32},
                       "ia": {"rate_hz": "8000", "quantum": "0.001", "unit": "A", "channel": "I phase A",
                              "buffer_samples": 16, "pretrigger_samples": 4}},
             "buffer_note": "line1\nline2 \"q\" \u00b5"}
    T = 1_767_225_600_123_456_789

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.path = Path(self.dir.name) / "c.morlet"

    def tearDown(self):
        self.dir.cleanup()

    def append(self, db, seq, t, ia, **kw):
        return db.append_capture("axis-3", epoch="boot-1", seq=seq, trigger_utc_ns=t, trigger_uncertainty_ns=1000,
                                 clock_source="controller", trigger_sample=4, setup=self.SETUP,
                                 samples={"ia": ia, "vib": np.sin(np.arange(32))}, **kw)

    def test_capture_round_trip(self):
        ia = np.round(np.arange(16) * 0.001, 3)
        with morletdb.open(self.path) as db:
            self.assertEqual(db.capture_fingerprint(self.SETUP),
                             "51067c05b5781ec29358fc9becb8afe4f4df65ec90d397e5ee831ef56fb07cf6")
            self.assertTrue(db.create_capture_series("axis-3", machine="M7", provenance={"vendor": "v"}))
            self.assertFalse(db.create_capture_series("axis-3", machine="M7", provenance={"vendor": "v"}))
            self.assertTrue(self.append(db, 7, self.T, ia))
            self.assertFalse(self.append(db, 7, self.T, ia), "identical retry")
            ia2 = ia.copy()
            ia2[0] = -0.0
            with self.assertRaises(morletdb.ConflictError):
                self.append(db, 7, self.T, ia2)
            self.assertTrue(self.append(db, 9, self.T + 10**9, ia))
            caps = db.list_captures("axis-3", 0, 2 * self.T)
            self.assertEqual([(c["seq"], c["gap_before"]) for c in caps], [(7, None), (9, "missed")])
            self.assertEqual(caps[0]["acquisition_id"],
                             "be6033768b9f01cd4edc2948c333212983ac78a98f0b9f78fc82c0954d57493d")
            gaps = db.capture_gaps("axis-3", 0, 2 * self.T)
            self.assertEqual((gaps[0]["first_missed"], gaps[0]["last_missed"]), (8, 8))
            rid = "cfab0f53d2673e4f054c0fd7d5fec49e8bd735b03dadb97ca2dfc59acd90ff0e"
            self.assertEqual(db.read(rid, 0, 16).samples.tobytes(), np.asarray(ia, dtype="<f8").tobytes())
            rows = db.compare_capture(caps[1]["acquisition_id"])
            self.assertEqual({r["status"] for r in rows}, {"insufficient_history"})
            with self.assertRaises(morletdb.InvalidInputError):
                db.append_capture("axis-3", epoch="e", seq=1, trigger_utc_ns=1, trigger_uncertainty_ns=None,
                                  clock_source="daq", trigger_sample=4,
                                  setup='{"roles":{},"roles":{}}', samples={"ia": ia})
            # SDK errors, never raw Python ones; an unbounded role stops at the largest buffer
            with self.assertRaises(morletdb.InvalidInputError):
                self.append(db, 10, self.T + 3 * 10**9, [10**400] + [0.0] * 15)
            with self.assertRaises(morletdb.InvalidInputError):
                self.append(db, 10, self.T + 3 * 10**9, itertools.repeat(0.0))
            with self.assertRaises(morletdb.InvalidInputError):
                db.capture_fingerprint({"roles": object()})
            deep: list = []
            for _ in range(100_000):
                deep = [deep]
            with self.assertRaises(morletdb.InvalidInputError):
                self.append(db, 10, self.T + 3 * 10**9, [0.0] * 16, metadata={"d": deep})


if __name__ == "__main__":
    unittest.main()
