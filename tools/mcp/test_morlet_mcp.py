"""morlet_mcp.py without a database: tool registration, read-only annotations, helpers, error reporting."""
import asyncio
import json
from datetime import datetime, timezone
import os
import subprocess
import sys
import unittest
from unittest import mock

import numpy as np

import morlet_mcp as m


class IntervalNumbers(unittest.TestCase):
    def test_adjacent_values_and_constant(self):
        for a in (1., -1., 1e-200):
            b = np.nextafter(a, np.inf)
            s = m.stats(np.array([a, b]), 16)
            self.assertEqual(s["std"], (b-a)/2)
            self.assertEqual(s["kurtosis"], 1.)
        s = m.stats(np.full(100, 0.1), 16)
        self.assertEqual((s["mean"], s["rms"], s["std"], s["crest_factor"]), (0.1, 0.1, 0., 1.))
        self.assertIsNone(s["kurtosis"])

    def test_scale_does_not_change_shape_or_produce_nan(self):
        wave = np.tile([-1., 1.], 8)
        expected = m.stats(wave, 16)
        for amp in (1e-100, 1e-200, np.nextafter(0., 1.)):
            with self.subTest(amp=amp):
                s = m.stats(amp*wave, 16)
                json.dumps(s, allow_nan=False)
                self.assertEqual((s["rms"], s["std"], s["crest_factor"]), (amp, amp, 1.))
                self.assertAlmostEqual(s["kurtosis"], 1.)
                self.assertEqual(s["dominant_frequency_hz"], 8.)
                for k, v in expected["band_energy_fraction"].items():
                    self.assertAlmostEqual(s["band_energy_fraction"][k], v)
        tiny = m.stats(np.array([0., np.nextafter(0., 1.)]), 16)
        self.assertAlmostEqual(tiny["crest_factor"], np.sqrt(2))
        self.assertEqual(tiny["kurtosis"], 1.)

    def test_subnormal_band_fraction_has_representable_power(self):
        # Fix the bins so the smallest positive fraction survives independently
        # of FFT rounding. Squaring 2^-537 gives one binary64 subnormal unit.
        bins = np.zeros(9, dtype=complex)
        bins[1], bins[2] = 2.0**-537, 1.
        with mock.patch.object(np.fft, "rfft", return_value=bins):
            x = np.tile([-2.0**28, 2.0**28], 8)
            s = m.stats(x, 16, [(0, 2), (2, 8)])
        self.assertEqual(s["band_energy_fraction"]["0-2 Hz"], 2.0**-1074)
        # Variance is 2^56, so this band's physical power is normal.
        self.assertEqual(s["band_power"]["0-2 Hz"], 2.0**-1018)

    def test_zero_hann_energy_keeps_time_domain_evidence(self):
        s = m.stats(np.r_[1., np.zeros(14), -1.], 16)
        json.dumps(s, allow_nan=False)
        self.assertAlmostEqual(s["kurtosis"], 8.)
        self.assertGreater(s["rms"], 0.)
        for k in ("dominant_frequency_hz", "spectral_centroid_hz", "band_energy_fraction", "band_power"):
            self.assertNotIn(k, s)

    def test_trend_keeps_gaps_in_the_right_rows(self):
        wave = np.tile([-1., 1.], 8)
        recs = [{"samples": 16, "rate": 16, "order": i, "recording_id": str(i)} for i in range(5)]
        with mock.patch.multiple(m, connect=mock.MagicMock(), checked=mock.Mock(return_value="t"),
                                 ordered_recordings=mock.Mock(return_value=recs),
                                 read=mock.Mock(side_effect=[wave*0, wave, wave*0, wave, wave*0])):
            out = m.trend("t", "{}", order_by="run", bands="0-8")
        rows = out["table_csv"].splitlines()
        self.assertEqual(rows[0].split(",")[-1], "power 0-8 Hz")
        self.assertEqual([r.split(",")[-1] for r in rows[1:]], ["", "1.0", "", "1.0", ""])

    def test_automatic_band_and_relative_levels_survive_rescaling(self):
        t = np.arange(1024)/1024
        wave = np.sin(2*np.pi*340*t) * (1 + 0.5*np.cos(2*np.pi*33*t))
        rec = {"rate": 1024, "metadata": {}}
        with mock.patch.multiple(m, connect=mock.MagicMock(), checked=mock.Mock(return_value="t"),
                                 recording=mock.Mock(return_value=rec), anchored_recordings=mock.Mock(return_value=set()),
                                 anchor_table=mock.Mock(return_value="anchors"),
                                 read=mock.Mock(side_effect=[wave, np.ldexp(wave, -700)])):
            normal, tiny = [m.envelope_spectrum("t", "r", 0, 1024) for _ in range(2)]
        json.dumps(tiny, allow_nan=False)
        self.assertEqual(normal["demodulation_band_hz"][0], 256.)
        self.assertEqual(normal["peaks"][0]["frequency_hz"], 33.)
        self.assertEqual(tiny, normal)

    def test_tiny_power_comparison_and_background(self):
        wave = 1e-200*np.tile([-1., 1.], 8)
        bg = m.background(np.tile(wave, 4), np.zeros(0), 16, 16, None)
        self.assertEqual(bg["std"], 1e-200)
        rec = {"rate": 16, "metadata": {}, "unit": "V"}
        with mock.patch.multiple(m, connect=mock.MagicMock(), checked=mock.Mock(return_value="t"),
                                 recording=mock.Mock(return_value=rec), anchored_recordings=mock.Mock(return_value=set()),
                                 anchor_table=mock.Mock(return_value="anchors"), read=mock.Mock(side_effect=[2*wave, wave])):
            out = m.compare_intervals("t", "r", 0, 16, 16, 32)
        json.dumps(out, allow_nan=False)
        self.assertEqual(out["power_ratio_db"], 6.02)
        self.assertEqual(out["bands"]["4-8 Hz"]["ratio_db"], 6.02)
        self.assertAlmostEqual(sum(b["excess_fraction"] for b in out["bands"].values()), 1.)

    def test_relative_levels_when_even_std_rounds_to_zero(self):
        # The true deviation is sqrt(15)/16 of the one nonzero sample.
        wave = np.zeros(16)
        wave[7] = np.nextafter(0., 1.)
        rec = {"rate": 16, "metadata": {}, "unit": "V", "samples": 64}
        for explicit in (True, False):
            with self.subTest(explicit=explicit), mock.patch.multiple(
                    m, connect=mock.MagicMock(), checked=mock.Mock(return_value="t"),
                    recording=mock.Mock(return_value=rec), anchored_recordings=mock.Mock(return_value=set()),
                    anchor_table=mock.Mock(return_value="anchors"),
                    read=mock.Mock(side_effect=[2*wave, wave if explicit else np.tile(wave, 3)])):
                out = m.compare_intervals("t", "r", 48, 64, 0 if explicit else -1, 16, bands="0-8")
                json.dumps(out, allow_nan=False)
                self.assertEqual(out["reference"]["std"], 0.)
                self.assertEqual(out["power_ratio_db"], 6.02)
                self.assertEqual(out["bands"]["0-8 Hz"]["ratio_db"], 6.02)
                self.assertEqual(out["bands"]["0-8 Hz"]["excess_fraction"], 1.)
                self.assertFalse(any(k.startswith("_") for k in out["interval"]))

    def test_even_background_takes_median_in_power_units(self):
        wave = np.tile([-1., 1.], 8)
        bg = m.background(np.concatenate([wave*a for a in (1, 2, 4, 8)]), np.zeros(0), 16, 16, [(0, 8)])
        self.assertAlmostEqual(bg["std"], np.sqrt(10.))
        self.assertAlmostEqual(bg["band_power"]["0-8 Hz"], 10.)


