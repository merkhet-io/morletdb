## A. Storage

### Set A (101,586,735 samples, canonical float64 812.7 MB)

| Arm | Raw MB | Raw ratio to float64 | Metadata + indexes MB | Samples + metadata MB (no search structures) |
|---|---:|---:|---:|---:|
| M-srv | 158.4 | 0.195 | 16.3 | 174.7 |
| M-emb | 201.2 | 0.248 | 0.5 | 201.8 |
| TDB-f best raw (L2, tile 262144, Zstd(19)) | 315.2 | 0.388 | 2.9 | 318.1 |
| TDB-f best total (L1, tile 32768, Zstd(19)) | 315.3 | 0.388 | 0.1 | 315.4 |

M-srv raw against TDB-f best raw: smaller (-49.7%). M-emb raw against TDB-f best raw: smaller (-36.2%).

<details><summary>Every TDB-f member</summary>

| Layout | Tile | Filters | Raw MB | Metadata MB | Load s | Gate 1 |
|---|---:|---|---:|---:|---:|---|
| L1 | 4096 | Zstd(19) | 373.9 | 0.5 | 35.4 | pass |
| L1 | 4096 | ByteShuffle, Zstd(19) | 593.6 | 0.5 | 33.9 | pass |
| L1 | 4096 | BitShuffle, Zstd(19) | 605.9 | 0.5 | 21.7 | pass |
| L1 | 4096 | XOR, Zstd(19) | 622.5 | 0.5 | 24.2 | pass |
| L1 | 4096 | ByteShuffle, Zstd(3) | 620.4 | 0.5 | 4.5 | pass |
| L1 | 32768 | Zstd(19) | 315.3 | 0.1 | 31.6 | pass |
| L1 | 32768 | ByteShuffle, Zstd(19) | 585.8 | 0.1 | 24.7 | pass |
| L1 | 32768 | BitShuffle, Zstd(19) | 604.1 | 0.1 | 18.2 | pass |
| L1 | 32768 | XOR, Zstd(19) | 607.4 | 0.1 | 21.8 | pass |
| L1 | 32768 | ByteShuffle, Zstd(3) | 616.3 | 0.1 | 2.6 | pass |
| L1 | 262144 | Zstd(19) | 315.9 | 0.1 | 31.2 | pass |
| L1 | 262144 | ByteShuffle, Zstd(19) | 586.6 | 0.1 | 24.8 | pass |
| L1 | 262144 | BitShuffle, Zstd(19) | 605.0 | 0.1 | 18.4 | pass |
| L1 | 262144 | XOR, Zstd(19) | 608.3 | 0.1 | 22.3 | pass |
| L1 | 262144 | ByteShuffle, Zstd(3) | 617.1 | 0.1 | 2.9 | pass |
| L2 | 4096 | Zstd(19) | 373.7 | 3.5 | 17.3 | pass |
| L2 | 4096 | ByteShuffle, Zstd(19) | 593.4 | 3.6 | 16.7 | pass |
| L2 | 4096 | BitShuffle, Zstd(19) | 605.7 | 3.6 | 13.2 | pass |
| L2 | 4096 | XOR, Zstd(19) | 622.3 | 3.6 | 13.7 | pass |
| L2 | 4096 | ByteShuffle, Zstd(3) | 620.2 | 3.6 | 5.5 | pass |
| L2 | 32768 | Zstd(19) | 315.2 | 3.0 | 19.3 | pass |
| L2 | 32768 | ByteShuffle, Zstd(19) | 585.7 | 3.0 | 15.6 | pass |
| L2 | 32768 | BitShuffle, Zstd(19) | 604.0 | 3.0 | 12.4 | pass |
| L2 | 32768 | XOR, Zstd(19) | 607.3 | 3.0 | 14.6 | pass |
| L2 | 32768 | ByteShuffle, Zstd(3) | 616.3 | 3.0 | 5.0 | pass |
| L2 | 262144 | Zstd(19) | 315.2 | 2.9 | 18.9 | pass |
| L2 | 262144 | ByteShuffle, Zstd(19) | 585.7 | 2.9 | 15.5 | pass |
| L2 | 262144 | BitShuffle, Zstd(19) | 604.0 | 2.9 | 12.8 | pass |
| L2 | 262144 | XOR, Zstd(19) | 607.3 | 2.9 | 14.6 | pass |
| L2 | 262144 | ByteShuffle, Zstd(3) | 616.4 | 2.9 | 5.3 | pass |

