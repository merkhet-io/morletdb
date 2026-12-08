# Triggered captures (design, #688)

Status: **accepted 2026-11-30 (owner); server SQL implemented in SQL 0.3.21, and the embedded edition in file
format 2 with the Python SDK's local store, both experimental.** Studio follows. Related: capture file import #626, sub-nanosecond time
#627, many short recordings #629, typed metadata #207, the storage guard #689.

## Decisions (owner, 2026-11-30)

1. The capture model below is agreed.
2. Embedded edition: **file format 2** (option a below), with the acquisition and capture tables and, from #689, the
   declarative retention policy and its audit table. Format-1 files stay readable.
3. Retention of captures follows the configured-policy decision in #689.

The server SQL is described in [What SQL 0.3.21 implements](#what-sql-0321-implements); the sections before it are
the design as agreed.

## The problem

Many devices don't stream. They record a **triggered capture** and are armed again after each readout. A capture is
a short buffer of a few channels, split into a pre-trigger and a post-trigger part. Devices that work this way:

- servo-drive trace functions, typically 8 channels of a few thousand values each, about one second at 8 kHz;
- digital oscilloscopes and digitizers;
- DAQ systems in trigger mode;
- end-of-line test benches.

Some of these devices also have a continuous **trend** mode with dropped samples.

Today a capture can be stored as recordings grouped by an acquisition, but each adapter invents its own conventions.
Nothing records which captures belong together, where the trigger is, whether a capture is complete, or whether
triggers were missed. Without that, comparing today's capture with last month's means trusting naming conventions.

## What stays as it is

- **Recordings stay contiguous.** A capture is never appended to the end of an earlier one: the samples between two
  captures were never recorded, and concatenating them would claim they were.
- **No new chunk or file format for the server.** Chunks, envelopes, interval statistics and spectral functions work
  on capture recordings unchanged.
- **Zero-based, half-open sample intervals.** "Relative to the trigger" is a presentation, not a second coordinate
  system.

## Model

```
capture series ──< capture ──1:1── acquisition ──< channel recording (one per role)
        │                │
        └──< setup (by fingerprint)
```

### One trigger event is one acquisition

- **Channels.** Each captured channel is a recording in the acquisition, under its role.
- **Acquisition time.** Zero is the trigger, so a channel's `offset_ns` is minus its pre-trigger duration. Offsets
  are signed `bigint`; for a rate that does not divide 1 s evenly, the offset is rounded to the nanosecond and the
  rounding is recorded as `offset_uncertainty_ns`.
- **Existing functions apply.** Acquisition reads, `morlet_compare_acquisition`, context and labels work unchanged.
- **Not a synchronous group.** The existing synchronous append (`morlet_declare_sync`,
  `morlet_append_acquisition_raw`) needs equal rates, offset 0, a shared DAQ clock, equal ends and equal lengths. A
  capture breaks those rules: its offsets are negative, roles may have different rates, and an incomplete buffer may
  leave roles with different lengths. Captures therefore get their own append (below), which writes every role in one
  transaction with the ordinary per-recording append rules.
- **Recording metadata carries the capture keys** (`{"capture": {"series": …, "fingerprint": …}}`). The existing
  `metadata_filter` (`@>`) in search then restricts a search to a series or a setup without new search code.

### Capture series

A series is one device position measured by one capture configuration over time, for example axis 3 of a machine,
or a test bench station. It is a row in a new companion table, not a collection (too coarse, and a collection costs
DDL) and not free-form metadata (it needs uniqueness and an index). Its columns: `series_id`, `machine`, a `kind`
(`triggered` or `trend`), and device provenance (vendor, model, serial, firmware) as typed metadata (#207).

### Setup and fingerprint

The setup is everything that makes two captures comparable sample for sample:

- per role: channel, unit, sample rate, quantum, source signal identifier;
- the buffer length and the pre-trigger length;
- the trigger condition (source signal, edge or condition, level, hysteresis, as the device reports them).

The **fingerprint** is the SHA-256 of the setup's canonical JSON ([RFC 8785](https://www.rfc-editor.org/rfc/rfc8785)),
so that the server, the embedded edition and the SDK compute the same value. RFC 8785 serializes numbers as IEEE-754
doubles, which can round a decimal. So the setup holds no non-integer JSON numbers:

- Every quantity that is not a small integer (sample rates, quanta, trigger levels, hysteresis) is a **string in
  normalized decimal form**: an optional minus sign, no exponent, no leading zeros, no trailing fractional zeros and
  no trailing point (`"25600"`, `"0.001"`, `"-1.5"`). Writers normalize before hashing and refuse anything that
  isn't a finite decimal.
- Integers (buffer and pre-trigger lengths, counts) are JSON integers below 2^53. Setups are stored once per fingerprint.
A series can change its setup over time, and every capture names its fingerprint.

- **Comparisons default to captures with the same fingerprint.** Comparing across fingerprints needs an explicit
  flag, and the result lists the fields that differ.
- **Firmware and device serial are provenance, not setup.** A firmware change does not change the fingerprint, but
  comparisons report it (a swapped drive is something an investigator needs to see).

### The capture row

| Column | Meaning |
|---|---|
| `series_id`, `epoch`, `seq` | The idempotency key, enforced by a unique constraint on these columns (and on `series_id, trigger_utc_ns` when `seq` is NULL). `seq` is the device's capture counter; `epoch` changes when the counter restarts (a reboot or a counter reset; the adapter supplies a boot ID or similar). Without a device counter, `seq` is NULL and missed triggers are reported as unknown, never as zero. |
| `acquisition_id` | Opaque, generated by the append (for example a hex digest of the key's components, each length-prefixed), never parsed. Retries find the capture by its key, not by a name assembled from text that may contain separators. Recording IDs are derived from it and the role in the same way. |
| `fingerprint` | The setup. |
| `trigger_utc_ns`, `trigger_uncertainty_ns`, `clock_source` | The trigger time in UTC nanoseconds. The acquisition's `origin_utc` is only microseconds, so the exact value lives here. |
| `trigger_sample` | The pre-trigger length in samples of the reference role. It is equal for all roles when they share a rate. |
| `complete` | False when the device returned fewer samples than the setup's buffer length (a partly filled buffer). Only the valid samples are stored; nothing is padded. |
| `received_at` | When the capture was written, for latency and missed-capture analysis. |

### Missed and incomplete captures

- **Missed triggers.** A jump in `seq` within an epoch means captures were missed. `morlet_capture_gaps` reports the
  ranges, so "no capture" stays distinguishable from "no event". This is the same rule as missing evidence in search.
  Across an epoch change the number of missed captures is unknown, and that is what gets reported.
- **Incomplete buffers** are stored with `complete = false` and listed as such. Comparisons skip them unless asked.

### Trend mode with dropped samples

A trend stream is a series of kind `trend`. Each gap-free stretch is one acquisition, as after any gap today. Between
stretches, the expected number of samples from rate and time gives a **drop count with its uncertainty**, which is
reported, never filled. Samples that are not on a uniform grid within a stretch are refused, not resampled. If the
grid only jitters, [time anchors](clock-drift.md) can record the timing, as for other sources.

## API sketch (PostgreSQL; the SDK follows the same shape)

| Function | Does |
|---|---|
| `morlet_enable_captures(collection)` | Creates the series, setup and capture companion tables (needs acquisitions). Row-level security follows the collection's, in both enablement orders, as for every companion table. |
| `morlet_create_capture_series(collection, series_id, machine, kind, provenance, extractor)` | Idempotent; a conflicting retry fails. `extractor` is fixed per series: `morlet-energy-v1` (default) stores feature segments for segment search; `none` stores raw samples only, for faster appends and less storage (#697). Envelopes can be built for either. |
| `morlet_append_capture(collection, series_id, epoch, seq, trigger_utc_ns, trigger_uncertainty_ns, clock_source, trigger_sample, setup, roles, samples, complete)` | One transaction: stores the setup if new, then creates the acquisition, one recording per role (with its own rate and length), the memberships with their offsets, the samples (one append per role, all in this transaction) and the capture row. An identical retry returns false; a conflicting one fails; an interrupted call leaves nothing. |
| `morlet_list_captures(collection, series_id, t_from, t_to, fingerprint, only_complete, limit)` | Captures in time order, with gap markers. |
| `morlet_capture_gaps(collection, series_id, t_from, t_to)` | Missed ranges per epoch, and unknown spans. |
| `morlet_compare_capture(collection, acquisition_id, previous, indicators, bands)` | Per role and indicator (RMS, peak, crest, kurtosis, band RMS): this capture against the previous N complete captures with the same fingerprint, as rank and robust deviation. With fewer than the minimum history it says so instead of returning a status. Each recording's indicators are cached per band set in `<c>_cap_indicators` (#699), so a long history is not decoded again on every call. A role with `SELECT` on the cache reuses cached indicators; with `INSERT` it also stores the ones it computes. Collections with memory levels and roles without `SELECT` compute the indicators every time. |

Search restricted to a series uses the existing envelope search with a metadata filter. Studio gets a capture list
(with missed and incomplete markers) and an overlay of captures aligned on the trigger.

## Answers to the issue's questions

1. **Acquisition per trigger, or a dedicated captures table?** Both. The acquisition carries the samples and
   everything the existing functions need. A small captures table adds the series key, sequence, fingerprint, exact
   trigger time and completeness, with an index on `(series_id, trigger_utc_ns)`. This also settles the context
   model's open question 3 for captures: one acquisition per gap-free span.
2. **Scale.** One capture a minute is 525,600 acquisitions a year per series. With 8 roles, that is 4.2 million
   recordings, plus their membership and capture rows.
   - The catalogue rows (recording, membership, acquisition, capture) are small next to the samples (8 × 8192 values
     per capture), but it is not free. Recording lookups, envelope builders that iterate recordings, steward
     accounting and search candidate selection all scale with the recording count.
   - **#629 should add a "many short captures" case** (10^6 recordings of 8192 samples) before this design is frozen.
     If per-recording costs dominate, the fallback is batching builder work per series, not changing the storage
     model.
3. **What is a series?** A new key in its own table, as above.
4. **Trigger-relative time.** Acquisition time already puts the trigger at 0, so the acquisition functions accept
   negative pre-trigger times. The recording-level time-to-sample functions stay UTC- and sample-based. The MCP server
   gets a read-only capture listing later.
5. **Below one nanosecond (#627).** The trigger time is stored in nanoseconds with its uncertainty. Captures above
   1 GS/s would keep exact sample positions, but their absolute trigger time is limited to 1 ns. That limit is
   documented, not worked around.
6. **Which rates.** This design covers the rates recordings accept today: 128 Hz to 200 kHz. That covers drive
   traces, vibration and most test-bench channels. Faster captures (digitizers, GS/s oscilloscopes) need the
   rate-validation and core changes tracked in #626 and #629 first. The capture model itself does not depend on the
   rate.

## Embedded edition (decided: file format 2; implemented)

The SQLite file format 1 has recordings and chunks only, and its readers refuse any other `user_version`. Captures
there need acquisitions, memberships and the capture tables. The options were:

- **(a) File format 2 (chosen, 2026-11-30).** It adds those tables. Format-2 files need a library that knows format
  2, and format-1 files stay readable forever, as promised. This is an explicit format-version decision under
  AGENTS.md.
- **(b) Optional tables inside format 1.** Older libraries would read the samples but not see the capture structure.
  It is less honest about what a file contains.

Captures are ingested on the edge, often by the embedded edition, so this work gates the SDK and device adapters. The
setup validation and canonical JSON are in `morlet_core::capture`, so the embedded edition computes the same
fingerprints as the server.

**Implemented** in `crates/morlet-sqlite` (tables in [file-format.md](file-format.md#capture-tables-688)) and
the Python SDK (`LocalStore.create_capture_series`, `append_capture`, `list_captures`, `capture_gaps`,
`compare_capture`, `capture_fingerprint`), with the server's rules for validation, IDs, offsets, retries, gaps and
comparison. Differences:
- duplicate member names in a setup are refused (the server's `jsonb` cannot see them);
- the embedded edition stores no feature segments, like a server series with extractor `none`, so its series take no
  extractor;
- `compare_capture` has no bands yet, and computes the indicators on every call (no cache);
- no row-level security: a file is one owner's;
- retention deletes recordings by policy ([embedded edition](embedded-edition.md)); a capture's acquisition and
  capture row go with its last recording. A rule with `"match": {"metadata": {"capture": {"series": ...}}}` and
  `max_count` limits recordings, not captures: each role is one recording, so a series with several roles keeps
  `max_count / roles` whole captures only when `max_count` is a multiple of the role count; otherwise the oldest kept
  capture can keep some of its roles.

## Retention

The natural policy for captures is "keep the last N, or N days, but keep labelled ones". It deletes raw samples, so
it falls under the steward's rule that deletions need an approved plan. Captures follow the configured-policy decision
in #689; until that policy exists, they follow the existing retention tools. Deleting a capture's acquisition deletes
its capture row; its series and setup stay.

## What SQL 0.3.21 implements

Experimental (see [api-stability.md](api-stability.md)); the changelog lists every change.

```sql
morlet_enable_captures(collection regclass) RETURNS void
morlet_create_capture_series(collection regclass, series_id text, machine text, kind text,
  provenance jsonb DEFAULT '{}', extractor text DEFAULT 'morlet-energy-v1') RETURNS boolean
morlet_append_capture(collection regclass, series_id text, epoch text, seq bigint, trigger_utc_ns bigint,
  trigger_uncertainty_ns bigint, clock_source text, trigger_sample bigint, setup jsonb, roles text[],
  samples bytea[], complete boolean, metadata jsonb DEFAULT '{}') RETURNS boolean
morlet_list_captures(collection regclass, series_id text, t_from bigint, t_to bigint, fingerprint text DEFAULT NULL,
  only_complete boolean DEFAULT false, lim integer DEFAULT 1000)
  RETURNS TABLE(acquisition_id, epoch, seq, trigger_utc_ns, trigger_uncertainty_ns, clock_source, trigger_sample,
    reference_role, setup_fingerprint, complete, received_at, gap_before, missed_before)
morlet_capture_gaps(collection regclass, series_id text, t_from bigint, t_to bigint)
  RETURNS TABLE(kind, reason, epoch_before, epoch_after, first_missed, last_missed, missed,
    acquisition_before, trigger_before_ns, acquisition_after, trigger_after_ns)
morlet_compare_capture(collection regclass, acquisition_id text, previous integer DEFAULT 20,
  bands float8[] DEFAULT NULL)
  RETURNS TABLE(role, indicator, value, history, rank, median, mad, robust_deviation, status)
morlet_capture_fingerprint(setup jsonb) RETURNS text
```

**Tables.** `morlet_enable_captures` needs acquisitions (`morlet_enable_acquisitions`) and encoded chunks, and creates
`<c>_capture_series` (`series_id`, `machine`, `kind`, `provenance`, `extractor`, `created_by`, `created_at`),
`<c>_capture_setups` (`fingerprint` primary key, `setup`; a check recomputes the fingerprint from the setup) and
`<c>_captures` (the columns of the table above plus `reference_role`), with unique `(series_id, epoch, seq)`, unique
`(series_id, trigger_utc_ns)` where `seq` is NULL, and indexes on `(series_id, trigger_utc_ns)` and
`(series_id, fingerprint, trigger_utc_ns)`. Times are UTC nanoseconds; `[t_from, t_to)` is half-open.

**Setup.** A JSON object of objects, arrays, strings and integers of magnitude below 2^53; booleans, null and
non-integer numbers are refused.
- `roles` (required, not empty) maps each role to an object with `rate_hz` (a positive normalized decimal string),
  `buffer_samples` (1..4,194,304) and `pretrigger_samples` (0..`buffer_samples`). `channel`, `unit` and `source`
  are strings when present, and `quantum` a positive normalized decimal string.
- `buffer_samples` is capped at the limit of `morlet_interval_indicators` (4,194,304 samples per interval), so every
  stored capture can be compared as a whole; a larger setup is refused with that message rather than compared in
  pieces. Longer buffers would need indicators merged exactly from parts, which kurtosis and band RMS do not offer.
- `trigger`, when present, is an object; its `level` and `hysteresis` are normalized decimal strings when present.
- Other members are free (they are part of the fingerprint). The server can only check the decimal form of the
  quantities it knows by name; writers normalize the others themselves.
- Normalized decimal: `-?(0|[1-9][0-9]*)(\.[0-9]*[1-9])?`, and not `-0`.
- The argument is `jsonb`, so PostgreSQL resolves duplicate member names (the last wins) before validation; the
  embedded edition and the SDK must refuse them.

**Fingerprint.** The lowercase hex SHA-256 of the UTF-8 bytes of the setup's RFC 8785 canonical JSON. For this
restricted shape that is: members sorted by the UTF-16 code units of their names, no whitespace, strings escaped as
ECMAScript does (`\"`, `\\`, `\b`, `\t`, `\n`, `\f`, `\r`, other controls as `\u00xx`, everything else literal),
integers in plain decimal. The canonical form is computed by `morlet_core::capture` (no dependencies), the hash by
PostgreSQL's `sha256`. The tests hold hand-written canonical strings and their digests computed with Python's
`hashlib`.

**Identifiers.** The acquisition ID is the hex SHA-256 of the parts `capture`, `seq`, series, epoch, seq (or
`capture`, `time`, series, trigger time when `seq` is NULL), each part written as its UTF-8 byte length (4 bytes,
big-endian) followed by its bytes. A role's recording ID is the same digest of `capture-role`, the acquisition ID and
the role. Neither is ever parsed.

**Append.** One transaction, in this order: validate; look the key up and compare (see retries); store the setup if
it is new; create the acquisition (machine from the series, `origin_utc` the trigger time floored to the
microsecond); one recording per role with the setup's rate, `channel` (default: the role), `unit` (default empty) and
`quantum` (default 1), with the series' extractor (rates outside 128 Hz..200 kHz are refused before anything is
written, for every capture series); one membership per role; the samples per role through `morlet_append_chunks_raw` (the ordinary append
rules, not the synchronous group); then the capture row. Any error leaves nothing.
- **Reference role and offsets.** `roles[1]` is the reference role, stored as `reference_role`; `trigger_sample` must
  equal its `pretrigger_samples`. Each role's `offset_ns` is minus `pretrigger_samples / rate_hz` in nanoseconds,
  computed exactly from the decimal rate and rounded half up; `offset_uncertainty_ns` is 0 when that is exact and 1
  otherwise. `clock_source` is the given one (`daq`, `wallclock` or `controller`).
- **Incomplete buffers.** A complete capture has `buffer_samples` samples in every role; an incomplete one has fewer
  in at least one role (possibly none), never more. Samples are stored as given, not padded: an incomplete buffer is
  taken to miss samples at its end. A buffer that lost pre-trigger samples cannot be expressed yet.
- **Metadata.** Every recording and the acquisition get `{"capture": {"series": ..., "fingerprint": ...}}`, merged
  with the optional `metadata` argument (which may not contain `capture`). Row-security policies on the recordings
  table usually read a metadata key, such as a tenant, so a writer under such a policy passes it here.
- **Retries.** The key is `(series_id, epoch, seq)`, or `(series_id, trigger_utc_ns)` when `seq` is NULL. A call
  whose key exists returns false when everything else is identical: epoch, times, uncertainty, clock source, trigger
  sample, reference role, fingerprint, completeness, metadata, the set of roles and every role's samples bit for bit
  (signed zero included). Anything else fails. Concurrent identical calls wait for each other and the second returns
  false. A capture whose samples were since compacted or deleted cannot be verified, so a retry of it fails.
- **Series kinds.** `morlet_append_capture` takes `triggered` series only; a `trend` series can be created, but
  stretches of trend data are not implemented yet.

**Published buffers (SQL 0.3.22).** Once a capture is stored, ordinary append APIs cannot extend its member
recordings. This also applies to incomplete captures: their shorter buffers are the captured evidence, not an open
stream. Identical retries remain no-ops. To record another buffer, append a new capture with its own identity.
The embedded edition enforces the same rule. This is an API integrity guard, not an authorization boundary against
owners who alter managed tables or disable triggers.

**Gaps.** `morlet_list_captures` and `morlet_capture_gaps` compare each capture with its predecessor in the series
(by trigger time, whatever its setup or completeness, also before `t_from`). Within an epoch, a jump in `seq` is
`missed` with its range and count; an epoch change, a capture without `seq`, or a `seq` that does not increase is
`unknown`, never zero. The list marks the series' first capture with NULL. Nothing is reported before the first
capture or after the last one in the range.

**Compare.** For each role of the capture and each indicator (`rms`, `peak`, `crest_factor`, `kurtosis`, and
`band_rms[low,high)` per band, from `morlet_interval_indicators` over each recording's samples), against the
`previous` latest complete captures of the same series and fingerprint before it in trigger order:
- `rank` is 1 + the number of history values below the value;
- `median` and `mad` (median absolute deviation) describe the history, and `robust_deviation` is
  0.6745 × (value − median) / MAD;
- `status` is `within` (|deviation| ≤ 3.5), `outside` (above, or a value that differs from a history whose MAD is 0),
  `insufficient_history` (fewer than 5 history values; no deviation) or `undefined` (no value, for example the
  kurtosis of a constant signal);
- band RMS needs at least 16 samples per recording;
- the capture itself may be incomplete, while its history holds complete captures only;
- a rank and a deviation describe the history; they are not a diagnosis.

**Row-level security** (`morlet_enable_row_security`, in either order with `morlet_enable_captures`):
- a capture row is visible and writable through a visible channel of its acquisition, as the acquisition is;
- a series is visible to the role that created it (`created_by`, set by the database) and to roles that see one of
  its captures, and only its creator's name can be written;
- a setup is visible through a visible capture that uses it. Inserting one is allowed, because the table's check
  recomputes the fingerprint; a writer whose setup another tenant already stored reuses that row without seeing it;
- under row security, the gap functions count only visible captures, so a capture the caller cannot see shows as
  missed. Captures of one series normally belong to one tenant.

Not yet implemented from the sketch: comparing across fingerprints with a list of differing fields, reporting
firmware changes in comparisons, choosing indicators, the MCP listing and Studio, and trend stretches.

## Plan

1. ~~Agree on this note **(owner)**~~: agreed 2026-11-30 (decisions above).
2. Add the #629 "many short captures" measurement case and run it as a development measurement.
3. ~~SQL: companion tables, `morlet_append_capture` and the read functions~~: SQL 0.3.21, with tests for identical
   and conflicting retries, rollback in the middle, incomplete buffers, sequence gaps, epoch changes, row-level
   security with non-owner roles in both enablement orders (`tests/capture_rls.sh`), upgrade and fresh install.
4. ~~Embedded edition (file format 2), then the SDK~~: implemented (local store); the server SDK follows.
5. Studio: capture list and trigger-aligned overlay.

## Not in scope

Device drivers and vendor adapters, resampling or gap filling, continuous GHz streaming (#629), and spectra stored as
results (#628).
