# Formal verification screening

Screened 2026-12-11 against merged main `a8f376429984393d4c88f6feaf5707d59605516d`.
This is a targeted static review of proof harnesses, workflows, contracts and critical
implementation paths. It is not a new proof run, exhaustive code audit or a claim that
the proposed counterexamples are existing bugs. Uncommitted application work was excluded.

## Existing evidence

- **Kani:** 18 `#[kani::proof]` harnesses, all in Grizzbit, all explicitly selected in
  [CI](../.github/workflows/verification.yml); no orphaned harness was found. Seven
  are in `lib.rs`, nine in `g21.rs`, two in `f32k.rs`. No Kani harnesses were found
  in morlet-core, morlet-sqlite, morlet-ffi or the extension. See the
  [dedicated inventory](README.md#kani-proofs-over-the-rust-implementation).
- **Lean:** 21 named mathematical theorems, including arbitrary-length residual
  reconstruction and rational envelope bounds/conditional pruning. These do not
  prove Rust serialization or the implemented floating-point error budget.
- **Anneal:** selected Rust MIR safety receipts for three functions. Returned-value
  correctness and implementation-to-Lean correspondence remain outside that result.
- **Quint/TLC:** finite PostgreSQL append/retry model, negative controls and SQL trace
  replay. One recording, two writers, two chunk positions, one append per transaction;
  it does not cover SQLite, shipping, maintenance or authorization protocols.

Kani should remain the first implementation-level tool for the next small Rust
properties. Do not spend the next milestone reproducing already-covered word maps
in another tool while storage, bounds and numerical composition remain uncovered.

## Highest-value targets

The order below balances consequences of failure and tractability. P1 means a
recommended verification priority, not an identified product-defect severity.

### 1. Codec serialization and newer paths — P1, Kani + Lean

Sources: [`partition_bounds`, `BitWriter`, `BitReader`, `decode_stream`](../crates/grizzbit/src/lib.rs),
[`Lpc::restore` and correction decoding](../crates/grizzbit/src/g21.rs),
[`prefixed`, `decode_body`, `check_runs`](../crates/grizzbit/src/f32k.rs).

Start with `partition_bounds`: for valid production limits, partitions are ordered,
adjacent, nonempty when required, cover exactly `[0,n)`, and never overflow. Next
prove length-prefix cursor arithmetic and fixed-width bit read/write operations,
including widths 0/64, crossing a word boundary, truncated input and padding.
Compose small Rice/escape streams only after those obligations pass.

Existing predictor identities do not verify all specialized restore branches.
Add separate small harnesses for fixed orders 0–4 and LPC kernel orders beyond two,
using an independent scalar reference. For version 6, prove sign/magnitude
reassembly and checked correction reconstruction, including signed zero; the two
existing harnesses establish the map and run validation, not their whole decoder.

**Acceptance:** bounded production-code proofs with explicit bounds and unwinding
checks, plus a Lean composition theorem where useful. A changed partition endpoint,
wrong sign bit or one-bit cursor error must fail a control. Preserve golden bytes.

**Feasibility:** previous whole-bitstream Kani attempts timed out, including symbolic
widths and two-value integer round trips. Split by width/mode and shrink allocation
state first. Do not relabel a timeout as a proof or silently reduce coefficients.

### 2. Floating-point screening and top-m retention — P1, Lean + focused Kani

Sources: [`ScreenQuery::bound`, `moments`, portable/NEON screens, `Screener`](../crates/morlet-core/src/envelope_screen.rs),
[`LagQuery` and envelope conversion](../crates/morlet-core/src/envelope.rs).

The critical implication is: a discarded candidate cannot enter exact top-m,
including ties. The existing rational proof assumes valid score bounds; it does
not establish that the implemented `SLACK = 1e-9` and `KAPPA = 1e-12` contain all
rounding error. Cover float16 decoding, query conversion to float32, accumulation,
mean/variance cancellation, normalization and final bound rounding. Include
near-constant windows, subnormals, and the portable versus NEON FMA paths.

Use Lean for the error argument and bound composition; use small Kani harnesses
for concrete arithmetic/branch cases and candidate-heap/merge behavior, with
explicit finite-input assumptions. Validate SIMD correspondence independently.
Do not require portable and FMA screen scores to be bit-identical: require both
bounds to contain the exact score and preserve the same eligible exact results.

**Acceptance:** a conservative bound tied to shipped constants and supported input
sizes, plus concrete keep/prune/merge correspondence. A too-small bound and changing
`lower <= threshold` to `<` must be detected. HNSW candidate recall stays approximate.

### 3. Exact statistics and roll-ups — P1, Kani + Lean

Source: [`Mag`, `ExactStats`, `CrossStats`](../crates/morlet-core/src/exactstats.rs).

Prove limb carry/borrow, shift alignment, cancellation and round-to-nearest-even
conversion, especially subnormal boundaries and carry into a new exponent. Then
prove merge-order independence for the same validated pieces and sufficient count
capacity, including signed-zero extrema and NaN/infinity flags. This is not a
claim that differently partitioned floating-point input summaries are identical.

The count accumulations and deserialized states need explicit domain contracts:
`ExactStats::merge` currently uses `self.n += other.n`. Establish accepted-state
invariants and behavior at count overflow before claiming arbitrary merge closure.
Do not assume every byte sequence accepted by a structural parser came from a
valid accumulator.

**Acceptance:** small Kani limb/rounding/parser harnesses plus general Lean algebra,
with an independent integer/rational oracle. Wrong tie rounding or dropped carry
must fail. This matters when raw data is compacted and roll-ups become retained evidence.

### 4. Checkpoint and window geometry — P1, Kani + Lean

Source: [`ChunkExtractor::from_checkpoint` and `push`](../crates/morlet-core/src/chunks.rs).

Prove that checkpoint/restore preserves the carry buffer and next window position;
any valid chunk partition produces the same window starts and input sample slices;
no complete window is skipped or emitted twice; rejected offsets do not advance
progress. Include stride larger than window, partial tails, no-extractor mode,
budget limits and offsets near integer bounds.

**Acceptance:** Kani checks the actual indexing and overflow paths; Lean establishes
arbitrary-length window geometry. FFT/extractor numerical equivalence is a separate
obligation, not something inferred from window indices. The append Quint model
currently abstracts this checkpoint to a single end offset.

### 5. SQLite retries, retention and multi-channel captures — P1, Quint + native replay

Sources: [`Store::append_chunks`, `append_capture`, `make_room`, `apply_retention_in`](../crates/morlet-sqlite/src/lib.rs),
[retention planning](../crates/morlet-sqlite/src/retention.rs).

Model actual commit boundaries: reserve-triggered retention can commit before the
subsequent append transaction. Separate intentional maintenance from atomic capture
publication. Check that retries/conflicts cannot unexpectedly delete evidence,
pins and capture groups survive selection, and a failed capture cannot publish only
some channels. Include two connections, disk/space refusal and interrupted resume.

**Acceptance:** a SQLite-specific adapter, not an assumption that the PostgreSQL
append model applies. Declare FULL/NORMAL durability and storage-engine assumptions;
client-disconnect tests do not establish power-loss safety. Add Kani separately for
pure layout, budget and retention arithmetic. Related: [#204](https://github.com/merkhet-io/morletdb/issues/204),
[#688](https://github.com/merkhet-io/morletdb/issues/688).

### 6. Transfers, shipping and provenance — P1, Kani + Quint

Sources: [`decode_frame`, `write_chunks`](../crates/morlet-core/src/transfer.rs),
[`ship_recording`, anchor planning and prefix checks](../tools/ingest/morlet_ship.py).

For frame handling, prove cursor bounds, checked length arithmetic and exact
half-open coverage: no gaps, overlap duplication or wrong-interval acceptance.
Start Kani with fixed small frames and serial copying; codec validity can be an
explicit proved/stubbed dependency, but do not claim end-to-end decoding from that.

For shipping, model destination commits, source growth/revision, anchor publication,
retry and interruption. Completion requires the selected sample prefix and recording
specification/time-axis identity to agree; local progress counters are not durable
completion. Source compaction during transfer must produce explicit failure, not a
successful incomplete copy.

**Acceptance:** finite failure traces replayed against two real databases, with
samples, specification and anchor/version checks after each commit. Source revision
and dropped destination commit are negative controls. Object-store publication is
separate work under [#457](https://github.com/merkhet-io/morletdb/issues/457).

### 7. Time conversion and trigger offsets — P1, Lean + Kani + SQL correspondence

Sources: [`morlet_time_to_samples`, `morlet_sample_utc`, anchor pieces](../extensions/pg_morlet/sql/streams.sql),
[`pretrigger_offset`](../crates/morlet-sqlite/src/captures.rs).

Prove that exact rational conversion selects precisely the samples in `[t0,t1)`,
including negative origins and timestamp differences wider than i64. Prove rounding
and uncertainty rules for pretrigger offsets and monotonicity within an anchor
segment; never interpolate across a declared break or collapse ambiguous mappings.

**Acceptance:** Lean integer/rational specification, Kani for bounded Rust limb and
rounding helpers, and differential SQL/SQLite examples at exact boundary values.
Do not substitute decimal-rate semantics for the SQL float-rate ratio contract.
Related: [#393](https://github.com/merkhet-io/morletdb/issues/393),
[#546](https://github.com/merkhet-io/morletdb/issues/546).

### 8. Retention versus derived coverage — P1, Quint + PostgreSQL replay

Sources: [stream builders, memory operations and `morlet_coverage`](../extensions/pg_morlet/sql/streams.sql),
[maintenance contract](../docs/adr-envelope-maintenance.md).

Model raw, representation and probe progress separately. Interleave builder batches,
compaction, pinned dependencies, retries and rollback. No progress marker may claim
coverage that was not committed or has become unavailable; missing raw evidence
must stay distinguishable from a negative search result.

**Acceptance:** replay against real tables with bounded builder batches and retention,
checking retained dependencies and coverage states. Do not import an unshipped
"append implies searchable" contract; [#159](https://github.com/merkhet-io/morletdb/issues/159)
remains the relevant freshness feature request.

### 9. Authorization and approval transitions — P1, Quint + role-based SQL tests

Sources: [`morlet_enable_row_security`, calibration guards/approval, capture tables](../extensions/pg_morlet/sql/streams.sql),
[access-control contract](../docs/access-control.md).

Model roles, grants, ownership, feature-enablement order and immutable approval
revisions. Visibility of a companion row must follow its actual dependency rules;
a manifest referencing several recordings must not disclose a partly hidden set.
Deletion and reuse of a recording identifier must not revive old evidence references.
Approval must bind the reviewed digest and withstand direct SQL under granted rights.

**Acceptance:** finite state checks plus non-owner SQL replay for both enablement
orders and direct table writes. PostgreSQL RLS/trigger semantics are implementation
assumptions to test, not proved by the model. This complements, not replaces,
[external security review #194](https://github.com/merkhet-io/morletdb/issues/194).

### 10. Native interfaces — P2, focused Kani plus native memory tests

Sources: [`morlet_decode_frame`](../crates/morlet-ffi/src/lib.rs),
[SQLite C interface](../crates/morlet-sqlite/src/ffi.rs).

Check null/length/capacity branches, output bounds, terminators, error-code mapping
and valid handle lifecycle. State alignment, allocation size, lifetime and non-aliasing
preconditions explicitly. `catch_unwind` is not a defense against invalid pointers.
Frame output may be partly written on error by the current contract; do not invent
an unchanged-output guarantee.

**Acceptance:** small Kani harnesses with valid allocated objects and documented
caller obligations, backed by native sanitizer/Miri tests where supported. Do not
claim arbitrary foreign pointers, SQLite internals or platform threading are proved.

## Anneal workstream: expand captured-Rust coverage

Anneal has substantive work in this plan alongside Kani. Start from the
[measured alpha.17 compatibility results](anneal/README.md#measured-coverage),
not an assumption that every Rust target can already be verified.

1. **Functional refinement of admitted integer transforms.** Connect the returned
   values of captured `zigzag`/`unzigzag` to the Lean codec definitions. This adds a
   property beyond their existing fault-freedom receipts. First establish whether
   the pinned tool's specification/profile supports the needed postcondition;
   if it does not, record the blocker rather than claiming refinement.
2. **Profile v2 predictor and checked arithmetic.** `predict` and checked-overflow
   transforms have already captured as Profile v2, but the current Profile v1 proof
   cannot discharge them. Develop a separate specification/proof with explicit
   input domains and caller obligations before adding them to required coverage.
3. **Small additional production helpers.** Probe codec partition/coefficient
   arithmetic first, then checkpoint offset calculations and exact-statistics
   carry/borrow/shift helpers. Invalid domains may require caller preconditions;
   preserve the production source and verify those preconditions at call sites.
   Allocation, slices and loops are feasibility questions, not admitted coverage.
4. **Parser capture blockers.** `get_varint` currently fails capture on the shared
   string-reference error representation; floating-point maps hit unsupported
   calls. Track these as tool compatibility work. Do not remove errors, replace
   production bodies or weaken receipt checks to obtain a passing demonstration.

For every candidate distinguish capture failure, capture-only success, verified
safety and verified functional correctness. Require native Linux, the pinned
compiler/configuration, untainted source-bound receipts, and a negative control
that fails for the intended violated property. Unsupported capture and timeouts
must not count as detected program faults.

Promote a target from the existing non-gating exploratory job only after it has a
reproducible proof and the receipt gate covers it. Keep Kani's implementation
harnesses as an independent baseline. Anneal may complement them, but no current
measurement establishes that it solves the codec cases where Kani timed out.

## Proof maintenance and execution order

The [formal map](README.md) and [codec inventory](../docs/verification.md) now
document all 18 Kani harnesses, including the two in `f32k.rs`.
All 18 source harnesses currently match the workflow's selected list, but there is
no automatic set-equality check to keep them synchronized. Add a manifest check
that fails on missing, renamed or newly unselected harnesses. Include proof-affecting
workspace configuration/dependency changes in CI triggers; the current Verification
pull-request filter does not include root `Cargo.toml`, `Cargo.lock` or toolchain files.

Recommended implementation sequence:

1. Small Kani batch: partition bounds, length-prefix arithmetic, fixed-width bit
   operations, and independent tests of the proof gate. Keep all existing harnesses.
   Alongside this, establish Anneal functional-refinement feasibility for the
   already admitted transforms, then tackle the Profile v2 predictor obligation.
2. Kani checkpoint geometry and exact-statistics limb/rounding lemmas; develop the
   floating-point envelope bound proof separately because it needs more numerical work.
3. Extend Quint with SQLite capture/retention and two-database shipping adapters.
4. Add derived-coverage and authorization transition models, tied to native SQL tests.

Every proof should name its production entry point, input domain, bounds, assumptions,
compiler/tool pin and negative control. Do not prove only a rewritten helper while
leaving its call-site preconditions unchecked. Keep fuzzing, golden fixtures and
cross-platform tests: they cover implementation surfaces beyond the current proofs.

Kani offers experimental [function contracts](https://model-checking.github.io/kani/reference/experimental/contracts.html)
and [loop contracts](https://model-checking.github.io/kani/reference/experimental/loop-contracts.html)
for composition and inductive loop arguments. Evaluate them on a separate pinned
tool experiment before relying on them to remove current bounds; current upstream
documentation is not evidence that every feature works in this repository's 0.68.0 pin.
