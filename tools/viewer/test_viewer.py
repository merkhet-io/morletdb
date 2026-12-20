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

    def test_stored_ranges_and_gaps(self):
        # chunks [0,100) [100,200) [300,400) [350,500): merged where they touch or overlap, clipped to the request
        avail = viewer.merge_ranges([(300, 400), (0, 100), (100, 200), (350, 500)], 50, 450)
        self.assertEqual(avail, [[50, 200], [300, 450]])
        self.assertEqual(viewer.gaps(avail, 50, 450), [[200, 300]])
        self.assertEqual(viewer.gaps([], 0, 10), [[0, 10]])                     # nothing stored: all unavailable
        self.assertEqual(viewer.gaps([[0, 10]], 0, 10), [])
        self.assertEqual(viewer.merge_ranges([(0, 5)], 10, 20), [])

    def test_buckets_never_fill_unavailable_samples(self):
        x = np.array([-0.0, 2.0, -3.0, 4.0])
        offsets, lo, hi = viewer.buckets_with_gaps(100, 112, [(100, x[:2]), (108, x[2:])], 6)
        self.assertEqual(offsets, [0, 2, 4, 6, 8, 10])
        self.assertEqual(lo, [-0.0, None, None, None, -3.0, None])             # [102,108) and [110,112) are gaps
        self.assertEqual(hi, [2.0, None, None, None, 4.0, None])
        self.assertTrue(np.signbit(lo[0]))                                      # signed zero is kept
        # one stored sample in a bucket is enough for its min and max
        self.assertEqual(viewer.buckets_with_gaps(0, 4, [(3, np.array([7.0]))], 2)[1:], ([None, 7.0], [None, 7.0]))

    def test_investigation_window_and_options_are_validated(self):
        arg = lambda q: (lambda n, cast=str, d=None: cast(q.get(n, [d])[0]))       # noqa: E731
        q = {"start": ["1000"], "end": ["6000"], "segment": ["17"], "min_history": ["20"]}
        self.assertEqual(viewer.investigation_args(q, arg(q), 100_000), ((1452, 5548), 17, 20))
        q = {"start": ["0"], "end": ["600"]}
        self.assertEqual(viewer.investigation_args(q, arg(q), 100_000), ((44, 556), None, 5))
        # a selection outside the recording is refused, never clamped to another window (#733 review)
        for bad in ({"start": ["0"], "end": ["400"]}, {"start": ["0"], "end": ["4096"], "min_history": ["0"]},
                    {"start": ["-100"], "end": ["600"]}, {"start": ["99500"], "end": ["100600"]},
                    {"start": ["6000"], "end": ["1000"]}):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                viewer.investigation_args(bad, arg(bad), 100_000)

    def test_missing_sdk_is_reported_with_a_code(self):
        import builtins
        real, here = builtins.__import__, viewer.HERE

        def no_sdk(name, *a, **k):
            if name == "morletdb":
                raise ImportError(name)
            return real(name, *a, **k)
        saved = sys.modules.pop("morletdb", None)
        try:
            builtins.__import__, viewer.HERE = no_sdk, Path("/nonexistent/tools/viewer")
            with self.assertRaises(viewer.ApiError) as e:
                viewer.load_sdk()
            self.assertEqual(e.exception.code, "sdk_unavailable")
        finally:
            builtins.__import__, viewer.HERE = real, here
            if saved is not None:
                sys.modules["morletdb"] = saved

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
  pending["api/acquisition:B"]({ acquisition: "acq-B", channels: [] }); await b;
  pending["api/acquisition:A"]({ acquisition: "acq-A", channels: [] }); await a;
  const recordings = { rec: st.rec.recording_id, acq: st.acq.acquisition, refreshed: [...refreshed], shown: [...shown] };
  // A collection switch overtaken by another: the first response must not replace the recordings.
  st.colls = [{ name: "c1" }, { name: "c2" }];
  const c1 = selectCollection("c1"); await tick();
  const c2 = selectCollection("c2"); await tick();
  pending["api/recordings:c2"]({ recordings: [] }); await c2;
  pending["api/recordings:c1"]({ recordings: [{ recording_id: "Z" }] }); await c1;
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