class Server(unittest.TestCase):
    def test_start_time_reads_start_ns_like_the_server(self):
        self.assertEqual(m.start_time({"start_ns": 1772409600000000000}), datetime(2026, 3, 2, tzinfo=timezone.utc))
        self.assertEqual(m.start_time({"start": "2026-03-01T00:00:00Z"}), datetime(2026, 3, 1, tzinfo=timezone.utc))
        self.assertIsNone(m.start_time({}))

    def test_tools_are_registered_read_only(self):
        tools = asyncio.run(m.mcp.list_tools())
        self.assertEqual(sorted(t.name for t in tools), ["compare_intervals", "coverage", "decision_state", "decisions", "describe_collection", "describe_interval", "describe_operation", "envelope_spectrum",
                                                         "explain_match", "find_onsets", "investigate_interval", "investigate_interval_v2", "labels", "latest",
                                                         "list_collections", "list_operations", "list_recordings", "locate_time",
                                                         "read_interval", "read_interval_v2", "resolve_incident", "search_from_time", "search_similar",
                                                         "trend"])
        for t in tools:
            self.assertTrue(t.annotations.read_only_hint, t.name)
            self.assertFalse(t.annotations.destructive_hint, t.name)
            self.assertTrue(t.description, t.name)

    def test_database_errors_are_tool_errors(self):
        os.environ["DATABASE_URL"] = "host=127.0.0.1 port=1 dbname=none connect_timeout=1"
        r = None
        try:
            r = asyncio.run(m.mcp.call_tool("list_collections", {}))
        except Exception as exc:                      # the SDK reports ToolError as an error result or raises it
            self.assertIn("Error executing tool", str(exc))
            return
        self.assertTrue(r.is_error)


class Helpers(unittest.TestCase):
    def test_start_time_and_offsets(self):
        t0 = m.start_time({"start": "2025-03-01T00:00:00Z"})
        self.assertEqual(t0, datetime(2025, 3, 1, tzinfo=timezone.utc))
        self.assertEqual(m.at(t0, 100.0, 360000), "2025-03-01T01:00:00Z")
        self.assertEqual(m.start_time({"starttime": "2021-03-01T12:00:00.5"}).second, 0)
        self.assertIsNone(m.start_time({"day": 1}))
        self.assertIsNone(m.at(None, 100.0, 5))

    def test_stats_of_a_sine(self):
        rate = 1000.0
        t = np.arange(4096) / rate
        x = 3.0 * np.sin(2 * np.pi * 50 * t)
        s = m.stats(x, rate)
        self.assertAlmostEqual(s["rms"], 3 / np.sqrt(2), places=2)
        self.assertAlmostEqual(s["crest_factor"], np.sqrt(2), places=2)
        self.assertAlmostEqual(s["kurtosis"], 1.5, places=1)
        self.assertAlmostEqual(s["dominant_frequency_hz"], 50.0, delta=0.5)
        self.assertAlmostEqual(sum(s["band_energy_fraction"].values()), 1.0, places=6)

    def test_constant_signal_has_no_spectrum(self):
        s = m.stats(np.full(100, 2.0), 100.0)
        self.assertEqual((s["std"], s["kurtosis"], s["crest_factor"]), (0.0, None, 1.0))
        self.assertNotIn("dominant_frequency_hz", s)

    def test_band_power_sums_to_variance(self):
        rng = np.random.default_rng(1)
        x = rng.normal(0, 2.0, 4096)
        s = m.stats(x, 100.0)
        self.assertAlmostEqual(sum(s["band_power"].values()), s["std"] ** 2, places=6)

    def test_custom_bands_and_min_frequency(self):
        rate = 100.0
        t = np.arange(4096) / rate
        x = 10 * np.sin(2 * np.pi * 0.2 * t) + np.sin(2 * np.pi * 12 * t)      # strong slow wave, weak 12 Hz
        self.assertAlmostEqual(m.stats(x, rate)["dominant_frequency_hz"], 0.2, delta=0.05)
        s = m.stats(x, rate, m.parse_bands("10-15,15-20", rate), 1.0)
        self.assertAlmostEqual(s["dominant_frequency_hz"], 12.0, delta=0.1)
        self.assertEqual(list(s["band_energy_fraction"]), ["10-15 Hz", "15-20 Hz"])
        self.assertIsNone(m.parse_bands(" ", rate))
        with self.assertRaises(ValueError):
            m.parse_bands("10-60", rate)                                       # above Nyquist

    def test_bandpass_removes_the_slow_wave(self):
        rate = 100.0
        t = np.arange(4096) / rate
        y = m.bandpass(10 * np.sin(2 * np.pi * 0.2 * t) + np.sin(2 * np.pi * 12 * t), rate, 2.0, 0.0)
        self.assertAlmostEqual(float(y.std()), 1 / np.sqrt(2), places=2)

    def test_sta_lta_triggers_at_a_burst(self):
        rate = 100.0
        rng = np.random.default_rng(2)
        x = rng.normal(0, 1, 6000)
        x[4000:4300] *= 20
        r = m.sta_lta(x, rate, 1.0, 30.0)
        self.assertEqual(float(r[:3099].max()), 0.0)                          # windows still filling
        first = int(np.flatnonzero(r >= 4)[0])
        self.assertTrue(4000 <= first < 4100, first)

    def test_constant_query_is_flagged(self):
        self.assertIn("constant", m.query_note(np.full(4096, 3.5)))
        self.assertIsNone(m.query_note(np.sin(np.arange(4096) / 7.0)))
        self.assertIsNone(m.query_note(np.r_[np.zeros(4095), 1e-9]))   # tiny variation still has an envelope

    def test_instructions_make_no_universal_threshold_claims(self):
        self.assertNotIn("is strong", m.INSTRUCTIONS)
        self.assertIn("not a probability", m.INSTRUCTIONS)
        self.assertIn("constant window", m.INSTRUCTIONS)

    def test_merge_hits_keeps_best_and_drops_overlaps(self):
        h = lambda r, s, d: {"recording_id": r, "start_sample": s, "end_sample": s + 100, "distance": d}
        runs = [[h("a", 0, 0.3), h("b", 500, 0.2)],
                [h("a", 50, 0.1), h("b", 1000, 0.25), h("q", 120, 0.05)]]
        kept = m.merge_hits(runs, "q", 100, 300)                 # q 120 overlaps the query span
        self.assertEqual([(k["recording_id"], k["start_sample"]) for k in kept], [("a", 50), ("b", 500), ("b", 1000)])

    def test_background_is_robust_to_one_event(self):
        rng = np.random.default_rng(3)
        before, after = rng.normal(0, 1, 4000), rng.normal(0, 1, 4000)
        after[1000:1100] *= 50                                    # one loud event in one window
        bg = m.background(before, after, 400, 100.0, None)
        self.assertEqual(bg["windows"], 20)
        self.assertAlmostEqual(bg["std"], 1.0, delta=0.15)
        with self.assertRaises(ValueError):
            m.background(before[:500], np.zeros(0), 400, 100.0, None)

    def test_frame_window(self):
        self.assertEqual(m.frame_window(10_000, 100.0, 4096), 10_000 - round(m.FRAME_LEAD_S * 100))
        self.assertEqual(m.frame_window(50, 100.0, 4096), 0)

    def test_change_point_needs_a_sustained_rise(self):
        rng = np.random.default_rng(4)
        v = list(rng.normal(10, 0.1, 100))
        v[40] = 50                                                  # a single spike is not a change
        v[70:] = [12 + 0.1 * i for i in range(30)]                   # sustained rise from point 70
        i, med, _ = m.change_point(v, 20)
        self.assertEqual(i, 70)
        self.assertAlmostEqual(med, 10, delta=0.1)
        self.assertIsNone(m.change_point(list(rng.normal(10, 0.1, 50)), 10)[0])

    def test_envelope_finds_the_impact_rate(self):
        rate, n = 20000.0, 20480
        t = np.arange(n) / rate
        rng = np.random.default_rng(5)
        impacts = np.zeros(n)
        impacts[(np.arange(0, 1.0, 1 / 236.4) * rate).astype(int)] = 1.0      # 236.4 impacts per second
        ring = np.exp(-np.arange(200) / 30.0) * np.sin(2 * np.pi * 4000 * np.arange(200) / rate)
        x = np.convolve(impacts, ring)[:n] + 0.05 * rng.normal(size=n)
        env = m.envelope(x, rate, 3000, 5000)
        spec = np.abs(np.fft.rfft(env * np.hanning(n)))
        f = np.fft.rfftfreq(n, 1 / rate)
        band = (f > 50) & (f < 500)
        self.assertAlmostEqual(float(f[band][np.argmax(spec[band])]), 236.4, delta=2.0)


