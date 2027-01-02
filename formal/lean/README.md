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

The audit requires 103 named theorems. Names below are qualified by `Morlet.Codec`,
`Morlet.Envelope`, `Morlet.Readback`, `Morlet.Fft`, `Morlet.Binary64`, `Morlet.FftDft`, `Morlet.FftError`,
`Morlet.Bitstream`, `Morlet.BitWriter`, `Morlet.Middle`, `Morlet.RiceLength`, or `Morlet.Chunk`.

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
| `crates/grizzbit/src/lib.rs`: `verified`, `decode_verified` (versions 2 and 3), `decode_stream` with `predict`, `seal` and the layout of `encode_body` (#751, step 2) | `Chunk`: `partCounts_sum`, `ints_roundtrip`, `decRaw_le64`, `corrections_restore`, `decBody_encBody`, `verified_seal`, `chunk_roundtrip`, `checksum_mismatch`, `decode_valid`, `decBody_bad_kind` | **The Grizzbit 1 chunk round trip on bytes, in the model.** `chunk_roundtrip`: for 1 to 32,768 samples that `validate` accepts and every encoder choice meeting `Enc.Ok` (raw; float bits; a version-2 or version-3 grid with mode 0 (multiply) or 1 (divide), a positive finite scale, a finite offset in version 3, and any indices, with or without corrections; each integer stream with any predictor order ≤ 4, partition order ≤ 8 with `n >> porder > 0`, and per partition any Rice parameter or escape width the writer can write), decoding the sealed bytes returns the samples bit for bit. `partCounts_sum`: the partitions of `partition_bounds` cover exactly `n` values, so such streams exist for every `n`. `ints_roundtrip` composes the bit layer with the fixed predictors of order 0–4 (`min(order, i)` at sample `i`, wrapping). Two parameters are left open and the theorem holds for every value of them: the checksum function (written as 4 little-endian bytes), and the grid value function `gv` (float64 `k·scale`, `k/scale`, `offset + ...`, the same on both sides, as Rust's encoder and decoder both call `Grid::value`). Without corrections the grid must reproduce every sample (`Enc.Ok`); with them nothing is assumed of the grid. `validate` is modelled on bits (magnitude bits at most those of 1e9, which for non-negative doubles is the numeric order, with infinity and NaN above). The index stream must be shorter than 2^64 bytes. `checksum_mismatch`: if the last 4 bytes differ from the checksum of the others, the chunk is rejected, whatever the body; CRC-32C's strength at detecting errors is not claimed. `decode_valid`: whatever the bytes, every returned sample passes `validate`. `decBody_bad_kind`: kinds the format forbids for a version are rejected. Not modelled: the encoder's search (grid fit, predictor and parameter choice), float64 arithmetic, the decoder's two-pass prediction loop (modelled as the per-sample definition), versions 5 and 6 and the version dispatch (#751 steps 3–5; the model returns `none` for them). `Morlet/ChunkModelCheck.lean` decodes the 16 version-2/3 golden chunks of `testdata/rawcodec` under the model, with CRC-32C and `Grid::value` in Lean's IEEE `Float`, to their recorded samples, a test, not a proof. |
| `extensions/pg_morlet/src/lib.rs`: `for_interval_slices`, `morlet_decode_interval_raw` | `bit_exact_range_readback`, `bit_exact_raw_range_readback` | On consecutive chunks, encoding, decoding and concatenating their locally clipped slices equals slicing the original recording. The same holds for the little-endian byte result. |
| `crates/morlet-core/src/envelope.rs`: `fft` (loop order and twiddle table, #737) | `interchange`, `butterfly_comm`, `blocks_disjoint`, `stage_eq`, `fft_eq`; `table_index_lt`, `table_step_mul`, `table_angle_eq`, `table_entry_eq` | Each radix-2 stage with the block loop outside equals the previous order with the twiddle index outside, for **any** element type and **any** butterfly function, so the equality is bitwise for Rust's IEEE-754 arithmetic without any assumption about it; the whole transform follows for a shared bit reversal and final scaling. The table index is in range and its angle `sign·2π·(k·2^e)/(len·2^e)` equals the old `sign·2π·k/len` **given** `ScalesExactly` (exact scaling of a product and a quotient by powers of two in binary64, stated only on the bounded domain the FFT uses: `k < 2^16`, `e ≤ 16`, `m ≤ 2^17`); the next row proves that hypothesis in a binary64 model. The Rust test `twiddle_angles_match_for_every_size` checks that angle identity bit for bit for every size and stage used (n ≤ 2^17), and `fft_is_bitwise_identical_to_the_reference` compares whole transforms. The model indexes the array by natural numbers and enumerates block starts as `i·len`. The per-thread table cache is not modeled; the Rust test reuses cached tables in both directions. |
| IEEE-754 binary64 `*`, `/` and `as f64` in the twiddle angle `sign * 2.0 * PI * j as f64 / n as f64` (#739) | `Binary64`: `rne_spec`, `log2_mul_pow`, `round_nat`, `round_one_pow2`, `ofNat_pow2`, `mul_pow2`, `div_pow2`, `scalesExactly`, `angle_ne_out`, `twoPi_eq`, `twoPi_angle_ne_out`, `table_entry_eq_binary64` | A model of normal binary64 numbers and signed zeros: the exact product or quotient of the significands is rounded to 53 bits, to nearest with ties to even (`rne_spec`); product exponents add and quotient exponents subtract; integers convert the same way (exact below 2^53). Overflow, subnormal results, infinities, NaN and division by zero are one absorbing value `out`, which `angle_ne_out` shows never occurs on the FFT's domain. In this model `ScalesExactly` holds for every normal constant with exponent in -800..=800 (`scalesExactly`), Rust's `sign * 2.0 * PI` is ∓2π exactly (`twoPi_eq`, with `std::f64::consts::PI`), and `table_entry_eq_binary64` is `table_entry_eq` with **no floating-point hypothesis**. The model is a transcription of IEEE 754, not derived from it: `Binary64Check.lean` (generated by `scripts/binary64_cases.py`) compares it bit for bit with IEEE results on 600+ products, quotients, exact ties, integer conversions above 2^53 and angle expressions (a finite test, not an exhaustive validation), and fails the build on any difference. `sin_cos` is not modelled; both tables pass it the same double. |
| What the FFT computes, over exact arithmetic (#741) | `FftDft`: `fold_local`, `stageNew_spec`, `rev_rev`, `stages_inv`, `fftNew_is_dft`, `fft_is_dft`, `sum_roots_zero`, `fft_inverse` | In any commutative ring (`Lean.Grind.CommRing`, Lean core) with `ω^(n/2) = −1`, `n = 2^m`: bit reversal followed by the butterflies `(a, b) ↦ (a + w·b, a − w·b)` with stage twiddles `ω^(k·2^(m−p−1))` computes the DFT `X[u] = Σ_{t<n} x[t]·ω^(t·u)` for every `u < n`, in the shipped loop order (`fftNew_is_dft`, via the stage invariant `stages_inv`) and the previous one (`fft_is_dft`, by `fft_eq`). The transform with `ω'` (`ω·ω' = 1`) followed by scaling with `c` (`c·n = 1`) returns the input (`fft_inverse`, using `sum_roots_zero`: roots of unity sum to zero, proved without division). For complex numbers, `ω = e^(∓2πi/n)` are Rust's two directions, and Rust's `(re, im)` butterfly is this butterfly written on pairs. **Exact arithmetic**: not a floating-point error bound. The permutation is the function `bitrev`; Rust's in-place swap loop that performs it is not modelled. |
| Rounding error of the shipped forward FFT (#749) | `FftError`: `stageG_spec`, `run_rel`, `bnd_add`, `round_pair`, `prod_err`, `local_step`, `run_error`, `fft_error`, `errB_le`, `fft_error_closed`, `exactBf_eq_bf`, `fft_error_dft` | In any ordered field (`Lean.Grind` classes; `Rat` is one), with complex numbers as pairs and moduli bounded without square roots (`Bnd z A`: `re² + im² ≤ A²`). **Rounding model, a hypothesis:** each `+`, `−`, `×` returns `x + x·d + e` with `|d| ≤ u`, `|e| ≤ η` (IEEE binary64 round-to-nearest: `u = 2^-53`, `η = 2^-1075`); it is not derived from `Binary64.lean`, which has no addition. **Twiddle premise:** each table entry is within `τ` of the exact twiddle (`sin_cos` is not modelled). The butterfly is `Fft.rustButterfly` with every operation rounded separately (Rust does not contract to FMA). For `n = 2^m` and inputs of modulus at most `M`, every output bin is within `errB m` of the exact transform (`fft_error`), and `errB m ≤ n·log₂n·(L·M + H)` for constants satisfying two numeric conditions (`fft_error_closed`). Pairs with the complex product form a commutative ring (`cxRing`) in which the exact butterfly is `FftDft.bf`, so with twiddles `ω^j`, `|ω| = 1`, `ω^(n/2) = −1`, the bound is against the DFT itself (`fft_error_dft`). `scripts/fft_error_constants.py` checks the conditions exactly for binary64 with `τ = 2^-50` and `m ≤ 17`: `L ≈ 6.21·2^-53`, `H ≈ 2.83·2^-1075`. The Rust test `fft_error_is_within_the_proved_bound` checks the twiddle premise for every table entry up to `n = 2^17` (largest measured 3.9e-16) and the bound against a double-double reference (at `n = 2^17` and inputs of modulus below 1: measured 7.2e-13, bound 1.5e-9). The test evaluates the bound `n·m·(L + H)` in f64 and allows a relative margin of 1e-12 for the rounding of that evaluation; the largest measured error over all sizes is 2.3% of the bound (at small sizes; about 1/2,000 at `2^17`), so the margin decides nothing. The bound is a worst case over all inputs and much larger than typical errors. The inverse's `1/n` scaling, overflow, infinities and NaN are not covered. |
| `crates/morlet-core/src/envelope.rs`: `distance`, `max_lagged_sum` | `dot`, `bestThrough`, `distance`; symmetry, `lag_sum_le_best`, `bestThrough_upper`, `distance_antitone` | Exact **rational** envelope entries, overlap dot products, maximum over both lag signs, full-length denominator. Symmetry requires equal lengths; distance monotonicity requires a positive denominator. Rust also requires lag < length; these statements hold even for the model's zero-padded extension beyond that limit. |
| `crates/morlet-core/src/envelope_screen.rs`: `Screener::admit`, `prune`, `finish` | `rejected_has_better_witnesses`, `top_kept`, `threshold_tie_kept` | Given valid finite rational lower/upper bounds and m **distinct** upper-bound witnesses at or below the threshold, keeping lower ≤ threshold retains every tie-inclusive top-m item. The Rust heap's witness invariant and its computed floating-point bounds are not proved here. |

`Examples.lean` pins self-match, a one-step shift with the full-length denominator, a zero envelope
with distance 1, and an unnormalized counterexample to an unconditional [0,2] distance claim. The envelope
model starts **after** extraction/normalization; it does not prove the FFT/Hilbert or float16 pipeline.
Rationals avoid rounding and cover exact values represented by finite binary floats, but the model's
intermediate operations are exact, whereas Rust rounds. These theorems cannot be read as bitwise
symmetry/monotonicity guarantees for arbitrary floating-point executions.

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
`Classical.choice`), and five uses of `bv_decide`. **The bitvector proofs also trust Lean's compiler and
runtime:** in this pinned version the LRAT certificate checker is evaluated natively and contributes
per-theorem `_native.bv_decide` axioms. The external SAT solver supplies a checked certificate; its answer
alone is not accepted. This is not a claim of kernel-only reduction or an axiom-free development.
See Lean's [proof validation documentation](https://lean-lang.org/doc/reference/latest/ValidatingProofs/).

`Audit.lean` walks the compiled theorem declarations under `Morlet`, follows their transitive axiom
dependencies, prints them, and fails on `sorryAx` or an axiom outside the logical allowlist and the five
exact generated native-check axiom names. It requires all 103 named theorems and all five native-check
axioms to exist; generated auxiliary theorems are also audited. Review changes to this allowlist like changes to a proof assumption.

## Remaining proof obligations, in order

1. The bit layer (#751 step 1) and the Grizzbit 1 chunk, versions 2 and 3 (#751 step 2), are done: headers,
   lengths, the fixed predictors, grid corrections and the checksum, composed into a serialized chunk round trip in
   the model. Still to do: version 6 (float32 codings), version 5 (LPC) and the version dispatch (#751 steps 3–5).
2. Establish Rust-to-model correspondence. The current definitions are manually transcribed; no Rust
   refinement to these models is yet proved. For the FFT, `Morlet/FftModelCheck.lean` compares the model with
   the shipped `fft` bit for bit on a Rust-generated fixture, `Morlet/BitstreamModelCheck.lean` does the same
   for the bit layer, and `Morlet/ChunkModelCheck.lean` decodes the golden version-2/3 chunks (tests, not proofs; see [RUST-CORRESPONDENCE.md](RUST-CORRESPONDENCE.md), #740). The separate [Anneal project](../anneal/README.md)
   captures Rust for safety proofs. Existing Kani proofs complement these Lean models; no tool
   currently proves the complete codec.
3. Formalize LPC predictor history and coefficient decoding and the version dispatch (the fixed predictors are in
   `Morlet.Chunk`). Grid reconstruction is a shared parameter of encoder and decoder; that Rust's float64
   `Grid::value` is deterministic across platforms is not proved.
4. Extend envelope algebra to real normalized signals, prove correlation bounds, and formalize
   extraction, z-scoring (including zero variance), float16 conversion and lag explanation tie-breaking.
5. Prove the screen's IEEE-754 error bound, including `SLACK`, `KAPPA`, overflow/underflow and infinite
   fallback bounds. Then prove heap/merge witness invariants and instantiate `top_kept` for Rust's screen.
   Approximate HNSW candidate selection cannot acquire exhaustive-search guarantees from this theorem.
6. `Morlet.Fft.ScalesExactly` is proved in the binary64 model of `Morlet/Binary64.lean` (#739). That model
   is checked against IEEE results by tests, not derived from a formal IEEE 754 specification. Over exact
   arithmetic the FFT computes the DFT and its inverse (#741). Its rounding error is bounded (#749) under the
   standard rounding model as a hypothesis; deriving that model from `Binary64.lean` needs addition and
   subtraction there. The bound covers the forward transform, not the inverse's scaling, nor the spectra,
   windows and indicators built on it (`crates/morlet-core/src/spectrum.rs`). Rust's in-place bit-reversal swap
   loop is not modelled. The Lean models are not mechanically tied to the
   Rust code (#740); the FFT model is compared with it on test inputs.

The existing [verification inventory](../../docs/verification.md) and
[search contract](../../docs/search-contract.md) remain the authoritative statements about shipped behavior.
