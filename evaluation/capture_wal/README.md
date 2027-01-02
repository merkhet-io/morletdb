# SQLite capture writes by page size (#705)

This development control measures logical write volume. It estimates neither the
bytes written by a flash controller nor the duration of a checkpoint.

## Protocol

Use the bundled SQLite in `morlet-sqlite`, an empty format-2 file with incremental
vacuum, one writer, no retention, and WAL with full synchronization. Compare
512, 1,024, 2,048, 4,096, 8,192, 16,384 and 65,536 byte pages. For each page
size and workload start a new file. Use one channel of either 128 or 32,768
samples per capture. Restart the same deterministic 24-bit integer generator
at seed 705 for each case. The first sample is negative zero. Write 64 distinct
captures in separate transactions, including the first setup in the count.

Create the series first, then truncate the WAL at a checkpoint. Disable both
automatic and background checkpoints in this isolated test so that all commits
accumulate in one WAL. Keep normal append validation and retry each capture
once. Verify that retries append no frames, checkpoint all frames at the end,
reopen the file and verify every sample bit. Report total WAL length, committed
frames and database growth excluding the WAL. Compare WAL length and growth per
capture across page sizes for each workload. Do not select defaults from this
small synthetic run.

```sh
cargo test --locked --release -p morlet-sqlite --lib capture_wal_volume -- --ignored --nocapture
```
