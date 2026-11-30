# Copyright 2026 MorletDB contributors. Licensed under the Apache License, Version 2.0 (LICENSE).
# SPDX-License-Identifier: Apache-2.0
"""The archive source (#668) against a real MorletDB and a fixture of the documented NGA `view_events`.

The fixture has the documented columns of an event segment table and a `view_events` that adds `element_name`.
No WinCC OA is involved: this tests the reader against the documented schema, not against a WinCC OA archive."""
import dataclasses
import os
import time
import unittest
from unittest import mock
import uuid

import psycopg

import support
from machine import current
from morlet_winccoa import config as cfgmod
from morlet_winccoa import derive, nga
from morlet_winccoa.observations import mark_finished
from support import LOAD, SPEED
from writer import write_acquisition

US = 1_000                     # the fixture archives ts in microseconds
INVALID = 1 << 6               # an arbitrary bit declared "invalid" by the configuration


class Archive:
    """A schema with one event segment table and the view the reader uses, readable by one read-only login."""

    def __init__(self, db):
        self.db = db
        h = uuid.uuid4().hex[:8]
        self.schema = f"nga_{h}"
        self.role = support.new_role(db, "nga_ro")
        with db.admin(autocommit=True) as c:
            c.execute(f'CREATE SCHEMA "{self.schema}"')
            c.execute(f'''CREATE TABLE "{self.schema}".elements (element_id bigint PRIMARY KEY, element_name text)''')
            c.execute(f'''CREATE TABLE "{self.schema}"._event_1_a (
                element_id bigint, ts bigint, value_number double precision, status bigint, manager integer,
                user_ integer, value_timestamp bigint, value_string text, corrvalue_number double precision,
                corrvalue_string text, corrvalue_timestamp bigint, corrstatus bigint, corrmanager integer,
                corruser_ integer)''')
            c.execute(f'''CREATE VIEW "{self.schema}".view_events AS SELECT e.*, el.element_name, 1 AS sys_id
                FROM "{self.schema}"._event_1_a e JOIN "{self.schema}".elements el USING (element_id)''')
            c.execute(f'GRANT USAGE ON SCHEMA "{self.schema}" TO "{self.role}"')
            c.execute(f'GRANT SELECT ON "{self.schema}".view_events TO "{self.role}"')
            for i, name in enumerate((SPEED, LOAD), 1):
                c.execute(f'INSERT INTO "{self.schema}".elements VALUES (%s, %s)', (i, name))
        self.ids = {SPEED: 1, LOAD: 2}
        self.env_var = f"NGA_DSN_{h.upper()}"
        os.environ[self.env_var] = db.dsn(self.role)

    def add(self, element, t_ns, number=None, string=None, status=0, corr=None):
        assert t_ns % US == 0
        with self.db.admin(autocommit=True) as c:
            c.execute(f'INSERT INTO "{self.schema}"._event_1_a (element_id, ts, value_number, value_string, status, '
                      'corrvalue_number) VALUES (%s, %s, %s, %s, %s, %s)',
                      (self.ids[element], t_ns // US, number, string, status, corr))

    def set(self, element, t_ns, number):
        with self.db.admin(autocommit=True) as c:
            c.execute(f'UPDATE "{self.schema}"._event_1_a SET value_number = %s WHERE element_id = %s AND ts = %s',
                      (number, self.ids[element], t_ns // US))

    def drop(self):
        os.environ.pop(self.env_var, None)
        with self.db.admin(autocommit=True) as c:
            c.execute(f'DROP SCHEMA IF EXISTS "{self.schema}" CASCADE')
            c.execute(f'DROP OWNED BY "{self.role}"')
            c.execute(f'DROP ROLE "{self.role}"')


class Base(unittest.TestCase):
    mask = INVALID

    def setUp(self):
        db = support.database()
        self.env = support.Env(db)
        self.addCleanup(self.env.drop)
        self.archive = Archive(db)
        self.addCleanup(self.archive.drop)
        self.cfg = cfgmod.with_changes(
            self.env.cfg,
            nga=cfgmod.Nga(name="test", dsn_env=self.archive.env_var, view=f"{self.archive.schema}.view_events",
                           ts_unit="us", invalid_status_mask=self.mask, lookback_s=3600),
            datapoints=(cfgmod.Datapoint(SPEED, "rig-1", "speed", value_type="int"),
                        cfgmod.Datapoint(LOAD, "rig-1", "load", value_type="string")))
        self.ro = nga.connect_archive(self.cfg)
        self.addCleanup(self.ro.close)

    def acquisition(self, ago_s=16):
        plan = dataclasses.replace(current(), acquisition_id=f"acq-{uuid.uuid4().hex[:8]}")
        origin = (time.time_ns() // 1_000_000) * 1_000_000 - int(ago_s * 1e9)
        with self.env.writer() as w:
            write_acquisition(w, self.env.collection, plan, origin)
        return plan, origin

    def finish(self, plan):
        with self.env.writer() as w:
            mark_finished(w, self.cfg, self.env.collection, plan.acquisition_id, plan.end_ns)
            w.commit()

    def poll(self, now_ns):
        with self.env.connect() as c:
            s = nga.poll(c, self.ro, self.cfg, now_ns=now_ns)
            for coll, acq in s.touched:
                derive.derive(c, self.cfg, coll, acq)
            return s

    def ctx(self, plan, role="vib"):
        with self.env.writer() as w:
            return w.execute(f"SELECT key, value, start_sample, end_sample FROM {self.env.collection}_ctx "
                             "WHERE recording_id = %s AND NOT retracted ORDER BY key, start_sample",
                             (f"{plan.acquisition_id}-{role}",)).fetchall()

    def reasons(self, plan):
        with self.env.writer() as w:
            return w.execute(f"SELECT d.key, d.reason, o.value_text FROM {self.cfg.schema}.derivation d "
                             f"JOIN {self.cfg.schema}.observation o USING (obs_id) WHERE d.acquisition_id = %s "
                             "ORDER BY o.seq", (plan.acquisition_id,)).fetchall()


def samples(t0, t1, rate=8192):
    return (-((-t0 * rate) // 10**9), -((-t1 * rate) // 10**9))


class Reading(Base):
    def test_snapshot_changes_and_end_become_context(self):
        plan, origin = self.acquisition()
        t1, t2 = 6_500_000_000, 11_250_017_000
        a = self.archive
        a.add(SPEED, origin - 5_000_000_000, 1500)          # before the origin: superseded by the next one
        a.add(SPEED, origin - 1_000_000_000, 1800)          # the state at the origin
        a.add(SPEED, origin + t1, 1200)
        a.add(SPEED, origin + t2, 1800)
        a.add(LOAD, origin + t1, string="full")
        a.add(SPEED, origin + plan.end_ns + 1_000_000_000, 900)   # after the end: not read
        self.finish(plan)
        s = self.poll(origin + 60 * 10**9)
        self.assertEqual((s.acquisitions, s.stored, s.conflicts), (1, 4, 0))
        end = plan.end_ns
        self.assertEqual(self.ctx(plan), [
            ("load", "full", *samples(t1, end)),
            ("speed", 1800, *samples(0, t1)), ("speed", 1200, *samples(t1, t2)), ("speed", 1800, *samples(t2, end))])

    def test_reading_again_adds_nothing_and_completes(self):
        plan, origin = self.acquisition()
        self.archive.add(SPEED, origin - 1_000_000_000, 1800)
        self.archive.add(SPEED, origin + 3_000_000_000, 1200)
        self.finish(plan)
        first = self.poll(origin + 60 * 10**9)
        rows = self.ctx(plan)
        again = self.poll(origin + 120 * 10**9)            # still inside the late-row window after the end
        self.assertEqual((first.stored, again.stored, again.acquisitions, again.complete), (2, 0, 1, 0))
        final = self.poll(origin + 4000 * 10**9)           # the end plus lookback_s has settled: one final read
        self.assertEqual((final.stored, final.acquisitions, final.complete), (0, 1, 0))
        last = self.poll(origin + 4001 * 10**9)
        self.assertEqual((last.stored, last.acquisitions, last.complete), (0, 0, 1))
        self.assertEqual(self.ctx(plan), rows)
        with self.env.writer() as w:                       # the end, then the final read at the end
            self.assertEqual(w.execute(f"SELECT observed_ns - %s, digest = %s FROM {self.cfg.schema}.observation "
                                       "WHERE kind = 'heartbeat' AND acquisition_id = %s ORDER BY seq",
                                       (origin + plan.end_ns, nga._final_digest(origin + plan.end_ns),
                                        plan.acquisition_id)).fetchall(), [(0, False), (0, True)])

    def test_a_heartbeat_past_the_end_while_open_does_not_complete(self):
        # Review of #678: read while still open, progress passes the end recorded later; that is not the final read.
        self.short_lookback()
        plan, origin = self.acquisition()
        end = origin + plan.end_ns
        self.archive.add(SPEED, origin - 1_000_000_000, 1800)
        self.poll(end + 3 * 10**9)                                     # open: read through end + 3 s
        self.finish(plan)
        self.archive.add(SPEED, end - 1_000_000_000, 1200)             # archived late, before the end
        s = self.poll(end + 4 * 10**9)                                 # inside the late-row window
        self.assertEqual((s.stored, s.complete), (1, 0))
        s = self.poll(end + 6 * 10**9)                                 # the final read
        self.assertEqual((s.acquisitions, s.complete), (1, 0))
        self.assertEqual(self.poll(end + 7 * 10**9).complete, 1)

    def short_lookback(self):
        self.cfg = cfgmod.with_changes(self.cfg, nga=dataclasses.replace(self.cfg.nga, lookback_s=5, settle_s=0,
                                                                         checkpoint_s=1))

    def test_a_value_archived_just_before_completion_is_read(self):
        # #673: a row archived between the last ordinary read and the poll after the late-row window.
        self.short_lookback()
        plan, origin = self.acquisition()
        end = origin + plan.end_ns
        self.archive.add(SPEED, origin - 1_000_000_000, 1800)
        self.finish(plan)
        self.assertEqual(self.poll(end + 1 * 10**9).stored, 1)          # the snapshot; read through the end
        self.archive.add(SPEED, end - 1_000_000_000, 1200)             # inside the final lookback window
        s = self.poll(end + 6 * 10**9)
        self.assertEqual((s.stored, s.complete), (1, 0))
        self.assertIn(("speed", "rejected", "1200"), self.reasons(plan))   # evidence, with why it made no context
        self.assertEqual(self.poll(end + 7 * 10**9).complete, 1)

    def test_an_interrupted_final_read_completes_nothing(self):
        self.short_lookback()
        plan, origin = self.acquisition()
        end = origin + plan.end_ns
        self.archive.add(SPEED, origin - 1_000_000_000, 1800)
        self.finish(plan)
        self.poll(end + 1 * 10**9)
        self.archive.add(SPEED, end - 1_000_000_000, 1200)
        real = nga._insert
        calls = []

        def failing(conn, cfg, sess, o, received):
            calls.append(o)
            if len(calls) == 2:                                        # after the heartbeat, before the change
                raise RuntimeError("interrupted")
            return real(conn, cfg, sess, o, received)

        with mock.patch.object(nga, "_insert", failing):
            with self.assertRaises(RuntimeError):
                self.poll(end + 6 * 10**9)
        s = self.poll(end + 6 * 10**9)                                 # nothing of the failed read was kept
        self.assertEqual((s.stored, s.complete), (1, 0))
        self.assertEqual(self.poll(end + 7 * 10**9).complete, 1)

    def test_a_value_archived_late_after_the_end_is_still_read(self):
        plan, origin = self.acquisition()
        self.archive.add(SPEED, origin + 2_000_000_000, 1200)
        self.finish(plan)
        self.poll(origin + 60 * 10**9)
        self.archive.add(SPEED, origin + 9_000_000_000, 1800)    # archived after the first read through the end
        s = self.poll(origin + 90 * 10**9)
        self.assertEqual(s.stored, 1)                             # stored as evidence, not silently missed
        # The state was already closed at the end: the server refuses the overlapping interval, and that is recorded.
        self.assertIn(("speed", "rejected", "1800"), self.reasons(plan))
        self.assertEqual([r[1] for r in self.ctx(plan)], [1200])

    def test_reading_in_pages_does_not_stall(self):
        self.cfg = cfgmod.with_changes(self.cfg, nga=dataclasses.replace(self.cfg.nga, max_rows_per_poll=3))
        plan, origin = self.acquisition()
        for i in range(10):
            self.archive.add(SPEED, origin + (i + 1) * 1_000_000_000, 1000 + i)
        self.finish(plan)
        stored = [self.poll(origin + (60 + k) * 10**9).stored for k in range(5)]
        self.assertEqual(stored, [3, 3, 3, 1, 0])
        self.assertEqual(len(self.ctx(plan)), 10)

    def test_an_ambiguous_start_records_no_state(self):
        plan, origin = self.acquisition()
        self.archive.add(SPEED, origin - 1_000_000_000, 1800)
        self.archive.add(SPEED, origin - 1_000_000_000, 1500)     # two values at the same archived time
        self.archive.add(LOAD, origin - 1_000_000_000, string="full")
        self.finish(plan)
        s = self.poll(origin + 60 * 10**9)
        self.assertEqual((s.stored, s.conflicts), (1, 1))
        self.assertEqual([r[0] for r in self.ctx(plan)], ["load"])

    def test_nothing_newer_than_the_settle_window_is_read(self):
        plan, origin = self.acquisition()
        self.archive.add(SPEED, origin + 2_000_000_000, 1200)
        self.archive.add(SPEED, origin + 9_000_000_000, 1800)
        s = self.poll(origin + 35 * 10**9)            # settled up to origin + 5 s
        self.assertEqual(s.stored, 1)
        s = self.poll(origin + 50 * 10**9)
        self.assertEqual(s.stored, 1)

    def test_a_changed_archive_value_is_never_overwritten(self):
        plan, origin = self.acquisition()
        self.archive.add(SPEED, origin + 2_000_000_000, 1200)
        self.poll(origin + 40 * 10**9)
        self.archive.set(SPEED, origin + 2_000_000_000, 1300)
        s = self.poll(origin + 45 * 10**9)
        self.assertEqual((s.stored, s.conflicts), (0, 1))
        with self.env.writer() as w:
            self.assertEqual(w.execute(f"SELECT value_text FROM {self.cfg.schema}.observation WHERE kind = 'change' "
                                       "AND acquisition_id = %s", (plan.acquisition_id,)).fetchall(), [("1200",)])

    def test_a_late_value_is_stored_and_derived_out_of_order(self):
        plan, origin = self.acquisition()
        self.archive.add(SPEED, origin + 2_000_000_000, 1200)
        self.archive.add(SPEED, origin + 6_000_000_000, 1800)
        self.poll(origin + 40 * 10**9)
        self.archive.add(SPEED, origin + 4_000_000_000, 1500)    # archived late, inside the lookback
        s = self.poll(origin + 45 * 10**9)
        self.assertEqual(s.stored, 1)
        self.assertIn(("speed", "out_of_order", "1500"), self.reasons(plan))

    def test_quality_corrections_and_unreadable_values(self):
        plan, origin = self.acquisition()
        self.archive.add(SPEED, origin + 2_000_000_000, 1200)
        self.archive.add(SPEED, origin + 4_000_000_000, 1300, status=INVALID)      # invalid: ends the state
        self.archive.add(SPEED, origin + 6_000_000_000, 1400.5)                    # not an int
        self.archive.add(SPEED, origin + 8_000_000_000, 1500, corr=1550)           # corrected later in WinCC OA
        self.finish(plan)
        s = self.poll(origin + 60 * 10**9)
        self.assertEqual((s.stored, s.corrected, s.unconvertible), (4, 1, 1))
        self.assertEqual([r[1] for r in self.reasons(plan)], [None, "bad_quality", "bad_quality", None])
        self.assertEqual([r[1] for r in self.ctx(plan)], [1200, 1500])


    def test_the_command_reads_and_derives_once(self):
        from morlet_winccoa.__main__ import _nga
        plan, origin = self.acquisition()
        self.archive.add(SPEED, origin - 1_000_000_000, 1800)
        self.finish(plan)
        cfg = cfgmod.with_changes(self.cfg, nga=dataclasses.replace(self.cfg.nga, settle_s=0))
        self.assertEqual(_nga(cfg, once=True), 0)
        self.assertEqual(self.ctx(plan), [("speed", 1800, *samples(0, plan.end_ns))])


class Refusals(Base):
    def test_a_wrong_time_unit_is_refused(self):
        _, origin = self.acquisition()
        self.archive.add(SPEED, origin, 1800)
        nga.check_time_unit(self.ro, self.cfg)
        for unit in ("ns", "ms"):
            with self.assertRaises(nga.NgaError):
                nga.check_time_unit(self.ro, cfgmod.with_changes(self.cfg, nga=dataclasses.replace(self.cfg.nga,
                                                                                                    ts_unit=unit)))

    def test_the_archive_connection_is_read_only(self):
        with self.assertRaises(psycopg.errors.ReadOnlySqlTransaction):
            self.ro.execute("CREATE TEMP TABLE t (x int)")

    def test_no_dsn_no_read(self):
        os.environ.pop(self.archive.env_var)
        with self.assertRaises(nga.NgaError):
            nga.connect_archive(self.cfg)

    def test_configuration_is_checked(self):
        for bad in ({"ts_unit": "minutes"}, {"ts_unit": 0}, {"view": "x; drop"}, {"name": "a b"},
                    {"lookback_s": float("inf")}, {"settle_s": float("nan")}, {"max_rows_per_poll": 2.5},
                    {"statement_timeout_ms": 10.5}):
            with self.assertRaises(cfgmod.ConfigError):
                cfgmod.with_changes(self.cfg, nga=dataclasses.replace(self.cfg.nga, **bad))
        with self.assertRaises(cfgmod.ConfigError):
            cfgmod.with_changes(self.cfg, datapoints=(cfgmod.Datapoint(SPEED, "rig-1", "speed", value_type="dyn"),))


class WithoutMask(Base):
    mask = 0

    def test_without_a_mask_values_need_accept_missing_quality(self):
        plan, origin = self.acquisition()
        self.archive.add(SPEED, origin + 2_000_000_000, 1200)
        self.archive.add(SPEED, origin + 6_000_000_000, 1300)
        self.finish(plan)
        self.poll(origin + 60 * 10**9)
        self.assertEqual(self.ctx(plan), [])
        self.assertEqual({r[1] for r in self.reasons(plan)}, {"bad_quality"})


if __name__ == "__main__":
    unittest.main()
