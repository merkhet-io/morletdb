# B10: TileDB beside MorletDB on storage, interval reads and envelope retrieval — protocol

Status: **frozen 2026-12-06**, before any B10 data was loaded or timed. The owner's choices are recorded under
"Choices fixed at freeze". Deviations are appended, never edited in.

B10 continues three earlier studies and reuses their conventions:
- **B2** ([storage_b2](../storage_b2/PROTOCOL.md)) compared codecs only. It counted TileDB's attribute data files
  for one tile size (4,096) and the best of a declared filter set per input. B10 keeps that "best of a declared
  set" rule and those filter pipelines, and adds database-level storage, reads and retrieval.
- **B3** ([tsdb_b3](../tsdb_b3/PROTOCOL.md)) compared exact interval reads with time-series databases, and its
  question left similarity search out. B10 reuses B3's Paderborn acquisitions, read set (R1–R3), warm-cache rule
  and 10% decision rule.
- **R2** ([retrieval_scaling](../retrieval_scaling/PROTOCOL.md)) measured exact lag-tolerant search against an
  ANN prefilter, with recall@10 against the exhaustive search. B10 reuses its query selection, its arms'
  semantics (source exclusion, greedy overlap suppression, lag fraction) and its build and storage measures.

## Questions

1. **Storage.** On identical float64 samples, both lossless, how large are MorletDB and TileDB? Raw samples and
   total storage (with metadata, envelopes and indexes) are reported separately.
2. **Interval reads.** How fast are exact interval reads, including fetching the samples of a result's matches?
   Arms in the same process are compared with each other, and the server arm is reported beside them.
3. **Retrieval.** With the same envelopes, the same eligibility and the same scorer, how fast is exhaustive
   retrieval on each system? With each system's own approximate index, how fast is retrieval at matched recall@10
   against the same exhaustive baseline?

4. **Defects.** Where the comparison exposes a defect in either system, what is it? A defect is a wrong result,
   a crash or hang, a failed gate traced to a system rather than the harness, resource use far outside the
   system's documentation, or documentation that disagrees with behaviour. Each is recorded in `DEFECTS.md` with
   a minimal reproduction and the system and version. MorletDB defects become MorletDB issues. TileDB defects
   are filed upstream only after the owner reviews them.

The outcome is a map of trade-offs on this workload and a defect log, not a winner.

## What is held equal, and what is not

TileDB is an array storage engine. It has no envelope search, and TileDB-Vector-Search is a separate library
without MorletDB's lag-tolerant scorer. So retrieval is compared as **the same envelopes and the same scorer over
each system's storage and index**, not as two products' built-in search:

- **Envelopes:** MorletDB's stored `xc-envelope-f16-v1` envelopes (window 4,096, stride 2,048), exported byte for
  byte into a TileDB array. A gate checks that recomputing them with `morlet-core` gives the same bytes.