class Scope(unittest.TestCase):
    """Search scope (#215): what a search searched, and what exists but was not searched."""

    def test_states_are_clipped_to_the_searched_bounds_and_ranked(self):
        t0 = datetime(2026, 1, 1, tzinfo=timezone.utc)
        ranges = [("A", 0, 1000, "searchable"), ("A", 1000, 5000, "summarized"), ("A", 5000, 6000, "searchable"),
                  ("B", 0, 3000, "not_indexed"), ("C", 0, 9000, "gone")]
        s = m.summarize_scope(ranges, {"A": (500, 5500), "B": (0, 3000)}, 100.0, {"A": t0, "B": None})
        self.assertEqual(s["seconds"], {"not_indexed": 30.0, "searchable": 10.0, "summarized": 40.0})
        self.assertFalse(s["complete"])
        self.assertEqual(s["not_searched_seconds"], 70.0)
        self.assertEqual([(p["recording_id"], p["state"]) for p in s["not_searched_periods"]],
                         [("A", "summarized"), ("B", "not_indexed")])
        self.assertEqual(s["not_searched_periods"][0]["start_utc"], "2026-01-01T00:00:10Z")
        self.assertIsNone(s["not_searched_periods"][1]["start_utc"])

    def test_a_tail_shorter_than_a_window_does_not_make_the_scope_incomplete(self):
        ranges = [("A", 0, 39936, "searchable"), ("A", 39936, 40000, "not_indexed")]
        s = m.summarize_scope(ranges, {"A": (0, 40000)}, 100.0, {}, window=512)
        self.assertTrue(s["complete"])
        self.assertEqual(s["seconds"]["shorter_than_window"], 0.64)
        self.assertFalse(m.summarize_scope(ranges, {"A": (0, 40000)}, 100.0, {}, window=None)["complete"])

    def test_a_fully_searchable_scope_is_complete(self):
        s = m.summarize_scope([("A", 0, 100, "searchable")], {"A": (0, 100)}, 10.0, {})
        self.assertTrue(s["complete"])
        self.assertEqual(s["not_searched_periods"], [])

    def test_instructions_ask_for_the_scope_with_negative_results(self):
        self.assertIn("Not found is not the same as not searched", m.INSTRUCTIONS)
        self.assertEqual(set(m.NOT_SEARCHED), {"not_indexed", "not_searchable", "represented", "summarized", "gone",
                                               "missing"})