</details>

### Set B (636,780,432 samples, canonical float64 5,094.2 MB)

| Arm | Raw MB | Raw ratio to float64 | Metadata + indexes MB | Samples + metadata MB (no search structures) |
|---|---:|---:|---:|---:|
| M-srv | 875.5 | 0.172 | 50.1 | 925.5 |
| M-emb | 916.3 | 0.180 | 1.6 | 917.9 |
| TDB-f best raw (L2, tile 262144, Zstd(19)) | 1,165.2 | 0.229 | 8.2 | 1,173.5 |
| TDB-f best total (L1, tile 32768, Zstd(19)) | 1,166.3 | 0.229 | 0.4 | 1,166.7 |

M-srv raw against TDB-f best raw: smaller (-24.9%). M-emb raw against TDB-f best raw: smaller (-21.4%).

<details><summary>Every TDB-f member</summary>

| Layout | Tile | Filters | Raw MB | Metadata MB | Load s | Gate 1 |
|---|---:|---|---:|---:|---:|---|
| L1 | 4096 | Zstd(19) | 1,252.9 | 2.5 | 347.9 | pass |
| L1 | 4096 | ByteShuffle, Zstd(19) | 2,944.4 | 2.5 | 246.1 | pass |
| L1 | 4096 | BitShuffle, Zstd(19) | 3,082.8 | 2.5 | 111.1 | pass |
| L1 | 4096 | XOR, Zstd(19) | 2,555.8 | 2.5 | 230.1 | pass |
| L1 | 4096 | ByteShuffle, Zstd(3) | 3,035.8 | 2.5 | 22.1 | pass |
| L1 | 32768 | Zstd(19) | 1,166.3 | 0.4 | 312.9 | pass |
| L1 | 32768 | ByteShuffle, Zstd(19) | 2,902.0 | 0.4 | 191.0 | pass |
| L1 | 32768 | BitShuffle, Zstd(19) | 3,073.5 | 0.4 | 94.4 | pass |
| L1 | 32768 | XOR, Zstd(19) | 2,332.5 | 0.4 | 217.2 | pass |
| L1 | 32768 | ByteShuffle, Zstd(3) | 3,020.6 | 0.4 | 12.0 | pass |
| L1 | 262144 | Zstd(19) | 1,169.4 | 0.1 | 301.0 | pass |
| L1 | 262144 | ByteShuffle, Zstd(19) | 2,906.5 | 0.1 | 191.4 | pass |
| L1 | 262144 | BitShuffle, Zstd(19) | 3,078.5 | 0.1 | 98.1 | pass |
| L1 | 262144 | XOR, Zstd(19) | 2,337.1 | 0.1 | 207.9 | pass |
| L1 | 262144 | ByteShuffle, Zstd(3) | 3,025.3 | 0.1 | 11.6 | pass |
| L2 | 4096 | Zstd(19) | 1,251.4 | 12.2 | 144.0 | pass |
| L2 | 4096 | ByteShuffle, Zstd(19) | 2,942.3 | 12.3 | 108.0 | pass |
| L2 | 4096 | BitShuffle, Zstd(19) | 3,080.7 | 12.3 | 66.2 | pass |
| L2 | 4096 | XOR, Zstd(19) | 2,553.6 | 12.3 | 100.7 | pass |
| L2 | 4096 | ByteShuffle, Zstd(3) | 3,033.6 | 12.3 | 22.2 | pass |
| L2 | 32768 | Zstd(19) | 1,165.3 | 8.8 | 304.0 | pass |
| L2 | 32768 | ByteShuffle, Zstd(19) | 2,900.5 | 8.8 | 102.7 | pass |
| L2 | 32768 | BitShuffle, Zstd(19) | 3,071.8 | 8.8 | 69.7 | pass |
| L2 | 32768 | XOR, Zstd(19) | 2,331.0 | 8.8 | 118.5 | pass |
| L2 | 32768 | ByteShuffle, Zstd(3) | 3,019.0 | 8.8 | 18.5 | pass |
| L2 | 262144 | Zstd(19) | 1,165.2 | 8.2 | 180.3 | pass |
| L2 | 262144 | ByteShuffle, Zstd(19) | 2,900.4 | 8.2 | 121.5 | pass |
| L2 | 262144 | BitShuffle, Zstd(19) | 3,071.7 | 8.2 | 63.2 | pass |
| L2 | 262144 | XOR, Zstd(19) | 2,331.0 | 8.2 | 123.9 | pass |
| L2 | 262144 | ByteShuffle, Zstd(3) | 3,019.0 | 8.2 | 21.1 | pass |

