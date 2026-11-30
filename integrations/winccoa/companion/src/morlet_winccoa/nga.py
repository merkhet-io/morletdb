# Copyright 2026 MorletDB contributors. Licensed under the Apache License, Version 2.0 (LICENSE).
# SPDX-License-Identifier: Apache-2.0
"""The archive source (#668): datapoint values read from WinCC OA's NextGen Archiver (NGA) database.

Instead of the adapter sending observations from inside WinCC OA, the companion reads the values the NGA already
archived, through a read-only connection, and stores them as observations of the session `nga:<name>`. The existing
derivation (derive.py) turns them into context, with all its rules.

Only the documented interface is used: the view `view_events` (the union of the online, current and restored event
segments) with `element_name`, `ts`, `value_number`, `value_string`, `status` and the correction columns
`corrvalue_number` / `corrvalue_string`. WinCC OA documents neither the unit of `ts` nor the meaning of the `status`
bits, so both come from the configuration ([nga] ts_unit, invalid_status_mask), and the newest archived time must be
plausible in the configured unit or nothing is read.

Per acquisition of a configured machine:

- The last value archived at or before the acquisition's origin becomes a `snapshot` at the origin (once, at the
  first read of the acquisition). An element with nothing archived before the origin has no state until its first
  change: missing, not assumed.
- Every value archived after the origin, up to the acquisition's end (`acquisition_end`) or `now - settle_s`,
  becomes a `change`.
- A `heartbeat` records how far the archive was read ("read through"). Its clock estimate is only the declared
  `clock.daq_bound_ms`: the bound between WinCC OA's source clock and the DAQ clock is declared by the operator,
  never measured here. It is written before the values of a read, so they are derived under it.
- Every read re-reads the `lookback_s` before the last heartbeat in full, then reads at most one page
  (`max_rows_per_poll`) forward. A value already stored identically is skipped; the same element, time and kind with
  another value is never overwritten, it is counted as a conflict. A value that arrives after a later one was derived
  is stored, and the derivation records it as `out_of_order` (or `rejected` when it falls inside a state already
  closed). A finished acquisition is re-read until `lookback_s` after its end has settled; values archived later than
  that are not seen. The end closes the last state only once the archive was read through it (derive.py).
- When an element's last archived time before the origin holds several different values, no snapshot is stored and
  a conflict is counted: its state at the origin is unknown.
- A value WinCC OA marks as corrected (`corrvalue_*` set) is stored as originally archived and counted.
- A value that cannot be read as the configured type is stored with quality `unreadable`: it ends the previous state
  and starts none.
"""
from __future__ import annotations

import datetime as dt
import hashlib
import json
import logging
import math
import os
import time
from dataclasses import dataclass, field

import psycopg
from psycopg import sql
from psycopg.types.json import Jsonb

from .config import Asset, Config, Datapoint
from .observations import Observation, parse_observation

log = logging.getLogger("morlet_winccoa.nga")
EARLIEST_NS = 946_684_800 * 10**9        # 2000-01-01: an archived time before it means a wrong ts_unit
FUTURE_NS = 86_400 * 10**9               # a day ahead: the same
MAX_SAFE_INT = (1 << 53) - 1


class NgaError(RuntimeError):
    """The archive cannot be read safely (no DSN, implausible time unit, too many rows at one time)."""


@dataclass
class PollSummary:
    acquisitions: int = 0
    stored: int = 0
    unchanged: int = 0
    conflicts: int = 0
    corrected: int = 0
    unconvertible: int = 0
    complete: int = 0
    touched: list[tuple[str, str]] = field(default_factory=list)


def session(cfg: Config) -> str:
    return "nga:" + cfg.nga.name


def connect_archive(cfg: Config) -> psycopg.Connection:
    """A read-only connection to the archive database; its DSN comes from the environment, never from a file."""
    dsn = os.environ.get(cfg.nga.dsn_env, "")
    if not dsn:
        raise NgaError(f"the archive DSN is not set: export {cfg.nga.dsn_env}")
    return psycopg.connect(dsn, autocommit=True, connect_timeout=cfg.limits.connect_timeout_s,
                           options=f"-c default_transaction_read_only=on "
                                   f"-c statement_timeout={int(cfg.nga.statement_timeout_ms)}")


def _view(cfg: Config) -> sql.Composable:
    return sql.Identifier(*cfg.nga.view.split("."))


