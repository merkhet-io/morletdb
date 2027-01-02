# Verification of the chunk codec

What is machine-checked about the raw-chunk codec (Grizzbit, `crates/grizzbit/src/lib.rs`; re-exported as `morlet_core::rawcodec`; format versions
2 and 3, with versions 5 and 6 in their own sections below), how, with which bounds, and what is not. Wording elsewhere (README, website, paper) must not claim
more than this page.

## Summary

- **Proven for all inputs (Kani, bounded model checking):**
  - the integer and bit-pattern maps the codec relies on;
  - varint coding;
  - the predictor's inverse;
  - the last-place correction that restores a sample from its grid value.
  These hold for every 64-bit input, not a sample of them.
- **Proven in a Lean model of the bytes, not for the shipped code:** the serialized round trip of chunk versions 2,
  3, 5 and 6, for every encoder choice the format allows. The model is transcribed from the Rust code by hand and
  compared with it on the golden chunks; no refinement proof connects the two (see "Lean mathematical models").
- **Tested, not proven, for the shipped code:** the round trip `decode(encode(x)) == x`, bit for bit.
  - Unit tests and frozen golden chunks.
  - Property tests on up to 4,096 samples.
  - Structured fuzzing on chunks of up to 32,768 samples.
- **Fuzzed:** the decoder on arbitrary bytes, and on arbitrary bodies with a recomputed checksum so that
  every mutation reaches the parser. No panic, hang or memory-limit violation was found in about 870 million
  inputs.
- **Found:** one bug, an integer overflow when encoding with a subnormal quantum. It panicked in debug builds
  and had no effect in release builds. Fixed in #94 before this work was merged.

A sentence that matches this page: *"Raw chunks decode bit for bit to the appended samples. The arithmetic
that guarantees this is machine-checked for all inputs, the round trip of every chunk version (2, 3, 5 and 6) is
proven in a Lean model of its bytes, and the encoder and decoder are fuzz- and property-tested."* Not: "proven
lossless" for the shipped code: the models are transcribed by hand and compared with it by tests.

## Lean mathematical models