</details>

Set B search structures at T2:

| Structure | MB |
|---|---:|
| MorletDB envelope table + indexes | 305.8 |
| MorletDB probe table (without HNSW) | 305.8 |
| MorletDB HNSW index | 360.2 |
| TileDB envelope array (DoubleDelta, Zstd(19)) | 228.7 |
| TileDB-Vector-Search IVF_FLAT | 507.4 |
| TileDB-Vector-Search VAMANA | 619.8 |

WAL after settling (not in totals): 1,057.0 MB.

## B. Build times (one run each)

| What | Seconds |
|---|---:|
| M-srv load Set A | 11.7 |
| M-srv load Set B t0 (+124 files) | 3.5 |
| M-srv envelope build t0 (15,431 windows) | 3.5 |
| M-srv load Set B t1 (+496 files) | 14.0 |
| M-srv envelope build t1 (61,565 windows) | 98.7 |
| M-srv load Set B t2 (+1860 files) | 52.4 |
| M-srv envelope build t2 (231,236 windows) | 594.2 |
| M-srv probe enable (t0) | 1.4 |
| M-emb load Set A | 10.3 |
| M-emb load Set B | 67.6 |
| TDB-f fastest load Set A (L1, 32768, ByteShuffle, Zstd(3)) | 2.6 |
| TDB-f fastest load Set B (L1, 262144, ByteShuffle, Zstd(3)) | 11.6 |
| TileDB envelope array write t0 | 0.2 |
| TileDB-Vector-Search IVF_FLAT build t0 | 1.2 |
| TileDB-Vector-Search VAMANA build t0 | 9.6 |
| TileDB envelope array write t1 | 0.6 |
| TileDB-Vector-Search IVF_FLAT build t1 | 3.0 |
| TileDB-Vector-Search VAMANA build t1 | 70.8 |
| TileDB envelope array write t2 | 2.5 |
| TileDB-Vector-Search IVF_FLAT build t2 | 7.8 |
| TileDB-Vector-Search VAMANA build t2 | 393.9 |

## C. Interval reads (ms, p50 / p95)

| Arm | R1 | R2 | R3 | R6 |
|---|---|---|---|---|
| M-srv (client container) | 0.45 / 0.55 | 1.59 / 1.74 | 3.14 / 3.39 | 1.89 / 2.12 |
| M-emb | 13.49 / 13.92 | 55.79 / 58.59 | 83.78 / 89.14 | 276.52 / 284.54 |
| TDB-f best per read | 1.40 / 1.57 | 2.08 / 2.28 | 5.53 / 6.01 | 16.49 / 18.29 |

- R1: best TDB-f member L2, tile 4096, ByteShuffle, Zstd(3). M-emb against it: slower; M-srv against it: faster.
- R2: best TDB-f member L2, tile 32768, Zstd(19). M-emb against it: slower; M-srv against it: faster.
- R3: best TDB-f member L2, tile 32768, Zstd(19). M-emb against it: slower; M-srv against it: faster.
- R6: best TDB-f member L1, tile 32768, Zstd(19). M-emb against it: slower; M-srv against it: faster.

## D. Retrieval

### Exhaustive (ms, p50 / p95; all equal M-exact's top 10 unless marked)

