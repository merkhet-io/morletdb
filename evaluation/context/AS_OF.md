# Which history was available at a decision?

Use this control for a retrospective claim about a detector running online at the
**end of a query segment**. Freeze the population rules, time source, uncertainty
bounds, evidence source and treatment of exclusions before looking at outcomes.
Historical studies retain their original protocols and results.

## Two times to check

1. **Sample time.** A history segment must have finished by the query start.
   At 1 kHz, a 512-sample cut starting at the acquisition origin can precede
   a query starting at +512 ms. Shift the cut by +1 ns and the cut overlaps the
   query. The [context comparison](../../docs/context-workflow.md) with
   `before_only => true` admits both cuts from other recordings because both
   started earlier. Its existing same-recording overlap exclusion still applies.
2. **Information availability.** Choose the decision instant `D` on a common UTC
   clock. The query must have finished by `D`. The reader must have been able to
   observe the inputs by `D`, including raw samples, acquisition membership and
   offsets, applicable interpretation, context revisions, labels and retractions.
   Apply the same rule to the query, pooled statistics, calibration and feature
   selection. Keep later outcome labels separate for scoring.

For fixed-rate acquisition channels, use the integer ratio `num / den` from
`morlet_rate_ratio`. The boundary at sample `n` is at
`origin_ns + offset_ns + n * 10^9 * den / num`. Use the exclusive end index.
Include clock uncertainty in the conservative direction. Require
`history_end + history_uncertainty <= query_start - query_uncertainty` and
`query_end + query_uncertainty <= D`. Keep fractional nanoseconds through both
comparisons. The reference code covers a constant channel offset and rate.
Recordings with clock steps or changing drift need separately validated time
bounds. Missing origins, unknown uncertainty or unverified availability leave
the decision unevaluable.

## Evidence needed to replay a decision

Capture a consistent view under the decision role at decision time. For a live
control, read all inputs in one read-only repeatable-read transaction. The first
query takes the snapshot. For later reproduction, retain its materialized inputs
and active state under an immutable snapshot ID, or reconstruct that state from
an independently recorded, complete commit-ordered log through the decision.
Record the cutoff and visibility order for ties. An input committed after the
snapshot stays out even if its timestamp equals the cutoff. Record the role,
collection and recording identities, time mapping, segmentation spec, value
representation and active annotation revisions with the snapshot.

A transaction started today sees today's revisions. PostgreSQL `now()` stamps
a row at transaction start, which can precede visibility by another transaction.
A label's `retracted` flag can change in place. A context revision can invalidate
an earlier segment. Filtering today's rows by `created_at` or `recorded_at`
cannot restore earlier state. A snapshot identifier alone cannot restore it
either. Without sufficient evidence, report a retrospective comparison using
the current annotations and make no online claim.

## Applying the control

[as_of.py](as_of.py) implements the timing check for one collection in a
verified snapshot. Supply integer nanoseconds. Set `available_ns` to an upper
bound on when all inputs for that row were known, including their recorded-at
times and committed visibility. A complete snapshot observed at `D` can use
`D` for inputs already recorded and visible by then. The code checks the
declared snapshot ID and timestamps. The evaluator must establish the
provenance and completeness of the snapshot.

Build candidates under the study's compatibility, context, occurrence, label
and overlap rules. Apply `history_ids` to each population, including the pooled
spread population, **before** fitting, ranking or aggregating. Preserve
candidate budgets and the existing insufficient-history rule. Filtering after
calling `morlet_compare_to_history` would leave excluded rows in its statistics.
Report the decision count, reasons for unevaluable decisions, eligible IDs and
counts, and the snapshot and decision time for each replay.

Run the [synthetic controls](test_as_of.py) from the repository root with
`MORLET_DSN` pointing to a disposable database with pg_morlet installed and
psycopg available.

```sh
python -m unittest discover -s evaluation/context -p 'test_as_of.py' -v
```

Without a DSN the two-session test skips. It holds a reader snapshot while a
writer commits an earlier-dated label, retracts another, revises context and
adds a late recording. The two snapshots have the same history count with
different members. These are engineering checks, with no evaluation on held-out
data and no change to the SQL API.
