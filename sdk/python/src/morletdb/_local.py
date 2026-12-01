"""The embedded edition (#351, experimental): a MorletDB file on SQLite, in this process, with no server.

    import morletdb
    with morletdb.open("line3.morlet") as db:
        db.ingest("pump-7/accel-x", samples, sample_rate_hz=25_600, channel="accel-x", unit="m/s^2")
        iv = db.read("pump-7/accel-x", 40_960, 45_056)          # the stored samples, bit for bit
        st = db.stats("pump-7/accel-x", 0, 1_000_000)           # as pg_morlet's morlet_interval_stats

The file holds the same chunks as pg_morlet (same bytes), so the statistics are the same bit for bit. The native
library (crates/morlet-sqlite, SQLite included) is looked up at MORLETDB_SQLITE_LIB, then in `_lib/`.
"""
from __future__ import annotations

import ctypes
import json
import operator
import os
import sys
import time
from datetime import datetime
from pathlib import Path
from typing import Any, Mapping

import numpy as np

from ._client import _iso, _meta_start_ns, _samples, _start_ns
from ._errors import (ConflictError, DatabaseError, InvalidInputError, NotFoundError, StorageIOError,
                      StorageReserveError, UnsupportedError)
from ._types import Interval, IntervalRef, IntervalStats, Recording

ABI_VERSION = 1
CHUNK_SIZE = 4096
BATCH = 262_144
_NAMES = {"darwin": "libmorlet_sqlite.dylib", "win32": "morlet_sqlite.dll"}
_P, _C, _D, _I64 = ctypes.c_void_p, ctypes.c_char_p, ctypes.c_double, ctypes.c_int64
_I64_MAX = 2**63 - 1
_U64_MAX = 2**64 - 1
MAX_READ = 1 << 24      # crates/morlet-sqlite MAX_READ: the most samples one read returns


def _cstr(name: str, value: Any) -> bytes:
    """A str argument as the NUL-terminated UTF-8 the C ABI reads (#675): an embedded NUL would end the string
    early and name a different recording, channel or unit, so it is refused before any native call."""
    if not isinstance(value, str):
        raise InvalidInputError(f"{name} must be a str")
    if "\0" in value:
        raise InvalidInputError(f"{name} must not contain a NUL character")
    try:
        return value.encode()
    except UnicodeEncodeError:
        raise InvalidInputError(f"{name} is not valid Unicode (a lone surrogate)") from None


def _sample(name: str, value: Any) -> int:
    """A sample coordinate as the int64 the C ABI takes (#676): ctypes wraps Python ints modulo 2**64, so a
    coordinate outside 0..2**63-1 (or a bool, float or other non-integer) is refused before any native call."""
    if isinstance(value, (bool, np.bool_)):
        raise InvalidInputError(f"{name} must be an integer, not a bool")
    try:
        v = operator.index(value)
    except TypeError:
        raise InvalidInputError(f"{name} must be an integer") from None
    if not 0 <= v <= _I64_MAX:
        raise InvalidInputError(f"{name} must be in 0..{_I64_MAX}")
    return v


def _path(path: str | os.PathLike) -> bytes:
    p = os.fsencode(path)
    if b"\0" in p:
        raise InvalidInputError("path must not contain a NUL character")
    return p


