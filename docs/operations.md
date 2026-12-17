# Operating MorletDB in a pilot

A short guide for running pg_morlet in a bounded pilot: people review search results; the
system makes no automatic decisions. Numbers come from pilot Stage 2
(`evaluation/pilot/`) on one Apple M5 Max under a concurrent unrelated workload (load
average 3–20); treat latencies as indicative until re-measured on the pilot's own hardware.

When something goes wrong, use the [runbooks](runbooks.md): [first hour](runbooks.md#10-first-hour-triage),
[disk full](runbooks.md#5-disk-full-or-nearly-full), [WAL growth](runbooks.md#6-wal-growth),
[rebuilding search data](runbooks.md#7-rebuilding-envelopes-probe-rows-and-indexes),
[retention and archiving](runbooks.md#8-retention-and-archiving-to-parquet-and-s3),
[upgrades](runbooks.md#9-upgrading-the-extension-and-the-image), and backup, restore, replica and failover.

## Tested operating range

| Dimension | Tested | Notes |
|---|---|---|
| Ingest | 16 channels × 25.6 kHz (409,600 samples/s), 4 writer connections, envelopes and probe rows built in the append transaction | held for 15 min with default settings (peak lag 22 s) and for 111 min with the configuration below (lag ≤ 24 s, ≤ 3.4 s after the first hour), with 4 concurrent analysts; the planned 2-hour run stopped at 112.5 min after an unexplained pause of all client processes. Capacity about 500–570 k samples/s (1.3–1.4×); at 2× the writers fell behind without recovering |
| Archive | about 960,000 windows (4096 / 2048) in one collection, 4.8 GB database | larger archives are untested |
| Search | 4 analysts, one query every 2 s, half filtered (exact path), half unfiltered (probe path), plus one unfiltered exact search per minute defaults: filtered p95 167 ms, probe p95 337 ms (recall 0.998), exact p95 9.7 s; configuration below, 111 min: filtered p95 118 ms, probe p95 138 ms (recall 0.993), exact p95 14.5 s on a growing archive |
| Recovery | backup/restore, aborted appends/builds, worker kills, deletions, online index rebuild, failed upgrade | all checks passed (see below) |
| Sample rate (L1, #342) | 1/60 Hz to 64 kHz, and 1 to 100 MHz, 1,048,576 samples each | all exact and equally fast (about 7 M samples/s per writer at every rate); recordings without feature extraction take up to 100 MHz, **higher rates are refused**; search by shape covers 1 Hz to 200 kHz; the one-sample time error at rates such as 1/60 and 1/7 Hz is fixed in 0.3.10-alpha.1 (#343) |
| Recording length (L1) | 10⁴ to 10⁹ samples in one recording | 10⁹: 7.2 M samples/s in, 24 M out, reads of 4,096 samples 0.6–0.7 ms anywhere, flat commit latency; statistics over 10⁶ samples 8.9× slower than on short recordings, a whole-recording overview 117 ms without roll-ups; below about 10⁵ samples per recording fixed overhead dominates |
| Values (L1) | integer counts, decimals, ADC values, full-entropy floats, constants, denormals, ±1e9 | all exact; NaN, ±Inf and values beyond ±1e9 are refused; full-entropy floats take 6% more than raw float64 |
| Ingest pattern (L1) | chunks of 1 to 32,768 samples, 1–16 writers, gaps, resends | gaps, altered resends, overlaps and out-of-order ranges are refused, identical replays accepted; use chunks of about 4,096 samples (64-sample chunks: 5.5× slower, 2.6× larger); 16 writers 21 M samples/s |
| Memory, CPU, disk (L1) | 10⁸ samples within 256 MB; 1 CPU; a full 400 MB disk | 256 MB: read-back 31% slower; with PostgreSQL's default `shared_buffers` (128 MB) a backend could be killed out of memory after a bulk load (1 of 13 runs, #466), so the image sizes `shared_buffers` to small limits (see Configuration); 1 CPU: ingest 28% slower; a full disk loses no acknowledged sample (FD1, 9 runs): a full data file is an ordinary error, a full write-ahead log stops PostgreSQL (PANIC) until space is freed and then recovers exactly; **keep the steward's disk guard on**: at its reserve it refuses new samples before the disk is full and releases the hold by itself once space is freed |
| Unattended week on a small box (S1, #191) | live seismic feed, 36 channels at 100 Hz (3,600 samples/s), 7 days, on a 2-core Celeron J3060 with a SATA hard disk, 1 CPU and 1 GB for the database, with the steward | nothing lost or changed (35.6 M samples against the archive, 0 differ; `morlet_verify` over 2.24 billion samples, 0 problems), no unexplained restart, a collector crash recovered in 96 s; **but it did not stay steady**: `latest` p95 0.25 s to 9.2 s (it reads every daily recording of a stream, #527), search per searched sample 4.9× slower, and envelope building fell behind (97.7% of older samples searchable at the end, #528). A database restart was only tested after the week; the SeedLink collector then exited and was restarted by Docker (fixed in #525) |

The L1 rows come from [study L1-beta](../evaluation/limits_l1/RESULTS.md) and [FD1](../evaluation/full_disk_fd1/RESULTS.md) (one Apple M5 Max, synthetic data,
no search structures); the S1 row from [soak S1](../evaluation/soak_s1/RESULTS.md). Outside this range — larger archives, cold caches, many tenants under load, other
machines — nothing is claimed.

## Installation

```sh
cd extensions/pg_morlet
cargo pgrx install --release --pg-config /path/to/pg_config     # PostgreSQL 17, 18 or 19
```

```sql
CREATE EXTENSION pg_morlet;
CREATE EXTENSION vector;          -- optional: only for probe search (pgvector 0.8 or later)
```

pg_morlet does not depend on pgvector; CI tests both with and without it, on PostgreSQL 17, 18 and 19
([compatibility](compatibility.md); PostgreSQL 18 needs pgvector 0.8.1 or later; 19 is tested with 0.8.7). The measurements on
this page are from PostgreSQL 17.

## Configuration

| Setting | Recommendation | Why (measured) |
|---|---|---|
| `maintenance_work_mem` | 2–4 GB for the session that runs `morlet_enable_envelope_probes` or rebuilds the probe index | with 64 MB the HNSW build for 235 k windows took ~25 min instead of ~1 min; 939 k windows took 4.6 min with 4 GB |
| `max_parallel_workers_per_gather` | default (2) or higher | exact search runs as one parallel statement |
| `shared_buffers` on small machines | about a quarter of the memory; the image does this by itself under a container memory limit below 512 MB (a quarter, at least 16 MB) unless you set it (command line, `ALTER SYSTEM` or `postgresql.conf`); `MORLET_AUTO_SHARED_BUFFERS=off` turns it off | #466: under a 256 MB limit the default 128 MB plus dirty page cache after a bulk load left as little as about 20 MB of memory the kernel could not reclaim, and one of 13 runs lost a backend to the out-of-memory killer; with 64 MB the peak fell from 174–225 MB to 120–145 MB (5 runs each) with no measurable change in ingest or statistics reads. Outside a container, set it yourself |
| `shared_buffers`, `max_wal_size`, `checkpoint_timeout`, `wal_compression` | tested together: 8 GB, 16 GB, 15 min, on (pglz) | with defaults, 15 min of target ingest wrote 13.8 GB of WAL for 0.76 GB of growth; with these four settings, 1.91 GB for 0.65 GB (15 min) and 11.96 GB for 4.68 GB (111 min). They were changed together, so no single setting is credited |
| `morlet.chunk_format` | default `grizzbit1`; `grizzbit21` to opt in to Grizzbit 2.1 (chunk format version 5) | study B6: waveforms 12.6% smaller in total and B3's machine channels up to 20% smaller, ingest about 5% slower with more server CPU, decode down to 53 M samples/s per thread. A misspelt value makes appends fail instead of writing Grizzbit 1. Releases up to 0.3.11-alpha.1 cannot read version-5 chunks, so a downgrade needs them re-appended ([how to use it](grizzbit.md#using-grizzbit-21)) |
| WAL archiving / disk | with the settings above, about 6.5 GB of WAL per hour at the tested rate (about 2.6× the database growth); with defaults, about 55 GB per hour | as above |

## Ingest and maintenance

- Call `morlet_build_envelopes` in the append transaction to make windows searchable at
  commit (see the [search contract](search-contract.md)). It builds in batches of up to 256
  windows, each raw chunk decoded once.
- With probe search enabled, each build also inserts its windows into the HNSW index one at
  a time: about 5.5 times slower per window in a development measurement on synthetic data,
  more as the index grows (see [probe search](durable-ingestion.md#probe-search-opt-in-needs-pgvector)).
  Enable probe search after a bulk import, and drop and re-enable it around a large backfill.
- An **external worker** that writes envelopes directly (CW1) does not write probe rows:
  `morlet_collection_status` then shows a `probe_backlog`. Fill it with the same statement
  `morlet_build_envelopes` uses, or rebuild probe rows for the affected recordings.
- **After deleting recordings**, prefer `REINDEX INDEX CONCURRENTLY` on the probe index to
  `VACUUM` of the probe table: on 53 k windows the vacuum took 113 s and left the index size
  unchanged; an online rebuild took 10 s (index storage doubles during the rebuild).

### Commit notifications (SQL 0.3.6)

Consumers such as dashboards, stream processors and agent hosts can wait for new data with PostgreSQL's
`LISTEN` instead of polling (#205):

```sql
SELECT morlet_enable_notifications('line');                 -- channel morlet_line; returns the channel
LISTEN morlet_line;                                         -- in the consumer's session
```

- **Delivery:** every committed transaction that stored new chunks in the collection sends exactly one
  notification, after its samples are readable.
  - Rolled-back transactions, rolled-back savepoints, identical replays and transactions without new chunks send
    nothing.
  - Several appends and recordings in one transaction are coalesced into one notification.
- **Payload** (JSON, version 1):
  `{"v":1,"collection":"public.line","recordings":[{"recording_id":"p1","first_sample":0,"end_sample":32768,"sample_rate_hz":1000,"start_s":0,"end_s":32.768}]}`.
  - Each range is half-open, in samples, and in seconds from the recording's first sample.
  - A list that would not fit PostgreSQL's 8000-byte limit becomes `"recording_count": n, "truncated": true`.
- **Privacy:** any role that can connect may `LISTEN` on any channel.
  - `morlet_enable_notifications(collection, detail => false)` sends only `{"v":1,"collection":...,"recording_count":n}`.
  - Row security requires `detail => false`, and detail is dropped automatically if row security is enabled later.
- **Not a queue:** notifications are not stored, so commits made while no consumer listens are not replayed. A
  consumer that starts or reconnects catches up with `morlet_latest` and then listens.
- **Cost:** a statement trigger and a deferred row trigger on the chunk table. Appends write one chunk row per
  call, so the overhead is one small JSON update per statement and one cheap check per row at commit.
- **Idle listeners on PostgreSQL 17 and 18:** every notifying commit wakes every backend that listens on any channel.
  With 200 idle `LISTEN` connections on other channels, PostgreSQL 17.11 committed 698 notifying appends per second
  instead of 1,511, and the server used about 8× the CPU; on a Raspberry Pi with 50, 54 instead of 64. PostgreSQL 19
  wakes only the notified channel's listeners and lost about 1% (1,738 instead of 1,762; development measurement,
  [evaluation/pg19_features](../evaluation/pg19_features/README.md)). On 17 and 18, keep the number of idle
  listening connections small, or move to 19.
- **Other switches:**
  - `morlet_enable_notifications(collection, channel)` changes the channel.
  - `morlet_disable_notifications(collection)` turns notifications off.
  - `morlet_notification_channel(collection)` shows the current setting.
  - Python SDK: `enable_notifications`, and `notifications(collection, timeout=, stop_after=)` on an autocommit
    connection.
- **Tests:** `commit_notifications_collect_ranges_once_per_transaction` (ranges, switches, refusals) and
  `tests/notifications.sh` (a real listener session: one per commit, none for rollbacks, savepoints, replays).

### Exact search on small machines

Exact envelope search prepares each query as a matrix of shifted copies when that pays off. It does so only when
the matrix fits a quarter of the CPU's last-level cache, which is read once per backend from Linux sysfs or the
macOS sysctl.

- **Raspberry Pi 3B+** (512 KB L2): 16,384-sample windows are scored directly and not screened. A query over 1,341
  such windows takes 1.5 s instead of 15 s ([evaluation/edge_latency](../evaluation/edge_latency/RESULTS.md)).
- **Desktop and server caches** keep the prepared forms.
- **When the cache size cannot be read**, as in virtual machines, the budget is 4 MiB.
- **Override:** set `MORLET_SCORE_CACHE_BYTES` in the server's environment to a byte count.
- **Results** never depend on it.
### Keeping an edge database healthy: the steward

`tools/steward` runs the upkeep without a person.

- **Jobs:** builders until their backlogs are 0, a rolling verify pass every 7 days, and `ANALYZE`. They run in one
  budgeted loop, only below the load threshold.
- **Disk:** it watches free space in time remaining (attention at 14 days, pause at 3). At the reserve (5% or 2 GB)
  it sets the ingest hold, `morlet_ingest_hold`: appends then fail with SQLSTATE 53100 and the reason, until space is
  free again.
- **Status:** `morlet_steward.status` has one line per item, with cause, consequence, action and who, for an HMI or
  `morlet-steward status`. `morlet-steward check` exits 0, 1 or 2 for health checks.
- **Design:** [steward-design.md](steward-design.md).

## Diagnostics

```sql
SELECT * FROM morlet_collection_status('signals');
```

One row per window size: recordings, raw samples, stored envelopes, recordings without
envelopes, raw samples not yet covered by an envelope (`unbuilt_samples`, includes partial
tails; under episodic memory only samples at level 0, from SQL 0.3.12), probe rows and `probe_backlog`, whether row security is applied, and bytes per
structure. Healthy steady state: `probe_backlog = 0` and `unbuilt_samples` bounded by about one
stride per recording plus the current ingest delay.

For Prometheus, `morlet-steward metrics` serves the steward's state, these backlogs, the disk, the last integrity
pass, and dead tuples per collection table on `/metrics` ([steward](../tools/steward/README.md)). Alert on:

- `morlet_up == 0`;
- `morlet_steward_state == 2`;
- `morlet_steward_heartbeat_age_seconds` above a few ticks;
- a growing `morlet_collection_probe_backlog`.

Audit envelopes written by an external process against the raw data with the query in
[access control](access-control.md#the-worker-write-path).

### Integrity scrub (SQL 0.3.5)

```sql
SELECT * FROM morlet_verify('signals');                    -- first 100 recordings
SELECT * FROM morlet_verify('signals', 'last-id-seen', 100); -- the next batch
```

One row per recording: chunks and samples read, and every problem found, without changing anything.
It decodes every chunk (structure and CRC-32C) and checks it against its `sample_count`, compares
chunk summaries (where enabled) with the decoded samples, and checks that chunks cover the recording
from sample 0 to its checkpoint without gaps or overlaps. A bad chunk is reported, not raised, so one
scrub lists every problem (at most 100 per recording, then their number). Run it as a role that sees
every row: rows hidden by row security show up as gaps. The command-line wrapper runs it in batches,
one read-only transaction each, with an optional pause, and exits with status 1 if anything was found:

```sh
python3 tools/verify/morlet_verify.py --dsn "$DATABASE_URL" public.signals --batch 50 --sleep 0.2
```

Two layers protect the data. PostgreSQL's data checksums (`initdb --data-checksums`, or
`pg_checksums --enable` on a stopped cluster) detect corruption of any page when it is read, for
every table and index. MorletDB's own checks know what a chunk means: every chunk carries a CRC-32C
over its encoded samples, every read verifies it, and the scrub reads everything on purpose, including
data nobody has read for months, and also finds logical problems such as a missing chunk or a summary
that no longer matches. Enable both. Envelopes, probe rows and context segments are derived data and
are not checked by the scrub yet; they can always be rebuilt from the chunks.

## Backup and restore

| Option | What is dumped | Measured (50,604 windows, 104 M samples) |
|---|---|---|
| Full | everything (`pg_dump -Fc`) | dump 3 s, 459 MB; restore 18 s |
| Raw only | the recordings table, chunks, segments (`pg_dump -Fc -t <c> -t <c>_chunks -t <c>_segments`, plus context and label tables if used) | dump 1.4 s, 146 MB; restore 3 s, then rebuild envelopes 12.5 s and the probe index 10.6 s |

Both restores were byte-identical in raw chunks and envelopes and returned identical exact
search results; probe recall stayed 1.0. Envelopes, probe tables and indexes are derived and
can always be rebuilt; recordings, chunks, context and labels cannot. Before a raw-only
restore, create the extensions in the target database.

For point-in-time restore, a streaming replica and failover, follow the [runbooks](runbooks.md); CI runs each of
them weekly as a drill. Disk full, WAL growth, rebuilding search data, retention and upgrades have runbooks there
too, checked by hand against the release image.

## Failure behaviour (tested)

- An append transaction aborted mid-statement or before `COMMIT` (20 trials) leaves no partial
  chunk, envelope or probe row; the checkpoint equals the stored samples; replaying the same
  chunks succeeds.
- An aborted `morlet_build_envelopes` leaves nothing from that call and resumes on the next
  call; an aborted `morlet_enable_envelope_probes` leaves no probe table and can be retried.
- Killed or duplicated external workers and a concurrent in-database builder still produce
  exactly one byte-identical envelope per window.
- `REINDEX INDEX CONCURRENTLY` on the probe index during 4 concurrent searches: 10 s, no
  errors, search p95 23 → 31 ms while it ran.

## Upgrades

`ALTER EXTENSION pg_morlet UPDATE` is transactional. CI tests updates from every released SQL
version with populated data (identical reads, searches, summaries and roll-ups; catalog equal to a
fresh install), and that a **failed** update rolls back completely and leaves the old version
working. Take a backup before updating anyway ([api stability](api-stability.md)). Step by step, including the way back from chunk format
version 6: [runbook 9](runbooks.md#9-upgrading-the-extension-and-the-image).

**PostgreSQL 17 to 19 with `pg_upgrade`** (development check on macOS; [evaluation/pg19_features](../evaluation/pg19_features/README.md)):
install the same pg_morlet version for both majors, then create the new cluster **without** data checksums if the
old one has none: since PostgreSQL 18, `initdb` enables them by default, and `pg_upgrade --check` then stops with "old
cluster does not use data checksums but the new one does". Either `initdb --no-data-checksums` for the new cluster,
or `pg_checksums --enable` on the stopped old cluster first (it rewrites every page, so it takes time and needs the
old cluster offline). With that, `--copy`, `--clone` and `--link` each gave byte-identical chunks, envelopes and time
anchors, identical search results, and kept row security and notifications; optimizer statistics come across.
Container images and Debian's `pg_upgradecluster` were not tested.

**A release image volume from PostgreSQL 17 to 18.** Release images after 0.4.0-beta.9 are PostgreSQL 18; their
`-pg17` tag keeps PostgreSQL 17. A volume from 0.4.0-beta.9 or earlier holds a PostgreSQL 17 data directory: keep it
on the `-pg17` tag, or dump it and restore it into a new PostgreSQL 18 volume, mounted at `/var/lib/postgresql`:

```sh
docker exec morletdb pg_dump -U morlet -Fc morlet > morlet.dump        # the old container, on the -pg17 tag
docker run -d --name morletdb18 -e POSTGRES_USER=morlet -e POSTGRES_PASSWORD=change-me -e POSTGRES_DB=morlet \
  -v morletdb18-data:/var/lib/postgresql ghcr.io/merkhet-io/morletdb:<version>
until docker exec morletdb18 pg_isready -U morlet -d morlet; do sleep 1; done
docker exec -i morletdb18 pg_restore -U morlet -d morlet --clean --if-exists < morlet.dump
docker exec morletdb18 psql -U morlet -d morlet -c "SELECT extversion FROM pg_extension WHERE extname = 'pg_morlet'"
```

A dump records `CREATE EXTENSION pg_morlet` without a version, so the restore installs the new image's default SQL
version and then loads the data; check `extversion` as above. Restoring into an image with an older SQL version than
the dump's is not supported. Checked from 0.4.0-beta.9 (PostgreSQL 17) to a PostgreSQL 18 image with the same SQL
version: every sample, the extension version and the chunk count were identical.

## Known limits

- **Not yet pilot-ready** by the Stage 2 plan's own criteria: the 2-hour stability run stopped at
  112.5 minutes after an unexplained pause (`evaluation/pilot/RESULTS.md`). A measured stability
  duration is not a production release.

- Timings are from one shared machine; cold-cache behaviour is not measured.
- Unfiltered exact search over ~1 M windows takes several seconds (p95 9.7 s here); use probe
  search or filters for interactive work.
- Probe search is approximate (recall 0.977–1.0 in the evaluations); returned distances are
  exact.
- Row-level security for multi-tenant use: see [access control](access-control.md); policy
  cost is untested with thousands of visible recordings.
- WAL volume under sustained ingest with probe maintenance is high with default checkpoint
  settings (above).
- Enable probe search (`morlet_enable_envelope_probes`) while no envelopes are being built: a build
  that starts before the enable commits writes envelopes without probe rows, which then show as
  `probe_backlog` in `morlet_collection_status` and are invisible to probe search.
- Probe search needs pgvector 0.8 or later (`hnsw.iterative_scan`).
