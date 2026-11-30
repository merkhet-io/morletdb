# Triggered captures (design, #688)

Status: **proposal, for review.** Nothing here is implemented. Decisions marked **(owner)** need the maintainer's
agreement before code. Related: capture file import #626, sub-nanosecond time #627, many short recordings #629,
typed metadata #207, the storage guard #689.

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
| `morlet_create_capture_series(collection, series_id, machine, kind, provenance)` | Idempotent; a conflicting retry fails. |
| `morlet_append_capture(collection, series_id, epoch, seq, trigger_utc_ns, trigger_uncertainty_ns, clock_source, trigger_sample, setup, roles, samples, complete)` | One transaction: stores the setup if new, then creates the acquisition, one recording per role (with its own rate and length), the memberships with their offsets, the samples (one append per role, all in this transaction) and the capture row. An identical retry returns false; a conflicting one fails; an interrupted call leaves nothing. |
| `morlet_list_captures(collection, series_id, t_from, t_to, fingerprint, only_complete, limit)` | Captures in time order, with gap markers. |
| `morlet_capture_gaps(collection, series_id, t_from, t_to)` | Missed ranges per epoch, and unknown spans. |
| `morlet_compare_capture(collection, acquisition_id, previous, indicators, bands)` | Per role and indicator (RMS, peak, crest, kurtosis, band RMS): this capture against the previous N complete captures with the same fingerprint, as rank and robust deviation. With fewer than the minimum history it says so instead of returning a status. |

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

## Embedded edition **(owner)**

The SQLite file format 1 has recordings and chunks only, and its readers refuse any other `user_version`. Captures
there need acquisitions, memberships and the capture tables. The options:

- **(a) File format 2 (recommended).** It adds those tables. Format-2 files need a library that knows format 2, and
  format-1 files stay readable forever, as promised. This is an explicit format-version decision under
  AGENTS.md.
- **(b) Optional tables inside format 1.** Older libraries would read the samples but not see the capture structure.
  It is less honest about what a file contains.

Captures are ingested on the edge, often by the embedded edition, so this decision gates the SDK and device
adapters.

## Retention

The natural policy for captures is "keep the last N, or N days, but keep labelled ones". It deletes raw samples, so
it falls under the steward's rule that deletions need an approved plan, and under the ring-buffer decision in #689:
option (c) there would allow a configured rolling policy for capture series only. Until that decision, captures
follow the existing retention tools.

## Plan

1. Agree on this note **(owner)**: the model, the fingerprint rule and the embedded-edition format option.
2. Add the #629 "many short captures" measurement case and run it as a development measurement.
3. SQL: companion tables, `morlet_append_capture` and the read functions. Tests:
   - identical and conflicting retries, rollback in the middle;
   - incomplete buffers, sequence gaps, epoch changes;
   - row-level security with a non-owner role in both enablement orders;
   - upgrade and fresh install.
4. SDK and embedded edition (after the format decision).
5. Studio: capture list and trigger-aligned overlay.

## Not in scope

Device drivers and vendor adapters, resampling or gap filling, continuous GHz streaming (#629), and spectra stored as
results (#628).