@unittest.skipUnless(os.environ.get("MORLET_MCP_TEST_DATABASE_URL"), "needs MORLET_MCP_TEST_DATABASE_URL (SQL 0.3.6)")
class ScopeOnADatabase(unittest.TestCase):
    """A search over a collection with a period out of search returns that period in its scope."""

    def test_search_reports_the_period_it_did_not_search(self):
        import psycopg
        url = os.environ["MORLET_MCP_TEST_DATABASE_URL"]
        with psycopg.connect(url, autocommit=True) as conn:
            conn.execute("DROP TABLE IF EXISTS public.mcp_scope CASCADE")
            for t in ("chunks", "segments", "envelopes", "episodes", "ledger", "memory_runs", "kept_summaries"):
                conn.execute(f"DROP TABLE IF EXISTS public.mcp_scope_{t} CASCADE")
            conn.execute("""
                SELECT morlet_create_stream_collection('public','mcp_scope'); SELECT morlet_enable_chunk_summaries('mcp_scope');
                SELECT morlet_start_recording('mcp_scope','A',100,'x','g','{"start":"2026-01-01T00:00:00Z"}',512,256,'zscore','none');
                SELECT morlet_append_chunks_raw('mcp_scope','A',0,morlet_float8_le_bytes(ARRAY(
                  SELECT round(100*sin(i/9.)*(1+(i%5000)/1000.))::float8 FROM generate_series(0,39999) i)),1000);
                SELECT morlet_enable_envelopes('mcp_scope'); SELECT morlet_build_envelopes('mcp_scope','A',512,256,100000);
                SELECT morlet_enable_memory('mcp_scope');
                SELECT morlet_add_episodes('mcp_scope','[{"recording_id":"A","start_sample":10000,"end_sample":30000}]');""")
            run = conn.execute("SELECT morlet_start_memory_run('mcp_scope','test','1')").fetchone()[0]
            conn.execute("SELECT * FROM morlet_set_level('mcp_scope',%s,'[{\"episode_id\":1,\"level\":3}]')", (run,))
            conn.execute("SELECT morlet_finish_memory_run('mcp_scope',%s,'finished')", (run,))
        os.environ["DATABASE_URL"] = url
        r = m.search_similar("public.mcp_scope", "A", 0, 512)
        scope = r["scope"]
        self.assertFalse(scope["complete"])
        self.assertEqual(scope["recordings"], 1)
        self.assertGreater(scope["searched_windows"], 0)
        period = scope["not_searched_periods"][0]
        self.assertEqual(period["state"], "summarized")
        self.assertTrue(10000 <= period["start_sample"] < period["end_sample"] <= 30000)
        self.assertIn("summarized", scope["note"])
        self.assertEqual([p["state"] for p in scope["not_searched_periods"]], ["summarized"])
        self.assertTrue(all(not (10512 <= h["start_sample"] and h["end_sample"] <= 29488) for h in r["hits"]))
        exact = m.search_scope_exact

        def slow_exact(conn, *args, **kw):               # longer than the 1 ms limit on any machine: the real
            conn.execute("SELECT pg_sleep(0.05)")        # statement timeout cancels it, deterministically
            return exact(conn, *args, **kw)
        m.SCOPE_TIMEOUT_MS, m.search_scope_exact = 1, slow_exact
        try:
            slow = m.search_similar("public.mcp_scope", "A", 0, 512)
        finally:
            m.SCOPE_TIMEOUT_MS, m.search_scope_exact = 5000, exact
        self.assertIsNone(slow["scope"]["complete"])       # unknown, never complete
        self.assertIn("unverified", slow["scope"]["note"])
        self.assertEqual(len(slow["hits"]), len(r["hits"]))
        cov = m.coverage("public.mcp_scope")["groups"][0]["search_states_s"]
        self.assertGreater(cov["summarized"], 0)
        self.assertGreater(cov["searchable"], 0)


@unittest.skipUnless(os.environ.get("MORLET_MCP_TEST_DATABASE_URL"), "needs MORLET_MCP_TEST_DATABASE_URL (SQL 0.3.6)")
class TrendPerSegmentOnADatabase(unittest.TestCase):
    """Machining cuts with an idle lead-in: the trend of the cut phase, not of the lead-in (#385)."""

    @classmethod
    def setUpClass(cls):
        import psycopg
        url = os.environ["MORLET_MCP_TEST_DATABASE_URL"]
        with psycopg.connect(url, autocommit=True) as conn:
            for t in ("labels", "ctx_values", "ctx_segments", "ctx", "chunks", "segments"):
                conn.execute(f"DROP TABLE IF EXISTS public.mcp_trend_{t} CASCADE")
            conn.execute("DROP TABLE IF EXISTS public.mcp_trend CASCADE")
            conn.execute("SELECT morlet_create_stream_collection('public','mcp_trend')")
            conn.execute("SELECT morlet_enable_context('mcp_trend')")
            for cut in range(4):
                rid = f"cut{cut}"
                meta = '{"spindle": "S1", "start": "2026-01-01T00:%02d:00Z"}' % cut
                conn.execute("SELECT morlet_start_recording('mcp_trend',%s,1000,'acc','g',%s,512,256,'zscore','none')",
                             (rid, meta))
                # 1,000 quiet lead-in samples, then 3,000 cut samples whose level grows with the cut number
                conn.execute("SELECT morlet_append_chunks_raw('mcp_trend',%s,0,morlet_float8_le_bytes(ARRAY("
                             "SELECT round(CASE WHEN i < 1000 THEN 2 ELSE 100 * (1 + %s) END * sin(i / 5.0))::float8 "
                             "FROM generate_series(0, 3999) i)),1000)", (rid, cut))
                ctx = [{"recording_id": rid, "key": "phase", "value": "idle", "start_sample": 0, "end_sample": 1000},
                       {"recording_id": rid, "key": "phase", "value": "cut", "start_sample": 1000, "end_sample": 4000}]
                conn.execute("SELECT morlet_add_context('mcp_trend',%s,%s)", (f"b-{rid}", json.dumps(ctx)))
                conn.execute("SELECT morlet_build_context_segments('mcp_trend',%s,ARRAY['phase'],ARRAY[]::text[])",
                             (rid,))
        os.environ["DATABASE_URL"] = url

    @staticmethod
    def column(res, name):
        rows = res["table_csv"].splitlines()
        i = rows[0].split(",").index(name)
        return [r.split(",")[i] for r in rows[1:]]

    def test_default_trend_measures_the_lead_in(self):
        res = m.trend("public.mcp_trend", '{"spindle": "S1"}', samples_per_point=512)
        self.assertEqual(self.column(res, "start_sample"), ["0"] * 4)
        self.assertNotIn("segment_context", res)

    def test_segment_context_measures_the_cut(self):
        res = m.trend("public.mcp_trend", '{"spindle": "S1"}', samples_per_point=512,
                      segment_context='{"phase": "cut"}')
        self.assertEqual(res["segment_context"], {"phase": "cut"})
        self.assertEqual(self.column(res, "start_sample"), ["1000"] * 4)
        rms = [float(x) for x in self.column(res, "rms")]
        self.assertEqual(rms, sorted(rms))                 # the cut's level grows from cut to cut
        self.assertGreater(rms[0], 50)                    # the cut, not the quiet lead-in

    def test_segment_context_steps_within_a_segment_and_reports_missing_ones(self):
        res = m.trend("public.mcp_trend", '{"spindle": "S1"}', samples_per_point=1000, step_seconds=1.0,
                      segment_context='{"phase": "cut"}')
        self.assertEqual(self.column(res, "start_sample")[:3], ["1000", "2000", "3000"])
        with self.assertRaises(Exception):
            m.trend("public.mcp_trend", '{"spindle": "S1"}', segment_context='{"phase": "retract"}')
        with self.assertRaises(Exception):
            m.trend("public.mcp_trend", '{"spindle": "S1"}', segment_context='["cut"]')


