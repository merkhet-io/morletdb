# Verification map

MorletDB's verification uses different tools for different contracts. Passing one
layer does not establish correctness of the whole database. Each directory records
its assumptions, checked source correspondence, reproducible commands and limitations.

| Layer | Current evidence | Next useful extension |
|---|---|---|
| [Kani](../docs/verification.md) | 18 harnesses over actual Grizzbit Rust: word maps, varints, predictor/correction arithmetic and bounded format checks | Partition arithmetic, bitstream/parser composition, wider LPC and float32 format coverage |
| [Lean](lean/README.md) | Mathematical codec word transforms, residual streams and rational envelope bounds | Serialized bitstream round trip, parser bounds, then IEEE floating-point correspondence for pruning bounds |
| [Anneal](anneal/README.md) | Safety checks on selected actual Rust MIR, with failing controls | More supported codec leaf functions; functional postconditions when supported, separate from safety |
| [Quint + TLC + SQL replay](quint/README.md) | Finite append/retry transaction safety, failure schedules, sample-exact PostgreSQL replay | Shipping checkpoints and publication, then retention/builders and authorization transitions |

Prioritize the following protocol models separately, with actual implementation
trace adapters and negative controls as for append:

1. **Transfers and shipping** (`tools/ingest/morlet_ship.py`, core transfer frames):
   destination commit before cursor advance; retry preserves recording specification,
   provenance and sample bits; interruption cannot report completion early.
2. **Raw / representation / probe progress** (stream builders and maintenance ADR):
   no published completeness beyond committed coverage, bounded work resumable;
   [issue #159](https://github.com/merkhet-io/morletdb/issues/159) remains open.
3. **Retention versus builders** (stream retention and dependent representations):
   no removal of retained dependencies, no stale completion after compaction,
   unavailable evidence distinguishable from a negative search result.
4. **Approval and access transitions** (policies and companion tables):
   grants, feature-enablement order and approval cannot bypass authorization;
   replay with non-owner roles and direct SQL, not just SDK calls.

These are follow-up targets, not claims of existing proof coverage. Unbounded
arithmetic belongs in Lean; Rust memory/arithmetic safety and implementation
contracts belong in implementation-level tools; concurrency and failure protocols
fit Quint/TLA+. An implementation refinement proof remains a separate goal.

## Kani: proofs over the Rust implementation

Kani is a separate, established verification layer, not replaced by Lean or Anneal.
Its harnesses live beside the production Rust under `#[cfg(kani)]`, rather than in
this directory. The [Verification workflow](../.github/workflows/verification.yml)
pins **Kani 0.68.0** and explicitly selects **18 harnesses**:

| Source | Harnesses | Current coverage |
|---|---:|---|
| [`grizzbit/src/lib.rs`](../crates/grizzbit/src/lib.rs) | 7 | f64 word-map bijection/order, zigzag bijection, varint round trip and bounded reader totality, predictor inverse and bit-exact correction identity |
| [`grizzbit/src/g21.rs`](../crates/grizzbit/src/g21.rs) | 9 | Version-5 flags/kind/checksum checks, exception positions, candidate selection, LPC coefficient sign extension and bounded prediction/restoration |
| [`grizzbit/src/f32k.rs`](../crates/grizzbit/src/f32k.rs) | 2 | f32 word-map bijection and bounded sign-run validation |

Word identities quantify over all bit patterns in their stated domains. Sequence
proofs have explicit bounds: the varint reader covers at most 11 bytes, exception
positions three gaps, sign runs four entries, and LPC proofs use order two. The
nine-value LPC kernel harness additionally restricts coefficients to `[-4, 4)`.
These are not a proof of every serialized chunk round trip or every optimized LPC order.

With the pinned Kani installation, run an individual implementation proof with:

```sh
cd crates/grizzbit
cargo kani --harness varint_roundtrips
```

The workflow lists the full selected suite and runs it on relevant pull requests,
nightly, and by manual dispatch. The [codec verification document](../docs/verification.md)
records assumptions, historical timings and unsuccessful larger proof attempts.

Use Kani first for bounded Rust safety and functional properties; Lean for general
mathematical arguments; Quint/TLC plus database replay for concurrent protocols;
and Anneal for its currently supported Rust MIR safety proofs. Neither a model
proof nor a no-panic proof alone establishes the complete database contract.

See the [codebase screening and prioritized targets](verification-gaps.md) for the
next implementation properties, protocol models, and proof-maintenance gaps.

The report also defines a dedicated [Anneal workstream](verification-gaps.md#anneal-workstream-expand-captured-rust-coverage):
functional refinement of already admitted integer transforms, Profile v2 predictor
proofs, additional arithmetic helpers and parser capture blockers. These are
proposed obligations, not additions to the current three-function proof coverage.
