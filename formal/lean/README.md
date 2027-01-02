# Lean foundations for MorletDB

This is a first, checked mathematical model, not an end-to-end verification of the Rust database.
The source correspondence below was reviewed against `7f5c2b7` (SQL 0.3.22). No runtime code, bytes,
representation version or database schema changes here.

## Run

With [elan](https://github.com/leanprover/elan) installed:

```sh
cd formal/lean
lake build --wfail
lake env lean -DwarningAsError=true Audit.lean
```

Lean is pinned to **4.32.0**. There are no Mathlib or other package dependencies: only Lean/Std.
The [CI workflow](../../.github/workflows/lean.yml) builds the project and runs the audit.
`Morlet.lean` imports every proof module, including the concrete examples.

## What is proved

The audit requires 156 named theorems. Names below are qualified by `Morlet.Codec`,
`Morlet.Envelope`, `Morlet.Readback`, `Morlet.Fft`, `Morlet.Binary64`, `Morlet.FftDft`, `Morlet.FftError`, `Morlet.FftRounding`,
`Morlet.WelchError`, `Morlet.Bitstream`, `Morlet.BitWriter`, `Morlet.Middle`, `Morlet.RiceLength`, `Morlet.Chunk`, `Morlet.Lpc`,
`Morlet.ChunkV6`, or `Morlet.ChunkV5`.

| Rust / contract | Lean model and principal results | Scope |
|---|---|---|
| `crates/morlet-core/src/compare.rs` (#763) | `Middle.even`, `Middle.odd` | On sorted ranks under a total order, deleting any item gives the same middle operand(s) as the three-rank rule, including ties. Selection, floating-point arithmetic and the SQL population are outside the model. |
| `crates/grizzbit/src/lib.rs` (#768 experiment) | `RiceLength.partition_length`, `RiceLength.three_candidates` | For any minimizer of the estimated Rice cost over 0..62 and any non-escape Rice parameter in that range, there is a non-escape choice within one step of the minimizer whose encoding is at least as short. Uses `Bitstream.encPart` lengths. The estimator implementation, escape comparison and byte padding are separate. |
| `crates/grizzbit/src/lib.rs`: `ordered_bits`, `float_from_ordered` | `orderedBits_left_inverse`, `orderedBits_right_inverse`, `signed_zeros_distinct` | All 2^64 bit patterns, including signed zeros and NaN payloads. IEEE numeric-order monotonicity is not yet proved in Lean. |
| `zigzag`, `unzigzag` | `zigzag_left_inverse`, `zigzag_right_inverse` | Both inverse directions, all 64-bit words. Arithmetic right shift and modular negation are explicit. |
| `residuals`, `decode_ints` | `residual_inverse`, `residual_stream_roundtrip` | Arbitrary stream length and history, for any deterministic predictor shared by encoder and decoder. Newest-first history; all operations wrap modulo 2^64. No assumption that intermediate arithmetic does not overflow. Header parsing, bitstream reads and `CodecError` cases in `decode_ints` are not modeled. |
| `best_grid` correction and decode correction | `correction_restores_bits` | Any sample and reconstructed grid word, provided encoder and decoder use the same grid word. No assumption about grid rounding quality. |
| Off-grid ordered words plus residuals | `float_word_stream_roundtrip` | Composition of the bit map and residual stream inverse. **Not** the serialized chunk round trip: Rice/varint packing, headers and checksums are outside this model. |
| `crates/grizzbit/src/lib.rs`: raw little-endian payload and float/grid reconstruction | `raw_payload_roundtrip`, `chunk_roundtrip` | Raw payload bytes are packed and read in the model. Float and grid streams reconstruct every original word from residuals. The grid word and predictors agree on both sides by construction. |
| `crates/grizzbit/src/lib.rs`: `BitWriter` (`put`, `put_rice`, `finish`), `BitReader` (`get`, `get_unary`, `get_rice`, `rest_is_padding`), `write_partitions` / `decode_stream` partitions, `put_varint` / `get_varint` (#751, step 1) | `Bitstream`: `get_put`, `getUnary_unary`, `getRice_rice`, `decPart_encPart`, `width_ok`, `decParts_encParts`, `padding_ok`, `getVarint_putVarint`, `get_none`, `getUnary_zeros`, `getRice_truncated`, `decPart_truncated`, `getVarint_truncated`; `BitWriter`: `shl_or_eq`, `word_lt`, `pushBits_abs`, `put_bits`, `rice_noWrap`, `putRice_bits`, `finish_bits`, `ops_bytes`, `decStream_truncated`, `stream_roundtrip` | On MSB-first bit lists: each reader inverts its writer and leaves the rest of the input untouched; a Rice code reads back for every `u64` and every `k < 64` (the domain where Rust's `u64` shifts agree with the model's), and the reader's quotient limit never rejects what the writer wrote; a partition (6-bit parameter, or the escape 63 with a 7-bit width of at most 64) and any list of partitions decode to the values written, for the escape width the encoder chooses (`width_ok`). Rust's accumulator writer (fewer than 32 pending bits in a `u64`, big-endian 32-bit words, zero padding in `finish`) produces exactly those bit sequences as bytes, on both `put_rice` paths; the one exception is `v = u64::MAX` with `k = 0`, where Rust's `u64` fast-path test `q + 1 + k <= 32` wraps, an input the parameter search never chooses (`rice_noWrap`; `stream_roundtrip` excludes it by hypothesis); `shl_or_eq` and `word_lt` show its `u64` shift-or never overflows and `as u32` never truncates. `stream_roundtrip`: a stream of `n` values written by that writer (a predictor order ≤ 4 and partition order ≤ 8 with `n >> porder > 0`, which Rust's non-LPC decoder accepts; exactly the partitions `partition_bounds` prescribes, each meeting `PartOk`; `finish`) decodes from its bytes to the header and the concatenated values, with only padding left. Varints round-trip for every `u64`, including Rust's `u64` shift. Truncated input is `none` (Rust's `CodecError`) for a field with too few bits, a unary or Rice code without its one bit or remainder, a partition without its parameter, a varint without its last byte, and a stream cut inside its header; this is not a claim about every prefix of every stream. Models are transcribed by hand; `Morlet/BitstreamModelCheck.lean` compares them with the shipped code on `testdata/bitstream-model/v1.txt` (23 writer call sequences, 8 `encode_ints` streams covering Rice partitions, escaped width-64 partitions and several partitions, 17 varints), a test, not a proof. Not covered yet: LPC streams (order field 5), prediction from the decoded residuals, LPC parameters, chunk headers, lengths, checksums and version dispatch (#751 steps 2–5). |
| `crates/grizzbit/src/lib.rs`: `verified`, `decode_verified` (versions 2 and 3), `decode_stream` with `predict`, `seal` and the layout of `encode_body` (#751, step 2) | `Chunk`: `partCounts_sum`, `ints_roundtrip`, `decRaw_le64`, `corrections_restore`, `decBody_encBody`, `verified_seal`, `chunk_roundtrip`, `checksum_mismatch`, `decode_valid`, `decBody_bad_kind` | **The Grizzbit 1 chunk round trip on bytes, in the model.** `chunk_roundtrip`: for 1 to 32,768 samples that `validate` accepts and every encoder choice meeting `Enc.Ok` (raw; float bits; a version-2 or version-3 grid with mode 0 (multiply) or 1 (divide), a positive finite scale, a finite offset in version 3, and any indices, with or without corrections; each integer stream with any predictor order ≤ 4, partition order ≤ 8 with `n >> porder > 0`, and per partition any Rice parameter or escape width the writer can write), decoding the sealed bytes returns the samples bit for bit. `partCounts_sum`: the partitions of `partition_bounds` cover exactly `n` values, so such streams exist for every `n`. `ints_roundtrip` composes the bit layer with the fixed predictors of order 0–4 (`min(order, i)` at sample `i`, wrapping). Two parameters are left open and the theorem holds for every value of them: the checksum function (written as 4 little-endian bytes), and the grid value function `gv` (float64 `k·scale`, `k/scale`, `offset + ...`, the same on both sides, as Rust's encoder and decoder both call `Grid::value`). Without corrections the grid must reproduce every sample (`Enc.Ok`); with them nothing is assumed of the grid. `validate` is modelled on bits (magnitude bits at most those of 1e9, which for non-negative doubles is the numeric order, with infinity and NaN above). The index stream must be shorter than 2^64 bytes. `checksum_mismatch`: if the last 4 bytes differ from the checksum of the others, the chunk is rejected, whatever the body; CRC-32C's strength at detecting errors is not claimed. `decode_valid`: whatever the bytes, every returned sample passes `validate`. `decBody_bad_kind`: kinds the format forbids for a version are rejected. Not modelled: the encoder's search (grid fit, predictor and parameter choice), float64 arithmetic, the decoder's two-pass prediction loop (modelled as the per-sample definition), versions 5 and 6 (next rows) and the version dispatch (#751 step 5; this model returns `none` for them). `Morlet/ChunkModelCheck.lean` decodes the 16 version-2/3 golden chunks of `testdata/rawcodec` under the model, with CRC-32C and `Grid::value` in Lean's IEEE `Float`, to their recorded samples, a test, not a proof. |
| `crates/grizzbit/src/f32k.rs`: `decode_body`, `ord32`, `from_ord32`, `check_runs` and the layouts of `encode_signmag` / `encode_grid` (version 6); `g21.rs`: `Lpc::write`, `Lpc::read`, `sign_extend`, `Lpc::predict_at` (#751, step 3) | `Lpc`: `lpc_roundtrip`, `ints_roundtrip_lpc`; `ChunkV6`: `f32_bits`, `fromOrd32_ord32`, `corr6_corrections`, `expand_runsFrom`, `checkRuns_ofNat`, `decBody6_encBody6`, `chunk6_roundtrip`, `checksum_mismatch6`, `decode6_valid`, `decBody6_bad_kind`, `decSignMag_bad_sign`, `checkRuns_sum`, `corr6_out_of_range` | **The version-6 (float32) chunk round trip on bytes, in the model.** `chunk6_roundtrip`: for 1 to 32,768 float32 samples whose widened values `validate` accepts and every encoder choice meeting `Enc6.Ok` (a float32 grid with a finite offset, a positive finite scale and any indices, with or without corrections; or sign and magnitude with the sign runs `encode_signmag` counts), decoding the sealed bytes returns the widened samples bit for bit. Every stream may use a fixed predictor or the LPC predictor, except the run stream (fixed only, as in Rust). `lpc_roundtrip`: an LPC stream decodes to the values written for every order 1–32, precision 1–15, shift 0–31 and coefficient list that fits its precision (`CoefOk`, which the quantisation guarantees), composing the bit layer with `predict_at` (the order-2 warm-up below the order, then the wrapping dot product shifted right arithmetically); `ints_roundtrip_lpc`: fixed-predictor streams read the same where LPC is allowed. `f32_bits` (one `bv_decide` proof over all 2^32 patterns): `from_ord32` inverts `ord32`, a correction `ord32(x) - ord32(g)` never overflows `i64`, and magnitude plus sign restore the pattern. Three parameters are left open and the theorem holds for every value of them: the checksum, the float32 grid value `(offset + k·scale) as f32` (the same on both sides) and the widening `as f64`. Rejections: checksum mismatch, any kind but 1 and 3, a sign byte above 1, a correction outside the float32 range or overflowing `i64`; accepted sign runs are each at least 1 and cover exactly the samples (`checkRuns_sum`). Not modelled: the grid fit, the choice between the kinds, the LPC search, Rust's unrolled LPC kernels (tested against `predict_at`) and float arithmetic. `Morlet/ChunkModelCheck.lean` also decodes the 10 version-6 golden chunks (including LPC streams) with Lean's `Float`/`Float32`, a test, not a proof. |
| `crates/grizzbit/src/g21.rs`: `decode_body`, `parse_flags`, `take`, `read_exceptions`, `positions_from_gaps`, `first_occurrence_slots`, and the layouts of `encode_plan`, `corrections`, `put_exceptions` (version 5, #751 step 4) | `ChunkV5`: `posFromGaps_gapsOf`, `readExc_enc`, `foldl_set`, `applyExc_restore`, `decFix_enc`, `decBody5_encBody5`, `verified_seal5`, `chunk5_roundtrip`, `checksum_mismatch5`, `decode5_valid`, `decBody5_bad_flags`, `decFix_trailing`, `decFix_no_exceptions`, `readExc_count`, `posFromGaps_bad` | **The version-5 (Grizzbit 2.1) chunk round trip on bytes, in the model.** `chunk5_roundtrip`: for 1 to 32,768 samples that `validate` accepts and every encoder choice meeting `Enc5.Ok`, decoding the sealed bytes returns the samples bit for bit. `Enc5.Ok` allows a grid with mode 0 or 1, a positive finite scale and, with the offset flag, a finite offset; any indices in a fixed-predictor or LPC stream; and each correction mode: none, per sample, a table per distinct index with exceptions, or exceptions only. Every side stream may be fixed or LPC. The table and the exception positions are inputs: any table and any strictly increasing positions below `n` that, with the corrections at those positions, reproduce every sample; Rust's majority table and its positions are one instance. `posFromGaps_gapsOf`: gaps read back to the positions; `readExc_enc`: an exception block decodes to its positions and corrections; `applyExc_restore`: the exceptions restore the samples whatever the values elsewhere, provided those already match. The checksum and the grid value function are parameters, as in versions 2 and 3. Rejections: checksum mismatch, flags with bits 3–7 set, trailing bytes without corrections, the exceptions-only mode without an exception, more exceptions than samples, and a negative gap or a position at or past `n`. Not modelled: the encoder's search (grid fit, LPC, majority table, choice of mode) and float arithmetic; `first_occurrence_slots` is modelled by its definition (rank of first occurrence), and Rust's two implementations of it are tested, not proved. `Morlet/ChunkModelCheck.lean` decodes the 8 version-5 golden chunks (every correction mode, with and without the offset, several with LPC streams) under the model, a test, not a proof. |
| `extensions/pg_morlet/src/lib.rs`: `for_interval_slices`, `morlet_decode_interval_raw` | `bit_exact_range_readback`, `bit_exact_raw_range_readback` | On consecutive chunks, encoding, decoding and concatenating their locally clipped slices equals slicing the original recording. The same holds for the little-endian byte result. |
| `crates/morlet-core/src/envelope.rs`: `fft` (loop order and twiddle table, #737) | `interchange`, `butterfly_comm`, `blocks_disjoint`, `stage_eq`, `fft_eq`; `table_index_lt`, `table_step_mul`, `table_angle_eq`, `table_entry_eq` | Each radix-2 stage with the block loop outside equals the previous order with the twiddle index outside, for **any** element type and **any** butterfly function, so the equality is bitwise for Rust's IEEE-754 arithmetic without any assumption about it; the whole transform follows for a shared bit reversal and final scaling. The table index is in range and its angle `sign·2π·(k·2^e)/(len·2^e)` equals the old `sign·2π·k/len` **given** `ScalesExactly` (exact scaling of a product and a quotient by powers of two in binary64, stated only on the bounded domain the FFT uses: `k < 2^16`, `e ≤ 16`, `m ≤ 2^17`); the next row proves that hypothesis in a binary64 model. The Rust test `twiddle_angles_match_for_every_size` checks that angle identity bit for bit for every size and stage used (n ≤ 2^17), and `fft_is_bitwise_identical_to_the_reference` compares whole transforms. The model indexes the array by natural numbers and enumerates block starts as `i·len`. The per-thread table cache is not modeled; the Rust test reuses cached tables in both directions. |
| IEEE-754 binary64 `*`, `/` and `as f64` in the twiddle angle `sign * 2.0 * PI * j as f64 / n as f64` (#739) | `Binary64`: `rne_spec`, `log2_mul_pow`, `round_nat`, `round_one_pow2`, `ofNat_pow2`, `mul_pow2`, `div_pow2`, `scalesExactly`, `angle_ne_out`, `twoPi_eq`, `twoPi_angle_ne_out`, `table_entry_eq_binary64` | A model of normal binary64 numbers and signed zeros: the exact product or quotient of the significands is rounded to 53 bits, to nearest with ties to even (`rne_spec`); product exponents add and quotient exponents subtract; integers convert the same way (exact below 2^53). Overflow, subnormal results, infinities, NaN and division by zero are one absorbing value `out`, which `angle_ne_out` shows never occurs on the FFT's domain. In this model `ScalesExactly` holds for every normal constant with exponent in -800..=800 (`scalesExactly`), Rust's `sign * 2.0 * PI` is ∓2π exactly (`twoPi_eq`, with `std::f64::consts::PI`), and `table_entry_eq_binary64` is `table_entry_eq` with **no floating-point hypothesis**. The model is a transcription of IEEE 754, not derived from it: `Binary64Check.lean` (generated by `scripts/binary64_cases.py`) compares it bit for bit with IEEE results on 600+ products, quotients, exact ties, integer conversions above 2^53 and angle expressions (a finite test, not an exhaustive validation), and fails the build on any difference. `sin_cos` is not modelled; both tables pass it the same double. |
| What the FFT computes, over exact arithmetic (#741) | `FftDft`: `fold_local`, `stageNew_spec`, `rev_rev`, `stages_inv`, `fftNew_is_dft`, `fft_is_dft`, `sum_roots_zero`, `fft_inverse` | In any commutative ring (`Lean.Grind.CommRing`, Lean core) with `ω^(n/2) = −1`, `n = 2^m`: bit reversal followed by the butterflies `(a, b) ↦ (a + w·b, a − w·b)` with stage twiddles `ω^(k·2^(m−p−1))` computes the DFT `X[u] = Σ_{t<n} x[t]·ω^(t·u)` for every `u < n`, in the shipped loop order (`fftNew_is_dft`, via the stage invariant `stages_inv`) and the previous one (`fft_is_dft`, by `fft_eq`). The transform with `ω'` (`ω·ω' = 1`) followed by scaling with `c` (`c·n = 1`) returns the input (`fft_inverse`, using `sum_roots_zero`: roots of unity sum to zero, proved without division). For complex numbers, `ω = e^(∓2πi/n)` are Rust's two directions, and Rust's `(re, im)` butterfly is this butterfly written on pairs. **Exact arithmetic**: not a floating-point error bound. The permutation is the function `bitrev`; Rust's in-place swap loop that performs it is not modelled. |
| Rounding error of the shipped forward FFT (#749) | `FftError`: `stageG_spec`, `run_rel`, `bnd_add`, `round_pair`, `prod_err`, `local_step`, `run_error`, `fft_error`, `errB_le`, `fft_error_closed`, `exactBf_eq_bf`, `fft_error_dft` | In any ordered field (`Lean.Grind` classes; `Rat` is one), with complex numbers as pairs and moduli bounded without square roots (`Bnd z A`: `re² + im² ≤ A²`). **Rounding model, a hypothesis:** each `+`, `−`, `×` returns `x + x·d + e` with `|d| ≤ u`, `|e| ≤ η` (IEEE binary64 round-to-nearest: `u = 2^-53`, `η = 2^-1075`); the rational rounding model below satisfies this hypothesis. **Twiddle premise:** each table entry is within `τ` of the exact twiddle (`sin_cos` is not modelled). The butterfly is `Fft.rustButterfly` with every operation rounded separately (Rust does not contract to FMA). For `n = 2^m` and inputs of modulus at most `M`, every output bin is within `errB m` of the exact transform (`fft_error`), and `errB m ≤ n·log₂n·(L·M + H)` for constants satisfying two numeric conditions (`fft_error_closed`). Pairs with the complex product form a commutative ring (`cxRing`) in which the exact butterfly is `FftDft.bf`, so with twiddles `ω^j`, `|ω| = 1`, `ω^(n/2) = −1`, the bound is against the DFT itself (`fft_error_dft`). `scripts/fft_error_constants.py` checks the conditions exactly for binary64 with `τ = 2^-50` and `m ≤ 17`: `L ≈ 6.21·2^-53`, `H ≈ 2.83·2^-1075`. The Rust test `fft_error_is_within_the_proved_bound` checks the twiddle premise for every table entry up to `n = 2^17` (largest measured 3.9e-16) and the bound against a double-double reference (at `n = 2^17` and inputs of modulus below 1: measured 7.2e-13, bound 1.5e-9). The test evaluates the bound `n·m·(L + H)` in f64 and allows a relative margin of 1e-12 for the rounding of that evaluation; the largest measured error over all sizes is 2.3% of the bound (at small sizes; about 1/2,000 at `2^17`), so the margin decides nothing. The bound is a worst case over all inputs and much larger than typical errors. Overflow, infinities and NaN remain outside this model. |
| Scalar rounding for the FFT (#749) | `FftRounding`: `spacing_bound`, `round_model`, `rounding_examples` | On exact rational inputs, `roundScalar` uses `Binary64.rne` once at the spacing of a 53-bit significand, with a minimum step of `2^-1074`. It satisfies `FftError.RoundModel` with `u = 2^-53` and `η = 2^-1075`. This includes gradual underflow and ties into the smallest normal. The upper exponent is unbounded, and the two signs of zero have the same rational value. This proves a property of the rounding map. It leaves the correspondence to machine operations and the exclusion of overflow open. |
| FFT error constants for binary64 (#749) | `FftError.binary64_error_constants` | Lean checks the two coefficient inequalities for every exponent from 0 to 17 by kernel reduction on exact rationals. It uses the conservative values from the Rust test, including `L = 0x18d413ccd00053 / 2^103` and `H = 2^-1073 = 4·η`. It also checks `r² ≥ 2` and `r·η ≤ 2^-1074` for the inverse. The correspondence to the Rust literals is checked by hand. |
| Rounding error of the normalized inverse FFT (#749) | `FftError`: `inverse_scale_error`, `ifft_error_dft` | With the inverse-sign root, the same hypotheses as above and one rounding per component for division by the exact length, let `E = m·(L·M + H)`. Each complex bin differs from the normalized DFT by at most `(1 + u)·E + u·M + r·η`, where `r ≥ 0` and `r² ≥ 2`. The stage error contributes `E`. Division rounds a value of magnitude at most `M + E`, contributing at most `u·(M + E) + r·η`. The exact reciprocal in the theorem specifies the quotient before rounding. The Rust loop divides directly. The bound starts from the supplied frequency bins and excludes any earlier forward error. The same double-double test checks both signs at each size from 2 through 2^17. A two-point impulse tests ties at half and one and a half subnormal units. |
| FFT round trip (#749) | `FftError.exact_stability`, `FftError.round_trip_error`, `FftRounding.round_trip_four` | Take `n = 2^m`, exact inverse scale `c·n = 1`, unit roots `ω, ω′` with `ω·ω′ = 1`, and `ω^(n/2) = −1` when `m > 0`. Assume `RoundModel fl u η`, input modulus at most `M`, and twiddle errors at most `τ` in both directions. The bounds `u, η, r, τ, M, L, H` are nonnegative, with `r² ≥ 2`, `(cA − 2)·m·L + cB ≤ 2·L` and `(cA − 2)·m·H + cC ≤ 2·H` (coefficients from `FftError`). Let `D = n·m·(L·M + H)` bound each forward error and `P = n·M + D` bound each computed bin. Applying the normalized inverse to the rounded forward bins returns each input sample within `(1 + u)·(m·(L·P + H) + D) + u·M + r·η`. This worst-case bound assumes no intermediate filtering. For four inputs of modulus at most one with rational components and exact twiddles ±i and 1, the concrete rounding map gives error at most `2^-46` without any further rounding or table hypotheses. The Rust test feeds the actual forward bins to the inverse and compares against the original complex samples. |
| Welch spectrum (#749) | `WelchError` — `sample_error`, `fft_mean_error`, `welch_mean_error`, `window_sums`, `psd_error`, `magnitude_error` | [Absolute error per bin](#welch-error-bounds) for fixed-scale arithmetic. Includes sequential summation, division and the final one-sided factors. Takes bounds on the fitted coefficients, window taps and twiddles as inputs. |
| `crates/morlet-core/src/envelope.rs`: `distance`, `max_lagged_sum` | `dot`, `bestThrough`, `distance`; symmetry, `lag_sum_le_best`, `bestThrough_upper`, `distance_antitone` | Exact **rational** envelope entries, overlap dot products, maximum over both lag signs, full-length denominator. Symmetry requires equal lengths; distance monotonicity requires a positive denominator. Rust also requires lag < length; these statements hold even for the model's zero-padded extension beyond that limit. |
| `crates/morlet-core/src/envelope_screen.rs`: `Screener::admit`, `prune`, `finish` | `rejected_has_better_witnesses`, `top_kept`, `threshold_tie_kept` | Given valid finite rational lower/upper bounds and m **distinct** upper-bound witnesses at or below the threshold, keeping lower ≤ threshold retains every tie-inclusive top-m item. The Rust heap's witness invariant and its computed floating-point bounds are not proved here. |

`Examples.lean` pins self-match, a one-step shift with the full-length denominator, a zero envelope
with distance 1, and an unnormalized counterexample to an unconditional [0,2] distance claim. The envelope
model starts **after** extraction/normalization; it does not prove the FFT/Hilbert or float16 pipeline.
Rationals avoid rounding and cover exact values represented by finite binary floats, but the model's
intermediate operations are exact, whereas Rust rounds. These theorems cannot be read as bitwise
symmetry/monotonicity guarantees for arbitrary floating-point executions.

## Welch error bounds

[WelchError.lean](Morlet/WelchError.lean) follows the arithmetic of
[spectrum.rs](../../crates/morlet-core/src/spectrum.rs) at `4dafdb4f` for one bin.
Use consistent units across segments. `Within a b E` means the absolute error between
a computed scalar and its reference is at most `E`. A final rounding changes a bound
`E` on a quantity of reference magnitude at most `B` to
`rounded u η B E = E + (B+E)·u + η`. All error and magnitude bounds are nonnegative.

1. **Preparation.** `sample_error` propagates errors in the fitted mean offset, slope
   and window coefficient through the two centering subtractions, the slope product
   and subtraction, and the final multiplication. It takes the sample, base and
   centered time as exact. `S` bounds the exact base difference, centered value,
   slope term and detrended sample, `T` bounds the absolute centered time and `W`
   bounds the absolute tap. The error in estimating the fit and generating each
   window coefficient must be supplied separately.
2. **FFT.** Take length `N = 2^m`, exact prepared samples bounded by `M` and sample
   error at most `E`. Use the FFT assumptions above, including `RoundModel`, unit
   reference twiddles, table error at most `τ`, `r² ≥ 2` and the two inequalities
   for `L,H`. Then `fft_mean_error` uses exact bin magnitude bound `B = N·M` and
   error `D = N·m·(L·(M+E)+H) + N·E`. The last term propagates preparation error
   through the exact butterflies. To identify that reference with the DFT, use
   powers of a unit root with `ω^(N/2) = −1` for `m > 0`. The mean theorem
   `welch_mean_error` also accepts tighter independent bin bounds.
3. **Power and averaging.** Changing the bin by at most `D` changes the squared
   modulus by at most `D·(2B+D)` before rounding. `powerError` adds rounding of
   both squares and their sum. For `n` segments, reference powers at most `P = B²`,
   power error `A` and `2·n·u ≤ 1`, set `Q = 2·(A + n·P·u + η)`. The sequential
   sum has error at most `n·Q`, and the mean has error at most `rounded u η P Q`.
   Every segment counts. A zero addend may be skipped. Use exact positive counts
   and a single rounding of the exact quotient. For the zero-input shortcut take
   `fl 0 = 0`.
4. **Scaling.** `window_sums` covers the gain and energy sums under the same count
   condition with the window length. `psd_error` includes the rounded rate times
   energy. `magnitude_error` uses nonnegative exact roots of the computed and
   reference powers followed by one rounding of the computed root. For power error
   `A`, root error before rounding is at most any `H ≥ 0` with `H² ≥ A` or
   `H·(root₁ + root₂) ≥ A`. The first choice works at zero. For positive
   denominators, numerator error `E`, denominator error `F`, reference quotient
   bounded by `Q` and exact reciprocal `c` of the computed denominator, division
   contributes at most `c·(E+Q·F)` before rounding. The last multiplication
   accounts for any factor error, including the approximation to √2 for interior
   RMS bins. DC and Nyquist have factor one. Other amplitude and PSD bins use two.

The [Rust check](../../crates/morlet-core/tests/welch_error.rs) uses impulse patterns
with closed-form powers at every supported segment length. It crosses all
three detrending modes and scalings with rectangular and periodic Hann windows.
Four signed impulses at the odd eighths of a segment cancel in the fitted mean
and slope. After Hann windowing their powers repeat as `2, 2, 0, 2` across bins.
Two silent segments in four halve each mean power. The test checks the four
taps against their analytic values and propagates an absolute tap error of
four machine epsilons through the FFT. It uses analytic bin magnitude bounds,
measured gain and energy errors and a small allowance for evaluating the
reference and bound in binary64.

The proof is conditional on the arithmetic model, finite in-range operations
and a fixed scale. It does not cover changing power scales, residual transforms,
saturation at the largest finite value, masks, or the Rust implementation itself.

## Read-back scope

A recording in [`Morlet/Readback.lean`](Morlet/Readback.lean) is the concatenation of the original
sample words in contiguous, ordered chunks. For every zero-based half-open interval `[start, stop)`,
`bit_exact_range_readback` proves that reading the encoded chunks returns exactly the same ordered
64-bit words as slicing the original recording. `bit_exact_raw_range_readback` proves the
corresponding byte equality. The three-chunk example checks an interval that crosses raw, float
and grid chunks and contains both IEEE-754 signed zeros.

The model follows the raw, float and grid branches of `decode_verified` in Grizzbit versions 2 and
3. It represents predictor and grid metadata by the corresponding functions and absent corrections
by zero corrections. For float and grid chunks, the model starts with unpacked residual streams.
Headers, checksums, Rice/varint packing, version 5/6 formats and Rust floating-point reconstruction
are outside this proof. The interval proof assumes the chunks represent a contiguous recording in
order. SQL selection, access checks, detection of gaps, machine-integer bounds and crash recovery
are outside this model.

## Trust and audit

The proofs use Lean's kernel, its standard logical axioms (`propext`, `Quot.sound`, and potentially
`Classical.choice`), and six uses of `bv_decide`. **The bitvector proofs also trust Lean's compiler and
runtime:** in this pinned version the LRAT certificate checker is evaluated natively and contributes
per-theorem `_native.bv_decide` axioms. The external SAT solver supplies a checked certificate; its answer
alone is not accepted. This is not a claim of kernel-only reduction or an axiom-free development.
See Lean's [proof validation documentation](https://lean-lang.org/doc/reference/latest/ValidatingProofs/).

`Audit.lean` walks the compiled theorem declarations under `Morlet`, follows their transitive axiom
dependencies, prints them, and fails on `sorryAx` or an axiom outside the logical allowlist and the six
exact generated native-check axiom names. It requires all 156 named theorems and all six native-check
axioms to exist; generated auxiliary theorems are also audited. Review changes to this allowlist like changes to a proof assumption.

## Remaining proof obligations, in order

1. The bit layer (#751 step 1) and the Grizzbit 1 chunk, versions 2 and 3 (#751 step 2), are done: headers,
   lengths, the fixed predictors, grid corrections and the checksum, composed into a serialized chunk round trip in
   the model. Versions 6 (float32 codings, #751 step 3) and 5 (Grizzbit 2.1, #751 step 4) are done too, including
   LPC streams, tables and exceptions. Still to do: the version dispatch (#751 step 5).
2. Establish Rust-to-model correspondence. The current definitions are manually transcribed; no Rust
   refinement to these models is yet proved. For the FFT, `Morlet/FftModelCheck.lean` compares the model with
   the shipped `fft` bit for bit on a Rust-generated fixture, `Morlet/BitstreamModelCheck.lean` does the same
   for the bit layer, and `Morlet/ChunkModelCheck.lean` decodes the golden version-2/3/5/6 chunks (tests, not proofs; see [RUST-CORRESPONDENCE.md](RUST-CORRESPONDENCE.md), #740). The separate [Anneal project](../anneal/README.md)
   captures Rust for safety proofs. Existing Kani proofs complement these Lean models; no tool
   currently proves the complete codec.
3. Formalize the version dispatch. The fixed predictors are in `Morlet.Chunk` and the LPC predictor, its history and
   its coefficient decoding in `Morlet.Lpc`; what remains there is Rust refinement (item 2). Grid reconstruction is
   a shared parameter of encoder and decoder; that Rust's float64 `Grid::value` is deterministic across platforms is
   not proved.
4. Extend envelope algebra to real normalized signals, prove correlation bounds, and formalize
   extraction, z-scoring (including zero variance), float16 conversion and lag explanation tie-breaking.
5. Prove the screen's IEEE-754 error bound, including `SLACK`, `KAPPA`, overflow/underflow and infinite
   fallback bounds. Then prove heap/merge witness invariants and instantiate `top_kept` for Rust's screen.
   Approximate HNSW candidate selection cannot acquire exhaustive-search guarantees from this theorem.
6. `Morlet.Fft.ScalesExactly` is proved in the binary64 model of `Morlet/Binary64.lean` (#739). That model
   is checked against IEEE results by tests, not derived from a formal IEEE 754 specification. Over exact
   arithmetic the FFT computes the DFT and its inverse (#741). Its rounding error is bounded (#749) under the
   standard rounding hypothesis. `FftRounding.round_model` discharges it for a rational model of rounding
   the exact result. Connecting each shipped operation to that map, ruling out overflow and relating the
   rational computation to exact complex roots in a larger field remain open. The round-trip bound covers
   the unmodified forward bins. Welch has conditional bounds for fixed-scale bins. Estimation of the
   mean and slope, trigonometric window generation, scale changes, residual transforms, spectral masks
   and derived indicators remain open. Rust's in-place bit-reversal swap loop is not
   modelled. The Lean models are not mechanically tied to the Rust code (#740); the FFT model is compared with it on test inputs.

The existing [verification inventory](../../docs/verification.md) and
[search contract](../../docs/search-contract.md) remain the authoritative statements about shipped behavior.