@unittest.skipUnless(os.environ.get("MORLET_MCP_TEST_DATABASE_URL"), "needs MORLET_MCP_TEST_DATABASE_URL (SQL 0.3.6)")
class TimeQualityOnADatabase(unittest.TestCase):
    """#393: locate_time says how its time axis is derived and how far off it may be."""

    @classmethod
    def setUpClass(cls):
        import psycopg
        url = os.environ["MORLET_MCP_TEST_DATABASE_URL"]
        with psycopg.connect(url, autocommit=True) as conn:
            for t in ("chunks", "segments"):
                conn.execute(f"DROP TABLE IF EXISTS public.mcp_clock_{t} CASCADE")
            conn.execute("DROP TABLE IF EXISTS public.mcp_clock CASCADE")
            conn.execute("SELECT morlet_create_stream_collection('public','mcp_clock')")
            metas = {"steady": {"start": "2026-02-01T10:00:00Z"},
                     "drifting": {"start": "2026-02-01T11:00:00Z",
                                  "time_axis": {"max_offset_s": 0.168, "fitted_rate_hz": 99.0}}}
            for rid, meta in metas.items():
                conn.execute("SELECT morlet_start_recording('mcp_clock',%s,100,'acc','g',%s,512,256,'zscore','none')",
                             (rid, json.dumps(meta)))
                conn.execute("SELECT morlet_append_chunks_raw('mcp_clock',%s,0,morlet_float8_le_bytes(ARRAY("
                             "SELECT sin(i/5.0)::float8 FROM generate_series(0,999) i)),1000)", (rid,))
        os.environ["DATABASE_URL"] = url

    def test_steady_recording_has_a_basis_and_no_uncertainty(self):
        m_ = m.locate_time("public.mcp_clock", "2026-02-01T10:00:02Z")["matches"]
        self.assertEqual([(h["recording_id"], h["sample"], h["time_basis"]) for h in m_],
                         [("steady", 200, "start + rate")])
        self.assertNotIn("time_uncertainty_s", m_[0])
        self.assertNotIn("time_note", m_[0])

    def test_drifting_recording_carries_its_uncertainty(self):
        h = m.locate_time("public.mcp_clock", "2026-02-01T11:00:05Z")["matches"][0]
        self.assertEqual((h["recording_id"], h["sample"]), ("drifting", 500))
        self.assertEqual((h["time_uncertainty_s"], h["time_uncertainty_samples"], h["fitted_rate_hz"]),
                         (0.168, 16.8, 99.0))
        self.assertIn("16.8 samples", h["time_note"])