- **Scorer:** `morlet-core`'s distance (`d = 1 − max over |lag| ≤ L of (1/n) Σ q[t+lag]·g[t]`, lag fraction
  0.075, [search contract](../../docs/search-contract.md#distance)). TileDB arms call it through a small harness
  shim (`evaluation/tiledb_b10/scorer/`, a Rust crate over `morlet-core`, built only for this study). It is not
  a numpy reimplementation.
- **Eligibility and ordering:** equal sample rate, channel, unit and window size, the filter level's metadata
  condition, source exclusion, greedy overlap suppression within a recording, and ties by (distance,
  recording ID, start sample), as in `morlet_search_envelope_interval`.

Not held equal, and reported as such:
- **Process boundary.** TileDB and MorletDB's embedded edition run in the harness process. The server arms add a
  PostgreSQL round trip, so server time is reported separately where it can be measured.
- **Defaults against tuning.** MorletDB runs its release defaults. TileDB is credited with the best member of a
  declared set per measure (as in B2), which favours TileDB.
- **Embedded search.** MorletDB's embedded edition has no envelope search, so it takes part in storage and reads
  only.

## Machine, resources, budget

- Apple M5 Max, macOS, Docker Desktop (Linux VM, aarch64), as in B3. Host load is recorded at the start and end
  of every stage. No timed run starts with a load average above 2, and a stage that starts above it is restarted.
- Every system runs in its own container, alone, limited to `--cpus 8 --memory 16g`, with data on a named Docker
  volume:
  - the MorletDB server;
  - one harness container for TileDB and the embedded MorletDB edition (Python 3.13, numpy 2.x, the shim).
  The MorletDB server's client runs in a container of the same image and limits, so no arm is timed from the host.
- Budget per stage: at most 8 hours of measurement and 80 GB of disk. A stage that would exceed it, or that hits a
  correctness or resource barrier, stops and reports why.

## Systems (versions pinned at freeze)

- **MorletDB server:** 0.4.0-beta.10, PostgreSQL 18.7. Probe search needs pgvector, which the release image does
  not include, so the extension comes from the release's PostgreSQL 18 Debian package
  (`postgresql-18-pg-morlet_0.4.0.beta.10-1_arm64.deb`, checked against the release's `SHA256SUMS`), installed in
  `postgres:18.7` with PGDG `postgresql-18-pgvector` 0.8.7-2.pgdg13+1. Image defaults otherwise.
- **MorletDB embedded:** the 0.4.0-beta.10 SDK wheel (`morletdb.open`, file format 2, durability `FULL`).
- **TileDB:** TileDB-Py 0.36.1 and its embedded core, the newest release at freeze (2026-02-25) and B2's version.
- **TileDB-Vector-Search:** 0.16.0 (2025-12-11), the newest release, which requires TileDB-Py ≥ 0.36.0. PyPI has
  no Linux aarch64 wheel for it, so it is built from the release's source distribution
  (`pip wheel --no-build-isolation -C cmake.define.BUILD_TESTS=OFF`, with `scikit-build-core < 0.10` and
  `cmake < 4`, the newest versions its build configuration accepts). Its build downloads TileDB's x86_64 core on
  every Linux machine (DEFECTS.md, D1), so it is built against TileDB's own `tiledb-linux-arm64-2.30.0-9b5305d`
  release (checksum verified), the core version the build pins and TileDB-Py 0.36.1 bundles. It offers no native
  filtered search. The build log is kept with the results.
- **Harness:** Python 3.13 (`python:3.13-bookworm`), numpy 2.3.5, psycopg 3.2.10, and the scorer shim built with
  the repository's pinned Rust toolchain and the workspace's release profile.

## Data (fixed now)

Paderborn bearing dataset (Lessmeier et al. 2016; CC BY-NC 4.0), the Zenodo copy whose archives are checksummed
in `data/paderborn/zenodo-15845309/SHA256SUMS.archives`. The extracted files were removed on 2026-11-23, so the
verified archives are extracted again before the manifest is written. Nothing is selected on this data. B10
measures storage and speed only.

Tiers are loaded in order for retrieval: T0 is loaded and measured, then the files that complete T1 are appended
and T1 is measured, then T2. On the MorletDB server, probe search is enabled once T0's envelopes are built (one
bulk HNSW build, the documented way to enable it on existing data); after that the release maintains the probe
table and its HNSW index inside `morlet_build_envelopes`. The TileDB envelope array is rewritten per tier, and
TileDB-Vector-Search indexes are built anew per tier. Storage (A) and match fetch (R6) are measured on Set B at
T2 only: TileDB's raw-sample arrays are written once per declared member for Set A and once for Set B at T2.
M-emb holds Set A and Set B (T2). TDB-i stores Set B's `vibration_1` at T2.

- **Set A (storage and reads, as B3):** B3's 124 acquisitions (every 20th of the 2,480 `.mat` files sorted by
  path) with B3's seven channels, rates and start times. B3's manifest procedure applies: per channel, the sample
  count and the SHA-256 of the float64 little-endian samples, written before any load.
- **Set B (storage and retrieval):** `vibration_1` (64 kHz, about 256,000 samples) of all 2,480 files: about 635 M
  samples, 5.1 GB as float64, about 307,000 stored windows. Nested tiers by file order:

  | Tier | Files | Expected windows |
  |---|---|---|
  | T0 | every 20th (Set A's files) | ~15 k |
  | T1 | every 4th | ~77 k |
  | T2 | all 2,480 | ~307 k |

- **Metadata per recording:** file stem, bearing code (for example `K001`) and operating condition (`N09_M07_F10`,
  `N15_M01_F10`, `N15_M07_F04` or `N15_M07_F10`, parsed from the file name: speed 900 or 1,500 rpm, load torque,
  radial force), and the tiers. This metadata is the same in both systems.
- **Filter levels** (eligibility, applied before ranking on every arm):
  - **F0:** none beyond rate, channel, unit and window size.
  - **F1:** operating condition `N15_M07_F10` (about a quarter of the windows).
  - **F2:** one bearing code, `K001` (about 1/32).

## Arms

### Storage and reads

- **M-srv:** MorletDB server, one stream collection, one recording per (file, channel), B3's IDs and quanta (the
  measured grid for `vibration_1` and the currents, 1 otherwise), extractor `none` for raw-only storage. Set B
  then builds envelopes (`morlet_build_envelopes`, window 4,096, stride 2,048) for retrieval.
