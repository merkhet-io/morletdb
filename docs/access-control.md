# Access control

pg_morlet's functions run as `SECURITY INVOKER`: every read, search and write uses the
caller's privileges and row-level security (RLS). That is necessary but not sufficient.

## The gap `morlet_enable_row_security` closes

A collection is several caller-owned tables:
- the recordings table `<c>`;
- raw chunks `<c>_chunks`, feature segments `<c>_segments`, envelopes `<c>_envelopes`;
- probe vectors `<c>_probes_<w>`, context tables `<c>_ctx*`, labels `<c>_labels`,
  acquisition tables `<c>_acq*`, roll-ups `<c>_rollups`, and the episodic-memory tables `<c>_episodes`,
  `<c>_ledger`, `<c>_kept_summaries` and `<c>_memory_runs`, and time anchors `<c>_time_anchors` (SQL 0.3.13).

To search, a role needs `SELECT` on the companion tables it reads, and that grant also lets it
query them **directly**. RLS on the recordings table alone therefore protects the functions'
results, but not the data. Measured with two tenants before this change: a tenant restricted
by RLS to its own recordings could read and decode another tenant's raw chunks, envelopes and
probe vectors with plain `SELECT`s, while every search function correctly returned only its own
recordings.

```sql
ALTER TABLE signals ENABLE ROW LEVEL SECURITY;               -- your policies, e.g. per tenant
CREATE POLICY own ON signals FOR SELECT TO analyst_a USING (metadata->>'tenant' = 'a');
SELECT morlet_enable_row_security('signals');                 -- every companion table follows
```

- **What the helper does:** enables RLS on every companion table and adds the policy
  `morlet_follows_recording`. A row is visible and writable only if its recording is visible
  to the caller in the recordings table, so the recordings table's own policies decide
  everything.
- **Exceptions to the recording rule:**
  - context values follow their context segment;
  - an acquisition is visible through any of its visible channels, and to the transaction that
    created it until its first channel is added. Inserting an acquisition is allowed, because its
    channels can only be added after it exists;
  - a channel can join an acquisition only if the caller can see both the channel's recording and
    the acquisition. A recording cannot be attached to another tenant's acquisition by naming its
    ID (the foreign key alone is not an authorization check). Add an acquisition's first channel in
    the transaction that creates it; afterwards only roles that see one of its channels can add more.
