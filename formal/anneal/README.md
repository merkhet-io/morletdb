# Anneal proofs of captured Rust

This project uses [Google Anneal](https://github.com/google/anneal) **0.2.0-alpha.17**
to capture the unchanged `grizzbit` sources and check Lean proofs against that MIR.
It complements [the mathematical models](../lean/README.md); it does not yet prove
that the Rust outputs equal those models.

## Contract and scope

`Spec.lean` requires fault freedom for **every well-typed argument**, with no
caller precondition. `Proof.lean` proves the generated `Expected.claim`, including
Anneal's body-admission obligations, using its kernel-checked abstract interpreter.
This establishes absence of modeled undefined/unsupported faults. It does **not**
establish the returned value, bijectivity, termination, or a serialized round trip.
There are no `sorry` placeholders or additional axioms in these proof files.

The requests select `zigzag`, `unzigzag`, and `g21::precision_for` independently from the real crate.
Source files are neither extracted nor rewritten. Source, scope, compilation
configuration, and proof inputs are bound into Anneal's receipts.

Configuration: x86-64 Linux, Rust edition 2021, panic unwind, overflow checks off
(matching the workspace's release overflow setting). Anneal captures with its
own pinned `nightly-2026-05-31`, not the shipping Rust 1.99.0 compiler. This is a
proof of captured MIR under that configuration, not the deployed binary.

The `*-checked.json` requests preserve the separate checked-overflow experiment.
They select Profile v2 and are **not proved** by this Profile v1 specification.
Do not treat their expected type mismatch as a codec bug or a passing check.

## Reproduce

Use native x86-64 Linux (CI uses Ubuntu 24.04):

```sh
cargo install --locked cargo-anneal@0.2.0-alpha.17
cargo anneal setup --clear-old
mkdir -p /tmp/morlet-anneal-results
for unit in zigzag unzigzag precision_for; do
  cargo anneal verify --request "formal/anneal/$unit.json" \
    --artifacts "/tmp/morlet-anneal-results/$unit" \
    --receipt-out "/tmp/morlet-anneal-results/$unit.json" \
    --lean-memory-mb 4096
done
python3 formal/anneal/check_receipts.py /tmp/morlet-anneal-results
```

Artifact destinations must not already exist. Keep setup and verification under
the same user/cache. Setup verifies the toolchain archive digest pinned by the
published CLI. CI uploads required receipts, captured MIR, and mutation diagnostics as `anneal-receipts`.
Exploratory runs have a separate non-gating job and the artifact
`anneal-exploratory-capture-not-proof-coverage`. Inspect both
the exit status and receipt: selected-unit verification is not whole-crate
verification, and tainted runs must not count as a clean pass.

`python3 formal/anneal/probe.py /tmp/morlet-anneal-probes` records exploratory
capture attempts for floating-point maps, prediction, varint decoding, LPC
precision selection, and checked-overflow transforms. It deliberately does not
fail on an unsupported target. Its summary is **not a proof-coverage gate**;
the required verification job runs independently and fails on any error.
The receipt gate checks canonical request paths/configuration and matches the Rust
and authored Lean digests against the current checkout. Retained request artifacts
are required, so receipts from redirected inputs or older source/proof revisions
cannot pass this gate.

`check_negative.py` makes temporary copies with division-by-zero faults in the two
integer transforms and requires proof rejection. Compiler errors, unsupported
capture, resource limits, and tool failures do not count as successful rejection.

## Measured coverage

Native Linux run [48593281162](https://github.com/merkhet-io/morletdb/actions/runs/48593281162)
checked these unchanged sources on 2026-12-10:

| Target | Result with Anneal alpha.17 |
|---|---|
| `zigzag`, `unzigzag`, `g21::precision_for` | `selected_unit_verified`; fault freedom for all well-typed inputs, no taint or spec warnings; proof dependency audit lists only `propext`. |
| Checked-overflow `zigzag`, `unzigzag` | Captured as Profile v2; this Profile v1 specification cannot apply. |
| `predict` | Captured as Profile v2; a separate specification/proof is needed. |
| `ordered_bits` | Capture rejects `core::f64::to_bits`. |
| `float_from_ordered` | Capture rejects `i64::wrapping_neg` (the first reported unsupported call). |
| `get_varint` | Capture rejects `CodecError`'s shared string-reference field in its owned-data representation. |

Capture acceptance alone establishes no correctness property. These failures are
verifier compatibility results, not evidence that the corresponding Rust is wrong.

On an Apple Silicon host, an x86-64 Docker run was rejected during capture because
`/run/rosetta/rosetta` is outside Anneal's admitted executable mappings. No
integrity or sandbox bypass was used; native Linux is required for these runs.

## Trust and next obligations

Anneal is alpha software with an unaudited trusted computing base. Its compiler
capture, MIR semantics, source/configuration binding, Lean kernel, and host remain
trust assumptions. Its Profile v1 correspondence does not extend automatically
to experimental Profile v2. See the pinned
[alpha documentation](https://github.com/google/anneal/blob/anneal-v0.2.0-alpha.17/docs/alpha.md).

The next substantive step is a functional refinement proof connecting the Rust
integer transforms to `Morlet.Codec`, followed by predictor and bit-reader/writer
contracts. Float operations, allocations, slices, and parser loops need separate
capture support and proof obligations. A successful safety proof here does not
discharge any of those gaps or replace the existing Kani, golden, and fuzz checks.

Contract review: the format's lossless integer coding and the existing arbitrary-
input Kani bijection harness motivate admitting every scalar input. Fault freedom
is one necessary clause, exercised by those callers; their stronger returned-value
requirement remains explicitly unproved here. There are no forbidden well-typed
inputs for a precondition rejection test.