def check_time_unit(archive: psycopg.Connection, cfg: Config, now_ns: int | None = None) -> int | None:
    """The newest archived time of the configured elements in ns; NgaError when it is implausible in ts_unit."""
    now_ns = time.time_ns() if now_ns is None else now_ns
    newest = archive.execute(sql.SQL("SELECT max(ts) FROM {} WHERE element_name = ANY(%s)").format(_view(cfg)),
                             ([d.element for d in cfg.datapoints],)).fetchone()[0]
    if newest is None:
        return None
    ns = int(newest) * cfg.nga.ts_factor
    if not EARLIEST_NS <= ns <= now_ns + FUTURE_NS:
        when = dt.datetime.fromtimestamp(ns / 1e9, dt.timezone.utc).isoformat() if -1e19 < ns < 1e19 else "?"
        raise NgaError(f"the newest archived ts {newest} read as {cfg.nga.ts_unit} is {when}: "
                       "nga.ts_unit does not match the archive")
    return ns


def convert(dp: Datapoint, value_number, value_string) -> tuple[str, str] | None:
    """(value_type, value_text) of an archived value, or None when it is not the configured type."""
    if dp.value_type == "string":
        return ("string", json.dumps(value_string, ensure_ascii=False)) if isinstance(value_string, str) else None
    if value_number is None:
        return None
    x = float(value_number)
    if dp.value_type == "float":
        if math.isnan(x):
            return "float", "NaN"
        if math.isinf(x):
            return "float", "Infinity" if x > 0 else "-Infinity"
        return "float", repr(x)
    if dp.value_type == "bool":
        return ("bool", "true" if x == 1 else "false") if x in (0, 1) else None
    if math.isfinite(x) and x == int(x) and abs(x) <= MAX_SAFE_INT:
        return "int", str(int(x))
    return None


def _acquisitions(conn: psycopg.Connection, cfg: Config, asset: Asset) -> list[tuple[str, int, int | None]]:
    s, t = asset.collection.split(".", 1)
    return [(a, int(o), None if e is None else int(e)) for a, o, e in conn.execute(sql.SQL(
        "SELECT a.acquisition_id, (extract(epoch FROM a.origin_utc) * 1000000000)::bigint, e.end_ns FROM {acq} a "
        "LEFT JOIN {end} e ON e.collection = %s AND e.acquisition_id = a.acquisition_id "
        "WHERE a.machine = %s AND a.origin_utc IS NOT NULL ORDER BY a.origin_utc, a.acquisition_id").format(
        acq=sql.Identifier(s, t + "_acq"), end=sql.Identifier(cfg.schema, "acquisition_end")),
        (asset.collection, asset.machine)).fetchall()]


def _digest(kind: str, dpe: str, source_ns: int, value_type: str, value_text: str, status) -> str:
    canonical = json.dumps([kind, dpe, str(source_ns), value_type, value_text, None if status is None else str(status)],
                           separators=(",", ":"), ensure_ascii=False)
    return hashlib.sha256(canonical.encode()).hexdigest()


def _final_digest(end_ns: int) -> str:
    """The digest of the heartbeat that marks an acquisition's final read (#673). A heartbeat written while the
    acquisition was open can lie past its later end, so completion is recognised by this digest, not by a time."""
    return _digest("final-read", "", end_ns, "", "", None)


def _insert(conn, cfg: Config, sess: str, o: Observation, received_ns: int) -> None:
    conn.execute(sql.SQL(
        "INSERT INTO {} (collection, acquisition_id, asset, dpe, key, value_json, value_text, value_type, source_ns, "
        "source_status, quality, quality_status, observed_ns, received_ns, rtt_ns, kind, adapter_session, seq, digest) "
        "VALUES (%s,%s,%s,%s,%s,%s,%s,%s,%s,%s,%s,%s,%s,%s,%s,%s,%s,%s,%s)").format(
        sql.Identifier(cfg.schema, "observation")),
        (o.collection, o.acquisition_id, o.asset, o.dpe, o.key, None if o.value_json is None else Jsonb(o.value_json),
         o.value_text, o.value_type, o.source_ns, o.source_status, None if o.quality is None else Jsonb(o.quality),
         o.quality_status, o.observed_ns, received_ns, o.rtt_ns, o.kind, sess, o.seq, o.digest))


