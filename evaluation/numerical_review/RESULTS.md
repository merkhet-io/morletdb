# Numerical review results

Development runs on macOS arm64 with Rust 1.99.0 and PostgreSQL 17.11, pgrx 0.19.3.
All workloads were synthetic. See the [protocol and supplemental controls](README.md).
Timings describe one machine. No held-out recordings were used.

## History scoring (#763–#765)

Five warm calls per version, median elapsed time. The SQL test queried the same context
on two local release builds over Unix sockets, beta.12 first. Every returned summary
field agreed. The Rust test timed just the two scoring calls, including the discarded
second rank and repeated deviations in the old path. It used a separate deterministic
history, four active columns for the primary score and eight for calibration.

| Rows | SQL beta.12 (ms) | SQL 0.3.23 (ms) | Rust before (ms) | Rust after (ms) |
| ---: | ---: | ---: | ---: | ---: |
| 200 | 107.534 | 105.759 | 3.838 | 0.016 |
| 1,000 | 231.786 | 139.148 | 107.310 | 0.086 |
| 2,000 | 687.170 | 258.262 | 489.270 | 0.182 |

The table records the development run before integration with #769. Repeating the
commands below measures the current scorer against the same frozen reference.

The SQL path includes history loading and spread estimation. At 2,000 rows the median
improved by a factor of 2.66. At 200 rows the difference is small. A preliminary SQL
run used different transports (Unix socket and TCP) and gave 107.353 → 103.382,
231.069 → 134.982 and 685.992 → 259.227 ms respectively. The table uses the rerun
with matching transports. These results give no estimate of false-alarm rates.

[Middle.lean](../../formal/lean/Morlet/Middle.lean) checks the deletion rule for ordered
ranks including ties. Rust tests compare each omitted score and the final rank against
sorting each reduced history. The 2,000-row cap is unchanged.

## Boundary handling and decimation (#766, #767)

The baseline is the v1 50-sample boxcar, zero outside the window, evaluated at offsets
0, 10, 20, … . The trial adds a unit-gain 161-tap Hann-windowed sinc at 0.04 cycles/sample
(163.84 Hz here) convolved with the boxcar. Centering compensates its 80-sample delay.
Only the retained output phase is evaluated. The valid-tap variants divide by the sum of
the remaining filter weights at each output. No variant changes the v1 writer or index.

At 4096 Hz, the output Nyquist frequency is 204.8 Hz. With a 4096-sample 800 Hz tone,
interior variation before normalization was about 3.3 × 10⁻¹⁴ relative to the mean.
The edge fraction below is the share of squared normalized energy in the first and last
three positions. A zero norm has no fraction. Lags use 40-sample shifts of Gaussian
bursts centered at 8, 2048 and 4047 before shifting. A correct lag is four steps.
Times are medians over seven batches of 64 builds, including analytic magnitude and
normalization, with precomputed taps and no storage encoding.

| Filter | Edges | Edge fraction | Left / center / right lag | µs per build |
| --- | --- | ---: | --- | ---: |
| Boxcar | Zero | 99.02% | 2 / 4 / 1 | 91.0 |
| Boxcar | Valid | 4.74% | 1 / 4 / 1 | 93.9 |
| Boxcar + FIR | Zero | 98.99% | 2 / 4 / 1 | 125.3 |
| Boxcar + FIR | Valid | 4.74% | 1 / 4 / 1 | 161.8 |

A smaller fraction for the valid-tap variants leaves mainly amplified numerical noise
on the flat tone. The real edge of a truncated pulse still biases the lag.

### Modulation sweep

Each cell gives the mean interior projection magnitude **before / after** final z-scoring,
averaged over phases 0, π/4, π/2 and π. The input modulation index is 0.5. We exclude
11 positions per edge and project onto the folded output frequency after removing the
interior mean. Before z-scoring the two edge policies have identical interiors.
These are finite-window diagnostics in normalized signal units.

| Hz | Boxcar, zero | Boxcar, valid | FIR, zero | FIR, valid |
| ---: | ---: | ---: | ---: | ---: |
| 32 | 0.5123 / 1.410 | 0.5123 / 1.415 | 0.5121 / 1.410 | 0.5121 / 1.415 |
| 160 | 0.01598 / 0.327 | 0.01598 / 1.185 | 0.00918 / 0.190 | 0.00918 / 1.034 |
| 200 | 0.08585 / 1.116 | 0.08585 / 1.414 | 0.00168 / 0.035 | 0.00168 / 0.552 |
| 208 | 0.08327 / 1.103 | 0.08327 / 1.415 | 0.000172 / 0.00358 | 0.000172 / 0.0711 |
| 240 | 0.01597 / 0.322 | 0.01597 / 1.270 | 0.0000297 / 0.000619 | 0.0000297 / 0.0146 |
| 384 | 0.03810 / 0.693 | 0.03810 / 1.409 | 5.47e−7 / 1.14e−5 | 5.47e−7 / 0.000356 |

