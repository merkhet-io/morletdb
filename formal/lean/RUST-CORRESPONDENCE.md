# How the Lean models relate to the Rust code (issue #740)

The Lean proofs in this directory are about models written by hand from the Rust code. A proof says nothing
about the Rust function if its model differs from it: an index, a loop bound, an order of operations. This note
compares three ways to close that gap, starting with the FFT (`morlet_core::envelope::fft`, #737/#738). It
records what was chosen and why.

## Options

| | What it establishes | What it trusts | Cost for the FFT | Maintenance |
|---|---|---|---|---|
| **1. Differential test of the model** (chosen now) | On the fixture inputs, the Lean model and the shipped Rust function produce the same output bits. | The test inputs; Lean's `Float` and Rust's `f64` both being IEEE binary64 without fused operations. | Small: one Rust test, one Lean file, one fixture. | Low: the Rust test fails if `fft` changes, and the fixture is then rewritten deliberately. |
| **2. Translate the Rust code into Lean, then prove it refines the model** ([Aeneas](https://github.com/AeneasVerif/aeneas) via Charon; [hax](https://github.com/cryspen/hax), whose Lean route now goes through Aeneas) | For **all** inputs, the translated function equals the model. | The translator (Charon/Aeneas semantics of the Rust subset) and Lean. | Large. `fft` needs refactoring first: Aeneas does not support interior mutability (the `thread_local!` `RefCell` twiddle cache) or closures (`.map(...)` in `twiddles`), and its support for nested loops is limited, while the FFT has three. A kernel taking the table as an argument, with loops moved into separate functions, might translate. Then each loop needs its own specification and proof. | High: a second toolchain, its pinned Lean version (reports mention drift between tools), and proofs that break when the Rust changes shape. |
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
inputs cannot be covered by tests. A first experiment would be to extract a cache-free `fft_with_table`, with
each loop in its own function, and see what Charon and Aeneas accept.

## Other models

The bit layer (#751) has the same kind of check: `testdata/bitstream-model/v1.txt` records writer call sequences
with the bytes `BitWriter` produced, integer streams with the bytes `encode_ints` produced and the residuals of the
predictor it chose, and varints. The Rust test `bit_layer_matches_the_lean_model_fixture` fails unless the current
code reproduces the file; `Morlet/BitstreamModelCheck.lean` fails unless the Lean writer model produces the same
bytes, the Lean reader model decodes each stream to its residuals, and the varint models agree. The file is
rewritten only by the ignored test `write_the_bitstream_model_fixture` with the variable set
(`MORLET_WRITE_BITSTREAM_FIXTURE=1 cargo test -p grizzbit --lib write_the_bitstream_model_fixture -- --ignored`);
the file is integer-only, so every platform reproduces it.

The codec maps, read-back and envelope models predate these checks and are still related to the Rust code only by
transcription and by the Rust tests. A similar fixture would suit the bit maps and the residual stream next. `bv_decide` proves properties
of the Lean bit maps; it does not compare them with the Rust functions.