[The Lean project](../formal/lean/README.md) adds completed proofs for the 64-bit maps, residual-stream
reconstruction for arbitrary lengths, bit-exact range read-back in a contiguous-chunk model,
exact rational envelope scoring and conditional top-m pruning, and that the reordered FFT stages
(#737) compute the same values as the previous loop order for any butterfly arithmetic, **provided**
the table entries equal the old twiddles. That floating-point angle identity (`ScalesExactly`) is proved in
a Lean model of normal binary64 multiplication, division and integer conversion (#739). The model does not
represent subnormals, infinities or NaN (it proves the FFT's angles never reach them) and is compared bit for bit
with IEEE results on 700 test cases, not validated exhaustively. The identity is also checked by the Rust test `twiddle_angles_match_for_every_size` for every size up to
2^17. Over exact arithmetic in any commutative ring with `n = 2^m` and
`ω^(n/2) = -1`, the FFT (bit reversal then radix-2 stages) computes the DFT; an inverse root `ω'` with
`ω·ω' = 1` and scaling with `c` satisfying `c·n = 1` recover the input (#741). With rounded arithmetic (#749), every
output bin of the forward transform of `n = 2^m` inputs of modulus at most `M` is within `n·log₂n·(L·M + H)` of the
DFT, **given** the standard rounding model (`|relative error| ≤ u`, plus `η` for underflow) and table entries within
`τ` of the exact twiddles; for binary64 with `τ = 2^-50` and `n ≤ 2^17` (the sizes the FFT accepts and the
closed form is checked for), `L ≈ 6.21·2^-53` and `H ≈ 2.83·2^-1075`. The rounding model is a hypothesis, not
derived from the binary64 model, and the twiddle premise is checked by the Rust test
`fft_error_is_within_the_proved_bound` for every table entry up to 2^17, not proved. The bound is a worst case over
all inputs: for random inputs at `n = 2^17` the measured error is about 2,000 times smaller.
It is pinned to Lean 4.32.0, builds in CI and audits transitive axioms. The six bitvector decision proofs
use Lean's native certificate checker, so their trust includes the compiler/runtime as documented there.
Grizzbit's bit layer (#751, step 1) is modelled too: the bit writer, including Rust's 64-bit accumulator and
32-bit word emission, the bit reader, Rice codes, escaped partitions, zero padding and varints. A stream written
by the writer decodes from its bytes to the values written, and truncated input is rejected. The models are
compared with the shipped code on a Rust-generated fixture (`Morlet/BitstreamModelCheck.lean`).
Grizzbit 1 chunks, format versions 2 and 3 (#751, step 2), are modelled on bytes as well: the header, the sample
count, the raw, float and grid kinds, the index and correction streams with their lengths, the fixed predictors of
order 0–4 and the checksum. In that model, decoding a sealed chunk returns its samples bit for bit for every encoder
choice the format allows (`chunk_roundtrip`), a chunk whose stored checksum differs from the checksum of its other
bytes is rejected, and every sample the decoder returns is finite and within ±1e9. The theorem holds for every
checksum function and every grid-value function shared by encoder and decoder, so it does not depend on CRC-32C or on
float64 rounding; the encoder's search is not modelled, only the bytes it can write. `Morlet/ChunkModelCheck.lean`
decodes the 16 version-2/3 golden chunks under the model to their recorded samples.
Version 6, the float32 codings (#751, step 3), is modelled the same way: the float32 grid with its corrections in
`ord32` space, sign and magnitude with sign runs, and streams with the LPC predictor (every stream but the sign-run
stream, which uses fixed predictors, as in Rust). Decoding a sealed version-6
chunk returns its samples bit for bit for every encoder choice the format allows (`chunk6_roundtrip`), for every
LPC order, precision, shift and coefficient list the writer can write, and for every checksum and float32 grid-value
function shared by encoder and decoder. One `bv_decide` proof covers all 2^32 float32 patterns: `from_ord32` inverts
`ord32`, a correction never overflows, and sign plus magnitude restore the pattern. The same check file decodes the
10 version-6 golden chunks, several with LPC streams.
Version 5, Grizzbit 2.1 (#751, step 4), completes the set: the flags byte, an index stream that may be LPC, and the
four correction modes, including the table per distinct index and the exception blocks with their gap coding.
Decoding a sealed version-5 chunk returns its samples bit for bit for every encoder choice the format allows
(`chunk5_roundtrip`), whatever table and exception positions the encoder picks, as long as they reproduce the
samples. The check file decodes the 8 version-5 golden chunks, which cover every correction mode.
These are manually transcribed models, not proofs of the Rust byte parser (that needs Rust-to-Lean extraction,
#750). The version dispatch (which version's decoder a chunk goes to) is not yet modelled (#751 step 5).

## Anneal proofs of Rust MIR

[The Anneal project](../formal/anneal/README.md) captures the unchanged Rust sources
and proves fault freedom for all well-typed inputs to `zigzag`, `unzigzag`, and
`g21::precision_for`. Native Linux runs with pinned Anneal 0.2.0-alpha.17 produce
untainted selected-unit receipts; CI retains those receipts and captured MIR.
The scope uses overflow checks off and panic unwind. Anneal's pinned compiler is
different from the shipping compiler, and its trusted computing base is still alpha.

These are safety proofs, not returned-value or termination proofs. They do not yet
connect Rust outputs to the Lean mathematical models. Floating-point maps and the
varint reader hit documented capture limits; prediction and checked-overflow
transforms need Profile v2 proofs. Existing Kani claims above remain separate.

## Properties

| Function(s) | Property | How checked | Status |
|---|---|---|---|
| `ordered_bits` / `float_from_ordered` | Inverse of each other for every f64 bit pattern (all 2^64, incl. NaNs, ±0, subnormals) and every i64 | Kani `ordered_bits_is_a_bijection` | **proven** |
| `ordered_bits` | `a < b ⇒ ordered_bits(a) < ordered_bits(b)` for all non-NaN f64; `-0.0 ↦ -1`, `+0.0 ↦ 0` | Kani `ordered_bits_keeps_order` | **proven** |
| `zigzag` / `unzigzag` | Inverse for every i64 and every u64 | Kani `zigzag_is_a_bijection` | **proven** |
| `put_varint` / `get_varint` | Round trip for every u64 in at most 10 bytes | Kani `varint_roundtrips` | **proven** |
| `get_varint` | On any input of up to 11 bytes from any start: an error or a value, no panic, no read past the end, at most 10 bytes consumed | Kani `varint_reader_is_total` | **proven** (≤ 11 bytes) |
| `predict` and its inverse in `decode_ints` | Decoding adds back exactly the prediction the encoder subtracted, for every order 0–4, position and i64 history (wrapping arithmetic on both sides, so no overflow panic) | Kani `prediction_residuals_invert` | **proven** (histories of 5 values, which every order needs) |
| Grid corrections | `float_from_ordered(ordered_bits(v) + (ordered_bits(x) − ordered_bits(v))) == x` bit for bit for **every** sample `x` and grid value `v`. Encoder and decoder compute `v` with the same code from the same stored scale and offset, so the float arithmetic that produced `v` does not matter | Kani `corrections_restore_any_sample` | **proven** |
| `encode` → `decode` | Bit-exact round trip for every valid chunk; rejection of empty, too long, non-finite or out-of-range samples and invalid quanta | unit tests; proptest (3 properties × 500 cases per run, up to 4,096 samples); fuzz target `roundtrip` (up to 32,768 samples) | **tested and fuzzed** |
| `decode` on arbitrary bytes | No panic; any success returns 1–32,768 finite samples within ±1e9 | fuzz `decode_raw`, `decode_sealed`; proptest | **fuzzed** |
| Allocation on decode | At most `MAX_SAMPLES` (32,768) values per stream, whatever the declared count. The count is checked before allocating | code review; fuzzing under a 64 MB malloc limit | **bounded by construction**, not by input length (see gaps) |
| `crc32c` | Matches the CRC-32C check value `123456789 → 0xE3069283` | unit test | **tested** |
| Every format version, kind and grid mode | 16 frozen encoded chunks (`testdata/rawcodec/`) decode to their frozen samples, and the current encoder still produces 16 of 16 byte for byte | `crates/grizzbit/tests/codec_golden.rs`, plus `tests/encoder_equivalence.rs` (221 frozen records in `testdata/grizzbit/`, written by the encoder before it moved into its own crate); CI rejects changes to existing files | **tested** |

Golden coverage:
- **Version 2:** raw (64 samples and a single sample), float bits, grid in division mode (counts, decimals,
  signed zeros with corrections, 32,768 samples, ±1e9 extremes) and grid in multiplication mode (dyadic,
  calibrated, with corrections).
- **Version 3 (offset grid):** multiplication mode (EDF-style, with and without added ulp noise, and an exact
  dyadic offset) and division mode (shifted decimals, quarter offset).

## Version 5 (Grizzbit 2.1, opt-in)

Version 5 is the opt-in chunk format Grizzbit 2.1 ([chunk-format.md](chunk-format.md), "Version 5"), which passed
study B6. What is checked about it:

| Function(s) | Property | How checked | Status |
|---|---|---|---|
| `parse_flags` | Accepted exactly when bits 3–7 are zero; gives the offset bit and a correction mode 0..=3 | Kani `version5_flags_are_checked` | **proven** (all 256 bytes) |
| `kind_of`, `verified` | Version 5 has the grid kind only; every other kind byte under version 5 is refused; version 4 (the unshipped Grizzbit 2) is refused as an unknown version before its checksum is read | Kani `version5_kind_dispatch` | **proven** |
| `verified` | A version-5 chunk is accepted only if its CRC-32C matches, before any byte of the body is parsed | Kani `version5_checksum_is_checked_first` | **proven** (7-byte chunks) |
| `positions_from_gaps` | Exception positions from any gaps: no panic or overflow; when accepted, strictly increasing and below n | Kani `exception_positions_are_in_range` | **proven** (3 gaps of any i64, any n; a symbolic count exceeded 20 minutes) |
| `keep_smaller` | The version-5 candidate replaces Grizzbit 1's bytes only if strictly shorter (a tie keeps Grizzbit 1) | Kani `keep_smaller_keeps_grizzbit1_unless_strictly_smaller` | **proven** (up to 3 bytes each) |
| LPC coefficients | Every `precision`-bit two's-complement coefficient (precision 1–15) reads back as itself, and any stored bits give a value in range | Kani `coefficient_sign_extension_roundtrips` | **proven** |
| LPC predictor and its inverse | Decoding adds back exactly the prediction the encoder subtracted, for any history, coefficients of the allowed precision and shift (wrapping on both sides) | Kani `lpc_residuals_invert` | **proven** (order 2, histories of 3 values) |
| LPC arithmetic against a wide-integer reference | With values below the encoder's 2^40 limit and 15-bit coefficients, the wrapping i64 prediction equals the exact i128 sum shifted right, so no stream the encoder writes ever wraps | Kani `lpc_prediction_matches_wide_reference` | **proven** (order 2, any shift) |
| Unrolled LPC kernel (scalar) | On any residuals and coefficients: no panic or overflow check fires, and the decoder restores exactly the values whose residuals the format's definition gives, through the warm-up and the first kernel position | Kani `lpc_kernel_restores_reference_residuals` | **proven** for the scalar kernel, which Kani runs (order 2, 9 values of any i64, coefficients in [−4, 4), any shift; with 15-bit coefficients CBMC exceeded 20 minutes) |
| `encode_with(.., Grizzbit21)` → `decode` | Bit-exact round trip; the output is Grizzbit 1's bytes unless it is a strictly smaller version-5 chunk; every version-5 chunk, kept or not, round trips | unit tests; 37 edge cases (`tests/grizzbit21_edges.rs`); proptest (2 properties × 500 cases per run); fuzz target `roundtrip` | **tested and fuzzed** |
| `decode` on version-5 bodies | No panic; any success returns 1–32,768 finite samples within ±1e9 | fuzz `decode_v5` (arbitrary bodies behind a version-5 grid header, sealed); proptest (resealed mutations) | **fuzzed** |
| Unrolled kernels for all orders 1–32 | Same integers as the format's definition, including values whose sums overflow | unit test `unrolled_lpc_matches_the_definition` (400 cases) | **tested** |
| SIMD LPC kernels (NEON on aarch64; SSE2 and AVX2 on x86_64, chosen at run time; `src/lpc_kernel.rs`) | Same integers as the format's definition and as the scalar kernel, full window and the decoder's partial window, for every order 1–32, every pair of 20 extreme values (incl. `i64::MIN`, `i64::MAX`, ±2^32, values that wrap) and 200,000 random windows; whole streams (residuals and in-place restore) equal the scalar kernel's for every window and shift. Every kernel the CPU runs is checked, not only the one chosen | unit tests `kernels_match_the_definition_on_extremes`, `kernels_match_the_definition_on_random_windows`, `kernels_agree_on_streams` | **tested** (not proven: Kani does not model the SIMD intrinsics and runs the scalar kernel) |
| Version-5 golden chunks | 8 frozen chunks (`testdata/rawcodec/v5-*`): every correction mode, LPC and fixed predictors, an offset grid, 32,768 samples; they decode bit for bit and the encoder still writes each byte for byte, on every CI platform | `crates/grizzbit/tests/codec_golden.rs` | **tested** |
| Serialized round trip | Decoding a sealed version-5 chunk returns its samples bit for bit, for every encoder choice the format allows (any table and exception positions that reproduce the samples; fixed or LPC streams) and every checksum and grid-value function | Lean `Morlet.ChunkV5.chunk5_roundtrip` in a hand-transcribed model, compared with the shipped decoder on the 8 golden chunks (`Morlet/ChunkModelCheck.lean`) | **proven in the model** (#751 step 4) |

Not proven: the LPC fit (floating point, encoder only; it only chooses coefficients, and any coefficients
decode exactly) and the table's first-occurrence numbering (tested against a reference implementation on both
of its paths).

**B6 build fuzzing (gate 4):** `decode_v5` and `roundtrip` (which runs the keep-the-smaller encoder and the version-5 coder alone), at least 2 CPU-hours each with the nightly workflow's limits and `-O -a`. Figures are in the build record, [evaluation/storage_b6/PROTOCOL.md](../evaluation/storage_b6/PROTOCOL.md), section 9.

## Version 6 (float32 paths)

The implementation in [`f32k.rs`](../crates/grizzbit/src/f32k.rs) adds two Kani
harnesses to the sixteen above:

| Function(s) | Property | How checked | Status |
|---|---|---|---|
| `ord32` / `from_ord32` | Inverse for every f32 bit pattern; every i64 in the map's range maps back unchanged, and integers outside it are refused | Kani `ord32_is_a_bijection` | **proven** |
| `check_runs` | Accepted sign runs are positive and sum exactly to the declared sample count; no input panics | Kani `sign_runs_are_checked` | **proven** (up to 4 arbitrary i64 lengths, count up to `MAX_SAMPLES`) |
| Serialized round trip | Decoding a sealed version-6 chunk returns its samples bit for bit, for both kinds, with or without corrections, fixed or LPC streams (the sign-run stream fixed), provided every widened sample passes `validate`, for every checksum, float32 grid-value and widening function | Lean `Morlet.ChunkV6.chunk6_roundtrip` in a hand-transcribed model (with `f32_bits`, one `bv_decide` over all 2^32 patterns), compared with the shipped decoder on the 10 golden chunks | **proven in the model** (#751 step 3) |

The nightly [`decode_v6` fuzz target](../crates/grizzbit/fuzz/fuzz_targets/decode_v6.rs)
feeds arbitrary bodies behind grid or sign/magnitude version-6 headers, recomputes
the checksum so inputs reach the parser, and checks that any accepted output has
valid sample counts and values. It also exercises kind/layout inspection and is
seeded from version-6 golden chunks. The Verification workflow runs it for 40
minutes with debug assertions and overflow checks enabled.

The shared [`roundtrip` target](../crates/grizzbit/fuzz/fuzz_targets/roundtrip.rs)
also constructs float32-representable samples and checks bit-exact round trips
through the version-6 encoder and the keep-the-smaller encoder selection.
These are fuzz checks. The serialized round trip and the checked correction composition are proven in the Lean
model above, not for the shipped decoder itself: the model is transcribed by hand and compared with it by the golden
chunks.

## Tools and runs

| Tool | Version | Use |
|---|---|---|
| Kani | 0.68.0 (CBMC 6.11.0, nightly-2026-08-21 as installed by `cargo kani setup`) | proofs, `#[cfg(kani)] mod proofs` in `crates/grizzbit/src/lib.rs`, `src/g21.rs` and `src/f32k.rs` (run from `crates/grizzbit`) |
| cargo-fuzz | 0.13.2, toolchain nightly-2026-10-11, libfuzzer-sys 0.4.13, arbitrary 1.5.0 | `crates/grizzbit/fuzz/` (codec: `decode_raw`, `decode_sealed`, `decode_v5`, `decode_v6`, `roundtrip`); `crates/morlet-core/fuzz/` (transfer frames: `decode_frame`) |
| proptest | 1.x (locked in `Cargo.lock`) | `crates/morlet-core/tests/codec_props.rs` |

**Proofs:** CBMC verification time per harness on an Apple M5 Max:

| Harness | Time |
|---|---|
| `ordered_bits_is_a_bijection` | 0.07 s |
| `ordered_bits_keeps_order` | 0.15 s |
| `zigzag_is_a_bijection` | 0.02 s |
| `varint_roundtrips` | 1.9 s |
| `varint_reader_is_total` | 0.8 s |
| `prediction_residuals_invert` | 8.7 s |
| `corrections_restore_any_sample` | 0.17 s |
| `coefficient_sign_extension_roundtrips` (version 5) | 0.19 s |
| `lpc_residuals_invert` (version 5) | 24.9 s |
| `version5_flags_are_checked` | 0.06 s |
| `exception_positions_are_in_range` | 1.8 s |
| `version5_kind_dispatch` | 0.32 s |
| `version5_checksum_is_checked_first` | 22.1 s |
| `keep_smaller_keeps_grizzbit1_unless_strictly_smaller` | 2.9 s |
| `lpc_prediction_matches_wide_reference` | 13.3 s |
| `lpc_kernel_restores_reference_residuals` | 255 s |

The sixteen historical timings above total about 6 minutes, plus compilation
(the version-5 times were taken while fuzzing ran at low priority). They do not
include timings for the two version-6 harnesses. The current suite has **18 harnesses**
(7 in `lib.rs`, 9 in `g21.rs`, 2 in `f32k.rs`), all selected in
[the Verification workflow](../.github/workflows/verification.yml). It runs them
on every pull request that touches `grizzbit` or `morlet-core`, nightly, and on
manual dispatch.

**Fuzzing:** the first runs (2026-11-01/02), each roughly an hour of CPU, with debug assertions and overflow
checks on. None found a crash.

| Target | Inputs | Notes |
|---|---|---|
| `decode_sealed` | 475 M | Arbitrary bodies sealed with a correct checksum. Seeded from the golden chunks. Coverage 376 edges. |
| `decode_raw` | 388 M | Arbitrary bytes including the checksum. Almost all stop at the checksum, as intended. Coverage 220 edges. |
| `roundtrip` | 5.3 M | Structured chunks, up to 32,768 samples, many quanta. Coverage 693 edges. |

Saved "timeout" and "slow unit" inputs replayed in 0–5 ms. They coincided with the machine sleeping during
the run and are not findings.

The nightly workflow fuzzes each target for 40 minutes and keeps the corpus between runs. Crashing inputs
are uploaded as artifacts, and minimized ones become regression tests.

## How to run

```sh
cargo test -p grizzbit                                      # unit, golden, equivalence and property tests
cd crates/grizzbit
cargo kani --harness corrections_restore_any_sample         # one proof (all 18: see verification.yml)
cargo +nightly-2026-10-11 fuzz run -O -a decode_sealed fuzz/corpus/decode_sealed -- -max_total_time=600
MORLET_WRITE_GOLDEN=1 cargo test -p grizzbit --test codec_golden -- --ignored      # add new golden files only
```

The fuzz targets recompute CRC-32C themselves (`fuzz_targets/common.rs`) so that mutated bodies reach the
parser. The codec's own checksum verification is what is under test.

## Gaps (not proven, or proven only within bounds)

- **The full round trip is not proven.** The encoder's grid search uses float multiplication, division and
  rounding.
  - What is proven is the part that makes the round trip exact once a grid is chosen: corrections restore
    any sample, and integer coding is lossless at the level of the predictor and zigzag.
  - The integer stream's Rice and bit coding is proven in a Lean model of the writer and reader (#751, step 1),
    and its composition with headers, lengths, prediction and the checksum into a version-2/3 chunk round trip in
    a Lean model of those bytes (#751, step 2), for version 6 with LPC streams (#751, step 3) and for version 5
    with tables and exceptions (#751, step 4). All are compared with the Rust code by fixtures and golden chunks,
    not by a refinement proof.
- **Kani harnesses attempted and dropped.** Each was attempted and exceeded a 20-minute limit without a
  verdict, so none was dropped for failing:
  - the bit writer and reader with symbolic widths;
  - unary codes;
  - bit-reader totality;
  - totality of integer decoding on 4-byte inputs;
  - integer coding round trip for two values;
  - grid index/value consistency for symbolic floats;
  - parser totality on 8-byte bodies.

  CBMC does not finish on the writer's growing buffer and data-dependent loops at these sizes.
- **Allocation is bounded by a constant, not by input length.** A forged chunk of a few bytes can declare
  32,768 samples and, with escape-coded zero-width partitions, legitimately decode to 32,768 zeros. The
  encoder produces such chunks for constant data. Decoding then allocates about 0.5 MB and does work linear
  in 32,768, the same as a real full chunk.
- **Non-canonical varints.** A 10-byte varint whose last byte has bits above the 64th is accepted with those
  bits dropped, so two byte strings can decode to the same count. The checksum still covers every byte.
- **No independent decoder.** `tools/reference-go` contains the envelope extractor only, so differential
  fuzzing against a second implementation is not possible.
- **Envelopes and search are out of scope here.** The bound on what the sparse lag grid can miss is
  `research/grid_bound/NOTE.md`.
