# How often does a planted event win on the stored grid?

On this **synthetic control**, reducing stride from 2,048 to 512 samples at
the default lag raised top-1 hits from 3,944 to 12,116 out of 12,288 trials.
The shorter stride still missed 172 placements of the shortest vibration
impact. One miss occurred with just a 16-sample shift. Even a window start
inside the lag radius can lose to a distractor.

This is an exhaustive placement sweep for six fixed signals, with one noise
realization and three distractors per setting. Placements share the same
waveforms. The percentages describe this gallery. They do not estimate the
probability of finding an event in a field recording.

## What was measured

The [protocol](PROTOCOL.md) was committed as `4917d7c3` before the first
full run. Each row below gives the number of placements where the **first**
exact result was a target window containing the planted event midpoint.
The query has 4,096 samples. Each recording has 8,192. Each signal and
duration contributes 2,048 placements in each setting. The gallery holds
the same physical traces when the stride changes, including the distractors.

| Stride | Lag fraction | Hits / 12,288 | Hit rate | Misses repaired by one aligned window |
|---:|---:|---:|---:|---:|
| 2,048 | 0 | 994 | 8.09% | 11,294 |
| 2,048 | 0.075 | 3,944 | 32.10% | 8,344 |
| 2,048 | 0.15 | 7,466 | 60.76% | 4,822 |
| 1,024 | 0 | 1,988 | 16.18% | 10,300 |
| 1,024 | 0.075 | 7,888 | 64.19% | 4,400 |
| 1,024 | 0.15 | 12,088 | 98.37% | 200 |
| 512 | 0 | 3,872 | 31.51% | 8,416 |
| 512 | 0.075 | 12,116 | 98.60% | 172 |
| 512 | 0.15 | 12,288 | 100.00% | 0 |

At lag fraction 0.075 the six cases break down as follows, each out of 2,048.

| Signal | Duration in samples | Stride 2,048 | Stride 1,024 | Stride 512 |
|---|---:|---:|---:|---:|
| Impact | 128 | 542 | 1,084 | 1,876 |
| Impact | 512 | 619 | 1,238 | 2,048 |
| Impact | 1,536 | 635 | 1,270 | 2,048 |
| Chirp | 128 | 620 | 1,240 | 2,048 |
| Chirp | 512 | 685 | 1,370 | 2,048 |
| Chirp | 1,536 | 843 | 1,686 | 2,048 |

Every miss here became a hit after adding the single target window at the
known aligned start. This is a counterfactual using ground truth. Real
queries do not know that start. No ANN index was used, so these misses
occurred before any approximation in candidate retrieval. There is no
estimate of ANN recall in this experiment.

[placements.csv](placements.csv) records the exact counts and one character
per placement in ascending order from 0 to 2,047. `H` means hit, `G` means
a miss repaired by the extra aligned window, and `M` means any other miss.
For each stride the placement modulo stride is the grid offset. Every
residue occurs once, twice or four times depending on stride.

## Cost for these short recordings

The [measured costs](cost.csv) are per gallery of **four** recordings.
Building computes and encodes the envelopes. A scan decodes every stored
envelope and evaluates its distance with a prepared query. The timings are
local release-mode medians on an Apple M5 Max, macOS 27.0.1, Rust 1.99.0.
The work excludes SQL, disk, indexing, raw ingestion and query preparation.

| Stride | Windows | Payload bytes | Build µs |
|---:|---:|---:|---:|
| 2,048 | 12 | 9,852 | 1,176.82 |
| 1,024 | 20 | 16,420 | 1,943.79 |
| 512 | 36 | 29,556 | 3,523.99 |

For each envelope of length 410, lag `k` contributes `410 - |k|` scalar
products. Sum those lengths over both lag directions, counting zero once,
and multiply by the number of stored windows.

| Stride | Lag fraction | Products | Scan µs |
|---:|---:|---:|---:|
| 2,048 | 0 | 4,920 | 22.44 |
| 2,048 | 0.075 | 288,960 | 109.99 |
| 2,048 | 0.15 | 559,776 | 151.66 |
| 1,024 | 0 | 8,200 | 37.42 |
| 1,024 | 0.075 | 481,600 | 183.18 |
| 1,024 | 0.15 | 932,960 | 252.75 |
| 512 | 0 | 14,760 | 67.08 |
| 512 | 0.075 | 866,880 | 329.95 |
| 512 | 0.15 | 1,679,328 | 454.50 |

Each complete window adds 821 bytes of encoded payload. The number of
windows per recording is `1 + floor((8192 - 4096) / stride)`. Thus the
shortest stride tripled storage here. For long recordings at these strides
the ratio approaches four. A larger lag increases scoring work without
adding stored windows.

## Reproduce

From the repository root with the pinned Rust toolchain and NumPy from
[evaluation requirements](../requirements.txt), run the [Rust control](../../crates/morlet-core/examples/grid_offsets.rs).
Use an idle machine for the timing run.

```sh
cargo test --locked -p morlet-core --example grid_offsets
cargo build --locked --release -p morlet-core --example grid_offsets
target/release/examples/grid_offsets --sweep > /tmp/placements.csv
cmp /tmp/placements.csv evaluation/grid_offsets/placements.csv
target/release/examples/grid_offsets --cost
python evaluation/grid_offsets/check.py
```

The [independent check](check.py) regenerates the waveforms, uses NumPy FFT,
convolution, binary16 rounding and full correlation, and compares top-1
outcomes with the recorded CSV. It also checks the window counts, products
and payload sizes. Timings vary with the host and load.