def _guard_options(min_free_bytes: Any, min_free_percent: Any, forbid_filesystem_of: Any):
    """The storage guard's arguments as the C ABI takes them (#689), checked before any native call."""
    nbytes = 0
    if min_free_bytes is not None:
        if isinstance(min_free_bytes, (bool, np.bool_)):
            raise InvalidInputError("min_free_bytes must be an integer, not a bool")
        try:
            nbytes = operator.index(min_free_bytes)
        except TypeError:
            raise InvalidInputError("min_free_bytes must be an integer") from None
        if not 0 <= nbytes <= _U64_MAX:
            raise InvalidInputError(f"min_free_bytes must be in 0..{_U64_MAX}")
    pct = 0.0
    if min_free_percent is not None:
        if (isinstance(min_free_percent, (bool, np.bool_, complex, np.complexfloating))
                or not isinstance(min_free_percent, (int, float, np.number))):
            raise InvalidInputError("min_free_percent must be a real number")
        pct = float(min_free_percent)
        if not 0.0 <= pct < 100.0:          # also refuses NaN
            raise InvalidInputError("min_free_percent must be in [0, 100)")
    forbid: list[bytes] = []
    if forbid_filesystem_of is not None:
        if isinstance(forbid_filesystem_of, (str, bytes, os.PathLike)):
            raise InvalidInputError("forbid_filesystem_of must be a list of paths, not one path")
        try:
            items = list(forbid_filesystem_of)
        except TypeError:
            raise InvalidInputError("forbid_filesystem_of must be a list of paths") from None
        for p in items:
            if not isinstance(p, (str, os.PathLike)):
                raise InvalidInputError("forbid_filesystem_of must hold str or os.PathLike paths")
            forbid.append(_path(p))
    return nbytes, pct, forbid


def _load() -> ctypes.CDLL:
    paths = [Path(os.environ["MORLETDB_SQLITE_LIB"])] if os.environ.get("MORLETDB_SQLITE_LIB") else []
    paths.append(Path(__file__).resolve().parent / "_lib" / _NAMES.get(sys.platform, "libmorlet_sqlite.so"))
    for p in paths:
        if p.exists():
            lib = ctypes.CDLL(str(p))
            break
    else:
        raise UnsupportedError("the embedded edition needs the morlet-sqlite library (a platform wheel, or "
                               "MORLETDB_SQLITE_LIB pointing at a build of crates/morlet-sqlite)")
    lib.morlet_sqlite_abi_version.restype = ctypes.c_uint32
    if lib.morlet_sqlite_abi_version() != ABI_VERSION:
        raise UnsupportedError("morlet-sqlite library interface version differs")
    sig = {"open": [_C, ctypes.c_int32, ctypes.POINTER(_P)],
           "create_recording": [_P, _C, _D, _C, _C, _D, _C],
           "append": [_P, _C, _I64, _P, ctypes.c_size_t, ctypes.c_uint32, ctypes.POINTER(_I64)],
           "append_chunks": [_P, _C, _I64, _P, ctypes.c_size_t, _P, ctypes.c_size_t, ctypes.POINTER(_I64)],
           "read": [_P, _C, _I64, _I64, _P, ctypes.c_size_t],
           "stats": [_P, _C, _I64, _I64, _P],
           "info_json": [_P, _P, ctypes.c_size_t, ctypes.POINTER(ctypes.c_size_t)]}
    for name, args in sig.items():
        f = getattr(lib, "morlet_sqlite_" + name)
        f.argtypes, f.restype = args, ctypes.c_int32
    # the storage guard (#689) is an addition to ABI 1: an older library lacks it, and only the guard needs it
    optional = {"open_guarded": [_C, ctypes.c_int32, ctypes.c_uint64, _D, ctypes.POINTER(_C), ctypes.c_size_t,
                                 ctypes.POINTER(_P)],
                "storage_status_json": [_P, _P, ctypes.c_size_t, ctypes.POINTER(ctypes.c_size_t)],
                "create_recording_and_append": [_P, _C, _D, _C, _C, _D, _C, _P, ctypes.c_size_t, ctypes.c_uint32,
                                                ctypes.POINTER(_I64)],
                # file format 2 and declarative retention (#689)
                "open_with": [_C, _C, ctypes.POINTER(_P)],
                "format_version": [_P, ctypes.POINTER(_I64)],
                "upgrade_format": [_P, ctypes.POINTER(ctypes.c_int32)],
                "set_retention_policy": [_P, _C, _C, _I64, ctypes.POINTER(_I64)],
                "retention_policy_json": [_P, _P, ctypes.c_size_t, ctypes.POINTER(ctypes.c_size_t)],
                "pin": [_P, _C, ctypes.c_int32, _C, _I64],
                "retention": [_P, ctypes.c_int32, _I64, _P, ctypes.c_size_t, ctypes.POINTER(ctypes.c_size_t)],
                "last_retention_json": [_P, _P, ctypes.c_size_t, ctypes.POINTER(ctypes.c_size_t)]}
    for name, args in optional.items():
        f = getattr(lib, "morlet_sqlite_" + name, None)
        if f is not None:
            f.argtypes, f.restype = args, ctypes.c_int32
    lib.morlet_sqlite_close.argtypes, lib.morlet_sqlite_close.restype = [_P], None
    lib.morlet_sqlite_last_error.argtypes = [_P, ctypes.c_size_t]
    lib.morlet_sqlite_last_error.restype = ctypes.c_size_t
    return lib