@unittest.skipUnless(os.environ.get("MORLET_MCP_TEST_DATABASE_URL"), "needs MORLET_MCP_TEST_DATABASE_URL (SQL 0.3.13)")
class TimeAnchorsOnADatabase(unittest.TestCase):
    """#393, #383: locate_time by time anchors. Blocks of 100 samples at 1 kHz from 2026-02-01T12:00:00Z: block 1
    starts 13 ms late, block 2 starts 5 ms before block 1 ends. start + rate would be off by 13 and 8 samples."""

    @classmethod
    def setUpClass(cls):
        import psycopg
        url = os.environ["MORLET_MCP_TEST_DATABASE_URL"]
        with psycopg.connect(url, autocommit=True) as conn:
            if conn.execute("SELECT to_regproc('public.morlet_add_time_anchors') IS NULL").fetchone()[0]:
                raise unittest.SkipTest("server without time anchors (SQL 0.3.13)")
            for t in ("time_anchors", "chunks", "segments"):
                conn.execute(f"DROP TABLE IF EXISTS public.mcp_anchor_{t} CASCADE")
            conn.execute("DROP TABLE IF EXISTS public.mcp_anchor CASCADE")
            conn.execute("SELECT morlet_create_stream_collection('public','mcp_anchor')")
            for rid, meta in (("blocks", {"start_utc": "as recorded", "start_sample": 0}),   # anchors only, no start
                              ("plain", {"start": "2026-02-01T12:00:00Z"}), ("estimated", {}), ("measured", {})):
                conn.execute("SELECT morlet_start_recording('mcp_anchor',%s,1000,'acc','g',%s,512,256,'zscore','none')",
                             (rid, json.dumps(meta)))
                conn.execute("SELECT morlet_append_chunks_raw('mcp_anchor',%s,0,morlet_float8_le_bytes(ARRAY("
                             "SELECT sin(i/5.0)::float8 FROM generate_series(0,299) i)),300)", (rid,))
            base = 1769947200000000000                                          # 2026-02-01T12:00:00Z
            rows = [{"recording_id": "blocks", "sample_offset": n, "utc_ns": str(base + ms * 1000000),
                     "uncertainty_ns": 1000, "source": "daq-timestamps", "break_before": n > 0}
                    for n, ms in ((0, 0), (100, 113), (200, 208))]
            # #565: one estimated anchor without a clock bound (every other time extrapolated, not a bound), and two
            # measured anchors 299 samples apart (times between them qualified by neither)
            rows += [{"recording_id": "estimated", "sample_offset": 0, "utc_ns": str(base), "uncertainty_ns": 1,
                      "source": "estimate:test", "break_before": False}]
            rows += [{"recording_id": "measured", "sample_offset": n, "utc_ns": str(base + n * 1000000),
                      "uncertainty_ns": 1000, "source": "pps", "break_before": False} for n in (0, 299)]
            conn.execute("SELECT morlet_enable_time_anchors('mcp_anchor')")
            conn.execute("SELECT morlet_add_time_anchors('mcp_anchor','b1',%s)", (json.dumps(rows),))
        os.environ["DATABASE_URL"] = url

    def match(self, utc):
        return {h["recording_id"]: h for h in m.locate_time("public.mcp_anchor", utc)["matches"]}

    def test_mapping_queries_do_not_grow_with_the_recordings(self):
        """#546 review: locate_time maps all anchored recordings in a fixed number of queries (the times of three
        anchored recordings, the bounds of the samples actually returned, and the span of those it misses), not one
        or three per recording."""
        import psycopg
        calls = []
        real = psycopg.Connection.execute

        def counting(conn, query, *a, **k):
            q = str(query)
            if ("morlet_utc_to_sample" in q or "morlet_sample_utc" in q) and "to_regproc" not in q:
                calls.append(q)
            return real(conn, query, *a, **k)
        with mock.patch.object(psycopg.Connection, "execute", counting):
            inside = m.locate_time("public.mcp_anchor", "2026-02-01T12:00:00.150500Z")   # in every recording
            calls_inside = len(calls)
            calls.clear()
            outside = m.locate_time("public.mcp_anchor", "2026-02-01T13:00:00Z")          # after all of them
        self.assertEqual(inside["matches"][0]["recording_id"], "blocks")
        self.assertEqual(outside["matches"], [])
        self.assertLessEqual(calls_inside, 2)
        self.assertLessEqual(len(calls), 3)
        self.assertEqual(outside["note"], "the time is after the last recording")

    def test_block_starts_are_exact(self):
        h = self.match("2026-02-01T12:00:00.113Z")
        self.assertEqual((h["blocks"]["sample"], h["blocks"]["time_basis"]), (100, "anchors"))
        self.assertEqual((h["plain"]["sample"], h["plain"]["time_basis"]), (113, "start + rate"))
        self.assertAlmostEqual(h["blocks"]["time_uncertainty_s"], 1e-6)

    def test_inside_a_block_the_period_containing_the_time(self):
        self.assertEqual(self.match("2026-02-01T12:00:00.150500Z")["blocks"]["sample"], 137)

    def test_a_jump_and_a_backward_step_are_explained(self):
        gap = self.match("2026-02-01T12:00:00.105Z")["blocks"]
        self.assertEqual((gap["sample"], gap["first_sample_after_jump"]), (99, 100))
        self.assertIn("jump", gap["time_note"])
        twice = self.match("2026-02-01T12:00:00.208Z")["blocks"]
        self.assertEqual((twice["sample"], twice["candidate_samples"]), (195, [195, 200]))
        self.assertIn("twice", twice["time_note"])

    def test_reported_utc_times_follow_the_anchors(self):
        r = m.read_interval("public.mcp_anchor", "blocks", 200, 210)
        self.assertEqual((r["start_utc"], r["time_basis"]), ("2026-02-01T12:00:00.208000Z", "anchors"))
        self.assertAlmostEqual(r["time_uncertainty_s"], 1e-6)
        plain = m.read_interval("public.mcp_anchor", "plain", 200, 210)
        self.assertEqual(plain["start_utc"], "2026-02-01T12:00:00.200000Z")
        self.assertNotIn("time_basis", plain)
        recs = {x["recording_id"]: x for x in m.list_recordings("public.mcp_anchor")["recordings"]}
        self.assertEqual((recs["blocks"]["start_utc"], recs["blocks"]["end_utc"]),
                         ("2026-02-01T12:00:00Z", "2026-02-01T12:00:00.308000Z"))   # block 2: 208 ms + 100 samples
        self.assertEqual(recs["plain"]["end_utc"], "2026-02-01T12:00:00.300000Z")
        # metadata is returned as stored, even when it has keys that look like reported times
        meta = m.list_recordings("public.mcp_anchor", include_metadata=True)["recordings"]
        self.assertEqual({x["recording_id"]: x.get("metadata") for x in meta}["blocks"],
                         {"start_utc": "as recorded", "start_sample": 0})

    def test_reported_times_keep_their_qualifications(self):
        """#565: the decorated result carried the uncertainty of an extrapolated estimate (1 ns) without saying that
        it is neither measured nor a bound."""
        r = m.read_interval("public.mcp_anchor", "estimated", 10, 20)
        self.assertEqual((r["start_utc"], r["time_basis"]), ("2026-02-01T12:00:00.010000Z", "anchors"))
        self.assertTrue(r["time_extrapolated"])
        self.assertTrue(r["time_assumes_linear_clock"])
        self.assertIn("extrapolated", r["time_note"])
        self.assertIn("not a bound", r["time_note"])
        measured = m.read_interval("public.mcp_anchor", "measured", 10, 20)
        self.assertEqual(measured["time_basis"], "anchors")
        for key in ("time_extrapolated", "time_assumes_linear_clock", "time_note"):
            self.assertNotIn(key, measured)
        # start_utc between the anchors, end_utc (sample 300) beyond the last one: the dict is qualified once
        rec = {x["recording_id"]: x for x in m.list_recordings("public.mcp_anchor")["recordings"]}["measured"]
        self.assertEqual(rec["end_utc"], "2026-02-01T12:00:00.300000Z")
        self.assertTrue(rec["time_extrapolated"])
        self.assertNotIn("time_assumes_linear_clock", rec)
        self.assertEqual(rec["time_note"].count("extrapolated"), 1)

    def test_nanoseconds_and_the_gap_note_for_an_anchored_recording(self):
        # nanoseconds count: 1 ns before block 1's start the last sample at or before it is still 99, at the start 100
        self.assertEqual(self.match("2026-02-01T12:00:00.112999999Z")["blocks"]["sample"], 99)
        self.assertEqual(self.match("2026-02-01T12:00:00.113000000Z")["blocks"]["sample"], 100)
        # after both recordings: the anchored one ends last (block 2 runs to .308), so it is the previous recording
        r = m.locate_time("public.mcp_anchor", "2026-02-01T12:00:00.400Z")
        self.assertEqual((r["note"], r["previous"]["recording_id"]), ("the time is after the last recording", "blocks"))