| Tier | Filter | M-exact | M-screen | T-exact 1 thread | T-exact 3 threads | T-exact 8 threads |
|---|---|---|---|---|---|---|
| t0 | F0 | 99.59 / 101.18 | 27.59 / 29.01 | 95.13 / 98.26 | 38.65 / 39.80 | 23.94 / 25.76 |
| t0 | F1 | 25.35 / 25.80 | 10.63 / 11.42 | 24.49 / 26.14 | 11.86 / 12.53 | 7.99 / 8.53 |
| t0 | F2 | 4.06 / 4.22 | 5.71 / 6.07 | 7.55 / 8.15 | 6.18 / 6.56 | 4.93 / 5.23 |
| t1 | F0 | 184.18 / 253.27 | 73.37 / 125.32 | 454.51 / 462.10 | 187.98 / 193.95 | 116.69 / 126.21 |
| t1 | F1 | 60.52 / 77.18 | 52.99 / 67.02 | 119.55 / 121.06 | 49.13 / 50.43 | 30.17 / 32.83 |
| t1 | F2 | 12.57 / 13.38 | 10.14 / 15.11 | 23.43 / 25.27 | 14.49 / 15.44 | 11.89 / 13.07 |
| t2 | F0 | 664.85 / 676.35 | 165.89 / 169.37 | 1794.73 / 1825.15 | 692.28 / 715.27 | 452.44 / 499.71 |
| t2 | F1 | 189.26 / 193.04 | 62.96 / 69.61 | 463.60 / 471.33 | 184.75 / 192.99 | 117.47 / 139.46 |
| t2 | F2 | 27.81 / 28.69 | 12.40 / 13.01 | 62.27 / 64.20 | 26.55 / 27.82 | 17.85 / 21.92 |

### At matched recall (fastest member by p95 reaching recall@10 ≥ level)

| Tier | Filter | Level | MorletDB member | MorletDB p50 / p95 | TileDB member | TileDB p50 / p95 | MorletDB against TileDB |
|---|---|---|---|---|---|---|---|
| t0 | F0 | 0.95 | M-probe-50 | 16.07 / 20.15 | T-exact threads=8 | 23.94 / 25.76 | faster |
| t0 | F1 | 0.95 | M-screen | 10.63 / 11.42 | T-exact threads=8 | 7.99 / 8.53 | slower |
| t0 | F2 | 0.95 | M-exact | 4.06 / 4.22 | T-exact threads=8 | 4.93 / 5.23 | faster |
| t0 | F0 | 0.99 | M-probe-50 | 16.07 / 20.15 | T-exact threads=8 | 23.94 / 25.76 | faster |
| t0 | F1 | 0.99 | M-screen | 10.63 / 11.42 | T-exact threads=8 | 7.99 / 8.53 | slower |
| t0 | F2 | 0.99 | M-exact | 4.06 / 4.22 | T-exact threads=8 | 4.93 / 5.23 | faster |
| t1 | F0 | 0.95 | M-probe-50 | 19.17 / 31.18 | T-exact threads=8 | 116.69 / 126.21 | faster |
| t1 | F1 | 0.95 | M-probe-50 | 23.43 / 62.21 | T-exact threads=8 | 30.17 / 32.83 | no claim |
| t1 | F2 | 0.95 | M-probe-50 | 8.89 / 9.72 | T-exact threads=8 | 11.89 / 13.07 | faster |
| t1 | F0 | 0.99 | M-probe-200 | 46.46 / 74.80 | T-exact threads=8 | 116.69 / 126.21 | faster |
| t1 | F1 | 0.99 | M-probe-50 | 23.43 / 62.21 | T-exact threads=8 | 30.17 / 32.83 | no claim |
| t1 | F2 | 0.99 | M-probe-50 | 8.89 / 9.72 | T-exact threads=8 | 11.89 / 13.07 | faster |
| t2 | F0 | 0.95 | M-probe-200 | 67.13 / 161.13 | T-exact threads=8 | 452.44 / 499.71 | faster |
| t2 | F1 | 0.95 | M-screen | 62.96 / 69.61 | T-exact threads=8 | 117.47 / 139.46 | faster |
| t2 | F2 | 0.95 | M-screen | 12.40 / 13.01 | T-exact threads=8 | 17.85 / 21.92 | faster |
| t2 | F0 | 0.99 | M-screen | 165.89 / 169.37 | T-exact threads=8 | 452.44 / 499.71 | faster |
| t2 | F1 | 0.99 | M-screen | 62.96 / 69.61 | T-exact threads=8 | 117.47 / 139.46 | faster |
| t2 | F2 | 0.99 | M-screen | 12.40 / 13.01 | T-exact threads=8 | 17.85 / 21.92 | faster |