_LIB: ctypes.CDLL | None = None


def _lib() -> ctypes.CDLL:
    global _LIB
    if _LIB is None:
        _LIB = _load()
    return _LIB


def _native(name: str):
    f = getattr(_lib(), "morlet_sqlite_" + name, None)
    if f is None:
        raise UnsupportedError(f"the morlet-sqlite library is too old for {name} (storage guard, file format 2 "
                               "and retention, #689)")
    return f


def _json_out(f, *args) -> Any:
    """Calls a native function that writes JSON into a buffer (size it first, then fetch)."""
    n = ctypes.c_size_t(0)
    _check(f(*args, None, 0, ctypes.byref(n)))
    buf = ctypes.create_string_buffer(n.value + 1)
    _check(f(*args, buf, len(buf), ctypes.byref(n)))
    return json.loads(buf.value.decode())


def _now_ns(now: Any) -> int:
    if now is None:
        return time.time_ns()
    ns = _start_ns(now)
    if ns is None or not -(1 << 63) <= ns < (1 << 63):
        raise InvalidInputError("now must be a timezone-aware datetime or integer nanoseconds within int64")
    return ns


def _check(code: int) -> None:
    if code == 0:
        return
    lib = _lib()
    buf = ctypes.create_string_buffer(lib.morlet_sqlite_last_error(None, 0) + 1)
    lib.morlet_sqlite_last_error(buf, len(buf))
    msg = buf.value.decode(errors="replace")
    if code == -1:
        if msg.startswith("storage reserve reached"):
            raise StorageReserveError(msg)
        if msg.startswith("storage I/O error"):
            raise StorageIOError(msg)
        if msg.startswith("no recording"):
            raise NotFoundError(msg)
        if "exists" in msg or "must start at the recording's end" in msg:
            raise ConflictError(msg)
        raise InvalidInputError(msg)
    raise DatabaseError(msg)