PAIR_FNS = ("paneTime", "paneRange", "lagShift", "lagText", "canon", "contextRows", "timingText", "scopeLines")
PAIR_JS = r"""
const MIN_CAL = 20;
%s
const q = { start: 30000, end: 34096, rate: 5000, samples: 90000 };        // query: 5 kHz
const p = { start: 3000, end: 3410, rate: 500, samples: 9000 };            // precedent: 500 Hz, the same 0.82 s
const lag = { lag_samples: 30, lag_steps: 3, step_samples: 10 }, neg = { lag_samples: -20, lag_steps: -2, step_samples: 10 };
const spec = (o) => ({ recording: { channel: "vib", sample_rate_hz: 5000, unit: "g", metadata: {} }, context: null, acquisition: null, ...o });
const rec = (r) => ({ channel: "vib", sample_rate_hz: 5000, unit: "g", metadata: {}, ...r });
const inv = (o) => ({ coverage_status: "available", provenance: { compatible_recordings: 3 },
  coverage_summary: { samples_by_state: { searchable: 1000, gone: 24 } }, evidence_states: [], ...o });
console.log(JSON.stringify({
  // coordinates: each side's interval starts at 0 s, in its own rate; a shift moves the drawing, not the samples
  tq: [paneTime(q, 30000, 0), paneTime(q, 34096, 0), paneTime(q, 25000, 0)],
  tp: [paneTime(p, 3000, 0), paneTime(p, 3410, 0)],
  rq: paneRange(q, -0.1, 1, 0), rp: paneRange(p, -0.1, 1, 0), rpShift: paneRange(p, 0, 1, 50),
  clipped: paneRange(q, -10, 0.1, 0), outside: paneRange(p, 100, 101, 0),
  aligned: [lagShift(lag, true), lagShift(lag, false), lagShift(null, true), lagShift(neg, true)],
  // a query feature at offset 130 is at precedent offset 130 - lag = 100; aligned, both are drawn at the same time
  same: [paneTime({ ...q, start: 0 }, 130, 0), paneTime({ ...q, start: 0 }, 100, lagShift(lag, true))],
  lagPos: lagText(lag, 5000), lagNeg: lagText(neg, 5000), lagZero: lagText({ lag_samples: 0, lag_steps: 0, step_samples: 10 }, 5000), lagNone: lagText(null, 5000),
  rows: contextRows(spec({ recording: rec({ metadata: { calibration: { gain: 2 }, machine: "M7", part: 6 } }), context: { context: { block: "N30", tool: 7 } },
                          acquisition: { clock_source: "daq" } }),
                    spec({ recording: rec({ sample_rate_hz: 500, unit: "A", metadata: { calibration: { gain: 2 }, machine: "M7" } }), context: null })),
  calib: contextRows(spec({ recording: rec({ metadata: { calibration: { gain: 2, offset: 0 } } }) }),
                     spec({ recording: rec({ metadata: { calibration: { offset: 0, gain: 2.5 } } }) })).find((r) => r.field === "calibration").status,
  calibSame: contextRows(spec({ recording: rec({ metadata: { calibration: { gain: 2, offset: 0 } } }) }),
                         spec({ recording: rec({ metadata: { calibration: { offset: 0, gain: 2 } } }) })).find((r) => r.field === "calibration").status,
  tUnknown: timingText({ status: "unknown", reason: "the recording has no time axis (no start time and no time anchors)" }),
  tNone: timingText(null),
  tKnown: timingText({ status: "available", first: { utc_ns: "1790000000123456789", uncertainty_ns: "1500000", basis: "anchors", assumes_linear_clock: true, extrapolated: true },
                      last: { utc_ns: "1790000000200000000", uncertainty_ns: null, basis: "start+rate", assumes_linear_clock: false, extrapolated: false } }),
  sUnknown: scopeLines(inv({ coverage_status: "unknown", evidence_states: ["coverage_unknown"] }), null),
  sThin: scopeLines(inv({ evidence_states: ["insufficient_history", "no_matches_returned"] }), null),
  sOk: scopeLines(inv({}), null),
  sHist: scopeLines(null, { hist_n: 7, status: "ok" }), sHistNone: scopeLines(null, { hist_n: null, status: "insufficient_history" }),
  sNothing: scopeLines(null, null),
}));
"""


