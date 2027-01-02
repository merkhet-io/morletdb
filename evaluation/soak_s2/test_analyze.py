"""Synthetic S2 controls. No test-week measurements or external services."""
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest

if __package__:
    from . import analyze
else:
    import analyze


class Evidence(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.end = 7 * 86400
        self.args = SimpleNamespace(results=tmp.name, start="0", days=7, window_hours=24,
                                    verify_fdsn=[], morlet_verify=self.root / "verify", manual_actions=0,
                                    spool=tmp.name, coverage_end=self.root / "end")
        self.last = dict(at=self.end - 900, recordings=1, stored_samples=40_000_000)
        self.write("probe.jsonl", self.last)
        self.detail = dict(recording_id="a", chunks=10000, samples=40_000_000, problems=[])
        self.summary = dict(recordings=1, chunks=10000, samples=40_000_000, recordings_with_problems=0)
        self.coverage = dict(at=self.end, checks=[], stored_samples=40_000_000,
                             coverage={"searchable": 39_000_000, "not_indexed": 1_000_000},
                             stored_older=30_000_000,
                             coverage_older={"searchable": 29_700_000, "not_indexed": 300_000})
        self.state = {f"/soak-s2-{key}-1": dict(started="initial", restarts=0, oom=False) for key in analyze.SOAK}

    def write(self, name, *rows):
        (self.root / name).write_text("".join(json.dumps(r) + "\n" for r in rows))

    def check(self, prefix, verdict):
        result = analyze.analyze(self.args)
        rows = [r for r in result["verdicts"] if r["check"].startswith(prefix)]
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["verdict"], verdict, rows[0])

    def test_verify_requires_nonempty_consistent_output(self):
        clean = {"summary": self.summary}
        self.write("verify", self.detail, clean)
        self.check("morlet_verify", "PASS")
        self.write("verify", clean, self.detail)  # stderr before buffered stdout
        self.check("morlet_verify", "PASS")
        for records in ([clean], [self.detail], [self.detail, {"summary": {}}],
                        [dict(self.detail, samples=1), clean], [self.detail, self.detail, clean],
                        [self.detail, clean, clean], [self.detail, clean, {"unparsable": "torn"}]):
            with self.subTest(records=records):
                self.write("verify", *records)
                self.check("morlet_verify", "PENDING")
        self.write("verify", dict(self.detail, samples=50), {"summary": dict(self.summary, samples=50)})
        self.check("morlet_verify", "PENDING")

    def test_verify_checks_each_summary_total(self):
        for key in ("recordings", "chunks", "samples"):
            with self.subTest(key=key):
                summary = dict(self.summary)
                summary[key] += 1
                self.write("verify", self.detail, {"summary": summary})
                self.check("morlet_verify", "PENDING")

    def test_verify_requires_observed_archive_counts(self):
        self.write("verify", self.detail, {"summary": self.summary})
        self.write("host.jsonl", dict(at=self.last["at"], state=self.state))
        outage = dict(at=900, error="database unavailable")
        self.write("probe.jsonl")
        self.check("morlet_verify", "PENDING")
        self.write("probe.jsonl", outage)
        self.check("morlet_verify", "PENDING")
        self.write("probe.jsonl", outage, self.last)
        self.check("morlet_verify", "PASS")
        self.write("probe.jsonl", None, self.last)
        self.check("morlet_verify", "PENDING")
        self.write("probe.jsonl", dict(self.last, recordings=2))
        self.check("morlet_verify", "PENDING")

    def test_verify_rejects_partial_or_malformed_probe_counts(self):
        self.write("verify", self.detail, {"summary": self.summary})
        for key in ("recordings", "stored_samples"):
            for value in (None, -1, True, 1.5, "1", "missing"):
                with self.subTest(key=key, value=value):
                    earlier = dict(self.last, at=900, coverage={"searchable": 1})
                    if value == "missing":
                        del earlier[key]
                    else:
                        earlier[key] = value
                    self.write("probe.jsonl", earlier, self.last)
                    self.check("morlet_verify", "PENDING")

        # A missing recording count does not invalidate a measured sample shortfall.
        self.write("probe.jsonl", dict(at=0, stored_samples=0), self.last)
        self.check("stored >= 97%", "FAIL")

    def test_ambiguous_probe_times_prevent_verification_and_rate_passes(self):
        self.write("verify", self.detail, {"summary": self.summary})
        first = dict(self.last, at=self.end - 2700, stored_samples=33_520_000)
        middle = dict(recordings=1, stored_samples=36_760_000)
        for when in (None, "bad", False, float("nan"), float("inf"), "missing"):
            with self.subTest(when=when):
                row = middle if when == "missing" else dict(middle, at=when)
                self.write("probe.jsonl", first, row, self.last)
                self.check("morlet_verify", "PENDING")
                self.check("stored >= 97%", "PENDING")
        # A known out-of-week observation cannot affect this week's result.
        self.write("probe.jsonl", dict(at=-1), first, self.last, dict(at=self.end))
        self.check("morlet_verify", "PASS")
        self.check("stored >= 97%", "PASS")

    def test_valid_rate_endpoints_cannot_hide_a_bad_observation(self):
        first = dict(at=0, recordings=0, stored_samples=0)
        last = dict(self.last, stored_samples=self.last["at"] * 3600)
        middle = dict(at=900, recordings=1)
        for bad in (None, dict(at=900, error=True), middle, dict(middle, stored_samples=None),
                    dict(middle, stored_samples="1"),
                    dict(middle, stored_samples=True), dict(middle, stored_samples=-1),
                    dict(at=900, stored_samples=900 * 3600)):
            with self.subTest(bad=bad):
                self.write("probe.jsonl", first, bad, last)
                self.check("stored >= 97%", "PENDING")
        self.write("probe.jsonl", first, dict(at=900, error="database unavailable"), last)
        self.check("stored >= 97%", "PASS")

    def test_summary_validates_each_database_counter_independently(self):
        def summary(recordings, db_bytes):
            self.write("probe.jsonl", dict(self.last, recordings=recordings, db_bytes=db_bytes))
            result = analyze.analyze(self.args)
            json.dumps(result, allow_nan=False)
            db = result["summary"]["database"]
            self.assertEqual(db["stored_samples"], self.last["stored_samples"])
            return db["recordings"], db["db_gib"]

        for bad in (None, float("nan"), -1, "1", True, 2**63, 10**400):
            with self.subTest(field="recordings", bad=bad):
                self.assertEqual(summary(bad, 2**29), (None, 0.5))
            with self.subTest(field="db_bytes", bad=bad):
                self.assertEqual(summary(1, bad), (1, None))
        self.assertEqual(summary(None, None), (None, None))
        self.assertEqual(summary(0, 0), (0, 0.0))
        self.assertEqual(summary(1, 2**29), (1, 0.5))
        limit = 2**63 - 1
        self.assertEqual(summary(limit, limit), (limit, float(2**33)))

    def test_oversized_json_integer_cannot_abort_or_certify_verification(self):
        self.write("verify", self.detail, {"summary": self.summary})
        # The decoder may reject this integer before counter validation runs.
        huge = '{"at":900,"stored_samples":10,"recordings":' + "1" * 5000 + "}"
        (self.root / "probe.jsonl").write_text(huge + "\n" + json.dumps(self.last) + "\n")
        self.check("morlet_verify", "PENDING")

    def test_deeply_nested_evidence_does_not_hide_verifier_failures(self):
        deep = "[" * 10_000 + "0" + "]" * 10_000
        self.write("verify", self.detail, {"summary": self.summary})
        (self.root / "probe.jsonl").write_text(deep + "\n" + json.dumps(self.last) + "\n")
        self.check("morlet_verify", "PENDING")
        failure = dict(self.detail, problems=["missing chunk"])
        (self.root / "verify").write_text(deep + "\n" + json.dumps(failure) + "\n")
        self.check("morlet_verify", "FAIL")

    def test_verify_problems_survive_truncation(self):
        self.write("probe.jsonl")
        self.write("verify", dict(self.detail, problems=["missing chunk"]))
        self.check("morlet_verify", "FAIL")
        self.write("verify", {"summary": dict(self.summary, recordings_with_problems=1)})
        self.check("morlet_verify", "FAIL")

    def test_missing_host_evidence_and_explicit_failures(self):
        self.check("no container restart", "PENDING")
        earlier = [dict(at=t, state=self.state) for t in range(0, self.end - 900, 900)]
        last = dict(at=self.end - 900, state=self.state)
        self.write("host.jsonl", earlier[0], last)
        self.check("no container restart", "PENDING")
        self.write("host.jsonl", *earlier, last)
        self.check("no container restart", "PASS")
        partial = self.state.copy()
        del partial["/soak-s2-db-1"]
        self.write("host.jsonl", *earlier, dict(last, state=partial))
        self.check("no container restart", "PENDING")
        partial["/soak-s2-probe-1"] = {"oom": True}
        self.write("host.jsonl", *earlier, dict(last, state=partial))
        self.check("no container restart", "FAIL")

    def test_restart_counts_use_per_container_baselines(self):
        for i, state in enumerate(self.state.values(), start=1):
            state["restarts"] = i
        week = [dict(at=t, state=self.state) for t in range(0, self.end, 900)]
        self.write("host.jsonl", *week)
        self.check("no container restart", "PASS")
        final = self.state.copy()
        name = "/soak-s2-db-1"
        final[name] = dict(final[name], restarts=final[name]["restarts"] + 1)
        week[-1]["state"] = final
        self.write("host.jsonl", *week)
        self.check("no container restart", "FAIL")

    def test_one_scheduled_restart_cannot_explain_two(self):
        self.write("disturbances.jsonl", dict(id="D1", at=self.end-950))
        previous = [dict(at=t, state=self.state) for t in range(0, self.end - 900, 900)]
        for restarts, expected in ((1, "PASS"), (2, "FAIL")):
            final = self.state.copy()
            final["/soak-s2-collector-1"] = dict(started="again", restarts=restarts, oom=False)
            self.write("host.jsonl", *previous, dict(at=self.end-900, state=final))
            self.check("no container restart", expected)

    def test_recovery_needs_a_database_count_increase(self):
        for kind in ("D1", "D2"):
            good = dict(id=kind, at=9000, base=50, stored_after=51, resume_s=300, resumed_at=9300)
            for updates, verdict in [({}, "PASS"), ({"base": 0}, "PASS"), ({"base": None}, "PENDING"),
                                     ({"stored_after": 50}, "PENDING"), ({"resume_s": -1}, "PENDING"),
                                     ({"resumed_at": 9500}, "PENDING"), ({"resumed_at": 9300.04}, "FAIL"),
                                      ({"resume_s": None}, "FAIL"),
                                     ({"resume_s": 301, "resumed_at": 9301}, "FAIL")]:
                with self.subTest(kind=kind, updates=updates):
                    self.write("disturbances.jsonl", dict(good, **updates))
                    self.check(kind + " (", verdict)

    def test_legacy_or_partial_coverage_cannot_pass(self):
        self.args.coverage_end = None
        self.write("probe.jsonl", dict(self.last, coverage={"searchable": 40_000_000}))
        self.check("at the end", "PENDING")
        self.args.coverage_end = self.root / "end"
        for change in ({"stored_samples": 41_000_000}, {"stored_older": None}, {"stored_older": 0}, {"stored_older": 100},
                       {"coverage_older": {"searchable": 29_999_999}}, {"coverage_error": "timeout"},
                       {"at": self.end - 1}, {"at": self.end + 1801}, {"checks": [{"station": "x"}]}):
            with self.subTest(change=change):
                self.write("end", dict(self.coverage, **change))
                self.check("at the end", "PENDING")
        self.write("end", self.coverage, self.coverage)
        self.check("at the end", "PENDING")

    def test_invalid_line_is_pending_and_a_backlog_violation_still_fails(self):
        self.write("host.jsonl", dict(at=0, collector={"backlog": 1}), None)
        self.check("collector backlog", "PENDING")
        self.write("host.jsonl", dict(at=0, collector={"backlog": 10001}), None)
        self.check("collector backlog", "FAIL")

    def test_incomplete_week_preserves_observed_coverage_failure(self):
        self.write("probe.jsonl")
        self.write("end", self.coverage)
        self.check("at the end", "PENDING")
        self.write("end", dict(self.coverage, coverage_older={"searchable": 29_699_999, "not_indexed": 300_001}))
        self.check("at the end", "FAIL")

    def test_coverage_threshold_and_end_time_are_inclusive(self):
        self.write("end", dict(self.coverage, at=self.end + 1800))
        self.check("at the end", "PASS")
        self.write("end", dict(self.coverage, coverage_older={"searchable": 29_699_999, "not_indexed": 300_001}))
        self.check("at the end", "FAIL")