class LocalStore:
    """A MorletDB file (SQLite) opened in this process. Every append is one durable transaction
    (`durability="full"`, the default; `"normal"` may lose the newest appends on a power loss, never older
    ones). One writer at a time per file; readers may run alongside (WAL).

    The storage guard (#689, off by default): with `min_free_bytes` and/or `min_free_percent` (the larger
    applies), an append or a new recording that would leave less free space on the file's filesystem is refused
    with StorageReserveError; reads go on. The refused transaction changes nothing, but `append` commits one
    transaction per 262,144 samples, so a refusal keeps the batches committed before it; an identical retry of the
    same `append` replays them as no-ops and resumes. With `forbid_filesystem_of=[paths]`, opening is refused when
    the file is on the same filesystem as one of the paths. When the guard cannot read the filesystem (free space,
    a size or a filesystem identity), it refuses with StorageIOError."""

    def __init__(self, path: str | os.PathLike, durability: str = "full", *, min_free_bytes: int | None = None,
                 min_free_percent: float | None = None,
                 forbid_filesystem_of: list[str | os.PathLike] | None = None, file_format: int | None = None):
        if durability not in ("full", "normal"):
            raise InvalidInputError("durability must be 'full' or 'normal'")
        raw = _path(path)
        nbytes, pct, forbid = _guard_options(min_free_bytes, min_free_percent, forbid_filesystem_of)
        self.path = os.fsdecode(raw)      # the file actually opened, also for a PathLike whose str() differs
        self._h = _P()
        d = 0 if durability == "full" else 1
        if file_format is not None:
            if isinstance(file_format, bool) or file_format not in (1, 2):
                raise InvalidInputError("file_format must be 1 or 2")
            opts: dict[str, Any] = {"durability": durability, "file_format": int(file_format)}
            if min_free_bytes is not None:
                opts["min_free_bytes"] = nbytes
            if min_free_percent is not None:
                opts["min_free_percent"] = pct
            if forbid_filesystem_of is not None:
                opts["forbid_filesystem_of"] = [os.fsdecode(f) for f in forbid]
            _check(_native("open_with")(raw, json.dumps(opts).encode(), ctypes.byref(self._h)))
        elif min_free_bytes is None and min_free_percent is None and forbid_filesystem_of is None:
            _check(_lib().morlet_sqlite_open(raw, d, ctypes.byref(self._h)))
        else:
            arr = (_C * max(len(forbid), 1))(*forbid)
            _check(_native("open_guarded")(raw, d, nbytes, pct, arr, len(forbid), ctypes.byref(self._h)))

    def close(self) -> None:
        if self._h:
            _lib().morlet_sqlite_close(self._h)
            self._h = _P()

    def __enter__(self) -> "LocalStore":
        return self

    def __exit__(self, *exc) -> None:
        self.close()

    def _handle(self) -> ctypes.c_void_p:
        if not self._h:
            raise InvalidInputError("the store is closed")
        return self._h

    def storage_status(self) -> dict[str, Any]:
        """The storage guard's view of the file's filesystem: `free_bytes`, `total_bytes`, `reserve_bytes`,
        `file_bytes`, `wal_bytes`, `reusable_bytes` (free pages inside the file, reused first) and `state` ("ok"; "warning" below twice the reserve; "refusing" below the
        reserve). No time estimate: the library knows no write rate."""
        return _json_out(_native("storage_status_json"), self._handle())

    # --- file format 2 and declarative retention (#689) ---------------------------------------------------------
    @property
    def format_version(self) -> int:
        """The file's format: 2 for new files, 1 for files created by older versions or with `file_format=1`."""
        out = _I64(0)
        _check(_native("format_version")(self._handle(), ctypes.byref(out)))
        return out.value

    def upgrade_format(self) -> bool:
        """Upgrades a format-1 file to format 2 (returns True), or leaves a format-2 file (False). Readers that
        only know format 1 cannot open the file afterwards."""
        changed = ctypes.c_int32(0)
        _check(_native("upgrade_format")(self._handle(), ctypes.byref(changed)))
        return bool(changed.value)

    def set_retention_policy(self, policy: Mapping[str, Any] | str, *, set_by: str = "",
                             now: datetime | int | None = None) -> int:
        """Stores a new version of the declarative retention policy (a `morlet-retention/1` document, see
        docs/embedded-edition.md) and returns its version. The document is checked first; unknown keys are refused.
        `{"schema": "morlet-retention/1", "rules": []}` deletes nothing."""
        try:
            doc = policy if isinstance(policy, str) else json.dumps(policy, allow_nan=False)
        except (TypeError, ValueError) as e:
            raise InvalidInputError(f"the retention policy is not JSON: {e}") from None
        out = _I64(0)
        _check(_native("set_retention_policy")(self._handle(), _cstr("policy", doc), _cstr("set_by", set_by),
                                                _now_ns(now), ctypes.byref(out)))
        return out.value

    def retention_policy(self) -> dict[str, Any] | None:
        """The current policy as `{"version": n, "document": {...}}`, or None."""
        return _json_out(_native("retention_policy_json"), self._handle())

    def pin(self, recording_id: str, reason: str, *, now: datetime | int | None = None) -> None:
        """Protects a recording from every retention rule until `unpin`."""
        _check(_native("pin")(self._handle(), _cstr("recording_id", recording_id), 1, _cstr("reason", reason),
                              _now_ns(now)))

    def unpin(self, recording_id: str) -> None:
        _check(_native("pin")(self._handle(), _cstr("recording_id", recording_id), 0, None, 0))

    def plan_retention(self, *, now: datetime | int | None = None) -> dict[str, Any]:
        """What the policy would delete now (nothing is deleted): `deletions` (recording, rule, reason, samples,
        bytes), `unmet` limits and the number of recordings `without_start_time` (never deleted)."""
        return _json_out(_native("retention"), self._handle(), 0, _now_ns(now))

    def apply_retention(self, *, now: datetime | int | None = None) -> dict[str, Any]:
        """Applies the policy: deletes whole recordings, oldest first, and logs each in the file's `retention_log`.
        Returns the report of what was deleted. Without a policy nothing is deleted."""
        f, h = _native("retention"), self._handle()
        n = ctypes.c_size_t(0)
        buf = ctypes.create_string_buffer(1 << 16)
        _check(f(h, 1, _now_ns(now), buf, len(buf), ctypes.byref(n)))
        if n.value < len(buf):
            return json.loads(buf.value.decode())
        return _json_out(_native("last_retention_json"), h)     # never apply twice to size the buffer

    def recordings(self) -> list[Recording]:
        n = ctypes.c_size_t(0)
        _check(_lib().morlet_sqlite_info_json(self._handle(), None, 0, ctypes.byref(n)))
        buf = ctypes.create_string_buffer(n.value + 1)
        _check(_lib().morlet_sqlite_info_json(self._handle(), buf, len(buf), ctypes.byref(n)))
        out = []
        for r in json.loads(buf.value.decode())["recordings"]:
            meta = r["metadata"]
            out.append(Recording(self.path, r["recording_id"], r["sample_rate_hz"], r["channel"], r["unit"],
                                 int(r["end_sample"]), _meta_start_ns(meta), meta))
        return out

    def recording(self, recording_id: str) -> Recording:
        for r in self.recordings():
            if r.recording_id == recording_id:
                return r
        raise NotFoundError(f"no recording {recording_id!r}")

    def ingest(self, recording_id: str, samples: Any, *, sample_rate_hz: float, channel: str, unit: str,
               start_time: datetime | int | None = None, metadata: Mapping[str, Any] | None = None,
               sample_quantum: float | None = None) -> Recording:
        """Store a complete waveform as a new recording, as Client.ingest does (without search envelopes).

        The recording and its first 262,144 samples are committed in one transaction, so a refused first batch
        (for example by the storage guard) creates no recording. Later batches commit one by one: if one is
        refused, the recording keeps the samples before it, and `append(recording_id, 0, samples)` resumes."""
        rid, ch, un = _cstr("recording_id", recording_id), _cstr("channel", channel), _cstr("unit", unit)
        x = _samples(samples)
        meta = dict(metadata or {})
        ns = _start_ns(start_time)
        if ns is not None:
            for key in ("start", "start_ns"):
                if key in meta:
                    raise InvalidInputError(f"metadata[{key!r}] is set from start_time; do not pass both")
            meta.update({"start": _iso(ns), "start_ns": ns})
        quantum = 1.0 if sample_quantum is None else float(sample_quantum)
        meta_json = json.dumps(meta).encode()
        create_and_append = getattr(_lib(), "morlet_sqlite_create_recording_and_append", None)
        if create_and_append is None:      # an older library: two steps
            _check(_lib().morlet_sqlite_create_recording(
                self._handle(), rid, float(sample_rate_hz), ch, un, quantum, meta_json))
            self.append(recording_id, 0, x)
        else:
            first = x[:BATCH]
            end = ctypes.c_int64(-1)
            _check(create_and_append(self._handle(), rid, float(sample_rate_hz), ch, un, quantum, meta_json,
                                     first.ctypes.data, first.size, CHUNK_SIZE, ctypes.byref(end)))
            if x.size > BATCH:
                self.append(recording_id, BATCH, x[BATCH:])
        return self.recording(recording_id)

    def ingest_empty(self, recording_id: str, *, sample_rate_hz: float, channel: str, unit: str,
                     metadata: Mapping[str, Any] | None = None, sample_quantum: float = 1.0) -> None:
        """Create a recording without samples (metadata stored as given)."""
        rid, ch, un = _cstr("recording_id", recording_id), _cstr("channel", channel), _cstr("unit", unit)
        _check(_lib().morlet_sqlite_create_recording(
            self._handle(), rid, float(sample_rate_hz), ch, un, float(sample_quantum), json.dumps(dict(metadata or {})).encode()))

    def append_chunks(self, recording_id: str, start_sample: int, samples: Any, lengths: list[int]) -> int:
        """Append with the chunk boundaries given (lengths 1..32768 adding up to len(samples)), in one durable
        transaction; used to reproduce another store's chunk layout. Returns the recording's new end."""
        rid, start = _cstr("recording_id", recording_id), _sample("start_sample", start_sample)
        x = _samples(samples)
        _sample("start_sample + len(samples)", start + x.size)
        ls = np.ascontiguousarray(lengths, dtype=np.uint32)
        end = ctypes.c_int64(-1)
        _check(_lib().morlet_sqlite_append_chunks(self._handle(), rid, start,
                                                  x.ctypes.data, x.size, ls.ctypes.data, ls.size, ctypes.byref(end)))
        return int(end.value)

    def append(self, recording_id: str, start_sample: int, samples: Any) -> int:
        """Append at the recording's end (an identical replay of stored samples is a no-op); one transaction per
        262,144 samples, so a refused batch keeps the ones committed before it, and an identical retry of the same
        call resumes. Returns the recording's new end."""
        rid, start = _cstr("recording_id", recording_id), _sample("start_sample", start_sample)
        x = _samples(samples)
        _sample("start_sample + len(samples)", start + x.size)
        end = ctypes.c_int64(-1)
        for s in range(0, x.size, BATCH):
            part = x[s:s + BATCH]
            _check(_lib().morlet_sqlite_append(self._handle(), rid, start + s,
                                               part.ctypes.data, part.size, CHUNK_SIZE, ctypes.byref(end)))
        return int(end.value)

    def read(self, recording_id: str, start_sample: int, end_sample: int) -> Interval:
        rid = _cstr("recording_id", recording_id)
        start_sample, end_sample = _sample("start_sample", start_sample), _sample("end_sample", end_sample)
        if end_sample <= start_sample:
            raise InvalidInputError("end_sample must be greater than start_sample")
        # the recording's end bounds the allocation: an interval past it is refused like the native read does
        if end_sample - start_sample > MAX_READ:
            raise InvalidInputError(f"a read returns at most {MAX_READ} samples")
        rec = self.recording(recording_id)
        if end_sample > rec.samples:
            raise InvalidInputError("the interval extends past the end of the recording")
        out = np.empty(end_sample - start_sample, dtype=np.float64)
        _check(_lib().morlet_sqlite_read(self._handle(), rid, start_sample, end_sample, out.ctypes.data, out.size))
        return Interval(IntervalRef(self.path, recording_id, start_sample, end_sample), out, rec)

    def stats(self, recording_id: str, start_sample: int, end_sample: int) -> IntervalStats:
        rid = _cstr("recording_id", recording_id)
        start_sample, end_sample = _sample("start_sample", start_sample), _sample("end_sample", end_sample)
        out = (ctypes.c_double * 5)()
        _check(_lib().morlet_sqlite_stats(self._handle(), rid, start_sample, end_sample, out))
        return IntervalStats(int(out[0]), out[1], out[2], out[3], out[4])


def open(path: str | os.PathLike, durability: str = "full", *, min_free_bytes: int | None = None,  # noqa: A001
         min_free_percent: float | None = None,
         forbid_filesystem_of: list[str | os.PathLike] | None = None,
         file_format: int | None = None) -> LocalStore:
    """Open (or create) a MorletDB file: the embedded edition, no server needed. The keyword arguments set the
    storage guard (see LocalStore); without them, nothing is checked. A new file is format 2 unless
    `file_format=1` asks for format 1 (for readers that only know format 1); an existing file keeps its format."""
    return LocalStore(path, durability, min_free_bytes=min_free_bytes, min_free_percent=min_free_percent,
                      forbid_filesystem_of=forbid_filesystem_of, file_format=file_format)
