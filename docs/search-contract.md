# Envelope search contract

What envelope search guarantees, for the exact and the probe path, as of SQL 0.3.1. Items
marked *(tested)* have a regression test in `extensions/pg_morlet/src/lib.rs`; the others
follow from the implementation, or have been measured in an evaluation but have no test.

## Functions

| Function | Candidates | Returned distances |
|---|---|---|
| `morlet_search_similar(collection, recording, start, end, ...)` | the probe path below when probe search is enabled for the window size, otherwise the exhaustive path | exact |
| `morlet_search_envelope_interval(collection, recording, start, end, ...)` | every eligible stored window (exhaustive) | exact |
| `morlet_search_envelopes(collection, samples, rate, channel, unit, ...)` | every eligible stored window (exhaustive) | exact |
| `morlet_search_envelope_probes(collection, recording, start, end, ...)` | routed: exhaustive when at most `exact_threshold` windows are eligible or the filter is selective (see Routing below; #717), otherwise the union of shifted inner-product probes (lags −L…L at step `probe_step`: 13 at 4096-sample windows, 7 at 2048) × `per_probe` from the HNSW index | exact for every returned row |

The probe path is **approximate in which windows it considers**, never in the distances it
reports. Its recall@10 against the exhaustive search was 0.977–1.0 at five filter levels on
held-out seismic data (evaluations BL1-C, SS3); individual queries reached as low as 0.6.

## Distance

`d = 1 − max over |lag| ≤ L of (1/n) Σ q[t+lag]·g[t]`. This is a biased cross-correlation of
z-scored envelopes (representation `xc-envelope-f16-v1`).
- The query envelope is computed at full precision. Stored envelopes are decoded from float16
  and z-scored again.
- `L = floor(max_lag_fraction × n)`; the default 0.075 gives ±30 at 4096-sample windows.
- Values fall in about [0, 2]: 0 is a perfect match at some allowed shift. It is not a metric.
- Distances are comparable only within one window size and one representation version.

The v1 smoother treats missing samples at the window boundary as zero and keeps every tenth output.
For a nearly flat envelope the edges can dominate the normalized score. Modulation above the new Nyquist
frequency can also fold into lower frequencies. Check window offsets and the original waveform before
interpreting the lag or diagnosing a match. See the [synthetic controls](../evaluation/numerical_review/RESULTS.md).

## What "exact" means here (#156)

"Exact" has three meanings in MorletDB. Only the first is about samples.

| | What is exact | What it does not promise |
|---|---|---|
| **Raw read** (`morlet_read_interval`, `morlet_read_interval_raw`) | every stored sample, bit for bit | nothing about similarity |
| **Exact envelope search** (the exhaustive path) | the distance of every eligible **stored window**, computed from its stored float16 envelope, with no candidate left out | windows that were never stored: it is not a search over every sample offset |
| **Probe search** | the distance of every row it returns (re-scored exactly) | which windows it considers: candidates come from an index, so a nearer window can be missed (recall above) |

Stored windows lie on a grid: windows of `window_size` samples starting every `stride` samples, from 0 (default
4096 and 2048). The lag tolerance shifts the comparison by at most `L` envelope steps of 10 samples. At 4096
samples and the default `max_lag_fraction` 0.075, that is ±30 steps, about ±300 raw samples.

- **An event can fall between grid positions.** At the default stride the nearest stored start can be
  1,024 samples away, beyond the default lag radius. The allowed lags cannot fully undo that shift.
- **Covering the gaps between consecutive starts.** With stride at most 600, every start between them
  lies within 300 samples of a stored start. This describes spacing only. Lag steps are discrete and a
  shifted window can change the envelope and its ranking. The recording can also end with an incomplete
  stride. For long recordings, stride 600 stores about 3.4 times as many windows as stride 2,048.
- **Querying from several placements** instead: the MCP tool `search_similar` with `shifts`, or
  `search_from_time`. This narrows the gap without changing storage.

In a [synthetic placement sweep](../evaluation/grid_offsets/README.md) at the default lag, the first
exhaustive result contained the planted event in 3,944 of 12,288 trials at stride 2,048 and 12,116 at
stride 512. The 172 remaining misses were all short impacts. These counts apply to the six synthetic
signals and their distractors. An exhaustive search can miss an event even without any ANN filtering.

## Explaining one match (SQL 0.3.16, experimental, #573)

`morlet_explain_match(collection, query_recording_id, query_start, query_end, match_recording_id, match_start,
max_lag_fraction, contribution_bins, include_envelopes)` explains one stored window with the scorer's arithmetic.
Use the search's `max_lag_fraction` (`Client.explain_match` requires it): another value explains another score. Its `distance` is bitwise the value of `morlet_envelope_distance`.

- **Lag.** `lag_steps > 0` pairs `q[t + lag]` with `g[t]`: a feature of the query lies that many envelope steps earlier
  in the stored window. One step is 10 raw samples, so `lag_samples` is no more precise than that. Among equal scores
  the smallest `|lag|` wins, then the positive lag.
- **Contributions.** Up to `contribution_bins` (1..1024) contiguous groups of the overlap, in stored-envelope
  positions (the paired query position is `position + lag`). Each is its products added in ascending position, divided
  by the full envelope length, as in the scorer. `contribution_residual` is the rounding left by grouping.
- **What it does not say.** Contributions explain the similarity score, not a fault's cause. Envelopes are normalized,
  so a close match can differ in amplitude: compare `query_stats` and `match_stats` (`[min, max, mean, rms]`, NULL on an
  older collection without encoded chunks).
- **Missing evidence.** No stored envelope at that position is an error. If the match's raw chunks were removed or are
  hidden from this role, the score is still explained, with `match_stats` NULL and `match_raw_status` `unavailable`.
- **Access.** The function runs with the caller's privileges and row security, like search.
- **Interpretation.** Scores use stored samples only; a unit or calibration correction (#600) changes no distance. From
  SQL 0.3.18 the SDK and MCP report a recording's interpretation revision beside the explanation and, on request, beside
  search hits (#608), when the collection tracks one that the role can read completely. Otherwise the revision is left
  out, which does not mean unchanged. Reading it never changes scoring, ties or budgets.

## Eligibility

A stored window is a candidate when its recording has the query's sample rate, channel and
unit, its window size equals the query's, and the recording's metadata contains
`metadata_filter` (`@>`). Row-level security applies on top: recordings the caller cannot
see are never candidates (tested), and with `morlet_enable_row_security` their companion
rows are hidden as well; see [access control](access-control.md).

`max_candidates` (exhaustive path, default 1,000,000 since SQL 0.3.2; 4,096 before): if more
windows are eligible, the search **fails** instead of sampling. The error states the number of
eligible windows and how to proceed (a larger `max_candidates`, a narrower filter, or probe search).
Screened exact search counts and screens in one scan; once a scan has seen more than `max_candidates`
windows it stops screening and only counts, so an oversized request costs a scan, not the screening of
every window. `max_candidates` is a candidate limit, not a time or memory limit: set
`statement_timeout` for that.

## Exclusion, ordering, suppression

- **Source exclusion** (interval searches, `exclude_source => true`): windows of the source
  recording that overlap the query interval are never returned (tested). Searches by sample
  values (`morlet_search_envelopes`) have no source and exclude nothing.
- **Ordering:** `(distance, recording_id, start_sample)` ascending. Ties are therefore
  deterministic: identical windows in two recordings order by recording identifier
  (tested).
- **Overlap suppression** (`suppress_overlaps => true`): rows are taken in that order, and a
  row is skipped if it overlaps an already returned row of the same recording. Suppression
  is global over the result, and is applied before `top_k`. No two returned windows of one
  recording overlap (tested).
- **Fewer than `top_k`:** when the eligible, non-overlapping windows run out, the search
  returns fewer rows without an error (tested). With no stored envelopes it returns no rows.
  The probe path can also return fewer than the exhaustive path would, if its candidate union
  holds fewer than `top_k` non-overlapping windows.

## Progress and searchability

Three kinds of progress are recorded separately:

| Progress | Where | Advanced by |
|---|---|---|
| Raw | recording checkpoint (`checkpoint->>'end'`) | `morlet_append_chunk` |
| Representation | stored envelopes (last `start_sample` per window size) | `morlet_build_envelopes` |
| Index visibility | probe-table rows | `morlet_build_envelopes`, in the same call and transaction as the envelope |

- **Appends do not build envelopes.** A window becomes searchable when the transaction
  that ran `morlet_build_envelopes` for it commits. To make windows searchable at the commit
  that completes them, call `morlet_build_envelopes` in the append transaction (tested,
  within one transaction). Calling it from a background job instead makes windows searchable
  after that job's next step (evaluation BL1 Stage B: p95 0.09 s at 200× real time on one
  machine).
- **Windows** are complete windows on the grid `k × stride`. A partial tail becomes
  searchable once later appends complete it.
- **Deleting** a recording deletes its chunks, envelopes and probe rows (foreign keys,
  `ON DELETE CASCADE`). Deleting envelopes deletes their probe rows.
- **Idempotency:** repeating an identical append is a no-op. Rebuilding envelopes skips stored
  windows (`ON CONFLICT DO NOTHING`). Neither implies exactly-once processing.

## Not found versus not searched (SQL 0.3.6)

A search returns only stored windows, so a search without a match means "no close window among the windows
searched", never "this did not happen". `morlet_coverage(collection, recording_ids DEFAULT NULL,
window_size DEFAULT NULL)` says which samples a search can find. It splits each recording's samples
`0..checkpoint end` into ranges, each in exactly one state:

| State | Meaning | Readable |
|---|---|---|
| `searchable` | inside a stored window of `window_size` (of any size when NULL); `windows` counts them | yes |
| `not_indexed` | stored at level 0, but no window covers it: not built yet, or a tail shorter than a window | yes |
| `not_searchable` | stored, but out of search at a [memory level](memory-design.md) of 1 or above | yes |
| `represented` | level 2: samples removed; found only through its cluster's representative | no |
| `summarized` | level 3: chunk summaries only | no |
| `gone` | level 4: not in the database (the ledger names any cold copy) | no |
| `missing` | never stored: a gap between chunks | no |

A sample's level is the lowest level of the episodes that contain it, as for compaction. The function reads every
stored window of the selected recordings (about 1.3 µs per window), so pass `recording_ids` for large collections. Report every negative
result together with what was not searched. The MCP server does this for agents: every search result carries
a `scope` ([MCP](mcp.md#not-found-versus-not-searched)).

## Probe path: candidates, coverage and snapshots

- **Fixed budget, no refill.** Each probe returns at most `per_probe` rows; source exclusion,
  eligibility re-checks and overlap suppression are applied to their union afterwards. If they
  leave fewer than `top_k` windows, the function returns fewer rows; it does not probe again. The
  exact path instead fetches more rows until `top_k` survive or the eligible windows run out.
- **Searchable universe.** The probe path finds only windows that have a probe-table row; the exact
  path searches every stored envelope. They coincide when `probe_backlog` in
  `morlet_collection_status` is 0, which holds when envelopes are built only by
  `morlet_build_envelopes` with probe search enabled. Envelopes written by other processes need
  their vector rows filled before probe search covers them.
- **Coverage.** `morlet_build_envelopes` continues after the last stored window, so windows built by
  it form a contiguous prefix per recording and window size. Windows written out of order by other
  processes can leave gaps that `unbuilt_samples` does not show.
- **Snapshots.** The exact functions are `STABLE` and run in the calling statement's snapshot. The
  probe function is `VOLATILE` (it sets index parameters for the call) and runs several statements;
  under READ COMMITTED, windows committed while it runs may be seen by some of them and not others.
  Use REPEATABLE READ for a single snapshot.
- **Routing.** The router counts eligible envelope windows and sends small galleries and selective
  filters to the exact path (#717). The bound is `exact_threshold`, raised to
  √(3 × probes × max(`per_probe`, 100) × N) but not above `max_candidates`, where N is the planner's
  row estimate (`reltuples`) for the probe table. Without an estimate (`reltuples` ≤ 0, for example a
  table never analyzed since it was emptied) only `exact_threshold` applies. Counting stops above the
  bound. `exact_threshold` 0 forces the probe path. Windows committed between that count and the
  exact scan are included, not rejected.

## Not guaranteed

- The probe path's recall on other data, under other filters, or with other HNSW settings.
- Latency. Measurements are from one machine with warm caches and are documented with each
  evaluation.
- Relevance of results to a domain question: all guarantees are about fidelity to the
  exhaustive scorer.
