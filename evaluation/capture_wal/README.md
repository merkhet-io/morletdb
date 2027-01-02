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

## Results

Development run with bundled SQLite 3.50.2, macOS arm64, release build.
The [protocol](https://github.com/merkhet-io/morletdb/commit/ae41a00d) preceded the run.
Quantities in the last three columns are totals for 64 captures. WAL length
includes the 32-byte header and each frame's 24-byte header. File growth is
the change in database size between the initial checkpoint and closing the
file after the final checkpoint.

| Samples | Page bytes | Frames | WAL bytes | File growth in bytes |
| ---: | ---: | ---: | ---: | ---: |
| 128 | 512 | 1,993 | 1,068,280 | 308,736 |
| 128 | 1,024 | 1,695 | 1,776,392 | 190,464 |
| 128 | 2,048 | 1,265 | 2,621,112 | 249,856 |
| 128 | 4,096 | 864 | 3,559,712 | 155,648 |
| 128 | 8,192 | 713 | 5,858,040 | 155,648 |
| 128 | 16,384 | 650 | 10,665,232 | 49,152 |
| 128 | 65,536 | 641 | 42,023,992 | 0 |
| 32,768 | 512 | 14,916 | 7,995,008 | 6,697,472 |
| 32,768 | 1,024 | 8,038 | 8,423,856 | 6,512,640 |
| 32,768 | 2,048 | 4,421 | 9,160,344 | 6,555,648 |
| 32,768 | 4,096 | 2,481 | 10,221,752 | 6,438,912 |
| 32,768 | 8,192 | 1,630 | 13,392,112 | 6,479,872 |
| 32,768 | 16,384 | 1,232 | 20,214,688 | 6,438,912 |
| 32,768 | 65,536 | 999 | 65,494,472 | 9,175,040 |

For 128 samples, moving from 4,096 to 1,024 byte pages reduced WAL length
per capture from 54.3 to 27.1 KiB but increased file growth per capture
from 2.38 to 2.91 KiB. At 32,768 samples the corresponding WAL figures
were 156.0 and 128.5 KiB, with file growth of 98.25 and 99.38 KiB.
For the shortest captures at 65,536 bytes per page, the initial file
already had enough space. Zero file growth still cost over 40 MiB of WAL.
Every retry left the WAL length unchanged and all samples survived reopening
bit for bit.

Smaller pages traded fewer WAL bytes for more frames. This workload excludes
concurrent readers, a growing index near RAM size, automatic checkpoints and
SD-card latency. The page size default stays unchanged. A follow-up on the
target device should record device writes and tail latency separately for
each page size under the same durability setting and checkpoint policy.