- **M-emb:** MorletDB embedded edition, one file, the same recordings, quanta and metadata.
- **TDB-f:** TileDB, float64 attribute, lossless. Layout and parameters are a declared set, and TileDB is credited
  with its best member per measure (all members reported):
  - **Layout L1 (primary):** one dense 2-D array per channel, dimensions (file, sample), tile extent (1, t).
    Rows are padded to the channel's longest file with a fill value that is never read, and each file's length
    is kept in array metadata.
  - **Layout L2:** one dense 1-D array per recording, tile extent t.
  - **Tile extent t:** {4,096; 32,768; 262,144} cells.
  - **Filters:** B2's TDB-f set: `Zstd(19)`; `ByteShuffle, Zstd(19)`; `BitShuffle, Zstd(19)`; `XOR, Zstd(19)` if
    available. `ByteShuffle, Zstd(3)` is added for write speed.
  - One write per array, then consolidation and vacuum, as in B2. L1 arrays are written in blocks of 64 rows
    (a 2,480-row array does not fit one write in memory), then consolidated and vacuumed into one fragment.
- **TDB-i (descriptive):** TileDB with the exact digitizer counts of `vibration_1` (value × 32768 / 100, an
  integer) in an int64 attribute, with B2's TDB-i set, layout L2 with tile extent 4,096 (B2's). This is B2's
  integer ceiling. It gets information the
  float arms do not, and it decides nothing.

### Retrieval (Set B, every tier and filter level)

- **M-exact (reference):** `morlet_search_envelope_interval(collection, rid, start, start + 4096, filter, 10,
  0.075, true, true, 1000000)` with `SET morlet.exact_screen = off`, which scores every eligible window. It
  defines the ground truth for recall.
- **M-screen:** the same call with the release default (`morlet.exact_screen` on: screened exact search). Its
  result must equal M-exact.
- **M-probe:** `morlet_search_envelope_probes` with the release's defaults (routed: exhaustive when at most
  `exact_threshold` windows are eligible). The HNSW index is built with the release's documented settings.
  `per_probe` ∈ {50 (the documented default), 200}.
- **T-exact:** envelopes in a TileDB dense array, one row per window holding its stored form byte for byte
  (version byte and binary16 values: dimensions (window, byte), uint8), with the B2 TDB-i filter that is
  smallest on them at T0, kept for T1 and T2. Rows are in (recording ID, start) order. Eligible windows are scanned in the harness with the shim's scorer, then
  exclusion and suppression as M-exact. Its top 10 must equal M-exact's (correctness gate). The shim scores with
  {1, 3, 8} threads, a declared set; 3 is PostgreSQL's default parallelism for one query (a leader and
  `max_parallel_workers_per_gather = 2`).
- **T-ann:** TileDB-Vector-Search on the zero-lag z-scored envelopes (float32, about 410 dimensions), stage-1
  top K′, then exact re-ranking of the K′ with the shim's scorer, exclusion and suppression. Declared set:
  - indexes `IVF_FLAT` (`nprobe` ∈ {8, 32, 128}) and `VAMANA` (search list size ∈ {50, 200});
  - K′ ∈ {100, 300, 1,000};
  - filters: post-filtering stage 1 by eligibility, with K′ enlarged until 10 eligible candidates survive or K′
    reaches 10,000. If the library offers native filtered search, it is added as a further member. No index per
    filter level.
  - distance: L2 on the decoded envelopes, which are z-scored to equal norm, so L2 order equals inner-product
    (zero-lag correlation) order.

  The index parameters are fixed now and not tuned after the first run.

## Correctness gates (before any timed run, and again after every load)

1. Every arm reads every manifest channel back bit for bit (SHA-256 of float64 little-endian bytes), signed zero
   included. TDB-i is compared as exact integers.
2. The exported TileDB envelopes equal MorletDB's stored envelopes byte for byte, and recomputing 1,000 random
   windows with `morlet-core` gives the same bytes.