@unittest.skipUnless(shutil.which("node"), "needs node")
class SideBySide(unittest.TestCase):
    """The side-by-side view's coordinate, lag, context, timing and coverage rules, run from the page in Node."""

    @classmethod
    def setUpClass(cls):
        page = (Path(viewer.__file__).parent / "index.html").read_text()
        fns = "\n".join(re.search(r"function %s\(.*?\n}\n" % n, page, re.S).group(0) for n in PAIR_FNS)
        cls.got = json.loads(subprocess.run(["node", "-e", PAIR_JS % fns], capture_output=True, text=True,
                                            check=True).stdout)

    def test_coordinates_are_each_sides_own_samples_on_a_time_axis(self):
        g = self.got
        self.assertEqual(g["tq"], [0, 4096 / 5000, -1])
        self.assertEqual(g["tp"], [0, 410 / 500])                               # unequal rates: same seconds
        self.assertEqual(g["rq"], [29500, 35000])                               # [-0.1 s, 1 s) at 5 kHz
        self.assertEqual(g["rp"], [2950, 3500])                                 # the same time at 500 Hz
        self.assertEqual(g["rpShift"], [2950, 3450])                            # drawn 50 samples later
        self.assertEqual(g["clipped"], [0, 30500])                              # never before sample 0
        self.assertIsNone(g["outside"])                                         # beyond the recording: nothing

    def test_lag_is_a_display_offset_with_its_sign_stated(self):
        g = self.got
        self.assertEqual(g["aligned"], [30, 0, 0, -20])
        self.assertEqual(g["same"][0], g["same"][1])
        self.assertIn("Scorer lag +30 samples", g["lagPos"])
        self.assertIn("+3 envelope steps of 10 samples", g["lagPos"])
        self.assertIn("a positive lag pairs query sample t + lag with precedent sample t", g["lagPos"])
        self.assertIn("30 samples earlier in the precedent", g["lagPos"])
        self.assertIn("drawn 30 samples (6.000 ms) later (right)", g["lagPos"])
        self.assertIn("samples and coordinates are unchanged", g["lagPos"])
        self.assertIn("Scorer lag −20 samples", g["lagNeg"])
        self.assertIn("20 samples later in the precedent", g["lagNeg"])
        self.assertIn("earlier (left)", g["lagNeg"])
        self.assertIn("alignment changes nothing", g["lagZero"])
        self.assertEqual(g["lagNone"], "No scorer lag for this pair.")

    def test_context_fields_are_matched_different_or_unknown(self):
        rows = {r["field"]: r["status"] for r in self.got["rows"]}
        self.assertEqual(rows["channel"], "matched")
        self.assertEqual(rows["sample rate (Hz)"], "different")
        self.assertEqual(rows["unit"], "different")
        self.assertEqual(rows["calibration"], "matched")
        self.assertEqual(rows["metadata.machine"], "matched")
        self.assertEqual(rows["metadata.part"], "unknown")                      # recorded on one side only
        self.assertEqual(rows["context.block"], "unknown")                      # the precedent has no segment
        self.assertEqual(rows["context segment"], "unknown")
        self.assertEqual(rows["clock source"], "unknown")
        self.assertEqual((self.got["calib"], self.got["calibSame"]), ("different", "matched"))   # key order ignored

    def test_timing_uncertainty_and_unknown_time(self):
        g = self.got
        self.assertEqual(g["tUnknown"], "UTC unknown: the recording has no time axis (no start time and no time anchors).")
        self.assertEqual(g["tNone"], "UTC unknown.")
        self.assertIn("2026-09-21T14:13:20.123456789Z ± 1.500 ms (assumes a linear clock; not a bound); anchors; "
                      "extrapolated beyond its anchors", g["tKnown"])
        self.assertIn("Last sample 2026-09-21T14:13:20.200000000Z uncertainty unknown; start+rate.", g["tKnown"])

    def test_unknown_coverage_and_insufficient_history_are_stated(self):
        g = self.got
        self.assertTrue(g["sUnknown"][0].startswith("Coverage unknown"))
        self.assertIn("Insufficient history: too few comparable segments for one or more context values.", g["sThin"])
        self.assertIn("No match was returned; that is not proof of absence.", g["sThin"])
        self.assertEqual(g["sOk"], ["Coverage of 3 compatible recordings (before source exclusion), samples by state: "
                                    "searchable 1,000, gone 24."])
        self.assertIn("Insufficient history to calibrate: 7 history segments (at least 20 needed for a status).", g["sHist"])
        self.assertIn("Insufficient history to calibrate: 0 history segments (at least 20 needed for a status).",
                      g["sHistNone"])
        self.assertTrue(g["sHist"][0].startswith("Coverage was not computed"))
        self.assertEqual(g["sNothing"], ["Coverage unknown: no investigation was run for this pair."])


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


