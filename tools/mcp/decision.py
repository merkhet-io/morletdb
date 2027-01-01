"""Decision state: what a fast decision model ("System 1") needs to know about one context segment (#328).

`decision_state(conn, collection, segment_id)` returns compact JSON about one segment; `decision_states` returns
the states of several segments at once, for example all channels of one cut, which is how a System 1 worker
should call it (#403):
- the segment and its context (occurrence identifiers such as run or part numbers only on request, so a model
  cannot decide from them);
- per value, the deviation from the same-context history (as morlet_compare_to_history computes it);
- a summary score (as morlet_compare_summary's score and top value; its quantile on request);
- the nearest earlier cases with their labels (as morlet_history_neighbors ranks them);
- optionally the drift from the asset's own reference segments, and labelled earlier cases as examples.

The history of all requested segments that share a context is read in one query, and medians, quantiles and
distances are computed here with the same rules as the SQL functions (PostgreSQL's percentile_cont, the same
floors, filters and order); tools/mcp/test_decision_db.py checks them against those functions. Reading the
history once per cut instead of three SQL calls per channel, and leaving out the pooled spreads the state does not
use, is what makes a decision fast on a small device: the SQL path re-reads the collection for every channel.

It only reads. The MCP server exposes it as the tool `decision_state`; a System 1 worker calls it directly, for
example after a commit notification, and sends the result as the model's state. Every number traces back to stored
samples: `segment` names the recording and sample range, each neighbour and example names its own.
"""
from __future__ import annotations

import bisect
import hashlib
import json
import math
import uuid
import weakref
from typing import Any, Iterable, Mapping

import numpy as np

STATE_VERSION = 4
SUMMARY_VALUES = ("duration_s", "std", "crest", "kurtosis")   # morlet_compare_summary's default score values


def _num(x, digits=6):
    """Round for a compact state; None and non-finite values become None."""
    if x is None:
        return None
    x = float(x)
    if not math.isfinite(x):
        return None
    return float(f"{x:.{digits}g}")


def _median(xs):
    """PostgreSQL's percentile_cont(0.5) over the non-NULL values: lo + 0.5 * (hi - lo) of the middle pair."""
    return _median_sorted(sorted(x for x in xs if x is not None))


def _median_sorted(v):
    if not v:
        return None
    pos = 0.5 * (len(v) - 1)
    lo, hi = math.floor(pos), math.ceil(pos)
    return v[lo] if lo == hi else v[lo] + (pos - lo) * (v[hi] - v[lo])


IN_CHANNEL_UNITS = ("mean", "std", "rms", "p75", "peak_abs")    # morlet_core::values::IN_CHANNEL_UNITS


def _negligible_floors(level, names):
    """Mirror of morlet_core::values::negligible_floors: 1e-9 x |level| for values in channel units, else 0."""
    f = abs(level) * 1e-9 if math.isfinite(level) else 0.0
    return [f if n in IN_CHANNEL_UNITS else 0.0 for n in names]


RULES_V1, RULES_V2 = "simple-v1", "simple-v2"
QUANTISED_STEPS = 2.0          # simple-v2 (study V2, #387): a median within two steps of a quantised history is zero


def quantised_step(values):
    """Mirror of morlet_core::values::quantised_step: with at least 3 distinct finite values, the smallest gap between
    neighbouring distinct values if every gap is an integer multiple of it (relative tolerance 1e-6, at most 10^6
    steps), else None. Vectorised with numpy; the same float64 operations as the scalar version, so the same answer."""
    a = np.asarray(values, dtype=np.float64).ravel()
    u = np.unique(a[np.isfinite(a)])                      # sorted distinct values (0.0 and -0.0 are one value)
    if len(u) < 3:
        return None
    gaps = np.diff(u)
    gaps = gaps[gaps > 0]
    step = float(gaps.min()) if len(gaps) else 0.0
    if not (math.isfinite(step) and step > 0):
        return None
    m = gaps / step
    if (m > 1e6).any() or (np.abs(m - np.round(m)) > 1e-6 * m).any():   # np.round, like round(), rounds half to even
        return None
    return step


def _value_representation(conn, vals_t):
    """Match morlet_value_representation, including on pre-0.3.23 databases without that helper."""
    centered = conn.execute(
        "SELECT EXISTS(SELECT 1 FROM pg_catalog.pg_constraint "
        "WHERE conrelid=%s::regclass AND contype='c' AND convalidated "
        "AND conname='morlet_values_centered_v1')", (vals_t,)).fetchone()[0]
    return "simple-centered-v1" if centered else "simple-v1"


def value_rules(conn, collection):
    """The collection's value-comparison rules (morlet_value_rules, SQL 0.3.9); simple-v1 on older servers. Whether
    the server has the function is looked up once per connection; the rules themselves on every call, since
    morlet_set_value_rules can change them."""
    try:
        per_conn = _RELATIONS.setdefault(conn, {})
    except TypeError:
        per_conn = {}
    if "has_value_rules" not in per_conn:
        per_conn["has_value_rules"] = conn.execute(
            "SELECT to_regproc('public.morlet_value_rules') IS NOT NULL").fetchone()[0]
    if not per_conn["has_value_rules"]:
        return RULES_V1
    return conn.execute("SELECT public.morlet_value_rules(%s::regclass)", (collection,)).fetchone()[0]


def label_glossary(conn, collection):
    """The collection's label definitions (morlet_label_definitions, SQL 0.3.9; empty on older servers):
    {label: {"definition", "unit", "source"}}."""
    try:
        per_conn = _RELATIONS.setdefault(conn, {})
    except TypeError:
        per_conn = {}
    if "has_glossary" not in per_conn:
        per_conn["has_glossary"] = conn.execute(
            "SELECT to_regproc('public.morlet_label_definitions') IS NOT NULL").fetchone()[0]
    if not per_conn["has_glossary"]:
        return {}
    return {lab: {"definition": d, "unit": u or None, "source": src or None} for lab, d, u, src in conn.execute(
        "SELECT label, definition, unit, source FROM public.morlet_label_definitions(%s::regclass)", (collection,))}


