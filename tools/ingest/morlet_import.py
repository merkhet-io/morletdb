#!/usr/bin/env python3
"""Import WAV, EDF/EDF+, miniSEED, CSV, TDMS, InfluxDB line-protocol or Apache TsFile files into a MorletDB
collection and make them searchable.

  export DATABASE_URL=postgresql://localhost/mydb
  python tools/ingest/morlet_import.py recordings/*.wav --collection public.signals --create

Each channel (and each contiguous miniSEED segment) becomes one recording. The sample grid that makes
storage lossless and compact (the quantum) is taken from the file: integer counts for WAV and integer
miniSEED, the calibration step for EDF, the decimal places for CSV. After the append, envelopes are built
for exact search and, with --probes, probe search is enabled.
"""
import argparse
import csv
import hashlib
from dataclasses import dataclass, field
from datetime import datetime, timedelta, timezone
from decimal import Decimal, InvalidOperation
from fractions import Fraction
import json
import math
import os
from pathlib import Path
import re
import struct
import sys
import wave

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
from parquet_import import Config, ImportFailure, RATE_DOMAINS, import_files, sample_rate  # noqa: E402
import influx_lp  # noqa: E402

SUFFIXES = {".wav": "wav", ".edf": "edf", ".bdf": None, ".mseed": "mseed", ".miniseed": "mseed",
            ".msd": "mseed", ".csv": "csv", ".parquet": "exchange", ".tdms": "tdms", ".lp": "influx",
            ".tsfile": "tsfile"}
SKIPPED = {}    # file path -> [{series, reason}]: series a reader left out on purpose, added to the report


@dataclass
class Recording:
    recording_id: str
    rate: float
    channel: str
    unit: str
    quantum: float
    samples: np.ndarray
    metadata: dict = field(default_factory=dict)
    context: list = field(default_factory=list)          # (key, value, start_sample, end_sample), from CSV columns
    anchors: list = field(default_factory=list)          # (sample, utc_ns, uncertainty_ns, break_before), #393/#383
    times_ns: list = None                                # original per-sample timestamps (influx), for verification
    stored_extractor: str = None                         # exchange version, absent on older exports

    def selected_extractor(self, override):
        version = override or self.stored_extractor or extractor_for(self.rate)
        sample_rate(self.rate, version)
        return version


def extractor_for(rate):
    """Segment features by sample rate; envelope search works for every rate."""
    return "morlet-energy-v1" if rate >= 128 else ("morlet-energy-lowrate-v1" if rate >= 1 else "none")


def _wav_data_bytes(path):
    """The byte count the RIFF `data` chunk declares (wave floors it to whole frames without saying so)."""
    with open(path, "rb") as f:
        if f.read(12)[8:12] != b"WAVE":
            return None
        while len(head := f.read(8)) == 8:
            size = int.from_bytes(head[4:], "little")
            if head[:4] == b"data":
                return size
            f.seek(size + (size & 1), 1)
    return None


def read_wav(path, opts):
    """PCM WAV (8/16/24/32-bit integer): one recording per channel, as integer counts (32-bit at full scale)."""
    with wave.open(str(path), "rb") as w:
        if w.getcomptype() != "NONE":
            raise ValueError(f"{path.name}: compressed WAV is not supported")
        ch, width, rate, n = w.getnchannels(), w.getsampwidth(), w.getframerate(), w.getnframes()
        raw = w.readframes(n)
    # wave returns fewer bytes without an error when the file is shorter than its header says (#681): a prefix
    # cut at a frame boundary would otherwise import as the complete recording.
    declared = _wav_data_bytes(path)
    if declared is not None and declared % (ch * width):
        raise ValueError(f"{path.name}: the WAV data chunk declares {declared} bytes, not a whole number of "
                         f"{ch * width}-byte frames")
    if len(raw) != n * ch * width:
        have, part = divmod(len(raw), ch * width)
        raise ValueError(f"{path.name}: truncated WAV: the header declares {n} frames, the file holds {have}"
                         + (f" and {part} bytes of a partial frame" if part else ""))
    if width == 3:
        b = np.frombuffer(raw, np.uint8).reshape(-1, 3).astype(np.int32)
        data = (b[:, 0] | (b[:, 1] << 8) | (b[:, 2] << 16)).astype(np.int32)
        data = np.where(data >= 1 << 23, data - (1 << 24), data)
    elif width in (1, 2, 4):
        data = np.frombuffer(raw, {1: np.uint8, 2: "<i2", 4: "<i4"}[width]).astype(np.int64)
        if width == 1:
            data = data - 128
    else:
        raise ValueError(f"{path.name}: unsupported sample width {width}")
    data = data.reshape(-1, ch).astype(np.float64)
    # 32-bit counts can exceed the +/-1e9 sample range: store them at full scale, divided by 2^31,
    # which is exact in float64; the quantum 2^-31 keeps them on the integer grid.
    scale, unit = (2.0 ** -31, "full-scale") if width == 4 else (1.0, "counts")
    return [Recording(f"{path.stem}.ch{i}", float(rate), f"ch{i}", opts.unit or unit, scale,
                      data[:, i] * scale, {"source": path.name, "format": "wav", "bits": 8 * width})
            for i in range(ch)]


def read_edf(path, opts):
    """EDF and continuous EDF+ (EDF+C): one recording per ordinary signal, physical values with the
    calibration step as quantum. Patient and recording identification fields are not copied."""
    with open(path, "rb") as f:
        head = f.read(256)
        if len(head) < 256 or head[:8].strip() not in (b"0",):
            raise ValueError(f"{path.name}: not an EDF file")
        reserved = head[192:236].decode("ascii", "replace").strip()
        if reserved.startswith("EDF+D"):
            raise ValueError(f"{path.name}: discontinuous EDF+ (EDF+D) is not supported")
        nrec, dur, ns = int(head[236:244]), float(head[244:252]), int(head[252:256])
        fields = [(16, "label"), (80, "transducer"), (8, "unit"), (8, "pmin"), (8, "pmax"), (8, "dmin"),
                  (8, "dmax"), (80, "prefilter"), (8, "nsamp"), (32, "reserved")]
        sig = [dict() for _ in range(ns)]
        for width, name in fields:
            block = f.read(width * ns)
            for i in range(ns):
                sig[i][name] = block[i * width:(i + 1) * width].decode("ascii", "replace").strip()
        if nrec < 0:
            raise ValueError(f"{path.name}: unknown number of data records")
        per = [int(s["nsamp"]) for s in sig]
        data = np.frombuffer(f.read(2 * sum(per) * nrec), "<i2")
    if data.size != sum(per) * nrec:
        raise ValueError(f"{path.name}: truncated data records")
    records = data.reshape(nrec, sum(per))
    out, at = [], 0
    for s, k in zip(sig, per):
        cols = records[:, at:at + k].reshape(-1).astype(np.float64)
        at += k
        if s["label"] == "EDF Annotations":
            continue
        pmin, pmax, dmin, dmax = (float(s[x]) for x in ("pmin", "pmax", "dmin", "dmax"))
        step = (pmax - pmin) / (dmax - dmin)
        phys = (cols - dmin) * (pmax - pmin) / (dmax - dmin) + pmin       # as EDF readers compute it
        label = re.sub(r"\s+", "-", s["label"]) or f"signal{len(out)}"
        out.append(Recording(f"{path.stem}.{label}", k / dur, label, opts.unit or s["unit"] or "unknown",
                             abs(step) if step else 1.0, phys,
                             {"source": path.name, "format": "edf", "transducer": s["transducer"],
                              "prefilter": s["prefilter"]}))
    return out


