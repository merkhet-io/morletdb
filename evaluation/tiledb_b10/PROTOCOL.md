# B10: TileDB beside MorletDB on storage, interval reads and envelope retrieval — protocol (DRAFT)

Status: **draft, not frozen.** Nothing in this study has been installed, loaded or timed. The owner reviews the
choices marked *open* below. The protocol is frozen, with those choices fixed, in the commit that removes this
paragraph, before any B10 data is loaded. Deviations after the freeze are appended, never edited in.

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

The outcome is a map of trade-offs on this workload, not a winner.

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
  not include, so the extension comes from the release's PostgreSQL 18 Debian package, installed in `postgres:18.7`
  with the PGDG `postgresql-18-pgvector` package. The pgvector version is pinned at freeze. Image defaults
  otherwise.
- **MorletDB embedded:** the 0.4.0-beta.10 SDK wheel (`morletdb.open`, file format 2, durability `FULL`).
- **TileDB:** TileDB-Py and its embedded core. B2's 0.36.1 (core 2.30.0) is the default, unless a newer release is
  at least two weeks old at freeze (*open*).
- **TileDB-Vector-Search:** the `tiledb-vector-search` release compatible with the pinned TileDB, pinned at freeze.

## Data (fixed now)

Paderborn bearing dataset (Lessmeier et al. 2016; CC BY-NC 4.0), the Zenodo copy whose archives are checksummed
in `data/paderborn/zenodo-15845309/SHA256SUMS.archives`. The extracted files were removed on 2026-11-23, so the
verified archives are extracted again before the manifest is written. Nothing is selected on this data. B10
measures storage and speed only.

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
  - One write per array, then consolidation and vacuum, as in B2.
- **TDB-i (descriptive):** TileDB with the exact digitizer counts of `vibration_1` (value × 32768 / 100, an
  integer) in an int64 attribute, with B2's TDB-i set. This is B2's integer ceiling. It gets information the
  float arms do not, and it decides nothing.

### Retrieval (Set B, every tier and filter level)

- **M-exact (reference):** `morlet_search_envelope_interval(collection, rid, start, start + 4096, filter, 10,
  0.075, true, true, 1000000)`. It defines the ground truth for recall.
- **M-screen:** the screened exact path, as routed by the release. Its result must equal M-exact.
- **M-probe:** `morlet_search_envelope_probes` with the release's defaults (routed: exhaustive when at most
  `exact_threshold` windows are eligible). The HNSW index is built with the release's documented settings.
  `per_probe` ∈ {declared set, *open*: the documented default and 4×}.
- **T-exact:** envelopes in a TileDB dense array (dimensions (window, value), float16 stored as uint16, the B2
  filter that is smallest on them). Eligible windows are scanned in the harness with the shim's scorer, then
  exclusion and suppression as M-exact. Its top 10 must equal M-exact's (correctness gate).
- **T-ann:** TileDB-Vector-Search on the zero-lag z-scored envelopes (float32, about 410 dimensions), stage-1
  top K′, then exact re-ranking of the K′ with the shim's scorer, exclusion and suppression. Declared set:
  - indexes `IVF_FLAT` (`nprobe` ∈ {8, 32, 128}) and `VAMANA` (search list size ∈ {50, 200});
  - K′ ∈ {100, 300, 1,000};
  - filters: post-filtering stage 1 by eligibility, with K′ enlarged until 10 eligible candidates survive or K′
    reaches 10,000. If the library offers native filtered search, it is added as a further member.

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

  Server arms report client time and, where available, server time.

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

## Open choices for the owner (fixed at freeze)

1. **TileDB version:** B2's 0.36.1, for continuity, or the newest release at least two weeks old.
2. **Integer arm:** keep TDB-i as descriptive, or drop it.
3. **M-probe's `per_probe` set:** the documented default only, or the default and 4×.
4. **Scale:** Set B at T2 needs about 5 GB of float64 input, plus each system's storage and indexes, within the
   80 GB budget. Confirm, or cap Set B at T1.
5. **TileDB-Vector-Search filtering:** post-filtering with refill as written, or one index per filter level as
   well. The latter favours TileDB and costs build time.

## Deviations

None yet (draft).