def query(**kw):
    return {k: [str(v)] for k, v in kw.items()}


@unittest.skipUnless(os.environ.get("MORLET_VIEWER_TEST_DSN"), "needs MORLET_VIEWER_TEST_DSN with demo data")
class Investigation(unittest.TestCase):
    """The side-by-side view's endpoints present the SDK's investigation, explanation and evidence contracts (#574)."""
    C, REC = "public.demo_spindle", "part-007-vib"

    def setUp(self):
        self.dsn = os.environ["MORLET_VIEWER_TEST_DSN"]
        self.db, self.sdk = viewer.Database(self.dsn), viewer.load_sdk()

    def test_the_viewer_returns_the_sdks_result(self):
        import psycopg
        r = viewer.api(self.db, "/api/investigate", query(collection=self.C, recording=self.REC, start=30000, end=36000))
        (a, b), inv = r["window"], r["investigation"]
        self.assertEqual(b - a, 4096)
        with psycopg.connect(self.dsn) as conn:
            client = self.sdk.Client(conn)
            direct = client.investigate(self.C, self.REC, a, b, top_k=10, coverage_ranges=False).to_dict()
            self.assertTrue(direct["search"]["matches"])
            for key in ("search", "query_stats", "evidence_states", "notes", "coverage_status", "coverage_summary", "context"):
                self.assertEqual(json.loads(json.dumps(inv[key])), json.loads(json.dumps(direct[key])), key)
            m = inv["search"]["matches"][0]["ref"]
            e = viewer.api(self.db, "/api/explain", query(collection=self.C, recording=self.REC, start=a, end=b,
                                                           match=m["recording_id"], match_start=m["start_sample"]))
            want = client.explain_match(self.sdk.IntervalRef(self.C, self.REC, a, b),
                                        self.sdk.IntervalRef(self.C, m["recording_id"], m["start_sample"], m["end_sample"]),
                                        max_lag_fraction=inv["search"]["max_lag_fraction"], contribution_bins=32).to_dict()
        e = e["explanation"]
        for key in ("lag_samples", "lag_steps", "step_samples", "distance", "best_correlation", "match_raw_status"):
            self.assertEqual(e[key], want[key], key)
        self.assertNotIn("query_envelope", e)
        self.assertEqual(inv["search"]["max_lag_fraction"], viewer.SEARCH_MAX_LAG_FRACTION)
        with self.assertRaises(viewer.ApiError) as err:          # not a stored window size: refused, never empty
            viewer.api(self.db, "/api/explain", query(collection=self.C, recording=self.REC, start=a, end=a + 1000,
                                                      match=m["recording_id"], match_start=m["start_sample"]))
        self.assertEqual(err.exception.code, "invalid_input")

    def test_insufficient_history_is_reported(self):
        ctx = viewer.api(self.db, "/api/context", query(collection=self.C, recording=self.REC, start=0, end=90000))
        seg = next(s for s in ctx["segments"] if s["start_sample"] <= 30952 and 35048 <= s["end_sample"])
        p = dict(collection=self.C, recording=self.REC, start=30000, end=36000, segment=seg["segment_id"])
        inv = viewer.api(self.db, "/api/investigate", query(**p, min_history=20))["investigation"]
        self.assertIn("insufficient_history", inv["evidence_states"])           # 7 other parts, 20 needed
        self.assertTrue(inv["context"]["comparisons"])
        other = next(s for s in ctx["segments"] if s["end_sample"] <= 30000)
        with self.assertRaises(viewer.ApiError) as err:
            viewer.api(self.db, "/api/investigate", query(**{**p, "segment": other["segment_id"]}))
        self.assertEqual(err.exception.code, "invalid_input")

    def test_side_reports_unknown_utc_and_the_channel_clock(self):
        s = viewer.api(self.db, "/api/side", query(collection=self.C, recording="part-006-cur", start=1000, end=2000))
        self.assertEqual((s["recording"]["sample_rate_hz"], s["recording"]["unit"]), (500.0, "A"))
        self.assertEqual(s["timing"]["status"], "unknown")                      # the demo has no time axis
        self.assertIn("no time axis", s["timing"]["reason"])
        self.assertEqual((s["acquisition"]["clock_source"], s["acquisition"]["offset_uncertainty_ns"]), ("wallclock", 1000000))
        self.assertLessEqual(s["context"]["start_sample"], 1000)
        self.assertGreaterEqual(s["context"]["end_sample"], 2000)
        with self.assertRaises(ValueError):
            viewer.api(self.db, "/api/side", query(collection=self.C, recording="part-006-cur", start=8000, end=9001))

    def test_evidence_export_verifies_offline(self):
        import tempfile
        ev = viewer.api(self.db, "/api/evidence", query(collection=self.C, recording=self.REC, start=30000, end=36000))
        manifest = json.loads(ev["manifest"])
        self.assertEqual((manifest["bundle"], manifest["manifest_sha256"]), ("reference-only", ev["manifest_sha256"]))
        with tempfile.TemporaryDirectory() as d:
            Path(d, "manifest.json").write_text(ev["manifest"], encoding="utf-8")
            Path(d, "report.html").write_text(ev["report"], encoding="utf-8")
            check = self.sdk.verify_evidence(d, expected_manifest_sha256=ev["manifest_sha256"])
            self.assertTrue(check.ok, check.problems)
            Path(d, "report.html").write_text(ev["report"].replace("Evidence report", "Report"), encoding="utf-8")
            self.assertFalse(self.sdk.verify_evidence(d).ok)


