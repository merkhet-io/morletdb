"""Result types. All intervals are half-open sample ranges [start_sample, end_sample) of one recording."""
from __future__ import annotations

from dataclasses import dataclass, field
from datetime import datetime, timedelta, timezone
from typing import Any, Literal

import numpy as np

_EPOCH = datetime(1970, 1, 1, tzinfo=timezone.utc)


@dataclass(frozen=True)
class SearchProgress:
    """Visible rows for one envelope grid. A disabled probe index has probe_windows=None."""
    collection: str
    recording_id: str
    window: int
    stride: int
    received_samples: int
    envelope_windows: int
    probe_windows: int | None
    off_grid_windows: int

    @property
    def expected_windows(self) -> int:
        return max(0, 1 + (self.received_samples - self.window) // self.stride)

    @property
    def complete(self) -> bool:
        return (self.off_grid_windows == 0 and self.envelope_windows == self.expected_windows
                and self.probe_windows in (None, self.expected_windows))


@dataclass(frozen=True)
class Recording:
    """A stored recording: one uniformly sampled channel.

    `samples` is the number of samples stored so far. `start_ns` is the UTC time of sample 0 in integer
    nanoseconds since the Unix epoch, or None when the recording has no start time.
    """
    collection: str
    recording_id: str
    sample_rate_hz: float
    channel: str
    unit: str
    samples: int
    start_ns: int | None
    metadata: dict[str, Any] = field(repr=False)

    @property
    def start_time(self) -> datetime | None:
        """Start time as a UTC datetime (microsecond resolution; `start_ns` is exact)."""
        if self.start_ns is None:
            return None
        return _EPOCH + timedelta(microseconds=self.start_ns // 1000)

    @property
    def duration_s(self) -> float:
        return self.samples / self.sample_rate_hz


@dataclass(frozen=True)
class IntervalRef:
    """A stable reference to stored samples: recording and half-open sample range [start, end)."""
    collection: str
    recording_id: str
    start_sample: int
    end_sample: int

    @property
    def length(self) -> int:
        return self.end_sample - self.start_sample


@dataclass(frozen=True)
class Interval:
    """Original samples of an interval, read back bit for bit as float64."""
    ref: IntervalRef
    samples: np.ndarray = field(repr=False)
    recording: Recording = field(repr=False)

    def time_offsets_s(self) -> np.ndarray:
        """Seconds since the recording's sample 0 for each sample: (start_sample + i) / sample_rate_hz.
        float64, so the last digits are rounded; sample indices are the exact coordinates."""
        n = np.arange(self.ref.start_sample, self.ref.end_sample, dtype=np.float64)
        return n / self.recording.sample_rate_hz


@dataclass(frozen=True)
class Match:
    """One search result. `distance` is pg_morlet's envelope distance: about 0 (identical shape at some
    allowed time shift) to 2; smaller is more similar. It is not a probability or a confidence, and it is
    comparable only between results of the same window size."""
    rank: int
    ref: IntervalRef
    distance: float
    metadata: dict[str, Any] = field(repr=False)
    evidence: "Evidence | None" = field(default=None, repr=False)
    # The recording's current interpretation revision (#608), when requested with search(interpretation_revisions=True)
    # and tracked and readable; None otherwise, never guessed. It does not affect the distance or the order.
    interpretation_revision: int | None = None


@dataclass(frozen=True)
class SearchResult:
    """Matches ordered by (distance, recording_id, start_sample).

    `mode` is "exact" when every eligible stored window was scored, or "probes" when probe search was
    enabled for this window size: candidates then come from an approximate index (small galleries are still
    searched exhaustively), while the distances returned are always computed exactly.

    `interpretation_revisions` (#608) maps the query's and the matches' recording IDs to their current interpretation
    revision (unit and calibration, #600), when requested with `search(interpretation_revisions=True)` on SQL 0.3.18
    or later. A recording is missing from it when its history is off or cannot be read reliably by this role, and it is
    None when no revision was reported.
    """
    query: IntervalRef
    matches: list[Match]
    mode: Literal["exact", "probes"]
    max_lag_fraction: float
    interpretation_revisions: dict[str, int] | None = None


@dataclass(frozen=True)
class IntervalStats:
    """Computed by the server from the stored samples: count and min/max exact; mean and RMS in float64
    with compensated summation."""
    sample_count: int
    min: float
    max: float
    mean: float
    rms: float


@dataclass(frozen=True)
class TimeRange:
    """Samples whose UTC time lies in a requested time range (Client.time_ranges), as the half-open range
    [start_sample, end_sample).

    `basis` says how the times are derived: "anchors" (the recording's time anchors, the source's own timestamps)
    or "start+rate" (start time plus declared rate). `ambiguous` is true when some of the requested times occur more
    than once because the source's clock stepped back; every range is then returned, and a range may hold both
    occurrences when they are adjacent samples. `extrapolated`:
    some sample lies outside its block's anchors. The uncertainties are the time error at the first and last sample
    in whole ns, rounded up (None for start+rate: unknown). They are bounds only when `assumes_linear_clock` is
    false; when it is true (estimated anchors without a clock bound), they assume a linear clock and are not bounds."""
    start_sample: int
    end_sample: int
    basis: str
    ambiguous: bool
    extrapolated: bool
    start_uncertainty_ns: int | None
    end_uncertainty_ns: int | None
    assumes_linear_clock: bool


@dataclass(frozen=True)
class NotifiedRange:
    """Samples one committed transaction stored in a recording: the half-open range [first_sample, end_sample),
    and the same in seconds from the recording's first sample."""
    recording_id: str
    first_sample: int
    end_sample: int
    sample_rate_hz: float
    start_s: float
    end_s: float


@dataclass(frozen=True)
class Notification:
    """One committed transaction that stored new chunks in `collection` (Client.notifications). `recordings`
    lists what it stored; it is empty when the collection sends counts only (detail off, or row security
    enabled) or when the list did not fit in a notification (`truncated`)."""
    collection: str
    recording_count: int
    recordings: tuple[NotifiedRange, ...] = ()
    truncated: bool = False


@dataclass(frozen=True)
class Latest:
    """The newest data of one recording (Client.latest). `samples` are the last n samples (None for n = 0),
    `stats` their statistics or, for n = 0, those of the newest stored chunk. `end_time` is the time just after
    the last sample, or None without a start time. When the newest samples are not readable (compacted by a
    memory level, or a gap), `samples` and `stats` are None and `note` says why."""
    recording_id: str
    sample_rate_hz: float
    channel: str
    unit: str
    start_sample: int
    end_sample: int
    end_time: datetime | None
    samples: np.ndarray | None = field(repr=False)
    stats: IntervalStats | None
    note: str | None = None


@dataclass(frozen=True)
class OverviewBucket:
    """One part of an interval overview: the half-open sample range it covers and its statistics, computed
    by the server like IntervalStats."""
    start_sample: int
    end_sample: int
    sample_count: int
    min: float
    max: float
    mean: float
    rms: float


@dataclass(frozen=True)
class EvidencePart:
    """One of the equal parts of a matched interval: sample range, min, max and RMS."""
    start_sample: int
    end_sample: int
    min: float
    max: float
    rms: float


@dataclass(frozen=True)
class Evidence:
    """What the server reports about a match with `search(..., evidence=True)` (SQL 0.3.3): UTC start and end
    when the recording has a start time, statistics of the matched interval (as `Client.stats`) and an
    overview in equal parts, so a match can be judged without reading its samples."""
    start_utc: datetime | None
    end_utc: datetime | None
    stats: IntervalStats | None
    overview: list[EvidencePart]


@dataclass(frozen=True)
class TransferCheck:
    """How `Client.import_file` / `export_file` verified one recording (#356).

    `samples_verified` samples, from 0 to the recording's end, were checked equal on both sides bit for bit,
    as decoded float64 values: the prefix already there before the transfer and every copied batch. That is
    the lossless guarantee, whatever encoder wrote either side's chunks. `chunk_bytes` is the additional
    comparison of the copied chunk bytes: "identical" or "different" when `sender_encoder` and
    `receiver_encoder` report the same version, "not compared" when they differ (an encoder may write the same
    samples as other bytes) or when nothing was copied."""
    recording_id: str
    samples_copied: int
    samples_verified: int
    chunk_bytes: str
    sender_encoder: str
    receiver_encoder: str


@dataclass(frozen=True)
class CoverageRange:
    """Recording coverage for a window size, before search exclusions (not ANN candidate coverage)."""
    recording_id: str
    start_sample: int
    end_sample: int
    state: str
    windows: int | None          # searchable ranges only; None for not_indexed, gone, missing and the others


@dataclass(frozen=True)
class MatchContribution:
    """Consecutive aligned envelope positions and their share of the winning correlation."""
    stored_start: int      # envelope positions, half-open; times `step_samples` for raw samples
    stored_end: int
    query_start: int
    query_end: int
    contribution: float


@dataclass(frozen=True)
class MatchExplanation:
    """Why a stored window scored as it did, by the scorer's own arithmetic (SQL 0.3.16, experimental).

    `lag_steps` > 0 means a feature of the query lies that many envelope steps earlier in the stored window. Timing is
    no finer than one step (`step_samples`). Contributions explain the similarity score, not a fault's cause; envelopes
    are normalized, so compare amplitude with `query_stats` and `match_stats`, which are None for a match whose raw
    samples were removed or are hidden from this role (`match_raw_status` "unavailable").

    Amplitudes depend on each recording's unit and calibration. `interpretation_revisions` (#608) maps the query's and
    the match's recording IDs to the interpretation revision they were read under, in the explanation's own statement.
    It is None when no revision is available: a server before SQL 0.3.18, the history off, or history this role cannot
    read reliably. Revisions are never guessed.
    """
    query: IntervalRef
    match: IntervalRef
    representation: str
    step_samples: int
    distance: float
    lag_steps: int
    lag_samples: int
    max_lag_steps: int
    zero_lag_correlation: float
    best_correlation: float
    overlap_steps: int
    envelope_steps: int
    contributions: tuple[MatchContribution, ...]
    contribution_residual: float
    query_stats: IntervalStats | None      # None on an older collection without encoded chunks
    match_stats: IntervalStats | None
    match_raw_status: str
    query_envelope: np.ndarray | None = field(default=None, repr=False, compare=False)
    stored_envelope: np.ndarray | None = field(default=None, repr=False, compare=False)
    interpretation_revisions: dict[str, int] | None = None

    def to_dict(self) -> dict[str, Any]:
        """JSON-compatible result; envelopes become lists."""
        from ._investigation import result_dict
        return result_dict(self)


@dataclass(frozen=True)
class IncidentCandidate:
    """One sample interval of one recording that may hold an incident's time window (never concatenated).

    `basis`, `ambiguous`, `extrapolated`, the uncertainties and `assumes_linear_clock` are the server's time mapping
    (see TimeRange). `covers_window` is judged on the recording's mapped times (`expected_samples` is the nominal count);
    `coverage_states` counts the interval's samples per morlet_coverage state; `unreadable_samples` have no raw
    samples. `references` holds each claimed work order, lot or part with what the recording stores: `verified`,
    `different` or `not_recorded`.
    """
    ref: IntervalRef
    sample_rate_hz: float
    channel: str
    unit: str
    sensor: Any
    basis: str
    ambiguous: bool
    extrapolated: bool
    start_uncertainty_ns: int | None
    end_uncertainty_ns: int | None
    assumes_linear_clock: bool
    time_axis_version: str
    expected_samples: int
    samples: int
    covers_window: bool
    coverage_states: dict[str, int]
    unreadable_samples: int
    references: dict[str, dict[str, Any]]


@dataclass(frozen=True)
class IncidentResolution:
    """Version-1 mapping of an asset and an incident time to recording intervals, from one read-only snapshot.

    `states` say what is uncertain or missing. No candidates does not mean nothing happened: `asset_not_found`,
    `recordings_without_time_axis` and `no_recording_at_time` are different findings.
    """
    version: int
    asset: str
    incident_ns: int
    window_start_ns: int
    window_end_ns: int
    mapping: dict[str, Any]
    candidates: list[IncidentCandidate]
    recordings_without_time_axis: list[str]
    recordings_outside_window: list[str]
    identities: list[dict[str, Any]]
    states: list[str]
    provenance: dict[str, Any]
    recordings_without_time_axis_count: int = 0      # exact; the two lists hold at most the first 100 ids
    recordings_outside_window_count: int = 0
    identities_count: int = 0      # exact; `identities` holds at most the first 100

    def to_dict(self) -> dict[str, Any]:
        """JSON-compatible result; UTC nanoseconds stay exact integers."""
        from ._investigation import result_dict
        return result_dict(self)


@dataclass(frozen=True)
class InvestigationContext:
    """Comparison of an explicitly selected context segment containing the query interval.

    SQL comparison/neighbor rows retain their named fields and status semantics. Neighbors are browsing
    aids, not predicted labels; an empty labelled subset does not mean no labelled history exists.
    """
    segment_id: int
    ref: IntervalRef
    context: dict[str, Any]
    occurrence: dict[str, Any]
    spec: dict[str, Any]
    value_rules: str
    comparisons: list[dict[str, Any]]
    neighbors: list[dict[str, Any]]
    label_definitions: list[dict[str, Any]]


@dataclass(frozen=True)
class InvestigationResult:
    """Version-1 investigation captured in one read-only repeatable snapshot.

    Coverage describes compatible recordings before source exclusion, not windows actually scored or
    probe recall. `coverage_status` is unknown on servers without morlet_coverage. `notes` state limits
    on interpretation; completion of the API call does not imply complete archive coverage or diagnosis.
    This captures results, not immutable samples or a replayable database snapshot.
    """
    version: int
    recording: Recording
    search: SearchResult
    query_stats: IntervalStats
    context: InvestigationContext | None
    coverage_status: Literal["available", "unknown"]
    coverage: list[CoverageRange]
    settings: dict[str, Any]
    provenance: dict[str, Any]
    notes: list[str]
    evidence_states: list[str]             # machine-readable counterparts of the notes
    coverage_summary: dict[str, Any]       # samples per coverage state, range count, whether ranges are included

    def to_dict(self) -> dict[str, Any]:
        """JSON-compatible result, with non-finite diagnostic values represented as null."""
        from ._investigation import result_dict
        return result_dict(self)

    def to_json(self) -> str:
        """to_dict() as compact JSON, the encoding measured against max_output_bytes. Serialized from the
        current fields each time: the result's lists and dicts can be changed after the call."""
        import json
        return json.dumps(self.to_dict(), ensure_ascii=False, allow_nan=False, separators=(",", ":"))
