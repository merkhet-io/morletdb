"""Viewer helper tests; the API test runs only with MORLET_VIEWER_TEST_DSN (a database where
tools/viewer/demo.py has been run)."""
import json
import os
import re
import shutil
import subprocess
import sys
import unittest
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
import viewer  # noqa: E402


class Helpers(unittest.TestCase):
    def test_min_max_buckets(self):
        x = np.array([0, 5, -1, 2, 3, 9, -4, 1], float)
        offsets, lo, hi = viewer.min_max_buckets(x, 4)
        self.assertEqual(offsets, [0, 2, 4, 6])
        self.assertEqual(lo, [0, -1, 3, -4])
        self.assertEqual(hi, [5, 2, 9, 1])
        self.assertEqual(len(viewer.min_max_buckets(x, 100)[0]), 8)

    def test_snap_window(self):
        self.assertIsNone(viewer.snap_window(0, 400, 10_000))
        self.assertEqual(viewer.snap_window(1000, 6000, 100_000), (1452, 5548))
        self.assertEqual(viewer.snap_window(99_000, 99_900, 100_000), (99_194, 99_706))
        self.assertEqual(viewer.snap_window(0, 10**6, 10**7), (483_616, 516_384))

    def test_band_and_spectrum_arguments_are_validated(self):
        self.assertEqual(viewer.parse_bands(" 10-1000, 1000-5000 "), [[10.0, 1000.0], [1000.0, 5000.0]])
        self.assertEqual(viewer.parse_bands(""), [])
        for bad in ("10", "100-10", "-5-10", "a-b", ",".join(["1-2"] * 33)):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                viewer.parse_bands(bad)
        arg = lambda q: (lambda n, cast=str, d=None: cast(q.get(n, [d])[0]))       # noqa: E731
        q = {"lines": ["3200"], "window": ["flattop"], "scaling": ["rms"]}
        self.assertEqual(viewer.spectral_args(q, arg(q)), ({"lines": 3200}, "flattop", "rms", 0.5))
        for bad in ({"lines": ["800"], "segment": ["1024"]}, {"window": ["kaiser"]}, {"scaling": ["db"]},
                    {"overlap": ["1"]}):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                viewer.spectral_args(bad, arg(bad))

    def test_page_is_self_contained(self):
        page = (Path(viewer.__file__).parent / "index.html").read_text()
        self.assertNotIn("http://", page.replace("http://127.0.0.1", ""))
        self.assertNotIn("https://", page)


# The page's own selection functions, run in Node with stubbed helpers and API responses
# that the script resolves in a chosen order.
RACE = r"""
const st = { coll: null, colls: [], recs: [], rec: null, view: [0, 0], req: 0, pick: 0, acq: null, sib: [] };
const pending = {}, refreshed = [], shown = [];
const get = (path, p) => new Promise((resolve) => { pending[path + ":" + (p.recording || p.collection)] = resolve; });
const $ = () => ({ innerHTML: "", textContent: "", value: "" });
const draw = () => {}, renderRecs = () => {}, esc = String, fmt = String, fmtT = String, fmtHz = String;
const refresh = async () => { refreshed.push(st.rec.recording_id); shown.push([st.rec.recording_id, st.acq.acquisition]); };
const tick = () => new Promise((r) => setTimeout(r, 0));
%s
%s
(async () => {
  st.coll = { name: "c", acquisitions: true };
  st.recs = [{ recording_id: "A", channel: "x", unit: "g", sample_rate_hz: 1, samples: 10, metadata: {} },
             { recording_id: "B", channel: "x", unit: "g", sample_rate_hz: 1, samples: 10, metadata: {} }];
  const a = selectRecording("A"); await tick();
  const b = selectRecording("B"); await tick();
  pending["/api/acquisition:B"]({ acquisition: "acq-B", channels: [] }); await b;
  pending["/api/acquisition:A"]({ acquisition: "acq-A", channels: [] }); await a;
  const recordings = { rec: st.rec.recording_id, acq: st.acq.acquisition, refreshed: [...refreshed], shown: [...shown] };
  // A collection switch overtaken by another: the first response must not replace the recordings.
  st.colls = [{ name: "c1" }, { name: "c2" }];
  const c1 = selectCollection("c1"); await tick();
  const c2 = selectCollection("c2"); await tick();
  pending["/api/recordings:c2"]({ recordings: [] }); await c2;
  pending["/api/recordings:c1"]({ recordings: [{ recording_id: "Z" }] }); await c1;
  console.log(JSON.stringify({ recordings, collection: st.coll.name, recs: st.recs.length }));
})();
"""


