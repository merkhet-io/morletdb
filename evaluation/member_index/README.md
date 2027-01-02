# Does the explicit recording ID index change capture writes? (#795)

## Protocol

This is a paired development experiment. A preliminary trace on the released
schema already showed 69 frames for each recording ID index per 64 captures.
Freeze this protocol before measuring a file without the named index.
Use only fresh scratch databases. The [format 2 schema](../../docs/file-format.md)
is frozen and includes the explicit index. The variant is experimental.

1. For each size, create two format 2 stores. Verify the UNIQUE constraint and
   the named index have the same columns, directions, collations and auxiliary
   columns. In one scratch file only, omit `acquisition_members_by_recording`.
   Repack both before creating the series, with 4,096-byte pages and incremental
   vacuum. Use the bundled SQLite, normal checkpoint policy and FULL durability.
2. Repeat the workload from #792. Use one role, 128 or 32,768 samples, the
   24-bit generator seeded at 705 with a leading negative zero, one series
   and 64 sequenced captures. Close after creating the series. Count one
   transaction per capture including the first setup. Retry each one.
3. Count WAL frames, file bytes after checkpoint and frames whose pages belong
   to either recording ID index according to SQLite dbstat after each commit.
   Reject a WAL restart, an extra commit or retry growth. Verify that every
   recording reopens bit for bit and that duplicate recording IDs fail.
4. Inspect the retention DELETE plan in both files. Run the actual retention
   policy to keep the last two captures. Check the surviving sequence numbers,
   referential integrity and database integrity. Take these steps after the
   write measurements.

Report both workloads and any discrepancies with the preliminary trace.
No timings, hardware wear estimates, migrations or changes to the writer.

```sh
cargo test --locked --release -p morlet-sqlite --test capture_index -- --ignored --nocapture
```

## Results

The [test](../../crates/morlet-sqlite/tests/capture_index.rs) ran with
SQLite 3.50.2 on macOS arm64 after protocol commit `f42519b8`.
Each row covers 64 captures and 64 identical retries. Database sizes exclude
the WAL. The initial size includes the series. The final size is measured
after checkpoint and close, before the retention test.

| Samples | Indexes on recording ID | Total frames | UNIQUE frames | Named frames | WAL bytes | Initial DB bytes | Final DB bytes |
|---:|---|---:|---:|---:|---:|---:|---:|
| 128 | Both | 864 | 69 | 69 | 3,559,712 | 86,016 | 241,664 |
| 128 | UNIQUE only | 795 | 69 | 0 | 3,275,432 | 81,920 | 225,280 |
| 32,768 | Both | 2,481 | 69 | 69 | 10,221,752 | 86,016 | 6,524,928 |
| 32,768 | UNIQUE only | 2,412 | 69 | 0 | 9,937,472 | 81,920 | 6,508,544 |

Both baselines matched the preliminary trace. Omitting the named index
saved 69 frames in each pair, **7.99%** and **2.78%** of total frames
respectively. Each frame has a 24-byte header and a 4,096-byte page. The
WAL has one 32-byte header. Each variant saved 284,280 WAL bytes in total,
about 4.34 KiB per capture. The final database was 16 KiB smaller in each
pair, of which 4 KiB was already saved before appending.

Both full indexes have `recording_id` as their only key. The UNIQUE constraint
also supplies the primary key columns of this WITHOUT ROWID table in its
index. Both layouts used the same covering index for the deletion in
[retention](../../crates/morlet-sqlite/src/retention.rs).

```text
SEARCH acquisition_members USING COVERING INDEX sqlite_autoindex_acquisition_members_1 (recording_id=?)
```

All four files rejected a second role with the same recording ID. Retrying
added no WAL bytes. All samples reopened bit for bit including signed zero.
Only sequences 63 and 64 remained after retention. Foreign key and integrity
checks passed.

## Decision

Keep the named index in format 2. It is part of the frozen schema, and an
external query may refer to it by name with `INDEXED BY`. For a future
format, omit the duplicate and retain the UNIQUE constraint. Check the
effect on multiple roles, larger files, external readers and upgrade paths
before adopting that change. These small runs measure logical writes.
Flash writes, append latency and stalls near device RAM size remain open.