def read_mseed(path, opts):
    """miniSEED via ObsPy: one recording per contiguous segment (touching records merged, gaps kept)."""
    try:
        import obspy
    except ImportError as exc:
        raise ValueError("miniSEED needs ObsPy: python -m pip install obspy") from exc
    st = obspy.read(str(path))
    st.merge(method=-1)                     # join touching records; keep real gaps as separate traces
    out = []
    for tr in sorted(st, key=lambda t: (t.id, t.stats.starttime)):
        s = tr.stats
        integer = np.issubdtype(tr.data.dtype, np.integer)
        rid = f"{tr.id}.{s.starttime.strftime('%Y%m%dT%H%M%S')}"
        out.append(Recording(rid, float(s.sampling_rate), s.channel or "ch", opts.unit or ("counts" if integer else "unknown"),
                             1.0, tr.data.astype(np.float64),
                             {"source": path.name, "format": "mseed", "network": s.network, "station": s.station,
                              "location": s.location, "channel": s.channel, "starttime": str(s.starttime)}))
    return out


def read_tdms(path, opts):
    """NI TDMS (npTDMS): one recording per waveform channel, i.e. a numeric channel with wf_increment.

    Values are the scaled (physical) values npTDMS computes from the file's scaling information, stored exactly
    as float64; with --tdms-values raw, the unscaled stored values instead (integer DAQ counts keep quantum 1).
    The sample rate is 1 / wf_increment; the start time is wf_start_time + wf_start_offset when the file has
    them. Channels without waveform timing (irregular, or timed by a separate time channel), non-numeric
    channels and empty channels are refused with the reason, as is the whole file if none is importable."""
    try:
        from nptdms import TdmsFile
    except ImportError as exc:
        raise ValueError("TDMS needs npTDMS: python -m pip install nptdms") from exc
    raw = getattr(opts, "tdms_values", "scaled") == "raw"
    tdms = TdmsFile.read(str(path))
    out, refused = [], []
    for group in tdms.groups():
        for ch in group.channels():
            where = f"{group.name}/{ch.name}"
            props = dict(ch.properties)
            dtype = getattr(ch, "dtype", None)
            if dtype is None or not (np.issubdtype(dtype, np.integer) or np.issubdtype(dtype, np.floating)):
                refused.append(f"{where}: not numeric ({dtype})")
                continue
            dt = props.get("wf_increment")
            if not dt or not float(dt) > 0:
                refused.append(f"{where}: no waveform timing (wf_increment); irregular or separately timed data "
                               "is not imported")
                continue
            data = ch.read_data(scaled=not raw) if hasattr(ch, "read_data") else ch[:]
            data = np.asarray(data)
            if data.size == 0:
                refused.append(f"{where}: empty")
                continue
            scaled_props = {k: _plain(v) for k, v in props.items() if k.startswith("NI_Scal")}
            integer = np.issubdtype(data.dtype, np.integer)
            unit = opts.unit or props.get("unit_string") or ("counts" if integer else "unknown")
            meta = {"source": path.name, "format": "tdms", "group": group.name, "channel": ch.name,
                    "values": "raw" if raw else "scaled", "tdms_type": str(dtype), "wf_increment": float(dt)}
            if scaled_props:
                meta["scaling"] = scaled_props
            start = props.get("wf_start_time")
            if start is not None:
                t0 = np.datetime64(start, "ns") + np.timedelta64(int(round(float(props.get("wf_start_offset", 0)) * 1e9)), "ns")
                meta["start"] = np.datetime_as_string(t0, unit="us", timezone="UTC")
            name = re.sub(r"[^A-Za-z0-9_.:-]+", "-", f"{path.stem}.{group.name}.{ch.name}")
            out.append(Recording(name, 1.0 / float(dt), ch.name, unit, 1.0, data.astype(np.float64), meta))
    if refused and not out:
        raise ValueError(f"{path.name}: no importable waveform channel: " + "; ".join(refused))
    if refused:
        print(json.dumps({"tdms_channels_not_imported": refused}), file=sys.stderr)
    return out


def _plain(value):
    """TDMS property values as JSON-friendly values."""
    if isinstance(value, (np.integer,)):
        return int(value)
    if isinstance(value, (np.floating,)):
        return float(value)
    if isinstance(value, np.datetime64):
        return np.datetime_as_string(value, unit="ns", timezone="UTC")
    return value if isinstance(value, (int, float, str, bool)) or value is None else str(value)


def read_exchange(path, opts):
    """A MorletDB exchange file (morlet_export.py, docs/exchange-format.md): one recording per recording_id,
    with its rate, channel, unit, metadata and sample quantum as exported; samples are checked against the
    file's per-recording SHA-256 before anything is imported."""
    import hashlib
    import pyarrow.parquet as pq
    pf = pq.ParquetFile(path)
    meta = pf.metadata.metadata or {}
    if b"morletdb.exchange" not in meta:
        raise ValueError(f"{path.name}: not a MorletDB exchange file (no morletdb.exchange metadata); "
                         "use parquet_import.py for other Parquet layouts")
    manifest = json.loads(meta[b"morletdb.exchange"])
    if manifest.get("format") != "morlet-exchange" or manifest.get("version") != 1:
        raise ValueError(f"{path.name}: unsupported exchange format {manifest.get('format')} "
                         f"version {manifest.get('version')}")
    groups, order = {}, []
    for batch in pf.iter_batches(batch_size=64):
        for row in batch.to_pylist():
            rid = row["recording_id"]
            if rid not in groups:
                order.append(rid)
                groups[rid] = {"row": row, "parts": [], "next": 0}
            g = groups[rid]
            if row.get("extractor") != g["row"].get("extractor"):
                raise ValueError(f"{path.name}: {rid} has inconsistent extractor versions across chunks")
            if row["start_sample"] != g["next"]:
                raise ValueError(f"{path.name}: {rid} is not contiguous at sample {row['start_sample']}")
            g["parts"].append(np.asarray(row["samples"], dtype="<f8"))
            g["next"] += len(row["samples"])
    out = []
    for rid in order:
        g, want = groups[rid], manifest["recordings"].get(rid)
        x = np.concatenate(g["parts"]) if g["parts"] else np.zeros(0)
        if want is None or x.size != want["samples"] or hashlib.sha256(x.tobytes()).hexdigest() != want["sha256"]:
            raise ValueError(f"{path.name}: {rid} does not match the file's checksum manifest")
        r = g["row"]
        declared = want.get("stored_with", {}).get("extractor_version")
        version = r.get("extractor")
        if declared is not None and version is not None and declared != version:
            raise ValueError(f"{path.name}: {rid} extractor does not match the manifest")
        if version is None:
            version = declared
        if version is not None and (not isinstance(version, str) or not version):
            raise ValueError(f"{path.name}: {rid} has an invalid extractor")
        rec = Recording(rid, float(r["sample_rate_hz"]), r["channel"], r["unit"], float(r["sample_quantum"] or 1.0), x,
                        json.loads(r["metadata"] or "{}"), stored_extractor=version)
        rec.metadata = rec.metadata if isinstance(rec.metadata, dict) else {}
        out.append(rec)
    return out


def decimals(text):
    m = re.fullmatch(r"\s*[-+]?\d*\.(\d+)\s*", text)
    return len(m.group(1)) if m else 0


