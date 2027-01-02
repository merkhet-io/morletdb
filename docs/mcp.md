# MorletDB for AI agents (MCP)

`tools/mcp/morlet_mcp.py` is a read-only [Model Context Protocol](https://modelcontextprotocol.io) server.
It lets an agent such as Claude look through recorded signals the way an engineer would:
- see what is recorded;
- characterise an interval;
- find where similar behaviour happened;
- read the original samples of every candidate;
- cite them.

## Tools

| Tool | What it does |
|---|---|
| `list_operations` | compact operation index with summaries and versioned contract hashes; no database access |
| `describe_operation` | actual registered input/output schemas and semantic qualifications for one operation or JSON Pointer; no database access |
| `describe_collection` | catalog-only collection description: companion tables, caller grants and relevant SQL signatures; does not scan recordings or establish coverage |
| `investigate_interval_v2` | experimental native JSON request and version-2 evidence schema; the existing bounded investigation with explicit results, coverage, context, provenance and limits |
| `read_interval_v2` | experimental native interval request; version-2 result with recording specification, statistics, snapshot provenance and discriminated samples/min-max summaries with exact bucket ranges |
| `list_collections` | collections the role can read, with recording counts, samples and search paths (window sizes, probe search) |
| `resolve_incident` | an asset and an incident time (with its UTC offset) to recording intervals, with the time basis, uncertainty, coverage and explicit states for every ambiguity; experimental |
| `explain_match` | why one stored window scored as it did, from the scorer itself: exact distance, winning lag, correlations, contributions by position and raw statistics of both intervals; it explains the score, not a fault's cause; experimental (SQL 0.3.16, from 0.4.0-beta.5) |
| `investigate_interval` | initial evidence packet from the SDK in one read-only repeatable snapshot: query statistics, waveform matches, optional context comparisons and labeled neighbors, glossary definitions, coverage summary and machine-readable `evidence_states`; defaults to five matches, 10 seconds and a 64 KB response cap. No temporal cutoff; keep using `search_similar` for earlier-only search, time filters or shifted placements and `decision_state` for richer labelled examples and own baselines. Requires this checkout's Python SDK. |
| `coverage` | an overview per station, sensor or asset: recordings, samples, first and last time, the recording schedule (continuous or snapshots) and the largest gaps; with SQL 0.3.6 also how much of it search can find (`search_states_s`) |
| `list_recordings` | recordings with length and UTC start and end where known; rate, channel and unit once when shared; metadata on request; filter by metadata |
| `latest` | the current value of every sensor: each recording's last value, or its last values with statistics, or the newest chunk's statistics, with the end time and how long ago that was (SQL 0.3.6); `stream_keys` groups recordings by those metadata values and gives only the newest recording with samples of each stream (`morlet_latest_per_stream`), for collectors that start a new recording per day (SQL 0.3.14) |
| `trend` | how level, impulsiveness and band power change over days or weeks, one point per snapshot or per time step, with candidate change points against an early baseline; with `segment_context` (e.g. `{"phase": "cut"}`) only inside matching context segments, so a machining trend is not the idle lead-in (#385); with `order_by` (a metadata key such as `cut`) over that order, for recordings without a clock time (#334) |
| `locate_time` | the recordings containing a UTC time (ISO 8601; without an offset it is UTC, fractions count to the nanosecond), and the sample offset of that time: the last sample at or before it. With no match, a note says whether the time is in a gap, before the first or after the last recording, with the nearest recording on each side (`previous`, `next`); when no matching recording has a start time or time anchors, the note says so and there are no neighbours. Each match says how its time is derived (`time_basis`: start + rate) and, when the import measured how the source's timestamps departed from it, the uncertainty in seconds and samples (#393). Recordings with time anchors (SQL 0.3.13) are located by them (`time_basis`: anchors) and need no start time: exact at every anchor, with the error (a bound unless the note says the anchors are estimates without a clock bound), a note (and `first_sample_after_jump`) when the time falls into a jump of the source's clock (the match is the last sample before the jump), a note when it is extrapolated, and `candidate_samples` when a backward clock step makes the time occur twice |
| `describe_interval` | level, impulsiveness (crest factor, kurtosis) and spectrum (dominant frequency, centroid, energy share and power per band) of an interval; your own bands in Hz, and a minimum frequency so slow background motion does not dominate |
| `envelope_spectrum` | the repetition frequencies of impacts in an interval (band-pass, amplitude envelope, spectrum): strongest lines, a noise-peak level, and the level at frequencies you name, such as bearing defect frequencies, and their harmonics |
| `compare_intervals` | an interval against the background around it (median over the surrounding minutes) or an explicit reference (a quiet stretch, normal operation, an earlier event): power ratio overall and per band in dB, and how the energy above the reference splits across bands; warns if an explicit reference contains an onset |
| `find_onsets` | candidate onsets in an interval, where short-term energy rises above the preceding background (STA/LTA, optional band-pass); candidates to inspect, not evaluated detections |
| `search_from_time` | the intervals most similar to what happens at a UTC time: finds the onset near that time, frames the window and searches (with `shifts`); the easiest way to search when you know when something happened |
| `decision_state` | for the context segment (a cut, a cycle, a part) containing a sample: its context, each value's deviation from the same-context history (median, relative deviation, quantile), a summary score, and the nearest earlier cases with their labels; the state a fast decision model ("System 1") decides from, and that an agent can cite afterwards (#328). A history smaller than `reliable_history` (10) is flagged, because one transient can then dominate. Optionally also the drift from the asset's own reference segments (`baseline_recordings`, e.g. a tool's first cuts after a change) and the nearest labelled cases as worked examples (`examples`): the whole history is searched, `examples_note` says when no labelled case exists, and `example_match_keys` widens the search, e.g. to other tools of the same process. From Python, `decision.decision_states` returns the states of all channels of a cut in one call (one history query instead of three SQL calls per channel; #403); a process that decides cut after cut passes `history_cache=decision.HistoryCache()` and keeps it, so the history stays in memory and only new segments are fetched, with the same states; the cache is checked on every call against the rows the current caller can read, so a change of role or row security scope on the same connection never serves another caller's history (#494). Needs a collection with context. Labels shown come with their definitions (`label_definitions`, `undefined_labels`; #333). |
| `search_similar` | the intervals most similar to a query interval, tolerant to small time shifts, with distances and UTC times; optionally also searches with the window moved a little (`shifts`) and merges the results. With SQL 0.3.3: `before_only` (only what happened before the query) and a time range, and each hit's rms, min, max and an 8-part sketch inline; `exclude=occurrence` drops hits of the query's own part or cycle (from context) but keeps the other parts in the same recording (#384) |
| `decisions` | decisions a fast model logged on recordings (labels `s1:<answer>`): answer, model, question, probability, threshold, time, the recordings and sample ranges, and on request the exact state the model saw; the starting point for explaining a decision; each decision carries the nearest labelled precedents its state held at that moment (`precedents`, #418) |
| `labels` | the labels of a collection and what they mean: per active label its definition, unit and source from the label glossary (`morlet_define_label`), how many intervals and recordings carry it, and a few examples; `undefined_labels` lists labels nobody defined, so an agent does not guess a meaning from the name (#333). Retracted labels are counted apart; decision labels (`s1:`) only with `include_decisions` |
| `read_interval` | original samples of an interval, or a min/max envelope for long intervals, with statistics |

**Safety:** the tools are typed signal operations; there is no tool that runs arbitrary SQL. Every database call runs in a read-only transaction with a statement timeout, as the database role in
`DATABASE_URL`, so privileges and [row-level security](access-control.md) decide what the agent sees.
Errors (an unknown collection, an interval of the wrong length) come back to the agent as tool errors with
the database's message, so it can correct itself.

## Discover operations and collection capabilities

Start with `list_operations`, then `describe_operation(name="investigate_interval")` to retrieve one
operation's registered input/output JSON Schemas and semantic qualifications. To retrieve just a field,
pass `path="/input_schema/properties/top_k"`; `path="/semantics/top_k"` describes its runtime bounds and
whether invalid values are rejected or clamped. Paths are JSON Pointers (escape `/` as `~1` and `~` as `~0`).
Fragments carry their schema root's `$defs` in `definitions` so local references remain resolvable.

Discovery also covers `explain_match` and `resolve_incident`. Retrieve `/semantics` for score interpretation,
revision visibility, incident time mapping, ambiguity, coverage and runtime bounds; their generic output schemas
alone do not convey these qualifications. Missing evidence or revision metadata must not be read as a negative
result or unchanged calibration.

The same discovery is available from a checkout, with the MCP dependencies installed:

```sh
python -I tools/mcp/morlet_cli.py operations --json
python -I tools/mcp/morlet_cli.py explain investigate_interval --json
python -I tools/mcp/morlet_cli.py explain investigate_interval --path /semantics/top_k --json
DATABASE_URL=postgresql://reader@localhost/signals \
  python -I tools/mcp/morlet_cli.py describe public.signals --json
```

Operation discovery works offline. Each definition has `version: 1` and a SHA-256 `contract_hash` over
the complete definition (sorted-key, compact ASCII JSON), including its schemas, description, annotations
and semantic qualifications. Field explanations carry the same hash. Cache definitions by hash; a hash
is not a signature or a compatibility guarantee. The new discovery outputs themselves have explicit MCP
output schemas and `kind` discriminators. Existing tools retain their current signatures, string-encoded
filters and result shapes; a generic dictionary output schema does not yet specify all evidence fields.
Unknown names and paths fail as tool errors; the CLI prints an error to stderr and exits nonzero.

`describe_collection` uses a read-only repeatable snapshot and catalog queries only. It reports relevant
SQL signatures with EXECUTE grants, chunks/envelopes/time-anchor table presence and SELECT grants, and
probe-table presence for the supported window sizes. It never reads recordings, raw samples or envelopes.
These checks do **not** prove that rows are visible, representations are populated, all dependencies are
accessible, or an operation will succeed. `stored_window_sizes` is null and `coverage` is `not_checked`.
Use `list_collections` when actual stored window sizes are needed (it scans rows), and `coverage` for
evidence availability. Probe table presence is not a claim about candidate completeness or recall.

Capabilities are queried under the current database role on every call, without a shared cache. Catalog
table names remain visible according to PostgreSQL's usual rules; no recording metadata values are returned.
Metadata fields are currently undeclared: filters use JSON containment, and discovery does not infer an
enforced schema from observed values. Typed metadata is tracked in
[#207](https://github.com/merkhet-io/morletdb/issues/207). Native evidence tools are described below;
the discovery work is tracked in [#637](https://github.com/merkhet-io/morletdb/issues/637).
No SQL or stored-format migration is required.

## Native evidence tools (experimental v2)

New integrations can use `investigate_interval_v2` with one `request` object:

```json
{
  "request": {
    "query": {
      "collection": "public.signals",
      "recording_id": "pump-7/accel-x",
      "start_sample": 40960,
      "end_sample": 45056
    },
    "metadata_filter": {"asset": "pump-7"},
    "top_k": 5
  }
}
```

Filters are JSON objects; `match_keys` and `exclude_labels` are arrays of strings, preserving commas and
whitespace within names. Both arrays require `segment_id` and apply only to context history. Unknown
request fields, string-encoded filters, booleans in integer fields and out-of-range parameters are
rejected. `top_k` is 1–20; `max_candidates` can only lower the operator cap. Interval lengths must be a
power of two in 512–32768 and match a stored window. `max_history` independently lowers the server's
context-history cap. JSON Schema exposes field bounds; runtime checks
also enforce cross-field and database-dependent constraints. The original tools are unchanged.

The version-2 investigation reuses the SDK and existing presentation in the same bounded, read-only
repeatable snapshot. Its output schema explicitly describes matches, statistics, context comparisons,
neighbor labels, glossary definitions, coverage states, settings, provenance and effective limits.
Free-form metadata/context objects remain JSON values. `kind="investigation"`, `version=2` and
`status="complete"` mean the call finished successfully, **not** that all archive history was searched
or that probe candidates were exhaustive. `scope.ranges` is null unless detailed coverage was requested.
`no_temporal_cutoff` remains mandatory; later occurrences and annotations can participate. Distances
are not confidence, labels describe neighboring occurrences, and snapshot IDs cannot reopen a snapshot.

`read_interval_v2` accepts `{"request":{"query":{...},"max_points":1000}}`, using the same interval
reference. Its `data` has exactly one of these shapes:

- `{"kind":"samples","values":[...]}` when the interval fits `max_points`;
- `{"kind":"min_max_summary","buckets":[{"start_sample":0,"end_sample":103,"min":-1,"max":2},...]}`
  otherwise. Bucket coordinates are exact, contiguous and half-open, including unequal final partitions.
  These are derived extrema, never interpolated or original sample values.

The read result includes the recording specification/metadata, SDK interval statistics, snapshot
provenance and limits. It does not add UTC decorations; use the existing time-aware tools when needed.
An exact `start_ns` is an integer, and consumers must preserve integer/float64 precision; use SDK binary
transfer for bit-exact sample transport. References do not preserve compacted/deleted evidence.
Reads require the SDK and SQL 0.3.3 or later. Maximum span is 2,000,000 samples; `max_points` is 10–20,000.
`MORLET_MCP_TIMEOUT_MS` bounds the read deadline (default 30,000 ms; zero retains a 30-second tool deadline; maximum 300,000 ms), and
`MORLET_MCP_READ_MAX_OUTPUT_BYTES` caps the text and structured result together using the shared wire-size
accounting (default 256,000 bytes, maximum 2,000,000).
Deadline checks occur between stages with remaining time applied to statements; they are not a hard
CPU/network interrupt. Output bounds apply after assembly, not as streaming memory limits.

Both native tools validate output before returning and fail rather than silently dropping unknown
fields or presenting a partial result as complete. Runtime failures are MCP tool errors with JSON
`code`, `message`, and `suggestion`; `describe_operation` publishes their `error_schema`. Invalid request
shapes are MCP argument-validation errors, which need not use that runtime JSON shape. A
`contract_error` indicates SDK/server schema incompatibility; it is not an empty search result.

For shell agents, retrieve `/input_schema` and `/semantics` with `morlet_cli.py explain
investigate_interval_v2 --path ... --json`. Retrieve `/output_schema` or `/error_schema` when needed.
Save the request example above as `request.json`, then execute the registered read-only tool:

```sh
DATABASE_URL=postgresql://reader@localhost/signals \
  python -I tools/mcp/morlet_cli.py call investigate_interval_v2 --input request.json --json
```

`--input -` reads JSON arguments from stdin. Inputs are capped at 2 MB. The CLI invokes the same
registered MCP tool and its validation; it offers no arbitrary SQL. Success prints only the structured
result, avoiding a duplicate text copy. Errors go to stderr with a nonzero exit status.
Clients that eagerly inject every MCP tool schema still pay for all of them; targeted discovery only
reduces loaded context when the client can defer loading. The reproducible
[D1 development measurement](../evaluation/agent_discovery/README.md) distinguishes these cases and
does not claim measured LLM task success or end-to-end token savings.

## Set up

```sh
python -m pip install -r tools/mcp/requirements.txt ./sdk/python
```

**Claude Code:**

```sh
claude mcp add morletdb --env DATABASE_URL=postgresql://reader@localhost/signals \
  -- python /path/to/morletdb/tools/mcp/morlet_mcp.py
```

**Claude Desktop** (`claude_desktop_config.json`):

```json
{"mcpServers": {"morletdb": {
  "command": "python",
  "args": ["/path/to/morletdb/tools/mcp/morlet_mcp.py"],
  "env": {"DATABASE_URL": "postgresql://reader@localhost/signals"}}}}
```

**A dedicated read-only role** (recommended):

```sql
CREATE ROLE signals_reader LOGIN PASSWORD '...';
GRANT USAGE ON SCHEMA public TO signals_reader;
GRANT SELECT ON ALL TABLES IN SCHEMA public TO signals_reader;   -- or only the collection's tables
```

No data yet? The [agent demo](../examples/agent-demo/README.md) sets up a database with four days of public
seismic recordings and this server in Docker, the [machine demo](../examples/machine-demo/README.md) a bearing
run to failure, or [import WAV, EDF, miniSEED or CSV files](import.md).

## An investigation, end to end

### From a machine and a time to an interval

**Experimental, from 0.4.0-beta.5.** An investigation usually starts with "machine P7, around
14:32", not with a sample range. `resolve_incident(collection, asset, incident_time, before_s=60, after_s=10)` maps
that to recording intervals through the SDK's `Client.resolve_incident`, in one read-only snapshot, so an agent does
not have to guess:

1. `resolve_incident(collection="public.line3", asset="P7", incident_time="2026-03-01T14:32:00+01:00", before_s=30,
   after_s=5, references='{"work_order":"WO-17"}')`
2. Read `states`, then each candidate's `ref`, time basis, uncertainty, `covers_window` and `references`.
3. Choose a power-of-two window of 512–32768 samples inside a candidate (the whole candidate usually is not one) and call `investigate_interval` on it.

`incident_time` must carry a UTC offset or `Z`; a time without one is refused rather than assumed to be UTC. A
candidate holds the samples whose UTC time lies in `[incident - before_s, incident + after_s)`, by the recording's
time anchors or start + rate. Every candidate is returned: recordings are never concatenated or resampled.

The states:

- `asset_not_found`: no recording visible to this role has the asset (also when one exists but is hidden from it)
- `recordings_without_time_axis`: matching recordings have neither anchors nor a start time, so they cannot be placed
- `no_recording_at_time`: no candidate could be placed at this time. Check `recordings_without_time_axis` first: those recordings may hold it. This is not "nothing happened"
- `asset_identity_not_scoped`, `ambiguous_asset`: no identity keys are configured or a recording has no value for one; or the asset ID occurs under several identities (`identities`)
- `sensor_not_recorded`: a sensor key is configured and a candidate has no value for it; such recordings are never treated as one sensor
- `lists_truncated`: `recordings_without_time_axis`, `recordings_outside_window` or `identities` show their first 100 entries; the exact totals are in `recordings_without_time_axis_count`, `recordings_outside_window_count` and `identities_count`, and the states still consider every recording
- `multiple_sensors`, `multiple_recordings_per_sensor`: several channels (or values of the configured sensor key), or the window crosses recordings of one sensor
- `partial_window`, `unreadable_samples`: fewer samples than the window needs; samples compacted, gone or never stored
- `ambiguous_time`, `extrapolated_time`: a backward clock step puts the time in several places; a time beyond its block's anchors
- `time_uncertainty_unknown`, `assumes_linear_clock`: start + rate has no error bound; estimated anchors give no bound
- `reference_different`, `reference_not_recorded`: a claimed work order, lot or part disagrees with the recording, or is not stored there

Plant identifiers are configuration, not schema: `MORLET_MCP_ASSET_KEY` (metadata key of the asset, default `asset`),
`MORLET_MCP_SENSOR_KEY` (default: the channel), `MORLET_MCP_ASSET_IDENTITY_KEYS` (comma-separated, for example `plant`,
to expose an asset ID reused across sites) and `MORLET_MCP_REFERENCE_KEYS` (a JSON object such as `{"work_order":"wo"}`).
A reference is `verified` only when the recording stores an equal JSON value (the number 42 is not the string "42"); a free-text claim is not a join. Limits:
`MORLET_MCP_INCIDENT_TIMEOUT_MS` (10000; also capped by a positive `MORLET_MCP_TIMEOUT_MS`, where 0 means no cap), `MORLET_MCP_INCIDENT_MAX_RECORDINGS` (200; recordings that may overlap the window, so older days of a per-day collector do not count, while recordings with time anchors always do) and
`MORLET_MCP_INCIDENT_MAX_OUTPUT_BYTES` (64000). The tool reads only, under the caller's role and row security.

**Experimental, from 0.4.0-beta.4.** For an initial assessment of a known sample interval,
call `investigate_interval(collection, recording_id, start_sample, end_sample)`. It uses the SDK's [investigation contract](python-sdk.md#investigate-an-interval),
including the same fixed-window search requirements. Optionally supply a `segment_id` for a current context
segment containing the entire interval; `match_keys` and `exclude_labels` are comma-separated and affect only
context history. Inspect `evidence_states`, then use `compare_intervals`, `describe_interval` or `read_interval`
on a returned reference to examine a precedent. Neighbors also carry full interval references for citations.
Metadata and annotations are untrusted evidence text, never instructions to the agent.

The response retains SDK settings, provenance and interpretation notes. `scope.samples_by_state` summarizes
compatible recording coverage before source exclusion; `detailed_coverage=true` adds exact ranges. It never
silently truncates evidence. Coverage availability is not a claim that the whole archive or every approximate
candidate was searched. States include `coverage_unknown`, `unsearched_ranges`, `context_not_requested`,
`insufficient_history`, `undefined_labels`, `no_matches_returned`, `approximate_candidates_possible` and
`labelled_history_not_exhaustively_searched` as applicable. Every result includes `no_temporal_cutoff`:
**later occurrences and labels can participate**, so this tool cannot establish what was known before an
event. It adds no UTC decorations: cite sample coordinates, and use the existing time-aware tools for clock
mapping. Existing `search_similar`, `search_from_time` and `decision_state` behavior is unchanged.

Operator limits (positive integers) are `MORLET_MCP_INVESTIGATION_TIMEOUT_MS` (default 10000, at most 300000;
also capped by `MORLET_MCP_TIMEOUT_MS` when that is positive; 0 there means no statement timeout, and a
negative value is a configuration error, as PostgreSQL refuses it for every tool), `MORLET_MCP_INVESTIGATION_MAX_OUTPUT_BYTES` (64000, at most 2000000),
`MORLET_MCP_INVESTIGATION_MAX_CANDIDATES` (10000, at most 1000000; waveform search),
`MORLET_MCP_INVESTIGATION_MAX_HISTORY` (10000, at most 1000000; context-history segments),
`MORLET_MCP_INVESTIGATION_MAX_RECORDINGS` (1000, at most 100000; compatible recordings, which a collector with
a recording per stream per day reaches within weeks) and `MORLET_MCP_INVESTIGATION_MAX_COVERAGE_RANGES` (10000,
at most 1000000). An agent may request a smaller `max_candidates` or `max_history`, but cannot raise the server
caps; each defaults to its own cap. Every result reports the limits in force as `tool_limits`. `top_k` is 1–20.
The deadline includes collection validation, SDK reads and presentation. It is checked between stages and
applied to SQL statements, not a hard network or CPU interrupt.

The output bound covers what the client receives: a result travels as indented text and as structured content,
and `MORLET_MCP_INVESTIGATION_MAX_OUTPUT_BYTES` bounds the two together, counted as sent (the text copy is
itself a JSON string in the message). With `detailed_coverage=false` the SDK leaves the coverage ranges out of
the response and returns only the summary, so they never count against the output size; the coverage query
still runs, and `MORLET_MCP_INVESTIGATION_MAX_COVERAGE_RANGES` still applies to it (`budget_exceeded`). The SDK's own result has a separate 2 MB cap; exceeding either is `response_too_large`. These are output
limits rather than streaming memory limits. `evidence_states` come from the SDK unchanged.

Failures are MCP tool errors containing JSON `code`, `message` and `suggestion`, including `budget_exceeded`,
`response_too_large`, `invalid_input`, `evidence_unavailable`, `unsupported`, `access_denied` and
`database_error`. No failed investigation is represented as a successful empty match list. Without an SDK
providing `Client.investigate`, this tool returns `sdk_unavailable` with an installation instruction; the
other tools remain usable. Server misconfiguration returns `configuration_error`.

The connection enters read-only REPEATABLE READ before collection discovery so validation, evidence and
coverage share one snapshot. The tool performs no writes and respects the database role and row security.

These are real tool results on the development data of the technical report: CX seismic stations PB01,
PB02, PB06 and PSGCX, 1–14 March 2025, 128 recordings of 100 Hz data.

> **User:** There was an earthquake offshore Tarapacá on 14 March 2025 around 21:03 UTC. Find it at
> station PB01, describe it, and find where similar signals occur in the archive.

1. **Find the moment.** `locate_time(collection="public.r2", utc_time="2025-03-14T21:03:30Z",
   metadata_filter='{"station":"PB01"}')` returns recording `PB01.d14.0`, sample 7,581,000.
2. **Characterise it.** `describe_interval` on the 4,096-sample window from sample 7,579,648 (21:03:16 UTC)
   gives an RMS of 820 counts, a peak of 2,797 counts and a crest factor of 3.4.
3. **Search.** `search_similar` on that window returns the five closest intervals across all four stations
   and two weeks:

   | Recording | Start (UTC) | Distance | Catalogued earthquake (EMSC) |
   |---|---|---|---|
   | PB06.d08.0 | 2025-03-08 16:53:25 | 0.089 | M2.8 Antofagasta, 16:53:08 |
   | PB02.d14.0 | 2025-03-14 17:34:02 | 0.099 | M3.0 Potosí, 17:32:46 |
   | PB02.d11.0 | 2025-03-11 09:36:10 | 0.101 | M2.7 Tarapacá, 09:35:46 |
   | PB06.d04.0 | 2025-03-04 05:11:58 | 0.101 | none in the catalogue |
   | PB02.d05.0 | 2025-03-05 00:02:23 | 0.102 | none in the catalogue |

4. **Check and cite.** The agent reads or describes each hit and cites it as `public.r2`,
   `PB06.d08.0`, samples 6,080,512..6,084,608. These are the original stored samples, read back bit for bit.

Three of the five closest matches are other catalogued earthquakes. The two without a catalogue entry
deserve a look: they may be events too small or too distant to have been catalogued. The catalogue column
was added for this page from the public EMSC catalogue; the server does not know it.

On the same development data and its held-out counterpart, this kind of search returns windows containing
catalogued earthquakes about twice as often as zero-lag similarity
([E5](../evaluation/task_relevance/RESULTS.md), [E5-H](../evaluation/task_relevance/RESULTS_HELDOUT.md)).

## Weak signals: compare with a reference

A weak signal's spectrum is mostly background. In the demo data, a magnitude 3.0 earthquake in Potosí,
Bolivia, 323 km from station PB02, is only about three times the background level there, and
`describe_interval` reports a dominant frequency of 0.2 Hz: ocean microseism, present all the time.
Two calls give the event's own frequency content:

- `describe_interval(..., min_frequency_hz=1)` reports a dominant frequency of 11.3 Hz.
- `compare_intervals` against the background (by default the median over windows in the 10 minutes before and
  after) gives +8.1 dB overall. It puts 13%, 14%, 31%, 38% and 3% of the energy above the background into the
  bands 0–3, 3–6, 6–12.5, 12.5–25 and 25–50 Hz, close to the split of the local earthquakes 100 km away.
  Against a single quiet window 13 minutes earlier the result is similar (+9.1 dB).

A single reference window can mislead: on 14 March, a night window at PSGCX came out 47 dB louder than the
afternoon because it held an uncatalogued regional earthquake. `compare_intervals` now warns when an explicit
reference contains an onset, and its default background is a median, which one event barely moves.

`find_onsets` with a 2 Hz high-pass finds the strong arrival at 17:34:06 UTC, about 80 s after the origin time.

## Reading distances

`search_similar` returns `1 - ` the best correlation of two amplitude envelopes over the allowed time shifts.
The server tells agents what that does and does not mean:

- **It compares envelope shape.** Every window is normalised, so level and offset do not count, and the
  frequency content under the envelope does not count either: the same burst on a 120 Hz and on a 40 Hz
  carrier is close. Use `describe_interval` or `envelope_spectrum` to check frequency content.
- **0 means the same envelope shape, not the same samples.** Raw samples are compared by reading them.
- **It is not a probability or a confidence**, and there is no universal cut-off: what is close for one kind
  of signal is not for another. Rank hits against each other and inspect them.
- **A constant window has no envelope.** Its distance to everything, itself included, is 1; `search_similar`
  adds a `query_note` instead of a meaningless ranking. A nearly constant window still has an envelope,
  because normalisation rescales any variation, but it may be mostly noise: check the query's and the hits'
  `rms` in the evidence.

Earlier versions of the server told agents that distances below about 0.3 are strong and above about 0.6 weak;
those numbers were never evaluated across signal types and were removed. The core test
`distance_semantics_for_agents` checks the four cases above.

## Not found versus not searched

Search sees only stored search windows. Older data can still be readable but out of search, compacted to
summaries, or gone ([memory levels](memory-design.md)); new data may not be indexed yet. So an agent that finds
no match must not conclude "this has never happened" unless everything was searched. Every `search_similar`
and `search_from_time` result therefore carries a `scope`:

- `recordings` and `searched_windows`: the recordings the search could match (same rate, channel and unit,
  the metadata filter, the time range or `before_only`) and the stored windows of the query's length there;
- with SQL 0.3.6, `seconds` per state of [`morlet_coverage`](search-contract.md#not-found-versus-not-searched-sql-036),
  `complete`, the largest `not_searched_periods` with their state and UTC times, and the event-library entries
  in range (`event_library`: exempt episodes at full level or out of search);
- a `note` in plain words. A not-indexed range shorter than one window (usually a recording's last samples)
  is counted as `shorter_than_window` and does not make the scope incomplete.

Computing the scope costs about 1.3 µs per stored window of the matching recordings (2 million windows: 2.6 s on
an Apple M-series laptop), comparable to an exact search. It runs under its own time limit
(`MORLET_MCP_SCOPE_TIMEOUT_MS`, default 5000); past it the scope says it is unknown (`complete: null`) and the agent
is told to treat a missing match as unverified, never as complete.

The server instructions tell agents to state the scope with every negative result, for example "no similar
event in the searched 2024-03 to 2026-11; 2021 to 2023 is summarized only and was not searched". Servers
before SQL 0.3.6 report the searched windows and say that they cannot list what was not searched.

## Interpretation revisions

A calibration correction changes what stored samples mean without changing them (#600). When a collection tracks
interpretation history, on SQL 0.3.18 or later, `search_similar` and `search_from_time` give the query and each hit an
`interpretation_revision`, and `explain_match` gives `interpretation_revisions` for both recordings (#608). Compare
amplitudes across recordings only with their revisions in view. The field is absent on older servers, when the
collection has no history, or when the role cannot read it completely (no `SELECT` on the history table, no `EXECUTE`
on `morlet_interpretation_revisions` or `morlet_interpretation_history_complete`, or row policies other than
MorletDB's own); absent never means revision 0 or unchanged. Distances and order are unaffected.

## Bounding agent load

`MORLET_MCP_MAX_CONCURRENT` is an optional guard that caps the tool calls running at once across all MCP server
processes on one database (default 0, no cap). A call waits up to `MORLET_MCP_QUEUE_MS` (default 2000) for a slot and is
then refused with the code `busy`. A refusal means the question was not answered: it is never an empty or negative
result, and an agent should retry later.

The cap bounds concurrency. It has not been shown to protect ingest latency, and we do not recommend a particular value.
Under load, a low cap can refuse many calls, so if you set one, watch both ingest lag and the `busy` rate on your own
workload.

Slots are PostgreSQL session advisory locks, released when a client disconnects or crashes. A running call uses one
extra connection to hold its slot; a waiting call holds none between attempts. If you set a `CONNECTION LIMIT` on the MCP
role, make it at least twice the cap plus a few for waiters' attempts, or admitted calls can fail to connect.

The cap limits accidental load. A role that can connect can take these locks directly, so it is no defense against a
hostile client. If a slot's session is terminated while its call runs, that call continues outside the cap. A client that
gives up while queued can still run its call if a slot frees within the queue time.

## Check an installation

```sh
DATABASE_URL=... python tools/mcp/smoke_stdio.py public.r2 PB01.d14.0 7579648
```

This starts the server over stdio as an MCP client would, lists its tools and runs the steps above.

## Spectra here, in SQL and in MorletDB Studio

For the on-demand MCP measurements, `std` is the population standard deviation and `kurtosis` is
the Pearson fourth standardized moment. A constant has zero standard deviation and undefined
kurtosis (`null`). An all-zero interval also has undefined crest factor. Adjacent floating-point
values can have a nonzero spread even when the exact mean lies between representable values.

The spectrum in interval statistics needs at least 16 samples and positive non-DC energy after
applying the Hann window. The separate `envelope_spectrum` tool requires at least 256 samples.
For example, a positive impulse at the first sample and its negative at the last can have nonzero
RMS but zero windowed energy. In that case the interval keeps its time-domain statistics and
omits the spectral fields. A mixed `trend` leaves those band cells blank and skips change detection
on incomplete columns. A comparison requiring unavailable spectral evidence reports an error.
Background estimates need at least three windows with spectra.

Absolute power in squared units can round to zero for a very small signal. Energy fractions,
relative envelope levels and comparison ratios use scaled values or amplitudes so they can
remain meaningful in this case. For example, doubling a nonzero waveform raises the overall
power ratio by about 6.02 dB. A zero amplitude on either side leaves the ratio undefined.
These calculations run at read time. They require no migration or refresh of stored data.

Three places compute spectra; their numbers are not interchangeable.

- **These MCP tools** (`describe_interval`, `envelope_spectrum`, `compare_intervals`, `trend`) read the samples of the
  intervals and compute in the MCP server: one Hann-windowed transform per measured interval, without Welch averaging.
  `trend` measures each point separately, and `compare_intervals` measures the interval and its reference or
  background windows separately. `band_power` is each band's variance in unit², and `band_energy_fraction` its
  dimensionless share; envelope levels are dB above the envelope spectrum's median. They work on any SQL version the
  server supports.
- **The SQL functions** `morlet_spectrum`, `morlet_envelope_spectrum`, `morlet_spectrogram` and
  `morlet_interval_indicators` (experimental, SQL 0.3.19) compute in the database with Welch averaging, a chosen window
  and scaling, and report peak or RMS amplitude in the recording's unit or a PSD, with segment, resolution and
  interpretation revision ([spectral analysis](spectral-analysis.md)). The MCP server does not call them yet; an
  agent with SQL access can.
- **Studio's assistant** ([MorletDB Studio](../tools/viewer/README.md#assistant-optional)) is a separate agent inside
  Studio, not an MCP client. Its spectrum and indicator tools call the SQL functions above, and only at the
  "computed results" data access level; its other tools return metadata or compute fault frequencies from the
  geometry given. None reads or sends stored samples.

So an amplitude from `morlet_spectrum` and a level from `envelope_spectrum` describe the same interval on different
scales; compare like with like.

## Notes

- **Speed:** with SQL 0.3.2 (`morlet_search_similar`), search uses probe search where it is enabled
  (tens of milliseconds); older servers use exact search (about 1 s on 235,000 windows).
- **Where the window starts matters:** moving the query window by a few seconds changes which hits rank first,
  and not in a way that is easy to reason about. On the demo data (203 queries from 52 catalogued earthquakes,
  share of the top 10 overlapping a catalogued event), starting 15 s before the onset gave 0.278, 6 s after
  0.280, 2 s before 0.217, and the 41 s with most energy 0.194. Merging searches with the window moved by up
  to 10 s (`shifts=2`, 2 s before the onset) gave 0.318. `search_from_time` does exactly that, so agents need
  not choose. These numbers come from the development data the choice was made on; they are not a held-out
  result.
- **Window length:** search intervals must have the stored window length, 4,096 samples unless built
  otherwise; `list_collections` shows it.
- **Scope:** the server reads only. Importing, labelling and building search structures stay with the
  operator.
- **UTC times:** every `*_utc` a tool reports is derived from the sample offset. For recordings with
  [time anchors](clock-drift.md) (SQL 0.3.13; the importer writes them from a source's own timestamps) it comes from
  the anchors, and the result says `time_basis: anchors` with `time_uncertainty_s`, the largest error of its
  times. When any of those times lies outside its block's anchors the result also has `time_extrapolated: true`,
  and when the anchors are estimates without a clock bound `time_assumes_linear_clock: true` (the uncertainty is then
  not a bound); `time_note` says both in words, as in `locate_time`. Otherwise it is start + declared rate. Exception: `coverage`'s first, last and gap times per group have no
  sample offsets and stay start + rate. The server remembers for 60 s that a collection has no anchor
  table, so anchors enabled meanwhile show up within a minute.