3. On 1,000 random (query, window) pairs, the shim's distance equals `morlet_envelope_distance` bit for bit.
4. T-exact and M-screen return M-exact's top 10, in order, for every query, tier and filter level.

A failed gate stops the stage. Fixing the harness is allowed and recorded. Changing an arm is not.

## Queries (fixed now)

Window queries as in R2, chosen once from Set B's T0 window grid with numpy `default_rng(20261205)`:
- 50 random windows;
- 50 energetic windows: the highest raw RMS, greedily skipping overlaps.
Every query is in every tier. The source interval is excluded.

## Measures

**A. Storage** (after a settled state: MorletDB `CHECKPOINT` and `VACUUM (ANALYZE)`; TileDB consolidated and
vacuumed; the embedded file checkpointed), per set and arm, by file:
- **raw:** MorletDB chunk table heap and TOAST (server) or `chunks` pages (embedded); TileDB attribute data files;
- **metadata and indexes needed to read samples:** PostgreSQL indexes and the recordings table; SQLite indexes;
  TileDB fragment metadata, offsets and array schema;
- **envelopes** (Set B): MorletDB envelope table and its indexes; the TileDB envelope array;
- **ANN indexes** (Set B): HNSW index; TileDB-Vector-Search index files;
- **WAL and transient files**, reported separately and not added to totals;
- bytes per sample and the ratio to canonical float64, raw and total.

**B. Build times:** load (from arrays in memory, file parsing excluded), envelope build, ANN index build, one run
each, in the stage's container.

**C. Interval reads** (Set A, warm cache: one untimed run first, then 50 timed repetitions; p50 and p95; end to
end into a float64 array per channel, checked against the manifest). B3's seed 20261102 and sets:
- **R1:** 4,096 samples of `vibration_1`, 20 pairs.
- **R2:** 128,000 samples (2 s), 20 pairs.
- **R3:** 64,000 samples of the three high-rate channels together, 20 pairs.
- **R6 (new):** match fetch, using Set B. For each of the 100 queries, read the 10 intervals of M-exact's
  top 10 (4,096 samples each) in one call or one batch per arm.

  M-srv reads through the SDK's `Client.read` (the release's default transfer path). R6 on M-srv is one
  statement of ten `morlet_read_interval_raw` calls. Server arms report client time; server time is not measured.

**D. Retrieval** (Set B, each tier and filter level, warm: every query once untimed, then once timed):
- recall@10 of each arm against M-exact, as sets of (recording, start);
- latency p50 and p95, measured inside the process that issues the search (the client container for M arms, the
  harness for T arms);
- **at matched recall:** for each system, the fastest member of its declared set that reaches recall@10 ≥ 0.95,
  and the fastest that reaches ≥ 0.99, per tier and filter level. A system that never reaches a level is
  reported as such.

## Expectations and decision rules (thresholds fixed at freeze)

These are descriptive, with B3's rule for every "A is smaller or faster than B" statement. It is made only when
the difference is at least 10% and holds in the single storage measure, or in both p50 and p95 (reads,
retrieval). Retrieval comparisons are made only at matched recall. Each difference is attributed to codec,
layout, process boundary, index or scorer placement where the measures allow, and otherwise marked unexplained.

Stated expectations, each reported as met or not met:
- **X1 (from B2):** on Set B, M-srv's raw storage is at most TDB-f's best raw storage. B2 measured the codec alone;
  this checks it at database level.
- **X2:** T-exact's p95 is within 2× M-exact's p95 at every tier. Both run the same scorer over the same
  envelopes, so a larger gap points to storage access or the process boundary, and is investigated before any
  claim.
- **X3:** at T2 and F0, some T-ann member and some M-probe member reach recall@10 ≥ 0.95.

**Negative results.** If TileDB is 10% or more smaller or faster on any measure at matched recall, that is
reported in RESULTS.md and carried into the paper's related-work notes, with the configuration that achieved it.

## Not in B10

- Cold-cache reads, concurrency beyond one client, other machines, and other PostgreSQL majors.
- Lossy storage, float32 coercion, and TileDB cloud or object storage. Local disk only.
- Speed normalization or other scorers.
- Tuning beyond the declared sets. At most one documented setting change per system if a load fails, reported as a
  deviation.
- MorletDB's chunk sizes and codec settings other than release defaults.

## Choices fixed at freeze

The owner asked on 2026-12-06 for the direct comparison as drafted: how far apart the two systems are in
performance, and which defects the comparison exposes in either. The draft's recommendations were taken:

1. **TileDB version:** 0.36.1, which is both B2's version and the newest release at freeze.
2. **Integer arm:** TDB-i is kept, descriptive.
3. **M-probe's `per_probe`:** the documented default (50) and 4× (200).
4. **Scale:** Set B at T2, all 2,480 files.
5. **TileDB-Vector-Search filtering:** post-filtering with refill only.

## Deviations

**D1 (2026-12-06, harness only, before any result).** The first start of step 1 failed on `load-a` with
`relation "public.a" does not exist`. The SDK client commits only when it is used as a context manager, and
`msrv.py` never committed, so `setup` was rolled back when the connection closed. Fix: `setup` commits; the loads
commit after each recording, inside the timed region (one transaction per recording); envelope builds commit after
each recording; read-only clients use autocommit, so no transaction stays open while reads are timed. No result
existed when this was found, and step 1 starts from empty volumes, so the run was restarted from step 1.

**D2 (2026-12-06, harness only).** Step 2 stopped in `retr.py export t0` before writing the envelope array:
TileDB refuses dense arrays whose dimensions have different types, and the harness declared the window dimension
uint64 and the byte dimension uint32. Fix: both uint64 (the stored bytes are unchanged). The M-srv results of steps
1 and 2 were complete and are kept; `export t0` was then run once by hand with the same container settings
(gates 2 and 3 passed), `exact t0` and `ann t0` were run once as harness checks (their outputs are replaced at steps
6 and 7), and the run resumed from step 3.

Note on load: the macOS host load average stayed below 2 at every stage start, but the Docker VM's own load average
reads about 9 even when idle (unrelated containers on this machine; measured container CPU about 0.6 of 12 cores,
almost all from one ClickHouse container). Both load figures are reported with every timed stage.

**D3 (2026-12-07, harness only).** Step 8 stopped at the start of `memb.py load`: the embedded SDK exposes
`format_version` as a property and the harness called it. Fix: read the property. Nothing had been loaded; steps
1-7 are complete and kept. Before resuming, the embedded calls and every declared TDB-f and TDB-i filter list were
checked on small synthetic data. The run resumed from step 8.

**D4 (2026-12-07, harness only).** Step 10 was killed by the container's memory limit (exit 137, OOM) part way
through the Set B members; no traceback. One member run alone in a fresh process stayed within the limit and passed
gate 1, so memory held across members in one process grew over the run, and the long process also ran slower than
a fresh one. Fix: every TDB-f member runs in its own process (`tdb.py f SET i i+1`), and steps 9 and 10 were rerun
from the start, so all members are measured the same way. The superseded outputs are kept locally and are not
reported as results. The growth itself is recorded as a candidate to investigate, not as a finding.

**D5 (2026-12-07, arm not run).** Step 11 (TDB-i) stopped at its own pre-check: Set B's `vibration_1` is not an
exact multiple of 100/32768 in any of the 2,480 files. The values lie on an integer grid whose step is about
7 parts per billion smaller than 100/32768, and within a file the ratio of value to count takes three distinct
float64 values, none of which rebuilds the file bit for bit. So exact integer counts with one scale do not exist
for this data. Storing rounded counts would be lossy, and calling that the integer ceiling would mislead.
TDB-i, which was descriptive and decided nothing, is not run. Consequence for the other arms: Set B was ingested
into M-srv and M-emb with `sample_quantum` = 100/32768 as declared at freeze. The quantum is a compression hint
only (docs/file-format.md), gate 1 passed for every file, and MorletDB's Set B storage is reported as measured
with that non-matching hint.

**D6 (recorded 2026-12-15 after review, implementation detail found in the code).** TileDB-Vector-Search's Vamana
query requires `l_search` ≥ `k`, so `retr.py` queried with `l_search = max(L, K′)`. The declared members L ∈ {50,
200} therefore searched with lists of 100/300/1,000 and 200/300/1,000 for K′ 100/300/1,000; they differ only at
K′ = 100. Results are kept as measured and labelled by the declared L; RESULTS.md states this. Two further harness
mistakes found in review are reported in RESULTS.md without changing what was measured: M-emb's reads were split
at 32,768 samples (R2 and R3 pay the embedded lookup cost several times), and the chunk table's TOAST index was
counted as raw storage (corrected from a measurement on the settled database). The superseded D4 outputs stay
local, as D4 says.