def parse_times(path, values):
    """A time column: ISO 8601 times (absolute, UTC when no offset is given) or numbers (seconds, relative).
    Returns (seconds from the first row, the first row's UTC time or None)."""
    try:
        t = np.array([float(v) for v in values], dtype=np.float64)
        return t - t[0], None
    except ValueError:
        pass
    try:
        ts = [datetime.fromisoformat(v.strip().replace("Z", "+00:00")) for v in values]
    except ValueError as exc:
        raise ValueError(f"{path.name}: time column is neither numbers (seconds) nor ISO 8601 times") from exc
    ts = [t if t.tzinfo else t.replace(tzinfo=timezone.utc) for t in ts]
    return np.array([(t - ts[0]).total_seconds() for t in ts], dtype=np.float64), ts[0].astimezone(timezone.utc)


def parse_times_ns(path, values, origin_ns=None):
    """A time column as exact integers: (UTC ns of every row, resolution in ns), or None when the column has no
    absolute time (relative seconds and no origin). ISO 8601 times are UTC when no offset is given; numbers are
    seconds after origin_ns (--time-origin). The resolution is one unit of the finest digit seen."""
    try:
        dec = [Decimal(v.strip()) for v in values]
    except InvalidOperation:
        dec = None
    if dec is not None:
        if origin_ns is None:
            return None
        places = max(max(0, -d.as_tuple().exponent) for d in dec)
        return [origin_ns + int((d * 1_000_000_000).to_integral_value()) for d in dec], 10 ** max(0, 9 - places)
    out, places = [], 0
    for v in values:
        ns, digits = iso_ns(v)
        out.append(ns)
        places = max(places, digits)
    return out, 10 ** max(0, 9 - places)


EPOCH = datetime(1970, 1, 1, tzinfo=timezone.utc)
ISO_FRACTION = re.compile(r"^(.*?[T ]\d{2}:\d{2}:\d{2})[.,](\d+)(.*)$")


def iso_ns(text):
    """(UTC nanoseconds, fraction digits) of an ISO 8601 time, exact to the nanosecond: datetime keeps only
    microseconds, so the fraction is read separately. UTC when no offset is given; more than 9 digits is an error."""
    t = text.strip().replace("Z", "+00:00")
    m = ISO_FRACTION.match(t)
    frac = ""
    if m:
        t, frac = m.group(1) + m.group(3), m.group(2)
    if len(frac) > 9:
        raise ValueError(f"time {text.strip()!r} has more than 9 fraction digits")
    d = datetime.fromisoformat(t)
    d = d if d.tzinfo else d.replace(tzinfo=timezone.utc)
    return (d - EPOCH) // timedelta(seconds=1) * 1_000_000_000 + int(frac.ljust(9, "0") or 0), len(frac)


def _split(rel, lo, hi, tol, keep):
    """Anchors (indices) within [lo, hi] so that the line through consecutive anchors is within tol of every
    timestamp in between (iterative Douglas-Peucker). rel: times in ns relative to the first row (float64 exact
    below 2^53 ns, about 104 days)."""
    stack = [(lo, hi)]
    while stack:
        a, b = stack.pop()
        if b - a < 2:
            continue
        n = np.arange(a, b + 1)
        line = rel[a] + (n - a) * (rel[b] - rel[a]) / (b - a)
        dev = np.abs(rel[a:b + 1] - line)
        k = int(np.argmax(dev))
        if dev[k] > tol:
            keep.add(a + k)
            stack += [(a, a + k), (a + k, b)]


def time_anchors(t_ns, rate, tol_ns=None):
    """Time anchors from per-row timestamps (#393, #383): (sample, utc_ns, break_before) per anchor.

    A new block starts where the step between two rows departs from the declared period by more than tol_ns
    (default: half a period); every block start after the first is an anchor with break_before, so a backward,
    zero or jumping step is never interpolated across. Inside a block, one anchor suffices when start + declared
    rate stays within tol_ns of every row; otherwise anchors are added until the piecewise-linear line through them
    does (the block's last row included). Every anchor is a row's own timestamp, so lookups at it are exact."""
    t = np.asarray(t_ns, dtype=np.int64)
    if t.size == 0:
        return []
    period = float(Fraction(1_000_000_000) / Fraction(repr(float(rate))))
    tol = period / 2 if tol_ns is None else float(tol_ns)
    rel = (t - t[0]).astype(np.float64)
    if rel.size and np.max(np.abs(rel)) >= 2.0 ** 53:
        raise ValueError("time column spans more than about 104 days; split the file")
    steps = np.diff(rel)
    # a step that departs from the period by more than tol starts a block, and so does any step that does not move
    # forward, whatever the tolerance: a zero or backward step is never interpolated across
    starts = [0] + [int(i) + 1 for i in np.flatnonzero((np.abs(steps - period) > tol) | (steps <= 0))] + [t.size]
    out = []
    for a, b in zip(starts[:-1], starts[1:]):
        n = np.arange(a, b)
        keep = {a}
        if np.max(np.abs(rel[a:b] - (rel[a] + (n - a) * period))) > tol:
            keep.add(b - 1)
            _split(rel, a, b - 1, tol, keep)
        out += [(int(k), int(t[k]), k == a and a > 0) for k in sorted(keep)]
    return out


def time_axis(path, opts, header, body):
    """Rate, start time and how far the time column departs from an even axis (#388; block-stamped or drifting
    clocks, #383 and #393, are reported, not corrected). The rate is --rate, else the median row spacing."""
    if opts.time_column is None:
        if not opts.rate:
            raise ValueError("CSV needs --rate (samples per second), or --time-column to estimate it")
        return float(opts.rate), {}
    if opts.time_column not in header:
        raise ValueError(f"{path.name}: no column {opts.time_column!r}")
    j = header.index(opts.time_column)
    t, start = parse_times(path, [r[j] for r in body])
    dt = np.diff(t)
    if opts.rate:
        rate, source = float(opts.rate), "--rate"
    else:
        step = float(np.median(dt)) if dt.size else 0.0
        if not (math.isfinite(step) and step > 0):
            raise ValueError(f"{path.name}: cannot estimate a rate from the time column (use --rate)")
        # 9 significant digits: timestamps in decimal seconds make 1/step slightly off (999.9999999999991)
        rate, source = float(f"{1.0 / step:.9g}"), "median spacing of the time column"
    offset = t - np.arange(t.size) / rate                 # actual minus even-axis time, seconds
    axis = {"column": opts.time_column, "rate_source": source,
            "max_offset_s": float(np.max(np.abs(offset))),
            "end_offset_s": float(offset[-1]),
            "steps_backward": int(np.sum(dt < 0)), "steps_zero": int(np.sum(dt == 0))}
    if t.size >= 3:                                       # #393 detection: the rate the timestamps actually show
        slope = float(np.polyfit(np.arange(t.size, dtype=np.float64), t, 1)[0])
        if math.isfinite(slope) and slope > 0:
            axis["fitted_rate_hz"] = float(f"{1.0 / slope:.9g}")
            axis["rate_error_ppm"] = round((rate * slope - 1.0) * 1e6, 1)   # declared vs timestamps
    axis["max_offset_samples"] = round(axis["max_offset_s"] * rate, 2)
    if axis["max_offset_samples"] > 1.0:
        axis["warning"] = (f"the timestamps depart from start + rate by up to {axis['max_offset_s']:.6g} s "
                           f"({axis['max_offset_samples']:.4g} samples); times derived from start + rate are off by "
                           f"that much (clock drift or block stamps, #383, #393)")
    meta = {"time_axis": axis}
    if start is not None:
        meta["start"] = start.isoformat().replace("+00:00", "Z")
    return rate, meta


RESIDUAL_ROWS = 65536   # rows per exact residual step (Python integers): bounds memory for one-anchor blocks