@unittest.skipUnless(os.environ.get("MORLET_MCP_TEST_DATABASE_URL"), "needs MORLET_MCP_TEST_DATABASE_URL (SQL 0.3.6)")
class SeriesProductionOnADatabase(unittest.TestCase):
    """#384: one recording of three parts machined alike; the same cut on the other parts, not the query's own."""

    @classmethod
    def setUpClass(cls):
        import psycopg
        url = os.environ["MORLET_MCP_TEST_DATABASE_URL"]
        with psycopg.connect(url, autocommit=True) as conn:
            for t in ("labels", "ctx_values", "ctx_segments", "ctx", "chunks", "segments", "envelopes"):
                conn.execute(f"DROP TABLE IF EXISTS public.mcp_cyc_{t} CASCADE")
            conn.execute("DROP TABLE IF EXISTS public.mcp_cyc CASCADE")
            conn.execute("SELECT morlet_create_stream_collection('public','mcp_cyc')")
            conn.execute("SELECT morlet_enable_context('mcp_cyc')")
            conn.execute("SELECT morlet_start_recording('mcp_cyc','line',1000,'acc','g',"
                         "'{\"start\": \"2026-01-01T00:00:00Z\"}',512,256,'zscore','none')")
            # three parts of 4,000 samples, each the same cut with a little part-specific noise
            conn.execute("SELECT morlet_append_chunks_raw('mcp_cyc','line',0,morlet_float8_le_bytes(ARRAY("
                         "SELECT round(100*sin((i%4000)/9.0)*(1+((i%4000)/1500))+((i/4000)+1)*sin(i/1.7))::float8 "
                         "FROM generate_series(0,11999) i)),4000)")
            ctx = [{"recording_id": "line", "key": "part", "value": f"P{k + 1}", "start_sample": 4000 * k,
                    "end_sample": 4000 * (k + 1)} for k in range(3)]
            ctx.append({"recording_id": "line", "key": "program", "value": "O100", "start_sample": 0,
                        "end_sample": 12000})
            ctx += [{"recording_id": "line", "key": "block", "value": blk, "start_sample": 4000 * k + off,
                     "end_sample": 4000 * k + off + 2000} for k in range(3) for blk, off in (("N10", 0), ("N20", 2000))]
            conn.execute("SELECT morlet_add_context('mcp_cyc','parts',%s)", (json.dumps(ctx),))
            conn.execute("SELECT morlet_build_context_segments('mcp_cyc','line',ARRAY['program','block'],"
                         "ARRAY['part'])")
            conn.execute("SELECT morlet_enable_envelopes('mcp_cyc')")
            conn.execute("SELECT morlet_build_envelopes('mcp_cyc','line',512,256,100000)")
        os.environ["DATABASE_URL"] = url

    def test_exclude_occurrence_keeps_the_same_cut_on_other_parts(self):
        q = (4000 + 1024, 4000 + 1536)                  # inside part P2
        plain = m.search_similar("public.mcp_cyc", "line", *q, top_k=5, evidence=False)
        occ = m.search_similar("public.mcp_cyc", "line", *q, top_k=5, evidence=False, exclude="occurrence")
        part = lambda s: s // 4000 + 1                   # noqa: E731
        self.assertTrue(any(part(h["start_sample"]) == 2 for h in plain["hits"]))   # without: its own part shows up
        self.assertTrue(occ["hits"])
        self.assertTrue(all(part(h["start_sample"]) != 2 for h in occ["hits"]))
        self.assertEqual({part(h["start_sample"]) for h in occ["hits"]}, {1, 3})      # the other parts remain
        if "excluded_by" in occ["query"]:                # SQL 0.3.11: left out by the search itself (#384)
            self.assertEqual(len(occ["hits"]), 5)
        else:
            self.assertGreater(occ["query"]["excluded_hits"], 0)
        rec = m.search_similar("public.mcp_cyc", "line", *q, top_k=5, evidence=False, exclude="recording")
        self.assertEqual(rec["hits"], [])                # "recording" would drop the other parts too

    def test_exclude_occurrence_needs_a_segment(self):
        with self.assertRaises(Exception):
            m.search_similar("public.mcp_parts", "p0.x", 0, 512, exclude="occurrence")



@unittest.skipUnless(os.environ.get("MORLET_MCP_TEST_DATABASE_URL"), "needs MORLET_MCP_TEST_DATABASE_URL (SQL 0.3.6)")
class TrendOverOrderOnADatabase(unittest.TestCase):
    """#334: numbered cuts without clock time; trend over the cut number."""

    @classmethod
    def setUpClass(cls):
        import psycopg
        url = os.environ["MORLET_MCP_TEST_DATABASE_URL"]
        with psycopg.connect(url, autocommit=True) as conn:
            for t in ("chunks", "segments"):
                conn.execute(f"DROP TABLE IF EXISTS public.mcp_cuts_{t} CASCADE")
            conn.execute("DROP TABLE IF EXISTS public.mcp_cuts CASCADE")
            conn.execute("SELECT morlet_create_stream_collection('public','mcp_cuts')")
            for cut in range(1, 31):
                rid = f"insert7-cut{cut}"
                conn.execute("SELECT morlet_start_recording('mcp_cuts',%s,1000,'acc','g',%s,512,256,'zscore','none')",
                             (rid, json.dumps({"insert": 7, "cut": cut})))
                level = 100 if cut < 20 else 400                 # wear from cut 20 on
                conn.execute("SELECT morlet_append_chunks_raw('mcp_cuts',%s,0,morlet_float8_le_bytes(ARRAY("
                             "SELECT round(%s*sin(i/5.0+%s))::float8 FROM generate_series(0,1999) i)),2000)",
                             (rid, level, cut))
        os.environ["DATABASE_URL"] = url

    def test_without_order_by_the_error_points_to_it(self):
        with self.assertRaisesRegex(Exception, "order_by"):
            m.trend("public.mcp_cuts", '{"insert": 7}')

    def test_trend_over_the_cut_number(self):
        res = m.trend("public.mcp_cuts", '{"insert": 7}', samples_per_point=1024, order_by="cut")
        rows = res["table_csv"].splitlines()
        self.assertEqual(rows[0].split(",")[0], "order")
        order = [int(r.split(",")[0]) for r in rows[1:]]
        self.assertEqual(order, list(range(1, 31)))             # numeric order: 2 before 10
        self.assertEqual(res["order_by"], "cut")
        self.assertEqual(res["change_points"]["rms"]["first_change_order"], 20)
        with self.assertRaises(Exception):
            m.trend("public.mcp_cuts", '{"insert": 7}', order_by="cut", start_utc="2026-01-01T00:00:00Z")



@unittest.skipUnless(os.environ.get("MORLET_MCP_TEST_DATABASE_URL"), "needs MORLET_MCP_TEST_DATABASE_URL (SQL 0.3.6)")
class ScopeConversationOnADatabase(unittest.TestCase):
    """#379: a scripted conversation; every negative answer states what was searched and what was not."""

    def test_every_negative_answer_states_its_scope(self):
        import scope_conversation as sc
        ok, lines = sc.run(os.environ["MORLET_MCP_TEST_DATABASE_URL"])
        self.assertTrue(ok, "\n".join(lines))
        self.assertIn("**check: pass** (negative, scope stated)", "\n".join(lines))

    def test_the_check_fails_an_answer_without_scope(self):
        import scope_conversation as sc
        self.assertFalse(sc.check({"hits": []})[0])
        self.assertFalse(sc.check({"hits": [], "scope": {"recordings": 0, "searched_windows": 0, "complete": True,
                                                         "note": "every period was searchable"}})[0])
        self.assertTrue(sc.check({"hits": [{"distance": 0.1}]})[0])


if __name__ == "__main__":
    unittest.main()