def _rows(archive, cfg: Config, elements: list[str], lo_ns: int, hi_ns: int, limit: int) -> list[tuple]:
    """Archived values with lo_ns < ts <= hi_ns (in ns), in a deterministic order, at most `limit`."""
    f = cfg.nga.ts_factor
    rows = archive.execute(sql.SQL(
        "SELECT element_name, ts, value_number, value_string, status, corrvalue_number, corrvalue_string FROM {} "
        "WHERE element_name = ANY(%s) AND ts > %s AND ts <= %s "
        "ORDER BY ts, element_name, value_number, value_string, status LIMIT %s").format(_view(cfg)),
        (elements, lo_ns // f, hi_ns // f, limit)).fetchall()
    return [r for r in rows if lo_ns < int(r[1]) * f <= hi_ns]


def _read_all(archive, cfg: Config, elements: list[str], lo_ns: int, hi_ns: int) -> list[tuple]:
    """Every archived value with lo_ns < ts <= hi_ns, read in pages of max_rows_per_poll (the lookback re-read)."""
    limit, f, out = cfg.nga.max_rows_per_poll, cfg.nga.ts_factor, []
    while True:
        rows = _rows(archive, cfg, elements, lo_ns, hi_ns, limit + 1)
        if len(rows) <= limit:
            return out + rows
        cut = int(rows[limit][1]) * f
        page = [r for r in rows if int(r[1]) * f < cut]
        if not page:
            raise NgaError(f"more than {limit} archived values at one time ({cut} ns); raise nga.max_rows_per_poll")
        out += page
        lo_ns = cut - 1


def _snapshots(archive, cfg: Config, elements: list[str], origin_ns: int) -> tuple[list[tuple], list[str]]:
    """The last value of each element archived at or before the origin, and the elements whose last time holds
    several different values (no snapshot: their state at the origin is unknown)."""
    rows = archive.execute(sql.SQL(
        "SELECT v.element_name, v.ts, v.value_number, v.value_string, v.status, v.corrvalue_number, "
        "v.corrvalue_string FROM {view} v WHERE v.element_name = ANY(%s) AND v.ts = (SELECT max(w.ts) FROM {view} w "
        "WHERE w.element_name = v.element_name AND w.ts <= %s) ORDER BY v.element_name").format(view=_view(cfg)),
        (elements, origin_ns // cfg.nga.ts_factor)).fetchall()
    by: dict[str, list[tuple]] = {}
    for r in rows:
        by.setdefault(r[0], []).append(r)
    snaps, ambiguous = [], []
    for element, rs in sorted(by.items()):
        if len({(r[2], r[3], r[4]) for r in rs}) > 1:
            ambiguous.append(element)
        else:
            snaps.append(rs[0])
    return snaps, ambiguous


def poll(conn: psycopg.Connection, archive: psycopg.Connection, cfg: Config, now_ns: int | None = None) -> PollSummary:
    """Read every acquisition of the configured machines that is not complete yet. `conn` (MorletDB, the companion
    role) must be in autocommit mode: each acquisition is stored in its own transaction."""
    nga = cfg.nga
    now_ns = time.time_ns() if now_ns is None else now_ns
    settled = now_ns - int(nga.settle_s * 1e9)
    sess = session(cfg)
    out = PollSummary()
    by_element = {d.element: d for d in cfg.datapoints}
    obs_t = sql.Identifier(cfg.schema, "observation")
    for asset in cfg.assets:
        dps = [d for d in cfg.datapoints if d.asset == asset.name]
        if not dps:
            continue
        elements = [d.element for d in dps]
        for acq, origin, end_rel in _acquisitions(conn, cfg, asset):
            if origin > settled:
                continue                                   # not started in settled time yet
            end_abs = None if end_rel is None else origin + end_rel
            with conn.transaction():
                conn.execute("SELECT pg_advisory_xact_lock(hashtextextended('morlet-winccoa-session/' || %s, 0))",
                             (sess,))
                progress = conn.execute(sql.SQL(
                    "SELECT max(observed_ns) FROM {} WHERE adapter_session = %s AND collection = %s "
                    "AND acquisition_id = %s AND kind = 'heartbeat'").format(obs_t),
                    (sess, asset.collection, acq)).fetchone()[0]
                lookback = int(nga.lookback_s * 1e9)
                # Complete only after the final read: it ran once the late-row window had passed and wrote a heartbeat
                # with the final-read digest in the same transaction as what it stored (#673).
                if end_abs is not None and conn.execute(sql.SQL(
                        "SELECT EXISTS (SELECT 1 FROM {} WHERE adapter_session = %s AND collection = %s "
                        "AND acquisition_id = %s AND kind = 'heartbeat' AND digest = %s)").format(obs_t),
                        (sess, asset.collection, acq, _final_digest(end_abs))).fetchone()[0]:
                    out.complete += 1
                    continue
                out.acquisitions += 1
                through = settled if end_abs is None else min(settled, end_abs - 1)   # changes: ts < end
                rows = []
                if progress is not None:                   # re-read the lookback window in full, page by page
                    progress = int(progress)
                    # Read while open, progress can lie past the end recorded later: the window ends at the end then.
                    anchor = progress if end_abs is None else min(progress, end_abs)
                    rows = _read_all(archive, cfg, elements, max(origin, anchor - lookback), min(progress, through))
                start = origin if progress is None else progress
                if through > start:                        # then at most one page forward
                    fwd = _rows(archive, cfg, elements, start, through, nga.max_rows_per_poll + 1)
                    if len(fwd) > nga.max_rows_per_poll:
                        cut = int(fwd[nga.max_rows_per_poll][1]) * nga.ts_factor
                        fwd = [r for r in fwd if int(r[1]) * nga.ts_factor < cut]
                        if not fwd:
                            raise NgaError(f"more than {nga.max_rows_per_poll} archived values at one time "
                                           f"({cut} ns); raise nga.max_rows_per_poll")
                        through = cut - 1
                    rows += fwd
                snaps = []
                if progress is None:
                    snaps, ambiguous = _snapshots(archive, cfg, elements, origin)
                    for element in ambiguous:
                        out.conflicts += 1
                        log.warning("%s has several different values at its last archived time before the origin of "
                                    "%s; no state at the origin is recorded", element, acq)
                items = [("snapshot", r) for r in snaps] + [("change", r) for r in rows]
                existing = {}
                if items:
                    for dpe, kind, source_ns, digest in conn.execute(sql.SQL(
                            "SELECT dpe, kind, source_ns, digest FROM {} WHERE adapter_session = %s AND collection = %s "
                            "AND acquisition_id = %s AND kind IN ('change','snapshot') AND source_ns >= %s").format(
                            obs_t), (sess, asset.collection, acq,
                                     min(int(r[1]) * nga.ts_factor for _, r in items))).fetchall():
                        existing[(dpe, kind, int(source_ns))] = digest
                pending: list[tuple[dict, str]] = []
                for kind, (element, ts, number, string, status, corr_n, corr_s) in items:
                    dp = by_element[element]
                    source_ns = int(ts) * nga.ts_factor
                    if corr_n is not None or corr_s is not None:
                        out.corrected += 1
                        log.warning("%s at %s ns was corrected in WinCC OA; the originally archived value is used",
                                    element, source_ns)
                    value = convert(dp, number, string)
                    raw = {"kind": kind, "acquisition": acq, "dpe": dp.dpe, "source_ns": str(source_ns),
                           "observed_ns": str(origin if kind == "snapshot" else source_ns)}
                    if value is None:
                        out.unconvertible += 1
                        log.warning("%s at %s ns is not a %s; stored as unreadable", element, source_ns,
                                    dp.value_type)
                        raw.update(value_type="json", value_text="null", quality_status="unreadable")
                    else:
                        raw.update(value_type=value[0], value_text=value[1])
                        if nga.invalid_status_mask and status is not None:
                            raw["quality"] = {"status": str(status),
                                              "good": (int(status) & nga.invalid_status_mask) == 0}
                    digest = _digest(kind, dp.dpe, source_ns, raw["value_type"], raw["value_text"], status)
                    prev = existing.get((dp.dpe, kind, source_ns))
                    if prev == digest:
                        out.unchanged += 1
                        continue
                    if prev is not None:
                        out.conflicts += 1
                        log.warning("%s at %s ns (%s) differs from the value stored before; the stored one stays",
                                    element, source_ns, kind)
                        continue
                    existing[(dp.dpe, kind, source_ns)] = digest
                    pending.append((raw, digest))
                at_end = end_abs is not None and through >= end_abs - 1
                final = at_end and settled - lookback >= end_abs     # this read covered the whole late-row window
                done_before = end_abs is not None and progress is not None and progress >= end_abs
                due = (progress is None or pending or final or (at_end and not done_before)
                       or (not done_before and through - progress >= int(nga.checkpoint_s * 1e9)))
                if not due:
                    continue
                seq = conn.execute(sql.SQL("SELECT coalesce(max(seq), -1) + 1 FROM {} WHERE adapter_session = %s")
                                   .format(obs_t), (sess,)).fetchone()[0]
                mark = end_abs if at_end else through
                hb = parse_observation(cfg, {"seq": seq, "kind": "heartbeat", "acquisition": acq,
                                             "asset": asset.name, "observed_ns": str(mark), "rtt_ns": "0"})
                hb.digest = _final_digest(end_abs) if final else _digest("heartbeat", "", mark, "", "", None)
                _insert(conn, cfg, sess, hb, mark)
                for raw, digest in pending:
                    seq += 1
                    o = parse_observation(cfg, dict(raw, seq=seq))
                    o.digest = digest
                    _insert(conn, cfg, sess, o, now_ns)
                    out.stored += 1
                if pending:
                    out.touched.append((asset.collection, acq))
    return out
