# Verification map

MorletDB's verification uses different tools for different contracts. Passing one
layer does not establish correctness of the whole database. Each directory records
its assumptions, checked source correspondence, reproducible commands and limitations.

| Layer | Current evidence | Next useful extension |
|---|---|---|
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
