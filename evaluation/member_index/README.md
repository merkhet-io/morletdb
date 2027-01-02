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