@unittest.skipUnless(os.environ.get("MORLET_VIEWER_TEST_DSN"), "needs MORLET_VIEWER_TEST_DSN with demo data")
class UnavailableSamples(unittest.TestCase):
    """A recording whose middle chunk was compacted away (level 4): the pane shows the gap and never fills it."""

    def setUp(self):
        import uuid
        from datetime import datetime, timezone
        import psycopg
        self.dsn = os.environ["MORLET_VIEWER_TEST_DSN"]
        sdk = viewer.load_sdk()
        self.schema = "viewer_" + uuid.uuid4().hex[:10]
        self.conn = psycopg.connect(self.dsn)
        self.addCleanup(self.conn.close)
        self.conn.execute(f"CREATE SCHEMA {self.schema}")
        self.conn.commit()
        self.addCleanup(lambda: (self.conn.rollback(), self.conn.execute(f"DROP SCHEMA {self.schema} CASCADE"),
                                 self.conn.commit()))
        self.coll = self.schema + ".signals"
        client = sdk.Client(self.conn)
        client.create_collection(self.coll)
        self.x = np.sin(np.arange(12288) / 7.0).round(4)
        self.x[[5, 10000]] = -0.0
        client.ingest(self.coll, "r", self.x, sample_rate_hz=1000, channel="vib", unit="g",
                      start_time=datetime(2026, 10, 1, tzinfo=timezone.utc), search_window=512)
        self.conn.commit()
        self.conn.execute("SELECT morlet_enable_memory(%s::regclass)", (self.coll,))
        eid = self.conn.execute("SELECT morlet_add_episodes(%s::regclass,%s::jsonb)", (self.coll, json.dumps(
            [{"recording_id": "r", "start_sample": 4096, "end_sample": 8192}]))).fetchone()[0]
        self.conn.execute("SELECT * FROM morlet_set_level(%s::regclass,morlet_start_memory_run(%s::regclass,'test','1'),"
                          "%s::jsonb)", (self.coll, self.coll, json.dumps([{"episode_id": eid, "level": 4}])))
        self.conn.commit()
        self.db = viewer.Database(self.dsn)

    def trace(self, start, end, buckets):
        return viewer.api(self.db, "/api/trace", query(collection=self.coll, recording="r", start=start, end=end,
                                                       buckets=buckets))

    def test_compacted_samples_are_gaps_and_the_rest_is_bit_exact(self):
        import psycopg
        with self.assertRaises(psycopg.Error):                                  # the database refuses to read them
            self.conn.execute("SELECT * FROM morlet_read_interval(%s,'r',5000,5100)", (self.coll,)).fetchone()
        self.conn.rollback()
        t = self.trace(0, 12288, 96)
        self.assertEqual((t["available"], t["unavailable"]), ([[0, 4096], [8192, 12288]], [[4096, 8192]]))
        for o, lo, hi in zip(t["offsets"], t["min"], t["max"]):
            inside = 4096 <= o and o + 128 <= 8192
            self.assertEqual(lo is None and hi is None, inside, o)
            if not inside and o + 128 <= 4096:
                self.assertEqual((lo, hi), (self.x[o:o + 128].min(), self.x[o:o + 128].max()))
        raw = self.trace(4000, 4200, 1000)["raw"]                               # raw samples across the boundary
        self.assertEqual(np.array(raw[:96], float).tobytes(), self.x[4000:4096].tobytes())
        self.assertEqual(raw[96:], [None] * 104)
        raw = self.trace(0, 200, 1000)["raw"]
        self.assertEqual(np.array(raw, float).tobytes(), self.x[:200].tobytes())   # signed zero included
        self.assertTrue(np.signbit(raw[5]))
        self.assertEqual(self.trace(5000, 5100, 1000)["raw"], [None] * 100)      # nothing stored: nothing drawn
        clipped = self.trace(12000, 13000, 1000)                                # beyond the end: clipped, not padded
        self.assertEqual((clipped["end"], len(clipped["raw"])), (12288, 288))

    def test_side_reports_the_time_axis(self):
        s = viewer.api(self.db, "/api/side", query(collection=self.coll, recording="r", start=100, end=200))
        t = s["timing"]
        self.assertEqual(t["status"], "available")
        self.assertEqual((t["first"]["basis"], t["first"]["uncertainty_ns"], t["first"]["extrapolated"]),
                         ("start+rate", None, False))
        self.assertEqual(int(t["first"]["utc_ns"].split(".")[0]), 1790812800_000000000 + 100 * 1_000_000)
        self.assertEqual(int(t["last"]["utc_ns"].split(".")[0]), 1790812800_000000000 + 199 * 1_000_000)
        self.assertIsNone(s["context"])                                         # no context: unknown, not empty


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
