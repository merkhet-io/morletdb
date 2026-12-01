#!/usr/bin/env python3
"""Checks the reference reader (standard library only) against the committed corpora (testdata/morlet-file-1 and
morlet-file-2), and,
when the morlet-sqlite library is available (MORLETDB_SQLITE_LIB or a platform wheel), against fresh files written
by it. Run: python reference/python/test_reference.py"""
import hashlib
import json
import random
import struct
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
CORPORA = [HERE.parent.parent / "testdata" / f"morlet-file-{n}" for n in (1, 2)]
sys.path.insert(0, str(HERE))
import morletfile  # noqa: E402


class Corpus(unittest.TestCase):
    def test_files_are_unchanged(self):
        for corpus in CORPORA:
            for line in (corpus / "SHA256SUMS").read_text().splitlines():
                digest, name = line.split()
                self.assertEqual(hashlib.sha256((corpus / name).read_bytes()).hexdigest(), digest, f"{corpus}/{name}")

    def test_every_case_reads_bit_for_bit(self):
        for corpus in CORPORA:
            expected = json.loads((corpus / "expected.json").read_text())
            recs = {r["recording_id"]: r for r in morletfile.recordings(corpus / "corpus.morlet")}
            self.assertEqual(set(recs), set(expected), corpus)
            for name, e in expected.items():
                self.assertEqual(recs[name]["end_sample"], e["samples"], name)
                x = morletfile.read(corpus / "corpus.morlet", name, 0, e["samples"])
                self.assertEqual(hashlib.sha256(struct.pack(f"<{len(x)}d", *x)).hexdigest(), e["sha256_float64le"],
                                 f"{corpus.name}/{name}")
                self.assertEqual([repr(v) for v in x[:4]], e["first"], name)

    def test_format_2_tables(self):
        import sqlite3
        from contextlib import closing
        with closing(sqlite3.connect(CORPORA[1] / "corpus.morlet")) as c:
            self.assertEqual(c.execute("PRAGMA user_version").fetchone()[0], 2)
            log = c.execute("SELECT recording_id, rule, reason, samples, recording FROM retention_log").fetchall()
            self.assertEqual([r[:4] for r in log], [("expired", "year", "age", 100)])
            self.assertEqual(json.loads(log[0][4])["channel"], "expired")
            self.assertEqual(c.execute("SELECT recording_id FROM pins").fetchall(), [("edge-values",)])
            doc = json.loads(c.execute("SELECT document FROM retention_policies").fetchone()[0])
            self.assertEqual(doc["schema"], "morlet-retention/1")
            # the capture tables (#688): IDs and fingerprint as the server computes them
            caps = c.execute("SELECT acquisition_id, seq, fingerprint, complete FROM captures ORDER BY seq").fetchall()
            self.assertEqual([r[1] for r in caps], [7, 9])
            self.assertEqual([r[3] for r in caps], [1, 1])
            self.assertEqual(caps[0][0], "be6033768b9f01cd4edc2948c333212983ac78a98f0b9f78fc82c0954d57493d")
            self.assertEqual({r[2] for r in caps}, {"51067c05b5781ec29358fc9becb8afe4f4df65ec90d397e5ee831ef56fb07cf6"})
            setup = c.execute("SELECT setup FROM capture_setups WHERE fingerprint=?", (caps[0][2],)).fetchone()[0]
            self.assertEqual(hashlib.sha256(setup.encode()).hexdigest(), caps[0][2])
            members = c.execute("SELECT role, recording_id, offset_ns FROM acquisition_members "
                                "WHERE acquisition_id=? ORDER BY role", (caps[0][0],)).fetchall()
            self.assertEqual(members, [
                ("ia", "cfab0f53d2673e4f054c0fd7d5fec49e8bd735b03dadb97ca2dfc59acd90ff0e", -500000),
                ("vib", "3bf252967f3fec1b13e1aedcadf5cbf8051a9aec9c59b18fea62696f96f60f9d", -312500)])

    def test_corruption_is_detected(self):
        import sqlite3
        from contextlib import closing
        with closing(sqlite3.connect(CORPORA[0] / "corpus.morlet")) as c:
            enc = bytearray(c.execute("SELECT encoded FROM chunks LIMIT 1").fetchone()[0])
        enc[len(enc) // 2] ^= 1
        with self.assertRaisesRegex(morletfile.FormatError, "checksum"):
            morletfile.decode_chunk(enc)


class AgainstTheLibrary(unittest.TestCase):
    """Random files from the writer (morletdb.open) read the same through the reference reader."""

    def test_random_files(self):
        try:
            sys.path.insert(0, str(HERE.parent.parent / "sdk" / "python" / "src"))
            import numpy as np
            import morletdb
            morletdb._local._lib()
        except Exception as e:      # numpy, the SDK or the library missing
            self.skipTest(f"writer not available: {e}")
        rnd = np.random.default_rng(7)
        with tempfile.TemporaryDirectory() as d:
            f = Path(d) / "r.morlet"
            with morletdb.open(f) as db:
                for k in range(12):
                    n = int(rnd.integers(1, 60_000))
                    q = [1.0, 1 / 512, 0.1, 0.0625][k % 4]
                    x = {0: np.round(rnd.normal(0, 1000, n)) * q, 1: rnd.normal(0, 1, n),
                         2: 17.3 + np.round(rnd.normal(0, 100, n)) * 0.01}[k % 3]
                    x[rnd.integers(0, n, max(1, n // 500))] = -0.0
                    db.ingest(f"r{k}", x, sample_rate_hz=1000.0, channel="x", unit="", sample_quantum=q)
                    a = int(rnd.integers(0, n))
                    b = int(rnd.integers(a + 1, n + 1))
                    got = morletfile.read(f, f"r{k}", a, b)
                    self.assertEqual(struct.pack(f"<{len(got)}d", *got), x[a:b].astype("<f8").tobytes(), f"r{k}")


if __name__ == "__main__":
    random.seed(0)
    unittest.main(verbosity=2)
