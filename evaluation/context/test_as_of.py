"""Synthetic temporal controls. Set MORLET_DSN for the two-session database regression."""
import json
import os
import unittest
import uuid
from dataclasses import replace

from as_of import Segment, history_ids

DSN = os.getenv("MORLET_DSN")
EPOCH = 1_700_000_000_000_000_000


class TimeGate(unittest.TestCase):
    def setUp(self):
        # 25.6 kHz puts the boundary at a half nanosecond. Float epoch
        # arithmetic would collapse the two sides of this comparison.
        self.decision = EPOCH + 100_000
        self.query = Segment(10, "cut", self.decision, EPOCH, 0, 0, 25_600, 1, 1, 2)
        self.past = replace(self.query, segment_id=1, start_sample=0, end_sample=1)

    def select(self, *rows, query=None):
        return history_ids(query or self.query, rows, snapshot_id="cut", decision_ns=self.decision)

    def test_exact_boundary_and_one_ns_overlap(self):
        self.assertEqual(self.select(self.past, replace(self.past, segment_id=2, offset_ns=1)), [1])
        self.assertEqual(self.select(replace(self.past, origin_ns=EPOCH + 1, offset_ns=-1)), [1])
        self.assertEqual(self.select(replace(self.past, end_sample=2)), [])

    def test_both_uncertainties_and_fractional_rate(self):
        q = replace(self.query, uncertainty_ns=1, rate_num=51_201, rate_den=2)
        h = replace(self.past, uncertainty_ns=2, rate_num=q.rate_num, rate_den=q.rate_den)
        self.assertEqual(self.select(replace(h, offset_ns=-2), query=q), [])
        self.assertEqual(self.select(replace(h, offset_ns=-3), query=q), [1])

    def test_query_end_equal_to_decision_is_allowed(self):
        q = replace(self.query, rate_num=10_000, start_sample=0, end_sample=1)
        self.assertEqual(self.select(replace(self.past, offset_ns=-40_000), query=q), [1])
        with self.assertRaises(ValueError):
            self.select(query=replace(q, uncertainty_ns=1))

    def test_missing_late_or_mixed_evidence_fails_the_decision(self):
        for changes in ({"available_ns": None}, {"origin_ns": None}, {"uncertainty_ns": None},
                        {"available_ns": self.decision + 1}, {"snapshot_id": "later"},
                        {"snapshot_id": ""}, {"rate_num": 0}, {"offset_ns": 0.1}):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                self.select(replace(self.past, **changes))
        with self.assertRaises(ValueError):
            self.select(self.past, query=replace(self.query, end_sample=3))
        with self.assertRaises(ValueError):
            self.select(self.past, query=replace(self.query, available_ns=self.decision + 1))
        with self.assertRaises(ValueError):
            self.select(self.past, self.past)


