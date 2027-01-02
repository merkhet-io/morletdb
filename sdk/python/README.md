# MorletDB Python SDK

A small, synchronous Python client for [MorletDB](https://github.com/merkhet-io/morletdb) (PostgreSQL with the
`pg_morlet` extension): store regularly sampled waveforms losslessly with their timing and metadata, read
exact sample intervals back, and search for similar intervals.

Status: beta (0.1.0b10), not yet published to PyPI. Install from the repository or a release wheel. The platform
wheels also carry the embedded edition (experimental): `morletdb.open("x.morlet")`, a recording in one SQLite file
without a server ([docs/embedded-edition.md](../../docs/embedded-edition.md)).

```sh
pip install "./sdk/python[plot]"        # from a checkout; [plot] adds matplotlib for the example
```

## A database to talk to

```sh
docker run -d --name morletdb -e POSTGRES_USER=morlet -e POSTGRES_PASSWORD=change-me \
  -e POSTGRES_DB=morlet -p 127.0.0.1:54329:5432 ghcr.io/merkhet-io/morletdb:0.4.0-beta.12
docker exec morletdb psql -U morlet -d morlet -c "CREATE EXTENSION IF NOT EXISTS pg_morlet"
export DATABASE_URL=postgresql://morlet:change-me@127.0.0.1:54329/morlet
python examples/python/quickstart.py     # ingest, read, search, plot (no download)
```

## Use

```python
from datetime import datetime, timezone
import numpy as np
import morletdb

samples = np.load("pump7_accel.npy")                     # 1-D float or integer array
with morletdb.Client.connect("postgresql://...") as db:  # commits on a clean exit
    db.create_collection("public.signals")
    rec = db.ingest("public.signals", "pump-7/accel-x", samples, sample_rate_hz=25_600,
                    channel="accel-x", unit="m/s^2", metadata={"asset": "pump-7"},
                    start_time=datetime(2026, 3, 1, 8, 0, tzinfo=timezone.utc))
    iv = db.read("public.signals", "pump-7/accel-x", 40_960, 45_056)     # samples [40960, 45056)
    result = db.search("public.signals", "pump-7/accel-x", 40_960, metadata_filter={"asset": "pump-7"})
    for m in result.matches:
        print(m.rank, m.distance, m.ref)                 # stable reference: recording + [start, end)
        original = db.read_ref(m.ref).samples            # the stored samples, bit for bit
```

| Call | Does |
|---|---|
| `Client.connect(conninfo)` / `Client(connection)` | owned connection (commit on exit) / your connection (you commit) |
| `create_collection(name, searchable=True, summaries=True)` | create a collection if missing; enable search envelopes and, on SQL 0.3.3 servers, per-chunk summaries |
| `ingest(collection, recording_id, samples, sample_rate_hz=, channel=, unit=, start_time=, metadata=, search_window=4096, search_stride=None)` | store a complete waveform (samples 0..n-1) and build its search windows |
| `append(collection, recording_id, start_sample, samples)` | continue a recording at the next sample, leaving search maintenance to the caller or worker |
| `append_searchable(collection, recording_id, start_sample, samples, window=4096, stride=None, max_windows=10000)` | append and require complete envelope and enabled probe rows for this grid in the same transaction (experimental) |
| `search_progress(collection, recording_id, window=4096, stride=None)` | inspect received samples, expected windows, stored envelopes and optional probes for this grid (experimental) |
| `read(collection, recording_id, start, end)` / `read_ref(ref)` | original samples of `[start, end)` as float64 |
| `search(collection, recording_id, start, end=None, metadata_filter=, top_k=10, time_from=, time_to=, before_only=, evidence=)` | similar stored intervals with their distances; time filters and inline evidence on SQL 0.3.3 |
| `investigate(collection, recording_id, start, end=None, segment_id=None, ...)` | bounded snapshot of search, query statistics, compatible-recording coverage and optional context comparison; see the [investigation contract](../../docs/python-sdk.md#investigate-an-interval) |
| `stats(collection, recording_id, start, end)` | count, min, max, mean, RMS (server SQL 0.3.3) |
| `overview(collection, recording_id, start, end, buckets=100)` | the same statistics in up to `buckets` consecutive parts, e.g. to draw an hour of data (SQL 0.3.3) |
| `recording(...)`, `recordings(collection, metadata_filter)`, `samples_for_time(recording, t0_ns, t1_ns)` | recording information and time-to-sample conversion |
| `enable_notifications(collection, channel=None, detail=True)` / `notifications(collection, timeout=None, stop_after=None)` | one notification per committed transaction that stored new chunks, with the stored ranges; listen on an autocommit connection (SQL 0.3.6) |

Follow new data instead of polling (on its own autocommit connection):

```python
with morletdb.Client.connect("postgresql://...", autocommit=True) as listener:
    for n in listener.notifications("public.signals"):      # after db.enable_notifications("public.signals")
        for r in n.recordings:
            iv = listener.read("public.signals", r.recording_id, r.first_sample, min(r.end_sample, r.first_sample + 4096))
```

The contract (intervals, timing, what the distance means, transactions, limits) is in the
[Python SDK guide](https://github.com/merkhet-io/morletdb/blob/main/docs/python-sdk.md).

## Diagnostic calibration sets (experimental)

SQL 0.3.17 adds explicit draft/approved support-set revisions with immutable manifests and exact sample hashes.
From SQL 0.3.18 each revision keeps references to its recordings: deleting a recording makes every revision captured
from it unavailable to non-owners for good, a new recording under the same ID does not restore it, and a new revision
must be created from the new recording. Each member also records its interpretation revision; `resolve_calibration_set`
reports `unchanged`, `changed`, `unverified` or `unavailable` per member.
See [the calibration-set contract](../../docs/calibration-sets.md) for SQL/SDK examples, role grants, repeatable-read
transactions, retries and retention limits. No feature training or MCP writes are introduced.
