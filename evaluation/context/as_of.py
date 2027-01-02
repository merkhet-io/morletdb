"""Time eligibility for context replay from an external decision snapshot (#158).

Apply to both matched and pooled populations before scoring. See AS_OF.md for
the required snapshot evidence. This cannot reconstruct a past snapshot.
"""
from dataclasses import dataclass
from fractions import Fraction
from typing import Iterable


@dataclass(frozen=True)
class Segment:
    segment_id: int
    snapshot_id: str
    available_ns: int  # latest observation of all inputs used, including revisions
    origin_ns: int
    offset_ns: int
    uncertainty_ns: int
    rate_num: int
    rate_den: int
    start_sample: int
    end_sample: int

    def __post_init__(self):
        if not isinstance(self.snapshot_id, str) or not self.snapshot_id.strip():
            raise ValueError("missing decision snapshot")
        for field in ("segment_id", "available_ns", "origin_ns", "offset_ns", "uncertainty_ns",
                      "rate_num", "rate_den", "start_sample", "end_sample"):
            if type(getattr(self, field)) is not int:
                raise ValueError(f"{field} must be a known integer")
        if self.uncertainty_ns < 0 or self.rate_num <= 0 or self.rate_den <= 0:
            raise ValueError("invalid uncertainty or sample rate")
        if not 0 <= self.start_sample < self.end_sample:
            raise ValueError("expected a nonempty half-open segment")

    def time_ns(self, sample: int) -> Fraction:
        return self.origin_ns + self.offset_ns + Fraction(sample * 10**9 * self.rate_den, self.rate_num)


def history_ids(query: Segment, candidates: Iterable[Segment], *, snapshot_id: str,
                decision_ns: int) -> list[int]:
    """Return eligible IDs in input order. Reject mixed or unverifiable snapshots.

    A future annotation cannot be fixed by dropping the row. Its earlier
    revision could have changed the segment boundaries or the population.
    """
    if type(decision_ns) is not int:
        raise ValueError("decision_ns must be a known integer")

    def check(row):
        if row.snapshot_id != snapshot_id or row.available_ns > decision_ns:
            raise ValueError("input outside the decision snapshot")

    check(query)
    if query.time_ns(query.end_sample) + query.uncertainty_ns > decision_ns:
        raise ValueError("query has not finished by decision time")
    earliest_start = query.time_ns(query.start_sample) - query.uncertainty_ns
    seen = {query.segment_id}
    history = []
    for row in candidates:
        check(row)
        if row.segment_id in seen:
            raise ValueError("duplicate or query segment in candidate population")
        seen.add(row.segment_id)
        if row.time_ns(row.end_sample) + row.uncertainty_ns <= earliest_start:
            history.append(row.segment_id)
    return history
