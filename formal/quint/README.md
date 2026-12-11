# Append recovery: Quint, TLC and PostgreSQL replay

This checks the raw append protocol at transaction boundaries. It complements the
[Lean mathematical proofs](../lean/README.md) and [Anneal Rust safety checks](../anneal/README.md).
There are no runtime, schema, persisted-format or migration changes.

## Run

Requirements: Node 22, Python 3, Java 21, and `psycopg` for PostgreSQL replay.
Quint **0.35.0** and its npm dependency graph are pinned. The checker uses the
TLC bundled with **Apalache 0.62.4**; Quint downloads that release on first use.

```sh
npm ci --prefix formal/quint
python3 -m unittest discover -s formal/quint -p 'test_*.py'
python3 formal/quint/check.py
# Install this checkout's pg_morlet into a disposable database first.
python3 formal/quint/replay.py --dsn 'host=localhost port=28817 dbname=postgres user=runner'
```

The first command sequence typechecks, exhaustively checks the finite model,
requires counterexamples from four deliberately broken models, then generates
100 reproducible 60-transition ITF traces (TypeScript simulator, seed 42).
Missing dependencies, checker failures, missing traces and missing replay coverage
fail the run. `--traces-only` regenerates traces without invoking Java/TLC.
Generated traces and checker working files are ignored, not committed.

The [model workflow](../../.github/workflows/quint.yml) runs TLC and negative controls
on every pull request and main push. The existing required
[PG17 without-pgvector job](../../.github/workflows/rust.yml) regenerates and replays
traces on pull requests after installing the current extension. Its existing
PostgreSQL gate propagates failures. Enforcing the additional model workflow as a
required status check is a repository branch-protection setting, outside these files.

## Checked contract and source correspondence

Reviewed against `1993f0b8c6eecb5665cf153be06c8126c1d7cada`, SQL 0.3.22.
The model is handwritten; source correspondence is tested, not formally proved.

| Model action/property | Implementation / contract |
|---|---|
| `request`, `execute` | [`morlet_append_chunk`](../../extensions/pg_morlet/sql/streams.sql): lock the recording row before checking replay and checkpoint |
| New append | [`ChunkExtractor::push`](../../crates/morlet-core/src/chunks.rs): contiguous start and window extraction; [`morlet_append_chunk`](../../extensions/pg_morlet/sql/streams.sql): insert chunk and update checkpoint in the caller's transaction |
| Replay versus conflict | SQL compares `morlet_float8_le_bytes`, including the sign of zero |
| `commit` | PostgreSQL publishes chunk and checkpoint together; `checkpointExact`, `prefixPreserved`, `onlyCommitWrites` |
| `rollback`, `crash` | Roll back or close an uncommitted connection; committed state is unchanged |
| Failed statement | Error aborts the transaction and releases locks; client cleanup can interleave with another writer |
| `loseReply`, `acknowledge` | Commit precedes acknowledgement; lost acknowledgement permits an identical retry; `acknowledgedDurable`, `replayNoop` |
| `oneTransaction` | At most one successful append transaction owns this recording's lock |
| `outcomeCorrect` | New/replay/conflict/gap classification agrees with the committed prefix |

A successful function return **inside** a transaction is not an acknowledgement
of durable commit. `loseReply` tests the uncertain-outcome retry by closing an
already committed connection; it does not inject a network failure into COMMIT.

The finite universe is **one recording, two writers, two chunk positions and two
payloads**. Each chunk has two samples. Payloads are `[+0.0, 1.0]` and `[-0.0, 1.0]`.
Model offsets count chunks; the adapter multiplies them by two for SQL sample offsets.
One append statement is allowed per transaction. TLC explores all reachable states
and schedules within that universe, including cycles, rather than a fixed depth.
No claim is made for arbitrary numbers of writers/chunks or arbitrary transactions.

The SQL adapter uses separate READ COMMITTED writer connections and an autocommit
observer. After every model step it compares the committed checkpoint, chunk offsets,
counts, decoded sample bits and `morlet_read_interval` bits. It checks function return
values and rejects unexpected SQL errors. It requires coverage of every action and
result class, including retry after a lost acknowledgement. Five additional tests
observe the actual recording-row lock wait using `pg_blocking_pids`, then release the
first writer by commit or rollback and check the waiter's outcome:

- commit followed by identical retry, conflicting retry, or contiguous next append;
- rollback followed by replacement at offset zero or rejection of a gap.

Two additional deterministic cases leave a conflict/gap writer in PostgreSQL's
`INERROR` state while another writer appends and commits. This checks that abort
released the lock before explicit client cleanup. Only the model's rollback/crash
step resets that failed client; immediately rolling it back in the error handler
would erase the interleaving being tested.

## Evidence

Local run on 2026-12-11, native macOS arm64, current checkout's extension, PostgreSQL
17.11, Node 25.9.0, Java 26.0.1 (CI uses Node 22 / Java 21 / PostgreSQL 17.12):

- TLC: **13,955 distinct states**, 160,393 generated states, queue exhausted,
  no safety violation. TLC uses state fingerprints; this is model checking,
  not a Lean proof certificate.
- All four negative controls produced invariant counterexamples: checkpoint drift,
  publication before commit, acknowledgement before durability, accepted conflict.
  Parse errors, timeouts and tool failures do not count as successful controls.
- PostgreSQL: **100 traces / 6,000 transitions**, all states matched;
  413 commits, 834 rollbacks, 924 disconnects before commit/after error,
  207 lost acknowledgements and 198 subsequent retries observed.
- All five actual concurrent lock-wait cases passed, including signed-zero conflict.
- Both failed-writer interleavings passed without early client rollback; the trace-count
  regression rejects successful generator processes that emit zero or 99 traces,
  including when stale output was present before generation.

No product defect was found in this finite append workload. This does not establish
server crash recovery, power-loss durability, WAL correctness, liveness/fairness,
serializable isolation, SAVEPOINT behavior, multiple appends per transaction,
RLS/roles, ingest holds, capture immutability, retention, search representation
freshness, arbitrary chunk lengths, codec correctness or malformed input handling.
Those require their own models and implementation checks. PostgreSQL transaction
atomicity and the storage engine are assumptions of this model.

## Why Quint and TLC

Quint supplies an executable state-machine specification and trace generation;
TLC supplies exhaustive finite-state exploration through Quint's TLA+ translation.
There is no second handwritten TLA+ model to keep synchronized. See the upstream
[model checker](https://quint.sh/docs/model-checkers) and
[model-based testing](https://quint.sh/docs/model-based-testing) documentation.
Neither tool replaces Lean for unbounded mathematical theorems or Rust-level
verification of the codec and envelope implementation.
