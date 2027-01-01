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

The audit requires 34 named theorems. Names below are qualified by `Morlet.Codec`,
`Morlet.Envelope`, `Morlet.Readback`, or `Morlet.Fft`.

| Rust / contract | Lean model and principal results | Scope |
|---|---|---|
| `crates/grizzbit/src/lib.rs`: `ordered_bits`, `float_from_ordered` | `orderedBits_left_inverse`, `orderedBits_right_inverse`, `signed_zeros_distinct` | All 2^64 bit patterns, including signed zeros and NaN payloads. IEEE numeric-order monotonicity is not yet proved in Lean. |
| `zigzag`, `unzigzag` | `zigzag_left_inverse`, `zigzag_right_inverse` | Both inverse directions, all 64-bit words. Arithmetic right shift and modular negation are explicit. |
| `residuals`, `decode_ints` | `residual_inverse`, `residual_stream_roundtrip` | Arbitrary stream length and history, for any deterministic predictor shared by encoder and decoder. Newest-first history; all operations wrap modulo 2^64. No assumption that intermediate arithmetic does not overflow. Header parsing, bitstream reads and `CodecError` cases in `decode_ints` are not modeled. |
| `best_grid` correction and decode correction | `correction_restores_bits` | Any sample and reconstructed grid word, provided encoder and decoder use the same grid word. No assumption about grid rounding quality. |
| Off-grid ordered words plus residuals | `float_word_stream_roundtrip` | Composition of the bit map and residual stream inverse. **Not** the serialized chunk round trip: Rice/varint packing, headers and checksums are outside this model. |
| `crates/grizzbit/src/lib.rs`: raw little-endian payload and float/grid reconstruction | `raw_payload_roundtrip`, `chunk_roundtrip` | Raw payload bytes are packed and read in the model. Float and grid streams reconstruct every original word from residuals. The grid word and predictors agree on both sides by construction. |
| `extensions/pg_morlet/src/lib.rs`: `for_interval_slices`, `morlet_decode_interval_raw` | `bit_exact_range_readback`, `bit_exact_raw_range_readback` | On consecutive chunks, encoding, decoding and concatenating their locally clipped slices equals slicing the original recording. The same holds for the little-endian byte result. |
| `crates/morlet-core/src/envelope.rs`: `fft` (loop order and twiddle table, #737) | `interchange`, `butterfly_comm`, `blocks_disjoint`, `stage_eq`, `fft_eq`; `table_index_lt`, `table_step_mul`, `table_angle_eq`, `table_entry_eq` | Each radix-2 stage with the block loop outside equals the previous order with the twiddle index outside, for **any** element type and **any** butterfly function, so the equality is bitwise for Rust's IEEE-754 arithmetic without any assumption about it; the whole transform follows for a shared bit reversal and final scaling. The table index is in range and its angle `sign·2π·(k·2^e)/(len·2^e)` equals the old `sign·2π·k/len` **given** `ScalesExactly` (exact scaling of a product and a quotient by powers of two in binary64, stated only on the bounded domain the FFT uses: `k < 2^16`, `e ≤ 16`, `m ≤ 2^17`), which is a hypothesis here, not a Lean proof; the Rust test `twiddle_angles_match_for_every_size` checks that angle identity bit for bit for every size and stage used (n ≤ 2^17), and `fft_is_bitwise_identical_to_the_reference` compares whole transforms. The model indexes the array by natural numbers and enumerates block starts as `i·len`. The per-thread table cache is not modeled; the Rust test reuses cached tables in both directions. |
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
exact generated native-check axiom names. It requires all 34 named theorems and all five native-check
axioms to exist; generated auxiliary theorems are also audited. Review changes to this allowlist like changes to a proof assumption.

## Remaining proof obligations, in order

1. Formalize the bit writer/reader, Rice escapes, varints, lengths and parse failures. Compose with the
   residual-stream result to prove a serialized chunk round trip, including all persisted versions.
2. Establish Rust-to-model correspondence. The current definitions are manually transcribed; no Rust
   refinement to these models is yet proved. The separate [Anneal project](../anneal/README.md)
   captures Rust for safety proofs. Existing Kani proofs complement these Lean models; no tool
   currently proves the complete codec.
3. Formalize fixed/LPC predictor history and coefficient decoding, grid reconstruction agreement, and
   version dispatch. The generic predictor theorem does not prove these implementations agree.
4. Extend envelope algebra to real normalized signals, prove correlation bounds, and formalize
   extraction, z-scoring (including zero variance), float16 conversion and lag explanation tie-breaking.
5. Prove the screen's IEEE-754 error bound, including `SLACK`, `KAPPA`, overflow/underflow and infinite
   fallback bounds. Then prove heap/merge witness invariants and instantiate `top_kept` for Rust's screen.
   Approximate HNSW candidate selection cannot acquire exhaustive-search guarantees from this theorem.
6. Prove `Morlet.Fft.ScalesExactly` from an IEEE-754 binary64 model (exact power-of-two scaling of products
   and quotients in the normal range) instead of checking its consequence in Rust. `fft_eq` proves that the
   reordered FFT equals the previous one; it does not prove that either computes the discrete Fourier
   transform, or bound its rounding error.

The existing [verification inventory](../../docs/verification.md) and
[search contract](../../docs/search-contract.md) remain the authoritative statements about shipped behavior.
