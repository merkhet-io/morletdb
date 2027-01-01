# MorletDB on pgrust: a partial port, measured once

**Development measurement, 2026-12-21/22. Not a frozen protocol and not a benchmark.** One small experiment with synthetic data on one Mac that was in use. It supports the blog post `docs/blog-pgrust.html`.

[pgrust](https://github.com/malisper/pgrust) is PostgreSQL rewritten in Rust. It does not load extensions compiled for
PostgreSQL, so a small crate built into pgrust `df8a9bb` (v0.4-beta) called the unmodified `morlet-core` (`b0334628`),
under the released SQL 0.3.22. 19 of the 70 native functions were provided, two of them (`morlet_version`,
`morlet_envelope_screen_supported`) as stubs; the others raise "not ported". The port is not in this repository.

## Setup

- PostgreSQL 18.7 from the MorletDB 0.4.0-beta.11 image, against pgrust built from source with its `release` profile
  (Rust 1.96, thin LTO, `codegen-units = 1`). pgrust's official Linux builds are also profile-guided; this one was not.
- pgrust reports itself as **PostgreSQL 18.6** (`select version()`): it follows 18.6, not 18.7. The two sides are
  therefore different PostgreSQL minor versions as well as different implementations. The comparison is between
  the two servers as released, not a controlled comparison of one version.
- Docker Desktop on an Apple silicon Mac, 4 CPUs and 4 GB per container, `shared_buffers` 1 GB, `fsync` and
  `synchronous_commit` on, `max_parallel_workers_per_gather` 2. Load average about 9.5 throughout.
- `bench.py`: 6 recordings of 1,048,576 synthetic integer-valued float64 samples, a fresh database per run. Three runs
  per server in the order PostgreSQL, pgrust, pgrust, PostgreSQL, PostgreSQL, pgrust (labels `pg` and `rs` in
  `results.jsonl`), then one PostgreSQL run with the default screened search (`pg-screen`).
- The screening aggregate was not ported, so the paired runs use `morlet.exact_screen = off` on PostgreSQL.

## Results (median of the three runs' medians; range in parentheses)

| | PostgreSQL | pgrust |
|---|---|---|
| Append 4,096 samples, one commit | 1.09 ms (1.07–1.47) | 1.72 ms (1.69–1.92) |
| Append 65,536 samples, one commit | 4.45 ms (4.01–4.62) | 5.47 ms (5.34–5.59) |
| Envelopes built per second | 4,834 (4,652–4,989) | 4,434 (4,420–4,581) |
| Read 4,096 samples | 0.31 ms (0.28–0.31) | 0.61 ms (0.60–0.84) |
| Read 1,048,576 samples | 13.0 ms (12.6–13.1) | 12.1 ms (11.9–12.5) |
| 4,096-sample reads per second, 8 connections | 7,031 (5,374–7,079) | 6,631 (6,585–6,874) |
| Search, every window scored | 41.3 ms (40.6–42.2) | 36.9 ms (36.8–37.3) |
| The same without parallel query | 40.9 ms (39.9–42.2) | 35.4 ms (34.9–35.5) |

The screened search, MorletDB's default, took 11.9 ms in the single `pg-screen` run.

`results.jsonl` also holds p95 latencies. `bench.py` takes the nearest-rank value at index ⌊0.95·(n−1)⌋ of the
sorted sample, without interpolation, so for small samples (30 reads of 1,048,576 samples) it reads slightly low.
The tables above use only medians.

The `version` field in `results.jsonl` was cut at 60 characters by the script used for these runs, so the platform
triple is incomplete. What remains names both servers, their versions and pgrust's build (`df8a9bb`); both ran as
aarch64 Linux containers. The script now keeps the full string.

Every timed read was compared with its source bit for bit. The hashes of the stored chunks, the envelopes and the
search hits (distances compared as hexadecimal floats) are the same in all seven runs.

`core.py` times single functions, commits and round trips, in two passes (ranges as noted then; its raw output was not
kept):

| | PostgreSQL | pgrust |
|---|---|---|
| Encode a 4,096-sample chunk, with verification | 483–486 µs | 514–523 µs |
| Decode it | 84–86 µs | 70 µs |
| Build an envelope | 210–212 µs | 209–278 µs |
| One envelope distance | 7.0–8.7 µs | 8.5–8.7 µs |
| Insert one row and commit | 0.19–0.31 ms | 0.20–0.21 ms |
| `SELECT 1` | 0.066–0.068 ms | 0.056–0.058 ms |

## Changes to the scripts after the measurement

After review, both scripts were changed so that they clean up after themselves; the timed statements are unchanged.
The numbers above come from the earlier versions in commit `efb8aee8`.
- `core.py` now runs in its own database, dropped afterwards, instead of the server's `postgres` database. The
  commit test still writes to an ordinary, WAL-logged table. Its docstring now states all three timing policies.
- `bench.py` drops its database and closes its connections even after an error, and keeps the full version string.
- A smoke run of both against the 0.4.0-beta.11 image produced the same chunk and envelope hashes as the recorded
  runs and left no database behind, including after a forced error.

## Limits

- Synthetic data that fits in memory, on a virtual machine: commit times do not show durability on physical media.
- An early smoke run suggested that pgrust was about twice as fast. PostgreSQL's half had overlapped a compile, so it
  was discarded and is not in `results.jsonl`.
- No profile was taken, so the causes of the differences are not known.
- pg_morlet's own test suite was not run on pgrust. pgrust's columnar storage was not tried.