### Approximate arms: recall@10 and latency at T2

| Arm | F0 recall | F0 p50 / p95 | F1 recall | F1 p50 / p95 | F2 recall | F2 p50 / p95 |
|---|---:|---|---:|---|---:|---|
| M-probe-50 | 0.944 | 35.79 / 83.14 | 0.982 | 28.71 / 238.22 | 0.983 | 766.41 / 1173.82 |
| M-probe-200 | 0.985 | 67.13 / 161.13 | 1.000 | 93.41 / 520.32 | 0.986 | 1021.10 / 1403.66 |
| T-ann IVF_FLAT nprobe=8 K'=100 | 0.358 | 43.82 / 62.49 | 0.309 | 37.32 / 97.96 | 0.057 | 190.04 / 324.92 |
| T-ann IVF_FLAT nprobe=8 K'=300 | 0.424 | 62.13 / 91.01 | 0.379 | 63.21 / 94.64 | 0.057 | 214.88 / 375.90 |
| T-ann IVF_FLAT nprobe=8 K'=1000 | 0.489 | 100.68 / 133.29 | 0.458 | 73.51 / 81.97 | 0.064 | 142.02 / 285.81 |
| T-ann IVF_FLAT nprobe=32 K'=100 | 0.384 | 87.27 / 104.05 | 0.325 | 90.54 / 260.46 | 0.150 | 484.96 / 680.13 |
| T-ann IVF_FLAT nprobe=32 K'=300 | 0.460 | 104.83 / 137.51 | 0.405 | 96.50 / 162.28 | 0.152 | 327.63 / 558.95 |
| T-ann IVF_FLAT nprobe=32 K'=1000 | 0.539 | 121.76 / 158.87 | 0.507 | 99.11 / 109.27 | 0.168 | 173.44 / 419.41 |
| T-ann IVF_FLAT nprobe=128 K'=100 | 0.386 | 99.48 / 117.14 | 0.326 | 92.16 / 312.20 | 0.178 | 505.94 / 669.49 |
| T-ann IVF_FLAT nprobe=128 K'=300 | 0.462 | 109.27 / 149.94 | 0.403 | 93.82 / 116.45 | 0.191 | 345.06 / 525.24 |
| T-ann IVF_FLAT nprobe=128 K'=1000 | 0.542 | 125.73 / 173.07 | 0.502 | 97.95 / 116.41 | 0.207 | 246.12 / 362.01 |
| T-ann VAMANA L=50 K'=100 | 0.388 | 17.43 / 35.17 | 0.326 | 9.78 / 23.36 | 0.179 | 163.95 / 1357.48 |
| T-ann VAMANA L=50 K'=300 | 0.462 | 28.31 / 49.47 | 0.404 | 16.54 / 25.79 | 0.186 | 104.95 / 1236.17 |
| T-ann VAMANA L=50 K'=1000 | 0.542 | 56.87 / 87.67 | 0.500 | 33.16 / 42.12 | 0.203 | 216.19 / 898.97 |
| T-ann VAMANA L=200 K'=100 | 0.386 | 19.28 / 32.95 | 0.326 | 10.50 / 24.22 | 0.179 | 163.16 / 1338.60 |
| T-ann VAMANA L=200 K'=300 | 0.462 | 28.48 / 54.47 | 0.404 | 16.21 / 23.68 | 0.186 | 103.71 / 1218.06 |
| T-ann VAMANA L=200 K'=1000 | 0.542 | 55.47 / 84.67 | 0.500 | 33.96 / 41.64 | 0.203 | 215.35 / 892.29 |

## Expectations

- **X1** (M-srv raw ≤ TDB-f best raw on Set B): met (875.5 MB against 1,165.2 MB).
- **X2** (T-exact p95 within 2× M-exact p95 at every tier, filter and thread count): not met (24/27 cells).
- **X3** (some T-ann and some M-probe member reach recall@10 ≥ 0.95 at T2/F0): not met (T-ann: no, M-probe: yes).