@unittest.skipUnless(shutil.which("node"), "needs node")
class SelectionRace(unittest.TestCase):
    def test_out_of_order_responses_keep_the_latest_selection(self):
        page = (Path(viewer.__file__).parent / "index.html").read_text()
        fns = [re.search(r"async function %s\(.*?\n}\n" % name, page, re.S).group(0)
               for name in ("selectCollection", "selectRecording")]
        out = subprocess.run(["node", "-e", RACE % tuple(fns)], capture_output=True, text=True, check=True).stdout
        got = json.loads(out)
        self.assertEqual(got["recordings"], {"rec": "B", "acq": "acq-B", "refreshed": ["B"], "shown": [["B", "acq-B"]]})
        self.assertEqual((got["collection"], got["recs"]), ("c2", 0))


FAULTS = r"""
%s
const g = { rpm: 1476, balls: 9, bd: 7.94, pd: 39.04, angle: 15, teeth: 23 };
console.log(JSON.stringify({ all: faultFrequencies(g), partial: faultFrequencies({ rpm: 1476 }), none: faultFrequencies({}) }));
"""


@unittest.skipUnless(shutil.which("node"), "needs node")
class FaultFrequencies(unittest.TestCase):
    def test_kinematic_formulas(self):
        page = (Path(viewer.__file__).parent / "index.html").read_text()
        fn = re.search(r"function faultFrequencies\(.*?\n}\n", page, re.S).group(0)
        got = json.loads(subprocess.run(["node", "-e", FAULTS % fn], capture_output=True, text=True, check=True).stdout)
        fr, r = 1476 / 60, 7.94 / 39.04 * np.cos(np.radians(15))
        want = {"1x": fr, "BPFO": 4.5 * fr * (1 - r), "BPFI": 4.5 * fr * (1 + r), "BSF": 39.04 / (2 * 7.94) * fr * (1 - r * r),
                "FTF": fr / 2 * (1 - r), "GMF": 23 * fr}
        self.assertEqual([f["key"] for f in got["all"]], list(want))
        for f in got["all"]:
            self.assertAlmostEqual(f["f"], want[f["key"]], places=9)
        self.assertEqual([f["key"] for f in got["partial"]], ["1x"])
        self.assertEqual(got["none"], [])


CSV = r"""
const unitOf = (s) => s.value_scaling === "psd" ? `${s.unit}²/Hz` : s.unit;
%s
const s = { range: [100, 4196], sample_rate_hz: 1024, segment_samples: 1024, segments_averaged: 7, overlap_fraction: 0.5,
  window_function: "hann", value_scaling: "psd", trend_removal: "mean", bin_width_hz: 1, enbw_hz: 1.5, unit: "g",
  interpretation_revision: null, spectrum: [0.25, 0, 0.1 + 0.2] };
console.log(JSON.stringify(spectrumCsv(s, { recording_id: "r" }, "public.c")));
"""


@unittest.skipUnless(shutil.which("node"), "needs node")
class SpectrumCsv(unittest.TestCase):
    def test_header_and_exact_values(self):
        page = (Path(viewer.__file__).parent / "index.html").read_text()
        fn = re.search(r"function spectrumCsv\(.*?\n}\n", page, re.S).group(0)
        text = json.loads(subprocess.run(["node", "-e", CSV % fn], capture_output=True, text=True, check=True).stdout)
        lines = text.splitlines()
        self.assertEqual(lines[0], "# MorletDB spectrum of public.c / r, samples [100, 4196)")
        self.assertIn("scaling=psd", lines[2])
        self.assertIn("unit=g²/Hz", lines[3])
        self.assertEqual(lines[4:], ["frequency_hz,value", "0,0.25", "1,0", "2,0.30000000000000004"])
        self.assertEqual(float(lines[-1].split(",")[1]), 0.1 + 0.2)       # shortest round-trip form, exact


