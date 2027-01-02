"""MorletDB Python SDK: store waveform recordings losslessly, read exact intervals, search similar intervals.

    import morletdb
    with morletdb.Client.connect("postgresql://...") as db:
        db.create_collection("public.signals")
        rec = db.ingest("public.signals", "pump-7", samples, sample_rate_hz=25_600, channel="accel-x",
                        unit="m/s^2", start_time=datetime(2026, 3, 1, tzinfo=timezone.utc))
        result = db.search("public.signals", "pump-7", 40_960)          # 4,096-sample window
        best = db.read_ref(result.matches[0].ref)                        # original samples, bit for bit
"""
from ._client import Client
from ._local import LocalStore, open
from ._errors import (ConflictError, DatabaseError, InvalidInputError, InvestigationLimitError, MorletError, NotFoundError, SearchIncompleteError,
                      StorageIOError, StorageReserveError, UnsupportedError)
from ._types import (MatchContribution, MatchExplanation, CoverageRange, IncidentCandidate, IncidentResolution, InvestigationContext, InvestigationResult,
                     Evidence, EvidencePart, Interval, IntervalRef, IntervalStats, Latest, Match, NotifiedRange, Notification,
                     OverviewBucket, Recording, SearchProgress, SearchResult, TimeRange, TransferCheck)

from ._evidence import EvidenceBundle, EvidenceCheck, load_evidence, verify_evidence

__version__ = "0.1.0b10"
__all__ = ["Client", "LocalStore", "open", "Recording", "SearchProgress", "Interval", "IntervalRef", "IntervalStats", "Latest", "Notification", "NotifiedRange", "OverviewBucket", "Match", "Evidence", "EvidencePart", "SearchResult", "TimeRange", "TransferCheck",
           "MorletError", "InvalidInputError", "NotFoundError", "ConflictError", "SearchIncompleteError", "UnsupportedError",
           "DatabaseError", "InvestigationLimitError", "StorageReserveError", "StorageIOError", "InvestigationResult", "InvestigationContext", "CoverageRange",
           "IncidentCandidate", "IncidentResolution", "EvidenceBundle", "EvidenceCheck", "load_evidence",
           "verify_evidence", "MatchContribution", "MatchExplanation"]