def anchor_uncertainties(t_ns, rate, anchors, resolution_ns):
    """Each anchor's uncertainty_ns (#561): the column's resolution plus the largest departure of a row's timestamp
    from the server's mapping on either side of the anchor, rounded up to whole ns. The server interpolates linearly
    between two anchors of a block (and extrapolates with the declared rate from a block's only anchor), and it
    interpolates their uncertainties: with both ends at least resolution + the residual of the rows between them,
    the reported bound covers every timestamp the importer approximated, not only the anchors themselves. The
    residuals are computed exactly, in integers (float64 loses nanoseconds near the 2^53 ns span the importer
    accepts). anchors: (sample, utc_ns, break_before) from time_anchors."""
    t = np.asarray(t_ns, dtype=np.int64)
    period = Fraction(1_000_000_000) / Fraction(repr(float(rate)))
    ends = [a[0] for a in anchors[1:] if a[2]] + [t.size]       # where each block ends (the next break, or the end)
    worst = {}                                                  # anchor sample -> largest residual next to it
    block = 0
    for i, (k, _, _) in enumerate(anchors):
        while k >= ends[block]:
            block += 1
        nxt = anchors[i + 1][0] if i + 1 < len(anchors) and not anchors[i + 1][2] else None
        hi = nxt if nxt is not None else ends[block] - 1        # the rows this anchor's piece maps
        # residual(n) = (t[n] - t[k]) - (n - k) * num / den, so den * residual is an integer: exact in Python ints
        num, den = (int(t[nxt] - t[k]), nxt - k) if nxt is not None else (period.numerator, period.denominator)
        r = 0
        for lo in range(k, hi + 1, RESIDUAL_ROWS):              # bounded memory: one block can be the whole file
            up = min(hi + 1, lo + RESIDUAL_ROWS)
            rel = (t[lo:up] - t[k]).astype(object)
            steps = np.arange(lo - k, up - k, dtype=np.int64).astype(object)
            r = max(r, max((abs(int(x)) for x in rel * den - steps * num), default=0))
        r = -(-r // den)                                        # ceil
        worst[k] = max(worst.get(k, 0), r)
        if nxt is not None:
            worst[nxt] = max(worst.get(nxt, 0), r)
    return [resolution_ns + worst[k] for k, _, _ in anchors]


def csv_anchors(path, opts, header, body, rate):
    """Time anchors from the time column (#393, #383), or [] without an absolute time. Each anchor:
    (sample, utc_ns, uncertainty_ns, break_before); the uncertainty is the column's resolution plus how far the rows
    next to the anchor depart from the mapping through the anchors (anchor_uncertainties, #561)."""
    if opts.time_column is None or getattr(opts, "no_anchors", False):
        return []
    origin = getattr(opts, "time_origin", None)
    origin_ns = iso_ns(origin)[0] if origin else None
    tol = getattr(opts, "anchor_tolerance_s", None)
    if tol is not None and not (math.isfinite(tol) and tol > 0):
        raise ValueError("--anchor-tolerance-s must be a positive number of seconds")
    j = header.index(opts.time_column)
    parsed = parse_times_ns(path, [r[j] for r in body], origin_ns)
    if parsed is None:
        return []
    t, resolution = parsed
    anchors = time_anchors(t, rate, None if tol is None else tol * 1e9)
    return [(n, tn, u, br) for (n, tn, br), u in zip(anchors, anchor_uncertainties(t, rate, anchors, resolution))]


def context_runs(path, header, body, columns):
    """Context rows from controller columns (program, block, ...): runs of equal value; an empty cell keeps the
    last value (controllers often write only on change). Rows before a column's first value get none."""
    out = []
    for name in columns:
        if name not in header:
            raise ValueError(f"{path.name}: no context column {name!r}")
        j = header.index(name)
        value, start = None, 0
        for i, r in enumerate(body + [None]):
            v = None if r is None else (r[j].strip() or value)
            if v != value or r is None:
                if value is not None:
                    out.append((name, value, start, i))
                value, start = v, i
    return out


def read_csv(path, opts):
    """CSV with a header row (a wide plant export): every numeric column except --time-column and the
    --context-columns becomes a recording. The rate is --rate, else estimated from --time-column; an ISO 8601
    time column also gives the start time. The quantum is 10^-d for the most decimal places d seen in a column
    (d <= 9), else 1. Context columns become context rows on every recording of the file."""
    with open(path, newline="") as f:
        rows = list(csv.reader(f))
    if len(rows) < 2:
        raise ValueError(f"{path.name}: no data rows")
    header, body = rows[0], rows[1:]
    context_cols = [c.strip() for c in (getattr(opts, "context_columns", None) or "").split(",") if c.strip()]
    rate, time_meta = time_axis(path, opts, header, body)
    anchors = csv_anchors(path, opts, header, body, rate)
    if anchors:
        time_meta["time_axis"]["anchors"] = len(anchors)
        time_meta["time_axis"]["blocks"] = 1 + sum(1 for a in anchors if a[3])
    context = context_runs(path, header, body, context_cols)
    out = []
    for j, name in enumerate(header):
        if name == opts.time_column or name in context_cols:
            continue
        col = [r[j] for r in body]
        try:
            values = np.array([float(v) for v in col], dtype=np.float64)
        except ValueError:
            continue                        # non-numeric column
        d = max(decimals(v) for v in col)
        label = re.sub(r"\s+", "-", name.strip()) or f"col{j}"
        out.append(Recording(f"{path.stem}.{label}", rate, label, opts.unit or "unknown",
                             10.0 ** -d if d <= 9 else 1.0, values,
                             {"source": path.name, "format": "csv", **time_meta}, list(context), list(anchors)))
    if not out:
        raise ValueError(f"{path.name}: no numeric columns")
    return out


MAX_EXACT_INT = 2 ** 53


def check_unique(recs):
    """Refuse two inputs that would write the same recording ID (for example same-named files from two folders):
    the second would silently continue or conflict with the first."""
    seen = {}
    for f, r in recs:
        if r.recording_id in seen:
            raise ValueError(f"recording {r.recording_id} comes from both {seen[r.recording_id]} and {f}; rename a file "
                             "or import them separately with different --prefix values")
        seen[r.recording_id] = f


def series_name(s):
    """A readable name for reports: measurement[tags].field (may be ambiguous for unusual names)."""
    tags = ",".join(f"{k}={v}" for k, v in s.tags)
    return f"{s.measurement}{'[' + tags + ']' if tags else ''}.{s.field}"


def series_id(s):
    """The recording identifier part: the readable name plus a hash of the exact (measurement, tags, field), so two
    series never get the same identifier however their names are spelled."""
    canon = json.dumps([s.measurement, [list(t) for t in s.tags], s.field], ensure_ascii=False, separators=(",", ":"))
    return f"{series_name(s)}~{hashlib.sha256(canon.encode()).hexdigest()[:12]}"


def same_value(a, b):
    """Equal including the sign of zero (and NaN, which line protocol cannot carry anyway): bit for bit."""
    if isinstance(a, float) or isinstance(b, float):
        return struct.pack("<d", float(a)) == struct.pack("<d", float(b))
    return a == b


def influx_rate(t):
    """Sample rate from timestamps: the median step finds the regular steps (within half a step of it); the rate is
    the longest unbroken run of them, end to end, so timestamp jitter averages out instead of skewing one step."""
    steps = [b - a for a, b in zip(t, t[1:])]
    med = sorted(steps)[(len(steps) - 1) // 2]
    if med <= 0:
        raise ValueError("timestamps do not advance")
    best, run, start = (0, 0), 0, 0
    for i, d in enumerate(steps):
        if abs(d - med) <= med / 2:
            if run == 0:
                start = i
            run += 1
            if run > best[0]:
                best = (run, start)
        else:
            run = 0
    n, a = best
    return float(f"{1e9 * n / (t[a + n] - t[a]):.9g}")


def read_influx(path, opts):
    """InfluxDB line protocol (#639 adoption): every numeric series (measurement, tag set, field) sampled at
    --min-rate or faster becomes a recording; slower series are trends and stay where they are; booleans and strings
    are not samples. Points are put in time order; a repeated timestamp with the same value is dropped, with another
    value the series is refused. The rate is the median spacing of the timestamps; jitter, gaps and clock steps
    become time anchors (as for a CSV time column), with the export's timestamp resolution as their uncertainty.
    Integers beyond 2^53 cannot be float64 exactly and are refused. Each refusal is reported, not hidden."""
    precision = getattr(opts, "precision", None) or "ns"
    min_rate = getattr(opts, "min_rate", None)
    min_rate = 100.0 if min_rate is None else min_rate
    if not (math.isfinite(min_rate) and min_rate >= 0):
        raise ValueError("--min-rate must be a finite number of Hz, zero or more")
    with open(path, encoding="utf-8") as f:
        series = influx_lp.read_series(f, precision, getattr(opts, "max_points", None))
    resolution = influx_lp.PRECISION_NS[precision]
    out, skipped = [], []
    SKIPPED[str(path)] = skipped               # reset: the file is read once for the plan and once for the import
    for s in series.values():
        name = series_name(s)
        if s.kind not in ("float", "integer", "unsigned"):
            skipped.append({"series": name, "reason": f"{s.kind} values are not samples"})
            continue
        order = sorted(range(len(s.times)), key=lambda i: s.times[i])
        t, v = [], []
        bad = None
        for i in order:
            if t and s.times[i] == t[-1]:
                if not same_value(s.values[i], v[-1]):
                    bad = f"two values at {s.times[i]} ns"
                    break
                continue
            t.append(s.times[i]); v.append(s.values[i])
        del order
        if bad is None and s.kind != "float" and any(abs(x) > MAX_EXACT_INT for x in v):
            bad = "an integer beyond 2^53 has no exact float64"
        if bad is None and any(abs(x) > 1e9 for x in v):
            bad = "values beyond +/-1e9 (the importer's limit)"
        if bad is None and len(t) < 2:
            bad = "fewer than two points"
        if bad is None and t[-1] - t[0] >= 2 ** 53:
            bad = "spans more than about 104 days (2^53 ns); export shorter periods"
        if bad:
            skipped.append({"series": name, "reason": bad})
            continue
        rate = influx_rate(t)
        if rate < min_rate:
            skipped.append({"series": name, "reason": f"about {rate:.4g} Hz, below --min-rate {min_rate:g} Hz: a trend, "
                            "best left in InfluxDB"})
            continue
        anchors = time_anchors(t, rate)
        anchors = [(n, tn, u, br) for (n, tn, br), u in zip(anchors, anchor_uncertainties(t, rate, anchors, resolution))]
        rel = (np.asarray(t, dtype=np.int64) - t[0]).astype(np.float64) / 1e9
        offset = rel - np.arange(len(t)) / rate
        axis = {"rate_source": "median spacing of the timestamps", "max_offset_s": float(np.max(np.abs(offset))),
                "max_offset_samples": round(float(np.max(np.abs(offset))) * rate, 2),
                "anchors": len(anchors), "blocks": 1 + sum(1 for a in anchors if a[3]), "resolution_ns": resolution}
        d = s.decimals if s.kind == "float" else 0
        start = datetime.fromtimestamp(t[0] // 1_000_000_000, timezone.utc) + timedelta(microseconds=(t[0] % 10 ** 9) // 1000)
        out.append(Recording(f"{path.stem}.{series_id(s)}", rate, s.field, opts.unit or "unknown", 10.0 ** -d if d <= 9 else 1.0,
                             np.array(v, dtype=np.float64),
                             {"source": path.name, "format": "influx-line-protocol", "measurement": s.measurement,
                              "tags": dict(s.tags), "field": s.field, "start_ns": t[0],
                              "start": start.isoformat().replace("+00:00", "Z"), "time_axis": axis},
                             [], anchors, t))
    if not out and not skipped:
        raise ValueError(f"{path.name}: no points")
    return out

TSFILE_NUMERIC = ("INT32", "INT64", "FLOAT", "DOUBLE")
TSFILE_LOSSY_FLOAT = ("TS_2DIFF", "RLE")          # FLOAT/DOUBLE kept to max_point_number decimals (default 2)


def read_tsfile(path, opts):
    """Apache TsFile, the file format of Apache IoTDB (#724), tree or table model, through the `tsfile` package.

    Every numeric series (table model: table, tag values and field; tree model: device and measurement) sampled at
    --min-rate or faster becomes a recording; slower series are trends and stay where they are; BOOLEAN, TEXT,
    STRING, BLOB, DATE and TIMESTAMP columns are not samples. TsFile stores a timestamp per point but not its unit,
    so --precision is required. As for line protocol: points in time order, a repeated timestamp with the same value
    dropped and with another value refused, the rate from the timestamps, jitter, gaps and clock steps as time
    anchors with the timestamp unit as their uncertainty. A null is a missing point, not a sample. Values are stored
    as read: integers as counts (quantum 1; beyond 2^53 refused), FLOAT and DOUBLE exactly as float64; NaN and
    infinities cannot be samples, so such series are refused. Each column's encoding goes into the provenance, with a
    note where it is lossy for floats (TS_2DIFF, RLE) or known to corrupt them (CAMEL with NaN, apache/tsfile#1253):
    the file is imported as it is, never rounded or repaired. Each refusal is reported, not hidden."""
    try:
        import tsfile as tsf
    except ImportError as exc:
        raise ValueError("TsFile needs the tsfile package: python -m pip install -r tools/ingest/requirements-tsfile.txt") from exc
    precision = getattr(opts, "precision", None)
    if precision is None:
        raise ValueError(f"{path.name}: a TsFile does not record the unit of its timestamps; pass --precision "
                         "ms, us, ns or s (IoTDB writes ms unless configured otherwise)")
    resolution = influx_lp.PRECISION_NS[precision]
    min_rate = getattr(opts, "min_rate", None)
    min_rate = 100.0 if min_rate is None else min_rate
    if not (math.isfinite(min_rate) and min_rate >= 0):
        raise ValueError("--min-rate must be a finite number of Hz, zero or more")
    max_points = getattr(opts, "max_points", None)
    max_points = 10_000_000 if max_points is None else max_points
    if max_points < 1:
        raise ValueError("--max-points must be 1 or more")
    skipped = []
    SKIPPED[str(path)] = skipped               # reset: the file is read once for the plan and once for the import
    series = []                                # (segments, model, measurement, data type, times, values)
    total = 0
    reader = tsf.TsFileReader(str(path))
    try:
        schemas = reader.get_all_timeseries_schemas()
        tables = reader.get_all_table_schemas()
        devices = reader.get_all_devices()
        codec = {}                             # (segments, measurement) -> (encoding, compression)
        for dev in devices:
            ds = schemas.get(dev.path)
            for ts in (ds.get_timeseries_list() if ds else []):
                codec[(tuple(dev.segments), ts.get_timeseries_name())] = (
                    ts.get_encoding_type().name, ts.get_compression_type().name)
        for name, ts in sorted(tables.items()):
            tags = [c.get_column_name() for c in ts.get_columns() if c.get_category() == tsf.ColumnCategory.TAG]
            fields = [(c.get_column_name(), c.get_data_type().name) for c in ts.get_columns()
                      if c.get_category() == tsf.ColumnCategory.FIELD]
            numeric = [(f, d) for f, d in fields if d in TSFILE_NUMERIC]
            for f, d in fields:
                if d not in TSFILE_NUMERIC:
                    skipped.append({"series": f"{name}.{f}", "reason": f"{d} values are not samples"})
            if not numeric:
                continue
            got = {}
            rs = reader.query_table(name, tags + [f for f, _ in numeric], batch_size=65536)
            try:
                while True:
                    b = rs.read_arrow_batch()
                    if b is None or b.num_rows == 0:
                        break
                    cols = b.to_pydict()
                    keys = list(zip(*[cols[t] for t in tags])) if tags else [()] * b.num_rows
                    for f, _ in numeric:
                        for k, t, v in zip(keys, cols["time"], cols[f]):
                            if v is not None:  # a null is a missing point
                                total += 1
                                if total > max_points:
                                    raise ValueError(f"{path.name}: more than --max-points {max_points} points")
                                tv = got.setdefault((k, f), ([], []))
                                tv[0].append(t)
                                tv[1].append(v)
            finally:
                rs.close()
            for (k, f), (t, v) in sorted(got.items(), key=lambda kv: (str(kv[0][0]), kv[0][1])):
                d = dict(numeric)[f]
                series.append(((name,) + tuple(k), "table", f, d, t, v, dict(zip(tags, k))))
        for dev in devices:
            if dev.table_name in tables:
                continue
            for ts in (schemas[dev.path].get_timeseries_list() if dev.path in schemas else []):
                m, d = ts.get_timeseries_name(), ts.get_data_type().name
                if d not in TSFILE_NUMERIC:
                    skipped.append({"series": f"{dev.path}.{m}", "reason": f"{d} values are not samples"})
                    continue
                t, v = [], []
                rs = reader.query_timeseries(dev.path, [m], -2 ** 63, 2 ** 63 - 1)
                try:
                    while rs.next():
                        if not rs.is_null_by_index(2):
                            total += 1
                            if total > max_points:
                                raise ValueError(f"{path.name}: more than --max-points {max_points} points")
                            t.append(rs.get_value_by_index(1))
                            v.append(rs.get_value_by_index(2))
                finally:
                    rs.close()
                series.append((tuple(dev.segments), "tree", m, d, t, v, None))
    finally:
        reader.close()
    out = []
    for segments, model, m, d, times, values, tags in series:
        name = ".".join("null" if x is None else str(x) for x in segments) + "." + m
        canon = json.dumps([list(segments), m], ensure_ascii=False, separators=(",", ":"))
        rid = f"{path.stem}.{name}~{hashlib.sha256(canon.encode()).hexdigest()[:12]}"
        enc, comp = codec.get((tuple(segments), m), (None, None))
        order = sorted(range(len(times)), key=lambda i: times[i])
        t, v, bad = [], [], None
        for i in order:
            if t and times[i] == t[-1]:
                if not same_value(values[i], v[-1]):
                    bad = f"two values at timestamp {times[i]}"
                    break
                continue
            t.append(times[i]); v.append(values[i])
        integer = d in ("INT32", "INT64")
        if bad is None and not integer and not all(math.isfinite(x) for x in v):
            bad = f"{sum(1 for x in v if not math.isfinite(x))} NaN or infinite values (samples must be finite)"
        if bad is None and integer and any(abs(x) > MAX_EXACT_INT for x in v):
            bad = "an integer beyond 2^53 has no exact float64"
        if bad is None and any(abs(x) > 1e9 for x in v):
            bad = "values beyond +/-1e9 (the importer's limit)"
        if bad is None and len(t) < 2:
            bad = "fewer than two points"
        if bad is None and any(abs(x) * resolution >= 2 ** 63 for x in (t[0], t[-1])):
            bad = f"timestamps beyond the int64 nanosecond range at --precision {precision}"
        if bad is None:
            t = [x * resolution for x in t]
            if t[-1] - t[0] >= 2 ** 53:
                bad = "spans more than about 104 days (2^53 ns); split the file"
        if bad:
            skipped.append({"series": name, "reason": bad})
            continue
        rate = influx_rate(t)
        if rate < min_rate:
            skipped.append({"series": name, "reason": f"about {rate:.4g} Hz, below --min-rate {min_rate:g} Hz: a trend, "
                            "best left in IoTDB"})
            continue
        anchors = time_anchors(t, rate)
        anchors = [(n, tn, u, br) for (n, tn, br), u in zip(anchors, anchor_uncertainties(t, rate, anchors, resolution))]
        rel = (np.asarray(t, dtype=np.int64) - t[0]).astype(np.float64) / 1e9
        offset = rel - np.arange(len(t)) / rate
        axis = {"rate_source": "median spacing of the timestamps", "max_offset_s": float(np.max(np.abs(offset))),
                "max_offset_samples": round(float(np.max(np.abs(offset))) * rate, 2),
                "anchors": len(anchors), "blocks": 1 + sum(1 for a in anchors if a[3]), "resolution_ns": resolution}
        meta = {"source": path.name, "format": "tsfile", "model": model, "measurement": m, "data_type": d,
                "encoding": enc, "compression": comp, "timestamp_precision": precision, "start_ns": t[0],
                "start": (datetime(1970, 1, 1, tzinfo=timezone.utc) + timedelta(microseconds=t[0] // 1000))
                .isoformat().replace("+00:00", "Z"), "time_axis": axis}
        if model == "table":
            meta.update(table=segments[0], tags=tags)
        else:
            meta.update(device=".".join(str(x) for x in segments))
        if not integer and enc in TSFILE_LOSSY_FLOAT:
            meta["encoding_note"] = (f"{enc} stores {d} values to a fixed number of decimals (max_point_number, "
                                     "default 2): the file may already differ from what was measured")
        elif d == "DOUBLE" and enc == "CAMEL":
            meta["encoding_note"] = ("CAMEL in tsfile 2.5.1 decodes a page wrongly after a NaN that is not its first "
                                     "value (apache/tsfile#1253); values cannot be checked here")
        out.append(Recording(rid, rate, m, opts.unit or ("counts" if integer else "unknown"), 1.0,
                             np.array(v, dtype=np.float64), meta, [], anchors, t))
    if not out and not skipped:
        raise ValueError(f"{path.name}: no series")
    return out


READERS = {"influx": read_influx, "wav": read_wav, "edf": read_edf, "mseed": read_mseed, "csv": read_csv, "exchange": read_exchange,
           "tdms": read_tdms, "tsfile": read_tsfile}


def recordings(path, opts):
    fmt = opts.format or SUFFIXES.get(path.suffix.lower())
    if fmt not in READERS:
        raise ValueError(f"{path.name}: unknown format (use --format wav|edf|mseed|csv|tdms|exchange|influx|tsfile)")
    recs = READERS[fmt](path, opts)
    for r in recs:
        if not (math.isfinite(r.rate) and r.rate > 0):
            raise ValueError(f"{r.recording_id}: invalid sample rate {r.rate}")
        if r.samples.size == 0 or not np.all(np.isfinite(r.samples)) or np.abs(r.samples).max() > 1e9:
            raise ValueError(f"{r.recording_id}: samples must be finite and within +/-1e9")
        if opts.prefix:
            r.recording_id = opts.prefix + r.recording_id
    return sorted(recs, key=lambda r: r.recording_id)


def chunk_reader(opts):
    """import_files reader: canonical chunks, with each recording's quantum and extractor in its spec."""
    def read(path, config, _mapping):
        for r in recordings(path, opts):
            extractor = r.selected_extractor(opts.extractor)
            spec = (r.rate, r.channel, r.unit, r.metadata, r.quantum, extractor)
            for start in range(0, r.samples.size, config.chunk_size):
                yield r.recording_id, spec, start, np.asarray(r.samples[start:start + config.chunk_size], np.float64)
    return read


def prepare(conn, collection, create):
    if conn.execute("SELECT to_regclass(%s)", (collection,)).fetchone()[0] is None:
        if not create:
            raise ValueError(f"collection {collection} does not exist (use --create)")
        schema, name = collection.split(".", 1) if "." in collection else ("public", collection)
        conn.execute("SELECT morlet_create_stream_collection(%s, %s)", (schema, name))
    if conn.execute("SELECT to_regclass(%s)", (collection + "_envelopes",)).fetchone()[0] is None:
        conn.execute("SELECT morlet_enable_envelopes(%s::regclass)", (collection,))
    conn.commit()


def warnings_of(plan):
    """Recordings whose timestamps depart from start + rate by more than one sample (#393), for the report."""
    w = [{"recording_id": r["recording_id"], "warning": r["time_axis"]["warning"]}
         for r in plan if "warning" in r.get("time_axis", {})]
    return {"warnings": w} if w else {}


def add_context(conn, collection, recs):
    """Context rows of CSV controller columns, one batch per recording (#388). Enables context if needed."""
    if conn.execute("SELECT to_regclass(%s)", (collection + "_ctx",)).fetchone()[0] is None:
        conn.execute("SELECT morlet_enable_context(%s::regclass)", (collection,))
    n = 0
    for r in recs:
        if not r.context:
            continue
        rows = [{"recording_id": r.recording_id, "key": k, "value": v, "start_sample": a, "end_sample": b}
                for k, v, a, b in r.context]
        conn.execute("SELECT morlet_add_context(%s::regclass, %s, %s::jsonb)",
                     (collection, f"import-{r.recording_id}", json.dumps(rows)))
        n += len(rows)
    conn.commit()
    return n


def add_time_anchors(conn, collection, recs, source, batch_rows=10000):
    """Time anchors of each recording (#393, #383), in batches of batch_rows; a rerun repeats identical batches (no-ops).
    Enables anchors if needed. Returns the number written (revisions included), or None when the server has no time
    anchors (SQL < 0.3.13).

    A batch an earlier importer wrote with a smaller uncertainty (before #561 it declared only the column's
    resolution) is brought up to date by revising those anchors (morlet_revise_time_anchor keeps the earlier rows):
    the same samples, times, breaks and source with a wider uncertainty. Any other difference is refused."""
    import psycopg
    if conn.execute("SELECT to_regproc('public.morlet_add_time_anchors') IS NULL").fetchone()[0]:
        return None
    if anchor_table(conn, collection) is None:
        conn.execute("SELECT morlet_enable_time_anchors(%s::regclass)", (collection,))
    n = 0
    for r in recs:
        for k in range(0, len(r.anchors), batch_rows):
            rows = [{"recording_id": r.recording_id, "sample_offset": s, "utc_ns": str(t), "uncertainty_ns": u,
                     "source": f"import:{source[r.recording_id]}", "break_before": bool(b)}
                    for s, t, u, b in r.anchors[k:k + batch_rows]]
            batch = f"import-anchors-{r.recording_id}-{k // batch_rows}"
            try:
                with conn.transaction():
                    n += conn.execute("SELECT morlet_add_time_anchors(%s::regclass, %s, %s::jsonb)",
                                      (collection, batch, json.dumps(rows))).fetchone()[0]
            except psycopg.errors.RaiseException as exc:
                if "already exists with different rows" not in str(exc):
                    raise
                n += widen_time_anchors(conn, collection, r.recording_id, batch, rows)
    conn.commit()
    return n


def anchor_table(conn, collection):
    """The collection's time-anchor table as a quoted name, or None (from the catalog, so quoted or mixed-case
    collection names work)."""
    return conn.execute("SELECT to_regclass(format('%%I.%%I', n.nspname, c.relname || '_time_anchors'))::text "
                        "FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE c.oid = %s::regclass",
                        (collection,)).fetchone()[0]


def widen_time_anchors(conn, collection, recording_id, batch, rows):
    """Revise the active anchors at rows' samples to rows' uncertainty where only that is smaller (#561); the number
    revised. Raises ValueError when the active anchors differ otherwise, or are missing."""
    table = anchor_table(conn, collection)
    active = {int(s): (a, int(t), int(u), src, bool(b)) for a, s, t, u, src, b in conn.execute(
        f"SELECT x.anchor_id, x.sample_offset, x.utc_ns, x.uncertainty_ns, x.source, x.break_before FROM {table} x "
        f"WHERE x.recording_id=%s AND x.sample_offset = ANY(%s) AND NOT x.retracted "
        f"AND NOT EXISTS (SELECT 1 FROM {table} y WHERE y.supersedes=x.anchor_id)",
        (recording_id, [row["sample_offset"] for row in rows])).fetchall()}
    widen = []
    for row in rows:
        have = active.get(row["sample_offset"])
        if have is None or (have[1], have[3], have[4]) != (int(row["utc_ns"]), row["source"], row["break_before"]):
            raise ValueError(f"time anchor batch {batch} of {recording_id} was written with other anchors; this "
                             f"import's anchors differ at sample {row['sample_offset']} (revise or retract them with "
                             f"morlet_revise_time_anchor)")
        if have[2] < row["uncertainty_ns"]:
            widen.append((have[0], row["uncertainty_ns"]))
    for anchor_id, u in widen:
        conn.execute("SELECT morlet_revise_time_anchor(%s::regclass, %s, %s::jsonb)",
                     (collection, anchor_id, json.dumps({"uncertainty_ns": u})))
    return len(widen)


def build(conn, collection, ids, window, probes):
    """Build envelopes for ids; with probes, probe search too. When probe search is not yet enabled, it is enabled
    after the envelopes are built, so its index is built in bulk: maintaining it one window at a time made builds
    several times slower (#718). On a collection that already has it, each build adds its windows' probe rows."""
    built = {}
    enable_after = False
    if probes:
        has_vector = conn.execute("SELECT 1 FROM pg_extension WHERE extname = 'vector'").fetchone()
        if not has_vector:
            raise ValueError("--probes needs pgvector (CREATE EXTENSION vector)")
        enable_after = conn.execute("SELECT morlet_envelope_probe_relation(%s::regclass, %s) IS NULL",
                                    (collection, window)).fetchone()[0]
        conn.commit()
    for rid in ids:
        total = 0
        while True:
            n = conn.execute("SELECT morlet_build_envelopes(%s::regclass, %s, %s, %s)",
                             (collection, rid, window, window // 2)).fetchone()[0]
            conn.commit()
            total += n
            if n == 0:
                break
        built[rid] = total
    if enable_after:
        try:
            conn.execute("SELECT morlet_enable_envelope_probes(%s::regclass, %s)", (collection, window))
            conn.commit()
        except Exception as exc:
            conn.rollback()
            if "already enabled" not in str(exc):
                raise
            fill_probe_backlog(conn, collection, ids, window)
    return built


def fill_probe_backlog(conn, collection, ids, window):
    """Probe search was enabled by another session during the builds. A build that started before its enable and
    took the window-by-window path (episodic memory) wrote no probe rows, so add the missing rows of these
    recordings, with the statement morlet_build_envelopes uses (docs/runbooks.md). Returns the number added."""
    probes, envelopes, vschema = conn.execute(
        "SELECT morlet_envelope_probe_relation(%s::regclass, %s)::text, morlet_envelope_relation(%s::regclass)::text, "
        "(SELECT quote_ident(e.extnamespace::regnamespace::text) FROM pg_extension e WHERE e.extname = 'vector')",
        (collection, window, collection)).fetchone()
    n = conn.execute(
        f"INSERT INTO {probes} SELECT e.recording_id, e.window_size, e.start_sample, "
        f"morlet_envelope_decode(e.envelope)::{vschema}.halfvec FROM {envelopes} e "
        f"WHERE e.recording_id = ANY(%s) AND e.window_size = %s AND NOT EXISTS (SELECT 1 FROM {probes} p "
        f"WHERE p.recording_id = e.recording_id AND p.start_sample = e.start_sample) ON CONFLICT DO NOTHING",
        (list(ids), window)).rowcount
    conn.commit()
    return n


def first_search(opts, plan, built, has_similar=True):
    """A query to run right after the import: the ten intervals most similar to one window of the
    longest recording. morlet_search_similar (SQL 0.3.2) uses probe search when it is enabled, else exact
    search. On older servers exact search refuses more eligible windows than its default max_candidates
    (4096), so the cap is given explicitly there."""
    first = max(plan, key=lambda r: r["samples"])
    start = max(0, (first["samples"] // 2 // opts.window) * opts.window)
    args = f"'{opts.collection}', '{first['recording_id']}', {start}, {start + opts.window}, '{{}}'::jsonb, 10"
    if has_similar:
        return f"SELECT * FROM morlet_search_similar({args});"
    if opts.probes:
        return f"SELECT * FROM morlet_search_envelope_probes({args});"
    total = sum(built.values()) if built else 0
    return f"SELECT * FROM morlet_search_envelope_interval({args}, 0.075, true, true, {max(4096, 2 * total)});"


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("files", nargs="+", type=Path)
    p.add_argument("--collection", required=True, help="schema.name, e.g. public.signals")
    p.add_argument("--create", action="store_true", help="create the collection if it does not exist")
    p.add_argument("--dsn", default=os.environ.get("DATABASE_URL", ""))
    p.add_argument("--format", choices=sorted(READERS), help="override detection by file suffix")
    p.add_argument("--rate", type=float, help="CSV: samples per second")
    p.add_argument("--time-column", help="CSV: time column (ISO 8601 or seconds); gives the start time and, "
                   "without --rate, the rate from the median row spacing")
    p.add_argument("--time-origin", help="CSV: UTC time (ISO 8601) of 0 in a time column of seconds; with it, "
                   "relative times give time anchors too")
    p.add_argument("--anchor-tolerance-s", type=float, help="CSV: largest departure of a timestamp from the anchor "
                   "line before a new anchor is added, and the step departure that starts a new block "
                   "(default: half a sample period)")
    p.add_argument("--no-anchors", action="store_true", help="CSV: do not write time anchors from the time column")
    p.add_argument("--context-columns", help="CSV: comma-separated controller columns (e.g. program,block) stored "
                   "as context on every signal of the file, not as recordings")
    p.add_argument("--unit", help="override the unit")
    p.add_argument("--precision", choices=sorted(influx_lp.PRECISION_NS),
                   help="influx: unit of the line-protocol timestamps (default ns, as exports write them); tsfile: "
                   "unit of the file's timestamps (required: the file does not record it)")
    p.add_argument("--min-rate", type=float, default=100.0,
                   help="influx, tsfile: series sampled slower than this (Hz) are trends and are left out (default 100)")
    p.add_argument("--max-points", type=int, default=10_000_000,
                   help="influx, tsfile: refuse files with more points than this (default 10 million, about 1 GB of memory)")
    p.add_argument("--tdms-values", choices=["scaled", "raw"], default="scaled",
                   help="TDMS: store scaled (physical) values or the raw stored values")
    p.add_argument("--prefix", default="", help="prefix for recording identifiers")
    p.add_argument("--extractor", choices=sorted(RATE_DOMAINS),
                   help="override segment features (default: exchange file setting, otherwise by sample rate)")
    p.add_argument("--window", type=int, default=4096, help="envelope window for search (power of two, 512..32768)")
    p.add_argument("--probes", action="store_true", help="enable probe search (needs pgvector)")
    p.add_argument("--no-build", action="store_true", help="append only; build envelopes later")
    p.add_argument("--dry-run", action="store_true", help="read and validate files, print what would be imported")
    opts = p.parse_args(argv)
    SKIPPED.clear()                    # this run's skips only (main may be called repeatedly in one process)
    try:
        recs = [(f.name, r) for f in opts.files for r in recordings(f, opts)]
        check_unique(recs)
        plan = [{"file": f, "recording_id": r.recording_id, "rate_hz": r.rate, "channel": r.channel, "unit": r.unit,
                 "samples": int(r.samples.size), "quantum": r.quantum,
                 "extractor": r.selected_extractor(opts.extractor),
                 **({"time_axis": r.metadata["time_axis"]} if "time_axis" in r.metadata else {}),
                 **({"context_rows": len(r.context)} if r.context else {})} for f, r in recs]
        skipped = [dict(s, file=Path(f).name, path=f) for f in sorted(SKIPPED) for s in SKIPPED[f]]
        if not plan:
            print(json.dumps({"status": "nothing to import", "skipped": skipped}, indent=2), file=sys.stderr)
            return 1
        if opts.dry_run:
            print(json.dumps({"status": "dry-run", "recordings": plan, **({"skipped": skipped} if skipped else {}),
                              **warnings_of(plan)}, indent=2))
            return 0
        import psycopg
        with psycopg.connect(opts.dsn) as conn:
            prepare(conn, opts.collection, opts.create)
        report = import_files(opts.files, opts.collection, Config(), dsn=opts.dsn, reader=chunk_reader(opts))
        report["recordings"] = plan
        if skipped:
            report["skipped"] = skipped
        report.update(warnings_of(plan))
        if any(r.context for _f, r in recs):
            with psycopg.connect(opts.dsn) as conn:
                report["context_rows"] = add_context(conn, opts.collection, [r for _f, r in recs])
        if any(r.anchors for _f, r in recs):
            with psycopg.connect(opts.dsn) as conn:
                written = add_time_anchors(conn, opts.collection, [r for _f, r in recs],
                                           {r.recording_id: f for f, r in recs})
            report["time_anchors"] = ("not written: the server has no time anchors (SQL 0.3.13 or later needed)"
                                      if written is None else written)
        with psycopg.connect(opts.dsn) as conn:
            if not opts.no_build:
                report["envelopes_built"] = build(conn, opts.collection, [r["recording_id"] for r in plan],
                                                  opts.window, opts.probes)
            has_similar = conn.execute("SELECT to_regproc('public.morlet_search_similar') IS NOT NULL").fetchone()[0]
        report["try"] = first_search(opts, plan, report.get("envelopes_built", {}), has_similar)
    except ImportFailure as exc:
        print(json.dumps(exc.report, indent=2), file=sys.stderr)
        return 1
    except (ValueError, OSError) as exc:
        print(json.dumps({"status": "failed", "error": str(exc)}), file=sys.stderr)
        return 1
    print(json.dumps(report, indent=2, default=str))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
