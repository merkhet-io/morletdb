# PostgreSQL compatibility

pg_morlet is a pgrx 0.19.3 extension (Rust 1.99.0). One build targets one PostgreSQL major version
(the Cargo feature `pg17`, `pg18` or `pg19`; never `--all-features`).

## Support table

| PostgreSQL | Build checked | Functional tests checked | pgvector mode | Known limits |
|---|---|---|---|---|
| **17** (17.12), reference | yes, CI | yes, CI: all `#[pg_test]`s without and with pgvector, probe-enable race test, upgrades from v0.1.0-alpha.3, v0.2.0-alpha.1 and v0.3.0-alpha.1, seismic example | without; with pgvector 0.8.0 | release image (amd64 and arm64) up to 0.4.0-beta.9, then the `-pg17` tag; Debian packages for 17, 18 and 19 (19 from 0.4.0-beta.2) |
| **18** (18.7) | yes, CI | yes, CI: all `#[pg_test]`s without and with pgvector, probe-enable race test | without; with pgvector 0.8.7 | no in-place upgrade from 17 tested (earlier releases were never built for 18; `pg_upgrade` in containers is untested); moving a 17 release volume by dump and restore is checked ([operations](operations.md#upgrades)); the release image after 0.4.0-beta.9 (amd64 and arm64); Debian packages for amd64 and arm64 from 0.3.5-alpha.1; no measurements |
| **19** (19.0) | yes, CI | yes, CI: all `#[pg_test]`s without and with pgvector, probe-enable race test | without; with pgvector 0.8.7 | built from the pinned 19.0 source tarball (pgrx 0.19.3 downloads only 19beta4); no upgrade path tested (earlier releases were never built for 19; install fresh), no release image; Debian packages and an extension-only image from 0.4.0-beta.2; storage checked (below); development measurements against 17, no benchmark (below) |
| 13–16 | no | no | — | not supported; pgrx 0.19.3 could build them, but no user need is documented |

A version is listed as supported only while its CI jobs pass (`compat` in
[`.github/workflows/rust.yml`](../.github/workflows/rust.yml)). An experimental entry would set
`experimental: true` (the job then runs with `continue-on-error` and does not block the required
`postgres` check); none is experimental now.

What each column means:

- **Build checked:** the extension compiles against that major version and installs.
- **Functional tests checked:** the tests listed run in CI on Linux (ubuntu-24.04, x86_64) and pass.
- **Scientifically benchmarked:** only PostgreSQL 17. All paper and evaluation results refer to the
  frozen PostgreSQL 17 build (commit 68594d7) with pgvector 0.8.0. Compatibility tests are not a
  performance evaluation and do not replace one; supporting another PostgreSQL version claims
  correctness of the tested contract there, not equal performance, and needs no new benchmark.

pg_morlet does not depend on pgvector. Without it, everything except probe search works;
`morlet_enable_envelope_probes` raises `probe search needs the pgvector extension (CREATE EXTENSION
vector)`. Probe search needs pgvector 0.8 or later; for PostgreSQL 18, 0.8.1 or later (the first
release supporting 18).

## What the matrix runs

`compat` runs one job per PostgreSQL major and pgvector mode (six jobs), each calling
`extensions/pg_morlet/tests/ci_local.sh <major> <mode>`:

| Mode | Checks |
|---|---|
| `without-pgvector` | fails unless pgvector is absent; runs every `#[pg_test]`. The probe tests that need pgvector return early (they pass without asserting); `probe_search_requires_the_vector_extension` and `probe_search_requires_enabling` check the errors |
| `with-pgvector` | fails unless pgvector is installed, so the probe tests cannot skip; runs every `#[pg_test]`, then `tests/probe_enable_race.sh` (two sessions, synchronised on lock waits in `pg_stat_activity`, not on sleeps) |
| `upgrade` (17 only, separate `upgrade` job) | `tests/upgrade.sh v0.1.0-alpha.3`, `tests/upgrade_from_release.sh` from v0.2.0-alpha.1 and v0.3.0-alpha.1 |

The `postgres` job (a required status check) passes only when every non-experimental `compat`
job passed. The bounded benchmark smoke test and tool tests run once, in the PostgreSQL 17 job
without pgvector, as a smoke test, not a measurement.

Pinned versions: Rust from `rust-toolchain.toml` (1.99.0), pgrx and cargo-pgrx from `Cargo.lock` (0.19.3),
PostgreSQL 17.12, 18.7 and 19.0, pgvector v0.8.0 (commit 2627c5f) and v0.8.7 (commit f37c13f), checked
against the tag's commit. `cargo pgrx init --pgNN download` always fetches the latest minor
release, so the job fails when a new minor appears and the cache is cold; bump `pg-minor` in the
workflow and this page together. PostgreSQL 19.0 is built from the PostgreSQL source tarball,
checked against its SHA-256 (`pg-sha256` in the workflow), because pgrx 0.19.3's download only knows 19beta4.
Every PostgreSQL in CI is built with lz4, as distribution packages are. Cache keys include runner OS and architecture, Rust, pgrx,
PostgreSQL minor and pgvector version; the PostgreSQL cache is saved before any test installs
pg_morlet into it. The Rust build cache is keyed by PostgreSQL major (pgvector does not change
what is compiled).

### Contract coverage

The `#[pg_test]`s in `extensions/pg_morlet/src/lib.rs` (and `sql/interval_tests.sql`), by contract:

| Contract | Tests |
|---|---|
| Bit-exact read-back, across chunk boundaries | `encoded_chunks_roundtrip_bitwise_and_report_storage` (float8send comparison across a chunk boundary), `reads_span_maximal_chunks_with_bounded_lookup`, `decode_interval_slices_chunks_and_leaves_gaps_out`, `legacy_float_chunk_collections_keep_working`; encoded reads (compressed transfer): `encoded_reads_decode_to_raw_reads`, `encoded_reads_fail_on_missing_chunks`, `encoded_reads_stop_at_the_checkpoint`, and `morlet-ffi`'s golden-chunk test; corruption: `reads_verify_chunk_integrity`, `encoded_chunk_check_rejects_*` |
| Append, identical replay, rejected conflicts | `durable_chunks_resume_and_rollback`, `batch_append_is_atomic_and_replay_safe`, `rejects_conflicting_chunk_replay`, `encoded_chunks_reject_conflicting_replay`, `rejects_gapped_and_overlapping_chunk_offsets` (new), `import_rejects_changed_recording_spec` |
| Envelope and probe build | `batched_envelope_build_equals_the_per_window_encoding`, `envelope_build_resumes_and_search_finds_matching_burst`, `envelope_functions_match_the_core_definition`, `envelope_probe_is_the_lag_term`, `collection_status_reports_progress_and_backlog`, `compacted_windows_are_neither_written_nor_backlog`, `probe_search_is_maintained_and_exact_on_small_galleries` |
| Exact search, tie-breaking, source exclusion, overlap suppression | `search_contract_ties_order_by_recording_then_start`, `search_contract_fewer_than_top_k_and_searchable_at_commit`, `envelope_search_refetches_after_suppression` (against a reference implementation), `interval_search_and_overlap_policy`, `rejects_partial_source_exclusion`, `rejects_out_of_bounds_source` |
| Approximate (probe) search | probe = exact when `per_probe` covers the gallery and when routed to the exact path (`probe_search_is_maintained_and_exact_on_small_galleries`, `probe_search_routes_and_respects_filters`); no test compares result lists across rebuilt indexes |
| Filters, roles, RLS, hidden sources | `probe_search_routes_and_respects_filters`, `row_security_covers_companion_tables`, `row_security_rejects_writes_for_hidden_recordings`, `row_security_covers_probe_tables`, `row_security_matches_only_its_own_probe_tables`, `source_query_respects_row_security`, `typed_search_respects_row_security`, `search_respects_table_permissions`, `feature_search_respects_table_permissions`, `stream_search_keeps_parent_visibility_and_compatibility`, `row_security_covers_time_anchors_enabled_first`, `row_security_covers_time_anchors_enabled_later` |
| Time anchors (exact time ↔ sample mapping, expected values by brute force) | `time_anchors_map_a_drifting_clock_exactly`, `time_anchor_mapping_is_consistent_on_random_clocks`, `time_anchors_with_breaks_map_block_stamped_time_exactly`, `time_anchors_refuse_a_backward_step_without_a_break`, `time_anchor_batch_retry_must_be_identical`, `time_anchors_refuse_a_second_time_for_one_sample` |
| Upgrade paths | `tests/upgrade.sh`, `tests/upgrade_from_release.sh` (PostgreSQL 17) |
| Races | probe enable during an envelope build: `tests/probe_enable_race.sh` (with-pgvector jobs). The routing fix (a window committed between the router's two counts) has no deterministic regression test: it needs a commit between two statements inside one function call |

Tests share one database and run concurrently; tests that create the shared `env` fixture or the
vector extension take one advisory lock first (`serialize_shared_ddl`).

## Running the checks locally

The script never uses an unspecified PostgreSQL: it requires `PGRX_HOME`, installs pg_morlet into
that pgrx-managed PostgreSQL, runs `#[pg_test]`s in pgrx's throwaway test cluster
(`target/pgrx-test-data-NN`, port 32200+NN), and starts that home's own server (port 28800+NN)
only for the race and upgrade tests, refusing if another server already listens there. Use a
dedicated `PGRX_HOME` so an existing `~/.pgrx` (and its databases and configuration) stays
untouched.

```sh
# 1. Tools (Debian/Ubuntu; macOS: Xcode command line tools, plus bison, flex, pkg-config)
sudo apt-get install build-essential bison flex clang libclang-dev pkg-config libssl-dev
cargo install cargo-pgrx --version 0.19.3 --locked

# 2. A PostgreSQL for the chosen major version, in a dedicated pgrx home
export PGRX_HOME=$HOME/.pgrx-compat
cargo pgrx init --pg18 download        # or --pg17 download, or --pg18 /path/to/pg_config
#    (CI adds --configure-flag=--without-icu --configure-flag=--without-readline --configure-flag=--without-zlib
#     --configure-flag=--with-lz4; for 19.0 it builds the source tarball with the same flags and registers it with
#     cargo pgrx init --pg19 /path/to/pg_config, because pgrx 0.19.3's --pg19 download fetches 19beta4)

# 3. Without pgvector
extensions/pg_morlet/tests/ci_local.sh 18 without-pgvector

# 4. With pgvector: build the pinned release into the same PostgreSQL (or use a second PGRX_HOME,
#    since the without-pgvector mode refuses a PostgreSQL that has pgvector)
PG_CONFIG=$(sed -n 's/^pg18 = "\(.*\)"/\1/p' "$PGRX_HOME/config.toml")
git clone --depth 1 --branch v0.8.7 https://github.com/pgvector/pgvector.git /tmp/pgvector
make -C /tmp/pgvector PG_CONFIG="$PG_CONFIG" OPTFLAGS="" && make -C /tmp/pgvector install PG_CONFIG="$PG_CONFIG" OPTFLAGS=""
extensions/pg_morlet/tests/ci_local.sh 18 with-pgvector

# 5. Install and upgrade checks (PostgreSQL 17 only; needs the release tags). Released versions are pgrx 0.16.1
#    crates and build with cargo-pgrx 0.16.1 (and Rust 1.91.1, from their rust-toolchain.toml):
git fetch origin tag v0.1.0-alpha.3 tag v0.2.0-alpha.1 tag v0.3.0-alpha.1 --no-tags
cargo install cargo-pgrx --version 0.16.1 --locked --root ~/.cargo-pgrx-0.16.1
MORLET_RELEASE_CARGO_PGRX=~/.cargo-pgrx-0.16.1/bin/cargo-pgrx extensions/pg_morlet/tests/ci_local.sh 17 upgrade
```

The scripts in `extensions/pg_morlet/tests` find `pg_config` through `PG_CONFIG` or the
`pgNN` entry of `$PGRX_HOME/config.toml` (`~/.pgrx` by default) and connect on `PGPORT` or
28800+NN.

## Known limits

- The functional CI covers Linux x86_64 (ubuntu-24.04). The release workflow builds and trials the
  release image natively on Linux x86_64 and arm64 (ubuntu-24.04-arm); macOS (development and the
  evaluation machine) is not tested in CI.
- Release images (`deploy/Dockerfile`): `postgres:17.12-bookworm` from 0.4.0-beta.2 to 0.4.0-beta.9 (0.4.0-beta.1 was
  built on 17.6); from 0.4.0-beta.10 they are `postgres:18.7-bookworm`, with a `-pg17` tag on 17.12 for existing PostgreSQL 17
  volumes. Images are for Linux, amd64
  and, from 0.3.3-alpha.1, arm64. From 0.3.5-alpha.1, Debian packages (`deploy/Dockerfile.deb`) are built for
  PostgreSQL 17 and 18 on amd64 and arm64, against the PostgreSQL project's packages on Debian bookworm, and
  trialed there; for PostgreSQL 19 from 0.4.0-beta.2. Up to 0.4.0-beta.7 the packages required glibc 2.36
  (Debian 12 or later, Ubuntu 23.04 or later). From 0.4.0-beta.8 the requirement is the newest glibc symbol
  version the library uses (2.35 at the time of writing), so they also install on Ubuntu 22.04, and the release
  workflow trials the PostgreSQL 17 and 18 packages next to TimescaleDB in Timescale's HA image
  ([TimescaleDB](timescaledb.md)).
- Some evaluation scripts (`evaluation/pilot/*.py`, `evaluation/compression/extension/read_bench.py`)
  default to `~/.pgrx/17.11` paths; they belong to frozen protocols and are not part of this matrix.
- PostgreSQL 16 or older would need a Cargo feature and matrix entries; it is not offered without a
  documented need.
- PostgreSQL 19 is supported from 19.0 (released 2026-11-19; 19rc1 before). pgrx 0.19.3, the pinned version,
  downloads 19beta4 for `--pg19 download`, so CI builds 19.0 from its pinned source tarball. pgrx 0.19.4 and 0.20
  download 19rc2; moving to a newer pgrx is a separate change (pgrx 0.20 changes many APIs).
- pgrx 0.19.4 carries the fix for CVE-2026-6460 (composite datums read under an incompatible row type). pg_morlet
  reads no composite datums through pgrx (no `PgHeapTuple`, `composite_type!` or trigger tuples), so it is not
  affected. An extension built with that fix against the November 2026 minor releases (17.12, 18.7, 19.0) does
  not load on earlier minor releases, which pg_morlet's packages avoid by staying on 0.19.3.

## Loading from a separate directory (PostgreSQL 18 and later)

From SQL 0.3.7 (#315), pg_morlet can be loaded from a directory outside the server's installation, for example an
image volume mounted into a PostgreSQL 18 or 19 container. Put the control and SQL files in `<dir>/share/extension`
and the library in `<dir>/lib`, then set, as a superuser or in `postgresql.conf`:

```
extension_control_path = '$system:<dir>/share'
dynamic_library_path = '$libdir:<dir>/lib'
```

and run `CREATE EXTENSION pg_morlet`. No `shared_preload_libraries` entry is needed. Databases created before 0.3.7
load the library from `$libdir` until `ALTER EXTENSION pg_morlet UPDATE`.

**Ready-made image.** From 0.3.9-alpha.1, each release publishes an extension-only image for
PostgreSQL 18, `ghcr.io/merkhet-io/pg_morlet:<version>-pg18` and from 0.4.0-beta.2 one for PostgreSQL 19,
`<version>-pg19` (linux/amd64 and linux/arm64, built against Debian
bookworm's glibc like the official postgres images). It holds only `/share/extension/pg_morlet*`, `/lib/pg_morlet.so`
and the licence. Mount it at `/extensions/pg_morlet`, for example as a Kubernetes image volume, and use the two
settings above with `<dir>` = `/extensions/pg_morlet`. Without image volumes, copy the files out:

```sh
cid=$(docker create ghcr.io/merkhet-io/pg_morlet:<version>-pg18 /none)
docker cp "$cid:/share" ./pg_morlet/ && docker cp "$cid:/lib" ./pg_morlet/ && docker rm "$cid"
```

Verify it with `gh attestation verify oci://ghcr.io/merkhet-io/pg_morlet:<version>-pg18 --owner merkhet-io`. pgvector,
for probe search, is a separate extension.

**Tests.** `tests/on_demand.sh` (CI, PostgreSQL 18 and 19) packages the extension into a separate directory, moves the
server's own copy aside and checks it from there. Before each release, `deploy/extension_trial.sh` mounts the image's
files into a clean `postgres` image of its major (18 or 19) and checks install, append, read, statistics and a restart.

## TOAST compression (PostgreSQL 19)

PostgreSQL 19 changes `default_toast_compression` from `pglz` to `lz4` (when built with lz4, as packages
are). pg_morlet pins the TOAST compression of every column that holds samples or values derived from them
to `pglz`, so a collection stores the same bytes on 17, 18 and 19, and published storage figures (all
measured with pglz) stay valid (#280):

- Tables that pg_morlet's functions create name `COMPRESSION pglz` on `_chunks.encoded` and `.summary`,
  `_segments.features`, `_envelopes.envelope`, `_rollups.summary`, `_ctx_values.vals`,
  `_kept_summaries.summary`, and the `samples` of `morlet_create_collection` collections.
- `ALTER EXTENSION pg_morlet UPDATE` to 0.3.6 pins the same columns of every existing collection
  (catalog only; stored values are not rewritten). `morlet_pin_toast_compression(collection)` does the same
  for one collection and returns the number of columns it changed, for example after restoring a dump
  made without compression clauses (`pg_dump --no-toast-compression`).
- Tests: `toast_compression_is_pinned_to_pglz` (creates every table with the default set to lz4) and the
  upgrade tests (every bulk column of the upgraded collections).

Measurement on PostgreSQL 19rc1 and 17.11: [evaluation/toast_compression](../evaluation/toast_compression/RESULTS.md).

## Recording end column (SQL 0.3.21)

A recording's end is the `end` of its `checkpoint`. The checkpoint also carries the extractor's carry-over samples,
so reading that one key detoasts and decompresses a few kB per recording, and functions that scan a whole collection
spent most of their time doing so (#698). From SQL 0.3.21 the recordings table also has `end_sample bigint GENERATED
ALWAYS AS ((checkpoint->>'end')::bigint) STORED`:

- `morlet_create_stream_collection` creates it as the last column. It cannot drift from the checkpoint, and inserts
  and updates never name it.
- `ALTER EXTENSION pg_morlet UPDATE` to 0.3.21 adds it to every existing stream collection. Adding a stored generated
  column **rewrites each recordings table once**, under an exclusive lock: plan the update for a quiet moment on large
  collections (the chunk tables are not touched). The updating role must own the tables, as for the 0.3.6 update.
- `morlet_add_recording_end(collection)` adds it to one collection without it, for example after restoring a dump of
  an older version into a database where 0.3.21 is installed, and returns false when it is already there.
- `morlet_collection_status`, `morlet_collection_storage`, `morlet_coverage` and `morlet_latest_per_stream` read the
  column when the collection has it and the checkpoint otherwise, with the same results. Only exactly this column
  is read (a stored generated `bigint` with this expression; any other column named `end_sample` is ignored and
  refused by `morlet_add_recording_end`), and only by a role that may select it: a role granted only some columns
  gets the checkpoint. Clients that read `checkpoint->>'end'` keep working.
- The update adds the column only to stream collections: a table with a `checkpoint` column whose `<name>_chunks`
  table in the same schema references its `recording_id` with a single-column foreign key `recording_id`. Other
  tables are not touched.
- A client that copies every column of a recording (`SELECT *`) sees one more column. It must not insert it.
- Tests: `recording_end_column_follows_the_checkpoint` (with and without the column, re-adding it, appends, a
  conflicting column of the same name) and the upgrade tests (every upgraded collection has the column, equal to the
  checkpoint).

## What PostgreSQL 19 adds for MorletDB

A development review of the 19.0 release notes against pg_morlet ([evaluation/pg19_features](../evaluation/pg19_features/README.md)):
the most useful addition is `REPACK (CONCURRENTLY)`, which gives the space of removed recordings back to the disk
while appends continue (checked on 19.0: kept chunks byte for byte unchanged, `morlet_verify` clean). Selective
`NOTIFY` wakeups help commit notifications, `WAIT FOR LSN` gives read-your-writes on standbys, and new statistics views
help the steward. Using them is optional; pg_morlet's SQL stays the same on 17, 18 and 19.

Measured 2026-11-20 on MorletDB's own tasks, same session, on a desktop and a Raspberry Pi (development runs):
19.0 stores byte-identical chunks and envelopes and returns identical search results; reading every sample is 7%
faster; reads, search, `latest` and verify are otherwise within ±3%, and so are loads and envelope builds on the
desktop (on the Pi, write times varied too much between rounds to compare); commit notifications keep their rate
with many idle listeners (19 lost 1–3%), where 17 loses up to half. In a desktop-only check, `pg_upgrade` from 17
works once the new cluster is created without data checksums (or the old one gets them). See the [measurements](../evaluation/pg19_features/README.md#measured-on-morletdbs-own-tasks-2026-11-20).

## Capture append guard (SQL 0.3.22)

The update from 0.3.21 installs an append guard on chunk tables of collections with captures already enabled.
Newly enabled capture collections receive the same guard. Samples and checkpoints are not rewritten; trigger
installation takes a table lock, so schedule the update away from active ingestion. Published captures, including
incomplete captures, reject further appends; identical retries and ordinary non-capture streams keep working.
The update does not repair captures extended before installation; inspect their lengths against their setups.

## Numerical changes (SQL 0.3.23)

After installing the new binary and SQL files, reconnect and run
`ALTER EXTENSION pg_morlet UPDATE TO '0.3.23';` in each database. This adds functions and replaces
definitions without rewriting collection tables. Capture indicator cache entries marked v1 or v2 are ignored
and left in place. Recomputing a cache miss requires the original interval to be readable. An envelope
spectrum band with fewer than two usable FFT bins now raises an error. See [spectral analysis](spectral-analysis.md).

Stored extractor checkpoints, segment values, chunks and search envelopes retain their versions.
Opt in separately to [v2 features](morlet-extractor.md) and
[centered context values](context-workflow.md). Neither choice is required to read older recordings.