@unittest.skipUnless(os.environ.get("MORLET_MCP_TEST_DATABASE_URL"), "needs MORLET_MCP_TEST_DATABASE_URL (SQL 0.3.6)")
class FieldFindingsOnADatabase(unittest.TestCase):
    """Snapshot data from series production: 3 parts, 2 channels each, recorded at the same time (#384, #386)."""

    @classmethod
    def setUpClass(cls):
        import psycopg
        url = os.environ["MORLET_MCP_TEST_DATABASE_URL"]
        with psycopg.connect(url, autocommit=True) as conn:
            conn.execute("DROP TABLE IF EXISTS public.mcp_parts CASCADE")
            for t in ("chunks", "segments", "envelopes"):
                conn.execute(f"DROP TABLE IF EXISTS public.mcp_parts_{t} CASCADE")
            conn.execute("SELECT morlet_create_stream_collection('public','mcp_parts')")
            for part in range(3):
                for ch in ("x", "y"):
                    rid = f"p{part}.{ch}"
                    meta = '{"part": %d, "channel": "%s", "start": "2026-01-01T00:%02d:00Z"}' % (part, ch, part)
                    conn.execute("SELECT morlet_start_recording('mcp_parts',%s,100,'acc','g',%s,512,256,'zscore','none')",
                                 (rid, meta))
                    conn.execute("SELECT morlet_append_chunks_raw('mcp_parts',%s,0,morlet_float8_le_bytes(ARRAY("
                                 "SELECT round(100*sin(i/(7.+%s))*(1+(i%%700)/300.))::float8 "
                                 "FROM generate_series(0,1999) i)),1000)", (rid, part))
            conn.execute("SELECT morlet_enable_envelopes('mcp_parts')")
            for part in range(3):
                for ch in ("x", "y"):
                    conn.execute("SELECT morlet_build_envelopes('mcp_parts',%s,512,256,100000)", (f"p{part}.{ch}",))
        os.environ["DATABASE_URL"] = url

    def test_coverage_counts_simultaneous_channels_once(self):
        g = m.coverage("public.mcp_parts")["groups"][0]
        self.assertEqual(g["recordings"], 6)
        self.assertEqual(g["recorded_blocks"], 3)
        self.assertEqual(g["recordings_per_block"], 2.0)
        self.assertEqual(g["schedule"], "snapshots")
        self.assertAlmostEqual(g["typical_start_interval_s"], 60.0)
        self.assertLessEqual(g["covered_fraction"], 1.0)
        self.assertAlmostEqual(g["covered_s"], 60.0)

    def test_locate_time_explains_a_gap(self):
        r = m.locate_time("public.mcp_parts", "2026-01-01T00:00:30Z")
        self.assertEqual(r["matches"], [])
        self.assertIn("gap", r["note"])
        self.assertEqual(r["previous"]["seconds_before"], 10.0)
        self.assertEqual(r["next"]["seconds_after"], 30.0)
        self.assertIn("after the last", m.locate_time("public.mcp_parts", "2026-01-02T00:00:00Z")["note"])
        self.assertEqual(len(m.locate_time("public.mcp_parts", "2026-01-01T00:01:05Z")["matches"]), 2)

    def test_latest_names_the_limit_the_caller_passed(self):
        with self.assertRaises(Exception) as cm:
            m.latest("public.mcp_parts", limit=2)
        self.assertIn("limit (2)", str(cm.exception))
        self.assertNotIn("max_recordings", str(cm.exception))

    def test_latest_per_stream_gives_the_newest_recording_of_each(self):          # #527, SQL 0.3.14
        import psycopg
        with psycopg.connect(os.environ["DATABASE_URL"]) as conn:
            if not conn.execute("SELECT to_regproc('public.morlet_latest_per_stream') IS NOT NULL").fetchone()[0]:
                self.skipTest("needs pg_morlet SQL 0.3.14")
        r = m.latest("public.mcp_parts", stream_keys="channel")
        self.assertEqual(sorted(x["recording_id"] for x in r["recordings"]), ["p2.x", "p2.y"])   # the newest part
        self.assertEqual(r["stream_keys"], ["channel"])
        self.assertEqual(len(m.latest("public.mcp_parts")["recordings"]), 6)                     # the default
        with self.assertRaises(Exception) as cm:
            m.latest("public.mcp_parts", stream_keys="channel", limit=1)
        self.assertIn("2 streams match, more than limit (1)", str(cm.exception))
        for bad in (",,", "channel,", " , part"):                                                # never the default
            with self.subTest(bad=bad), self.assertRaises(Exception):
                m.latest("public.mcp_parts", stream_keys=bad)

    def test_search_can_exclude_the_query_recording_or_part(self):
        plain = m.search_similar("public.mcp_parts", "p1.x", 512, 1024, top_k=20)
        self.assertNotIn("exclude", plain["query"])
        r = m.search_similar("public.mcp_parts", "p1.x", 512, 1024, top_k=20, exclude="recording")
        self.assertTrue(r["hits"])
        self.assertTrue(all(h["recording_id"] != "p1.x" for h in r["hits"]))
        if "excluded_by" in r["query"]:                  # SQL 0.3.11: left out by the search itself (#384)
            self.assertGreaterEqual(len(r["hits"]), min(20, sum(h["recording_id"] != "p1.x" for h in m.search_similar(
                "public.mcp_parts", "p1.x", 512, 1024, top_k=100)["hits"])))
        else:
            self.assertEqual(r["query"]["excluded_hits"],
                             sum(h["recording_id"] == "p1.x" for h in
                                 m.search_similar("public.mcp_parts", "p1.x", 512, 1024, top_k=100)["hits"]))
        r = m.search_similar("public.mcp_parts", "p1.x", 512, 1024, top_k=20, exclude="metadata:part")
        self.assertTrue(r["hits"])
        self.assertTrue(all(not h["recording_id"].startswith("p1.") for h in r["hits"]))
        with self.assertRaises(Exception):
            m.search_similar("public.mcp_parts", "p1.x", 512, 1024, exclude="part")
        with self.assertRaises(Exception):
            m.search_similar("public.mcp_parts", "p1.x", 512, 1024, exclude="metadata:shift")


class IsolatedMode(unittest.TestCase):
    def test_server_module_imports_under_python_isolated_mode(self):
        """`python -I` drops the script directory from sys.path; the server must still find decision.py."""
        here = os.path.dirname(os.path.abspath(__file__))
        code = ("import importlib.util as u; s = u.spec_from_file_location('m', %r); m = u.module_from_spec(s); "
                "s.loader.exec_module(m); print(sorted(t.name for t in __import__('asyncio').run(m.mcp.list_tools()))[2])"
                % os.path.join(here, "morlet_mcp.py"))
        r = subprocess.run([sys.executable, "-I", "-c", code], capture_output=True, text=True, cwd="/", timeout=120)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.strip(), "decision_state")