The FIR retained 32 Hz and suppressed the 384 Hz alias at 25.6 Hz, but already reduced
160 Hz and strongly attenuated 200 Hz within the nominal output band. A useful passband
depends on the task. This trial specifies no guaranteed stopband attenuation.

### Offset controls

For each size and variant, an interior coefficient of variation below 1e−10 flagged all
ten shifts of an on-bin constant-amplitude carrier, none of the half-bin carriers, short
bursts or 25.6 and 384 Hz modulations. That threshold alone misses off-bin flat carriers.
The table reports mean exact distance from a 384 Hz modulation to its 25.6 Hz alias and
the number of times it ranked closer than a 32 Hz control out of ten shifts. Each gallery
vector went through float16 and a second normalization. Lower distance means more similar.

| Samples | Boxcar, zero | Boxcar, valid | FIR, zero | FIR, valid |
| ---: | ---: | ---: | ---: | ---: |
| 512 | 0.834 / 5 | 0.409 / 8 | 0.833 / 2 | 0.894 / 9 |
| 2048 | 0.561 / 10 | 0.041 / 10 | 0.879 / 7 | 0.869 / 10 |
| 4096 | 0.472 / 10 | 0.022 / 10 | 0.882 / 10 | 0.894 / 10 |
| 32768 | 0.142 / 10 | 0.008 / 10 | 0.969 / 10 | 0.968 / 9 |

**Decision** — Keep v1. Neither the edge diagnostic nor the FIR justifies a new stored
representation here. A confirmation study still needs independent labeled events,
false-match rates, lag error by offset and a separate ANN recall measurement.

## Rice refinement (#768)

For each family we encoded 32 chunks of 4,096 samples with Grizzbit 1. The test changes only
final partition parameters, retains the existing choice on ties, compares actual sealed
bytes including padding and checks decoded bits. Median batch times use seven alternating trials.

| Family | Current bytes | Refined bytes | Current ms | Refined ms |
| --- | ---: | ---: | ---: | ---: |
| Quantized sinusoids | 68,063 | 67,228 | 2.287 | 2.326 |
| Sparse spikes | 40,552 | 40,552 | 1.853 | 1.970 |
| Constant | 2,624 | 2,624 | 1.638 | 1.727 |
| Signed zeros | 17,184 | 17,184 | 2.927 | 2.930 |
| Floating noise | 1,032,544 | 1,032,544 | 5.032 | 5.063 |

[RiceLength.lean](../../formal/lean/Morlet/RiceLength.lean) proves that a minimizer of
the estimated Rice cost and its legal immediate neighbors include a minimum-length
non-escape encoding among Rice parameters 0–62 in the bitstream model. The Rust test checks escape separately and compares to
all legal choices on 4,096 seeded partitions and boundary cases. The theorem covers
neither byte padding nor the Rust writer. Only the grid saved bytes (1.23%). Every
refined median was slower. Keep the existing writer and fixtures. Independent-reader
validation would be needed before adopting a changed writer.

## Reproduce from the repository root

Use two disposable databases with the respective release extensions already installed.
Set `OLD_DSN` and `NEW_DSN` to their connections, with the same transport. The Python
script uses psycopg 3 and rolls back its trial tables. The Rust comparison reads [the frozen reference](original.rs)
from this directory. It contains the scoring functions from `crates/morlet-core/src/compare.rs`
at `dcf2f57c020de2b3eb1d9912cf845788fea70dee`, with unit tests omitted.
It also works in a source archive without Git history.

```sh
set -e
python3 evaluation/numerical_review/history.py "$OLD_DSN" "$NEW_DSN"
cargo test --offline --locked --release -p grizzbit --lib rice_trial -- --include-ignored --nocapture
cargo test --offline --locked --release -p morlet-core --lib envelope::trial -- --include-ignored --nocapture --test-threads=1
d=$(mktemp -d)
rustc --edition 2021 -O -A dead_code evaluation/numerical_review/ranking.rs -o "$d/bench"
"$d/bench"
```