@unittest.skipUnless(os.environ.get("MORLET_VIEWER_TEST_DSN"), "needs MORLET_VIEWER_TEST_DSN with demo data")
class Spectral(unittest.TestCase):
    """The spectral endpoints on the bearing demo (SQL 0.3.19 or later)."""

    def setUp(self):
        import demo
        self.db, self.demo = viewer.Database(os.environ["MORLET_VIEWER_TEST_DSN"]), demo
        if not viewer.api(self.db, "/api/collections", {})["spectral"]:
            self.skipTest("the database has pg_morlet before SQL 0.3.19")
        self.q = {"collection": ["public.demo_bearing"], "start": ["0"], "end": ["768000"]}

    def test_the_defect_shows_at_the_outer_race_frequency(self):
        spectra = {}
        for rid in ("pump-7-de-2026-10-01", "pump-7-de-2026-10-15"):
            s = viewer.api(self.db, "/api/spectrum", {**self.q, "recording": [rid], "lines": ["12800"]})["spectrum"]
            self.assertEqual((s["segment_samples"], s["unit"], s["window_function"]), (32768, "g", "hann"))
            spectra[rid] = np.array(s["spectrum"])
            width = s["bin_width_hz"]
        f = self.demo.bpfo()
        band = lambda h: slice(int((h * f - 3) / width), int((h * f + 3) / width) + 1)   # noqa: E731
        for h in (2, 3, 4):            # harmonics of the outer-race frequency: present only with the defect
            healthy, defect = spectra["pump-7-de-2026-10-01"][band(h)].max(), spectra["pump-7-de-2026-10-15"][band(h)].max()
            self.assertGreater(defect, 5 * healthy, h)

    def test_the_envelope_spectrum_shows_the_outer_race_frequency(self):
        tops = {}
        for rid in ("pump-7-de-2026-10-01", "pump-7-de-2026-10-15"):
            s = viewer.api(self.db, "/api/spectrum", {**self.q, "recording": [rid], "lines": ["6400"],
                                                      "envelope": ["2000-5000"]})["spectrum"]
            self.assertEqual((s["band_from_hz"], s["band_to_hz"], s["trend_removal"]), (2000, 5000, "mean"))
            v, w = np.array(s["spectrum"]), s["bin_width_hz"]
            lo, hi = int(10 / w), int(500 / w)
            k = lo + int(np.argmax(v[lo:hi]))
            tops[rid] = (k * w, v[k], v[int(round(self.demo.bpfo() / w))])
        f, peak, _ = tops["pump-7-de-2026-10-15"]
        self.assertAlmostEqual(f, self.demo.bpfo(), delta=2 * w)       # the highest envelope peak below 500 Hz
        self.assertGreater(peak, 5 * tops["pump-7-de-2026-10-01"][2])   # and absent from the healthy bearing
        with self.assertRaisesRegex(ValueError, "one envelope band"):
            viewer.api(self.db, "/api/spectrum", {**self.q, "recording": ["pump-7-de-2026-10-15"],
                                                  "envelope": ["10-20,30-40"]})

    def test_spectrum_matches_an_independent_welch_in_numpy(self):
        """The textbook definition, computed here from the same samples: periodic Hann window, mean removed, half
        overlap, power averaged, one-sided scaling."""
        rid, n, seg = "pump-7-de-2026-10-15", 65536, 4096
        with self.db.connect() as conn:
            x = np.concatenate([np.asarray(conn.execute("SELECT samples FROM morlet_read_interval(%s, %s, %s, %s)",
                                                        ("public.demo_bearing", rid, s0, s0 + 32768)).fetchone()["samples"])
                                for s0 in range(0, n, 32768)])
        w = 0.5 - 0.5 * np.cos(2 * np.pi * np.arange(seg) / seg)
        starts = range(0, n - seg + 1, seg // 2)
        power = np.mean([np.abs(np.fft.rfft((x[a:a + seg] - x[a:a + seg].mean()) * w)) ** 2 for a in starts], axis=0)
        edge = np.ones(len(power)); edge[[0, -1]] = 0.5           # DC and Nyquist are not doubled
        want = {"amplitude": 2 * edge * np.sqrt(power) / w.sum(),
                "psd": 2 * edge * power / (25600.0 * (w ** 2).sum())}
        want["rms"] = np.where(edge < 1, want["amplitude"], want["amplitude"] / np.sqrt(2))
        for scaling, ref in want.items():
            got = viewer.api(self.db, "/api/spectrum", {**self.q, "recording": [rid], "end": [str(n)],
                                                        "segment": [str(seg)], "scaling": [scaling]})["spectrum"]
            self.assertEqual(got["segments_averaged"], len(starts))
            np.testing.assert_allclose(got["spectrum"], ref, rtol=1e-9, atol=1e-15 * ref.max(), err_msg=scaling)

    def test_indicators_and_spectrogram(self):
        ind = {rid: viewer.api(self.db, "/api/indicators", {**self.q, "recording": [rid], "bands": ["10-1000,2000-5000"]})
               for rid in ("pump-7-de-2026-10-01", "pump-7-de-2026-10-15")}
        h, d = (ind[r]["indicators"] for r in ("pump-7-de-2026-10-01", "pump-7-de-2026-10-15"))
        self.assertGreater(d["kurtosis"], h["kurtosis"] + 2)
        self.assertGreater(d["crest_factor"], h["crest_factor"] * 2)
        self.assertGreater(d["band_rms"][1], 3 * h["band_rms"][1])
        g = viewer.api(self.db, "/api/spectrogram", {**self.q, "recording": ["pump-7-de-2026-10-15"], "lines": ["800"],
                                                     "columns": ["300"], "bins": ["200"]})
        self.assertLessEqual(len(g["columns"]), 300)
        self.assertTrue(all(len(c["spectrum"]) <= 200 for c in g["columns"]))
        self.assertEqual(g["columns"][-1]["end_sample"] <= 768000, True)
        with self.assertRaisesRegex(ValueError, "empty interval"):   # starts after the recording's end
            viewer.api(self.db, "/api/spectrum", {**self.q, "recording": ["pump-7-de-2026-10-15"], "start": ["800000"],
                                                  "end": ["900000"]})


class AccessToken(unittest.TestCase):
    """A viewer listening beyond loopback needs the access token: a Host header alone does not open it."""

    def setUp(self):
        import threading
        from http.server import ThreadingHTTPServer
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), viewer.Handler)
        viewer.Handler.port, viewer.Handler.access = self.server.server_address[1], "secret-access"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.base = f"http://127.0.0.1:{viewer.Handler.port}"
        self.addCleanup(lambda: (self.server.shutdown(), setattr(viewer.Handler, "access", None)))

    def get(self, path, headers=None):
        import http.client
        c = http.client.HTTPConnection("127.0.0.1", viewer.Handler.port, timeout=10)
        c.request("GET", path, headers=headers or {})
        r = c.getresponse()
        return r.status, dict(r.getheaders()), r.read()

    def test_requests_without_the_token_are_refused(self):
        for path in ("/", "/api/collections", "/?access=wrong"):
            self.assertEqual(self.get(path)[0], 401, path)
        status, headers, _ = self.get("/?access=secret-access&collection=public.c")
        self.assertEqual((status, headers["Location"]), (302, "/?collection=public.c"))
        self.assertIn("HttpOnly", headers["Set-Cookie"])
        self.assertIn("SameSite=Strict", headers["Set-Cookie"])
        self.assertEqual(self.get("/", {"Cookie": "morlet_access=secret-access"})[0], 200)
        self.assertEqual(self.get("/", {"Cookie": "morlet_access=other"})[0], 401)
        self.assertEqual(self.get("/", {"Cookie": "morlet_access=secret-access", "Host": "x.example"})[0], 421)


