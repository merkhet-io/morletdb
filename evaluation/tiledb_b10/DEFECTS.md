# B10 defect log

Defects found while running B10 (PROTOCOL.md, question 4), in either system. Each entry has the system and
version, what happens, a minimal reproduction, and its status. MorletDB defects become MorletDB issues. TileDB
defects are filed upstream only after the owner reviews them (done 2026-12-15).

## D1. TileDB-Vector-Search: the source build links the x86_64 TileDB core on Linux aarch64

- **System:** TileDB-Vector-Search 0.16.0 source distribution (PyPI), Linux aarch64 (Debian bookworm, Python 3.13).
- **What happens:** PyPI has no Linux aarch64 wheel, so `pip` builds from source. The superbuild downloads a
  prebuilt TileDB core, and `cmake/Modules/DownloadPrebuiltTileDB.cmake` (`detect_artifact_name`) maps every
  non-Windows, non-Apple system to `TILEDB_LINUX-X86_64`, whatever the processor. The link step then fails with
  `libtiledb.so.2.30: error adding symbols: file in wrong format`. TileDB publishes a `tiledb-linux-arm64-2.30.0`
  core, so only the selection is missing.
- **Two further build problems on the way:** with `scikit-build-core` ≥ 0.10 the build stops at once
  (`Use build.targets instead of cmake.targets`), because `pyproject.toml` sets `cmake.targets` without a
  `minimum-version`; and the test targets build by default (`BUILD_TESTS=ON`).
- **Reproduction:** in `python:3.13-bookworm` on arm64, with `scikit-build-core<0.10`, `cmake<4`, pybind11,
  setuptools-scm, numpy and `tiledb==0.36.1` installed: `pip wheel --no-build-isolation --no-deps
  tiledb-vector-search==0.16.0`.
- **Workaround used:** `TILEDB_PATH` pointing at TileDB's linux-arm64 2.30.0 release, and `BUILD_TESTS=OFF`.
- **Status:** found 2026-12-06 before any data was loaded. Filed upstream after the owner's review (2026-12-15):
  TileDB-Inc/TileDB-Vector-Search#598 (still present on `main`).

## D2. TileDB-Py: memory held by the default context grows with every array operation (confirmed)

- **System:** TileDB-Py 0.36.1, core 2.30.0, Linux aarch64 container (the B10 harness image).
- **Observed in B10:** TDB-f on Set B ran its members one after another in one process. After 9 members the
  container was killed for memory (exit 137); at least about 7 GiB was held across members, although every array
  was closed and its directory deleted. The long process was also slower (R6 p50 about 46 ms against 20 ms). Worked
  around with one process per member (deviation D4).
- **Confirmed 2026-12-15 with minimal scripts** (`repro/`, outputs beside them, not timed results):
  - write → consolidate → vacuum → read → delete of 200 arrays (1 M float64 each) per cycle: with the default
    context RSS grows about 44 MB per cycle (0.22 → 0.52 GiB over 8 cycles) and `malloc_trim(0)` returns none of
    it; with a fresh `tiledb.Ctx()` per cycle it stays at 0.20–0.22 GiB;
  - one operation repeated over the same 400 arrays: about 3 KB per open, 10 KB per write, 16 KB per 4,096-cell
    read and 33 KB per write + consolidate + vacuum, linear over 5 cycles with no plateau.
  So the memory is owned by the context, not by Python objects or the allocator. Which component holds it was not
  determined.
- **Status:** filed upstream after the owner's review: TileDB-Inc/TileDB-Py#2317.

## Candidates under investigation (not findings yet)

### M1. MorletDB: probe search with a selective filter is much slower than exact search

- **System:** pg_morlet SQL 0.3.21 (0.4.0-beta.10), PostgreSQL 18.7, pgvector 0.8.7, HNSW m=16, ef_construction=64.
- **Observed:** at T2 (308,232 windows) with filter F2 (one bearing), `morlet_search_envelope_probes` takes p50
  766 ms (per_probe 50) and 1,021 ms (per_probe 200), against 28 ms for exact search with the screen off and 12 ms
  for the default screened search. Recall@10 is also below 1 (0.98). Without a filter, probe search is the fastest
  arm (36 ms).
- **Likely cause (unconfirmed):** the HNSW probe scan filters after the index scan, so a selective filter makes it
  walk far into the graph. Choosing exact search when the filter is selective would avoid it.
- **Status:** found 2026-12-07. Filed as #717.

### M2. MorletDB: envelope builds slow down by about 11 times once probe search is enabled

- **Observed:** T0 built 15,431 windows in 3.5 s (about 4,400 windows/s) before probe search was enabled; T1 built
  61,565 in 99 s (620/s) and T2 231,236 in 594 s (390/s) after it was enabled at T0.
- **Likely cause (unconfirmed):** each new envelope also inserts probe vectors into the HNSW index. To confirm, build
  T1's windows on a copy with probe search disabled.
- **Status:** found 2026-12-07. Candidate only; filed as #718 to confirm.

### C2. TileDB-Vector-Search: recall does not change with VAMANA's L or IVF's nprobe beyond 32 (closed: not a defect)

- **Observed:** at every tier, VAMANA recall@10 is identical for L 50 and 200, and equals IVF_FLAT with nprobe 128.
- **Checked (untimed, T2/F0):** brute-force L2 top K′ over the same decoded envelopes, with the same re-ranking,
  gives recall@10 0.386, 0.462 and 0.542 for K′ 100, 300 and 1,000, exactly the values of VAMANA and IVF_FLAT
  nprobe 128. The query vector equals the decoded stored vector of the same window to float16 precision. So the
  indexes return the exact L2 neighbours; recall is capped by the protocol's zero-lag L2 stage 1, not by TileDB.
- **Status:** closed 2026-12-07. Not a defect. RESULTS.md states that T-ann measures this stage-1 design.

## M3. MorletDB Python SDK: every embedded read lists and parses all recordings (confirmed)

- **System:** morletdb SDK 0.1.0b8 (`LocalStore`), file format 2; still present on main
  (`sdk/python/src/morletdb/_local.py`, `read` calls `self.recording(...)`).
- **What happens:** `LocalStore.read` calls `recording(recording_id)` to bound the interval, and `recording` calls
  `recordings()`, which fetches the info JSON for every recording through `morlet_sqlite_info_json`, parses it and
  builds a `Recording` for each, then searches the list. A read therefore costs time proportional to the number of
  recordings in the file, whatever its length.
- **Measured:** in Set B's file (2,480 recordings), a read takes about 29 ms for 64, 4,096 or 32,768 samples alike;
  cProfile puts 0.73 s of 0.74 s for 20 reads in `recordings()`. In B10 this made M-emb's R1 p50 13.5 ms (Set A,
  868 recordings) against 0.45 ms for M-srv and 1.4 ms for the best TDB-f member, and R6 p50 277 ms.
- **Reproduction:** create a `.morlet` file with a few thousand short recordings via `LocalStore.ingest`, then time
  `read(rid, 0, 64)`; it grows linearly with the recording count.
- **Fix direction:** look up one recording natively (or cache recordings by ID, invalidated on ingest) instead of
  listing all of them on every read; `stats` and other per-recording calls should be checked for the same pattern.
- **Status:** found and confirmed 2026-12-07. Filed as #716.