@unittest.skipUnless(DSN, "set MORLET_DSN for the two-session pg_morlet control")
class DecisionSnapshot(unittest.TestCase):
    def setUp(self):
        import psycopg

        self.writer = psycopg.connect(DSN)
        self.addCleanup(self.writer.close)
        self.schema = "cut_" + uuid.uuid4().hex[:12]
        self.coll = f"{self.schema}.runs"
        self.writer.execute(f"CREATE SCHEMA {self.schema}")
        self.writer.execute("SELECT morlet_create_stream_collection(%s,'runs')", (self.schema,))
        self.writer.execute("SELECT morlet_enable_context(%s)", (self.coll,))
        self.writer.execute("SELECT morlet_enable_acquisitions(%s)", (self.coll,))
        self.writer.execute("SELECT morlet_create_acquisition(%s,'a','mill',to_timestamp(1700000000))",
                            (self.coll,))
        for name, offset in (("query", 512_000_000), ("same_start", 512_000_000),
                             ("edge", 0), ("overlap", 1), ("labelled", -1), ("revised", -2)):
            self.record(name, offset)
        self.label = self.add_label("labelled")
        self.writer.commit()
        self.reader = psycopg.connect(DSN)
        self.addCleanup(self.reader.close)

    def tearDown(self):
        self.reader.rollback()
        self.writer.rollback()
        self.writer.execute(f"DROP SCHEMA {self.schema} CASCADE")
        self.writer.commit()

    def record(self, name, offset):
        c = self.writer
        c.execute("SELECT morlet_start_recording(%s,%s,1000,'x','V',extractor=>'none')",
                  (self.coll, name))
        c.execute("SELECT morlet_append_chunk(%s,%s,0,ARRAY(SELECT i::float8 FROM generate_series(1,512) i))",
                  (self.coll, name))
        c.execute("SELECT morlet_add_acquisition_channel(%s,'a',%s,%s,%s,'daq',0)",
                  (self.coll, name, name, offset))
        ctx = [{"recording_id": name, "key": "cut", "value": "A", "start_sample": 0, "end_sample": 512}]
        c.execute("SELECT morlet_add_context(%s,%s,%s)", (self.coll, name, json.dumps(ctx)))
        c.execute("SELECT morlet_build_context_segments(%s,%s,ARRAY['cut'])", (self.coll, name))
        c.execute("SELECT morlet_build_context_values(%s,%s)", (self.coll, name))

    def add_label(self, name):
        return self.writer.execute("SELECT morlet_add_label(%s,%s,0,512,'bad')", (self.coll, name)).fetchone()[0]

    def capture(self):
        self.reader.execute("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        self.cut = uuid.uuid4().hex
        # The first SELECT pins the MVCC snapshot. Keep its observation
        # time fixed across every subsequent population check.
        self.observed = self.reader.execute(
            "SELECT (extract(epoch FROM clock_timestamp())*1e9)::bigint").fetchone()[0]

    def population(self):
        # The fixture has one spec, one segment per recording and no
        # occurrence keys. The reader observes the whole state at one cut.
        c = self.coll
        rows = self.reader.execute(f"""
            SELECT s.recording_id,s.segment_id,(extract(epoch FROM a.origin_utc)*1e9)::bigint,
                   h.offset_ns,h.offset_uncertainty_ns,r.num::bigint,r.den::bigint,s.start_sample,s.end_sample
            FROM {c}_ctx_segments s
            JOIN {c} t USING(recording_id)
            JOIN {c}_acq_channels h USING(recording_id)
            JOIN {c}_acq a USING(acquisition_id)
            CROSS JOIN LATERAL morlet_rate_ratio(t.sample_rate_hz) r
            WHERE NOT s.stale AND s.context->>'cut'='A' AND NOT EXISTS (
                SELECT FROM {c}_labels l WHERE l.recording_id=s.recording_id
                AND l.label='bad' AND NOT l.retracted
                AND l.start_sample<s.end_sample AND s.start_sample<l.end_sample)
        """).fetchall()
        segments = {name: Segment(sid, self.cut, self.observed, *rest) for name, sid, *rest in rows}
        query = segments.pop("query")
        count = self.reader.execute("""
            SELECT hist_n FROM morlet_compare_to_history(%s,%s,exclude_labels=>ARRAY['bad'],
                min_history=>1,before_only=>true) WHERE value_name='rms'
        """, (c, query.segment_id)).fetchone()[0]
        ids = history_ids(query, segments.values(), snapshot_id=self.cut, decision_ns=self.observed)
        return count, {name for name, seg in segments.items() if seg.segment_id in ids}

    def test_decision_isolated_from_late_commits(self):
        # This label's created_at predates the decision. It is still
        # invisible because the transaction commits after the snapshot.
        self.add_label("edge")
        self.capture()
        self.assertEqual(self.population(), (3, {"edge", "revised"}))
        self.writer.commit()
        self.assertEqual(self.population(), (3, {"edge", "revised"}))
        self.writer.execute("SELECT morlet_retract_label(%s,%s)", (self.coll, self.label))
        revision = self.writer.execute(
            f"SELECT ctx_id FROM {self.coll}_ctx WHERE recording_id='revised'").fetchone()[0]
        self.writer.execute("SELECT morlet_revise_context(%s,%s,%s)", (self.coll, revision, '{"value":"B"}'))
        self.record("late", -3)
        self.writer.commit()
        self.assertEqual(self.population(), (3, {"edge", "revised"}))
        self.reader.rollback()
        self.capture()
        self.assertEqual(self.population(), (3, {"labelled", "late"}))
