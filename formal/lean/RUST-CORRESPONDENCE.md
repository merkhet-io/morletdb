# How the Lean models relate to the Rust code (issue #740)

The Lean proofs in this directory are about models written by hand from the Rust code. A proof says nothing
about the Rust function if its model differs from it: an index, a loop bound, an order of operations. This note
compares three ways to close that gap, starting with the FFT (`morlet_core::envelope::fft`, #737/#738). It
records what was chosen and why.

## Options

| | What it establishes | What it trusts | Cost for the FFT | Maintenance |
|---|---|---|---|---|
| **1. Differential test of the model** (chosen now) | On the fixture inputs, the Lean model and the shipped Rust function produce the same output bits. | The test inputs; Lean's `Float` and Rust's `f64` both being IEEE binary64 without fused operations. | Small: one Rust test, one Lean file, one fixture. | Low: the Rust test fails if `fft` changes, and the fixture is then rewritten deliberately. |
| **2. Translate the Rust code into Lean, then prove it refines the model** ([Aeneas](https://github.com/AeneasVerif/aeneas) via Charon; [hax](https://github.com/pereq-dev/hax), whose Lean route now goes through Aeneas) | For **all** inputs, the translated function equals the model. | The translator (Charon/Aeneas semantics of the Rust subset) and Lean. | Large. `fft` needs refactoring first: Aeneas does not support interior mutability (the `thread_local!` `RefCell` twiddle cache) or closures (`.map(...)` in `twiddles`), and its support for nested loops is limited, while the FFT has three. A kernel taking the table as an argument, with loops moved into separate functions, might translate. Then each loop needs its own specification and proof. | High: a second toolchain, its pinned Lean version (reports mention drift between tools), and proofs that break when the Rust changes shape. |
| **3. Write the kernel in Lean and generate Rust** | The generated code is the proved code. | The code generator. | Large, and replaces hand-tuned Rust. | Rejected: the codebase keeps Rust as the source of truth, and performance work such as #737 happens in Rust. |

## Decision

Option 1 now, for the FFT:

- `testdata/fft-model/v1.txt` holds seeded inputs, including signed zeros and magnitudes from 1e-4 to 1e4, for
  the power-of-two sizes 1, 2, 4, …, 128 in both directions. It also holds the twiddle table and the outputs of the shipped `fft`, all as
  f64 bits.
- The Rust test `fft_matches_the_lean_model_fixture` (`crates/morlet-core/src/envelope.rs`) runs the shipped bit
  reversal and butterfly stages (`bit_reverse`, `fft_stages`, the two halves of `fft`) on the recorded inputs and
  the **recorded** table, and fails unless they reproduce the recorded outputs exactly. These halves use only IEEE
  `+ - * /`, so the test gives the same answer on every platform. The recorded table itself comes from `twiddles`
  (Rust's `sin_cos`) on the platform that wrote the file, which other platforms need not reproduce bit for bit. The
  writer runs only with `MORLET_WRITE_FFT_FIXTURE=1`.
- `Morlet/FftModelCheck.lean` evaluates the model on the same inputs and table:
  - `Fft.fftNew` with `Fft.rustButterfly` over Lean's IEEE `Float`;
  - bit reversal by `FftDft.rev`;
  - division by `n` for the inverse.

  It fails unless all 16 cases match bit for bit. CI runs it as its own step (`lake env lean
  Morlet/FftModelCheck.lean`), because Lake does not track the fixture file as an input of the library build.

This checks the index arithmetic, the loop structure, the evaluation order inside each butterfly (exactly, because
floating-point operations are not associative), and the permutation. The permutation matters because Rust uses an
in-place swap loop that the DFT proof (#741) models only as the function `rev`.

It does not validate the recorded `sin_cos` values: both sides read them from the file. It also does not cover sizes above 128 or sizes that are not powers of two (the FFT accepts only powers of two). The model stores arrays as
functions, so evaluating it costs about n³. Agreement on 16 cases is evidence, not a proof.

Option 2 stays open if a refinement proof becomes worth its cost: for a kernel that changes rarely and whose
inputs cannot be covered by tests. The tool evaluation below (#750) shows what blocks it today.

## Tool evaluation (#750, 2027-01-01)

The targets are `bit_reverse` and `fft_stages` in `crates/morlet-core/src/envelope.rs`, unchanged, at commit
`dcf2f57c`. The shipped code was not modified; the run used a copy of the sources outside the repository.

**Versions.** The prebuilt macOS arm64 release assets, each checked against the SHA-256 digest GitHub publishes:

| Release | Asset | SHA-256 |
|---|---|---|
| Aeneas `nightly-2027.01.01-f06cd91` (bundles Charon 0.1.343) | `aeneas-macos-aarch64.tar.gz` | `9e58758990df64a6d907daf2291e701af9cf23e0d73e34a7fc36b94d58a3d189` |
| Aeneas `nightly-2027.01.01-f06cd91` (Lean library build) | `lean-build-aeneas-arm64-apple-darwin24.6.0.tar.gz` | `66ef4dc6b50bd683160eb15dcb9a3817f3efe16ff250d4d982a4b2998206c7e1` |
| Charon `nightly-2027.01.01` | `charon-macos-aarch64.tar.gz` | `7b05ded5993359fc0c285abe3196db6bd5c7aacce12643db674695b08ffc85fa` |
| hax `cargo-hax-v0.5.1` | `cargo-hax-aarch64-apple-darwin.tar.zst` | `fd7716eb410bcdf67b63e54da6857ba523f303c26c5f8fa9f8dcf0c06f91f9f1` |

The hax repository moved from `cryspen/hax` to `pereq-dev/hax`; hax.cryspen.com links there.

Charon needs Rust `nightly-2026-11-25` with `rustc-dev`. Aeneas's Lean library needs Lean `v4.38.0-rc2` and
Mathlib `v4.38.0-rc2`.

**Commands.** From `crates/morlet-core`:

```
charon cargo --preset aeneas --start-from 'crate::envelope::bit_reverse' \
  --start-from 'crate::envelope::fft_stages' --dest-file fft.llbc
aeneas -backend lean fft.llbc -dest lean
```

### Results

| Question from #750 | Charon | Aeneas | hax |
|---|---|---|---|
| `f64` as an opaque type with IEEE operations | **Yes, structurally.** `f64` values, the butterfly's `*`, `+`, `-` (as binary operations on `f64`, labelled `wrap.*` and so on) and the `n as f64` cast (`cast<f64>`) appear in the LLBC. Charon records them without floating-point semantics. | **No.** `fft_stages` fails at `hi[k] * c` ("Invalid inputs for binop"), and the generated file has `sorry` as its body. The generated code also names a type `F64` that the Aeneas Lean library does not define, so even `bit_reverse`, which only moves `f64` values, does not type-check without a definition we would supply. Upstream: [aeneas#828](https://github.com/AeneasVerif/aeneas/issues/828), open. A community branch maps `f64` to Lean's `Float`, but it is not merged. | The Lean backend is the Charon + Aeneas pipeline, with the same result. The older `legacy-lean` backend needs the full hax toolchain (an OCaml engine built from source); the prebuilt `cargo-hax` refuses it. It was not evaluated. |
| Mutable slices updated in place, and loops | **Yes.** `split_at_mut`, indexing, `swap`, `while`, `for` over `Range` and `StepBy`. | **Yes for `bit_reverse`.** Each loop becomes a `loop` over a body that returns `cont` or `done`. Slices are values; `Slice.swap` and `usize` operations return `Result`, so out-of-range accesses and overflow are errors in the model. Not reached for `fft_stages`, because the float error comes first. | As Aeneas. |
| Works with the pinned toolchains | Needs its own nightly (`2026-11-25`), separate from the pinned 1.99.0. It runs in about 16 s. | The generated Lean needs Lean `v4.38.0-rc2` and Mathlib. This project is pinned to 4.32.0 without Mathlib. A copy of `formal/lean` moved to `v4.38.0-rc2` builds with no errors and passes the axiom audit. There are 148 deprecation warnings (mostly `if_pos`/`if_neg`), so `--wfail` fails until they are renamed. A shared project is therefore possible, but Mathlib would become a dependency. | As Aeneas. |
| What it trusts | rustc's MIR for the nightly, and Charon's translation of it to LLBC. | Aeneas's translation: symbolic execution of LLBC into pure functions, whose soundness is argued for a subset of Rust. Its Lean library's models of `core`: for example `Slice.swap` is a definition, and the library has 14 `axiom`/`opaque` declarations, such as `Slice.get_unchecked` specs and opaque `Pin` and atomic types. Mathlib and Lean. | hax's driver, plus the above. |

### Conclusion

These findings cover only the fragment evaluated: `bit_reverse` and `fft_stages`.
- **Blocked.** Aeneas cannot generate `fft_stages` today, because it has no floating-point support. That was the
  first error it reported.
- **Untested: the stage loops.** Aeneas stopped at that error, so it never reached the loops and in-place slice
  updates of `fft_stages`. Only `bit_reverse` shows that loops and slice swaps translate. `split_at_mut` and the
  nested `step_by` loop may raise further issues.
- **Not evaluated: the rest of `fft`.** That includes the thread-local `RefCell` twiddle cache and the closures in
  `twiddles`, which the options table above lists as prerequisites for refactoring.
- **Not evaluated: hax's `legacy-lean` backend.**

If `fft_stages` were translated with its `f64` operations as opaque functions, applied in the same order, a
refinement proof would give `generated fft_stages = fftNew` over that element type with Rust's butterfly. What the
existing theorems then say about the Rust code is limited by their own hypotheses:
- `fft_eq` (the #737 loop order equals the previous order) holds for any element type and butterfly. It still needs
  the table entries to equal the old twiddles (`table_entry_eq`, proved in the binary64 model).
- `fftNew_is_dft` holds in a commutative ring with `n = 2^m`, `ω^(n/2) = -1` and an output index below `n`. Opaque
  `f64` operations (or Lean's `Float`) form no such ring, so the DFT statement would remain a statement about exact
  arithmetic, and the rounding error bound (#749) its link to `f64`.

For the loop-order result, the IEEE semantics would not be needed, and mapping `f64` to Lean's `Float`, as the
community branch does, would suffice.

Steps 2 and 3 of #750 wait for upstream `f64` support in Aeneas, and then for a retry that reaches the stage loops.
Changing the shipped code, for example making the stages generic over their arithmetic, is out of scope (#750,
"Not in scope"); if it is ever wanted, it needs its own issue with a benchmark.

The fixture check above stays the link between the FFT model and the code.

`bit_reverse` alone could be done now, at about the cost of the whole route for the easier half, so it is not
started. It would need three things:
- supply `F64` (any type works, because it only moves values);
- prove the generated loop equals the permutation `FftDft.rev`;
- set up a separate Lake project with Mathlib and Lean `v4.38.0-rc2` for it.

## Other models

The bit layer (#751) has the same kind of check: `testdata/bitstream-model/v1.txt` records writer call sequences
with the bytes `BitWriter` produced, integer streams with the bytes `encode_ints` produced and the residuals of the
predictor it chose, and varints. The Rust test `bit_layer_matches_the_lean_model_fixture` fails unless the current
code reproduces the file; `Morlet/BitstreamModelCheck.lean` fails unless the Lean writer model produces the same
bytes, the Lean reader model decodes each stream to its residuals, and the varint models agree. The file is
rewritten only by the ignored test `write_the_bitstream_model_fixture` with the variable set
(`MORLET_WRITE_BITSTREAM_FIXTURE=1 cargo test -p grizzbit --lib write_the_bitstream_model_fixture -- --ignored`);
the file is integer-only, so every platform reproduces it.

The Grizzbit 1 chunk model (#751, step 2) is checked against the frozen golden chunks instead of a new fixture:
`Morlet/ChunkModelCheck.lean` runs the model's `decode` on every version-2 and version-3 chunk in
`testdata/rawcodec`, with CRC-32C and `Grid::value` (Lean's IEEE `Float`, the index converted with `Int64.toFloat`)
filled in, and fails unless each decodes to its `.f64` samples bit for bit and is rejected after a single-byte
change: one change per tested position (the byte plus 1, modulo 256), at every byte of chunks up to 600 bytes and, in
larger ones, at the first and last 8 bytes and every 97th. The Rust tests
decode the same files to the same samples, so the model and the shipped decoder agree on them. The version-6 model
(#751, step 3) is checked the same way on every version-6 chunk there, with `grid_value` as
`(offset + k as f64 * scale) as f32` in Lean's `Float` and `Float.toFloat32`, and the widening with `Float32.toFloat`;
several of those chunks use LPC streams, so the LPC model is compared with the shipped decoder too. The version-5
model (#751, step 4) decodes every version-5 chunk there with `Grid::value` as in versions 2 and 3; those chunks
cover all four correction modes (none, per sample, table with exceptions, exceptions only), with and without the
offset, several with LPC index streams. The CRC is
computed a byte at a time from a table and compared with the bit-by-bit definition on every chunk.

The codec maps, read-back and envelope models predate these checks and are still related to the Rust code only by
transcription and by the Rust tests. A similar fixture would suit the bit maps and the residual stream next. `bv_decide` proves properties
of the Lean bit maps; it does not compare them with the Rust functions.