class _History:
    """The history of one segment: its rows and their values as a matrix (NULL as NaN), medians computed once."""

    def __init__(self, rows, width):
        self.rows = rows
        try:                                              # no NULL value: the fast path
            self.V = np.array([r[4] for r in rows], dtype=np.float64).reshape(len(rows), width)
        except (TypeError, ValueError):
            self.V = np.array([[np.nan if v is None else v for v in r[4]] for r in rows], dtype=np.float64
                              ).reshape(len(rows), width)
        self._med = {}
        self.floors = None                                # the comparison floors, computed once per history

    def med(self, i):
        """PostgreSQL's percentile_cont(0.5) over the non-NULL values of column i."""
        if i not in self._med:
            col = np.sort(self.V[:, i])                   # NaN (NULL) sorts last and is dropped
            self._med[i] = _median_sorted(col[:np.count_nonzero(~np.isnan(col))].tolist())
        return self._med[i]

    def without(self, exclude):                           # the history's label exclusion
        if not exclude:
            return self
        return _History([r for r in self.rows if not any(lab in exclude for _lid, lab in r[5])], self.V.shape[1])


def _jcanon(v):
    """A hashable form of a decoded JSON value: equal exactly when jsonb equality holds (numbers compare as numbers,
    as Python's int and float do; true is not 1; object keys unordered, array order kept)."""
    if isinstance(v, bool):
        return ("b", v)
    if isinstance(v, (int, float)):
        return ("n", v)
    if isinstance(v, str):
        return ("s", v)
    if v is None:
        return ("z",)
    if isinstance(v, list):
        return ("a", tuple(_jcanon(x) for x in v))
    return ("o", tuple(sorted((k, _jcanon(x)) for k, x in v.items())))


def _jcontains(a, b):
    """jsonb's a @> b for decoded JSON values below the top level (a scalar never contains an array or object)."""
    if isinstance(a, dict) and isinstance(b, dict):
        return all(k in a and _jcontains(a[k], v) for k, v in b.items())
    if isinstance(a, list) and isinstance(b, list):
        return all(any(_jcontains(x, y) for x in a) for y in b)
    return not isinstance(a, (dict, list)) and not isinstance(b, (dict, list)) and _jcanon(a) == _jcanon(b)


class _Pool:
    """One collection's history pool: current segments with segment values, active labels, and indexes."""

    def __init__(self, top, rows, labels):
        self.top, self.labels = top, labels               # top: the highest segment id seen when last checked
        self.segs, self.pending, self.valued_elsewhere = {}, set(), 0
        self.index: dict[tuple, set] = {}                 # (key, canonical scalar value) -> segment ids
        self.bucket: dict[tuple, set] = {}                # (rate, channel, unit, canonical spec) -> segment ids
        self.occ, self.memo = {}, {}                      # memo: (bucket, canonical match) -> rows in id order
        self.add(rows)
        self.digest = self.digests()

    def digests(self):
        """The digests of the rows this pool holds, computed as HistoryCache._visible computes them in SQL: the ids
        of the current segments in id order, each marked v (with segment values) or p (still without), and the ids
        of the active labels in id order."""
        segs = sorted([(sid, "v") for sid in self.segs] + [(sid, "p") for sid in self.pending])
        labels = sorted(lid for ls in self.labels.values() for lid, *_ in ls)
        return (hashlib.sha256(",".join(f"{sid}{f}" for sid, f in segs).encode()).hexdigest(),
                hashlib.sha256(",".join(map(str, labels)).encode()).hexdigest())

    def add(self, rows):
        """Rows fetched in segment id order; returns False when one of them requires a reload (a known segment
        went stale)."""
        for r in rows:
            sid = r[0]
            if r[7]:                                      # stale
                if sid in self.segs:
                    return False
                self.pending.discard(sid)
                self.valued_elsewhere += r[8] is not None
            elif r[8] is None:
                self.pending.add(sid)
            elif sid not in self.segs:
                self.pending.discard(sid)
                self.segs[sid] = r
                bkey = (r[9], r[10], r[11], _jcanon(r[6]))
                self.bucket.setdefault(bkey, set()).add(sid)
                for k, v in r[4].items():
                    if not isinstance(v, (dict, list)):
                        self.index.setdefault((k, _jcanon(v)), set()).add(sid)
                self.occ[sid] = _jcanon(r[5])
                for (mb, mk), (m, rows_) in self.memo.items():
                    if mb == bkey and _jcontains(r[4], m):
                        row = self._row(sid)
                        if rows_ and rows_[-1][0] > sid:  # a late value for an older segment: keep id order
                            bisect.insort(rows_, row)       # ordered by segment id (unique)
                        else:
                            rows_.append(row)
        return True

    def _row(self, sid):
        (_, rid, start, end_, _ctx, _occ, _spec, _st, vals, *_r) = self.segs[sid]
        labels = tuple((lid, lab) for lid, a, b, lab in self.labels.get(rid, ()) if a < end_ and start < b)
        return (sid, rid, start, end_, vals, labels, self.occ[sid])

    def group(self, bkey, m):
        mk = _jcanon(m)
        hit = self.memo.get((bkey, mk))
        if hit is None:
            cand = self.bucket.get(bkey, set())
            for k, v in m.items():
                if not isinstance(v, (dict, list)):
                    cand = cand & self.index.get((k, _jcanon(v)), set())
            nested = {k: v for k, v in m.items() if isinstance(v, (dict, list))}
            rows = [self._row(sid) for sid in sorted(cand) if not nested or _jcontains(self.segs[sid][4], nested)]
            hit = self.memo[(bkey, mk)] = (m, rows)
        return hit[1]


