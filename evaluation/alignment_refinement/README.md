# Can nearby raw windows recover the dense-grid winner?

**Refining the first coarse result recovered zero misses** at the default lag
on these six synthetic signals. Selecting five windows with a wider lag and
refining around them recovered 5,998 misses. That still left 2,174 hits
found by the dense grid out of reach, at a cost of about 16 extra raw
windows per query. Keep the current defaults while testing simpler options.

This is a development experiment for #791 using the [existing placement sweep](../grid_offsets/README.md).
The [protocol](PROTOCOL.md) was committed as `734d7b8a` before the full run.
Each setting reuses the same 12,288 placements, noise and distractors.
These are dependent observations on fixed signals. They cannot establish
recall on independent recordings or with approximate retrieval.

## Results

The initial gallery has 12 stored windows at stride 2,048. The selector ranks
them all. For each of the first K windows, add valid starts 512 and 1,024
samples to either side in that recording. Deduplicate starts within a recording
and recompute the encoded envelopes from raw samples. Score the union with all
12 original windows at lag fraction **0.075** in every setting. A hit means the
winning window is in the target recording and contains the planted midpoint.

The unrefined baseline has **3,944 hits (32.10%)**. No setting lost a baseline
hit or turned a dense-grid miss into a hit in these trials. Both outcomes
are possible in other galleries as the set of competing windows changes.

| Selector lag | K | Hits | Hit rate | Gained | Dense winner included | Near start | Extra windows/query | Raw KiB/query |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0.075 | 1 | 3,944 | 32.10% | 0 | 33.50% | 32.64% | 3.68 | 117.73 |
| 0.075 | 2 | 4,245 | 34.55% | 301 | 35.95% | 34.90% | 7.65 | 244.85 |
| 0.075 | 5 | 6,923 | 56.34% | 2,979 | 57.74% | 56.80% | 15.55 | 497.52 |
| 0.075 | 12 | 12,116 | 98.60% | 8,172 | 100.00% | 100.00% | 24.00 | 768.00 |
| 0.15 | 1 | 7,404 | 60.25% | 3,460 | 61.65% | 61.30% | 3.39 | 108.54 |
| 0.15 | 2 | 7,775 | 63.27% | 3,831 | 64.67% | 64.13% | 7.36 | 235.50 |
| 0.15 | 5 | 9,942 | 80.91% | 5,998 | 82.31% | 81.86% | 16.01 | 512.26 |
| 0.15 | 12 | 12,116 | 98.60% | 8,172 | 100.00% | 100.00% | 24.00 | 768.00 |

- **Dense winner included** is also the fraction with the same final winning
  recording and start as exhaustive stride 512. The refined set is a subset
  of that grid. With the same final score and tie order, the dense winner
  always wins when present. Expanding all 12 windows reproduced the exact
  winner and score on all trials.
- **Near start** means some target candidate starts within 300 samples of
  alignment. It is measured after selection. Even at 100% coverage, 172
  short impacts still lose to a distractor.
- **Extra windows** counts distinct off-grid starts per query after deduplication.
  **Raw KiB** charges 4,096 binary64 samples per extra start. Overlapping
  windows may share reads. These are logical volumes. They exclude the
  initial search, the exhaustive control, SQL, decoding costs and physical I/O.

Per-signal hits out of 2,048 placements show where the five-window strategy
struggles. The two middle columns use different lags only for selection.

| Signal | Samples | Coarse | K = 5, 0.075 | K = 5, 0.15 | Dense |
|---|---:|---:|---:|---:|---:|
| Impact | 128 | 542 | 658 | 1,218 | 1,876 |
| Impact | 512 | 619 | 952 | 1,568 | 2,048 |
| Impact | 1,536 | 635 | 1,540 | 2,048 | 2,048 |
| Chirp | 128 | 620 | 743 | 1,359 | 2,048 |
| Chirp | 512 | 685 | 1,114 | 1,701 | 2,048 |
| Chirp | 1,536 | 843 | 1,916 | 2,048 | 2,048 |

## Implications

If the first result is a distractor, expanding only its recording cannot
supply any new target windows. Increasing K helps, but even the wider
five-window selector found only 1,218 of 2,048 placements of the shortest impact.
The [original controls](../grid_offsets/README.md) reached 60.76% by widening
the lag alone at stride 2,048 and 98.37% with stride 1,024 at that wider lag.
The latter stores 20 windows in this gallery and needs no off-grid raw data.
It merits a direct comparison with stride 512 at the default lag (36 stored
windows, 98.60%) before adding query-time refinement.

A deployment decision still needs independent positive and negative queries,
realistic candidate budgets, exclusions, missing raw data, approximate search,
and storage and latency measurements under the [search contract](../../docs/search-contract.md).
This experiment changes no search settings or representation.

## Reproduce

From the repository root with the pinned Rust toolchain and
[NumPy](../requirements.txt), run the [Rust example](../../crates/morlet-core/examples/grid_offsets/refine.rs)
and compare with the recorded [counts](results.csv).

```sh
cargo test --locked -p morlet-core --example grid_offsets
cargo build --locked --release -p morlet-core --example grid_offsets
target/release/examples/grid_offsets --refine > /tmp/refined.csv
cmp /tmp/refined.csv evaluation/alignment_refinement/results.csv
python3 evaluation/alignment_refinement/check.py
```

The [independent check](check.py) uses the [NumPy signal and envelope implementation](../grid_offsets/check.py),
full correlation and a distance filter over the entire dense grid to construct
each candidate set. It verified the hit flags for both original baselines
at every placement and all 11 counts in each of the 48 Rust rows.