@unittest.skipUnless(os.environ.get("MORLET_VIEWER_TEST_DSN"), "needs MORLET_VIEWER_TEST_DSN with demo data")
class Api(unittest.TestCase):
    def test_demo_round_trip(self):
        db = viewer.Database(os.environ["MORLET_VIEWER_TEST_DSN"])
        c = "public.demo_spindle"
        self.assertIn(c, [x["name"] for x in viewer.api(db, "/api/collections", {})["collections"]])
        ov = viewer.api(db, "/api/overview", {"collection": [c], "recording": ["part-006-vib"], "start": ["0"], "end": ["90000"],
                                              "buckets": ["500"]})
        self.assertEqual(len(ov["min"]), 500)
        ctx = viewer.api(db, "/api/context", {"collection": [c], "recording": ["part-006-vib"], "start": ["0"], "end": ["90000"]})
        n30 = next(s for s in ctx["segments"] if s["context"]["block"] == "N30")
        cmp = viewer.api(db, "/api/compare", {"collection": [c], "segment": [str(n30["segment_id"])]})
        self.assertEqual(cmp["summary"]["top_value"], "std")
        self.assertGreater(cmp["summary"]["score"], 0.5)
        # Both channels of the acquisition; with the level, the current channel shows the air cut too.
        both = viewer.api(db, "/api/compare", {"collection": [c], "segment": [str(n30["segment_id"])],
                                               "levels": ["1"], "before_only": ["1"]})
        roles = {ch["role"]: ch for ch in both["channels"]}
        self.assertEqual(set(roles), {"vib", "current"})
        self.assertGreater(roles["current"]["score"], 0.3)
        acq = viewer.api(db, "/api/acquisition", {"collection": [c], "recording": ["part-006-vib"]})
        self.assertEqual(acq["acquisition"]["acquisition_id"], "part-006")
        self.assertEqual(len(acq["channels"]), 2)
        sim = viewer.api(db, "/api/similar", {"collection": [c], "recording": ["part-007-vib"], "start": ["30000"], "end": ["36000"]})
        self.assertEqual(sim["window"][1] - sim["window"][0], 4096)
        with self.assertRaises(LookupError):
            viewer.api(db, "/api/recordings", {"collection": ["public.demo_spindle; DROP TABLE x"]})

    def test_sessions_are_read_only(self):
        import psycopg
        db = viewer.Database(os.environ["MORLET_VIEWER_TEST_DSN"])
        for first in (None, "SELECT 1"):  # also when the write is not the first statement
            with db.connect() as conn, self.assertRaises(psycopg.errors.ReadOnlySqlTransaction):
                if first:
                    conn.execute(first)
                conn.execute("CREATE TABLE viewer_should_not_write (x int)")
        with db.connect() as conn:
            self.assertEqual(conn.execute("SHOW statement_timeout").fetchone()["statement_timeout"], "20s")