class HistoryCache:
    """Keeps each collection's history pool (current context segments with segment values, and active labels) in
    memory between calls of decision_states(..., history_cache=...), for a process that decides cut after cut (#403).

    A pool is only ever used for the rows the current caller can read (#494). What a caller can read depends on its
    role, on row security policies (which may read session settings such as current_setting), and on column
    privileges, and all of them can change on the same connection between two calls. So every call first reads,
    under the caller's own privileges and in the same snapshot as any new rows, a digest of exactly the rows the
    uncached history query would see: the ids of the current segments whose recording is visible, each marked with
    whether its segment values are visible, and the ids of the active labels. That query names every column the
    history query reads, so a caller who may not read one gets the same error as without the cache. The pool is
    used only if its own digest (of the rows it holds) equals the caller's; otherwise new segments, and values built
    since for segments still waiting for them, are fetched alone and added, labels are reloaded if theirs differ,
    and if the digest still differs the pool is reloaded. Row security filters rows but does not change them, and
    pg_morlet only inserts values, inserts or marks segments stale, and inserts or retracts labels, so equal
    digests mean the same rows with the same content: the states are the same as without the cache, for every
    caller; rows are visited in segment id order. Direct UPDATEs of the context tables bypass the digest: call
    clear() after such maintenance. Pools are kept per database and relation; the cache is not thread-safe."""

    def __init__(self):
        self._pools: dict[tuple, _Pool] = {}

    def clear(self):
        self._pools.clear()

    @staticmethod
    def _visible(conn, collection, seg_t, vals_t, labels_t, rep):
        """The pool's key, the highest visible segment id, and the digests of the rows the caller can read (as
        _Pool.digests computes them). The always-true ROW(...) IS NULL OR true terms name the columns the history
        query reads, so that PostgreSQL checks the caller's privilege on each of them."""
        hexdigest = "encode(sha256(convert_to(coalesce(string_agg({}, ',' ORDER BY {}), ''), 'UTF8')), 'hex')"
        seg = "s.segment_id::text || CASE WHEN v.segment_id IS NULL THEN 'p' ELSE 'v' END"
        row = conn.execute(
            f"SELECT current_database(), %s::regclass::oid, %s::regclass::oid, %s::regclass::oid, "
            f"%s::regclass::oid, (SELECT coalesce(max(segment_id), 0) FROM {seg_t}), "
            f"(SELECT {hexdigest.format(seg, 's.segment_id')} "
            f"FROM {seg_t} s JOIN {collection} r ON r.recording_id = s.recording_id "
            f"LEFT JOIN {vals_t} v ON v.segment_id = s.segment_id AND v.representation = %s "
            f"WHERE NOT s.stale AND (ROW(s.start_sample, s.end_sample, s.context, s.occurrence, s.spec, v.vals, "
            f"r.sample_rate_hz, r.channel, r.unit) IS NULL OR true)), "
            f"(SELECT {hexdigest.format('label_id::text', 'label_id')} FROM {labels_t} WHERE NOT retracted "
            f"AND (ROW(recording_id, start_sample, end_sample, label) IS NULL OR true))",
            (collection, seg_t, vals_t, labels_t, rep)).fetchone()
        return (*row[:5], rep), row[5], (row[6], row[7])

    @staticmethod
    def _fetch(conn, collection, seg_t, vals_t, rep, after, extra):
        return conn.execute(
            f"SELECT s.segment_id, s.recording_id, s.start_sample, s.end_sample, s.context, s.occurrence, s.spec, "
            f"s.stale, v.vals, r.sample_rate_hz, r.channel, r.unit FROM {seg_t} s "
            f"JOIN {collection} r ON r.recording_id = s.recording_id "
            f"LEFT JOIN {vals_t} v ON v.segment_id = s.segment_id AND v.representation = %s "
            f"WHERE s.segment_id > %s OR s.segment_id = ANY(%s) ORDER BY s.segment_id", (rep, after, list(extra)),
            binary=True).fetchall()

    @staticmethod
    def _labels(conn, labels_t):
        out: dict[str, list] = {}
        for lid, rid, a, b, lab in conn.execute(f"SELECT label_id, recording_id, start_sample, end_sample, label "
                                                f"FROM {labels_t} WHERE NOT retracted ORDER BY label_id"):
            out.setdefault(rid, []).append((lid, a, b, lab))
        return out

    def pool(self, conn, collection, seg_t, vals_t, labels_t, rep=None):
        """The collection's pool as the caller can read it now, brought up to date in one snapshot."""
        own_tx = conn.autocommit and not conn.info.transaction_status
        with conn.transaction():
            if own_tx:
                conn.execute("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            if rep is None:
                rep = _value_representation(conn, vals_t)
            key, top, digest = self._visible(conn, collection, seg_t, vals_t, labels_t, rep)
            p = self._pools.get(key)
            if p is not None and p.digest == digest:
                return p
            if p is not None:
                if p.digest[1] != digest[1]:              # labels differ: reload them; the rows carry them
                    p.labels, p.memo = self._labels(conn, labels_t), {}
                if p.add(self._fetch(conn, collection, seg_t, vals_t, rep, p.top, p.pending)):
                    p.top, p.digest = top, p.digests()
                    if p.digest == digest:
                        return p
            # a new pool, read under the caller's privileges in this call
            p = self._pools[key] = _Pool(top, self._fetch(conn, collection, seg_t, vals_t, rep, 0, ()),
                                         self._labels(conn, labels_t))
            return p

    @staticmethod
    def history(p, q, m):
        """morlet_history_sql's rows for query segment q and context match m, as histories() builds them."""
        rows = p.group((q["rate"], q["channel"], q["unit"], _jcanon(q["spec"])), m)
        q_occ = None if q["occ"] == {} else _jcanon(q["occ"])
        qid, qrid, qs, qe = q["id"], q["rid"], q["start"], q["end"]
        return [[sid, rid, start, end_, vals, labels] for sid, rid, start, end_, vals, labels, occ in rows
                if sid != qid and not (q_occ is not None and occ == q_occ)
                and not (rid == qrid and start < qe and qs < end_)]

def decision_state(conn, collection: str, segment_id: int, *, baseline: Iterable[int] = (),
                   **options) -> dict[str, Any]:
    """The decision state of one segment of `collection` (a regclass name such as 'public.milling').
    Takes the options of decision_states; baseline is this segment's list of reference segments."""
    return decision_states(conn, collection, [segment_id], baselines={segment_id: list(baseline)}, **options)[0]


def decision_states(conn, collection: str, segment_ids: Iterable[int], *, match_keys: Iterable[str] = (),
                    exclude_labels: Iterable[str] = (), min_history: int = 3, values: Iterable[str] | None = None,
                    neighbors: int = 3, include_occurrence: bool = False, reliable_history: int = 10,
                    summary_quantile: bool = False, baselines: Mapping[int, Iterable[int]] | None = None,
                    examples: int = 0, example_labels: Iterable[str] | None = None,
                    example_match_keys: Iterable[str] | None = None,
                    history_cache: "HistoryCache | None" = None) -> list[dict[str, Any]]:
    """The decision states of several segments of `collection`, in the order given.

    match_keys: context keys the history must share (empty: all of the segment's context keys).
    exclude_labels: history segments overlapping these labels are left out (for example known-bad parts).
    values: the segment value names to report (default: all); the summary score uses pg_morlet's defaults.
    neighbors: how many nearest earlier cases to include (0: none).
    reliable_history: below this many history segments the state says so (history.small, history.note): with few
    earlier segments one unusual segment, or a short transient in this one, can dominate the deviations.
    baselines: per segment id, the segment ids of this asset's own reference segments, such as a tool's first cuts
    after it was changed. The state then also reports each value's deviation from their median (own_baseline):
    wear shows as a drift away from the tool's own start, which a comparison with other tools can miss.
    examples: how many labelled cases to include as worked examples (examples): the nearest segments that carry a
    label (decision labels "s1:..." do not count), with their labels, notes and values, so a model can see what
    labelled cases looked like. The whole history is searched for them, so an example is missing only if no
    labelled case exists, and then examples_note says so (#404). Unlike the history, examples may come from
    segments that exclude_labels keeps out of the history (for example known worn tools). example_labels limits
    which labels count. example_match_keys: the context keys examples must share (default match_keys); fewer keys
    widen the search, for example to other tools of the same process when this tool has no labelled cuts yet.
    summary_quantile: also compute the summary score's quantile within the history (morlet_compare_summary, one
    SQL call per segment; it reads the history again and costs more than the rest of the state).
    history_cache: a HistoryCache kept by a process that decides cut after cut: the history is then read from memory,
    with only new segments fetched, instead of one history query per call (#403). Same states, also when the
    caller's role or row security scope changes between calls: the cache is checked against the rows the caller can
    read on every call (#494).
    """
    ids = [int(s) for s in segment_ids]
    match_keys, exclude_list = list(match_keys), list(dict.fromkeys(exclude_labels))
    exclude_labels = set(exclude_list)
    ex_keys = match_keys if example_match_keys is None else list(example_match_keys)
    wanted_ex = None if example_labels is None else set(example_labels)
    wanted = None if values is None else set(values)
    baselines = {int(k): [int(b) for b in v if int(b) != int(k)] for k, v in (baselines or {}).items()}
    seg_t, vals_t, labels_t, names = _relations(conn, collection)
    rep = _value_representation(conn, vals_t)
    rms_i = names.index("rms")
    score_i = [i for i, n in enumerate(names) if n in SUMMARY_VALUES]

    queries = {r[0]: dict(zip(("id", "rid", "start", "end", "context", "occ", "stale", "vals", "rate", "channel",
                               "unit", "spec"), r)) for r in conn.execute(
        f"SELECT s.segment_id, s.recording_id, s.start_sample, s.end_sample, s.context, s.occurrence, s.stale, "
        f"v.vals, r.sample_rate_hz, r.channel, r.unit, s.spec FROM {seg_t} s "
        f"LEFT JOIN {vals_t} v ON v.segment_id = s.segment_id AND v.representation = %s "
        f"JOIN {collection} r ON r.recording_id = s.recording_id WHERE s.segment_id = ANY(%s)", (rep, ids))}
    for sid in ids:                                       # morlet_comparable_segment's checks
        q = queries.get(sid)
        if q is None:
            raise ValueError(f"segment {sid} not found in {collection} (or not visible)")
        if q["stale"]:
            raise ValueError(f"segment {sid} is stale; rebuild context segments")
        if q["vals"] is None:
            raise ValueError(f"segment {sid} has no {rep} values (morlet_build_context_values)")

    def match(q, keys):                                   # morlet_context_match
        if not keys:
            return q["context"]
        if any(k not in q["context"] for k in keys):
            raise ValueError(f"match_keys must be keys of the segment context {q['context']}")
        return {k: q["context"][k] for k in keys}

    def histories(keys):
        """Per query segment, its history before label exclusion: morlet_history_sql's filters (population false,
        no metadata filter, no cutoff), evaluated in SQL for all query segments that share a context match in one
        query. Rows are [segment_id, recording_id, start, end, vals, [(label_id, label), ...]]."""
        groups: dict[str, list[int]] = {}
        for sid in ids:
            groups.setdefault(json.dumps(match(queries[sid], keys), sort_keys=True), []).append(sid)
        out: dict[int, list] = {sid: [] for sid in ids}
        if history_cache is not None:                     # from memory (HistoryCache), same rows
            pool = history_cache.pool(conn, collection, seg_t, vals_t, labels_t, rep)
            for sid in ids:
                out[sid] = HistoryCache.history(pool, queries[sid], match(queries[sid], keys))
            return {sid: _History(hs, len(names)) for sid, hs in out.items()}
        for m, qs in groups.items():
            for row in conn.execute(
                    f"WITH h AS (SELECT q.segment_id AS qid, s.segment_id, s.recording_id, s.start_sample, "
                    f"s.end_sample, v.vals FROM {seg_t} q JOIN {collection} qr ON qr.recording_id = q.recording_id "
                    f"JOIN {seg_t} s ON s.context @> %s::jsonb AND NOT s.stale "
                    f"JOIN {collection} r ON r.recording_id = s.recording_id AND r.sample_rate_hz = qr.sample_rate_hz "
                    f"AND r.channel = qr.channel AND r.unit = qr.unit "
                    f"JOIN {vals_t} v ON v.segment_id = s.segment_id AND v.representation = %s "
                    f"WHERE q.segment_id = ANY(%s) AND s.segment_id <> q.segment_id AND (s.spec = q.spec) IS TRUE "
                    f"AND NOT (s.recording_id = q.recording_id AND s.start_sample < q.end_sample "
                    f"AND q.start_sample < s.end_sample) "
                    f"AND (q.occurrence = '{{}}'::jsonb OR s.occurrence <> q.occurrence)), "
                    # active labels per recording, hash-joined once (the labels table has no recording index)
                    f"l AS (SELECT recording_id, array_agg(label_id ORDER BY label_id) AS ids, "
                    f"array_agg(start_sample ORDER BY label_id) AS starts, array_agg(end_sample ORDER BY label_id) "
                    f"AS ends, array_agg(label ORDER BY label_id) AS labels FROM {labels_t} "
                    f"WHERE NOT retracted AND recording_id IN (SELECT recording_id FROM h) GROUP BY recording_id) "
                    f"SELECT h.*, l.ids, l.starts, l.ends, l.labels FROM h LEFT JOIN l USING (recording_id)",
                    (m, rep, qs), binary=True):
                qid, sid_, rid, start, end_, vals, lids, ls, le, labs = row
                labels = () if lids is None else tuple(
                    (lid, lab) for lid, a, b, lab in zip(lids, ls, le, labs) if a < end_ and start < b)
                out[qid].append([sid_, rid, start, end_, vals, labels])
        return {sid: _History(hs, len(names)) for sid, hs in out.items()}

    main = {sid: h.without(exclude_labels) for sid, h in histories(match_keys).items()}
    ex_hist = histories(ex_keys) if examples > 0 else {}
    levels = sorted({h.med(rms_i) for h in [*main.values(), *ex_hist.values()]} - {None})
    floors_of = {lv: _negligible_floors(lv, names) for lv in levels}    # morlet_simple_value_floors, mirrored
    rules = value_rules(conn, collection)

    def floors(hist):                                     # the comparison floors under the collection's rules
        if hist.floors is None:
            base = floors_of.get(hist.med(rms_i)) or [None] * len(names)
            if rules != RULES_V2 or not hist.rows:
                hist.floors = base
            else:
                out = []
                for i, f in enumerate(base):
                    step = None if f is None else quantised_step(hist.V[:, i])
                    out.append(f if f is None or step is None else max(f, QUANTISED_STEPS * step))
                hist.floors = out
        return hist.floors

    def ranked(q, hist, k=None, keep=None):               # morlet_history_neighbors' distance and order
        fl = floors(hist)
        meds = {i: hist.med(i) for i in score_i}
        use = [i for i in score_i if meds[i] is not None and fl[i] is not None and abs(meds[i]) > fl[i]]
        if not use or not hist.rows:
            return []
        qv = np.array([np.nan if q["vals"][i] is None else q["vals"][i] for i in use])
        terms = ((qv - hist.V[:, use]) / np.abs(np.array([meds[i] for i in use]))) ** 2
        valid = ~np.isnan(terms)
        cnt = valid.sum(axis=1)
        total = np.zeros(len(hist.rows))
        for j in range(len(use)):                         # summed in value order, as avg() accumulates
            total = total + np.where(valid[:, j], terms[:, j], 0.0)
        with np.errstate(invalid="ignore", divide="ignore"):
            d = np.sqrt(total / cnt)                      # the same IEEE operations as math.sqrt(t / c)
        none = cnt == 0
        rows = hist.rows
        js = np.arange(len(rows)) if keep is None else np.array([j for j in range(len(rows)) if keep(rows[j])],
                                                                  dtype=np.int64)
        if len(js) == 0:
            return []
        # order: rows with a distance first, by distance, then recording id, then start (as the SQL ORDER BY)
        dk = np.where(none, 0.0, d)[js]
        rk = np.array([rows[j][1] for j in js])
        sk = np.array([rows[j][2] for j in js], dtype=np.int64)
        order = js[np.lexsort((sk, rk, dk, none[js]))]
        if k is not None:
            order = order[:k]
        return [(None if none[j] else float(d[j]), rows[j]) for j in order.tolist()]

    all_base = sorted({b for bs in baselines.values() for b in bs})
    base_rows = {r[0]: {"vals": r[1], "rate": r[2], "channel": r[3], "unit": r[4]} for r in conn.execute(
        f"SELECT s.segment_id, v.vals, r.sample_rate_hz, r.channel, r.unit FROM {seg_t} s "
        f"JOIN {vals_t} v ON v.segment_id = s.segment_id AND v.representation = %s "
        f"JOIN {collection} r ON r.recording_id = s.recording_id WHERE s.segment_id = ANY(%s)",
        (rep, all_base))} if all_base else {}

    states = []
    for sid in ids:
        q = queries[sid]
        hist = main[sid]
        n = len(hist.rows)
        fl = floors(hist)
        cmp = []                                          # morlet_compare_to_history, without the pooled spreads
        for i, name in enumerate(names):
            x = q["vals"][i]
            col = hist.V[:, i]
            m = hist.med(i)
            ok = n >= min_history
            nonzero = m is not None and fl[i] is not None and abs(m) > fl[i]
            below = int(np.count_nonzero(col < x)) if x is not None else 0
            equal = int(np.count_nonzero(col == x)) if x is not None else 0
            status = ("insufficient_history" if not ok else
                      "zero_median" if m is not None and fl[i] is not None and abs(m) <= fl[i] else "ok")
            cmp.append((name, x, m if ok else None,
                        (x - m) / abs(m) if ok and nonzero and x is not None else None,
                        float(below + 0.5 * equal) / n if ok else None, status))
        vals = [{"name": nm, "value": _num(v), "history_median": _num(m), "relative_deviation": _num(r),
                 "history_quantile": _num(qq), "status": s}
                for nm, v, m, r, qq, s in cmp if wanted is None or nm in wanted]

        scored = [(abs(r), nm) for nm, _v, _m, r, _q, _s in cmp if nm in SUMMARY_VALUES and r is not None]
        summary = None
        if scored:
            top = max(scored)
            summary = {"score": _num(top[0]), "top_value": top[1],
                       "top_relative_deviation": _num(next(r for nm, _v, _m, r, _q, _s in cmp if nm == top[1])),
                       "score_values": list(SUMMARY_VALUES)}
        if summary_quantile:
            summ = conn.execute(
                "SELECT score_quantile FROM morlet_compare_summary(%s::regclass, %s, %s::text[], "
                "exclude_labels => %s::text[], min_history => %s)",
                (collection, sid, match_keys, exclude_list, min_history)).fetchone()
            if summary is not None and summ is not None:
                summary["score_quantile"] = _num(summ[0])

        near = []
        if neighbors > 0 and n > 0:
            for dist, h in ranked(q, hist, k=neighbors):
                near.append({"recording_id": h[1], "start_sample": h[2], "end_sample": h[3],
                             "distance": _num(dist), "labels": sorted({lab for _lid, lab in h[5]})})

        segment = {"collection": collection, "segment_id": sid, "recording_id": q["rid"], "start_sample": q["start"],
                   "end_sample": q["end"], "sample_rate_hz": q["rate"], "channel": q["channel"], "unit": q["unit"],
                   "context": q["context"]}
        if include_occurrence:
            segment["occurrence"] = q["occ"]
        out_extra = {}
        if baselines.get(sid):
            out_extra["own_baseline"] = _own_baseline(names, q, [base_rows.get(b) for b in baselines[sid]],
                                                      baselines[sid])
        if examples > 0:
            labelled = lambda h: any(not lab.startswith(DECISION_PREFIX) and (wanted_ex is None or lab in wanted_ex)
                                     for _lid, lab in h[5])
            out_extra.update(_examples(conn, labels_t, names, ranked(q, ex_hist[sid], k=examples, keep=labelled),
                                       examples, wanted_ex))
        hist_info = {"match_keys": match_keys or sorted(q["context"]), "size": n,
                     "excluded_labels": exclude_list, "value_rules": rules}
        if n < reliable_history:
            hist_info["small"] = True
            hist_info["note"] = (f"only {n} earlier comparable segments: one unusual segment, or a short transient "
                                 f"in this one, can dominate the deviations")
        states.append({"v": STATE_VERSION, "segment": segment, "history": hist_info, "values": vals,
                       "summary": summary, "neighbors": near, **out_extra})
    ctx_t = conn.execute("SELECT ctx::text FROM morlet_context_relations(%s::regclass)", (collection,)).fetchone()[0]
    events: dict[str, list] = {}
    for rid, key, value, sample in conn.execute(        # point events (alarms, PLC messages) of these recordings (#421)
            f"SELECT x.recording_id, x.key, x.value, x.start_sample FROM {ctx_t} x WHERE x.kind = 'event' "
            f"AND NOT x.retracted AND x.recording_id = ANY(%s) "
            f"AND NOT EXISTS (SELECT 1 FROM {ctx_t} y WHERE y.supersedes = x.ctx_id) ORDER BY x.start_sample, x.ctx_id",
            (sorted({queries[s]["rid"] for s in ids}),)):
        events.setdefault(rid, []).append((key, value, sample))
    for st in states:
        sg = st["segment"]
        inside = [{"key": k, "value": v, "sample": smp, "offset_s": _num((smp - sg["start_sample"]) / sg["sample_rate_hz"])}
                  for k, v, smp in events.get(sg["recording_id"], []) if sg["start_sample"] <= smp < sg["end_sample"]]
        if inside:
            st["events"] = inside
    glossary = label_glossary(conn, collection)
    for st in states:                                     # what the labels the state shows mean (#333)
        shown = sorted({lab for e in st["neighbors"] for lab in e["labels"]}
                       | {lab["label"] for e in st.get("examples", []) for lab in e["labels"]})
        shown = [lab for lab in shown if not lab.startswith(DECISION_PREFIX)]
        if shown:
            st["label_definitions"] = {lab: glossary.get(lab) for lab in shown}
            undefined = [lab for lab in shown if glossary.get(lab) is None]
            if undefined:
                st["undefined_labels"] = undefined
    return states


def _own_baseline(names, q, base, ids):
    """Each segment value's deviation from the median of the given reference segments of the same channel."""
    missing = sorted(b for b, r in zip(ids, base) if r is None or r["vals"] is None)
    if missing:
        raise ValueError(f"baseline segments without values or not visible: {missing}")
    bad = sorted(b for b, r in zip(ids, base) if (r["rate"], r["channel"], r["unit"]) != (q["rate"], q["channel"],
                                                                                         q["unit"]))
    if bad:
        raise ValueError(f"baseline segments of another rate, channel or unit: {bad}")
    rms_i = names.index("rms")
    level = sorted(b["vals"][rms_i] for b in base)[len(base) // 2]
    out = []
    for i, n in enumerate(names):
        col = sorted(b["vals"][i] for b in base)
        med = (col[(len(col) - 1) // 2] + col[len(col) // 2]) / 2
        unit_valued = n in ("mean", "std", "rms", "p75", "peak_abs")
        zero = med == 0 or (unit_valued and abs(med) <= 1e-9 * abs(level))
        out.append({"name": n, "value": _num(q["vals"][i]), "baseline_median": _num(med),
                    "relative_deviation": None if zero else _num((q["vals"][i] - med) / abs(med)),
                    "status": "zero_median" if zero else "ok"})
    return {"segments": len(base), "values": out}


def _examples(conn, labels_t, names, ranked, k, wanted):
    """The k nearest segments of the history (no labels excluded) that carry a label other than a logged decision.
    Searches the whole history, so none are returned only when no labelled case exists; examples_note then says
    so."""
    picked = []
    for dist, h in ranked:
        lids = [int(lid) for lid, lab in h[5]
                if not lab.startswith(DECISION_PREFIX) and (wanted is None or lab in wanted)]
        if lids:
            picked.append((dist, h, lids))
            if len(picked) == k:
                break
    if not picked:
        what = "with the labels " + ", ".join(sorted(wanted)) if wanted else "with a label other than a decision"
        return {"examples": [], "examples_note": f"no segment of this history is {what}"}
    notes = dict(conn.execute(f"SELECT label_id, note FROM {labels_t} WHERE label_id = ANY(%s)",
                              ([lid for _d, _h, ls in picked for lid in ls],)).fetchall())
    labels = {int(lid): lab for _d, h, _ls in picked for lid, lab in h[5]}
    return {"examples": [
        {"recording_id": h[1], "start_sample": h[2], "end_sample": h[3], "distance": _num(dist),
         "labels": [{"label": labels[lid], "note": notes.get(lid) or None} for lid in lids],
         "values": {n: _num(v) for n, v in zip(names, h[4])}} for dist, h, lids in picked]}


_RELATIONS: "weakref.WeakKeyDictionary" = weakref.WeakKeyDictionary()


def _relations(conn, collection):
    """The collection's context tables and the segment value names, looked up once per connection: the names
    follow from the collection's name, and a System 1 worker asks for them on every cut (#403)."""
    try:
        per_conn = _RELATIONS.setdefault(conn, {})
    except TypeError:                                     # a connection that takes no weak reference: no cache
        per_conn = {}
    if collection not in per_conn:
        per_conn[collection] = tuple(conn.execute(
            "SELECT segments::text, vals::text, labels::text, morlet_simple_value_names() "
            "FROM morlet_context_relations(%s::regclass)", (collection,)).fetchone())
    return per_conn[collection]


def segment_at(conn, collection: str, recording_id: str, sample: int) -> int:
    """The id of the narrowest current (not stale) context segment of a recording that contains a sample."""
    seg_table = _relations(conn, collection)[0]
    row = conn.execute(f"SELECT segment_id FROM {seg_table} WHERE recording_id = %s AND start_sample <= %s "
                       f"AND %s < end_sample AND NOT stale ORDER BY end_sample - start_sample, segment_id LIMIT 1",
                       (recording_id, sample, sample)).fetchone()
    if row is None:
        raise ValueError(f"no context segment of {recording_id!r} contains sample {sample} "
                         f"(segments are built with morlet_build_context_segments)")
    return row[0]


def finish_recordings(connections, collection: str, jobs: Iterable[dict]) -> list[dict]:
    """Context, segments and segment values for several recordings at once, for example the channels of a cut that
    has just ended (#414). Each job is {"recording_id", "batch_id", "context": [rows as for morlet_add_context],
    "segment_keys": [...], "occurrence_keys": [...]}. Jobs are spread over the given connections (one thread per
    connection, each job in its own transaction on one connection), so a Pi's four cores build four recordings at
    a time; the values are the same as building them one by one. Returns per job: recording_id, context rows
    added, segments built, values built, seconds. Raises the first job's error after all jobs ran."""
    from concurrent.futures import ThreadPoolExecutor
    import time as _time
    jobs = list(jobs)
    conns = list(connections)
    if not conns:
        raise ValueError("finish_recordings needs at least one connection")
    if any(not c.autocommit for c in conns):
        raise ValueError("finish_recordings needs autocommit connections (each job commits on its own)")
    results: list = [None] * len(jobs)

    def work(k):
        conn = conns[k]
        for i in range(k, len(jobs), len(conns)):        # this connection's share, in order
            j = jobs[i]
            t = _time.perf_counter()
            try:
                with conn.transaction():
                    added = conn.execute("SELECT morlet_add_context(%s::regclass, %s, %s::jsonb)",
                                         (collection, j["batch_id"], json.dumps(j["context"]))).fetchone()[0]
                    segs = conn.execute("SELECT morlet_build_context_segments(%s::regclass, %s, %s::text[], %s::text[])",
                                        (collection, j["recording_id"], list(j["segment_keys"]),
                                         list(j["occurrence_keys"]))).fetchone()[0]
                    vals = conn.execute("SELECT morlet_build_context_values(%s::regclass, %s)",
                                        (collection, j["recording_id"])).fetchone()[0]
                results[i] = {"recording_id": j["recording_id"], "context_rows": added, "segments": segs,
                              "values": vals, "seconds": round(_time.perf_counter() - t, 4)}
            except Exception as e:  # noqa: BLE001  reported after all jobs ran
                results[i] = {"recording_id": j["recording_id"], "error": e}

    with ThreadPoolExecutor(len(conns)) as ex:
        list(ex.map(work, range(len(conns))))
    for r in results:
        if r and "error" in r:
            raise r["error"]
    return results


def segments_at(conn, collection: str, points: Iterable[tuple[str, int]]) -> list[int]:
    """segment_at for several (recording_id, sample) points in one query, for example the channels of one cut."""
    points = [(str(r), int(s)) for r, s in points]
    seg_table = _relations(conn, collection)[0]
    found = {(r, s): sid for r, s, sid in conn.execute(
        f"SELECT p.rid, p.sample, (SELECT g.segment_id FROM {seg_table} g WHERE g.recording_id = p.rid "
        f"AND g.start_sample <= p.sample AND p.sample < g.end_sample AND NOT g.stale "
        f"ORDER BY g.end_sample - g.start_sample, g.segment_id LIMIT 1) "
        f"FROM unnest(%s::text[], %s::bigint[]) AS p(rid, sample)", ([r for r, _ in points], [s for _, s in points]))}
    missing = [p for p in points if found.get(p) is None]
    if missing:
        raise ValueError(f"no context segment contains {missing[0][1]} of {missing[0][0]!r} "
                         f"(segments are built with morlet_build_context_segments)")
    return [found[p] for p in points]


DECISION_PREFIX = "s1:"     # labels written by the decision log: "s1:<answer>", e.g. "s1:replace_insert"
LOG_VERSION = 2              # 2: precedents (#418)


def precedents(state, k: int = 3) -> dict[str, Any]:
    """The k nearest labelled precedents in a state (one decision_state, or any structure of them, such as one per
    channel): its examples first (labelled cases from the whole history, #404), else neighbours that carry a label
    other than a logged decision. Nearest first, one entry per interval (#418)."""
    found: dict[str, list] = {"examples": [], "neighbors": []}
    definitions: dict = {}

    def walk(x):
        if isinstance(x, dict):
            definitions.update(x.get("label_definitions") or {})
            for key in ("examples", "neighbors"):
                for e in x.get(key) or []:
                    if isinstance(e, dict) and "recording_id" in e:
                        found[key].append(e)
            for v in x.values():
                if isinstance(v, (dict, list)):
                    walk(v)
        elif isinstance(x, list):
            for v in x:
                walk(v)
    walk(state)

    def labels_of(e):
        return sorted({(lab["label"] if isinstance(lab, dict) else lab) for lab in e.get("labels") or []
                       if not str(lab["label"] if isinstance(lab, dict) else lab).startswith(DECISION_PREFIX)})
    for source in ("examples", "neighbors"):
        seen, out = set(), []
        for e in sorted(found[source], key=lambda e: (e.get("distance") is None, e.get("distance") or 0.0)):
            key = (e["recording_id"], e.get("start_sample"), e.get("end_sample"))
            labs = labels_of(e)
            if not labs or key in seen:
                continue
            seen.add(key)
            out.append({"recording_id": e["recording_id"], "start_sample": e.get("start_sample"),
                        "end_sample": e.get("end_sample"), "distance": e.get("distance"), "labels": labs,
                        "definitions": {lab: definitions.get(lab) for lab in labs}})
            if len(out) == k:
                break
        if out:
            return {"precedents": out, "precedents_from": source}
    return {"precedents": [], "precedents_from": None,
            "precedents_note": "the state held no labelled precedent (request examples in decision_state)"}


def log_decision(conn, collection: str, segments: Iterable[tuple[str, int, int]], answer: str, *, model: str,
                 question: str, probability: float | None = None, threshold: float | None = None,
                 state: dict | None = None, extra: dict | None = None, precedent_count: int = 3) -> list[int]:
    """Store one decision as a label "s1:<answer>" on every (recording_id, start_sample, end_sample) it is about,
    for example the channels of one cut. The note holds the model, question, probability, threshold, the state the
    model saw and its hash, so the decision can be explained later from the same recordings; the database adds
    author and time. It also holds the decision's nearest labelled precedents, taken from that state as they were
    then (#418): history grows and labels change, so what the model could see is part of the evidence. Needs a
    role that may insert labels (the MCP server's role cannot). Returns the label ids."""
    if not answer or any(ch.isspace() for ch in answer):
        raise ValueError("answer must be one word, such as replace_insert or continue")
    note = {"v": LOG_VERSION, "decision_id": uuid.uuid4().hex, "model": model, "question": question, "answer": answer,
            "probability": _num(probability), "threshold": _num(threshold),
            "state_sha256": state_hash(state) if state is not None else None, "state": state,
            **(precedents(state, precedent_count) if state is not None else {}), **(extra or {})}
    text = json.dumps(note, sort_keys=True, separators=(",", ":"))
    return [conn.execute("SELECT morlet_add_label(%s::regclass, %s, %s, %s, %s, %s)",
                         (collection, rid, start, end, DECISION_PREFIX + answer, text)).fetchone()[0]
            for rid, start, end in segments]


def decisions(conn, collection: str, *, recording_prefix: str = "", answer: str = "", limit: int = 100,
              with_state: bool = False) -> list[dict[str, Any]]:
    """Logged decisions, newest first, grouped by the note they share (one decision on several recordings)."""
    labels = conn.execute("SELECT labels::text FROM morlet_context_relations(%s::regclass)",
                          (collection,)).fetchone()[0]
    rows = conn.execute(
        f"SELECT label_id, recording_id, start_sample, end_sample, label, note, author, created_at FROM {labels} "
        f"WHERE NOT retracted AND starts_with(label, %s) AND (%s = '' OR label = %s) AND starts_with(recording_id, %s) "
        f"ORDER BY created_at DESC, label_id DESC",
        (DECISION_PREFIX, answer, DECISION_PREFIX + answer, recording_prefix)).fetchall()
    out: dict[str, dict] = {}
    for lid, rid, start, end, label, note, author, created in rows:
        if note not in out:
            if len(out) >= limit:
                continue
            try:
                n = json.loads(note)
            except ValueError:
                n = {"note": note}
            if not with_state:
                n.pop("state", None)
            out[note] = {**n, "answer": label[len(DECISION_PREFIX):], "author": author,
                         "decided_at": created.isoformat(), "label_ids": [], "segments": []}
        out[note]["label_ids"].append(lid)
        out[note]["segments"].append({"recording_id": rid, "start_sample": start, "end_sample": end})
    return list(out.values())


def state_hash(state: dict) -> str:
    """A stable SHA-256 of a state (canonical JSON), to record in a decision log which state a decision used."""
    return hashlib.sha256(json.dumps(state, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
