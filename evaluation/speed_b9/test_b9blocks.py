"""B9 block rules (PROTOCOL.md section 6.E): the runner keeps a deferred retry as its own attempt and stops on a hash
difference; the analysis takes only the complete attempt and rejects any block that breaks the rules. Stub results only,
no held-out inputs."""
import json
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import b9  # noqa: E402
import b9blocks  # noqa: E402


def result(digest="h", seconds=1.0):
    return {"samples": 1000,
            **{c: {"sha256": digest, **{key: seconds for _, key in b9.OPS}} for c in b9blocks.CONFIGS}}


def good(digest="h"):
    return {"valid": True, "invalid_reason": None, "stop": False, "result": result(digest)}


def block(attempt, order, passes, seconds, label="t", digest="h", complete=True):
    """Pass records of one attempt; seconds[arm] is the time of every pass of that arm."""
    rows = [{"machine": "mac", "label": label, "input": "x", "attempt": attempt, "run": run, "arm": arm, "pass": p,
             "valid": True, "result": result(digest, seconds[arm])}
            for run, arm in enumerate(order, 1) for p in range(passes)]
    if complete:
        rows.append({"machine": "mac", "label": label, "input": "x", "attempt": attempt, "block": "complete"})
    return rows


class Runner(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.out = os.path.join(self.dir.name, "passes.jsonl")

    def rows(self):
        with open(self.out) as f:
            return [json.loads(line) for line in f]

    def test_a_deferred_retry_after_a_partial_attempt_has_its_own_identity(self):
        calls = []

        def do_pass(name, path, arm, tag, run, index, attempt):
            calls.append(tag)
            return None if len(calls) == 2 else good()      # one pass done, then the start condition times out
        self.assertEqual(b9blocks.run_blocks(self.out, "mac", "t", [("x", "x")], "AB", 1, do_pass, lambda _: None),
                         "done")
        rows = self.rows()
        self.assertEqual([r["attempt"] for r in rows if r.get("block") == "set aside"], [1])
        self.assertEqual([r["attempt"] for r in rows if r.get("block") == "complete"], [2])
        self.assertEqual(len(set(calls)), 2)      # artifacts of the two attempts do not overwrite each other
        self.assertEqual(len(b9.analyse_rows(rows, order="AB")), len(b9blocks.CONFIGS) * len(b9.OPS))

    def test_attempts_stay_unique_across_restarted_sessions(self):
        def interrupted(name, path, arm, tag, run, index, attempt):
            if run == 2:
                raise KeyboardInterrupt      # the runner stops mid-block
            return good()
        with self.assertRaises(KeyboardInterrupt):
            b9blocks.run_blocks(self.out, "mac", "t", [("x", "x")], "AB", 1, interrupted, lambda _: None)
        b9blocks.run_blocks(self.out, "mac", "t", [("x", "x")], "AB", 1, lambda *a: good(), lambda _: None)
        rows = self.rows()
        self.assertEqual([(r["attempt"], r["block"]) for r in rows if r.get("block")], [(1, "void"), (2, "complete")])

    def test_a_hash_difference_stops_at_the_first_mismatch(self):
        calls = []

        def do_pass(name, path, arm, tag, run, index, attempt):
            calls.append(arm)
            return good("a" if arm == "A" else "b")
        with self.assertRaises(b9blocks.Stop):
            b9blocks.run_blocks(self.out, "mac", "t", [("x", "x")], "ABBA", 3, do_pass, lambda _: None)
        rows = self.rows()
        self.assertEqual(calls, ["A", "A", "A", "B"])
        self.assertTrue(any(r.get("block") == "STOP" for r in rows))
        self.assertFalse(any(r.get("block") == "complete" for r in rows))


class Analysis(unittest.TestCase):
    def ratio(self, rows, order="ABBA"):
        res = b9.analyse_rows(rows, order=order)
        return {r["ratio"] for r in res if r["config"] == "G21+6" and r["op"] == "decode"}

    def test_only_the_complete_attempt_is_used(self):
        # an abandoned attempt with a very fast A pass, then a complete attempt where B is twice as fast as A
        abandoned = block(1, "AB", 1, {"A": 0.01, "B": 1.0}, complete=False)
        complete = block(2, "ABBA", 2, {"A": 2.0, "B": 1.0})
        self.assertEqual(self.ratio(abandoned + complete), {2.0})

    def test_blocks_that_break_the_rules_are_rejected(self):
        base = block(1, "ABBA", 2, {"A": 2.0, "B": 1.0})
        stop = base + [{"machine": "mac", "label": "t", "input": "x", "attempt": 1, "block": "STOP", "reason": "s"}]
        missing = [r for r in base if not (r.get("run") == 3 and r.get("pass") == 1)]
        wrong_arm = [dict(r, arm="A") if r.get("run") == 2 else r for r in base]
        hashes = [dict(r, result=result("other", 2.0)) if r.get("run") == 4 and r.get("pass") == 0 else r
                  for r in base]
        invalid = [dict(r, valid=False) if r.get("run") == 1 and r.get("pass") == 0 else r for r in base]
        twice = base + block(2, "ABBA", 2, {"A": 2.0, "B": 1.0})
        for name, rows in [("stop", stop), ("missing pass", missing), ("wrong arm", wrong_arm),
                           ("two hashes in one arm", hashes), ("invalid pass", invalid), ("two complete", twice)]:
            with self.subTest(name), self.assertRaises(b9.InvalidBlock):
                b9.analyse_rows(rows, order="ABBA")

    def test_the_c7113c9_arm_is_checked_against_its_own_order(self):
        rows = block(1, "ABBA", 3, {"A": 2.0, "B": 1.0}, label="c7113c9")
        self.assertEqual(self.ratio(rows, order="ABBAABBA"), {2.0})
        with self.assertRaises(b9.InvalidBlock):
            b9.analyse_rows(block(1, "ABBA", 3, {"A": 2.0, "B": 1.0}), order="ABBAABBA")


if __name__ == "__main__":
    unittest.main()