@unittest.skipUnless(os.environ.get("MORLET_VIEWER_TEST_DSN"), "needs MORLET_VIEWER_TEST_DSN with demo data")
class LabelWrites(unittest.TestCase):
    """The write path through a real server: token, JSON, Origin and Host checks."""

    @classmethod
    def setUpClass(cls):
        import threading
        from http.server import ThreadingHTTPServer
        cls.server = ThreadingHTTPServer(("127.0.0.1", 0), viewer.Handler)
        viewer.Handler.db = viewer.Database(os.environ["MORLET_VIEWER_TEST_DSN"])
        viewer.Handler.port = cls.server.server_address[1]
        viewer.Handler.token = "test-token"
        threading.Thread(target=cls.server.serve_forever, daemon=True).start()
        cls.base = f"http://127.0.0.1:{viewer.Handler.port}"

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()
        viewer.Handler.token = None

    def post(self, path, body, headers):
        import json
        import urllib.error
        import urllib.request
        req = urllib.request.Request(self.base + path, data=json.dumps(body).encode(), method="POST", headers=headers)
        try:
            with urllib.request.urlopen(req) as r:
                return r.status, json.loads(r.read())
        except urllib.error.HTTPError as e:
            return e.code, e.read()

    def test_guards_and_round_trip(self):
        ok = {"Content-Type": "application/json", "X-Morlet-Token": "test-token"}
        body = {"collection": "public.demo_spindle", "recording": "part-003-vib", "start": 100, "end": 200,
                "label": "unit_test", "note": "x"}
        self.assertEqual(self.post("/api/label", body, {"Content-Type": "application/json"})[0], 403)
        self.assertEqual(self.post("/api/label", body, {**ok, "X-Morlet-Token": "wrong"})[0], 403)
        self.assertEqual(self.post("/api/label", body, {**ok, "Origin": "https://example.org"})[0], 403)
        self.assertEqual(self.post("/api/label", body, {**ok, "Content-Type": "text/plain"})[0], 403)
        self.assertEqual(self.post("/api/label", body, {**ok, "Host": "attacker.example"})[0], 403)
        self.assertEqual(self.post("/api/label", {**body, "label": ""}, ok)[0], 400)
        code, out = self.post("/api/label", body, {**ok, "Origin": self.base})
        self.assertEqual(code, 200)
        code, out = self.post("/api/retract_label", {"collection": "public.demo_spindle", "label_id": out["label_id"]}, ok)
        self.assertEqual(code, 200)

    def test_page_carries_the_token_and_reads_check_host(self):
        import urllib.error
        import urllib.request
        with urllib.request.urlopen(self.base + "/") as r:
            self.assertIn('content="test-token"', r.read().decode())
        req = urllib.request.Request(self.base + "/api/collections", headers={"Host": "rebind.example:80"})
        with self.assertRaises(urllib.error.HTTPError) as e:
            urllib.request.urlopen(req)
        self.assertEqual(e.exception.code, 421)


if __name__ == "__main__":
    unittest.main()