- **Triggered captures (SQL 0.3.21, #688):** a capture row `<c>_captures` follows its acquisition (a visible
  channel). A series `<c>_capture_series` is visible to the role that created it (`created_by`, set by the
  database) and to roles that see one of its captures. A setup `<c>_capture_setups` is visible through a visible
  capture that uses it; inserting one is allowed because its fingerprint is checked against its content, so a
  tenant can store a setup another tenant already stored without seeing it. Writers under a policy that reads
  recording metadata pass that key in `morlet_append_capture`'s `metadata`. Grant writers `SELECT`, `INSERT` and
  `UPDATE` as for acquisitions, plus `SELECT` and `INSERT` on the three capture tables
  ([triggered captures](triggered-captures.md#what-sql-0321-implements)). The indicator cache
  `<c>_cap_indicators` (#699) follows its recording, like envelopes. `SELECT` lets a role use cached
  indicators; `INSERT` lets it add the missing ones (without it, it computes what is not cached yet). It is derived
  data, trusted like envelopes and segments, so grant `INSERT` on it only to roles you would let build envelopes.
- **Episodic memory (#438):** episodes, ledger rows and kept summaries follow their recording like the other
  companion tables. A memory run has no recording of its own and may span several, so a run is visible to the
  role that started it (`started_by`, set by the database; a role cannot start a run in another role's name).
  A tenant sees its own ledger rows of an administrator's run, not the run itself. Collections already under the
  helper before SQL 0.3.10 get this from `ALTER EXTENSION pg_morlet UPDATE`, which calls the helper again for each
  of them (it adds `started_by` to an existing runs table; an update by a role that cannot alter one of the tables
  fails and rolls back). Calling the helper again by hand does the same.
- **Later tables:** the helper is idempotent. Once used, enabling envelopes, probe search,
  context or acquisitions later applies it to the new table automatically.
- **Status:** `morlet_row_security_enabled(collection)` reports whether it has been applied.

## Roles

| Role | Grants | Notes |
|---|---|---|
| Analyst (read, search) | `USAGE` on the schema; `SELECT` on the recordings table and the companion tables it searches | Sees only recordings its RLS policies allow, in tables and in results |
| Ingester | as analyst, plus `INSERT` on recordings and chunks, `UPDATE` on recordings (checkpoint) | Appends only to recordings it can see |
| Representation worker (in-database or external) | `SELECT` on recordings and chunks; `INSERT` on envelopes and probe tables | `WITH CHECK` rejects rows for recordings it cannot see |
| Owner / administrator | owns the tables | Owners bypass RLS unless `FORCE ROW LEVEL SECURITY` is set |

Tested: analyst reads and searches, worker inserts for hidden recordings (rejected), attaching a
recording to another tenant's acquisition (rejected, through the function and by direct `INSERT`
or `UPDATE`), and roles without grants (`permission denied`). The ingester's grants are derived from the statements the
append functions run and are not yet covered by a test.

## The worker write path

An external worker (evaluation CW1) needs `INSERT` on the envelope table. The policy limits it
to recordings it can see, but **cannot check that the envelope bytes are correct**: a worker
with `INSERT` can store a wrong envelope for a visible recording, which would change search
results without touching raw data.

Treat the worker role as trusted for the recordings it serves. To audit its output, recompute
a sample of windows in the database and compare:

```sql
SELECT count(*) FILTER (WHERE e.envelope <> morlet_envelope_encode(i.samples)) AS mismatches
FROM signals_envelopes e TABLESAMPLE SYSTEM (1),
     LATERAL morlet_read_interval('signals', e.recording_id, e.start_sample, e.start_sample + e.window_size) i;
```

## Cost (measured)

The confirmation database had 234,622 windows in 59 recordings. A non-owner role ran 20
queries, each once to warm up and once timed:

| Search | No policies | With `morlet_enable_row_security` |
|---|---|---|
| Exact, unfiltered (p50) | 946 ms | 995 ms |
| Exact, one station-day (p50) | 53 ms | 54 ms |
| Probe search, unfiltered (p95) | 40 ms | 46 ms |

The policies compare each row's `recording_id` against the array of visible recordings,
computed once per query. A first version used a correlated `EXISTS`; PostgreSQL could then not
run the exact scan in parallel, and the scan took 2,821 ms. The array comparison is linear in
the number of visible recordings, and collections with thousands of recordings have not been
measured.

## Limits

- **Encoded reads send whole chunks.** `morlet_read_interval_encoded` (compressed transfer) sends the first and
  last chunk of the interval whole, so the client receives up to 32,767 samples of the same recording on either
  side of the requested interval and cuts them off itself. Visibility is per recording, and a role that may read
  the recording may read all of its samples, so this reveals nothing it could not read anyway; it would matter
  only if visibility became finer than a recording.
- **Not a security proof.** These are tested paths (direct reads of every companion table,
  search results, writes for hidden recordings, hidden recordings as query sources, roles
  without grants), not a formal argument.
- **Existence of identifiers.** Foreign-key checks bypass RLS. A tenant inserting a row with
  another tenant's `recording_id` gets a policy violation rather than a foreign-key error, so
  the existence of that identifier is not revealed. Constraint violations elsewhere may still
  reveal that an identifier exists.
- **Collection-level metadata.** Catalog information is visible to every role with schema
  access, as usual in PostgreSQL: table names and the window sizes encoded in probe-table
  names.

## Diagnostic calibration sets (SQL 0.3.17)

The optional `_calibration_sets` table follows all referenced recordings: a partially visible manifest is entirely
hidden. From SQL 0.3.18 it also stays hidden once a member recording was deleted, even after a new recording takes
the same ID: the `_calibration_refs` table records each revision's recordings, and readers need SELECT on it. Both
enablement orders are supported. Approval additionally requires a configured reviewer role and is guarded
against direct SQL edits. See [calibration sets](calibration-sets.md) for grants, snapshot semantics and the limitations
of captured annotations and trusted table owners.
