# Changelog

## Unreleased

For existing databases, [update the extension](docs/compatibility.md#numerical-changes-sql-0323)
after installing the new files. Fresh installations default to SQL 0.3.23.

- New recordings can select [centered Morlet v2 features](docs/morlet-extractor.md) and new context
  histories can select [centered segment values](docs/context-workflow.md) independently (#756, #757).
  Defaults, old checkpoints, stored values, search envelopes and encoded chunks are unchanged.
- [Exchange import](docs/exchange-format.md) keeps the stored extractor by default, including raw-only
  recordings (#771). Both Python importers accept the v2 extractors.
- [Spectral analysis](docs/spectral-analysis.md) preserves small deviations and tiny amplitudes, removes
  constant offsets more accurately and rejects envelope bands with fewer than two usable FFT bins (#758–#762).
  Constant intervals return NULL skewness and kurtosis. Capture indicators use a new cache version.
- History ranking selects the middle values once per active column and skips unused work (#763–#765).
  Experimental `morlet_compare_summary_detail` exposes the rank denominator alongside the existing fields.
- [Development trials](evaluation/numerical_review/RESULTS.md) measure envelope boundaries, aliasing and
  Rice parameter refinement (#766–#768). Lean checks the median deletion rule and the Rice candidate bound.

## 0.4.0-beta.12

**The twelfth beta: a faster FFT with identical output, fewer embedded append stalls, and a side-by-side view in
Studio.** SQL version 0.3.22, unchanged from 0.4.0-beta.11: no `ALTER EXTENSION` is needed. Python SDK 0.1.0b10 (its
platform wheels carry the embedded edition and `morlet-core`, which both changed; the SDK's Python code is
unchanged). The chunk format, the embedded file formats, the codec and the stored envelopes
(`xc-envelope-f16-v1`) are unchanged, so nothing needs rebuilding.

- The FFT in `morlet-core`, which every Fourier transform in the database uses (search envelopes, spectrum,
  spectrogram, envelope spectrum), is faster with bit-identical output (#737, #738). Butterflies now run block by
  block instead of one twiddle at a time, and twiddles come from a per-thread table (at most eight tables, by size and
  direction) instead of `sin_cos` in every stage. A test keeps the previous function as a reference and compares
  every output bit for all sizes up to 2^17 on the platform it runs on. The Lean proofs state their premises: the
  reordering equals the old order for any arithmetic, given table entries equal to the old twiddles (`fft_eq`); those
  angles are equal in a binary64 model of round-to-nearest-even for every size up to 2^17 (#742); over a commutative
  ring with n = 2^m and ω^(n/2) = −1 the FFT computes the DFT, and with ω·ω′ = 1 and c·n = 1 the inverse inverts it
  (#743); and the Lean model matches Rust's output bit for bit on a fixture (#744). The values of `sin_cos` come from
  the platform and are outside every proof. In the frozen E737 run on a Raspberry Pi 3B+, a full
  envelope build inside PostgreSQL took 46.3 s instead of 70.0 s (median of 6; backend CPU 33.0 s instead of 63.1 s)
  with identical envelopes; spectra with 16k-64k segments were 2-2.6x faster in development measurements on small
  machines, and servers at the default window about 1.4x ([evaluation/fft_737](evaluation/fft_737/RESULTS.md)).

- Studio (`tools/viewer`): a side-by-side view of a query window and a precedent (first slice of #574, #733). Find
  similar uses the SDK's read-only investigation snapshot (`Client.investigate`, as the MCP server does); each pane
  keeps its own recording and zero-based half-open sample interval, the scorer lag from `explain_match` can align the
  precedent's drawing (off by default; data is never resampled), overviews are labelled as overviews and missing raw
  samples are drawn as unavailable. Without the SDK it falls back to the plain search and says so.

- Embedded edition (#705): WAL checkpoints run on a background thread with its own connection, which holds no lock
  an append waits for; once at most 1 MiB is left, the append connection copies the rest just before its next write
  transaction, so that the write-ahead log starts over (a reader on an older snapshot can delay that). On a Raspberry
  Pi 3B+ with an SD card and `durability="normal"`, 5,000 triggered captures took 1,980 s instead of 4,211 s and the
  append p95 above 425 MB fell from 4.6 s to 0.49 s (one development measurement, of a revision that copied the rest
  right after the commit); single appends can still stall for tens of seconds once the file approaches the device's
  RAM size. Durability is unchanged.

- Formal verification, no runtime change: bit-exact read-back of any sample range across chunk boundaries (#735),
  and the FFT proofs above (#738, #742-#744). Blog: the FFT work and a partial port to pgrust (#736, #746, #747).

## 0.4.0-beta.11

**The eleventh beta: correctness fixes for probe search and captures, and TsFile import.** SQL version 0.3.22, with
an update script from 0.3.21: run `ALTER EXTENSION pg_morlet UPDATE` after installing. The update replaces
`morlet_probe_search`, `morlet_build_envelopes` and `morlet_enable_captures`, adds the capture append guard and its
installer, and installs the guard on existing capture collections; it
rewrites no data, but installing the guards takes a table lock that blocks ingestion briefly, so run it away from
active ingestion. Python SDK 0.1.0b9 (embedded reads by recording id). The chunk format, the embedded file formats
and the codec are unchanged. An upgrade from the 0.4.0-beta.10 PostgreSQL 18 image was checked end to end: stored samples,
searches, time mapping, coverage and captures read the same before and after (PostgreSQL 17 and fresh installs
are covered by the CI upgrade tests).

Known limit, unchanged: on slow storage such as a Raspberry Pi's SD card, embedded appends stall during SQLite
checkpoints, more often as the file approaches the device's memory (#705); the embedded edition docs now say how to
size and retain files until it is fixed.

- Docs: the embedded edition documents a known limitation (#705). On slow storage, such as a Raspberry Pi's SD card,
  appends stall for seconds during SQLite checkpoints, more often as the file approaches the device's RAM size.
  The docs give a development measurement and how to size and retain files until it is fixed. No code change.

- MCP `locate_time` maps all recordings with time anchors in a fixed number of queries (part of #546). Before, it
  called `morlet_utc_to_sample` once per anchored recording, and `morlet_sample_utc` up to twice more for each, so
  a lookup over many anchored recordings meant many round trips; now the times, the bounds of the samples
  returned and the spans of the recordings it misses are three batched queries. Results are unchanged. Each
  recording's own mapping is still linear in its anchors; #546 stays open for that.

- `morlet_import.py` imports Apache TsFile, the file format of Apache IoTDB (#724), tree and table model, through the
  optional `tsfile` package (`tools/ingest/requirements-tsfile.txt`). Each numeric series at `--min-rate` or faster
  becomes a recording; its timestamps become time anchors, as for line protocol. Integers are stored as counts and
  floats bit for bit; series with NaN or infinite values and integers beyond 2^53 are refused and reported, not
  stored. The column's encoding is kept in the metadata, with a note where TsFile's own encoding is lossy for floats
  or known to be faulty. `--precision` is required for TsFile, which does not record its timestamp
  unit; for line protocol it still defaults to `ns`. Testing the format found three upstream defects, reported as
  apache/tsfile#1253 (CAMEL corrupts a page after a NaN), #1254 and #1255.

- Envelope builds no longer leave windows without probe rows when probe search is enabled during the build on a
  collection with episodic memory (#722). The window-by-window path, taken where an episode at level 1 or more
  overlaps the batch, kept the "probe search off" it had read before waiting for the enable's lock, so those
  windows stayed invisible to probe search (a lasting `probe_backlog`). It now looks again after the wait, as the
  batch path already did. `probe_enable_race.sh` covers both paths; on SQL 0.3.21 the new case left a backlog of 13
  windows. Existing backlogs are not filled by the update: `morlet_collection_status` shows them, and the
  statement in docs/runbooks.md fills them. Part of SQL 0.3.22 (the update script replaces
  `morlet_build_envelopes`; no data change).

- `morlet_import.py --probes` enables probe search after building the envelopes instead of before (#718). Each
  window added to an existing HNSW index is inserted into the graph one at a time, which made envelope builds about
  5.5 times slower (B10 saw 7-11 times). The importer now builds the envelopes first and then the index in bulk.
  On a collection that already has probe search, builds keep its index current, as before. Development measurement
  (synthetic data, 119,040 windows of 4096 samples, PostgreSQL 18, pgvector 0.8.7): builds ran at about 810
  windows/s with probe search enabled and about 4,360/s without; enabling it afterwards took 30 s with the default
  `maintenance_work_mem` of 64 MB and 11 s with 1 GB. The probe search documentation now gives this cost and how
  to handle large backfills. No SQL change.

- Probe search no longer slows down under selective filters (#717). The HNSW index applies a metadata or time
  filter after its scan, so a filter that admits few windows made every probe walk far into the graph (B10:
  766-1,021 ms where exact search took 12 ms). `morlet_search_envelope_probes`, `morlet_search_similar` and the
  other routed searches now also send a query to the exact search when eligible² ≤ 3 × probes × max(`per_probe`,
  100) × indexed windows (capped at `max_candidates`; with no planner estimate for the probe table only
  `exact_threshold` applies, as before); results on that path are exact. In a development measurement on
  synthetic data (238,080 windows), filters admitting 1/30 and 1/20 of the windows went from 268 and 118 ms to 34
  and 50 ms, while unfiltered and broad searches stayed on the index. `exact_threshold` 0 still forces the probe
  path. Part of SQL 0.3.22 (the update script replaces `morlet_probe_search`; no data change).

- Embedded reads no longer list every recording in the file (#716). `LocalStore.read`, `ingest` and `recording`
  looked the recording up by fetching and parsing all recordings, so a read cost grew with the number of recordings
  (about 20 ms per read with 2,000 recordings in a development measurement on an Apple M5 Max). They now fetch the
  one recording by its id: about 0.05 ms in the same file. New in Rust `Store::recording_json` and C
  `morlet_sqlite_recording_json` (an addition to ABI 1; same JSON object as the recording's element of
  `info_json`, -1 and "no recording ..." for an unknown id). With an older library the SDK falls back to the list.
  No file format or migration change.

- SQL 0.3.22 and embedded capture append guards (#710): complete and incomplete capture buffers cannot be
  extended through ordinary append APIs. Identical retries remain allowed. The SQL update installs guards on
  existing capture collections without rewriting samples; released migration scripts are unchanged. Trigger
  installation takes a table lock and blocks ingestion, so schedule the update away from active ingestion.

- Embedded retention refuses JSON numbers that would round before policy matching (#709), and compares accepted
  numbers by decimal value. Unsupported numbers or malformed JSON in any stored recording's metadata block
  the entire retention plan or apply until corrected, even if that recording would not be selected. A refused run
  deletes nothing; automatic retention can consequently refuse ingestion when the reserve is reached. Existing
  files need no migration.

## 0.4.0-beta.10

**The tenth beta: triggered captures, embedded file format 2 and a PostgreSQL 18 image.** SQL version 0.3.21, with an
update script from 0.3.20: run `ALTER EXTENSION pg_morlet UPDATE` after installing. The update adds functions,
replaces some, and **rewrites every stream collection's recordings table once** to add the `end_sample` column
(chunk tables are untouched), under an exclusive lock that blocks reads and writes of that table until it finishes:
plan the update for a quiet moment on large installations. Python SDK 0.1.0b8 (embedded captures,
retention and storage guard). **The release image is now PostgreSQL 18**, with a `-pg17` tag for existing volumes:
an existing volume does not start on the new main tag (entry below). **Embedded file format 2 is frozen** with this
release ([file formats](docs/file-format.md)); format 1 stays readable and writable. The chunk format and the codec
are unchanged. Triggered captures and the embedded edition are experimental.

Known limit: on a Raspberry Pi 3B+ with an SD card, embedded appends without a retention policy slow down once the
file approaches the device's memory (#705).

- **Capture comparison caches indicators (SQL 0.3.21, #699).** `morlet_compare_capture` computes each recording's
  indicators once per band set and stores them in a new companion table, `<c>_cap_indicators`, keyed by the
  recording's end. Later comparisons read them instead of decoding every history capture again, and the values are
  identical bit for bit. A cached row is used only while the recording's end is unchanged. Collections with memory
  levels do not use the cache. A role or transaction that cannot write (read-only, no `INSERT`, row security)
  computes as before. The table follows its recording under row security. `morlet_compare_capture` is now
  `VOLATILE`, because it may write the cache.
- **Capture series choose their feature extractor (SQL 0.3.21, #697).** `morlet_create_capture_series` takes an
  optional `extractor`: `morlet-energy-v1` (the default, as before) or `none`. A `none` series stores raw samples
  only: no feature segments and a small checkpoint, so appends are faster and need less storage. Envelopes and
  comparisons work the same. The extractor is part of the series: an identical call returns false and another one is
  refused. Rates outside 128..200,000 Hz are now refused before anything is written, for every capture series
  (stream recordings keep their own ranges per extractor).
- **Recording end as a generated column (SQL 0.3.21, #698).** Recordings tables gain `end_sample`, the checkpoint's
  `end` as a stored generated column. `morlet_collection_status`, `morlet_collection_storage`, `morlet_coverage` and
  `morlet_latest_per_stream` read it instead of decompressing every recording's checkpoint, which carries the
  extractor's carry-over samples. The results are unchanged. The update to 0.3.21 adds the column to every existing
  stream collection and **rewrites each recordings table once** (chunk tables are untouched).
  `morlet_add_recording_end(collection)` adds it to a collection restored from an older dump. Without the column, the
  functions fall back to the checkpoint. The metric bridge leaves the column out of a recording's specification.
- **Triggered captures in the embedded edition (file format 2, #688, experimental).** Format 2 now also holds
  acquisitions, their members (role, recording, offset to the trigger) and the capture series, setup and capture
  tables, with the server's model and rules: `create_capture_series`, `append_capture` (one transaction per
  capture; identical retries return False, conflicting ones fail, a failure leaves nothing), `list_captures`,
  `capture_gaps` and `compare_capture` (rms, peak, crest factor and kurtosis; band RMS is not yet in the embedded
  edition). Setups are refused when a member name repeats. As on the server, rates must lie in 128..200,000 Hz, the pre-trigger offset is exact for every decimal scale the server's `numeric` accepts (up to 16,383 decimals), `seq` and `trigger_uncertainty_ns` may be null but not omitted, and an append refused by validation (for example to a missing or trend series) is refused before a reserve-triggered retention policy can delete anything. Fingerprints, acquisition and recording IDs and offsets
  equal the server's bit for bit (tested with the server's vectors), and capture chunks use the server's 32,768-sample
  layout. Retention deletes a capture's acquisition and capture row with its last recording. In C:
  `morlet_sqlite_create_capture_series`, `morlet_sqlite_append_capture`, `morlet_sqlite_capture_query`. The format-2
  corpus (`testdata/morlet-file-2`) gains two captures; format 2 is frozen with this release, captures included.
  Files created as format 2 by development builds before this change get the capture tables when opened.
- **Triggered captures, server SQL (SQL 0.3.21, #688, experimental).** `morlet_enable_captures` adds capture series,
  setups (by fingerprint) and capture rows to a collection with acquisitions. `morlet_append_capture` stores one
  trigger event in one transaction: an acquisition with one recording per role (each with its own rate and length,
  offset by minus its pre-trigger duration, so the trigger is at time 0), the samples through the ordinary append
  rules, incomplete buffers unpadded, and the capture row keyed by `(series_id, epoch, seq)`, or by
  `(series_id, trigger_utc_ns)` when `seq` is NULL. An identical retry returns false while the stored samples are
  still present to compare (after compaction or deletion it fails), a different one fails, and any error leaves
  nothing. Setups hold at most 4,194,304 samples per role, the limit of `morlet_interval_indicators`.
  `morlet_list_captures` and `morlet_capture_gaps` report missed sequence ranges and unknown spans (epoch changes,
  no sequence number, a sequence that does not increase);
  `morlet_compare_capture` ranks a capture's indicators against the previous complete captures with the same setup,
  with a robust deviation, or says the history is too short. The setup fingerprint (`morlet_capture_fingerprint`) is
  the SHA-256 of its RFC 8785 canonical JSON, computed by the new `morlet_core::capture` module so the embedded
  edition will match it. `morlet_enable_row_security` covers the three new tables, in either enablement order
  (`tests/capture_rls.sh`). `ALTER EXTENSION pg_morlet UPDATE` adds the functions and replaces
  `morlet_enable_row_security`; no table changes. The embedded edition follows in file format 2 (entry above;
  [design and rules](docs/triggered-captures.md)).
- **Embedded edition: file format 2 and declarative retention (#689, experimental).**
  - **New files are file format 2:** format 1 plus a versioned retention policy, pins and a retention log
    ([file-format.md](docs/file-format.md)). `morletdb.open(path, file_format=1)` still creates format 1, a format-1
    file keeps its format until `upgrade_format()`, and format-1 files stay readable.
  - **Deletion only by policy.** Nothing deletes samples except a policy a person sets: a `morlet-retention/1` JSON
    document with rules that select recordings (metadata containment, channel, ID prefix) and limit their age,
    count or bytes.
  - **Protections:** pins, `keep` matchers, the newest `min_keep`, recordings still within `min_idle_s`, and
    recordings without a start time are never deleted.
  - **Running it:** `plan_retention()` shows what would go; `apply_retention()` deletes whole recordings, oldest
    first, in one transaction and logs each one with its row. With `"apply": "when_reserve_reached"`, the storage
    guard applies the policy before refusing a write.
  - **Space.** New files use incremental vacuum so that freed space goes back to the filesystem, and the guard counts
    free pages inside the file (`reusable_bytes`).
  - **Interfaces:** Rust `Store`, the C interface (additions to ABI 1: `morlet_sqlite_open_with`,
    `..._set_retention_policy`, `..._pin`, `..._retention` and others), Python `LocalStore`.
  - **Reference reader:** it reads formats 1 and 2, with a new corpus in `testdata/morlet-file-2`.
  - **Changed message:** reading a version-5 or version-6 chunk now says "not allowed in file formats 1 and 2".

- **Embedded edition: storage guard (#689, experimental).** `morletdb.open(path, min_free_bytes=...,
  min_free_percent=..., forbid_filesystem_of=[...])` refuses appends and new recordings that would leave less free
  space than the reserve (`StorageReserveError`; the refused transaction writes nothing, reads go on), refuses to
  open a file on the same filesystem as a forbidden path, and fails closed with `StorageIOError` when it cannot read
  the filesystem. `db.storage_status()` reports free and total bytes, the reserve, the file and WAL sizes and a
  state (`ok`, `warning`, `refusing`). `ingest` now creates the recording and its first 262,144 samples in one
  transaction, so a refused first batch leaves no empty recording. The same in Rust (`Store::open_with_options`,
  `Store::storage_status`, `Store::create_recording_and_append`) and C (`morlet_sqlite_open_guarded`,
  `morlet_sqlite_storage_status_json`, `morlet_sqlite_create_recording_and_append`, additions to ABI 1). Off by
  default; Unix only (verified on Linux and macOS). The guard itself deletes nothing; deleting is left to a retention
  policy (above) ([embedded edition](docs/embedded-edition.md#storage-guard)).
- **The release image moves to PostgreSQL 18.** From this release, `ghcr.io/merkhet-io/morletdb:<version>` is
  PostgreSQL 18.7, and `<version>-pg17` is the same release on PostgreSQL 17.12. Both are built and trialled on amd64
  and arm64, with SBOMs and build provenance. PostgreSQL 18 images keep their data under `/var/lib/postgresql` (in
  `18/docker`), so a volume is mounted at `/var/lib/postgresql`, not `/var/lib/postgresql/data`; the postgres 18
  image refuses to start with a mount at the old path. **An existing volume from 0.4.0-beta.9 or earlier holds a
  PostgreSQL 17 data directory and does not start on the new tag.** Either keep it on the `-pg17` tag (same
  extension, same mount), or move it to PostgreSQL 18 with a dump and restore ([operations](docs/operations.md#upgrades)).
  The Debian packages for PostgreSQL 17, 18 and 19 and the extension-only images are unchanged. Published
  measurements stay labelled with the PostgreSQL version they ran on (17 for the paper and the benchmarks page).

- **Studio behind a reverse proxy (#690).** `tools/viewer/viewer.py` can now run behind a proxy that already logs
  people in:
  - `--unix-socket PATH` listens on a Unix socket (mode 0660, `--socket-group` for the proxy's group) instead of TCP.
  - `--base-path /morlet` serves Studio under a prefix, whether or not the proxy strips it. The page now calls the API
    by relative paths.
  - `--auth jwt` verifies a bearer token (header or cookie) against a local public key, certificate or JWKS file:
    only asymmetric algorithms that match the key's type, expiry required, issuer and audience when configured, and
    the scopes needed for reading and for labels.
  - `--auth header` trusts the proxy's identity and group headers, and only on a Unix socket or a loopback address.

  In both delegated modes the login replaces the Host check and the access token; label writes still need
  `--allow-labels`, the label scope or group, and the page's per-run token. The loopback and access-token modes are
  unchanged. Labels are still written under Studio's database role, so behind a proxy the label's author is that role,
  not the person. `tools/viewer/requirements.txt` adds PyJWT and cryptography.

## 0.4.0-beta.9


**The ninth beta, a correctness release.** SQL version 0.3.20, with an update script from 0.3.19: run
`ALTER EXTENSION pg_morlet UPDATE` after installing. It replaces three functions; tables are unchanged. Python SDK
0.1.0b7 (embedded edition input checks). The chunk format, the steward and the codec are unchanged. New: the WinCC OA
companion reads context from the NextGen Archiver database (experimental), and the viewer is named MorletDB Studio.

- **WinCC OA: context from the NextGen Archiver (experimental, #668, #669).** `python -m morlet_winccoa nga` reads the
  configured datapoint elements from the archive's `view_events` through a read-only connection and derives context
  like the adapter, with heartbeats, a late-row lookback and a final read before an acquisition completes. Tested
  against a fixture of the documented schema; not yet run against a WinCC OA archive ([WinCC OA](docs/winccoa.md)).

- **Synchronous append: arrays must be subscripted from 1 (#682).** `morlet_append_acquisition_raw` paired `roles`
  and `samples` by subscript, so arrays with other lower bounds (such as `'[5:6]={i,v}'`) found no samples, stored
  nothing and returned NULL; a conflicting retry was accepted the same way. Such arrays are now refused, and a member
  append that returns no end fails the whole append.
- **Time conversion: no overflow between distant timestamps (#677).** `morlet_time_to_samples` subtracted two bigint
  nanosecond values before widening them, so timestamps of opposite sign far from zero failed with "bigint out of
  range" although every argument and the result fit. The operands are now widened first. A sample index beyond
  bigint fails with its own message instead.
- **Spectrogram: reduced densities keep the integrated power (#672).** With `scaling => 'psd'` and fewer `max_bins`
  than bins, each value was the sum of the merged densities while `bin_width_hz` is the merged width, so integrating
  overstated the power by `bin_factor`. Each value is now that sum divided by `bin_factor`. Amplitude and RMS values
  are unchanged. The fix is in the library, so it applies as soon as the new version is installed.
- **Spectrogram: the requested interval is checked like every read (#674).** An end past the recording was accepted
  when it lay after the last whole segment; it is now refused with the raw read's error, as by `morlet_spectrum`. A
  valid tail shorter than a segment still gives no column and no error.
- **WinCC OA archive reader: a final read before completion (#673).** An acquisition was marked complete without
  reading rows archived between the last ordinary poll and the end of the late-row window. Completion now needs one
  read after that window, which stores what it finds and records completion in the same transaction.
- **Docs:** `window` is a reserved word in PostgreSQL; the spectral docs show it quoted as a named argument.

- **The viewer is named MorletDB Studio** in the README, docs and site. Its code stays in `tools/viewer`, and commands,
  paths and the Grafana link field are unchanged.

Importer (`tools/ingest/morlet_import.py`):

- **A truncated WAV file is refused (#681).** Python's `wave` returns fewer frames than the header declares without
  an error, so a file cut at a frame boundary imported as a complete recording (exit 0, status "complete"). The
  reader now compares the bytes read with the declared frame count and fails, also for a dry run, naming the
  declared and available frames and any partial frame.

Python SDK, embedded edition (`morletdb.open`):

- **Identifiers with a NUL character are refused (#675).** The native library reads C strings, so
  `"target\0different"` named the existing recording `"target"` and appended to it; channel and unit were cut at the
  NUL. Recording IDs, channel, unit and the file path are now checked before any native call. NUL inside JSON
  metadata still round-trips.
- **Sample coordinates outside 0..2^63-1 are refused (#676).** ctypes wrapped Python integers modulo 2^64, so
  `append(id, 2**64 + 2, ...)` wrote at sample 2. Coordinates (and the end of an append) must now be integers in
  range; bools and floats are refused, numpy integers accepted. A read past the recording's end is refused before
  the output is allocated.

## 0.4.0-beta.8

**The eighth beta.** SQL version 0.3.19, with an update script from 0.3.18: run `ALTER EXTENSION pg_morlet UPDATE`
after installing. The update adds functions only; existing collections and results are unchanged. Python SDK 0.1.0b6,
unchanged since beta.7. The chunk format, the steward and the codec are unchanged. New: spectral analysis in SQL and
the viewer, an optional viewer assistant, a metric bridge to InfluxDB 1.x, 2.x and 3 and to PostgreSQL or TimescaleDB,
and Debian packages that install next to TimescaleDB, including Ubuntu 22.04.

- **MCP: schema discovery and native evidence tools for agents (experimental, #637, #643).** `list_operations`
  lists the operations with summaries and versioned contract hashes; `describe_operation` returns one operation's
  schemas and semantic notes; `describe_collection` returns the caller's catalog capabilities for a collection, and
  catalog availability never implies searchable coverage. `investigate_interval_v2` and
  `read_interval_v2` take native JSON objects instead of string-encoded filters, and the read tells samples from min/max
  summaries with exact bucket coordinates. `tools/mcp/morlet_cli.py` runs the same read-only tools from the command
  line. Existing tools, snapshots, permissions and budgets are unchanged; the new tools need the Python SDK.
- **Viewer assistant (optional).** An Assistant panel in the viewer answers questions about the recordings with Claude
  and read-only tools: recordings, spectrum and envelope peaks, indicators, fault frequencies, and opening things in the
  viewer. Each answer shows its tool calls. The API key is entered in the page (memory only, or this browser if chosen)
  or comes from `ANTHROPIC_API_KEY`, and is never stored on the server. Data access is "metadata only" by default and
  "computed results" when allowed. Its tools never read or send stored samples; recording metadata is sent as stored
  (cut to 2,000 characters). The request needs the page's session token. New
  dependency: `anthropic==2.14.0` in `tools/viewer/requirements.txt`.
- **Spectral analysis, SQL 0.3.19 (#661).** `morlet_spectrum`, `morlet_spectrogram` and `morlet_interval_indicators`
  are computed on request from the stored samples through `morlet_read_interval_raw`, so visibility, coverage and errors
  are unchanged.
  - **Spectrum:** Welch averaging with five periodic windows, peak or RMS amplitude, or a one-sided PSD.
  - **Segment:** given directly, by resolution or by analysis lines, or derived from the sample rate (1 Hz or finer
    up to 131,072 Hz when the interval holds a whole segment, coarser otherwise).
  - **Envelope spectrum:** `morlet_envelope_spectrum` demodulates a band, for bearing and gear impacts that ring a
    resonance.
  - **Spectrogram:** columns average their segments; bins are reduced in power for display.
  - **Indicators:** crest factor, kurtosis, skewness and band RMS.
  - **Reporting:** spectra report segment, averaging, window, scaling and resolution; spectrogram columns their segment
    and resolution; indicators their band segment. All carry the unit and, when the caller can read the interpretation
    history completely, the revision (otherwise NULL).
  - **Limits:** at most 4,194,304 samples per spectrum and 67,108,864 transformed samples per call (268,435,456 per
    spectrogram), so heavy overlap is refused instead of monopolising a worker. Collections need encoded chunks.
  - **Upgrade:** the 0.3.18 -> 0.3.19 update adds functions only, tested from 0.4.0-beta.7. Docs:
    [docs/spectral-analysis.md](docs/spectral-analysis.md).
- **Viewer: an analysis workspace.**
  - Tabs under the waveform for spectrum, spectrogram, indicators, comparison with history and similar windows.
  - Harmonic, sideband and bearing or gear fault-frequency cursors, from shaft speed and geometry entered in the page.
  - An envelope option on the spectrum, and a CSV download of the spectrum with its parameters.
  - A Fleet view of all collections.
  - The demo adds a bearing with an outer-race defect.

- **Fixes from #657, #658 and #659 (bridge and trial):**
  - **One point per downstream identity, enforced by the database (#657).** Two ledger rows could share an asset,
    channel, calculation and timestamp in two cases: concurrent transactions whose snapshots could not see each
    other, and two windows of one recording after a clock reset. Downstream, one point then replaced the other. A
    unique key in the new `morlet_bridge.points` table now refuses the second row, and an identical retry stays a
    no-op. The bridge schema becomes version 2. Earlier installations are upgraded before their next publication,
    and older bridge code then refuses to publish. If existing rows already collide, the upgrade stops and names
    them.
  - **NULL and empty series identities are refused, not merged (#658).** The trial's PostgreSQL reader turned a NULL
    series column into `''`, and line protocol drops empty tags, so the two became one series. Such a series is now
    left out whole and reported.
  - **`cli.py lines` flushes before recording a delivery (#659),** so a process that dies after writing no longer
    loses the batch, and a failed flush leaves the rows pending.

- **Example: two collectors on one machine (`examples/edge`).** On an edge PC, Telegraf reads the slow OPC UA tags into
  InfluxDB, and the MorletDB OPC UA collector reads the 5,120 Hz waveform from the same server. The bridge runs as
  one more Telegraf input. `check.py` checks the slow tags, the waveform bit for bit, every bridge metric in
  InfluxDB, and that both paths line up by asset and time. It passes again after an outage longer than the
  server's buffer. Runs in CI. The OPC UA reference collector now also records `start_ns` (exact integer
  nanoseconds) in each recording's metadata, which the bridge needs. Its test server takes `--host`.

- **Metric bridge: PostgreSQL sink on another server, such as a separate TimescaleDB (#654).**
  `add-sink NAME postgres --remote-dsn-env VAR schema.table` reads the connection string from `$VAR` at delivery
  and never stores it. `install-target` creates the target table. Delivery is effectively once: one remote
  transaction, every row compared with the ledger by its bits, and the local record only after the remote commit.
  A redelivery after a crash only records rows already there, and a differing row stops the batch without being
  overwritten. `verify` now also reads PostgreSQL sinks back. Tested in CI against a hypertable in
  `timescale/timescaledb-ha:pg17` on its own server, including compressed chunks. One remote table takes the metrics of one
  MorletDB database, since `ledger_id` is unique only within a database.

- **Debian packages install next to TimescaleDB, including Ubuntu 22.04.** The packages' libc requirement is now
  the newest glibc symbol version the library uses (2.35) instead of a fixed 2.36, so they install with apt on
  Ubuntu 22.04 and in `timescale/timescaledb-ha`. A new release job installs the PostgreSQL 17 and 18 packages into
  the pinned HA images, without forced dependencies. It loads both extensions in one database and checks reads
  (negative zero included), interval statistics and a hypertable, before and after a restart
  (`deploy/timescaledb_trial.sh`). New guide: [MorletDB next to TimescaleDB](docs/timescaledb.md).

- **InfluxDB 1.x, 2.x and 3 all supported, tested against real servers.** The metric bridge has a direct `influx`
  sink: it asks `/ping` for the version and writes to `/write` (1.x), `/api/v2/write` (2.x) or `/api/v3/write_lp`
  (3) at nanosecond precision, and records a batch as delivered only after InfluxDB acknowledged it. Credentials
  come from `INFLUX_TOKEN` or `INFLUX_USERNAME`/`INFLUX_PASSWORD`, never from the sinks table. `cli.py verify`
  reads delivered points back and compares every field with the ledger, floats bit for bit; `cli.py run` runs the
  bridge as a service (with `tools/bridge/Dockerfile`). The live trial reads InfluxDB 3 over its SQL API, so
  negative zero and integer types stay exact. Tested with InfluxDB 1.8.10, 2.7.12 and 3 Core 3.12.3, including a
  point changed in InfluxDB that `verify` reports. Bridge schemas installed earlier accept the new sink kind on
  first use.

- **Trial straight from a PostgreSQL table or TimescaleDB hypertable.** `morlet_trial.py --pg-table` reads signals
  read-only and in slices (connection string from `MORLET_SOURCE_DSN`), narrow or wide layouts, `timestamptz` at
  1 µs or integer time; `double precision`, `real` and integers (up to 2^53) exactly. Other types, series with
  non-finite values and series the importer cannot store exactly (beyond ±1e9, under two points, over about 104
  days, slower than `--min-rate`) are left out and reported. Tested against ordinary tables in CI and, by hand,
  against TimescaleDB 2.32.1 hypertables crossing chunk boundaries: the samples in MorletDB equal the source table's
  values bit for bit, negative zero included.

- **Metric bridge: TimescaleDB hypertable as target, tested (#631, #639).** With TimescaleDB 2.32.1 on PostgreSQL 17:
  both installation orders, conversion with migrated rows, exactly-once delivery across chunks and from concurrent
  deliverers, delivery into compressed chunks with differing copies reported, a continuous aggregate equal to the
  direct aggregate, reader grants, and dump and restore. The suite runs by hand against a local test image, not in CI. `tools/bridge/timescale` builds a local test image, never
  published (TimescaleDB's compression and continuous aggregates are under the Timescale License).

- **Example: MorletDB beside InfluxDB (`examples/influxdb`).** One `docker compose up`: a synthetic 4 kHz collector
  writes waveforms to MorletDB and publishes metrics per window through the bridge; Telegraf's `execd` input carries
  them to InfluxDB 2.7; a Grafana dashboard shows RMS and peak per pump and opens the exact waveform interval in the
  viewer. `check.py` fixes the set of rows handed to Telegraf, waits until all are in InfluxDB, and checks that none is
  missing, none extra and every field equal (values bit for bit), and that the Grafana link carries the interval.

- **InfluxDB line-protocol import and a local trial (adoption).** `morlet_import.py` reads InfluxDB exports (`.lp`,
  `--format influx`): each eligible numeric series (measurement, tag set, field; at `--min-rate`, default 100 Hz, or
  faster) becomes a recording with its tags in the metadata and its timestamps as time anchors. Left out and
  reported: slower series, booleans, strings, two values at one timestamp, integers beyond 2^53, values beyond
  ±1e9, series with fewer than two points or spanning more than about 104 days. `morlet_trial.py` imports any
  supported file into a new collection of a disposable database, proves every recording bit for bit, checks the time
  of the samples against the original timestamps at every anchor and at a sample of up to 2,000 points per
  recording, and writes a local report (storage, import and build time, what was left out). It can also read one
  measurement straight from a running InfluxDB 1.x or 2.x over HTTP (`--influx-url`; read-only credentials from the
  environment; in slices with pauses), values exact including negative zero and integer types (tested against
  InfluxDB 1.8.10 and 2.7.12). `examples/trial` runs all of it with one `docker compose run` on a laptop.
  New guide: `docs/influxdb.md`.
- **Metric bridge (experimental, phase 1 of #639).** `tools/bridge` publishes interval metrics (minimum, maximum, mean,
  RMS) computed from exact waveform windows into a ledger with exact nanosecond times, a raw-sample hash and the
  recording's specification, time-axis version and interpretation revision. Sinks: a PostgreSQL table in the same
  database, exactly once (tested with an ordinary table and with a TimescaleDB hypertable, see below), and
  InfluxDB line protocol for Telegraf's `execd` input: handed to Telegraf at least once, best effort beyond it (tested end to end with
  Telegraf 1.36.4 and InfluxDB 2.7.12 in `examples/influxdb`). Phase 1 has one calculation over fixed windows, no read-back
  check and no retention coordination. A changed source, including a reverted calibration correction, stops
  publication until reviewed; sources with row security are refused. The pg_morlet extension SQL is unchanged; the
  bridge creates its own schema, `morlet_bridge`. See `docs/metric-bridge.md`.

## 0.4.0-beta.7

**The seventh beta.** SQL version 0.3.18, with an update script from 0.3.17: run `ALTER EXTENSION pg_morlet UPDATE`
after installing. Python SDK 0.1.0b6. The chunk format, the steward and the codec are unchanged; the MCP server reports
interpretation revisions. **If you use calibration sets with row security on 0.4.0-beta.6, update:** after
`ALTER EXTENSION pg_morlet UPDATE`, grant writers INSERT and readers SELECT on each `<collection>_calibration_refs`
table. The update gives existing calibration-set revisions their references: a member whose recording no longer exists
starts cut, so under row security its revision is no longer visible to non-owners (create a new revision from the
current recordings). Collections without calibration sets or interpretation history behave as before.

- **Calibration sets (experimental): evidence follows recordings, not reusable IDs (#621, SQL 0.3.18).** Each revision now keeps
  references to the recordings it was captured from. Deleting a member recording cuts its reference for good, so a
  later recording under the same ID never makes the earlier evidence visible under row security. Run
  `ALTER EXTENSION pg_morlet UPDATE`, then grant writers INSERT and readers SELECT on the new
  `<collection>_calibration_refs` table.
- **Calibration sets (experimental) record interpretation revisions (#620, SQL 0.3.18).** A member captures the revision of its
  recording and label. A correction makes it `changed` even if a later correction restored the values, and history
  the role cannot read is reported as `unverified` rather than `unchanged`.
- **Search results and explanations report interpretation revisions (experimental, #608).** `explain_match` reports the
  revision of the query's and the match's recordings, `search(..., interpretation_revisions=True)` that of the query and
  every match, and the MCP `search_similar`, `search_from_time` and `explain_match` pass them on. Scores, order and
  budgets are unchanged, and fields that are not reported are left out of JSON output. Revisions are reported from SQL
  0.3.18, where `morlet_interpretation_revisions` reports none, calibration-set capture reports `unknown` and a new
  label records no revision when row policies could hide revisions from the role (only MorletDB's own policy, permissive
  for every role and command, is trusted). A revision is reported only when the role can read the history completely,
  with SELECT on the history table and EXECUTE on `morlet_interpretation_revisions` and
  `morlet_interpretation_history_complete`; an omitted revision never means unchanged.
- **Faster sample-to-time mapping on recordings with many time anchors (part of #546, SQL 0.3.18).** `morlet_sample_utc`
  no longer builds the recording's whole time axis: it reads the anchor at or before the sample and its neighbours by
  index. Results are unchanged. The segment number still counts the breaks before the sample. The SDK's incident
  evidence, the error bounds of `morlet_utc_to_samples` and the MCP times of anchored recordings use it; SQL search
  evidence still uses start + rate. Time-to-sample lookups are unchanged and still linear in the anchors.

## 0.4.0-beta.6

**The sixth beta.** SQL version 0.3.17, with an update script from 0.3.16: run `ALTER EXTENSION pg_morlet UPDATE` after
installing. Python SDK 0.1.0b5. The chunk format is unchanged, and so are the steward, the MCP server and the codec.
Interpretation revisions and calibration sets are experimental and opt-in per collection; collections that do not
enable them behave as before.

- **Interpretation revisions (experimental, SQL 0.3.17, part of #600).** A calibration correction can change what stored
  samples mean without changing one byte. `morlet_enable_interpretation` adds an opt-in, append-only history of a
  recording's unit and `metadata.calibration`; `morlet_correct_interpretation` applies a correction atomically and never
  rewrites samples. Once enabled, direct SQL cannot change those fields without a matching revision. Labels record the
  revision they were written under, and `morlet_interpretation_review` lists those that need review without changing
  them. Investigations and evidence bundles carry the revision, and `resolve_evidence` reports `interpretation_changed`
  separately from `metadata_changed`. Run `ALTER EXTENSION pg_morlet UPDATE`; collections are unchanged until enabled.
- **Fix: time anchors survive dump and restore (#607, SQL 0.3.17).** The time-anchor triggers stored the collection's
  OID as an argument. pg_dump keeps it verbatim while the OID changes, so after a restore, deleting a recording with
  anchors failed. The cascade check now finds the collection through its foreign key and the lock key comes from the
  anchor table itself; both functions ignore the argument, and new anchor tables get triggers without one. Run `ALTER EXTENSION pg_morlet UPDATE`; existing triggers are left as
  they are and work unchanged.
- SQL 0.3.17 (experimental): diagnostic calibration-set drafts, reviewed immutable revisions, content manifests,
  resolution and Python SDK helpers (#601). Opt-in companion table; no sample-format changes. Approval is enforced
  through SQL triggers and a separate role. Writes require REPEATABLE READ or SERIALIZABLE; as-of selection and
  derived feature profiles remain unsupported. Upgrade with `ALTER EXTENSION pg_morlet UPDATE` and explicitly enable
  each collection. See `docs/calibration-sets.md` for privileges, limits and retention behavior.
- **Copies refuse corrected recordings (#609).** A copy cannot carry interpretation history yet, so `export_file`,
  `morlet_export.py` (and the S3 export) and `morlet_ship.py` refuse a selection that includes a recording with a
  corrected unit or calibration, before anything is written. So does a role that cannot read the history. Recordings
  without corrections copy as before.

## 0.4.0-beta.5

**The fifth beta.** SQL version 0.3.16, with an update script from 0.3.15: run `ALTER EXTENSION pg_morlet UPDATE` after
installing. Python SDK 0.1.0b4. The chunk format is unchanged, and so are the steward, the ingest tools and the codec.
The new investigation features are experimental. The confirmation soak S2 (#529) is planned on this release; its
protocol is still a draft and it has not run.

- **Evidence bundles (experimental, part of #575).** `Client.export_evidence` captures an investigation from one
  read-only snapshot as a versioned manifest with exact SHA-256 digests and a static, script-free HTML report, with or
  without the exact samples. `verify_evidence` checks a bundle offline, and `Client.resolve_evidence` reports which
  intervals have since changed, been removed or become unavailable. Exporting discloses what the caller can read; it
  does not pin stored data.
- **A cap on concurrent agent calls (part of #541).** `MORLET_MCP_MAX_CONCURRENT` limits MCP tool calls across all server
  processes on a database, off by default. A call that finds no slot within `MORLET_MCP_QUEUE_MS` is refused as `busy`,
  never reported as an empty result. Its effect on ingest latency has not been shown.
- **Why a match scored as it did (SQL 0.3.16, experimental, #573).** `morlet_explain_match` and `Client.explain_match`
  return, for one selected match, the scorer's exact distance, the winning lag with its sign and raw-sample mapping,
  the zero-lag and winning correlations, bounded contributions that add up to the correlation, and raw statistics of
  both intervals beside the normalized comparison. Ranking and stored data do not change. Update script 0.3.15 → 0.3.16. The read-only MCP tool `explain_match` gives agents the same explanation.
- **From a machine and a time to an interval (experimental, #580).** `Client.resolve_incident` and the MCP tool
  `resolve_incident` map an asset and a timezone-aware incident time to recording intervals in one read-only
  snapshot, with the time basis, uncertainty and coverage of each. Recordings are never concatenated or resampled;
  ambiguous assets and times, gaps, unreadable samples, missing time axes and claimed references that the recording
  does not confirm are explicit states. Plant identifiers are parameters in the SDK and operator configuration in
  the MCP server.
- **Monitoring example.** `examples/opentelemetry` scrapes the steward's metrics into Prometheus through an
  OpenTelemetry Collector.

## 0.4.0-beta.4

**The fourth beta.** SQL version 0.3.15, with an update script from 0.3.14: run `ALTER EXTENSION pg_morlet UPDATE`
after installing. Python SDK 0.1.0b3. The chunk format is unchanged. The release has:
- the fixes from the review of 0.4.0-beta.3 (#560–#565): time mapping on collections without anchors, ambiguous
  intervals in the SDK, the steward's envelope stride after compaction, qualified MCP timestamps, CSV anchor
  bounds, and time anchors in the edge shipper;
- the first investigation snapshot, experimental: `Client.investigate` in the SDK and `investigate_interval` in the
  MCP server (#572), one read-only snapshot of matches, context comparison and coverage with machine-readable
  evidence states.

The confirmation soak S2 (#529) is planned on this release; its protocol is still a draft and it has not run.

- **Time mapping without an anchor table (SQL 0.3.15, #562).** `morlet_sample_utc`, `morlet_utc_to_sample`,
  `morlet_utc_to_samples` and the SDK's `time_ranges` failed with "record r is not assigned yet" on a collection
  where `morlet_enable_time_anchors` had never run, the usual case, instead of using start time and rate. The
  function behind them read a field of a record that was never assigned without the table. A test checks each state
  on its own: no anchor table, an empty one, anchors, every anchor retracted.
- **SDK `samples_for_time` refuses every ambiguous interval (#563).** When a backward clock step makes some times
  occur twice in adjacent samples, the server returns them as one range marked ambiguous; `samples_for_time`
  refused only several disjoint ranges and returned that one as if it were unique. It now raises
  `InvalidInputError` for any ambiguous range; `time_ranges` returns it with the flag.
- **Steward: envelope stride from a recording's first and last windows (#560).** The steward inferred each window
  size's stride from the gaps between a recording's first 16 envelopes. Episodic memory may remove every other early
  window (level 1 for episodes one window long), and from the 16 survivors the stride came out twice the real one:
  the builder then wrote half of the new windows and reported nothing wrong, so search coverage shrank after
  retention (samples were unaffected). The stride is now the greatest common divisor of the gaps among the first and
  the last 16 envelopes of each recording, still by index lookups; the last ones decide where new windows go.
- **MCP: reported times keep their qualifications (#565).** Tool results with times from time anchors carried
  `time_uncertainty_s` without saying when it is not a bound: an extrapolated time from an estimated anchor came
  back as a 1 ns uncertainty. They now also report `time_extrapolated` and `time_assumes_linear_clock` when any of
  their times has them, explained in `time_note` as `locate_time` already did.
- **CSV time anchors: the reported uncertainty covers every row (#561).** The importer keeps one anchor while rows
  stay within the tolerance (default half a period) of the mapping, so the rows in between are approximated. Their
  anchors still declared only the time column's resolution: a row 400 µs off was reported with a 101 ns bound. Each
  anchor's uncertainty now adds the largest departure of the rows on either side of it; the server interpolates
  uncertainties between anchors, so every row's timestamp lies within the reported bound. Exact clocks keep the
  resolution alone. Importing a file again revises anchors that an earlier importer wrote with a smaller uncertainty
  (`morlet_revise_time_anchor`, the earlier rows are kept) instead of failing on the changed batch; anchors that
  differ in anything else are refused with a message.
- **The edge shipper ships time anchors (#564).** `tools/ingest/morlet_ship.py` copied a recording's chunks and
  parameters but not its time anchors, and still reported `identical: true`: on the target, sample 5000 of the test
  mapped to 5 s by start + rate instead of the anchors' 2.5 s. The source's active anchors now go to the target
  before the chunks (one transaction, a resend is a no-op); anchors shipped earlier are replaced after a revision at
  the source; a target with anchors of its own that differ is refused before anything is written; and the time
  axes are compared before the first chunk and at the end.
- **SDK: `Client.investigate`, one bounded snapshot of an investigation (first part of #572).** Waveform matches,
  query statistics, optional context comparison with labelled neighbours and glossary definitions, and recording
  coverage, read in one read-only REPEATABLE READ transaction (or a savepoint in a compatible caller snapshot) under
  one deadline and explicit limits; a limit raises `InvestigationLimitError` instead of returning a partial answer.
  The typed, versioned result records the effective settings and provenance, notes and machine-readable
  `evidence_states`, and keeps coverage distinct from candidate completeness and approximate-search recall.
- **MCP: `investigate_interval` (continues #572).** A read-only tool over `Client.investigate`: one snapshot of
  statistics, matches, optional context comparisons and labelled neighbours with glossary definitions, a coverage
  summary (exact ranges on request) and the SDK's `evidence_states`, with interval references for citations.
  Operator limits for time, candidates, context history, compatible recordings, coverage ranges and output size
  are reported in `tool_limits`; the output bound covers both copies a client receives. Failures are tool errors
  with `code`, `message` and `suggestion`, never an empty match list.

## 0.4.0-beta.3

**The third beta.** SQL version 0.3.14, with an update script from 0.3.13: run `ALTER EXTENSION pg_morlet UPDATE`
after installing. The Python SDK stays 0.1.0b2 (unchanged). The chunk format is unchanged. The release has two
fixes for the soak S1 failures, so the confirmation soak S2 (#529) can run on it:
- `morlet_latest_per_stream`, the newest recording of each stream (#527);
- the steward choosing among the recordings furthest behind the one it served least recently (#528).

- **`morlet_latest_per_stream` (SQL 0.3.14, experimental, #527).** `morlet_latest_per_stream(collection,
  stream_keys, n, metadata_filter, max_recordings)` groups recordings by the metadata keys that identify a stream
  (for example `ARRAY['network','station','location','channel']`) and reads and returns only the newest one with
  samples of each stream: the latest start time, then the greatest `recording_id`. A collector that starts a new
  recording per stream every day then reads the chunks of one recording per stream however many days it has stored
  (choosing it still reads one row of metadata per stored recording), and `max_recordings` counts streams. A new name
  rather than an overload of `morlet_latest`, which clients look up by name (MCP) or by signature (SDK 0.1.0b2):
  `morlet_latest` keeps its signature and results. A regression test checks that the chunk index reads do not grow
  with 20 older recordings of the same stream, while `morlet_latest`'s do. MCP `latest` takes `stream_keys`. Update
  script 0.3.13 → 0.3.14; the upgrade tests now start from v0.4.0-beta.2 as well.
- **The steward no longer starves recordings late in order (#528).** Its candidates came in `recording_id` order and
  it served the first one. A live feed always has new samples in the first recordings, so the last ones fell behind
  without limit: at the end of soak S1, the unsearchable hours per station rose in alphabetical order from 0.4 h
  (CX.PB01) to 141 h (GE.WLF). Of about 350,000 envelope actions, CX stations got about 270,000 and GE.WLF about 3,400.
  The candidates are now the recordings furthest behind (up to five per collection: the most stored samples since the
  job last finished them, then the lowest `recording_id`; for context values, the most new segments). Of those, the
  steward serves the one it served least recently, never-served first, ties in backlog order. A regression test feeds
  seven recordings continuously while an eighth falls 100,000 samples behind. In 60 ticks the old order built 5 of
  its 200 windows; the new order builds all of them. Because the least recently served goes first, a recording that
  grows faster than one batch builds cannot take every tick either: in a second test, three quiet recordings
  are built completely while a fourth receives 200,000 samples every tick, and the order by backlog alone built 5
  of 44 windows of the first.

## 0.4.0-beta.2

**The second beta.** SQL version 0.3.13, with an update script from 0.3.12: run `ALTER EXTENSION pg_morlet UPDATE`
after installing. Python SDK 0.1.0b2. The chunk format is unchanged. New:
- time anchors (experimental), used by the importer, the MCP server and the SDK;
- PostgreSQL 19.0 packages and an extension-only `-pg19` image;
- the release image on PostgreSQL 17.12;
- steward fixes for disk space and for its own tables.

Updates on PostgreSQL 19 are not tested; install fresh. The known limits of 0.4.0-beta.1 (#527, #528) still apply.

- **Clients use time anchors (#393, #383).** On recordings with time anchors (SQL 0.3.13):
  - MCP `locate_time` locates a UTC time by them (`time_basis: anchors`): exact at every anchor, with the error bound,
    a note for a time in a clock jump or outside a block's anchors, and `candidate_samples` when a backward clock step
    makes the time occur twice. Anchored recordings need no start time. A time without an offset is read as UTC, and
    fractions are read to the nanosecond.
  - `morlet_events.py` places messages by the anchors, with `time_basis`, the error bound and
    `time_candidate_samples` in the event's value (the event goes on the first candidate).
  - Python SDK 0.1.0b2: `samples_for_time` uses the anchors by default (`basis="auto"`; `"start+rate"` keeps the previous
    mapping) and refuses a range that a backward step makes ambiguous; the new `time_ranges` returns every range as
    a `TimeRange` with its basis and error (a bound unless `assumes_linear_clock`). Both raise when a recording has
    neither anchors nor a start time.
  - The UTC times other MCP tools report (search hits, reads, descriptions, comparisons, onsets, recording lists,
    `latest`) come from the anchors for anchored recordings, with `time_basis: anchors` and `time_uncertainty_s`;
    `coverage`'s first, last and gap times still use start + rate.
  Recordings without anchors are located and timed as before. The SQL search functions' own UTC evidence (stable)
  still uses start + rate.
- **The importer writes time anchors (#393, #383).** With a CSV time column and an absolute time (ISO 8601, or
  seconds with `--time-origin`), `morlet_import.py` stores the real timestamps as time anchors on a server with SQL
  0.3.13: one anchor at every block start, with `break_before` from the second block on (a block starts where a
  step departs from the declared period by more than a tolerance, half a period by default, and at every backward or
  zero step), and,
  inside a block, further anchors added until the line through them is within the tolerance of every timestamp.
  ISO times keep their nanoseconds. A lookup at every block start is exact, which is #383's done-when,
  tested against a database. A rerun writes nothing new. `--anchor-tolerance-s` and `--no-anchors` control it;
  samples are never moved ([import](docs/import.md)).
- **Time anchors (SQL 0.3.13, experimental; #393, #383).** A recording can carry sync points: "sample n was at UTC
  time T, give or take u, according to source". `morlet_enable_time_anchors` adds the opt-in table
  `<collection>_time_anchors`; `morlet_add_time_anchors` writes idempotent batches (an identical retry returns 0, a
  different one under the same id fails) and `morlet_revise_time_anchor` revises or retracts an anchor, keeping the
  old row. `morlet_sample_utc`, `morlet_utc_to_samples` and `morlet_utc_to_sample` map between samples and UTC
  exactly at every anchor and piecewise linearly between them, in integer arithmetic, with an error bound from the
  anchors' uncertainties and a clock bound ρ (default 1e-4 for measured sources; override per call or with
  `time_axis.rho` in the recording metadata). By default no ρ is assumed for estimated anchors, and the result is
  marked `assumes_linear_clock`: its uncertainty is then not a bound (a ρ given per call or in the metadata applies to
  them too). For block-stamped sources, an anchor with `break_before`
  starts a new segment: a time in the jump between two blocks maps to the first sample of the later one (`gap`), and
  a time that a backward step puts into two blocks returns both samples, marked `ambiguous`. A backward or zero step
  without a break is refused. Recordings without anchors keep start + declared rate, and no stable function
  changes. Samples are never resampled or changed. Row security covers the new table in both enablement orders.
  Direct SQL on the table is held to the same rules (a statement trigger checks inserts; rows are append-only),
  and anchor writes need READ COMMITTED.
  Each mapping call reads all of a recording's anchors (fine for drift and files of minutes; an indexed lookup is
  #546). MCP `locate_time`, the collectors and the SDK use the anchors in the next steps
  ([design](docs/clock-drift.md), section 8). Update script 0.3.12 → 0.3.13; the upgrade tests now start from
  v0.4.0-beta.1 as well.
- **Release image on PostgreSQL 17.12** (was 17.6). The image's base moves to `postgres:17.12-bookworm`, the
  November 2026 minor release, which brings the security and bug fixes of 17.7–17.12 (CVE-2026-6460 among them). The
  build stage already used 17.12's server headers from apt; now build and runtime match. A minor release keeps the
  data directory format, so an existing volume starts unchanged with the new image (runbook 9). pg_morlet's SQL and
  chunk format are unchanged.
- **PostgreSQL 19.0.** PostgreSQL 19 is supported from its first release, 19.0 (2026-11-19), and no longer at its
  release candidate. CI builds 19.0 from its pinned source tarball (pgrx 0.19.3 downloads only 19beta4) and runs
  every test with and without pgvector 0.8.7. The release workflow builds and trials Debian packages for PostgreSQL 19
  (amd64, arm64) beside 17 and 18, installed with apt into a clean official `postgres:19-bookworm` image, and an
  extension-only image `<version>-pg19` beside `<version>-pg18`. The release's checksum step now requires one package
  per PostgreSQL major and architecture (six).
  Updates on 19 are not tested (no earlier release was built for it); install fresh. TOAST compression stays
  pinned to pglz on 19 (#280).
- **CI on the November 2026 minor releases:** PostgreSQL 17.12 and 18.7 (previously 17.11 and 18.6). pgrx stays at
  0.19.3: pgrx 0.19.4's fix for CVE-2026-6460 concerns composite datums, which pg_morlet does not read, and
  extensions built with it do not load on earlier minor releases ([compatibility](docs/compatibility.md#known-limits)).
- **PostgreSQL 19 in the runbooks and on the website.** Runbook 8 shows how to give the space of removed recordings
  back to the disk with `REPACK (CONCURRENTLY)` while ingest continues (checked on 19.0; `evaluation/pg19_features`).
  Runbook 3 shows read-your-writes on a replica with `WAIT FOR LSN`, and runbook 5 says not to repack on a full
  disk. The website's install page says when PostgreSQL 19 packages follow and lists what 19 adds.
  The repack stays a manual tool (#535); the steward's space accounting comes first (#538).
- **The steward counts space freed inside the database (#538).** Retention, memory level 4 and removed recordings
  free space inside the chunk tables that new chunks take before the files grow, but not on the filesystem. The
  steward now counts it toward the disk reserve, so it can lift its own ingest hold once space is free there
  (`usable = free + reusable - reserve`). It counts only collections that received chunks in the 7 days before now (or
  before the ingest hold began, while a hold stands, so a long hold does not stop the count), and whole tuples only,
  read from `pg_freespacemap`. A hard floor stays: below half the reserve in real free disk,
  ingest is held whatever is reusable. Without `pg_freespacemap`, only the filesystem counts and the status says so.
  New status item `disk-reuse` and metric `morlet_disk_reusable_bytes`.
- **The steward bounds its own tables (#540).** Every hour, in bounded batches:
  - finished actions go after 30 days, failed and interrupted ones and ingest hold changes after 180 days
    (`--keep-actions-days`, `--keep-failures-days`), and a proposal's row once its plan is gone and it is older than
    `--keep-actions-days`;
  - undecided plans go 7 days after they expired, while decided and applied plans stay as the approval record;
  - progress, verify cursors and insert counters of removed recordings and collections are removed.

  The plans table's trigger allows exactly that deletion, also for direct SQL. Run `morlet-steward init` again after
  updating; the compose file does so at every start. New metric `morlet_steward_table_rows`.
- **Removing old data by time partition, measured on a Raspberry Pi (#211; development measurement,
  `evaluation/partition_retention`).** Dropping a month's partition took 0.17–0.30 s, gave its space back to the
  filesystem at once, and did not hold up appends (longest wait 18–72 ms). A `DELETE` plus `VACUUM` of the same
  month took 17–33 s, gave nothing back and held appends up to 10.5 s. MorletDB does not partition its tables yet;
  this is the evidence for #211.

## 0.4.0-beta.1

**The first beta.** From this release the [API and on-disk promises](docs/api-stability.md) apply: stable SQL
functions change only after a deprecation cycle, chunks written from now on stay readable by later releases of the same major
version, and every SQL version updates in place (tested on PostgreSQL 17). SQL version 0.3.12, with an update script from 0.3.11: run
`ALTER EXTENSION pg_morlet UPDATE` after installing. Python SDK 0.1.0b1. The chunk format is unchanged from
0.3.14-alpha.1.

**Known limits** ([support boundaries](SUPPORT.md)), from soak S1, an unattended week on a 2-core box with a hard
disk: nothing was lost or changed, but the system did not stay steady. `morlet_latest` reads every daily recording of
a stream (#527), search slowed, and envelope building and verification fell behind (#528).

- **Soak S1 results (#191).** A week of live seismic ingest (36 channels, 3,600 samples/s) on a 2-core Celeron with a
  hard disk, unattended, with the steward. H1 (nothing lost or changed) and H2 (unattended) pass: 35.6 million
  samples compared with the archive, 0 differ; `morlet_verify` over 2.24 billion samples, 0 problems. H3 (recovery)
  fails because the database restart was not run in the week; H4 (steady) and H5 (searchable) fail. Results,
  deviations and the exploratory restart afterwards are in `evaluation/soak_s1/RESULTS.md`; the operating range in
  `docs/operations.md` has an S1 row.
- **SeedLink collector: a database restart no longer stops it (#525).** The collector retried nothing when its
  connection was lost and exited. It now reconnects with backoff for up to `--db-retry-s` seconds (default 600),
  writes every sample to its spool before the database, and logs each reconnect in `gaps.jsonl`; if the database
  stays down longer, it exits as before and replays its spool when restarted.
- **Steward: envelope grids by index lookups (#531).** The hourly query that finds each window size's stride sorted
  the whole envelope table; on the soak box (4.4 million envelopes, a hard disk) it took more than 10 minutes, during
  which the steward wrote no heartbeat. It now reads the first envelopes of each recording through the table's key
  (12.8 s cold, 0.5 s warm there), with each recording's stride as the gcd of the gaps between its first 16 envelopes and the window
  size's stride as the most common of those (ties to the smaller).
- **Docs for the beta (#530).** `morlet_latest` returns one row for every matching recording; promise 2 names the
  chunk formats it covers (2, 3, 5 and 6); the S1 row in the tested operating range.
- **Release workflow** accepts beta versions (`-beta.N`); `SUPPORT.md` describes the beta's boundaries.

- **Steward: verification no longer stops on slow boxes (soak S1, #425 check).** `morlet_verify` reads whole
  recordings, and a verify batch of 20 daily recordings (about 2,700 chunks each) exceeded the 50 s statement
  timeout on soak S1's box; the same batch was retried until the breaker opened, so verification stopped despite
  its minimum share. A verify batch that times out is now halved without counting as a failure, and a batch of one
  recording gets `--verify-timeout` (default 600 s). Python only.
  - Tests: `VerifyTimeout` in `tools/steward/test_policy.py`. Confirmed on soak S1's box: batches of 20, 10, 5 and 2 recordings
    timed out and were halved without a breaker failure, and one recording verified in 21.4 s (#532).
- **Security: `decision.HistoryCache` is bound to what the current caller can read (#494).** A cache kept across
  calls could serve history rows to a caller whose visibility had changed since the cache was filled (another role
  on the same connection, or a row security scope that a policy reads from a session setting). Each call now
  reads, under the caller's own privileges and in the same snapshot, a digest of exactly the rows the uncached
  history query would see (visible current segment ids with whether their values are visible, and active label
  ids); the cached pool is used only when its own digest is equal, else it is brought up to date or reloaded. The
  digest query names every column the history reads, so missing column privileges fail as without the cache. Pools
  are keyed by database and relation OIDs instead of the collection name. States are unchanged for a caller whose
  visibility did not change; a process that keeps one role and scope still fetches only new rows. Each call now
  scans the visible segment and label ids for the digest, where it counted rows before, and a change of scope
  reloads the pool. Python only; no SQL change.
  - Tests: `HistoryCacheAcrossAuthorization` in `tools/mcp/test_decision_db.py`, negative tests for role and
    row-security-scope changes and for a missing column privilege, in both enablement orders. They failed before
    the fix.
- **Grizzbit: two encoder selection fixes (#505, #506).** Encoder only: no format or decoder change, every existing
  chunk decodes unchanged, and a chunk can only get smaller or stay the same size. Grizzbit 1 (versions 2 and 3)
  output is unchanged (`encoder-equivalence.bin`), and so is `float32-equivalence.bin`.
  - Grizzbit 2.1 (version 5) correction sections: the skips that avoided coding the exception and table sections
    assumed at least 3 bits per nonzero correction and 1 bit per table entry. Predicted streams and zero-width
    escaped partitions cost less, so a smaller section was never tried (512 samples whose corrections repeat
    [1, 1, 1, 0]: Grizzbit 1's 155 bytes kept instead of a 146-byte version-5 chunk). A section is now skipped only
    on a proven lower bound, 2 bytes per stream (3 from 4 values on).
  - LPC in versions 5 and 6: the LPC stream chosen by size estimates replaced the fixed-predictor stream whenever
    its estimate was smaller, even when the written stream was as long or longer (151 bytes against 149). It now
    replaces it only with strictly fewer bytes; a tie keeps the fixed stream. Two version-6 golden chunks whose LPC
    stream tied are no longer `encoder_current` (same size); their current encodings are added as new golden files.
  - Tests: an unpruned oracle for the correction choice over structured patterns, the issue reproducers, and
    near-equal LPC candidates checked against written lengths. They failed before the fix.
- **Envelope building after compaction (#488).** After a recording was compacted at memory level 4,
  `morlet_build_envelopes` returned the number of windows it skipped there (31 in the runbook's case) on every call
  and wrote nothing. The steward took that as progress, picked the same recording on every tick and never reached the
  recordings after it; "build until it returns 0" loops never ended.
  - `morlet_build_envelopes` now counts only windows it writes, as documented: windows out of search (level 1) or
    over removed samples (levels 2 to 4) are skipped and not counted, the call goes on past them within
    `max_windows` written windows, and 0 again means that nothing is left to build. A batch without any stored
    sample is passed over in one query instead of window by window. Same signature; windows built are unchanged.
  - `morlet_collection_status`: `unbuilt_samples` counts only samples at memory level 0. Samples out of search or
    removed are not backlog; `morlet_coverage` reports them as `not_searchable`, `represented`, `summarized` or
    `gone`, as before. No column was added (the function is stable). A role that may not read the collection's
    episodes table gets the count as before.
  - The steward also checks that an envelope build moved the recording's last window; when it did not, it treats the
    call as "nothing to do". So a steward from this release does not stick on databases still at SQL 0.3.11 or
    earlier. With those, windows after a removed range longer than one batch are built only after the update.
  - Tests: the steward's `test_a_recording_compacted_to_level_4_does_not_starve_the_others` (a compacted recording
    next to one with unbuilt windows; coverage still `gone`) and the pgrx test
    `compacted_windows_are_neither_written_nor_backlog` (levels 4 and 1, a removed tail, new samples after removal,
    the status with and without envelopes). Both failed before the fix.
- **Shipping refuses a prefix with one chunk more or fewer, before writing (#495).** `morlet_ship.py` compared the
  target's existing chunks with the source's using `zip`, which drops one side's unmatched last chunk. A target whose
  final chunk had been removed by episodic memory (checkpoint 8, chunks [0]) was accepted, the source's new chunk was
  appended and the target's end advanced to 12, and only the final digest then failed. The comparison now pairs
  the chunks with `zip_longest`, so a missing trailing chunk on either side refuses the recording before anything is
  written. Each batch is also checked to be contiguous from the target's end before its transaction opens, so a gap
  in the source fails with a clear error instead of a database error. Python only, no SQL change.
  - Tests: a unit test of the prefix comparison in both directions, and against a database the issue's reproduction
    (target compacted through `morlet_set_level`), its mirror (source compacted) and a source gap; each asserts the
    target's chunks and checkpoint are unchanged. The unit test and the reproduction failed before the fix; the gap
    test raised a database error, though the target was rolled back. CI now runs `test_morlet_ship` and
    `test_morlet_s3` against the database and fails when they are skipped; before, the importer step ran them
    without a database and they were skipped.
- **WinCC OA: the clock estimate no longer counts the companion's own latency.** The estimate
  `|received_ns − observed_ns| + rtt_ns/2 + daq_bound` took `received_ns` after the body was parsed and a database
  connection opened, and the adapter's `rtt_ns` was the round trip of `GET /v1/health`, which queries the database
  for every asset. With a slow database every heartbeat exceeded the 50 ms bound and all changes were derived as
  `clock_exceeded`.
  - The companion now takes `received_ns` when the request arrives.
  - A new `GET /v1/clock` (authenticated, no database work) returns `{"schema", "companion_ns"}`; the adapter
    measures its heartbeat RTT there. Against an older companion without it (404) the adapter keeps the health RTT
    and logs this once. Additive within the unreleased protocol `morlet-winccoa/1`.
  - Tests: the companion's `Clock` tests (a 200 ms database connection, and `/v1/clock` needing the token and no
    database) and two adapter tests (RTT from `/v1/clock` with a slow health; the 404 fallback). They failed before
    the fix.
- **WinCC OA: an investigation whose matches are all cut for size is `response_too_large`, not `ok` (#497
  follow-up).** Before, it arrived as `ok` without matches, which reads as "nothing found"; `detail` now says how
  many matches were found. No new status.
- **WinCC OA: investigation responses stay within `response_bytes` (#497).** Fixed: the 256 KiB limit was checked
  before the truncation report and the correlation fields (`state`, `current`, `superseded_by`) were added, and the
  source interval's context was never bounded. One 300,000-character source context value gave a
  `no_matches` body of over 300,000 bytes, and matches could be dropped while that context stayed.
  - The bound now applies to the HTTP body as sent (the same encoder), measured with the largest correlation
    fields and measured again on every response. While the body is too large, the companion cuts source context
    values to 1,024 characters (`value_chars` gives the original length), then drops match context, labels and
    overviews, then trailing source context rows, and finally trailing matches.
  - `truncated` lists the steps that changed the result and the new `omitted` counts what was cut. A result that
    still does not fit gets the new status `response_too_large` (HTTP 200, with `result_status`), which always
    fits. `response_bytes` must now be at least 2,048. The adapter writes the status and result unchanged.
  - Tests: `ResponseBoundTests` in `test_offline.py` (the issue's reproduction; matches kept over oversized source
    context; results just below the limit before metadata; the body received over HTTP for POST, GET and after
    supersession; the `response_too_large` envelope at the smallest limit). All six failed before the fix.
    `test_response_size_limit` now checks the received body with no slack, and an adapter test covers the new
    fields and status.
- **WinCC OA: a heartbeat no longer lands before a pending gap (#496).** The adapter chose whether the last pending
  gap fit in a message without heartbeats, then added them. When the heartbeats took the last room (by count or by
  bytes), the gap moved to the next message and the heartbeat was committed before it. Derivation took that
  heartbeat as the last contact before the gap and derived context across the disconnect, where evidence is
  missing. The outbox now chooses the message with the room its heartbeats take: a message that cannot hold the
  last pending gap beside them carries no heartbeat, and the heartbeats go after the gap. No protocol or schema
  change; context already derived from such an order is not corrected by this release.
  - Tests: two adapter tests (count- and byte-bound, the issue's reproduction), an outbox test, and
    `HeartbeatBeforeGap` in the end-to-end suite, which passes the adapter's messages through the companion's
    `parse_message` and `derive.compute` and checks that no state extends past the last contact before the gap.
    They failed before the fix (the end-to-end one with a batch [1 s, 10 s) across the outage).
- **MCP `labels`: the labels of a collection and what they mean (#333).** A read-only tool lists every active label with
  its glossary definition, unit and source, how many intervals, recordings and samples carry it, when it was first
  and last given, and a few examples; `undefined_labels` names the labels nobody defined. Before, an agent saw
  definitions only for the labels inside one decision state. Row-level security applies as for every companion
  table; a test checks a restricted role in both enablement orders.
- **Steward sidecar image serves metrics (#489).** `deploy/steward/Dockerfile` did not copy `metrics.py`, so
  `steward.py metrics` failed in the sidecar with `ModuleNotFoundError`. A test now checks that the image copies every
  module `steward.py` imports.
- **Operator runbooks (#197).** `docs/runbooks.md` adds disk full, WAL growth (replication slots, a failing archive,
  long transactions), rebuilding envelopes, probe rows and indexes with coverage before and after, retention and
  archiving to Parquet and S3 with the existing tools, upgrading with the way back from chunk format version 6, and a
  first-hour triage. Each was run by hand against the 0.3.14-alpha.1 release image, with the full disk simulated on
  small Docker filesystems; what was not exercised is marked. Found on the way: after memory level 4,
  `morlet_build_envelopes` keeps returning skipped windows for that recording, so the steward's envelope job does not
  move on; and the steward sidecar image lacks `metrics.py`, so `metrics` runs only from a checkout.
- **WinCC OA integration, phase A (#474), experimental, awaiting validation in WinCC OA.** A Python companion in
  `integrations/winccoa/` turns WinCC OA observations into ordinary context rows and answers investigations through
  the shipped search, with a replay machine, a compose setup on the release image and tests against a disposable
  MorletDB. No WinCC OA is involved yet; the adapter (phase B) and native acceptance (phase C) are not built.
  Apache 2.0, community-maintained, no Siemens certification or partnership.
- **WinCC OA integration, phase B (#474): an experimental WinCC OA adapter, awaiting validation in WinCC OA.** A
  WinCC OA JavaScript Manager script in `integrations/winccoa/adapter/` (CommonJS, Node.js 22, no dependencies)
  that reads configured asset datapoints and sends their values, source times and quality to the companion over
  loopback (`morlet-winccoa/1`, bearer token from a 0600 file). It batches observations per session seq and
  resends them until acknowledged, stops in an error state on a conflicting retry, sends snapshots after a
  (re)connect and gaps where evidence is missing, sends heartbeats with RTT, runs investigations from its own slot
  datapoints and writes results back only for the slot's current request. It writes only to its own namespace;
  an idempotent bootstrap creates it. `API.md` lists every WinCC OA API element used, with its documentation page;
  whether the JavaScript API delivers source time and quality attributes is unconfirmed and is a setting, with a
  fallback to the value alone. Tested on a fake of that documented surface and end to end against the real
  companion and the release image; it has not run in WinCC OA. CI builds a bundle with a manifest of file hashes;
  publishing it with releases waits for the owner. Apache 2.0, community-maintained, no Siemens certification or
  partnership; WinCC OA is installed and licensed separately.
- **Licensing: Apache 2.0 for everything.** The open-core split of #473 is withdrawn: no enterprise licence, no
  `enterprise/` layer, no CLA and no licence-boundary check. Every part of MorletDB, integrations included, is under the
  Apache License 2.0 ([licensing](docs/licensing.md)).
- **Reference collectors: context values are the state alone (#480).** The OPC UA and MQTT example collectors stored
  status and timestamps inside each context value. Segment context is built from whole values, so the same state in
  two cycles never matched, and comparisons with history found no earlier segment in the same context. They now
  store the value alone; a status other than good becomes its own event, `<key>.status`, at the same sample.
  - A change holds from the first sample at or after its source time, computed exactly. Before, the offset was
    rounded to the nearest sample, which could give up to half a sample period to the wrong state.
  - The OPC UA collector no longer stores the server time as the source time when the source timestamp is missing;
    such a change is not placed.
  - Context written by earlier versions of these examples keeps its old shape. A redelivered old message now
    conflicts with the stored batch, because the batch ids are unchanged.
  - Tests: `test_context_rows.py` for both collectors (placement on and between samples, rates that are not whole
    numbers, the same state in two cycles, status events), run in CI without a server or broker.

## 0.3.14-alpha.1

SQL version 0.3.11, with an update script from 0.3.10: run `ALTER EXTENSION pg_morlet UPDATE` after installing.
Python SDK 0.1.0a7. **Chunk format version 6 is written by default** for float32 samples where it is smaller: releases
up to 0.3.13-alpha.1 cannot read those chunks, so a downgrade needs them re-appended with
`morlet.float32_chunks = off` first. Existing chunks keep their format.

- **Float32 samples about half the size: chunk format version 6, on by default (#326, study B8).** Chunks whose
  samples are all float32 values widened to float64, such as PLC and CNC controller signals, are coded in float32
  terms, on a float32 grid or as 31-bit magnitudes with sign runs. A version-6 chunk is kept only where it is
  strictly smaller than the configured format's chunk; every other chunk is written byte for byte as before.
  - Setting: `morlet.float32_chunks` (`on` by default, `off`), at any level. Reads decode every version whatever
    the setting. Checked like any chunk with `morlet.verify_appends` on.
  - Compatibility: pg_morlet 0.3.13-alpha.1 and earlier, and their decoders, cannot read version-6 chunks.
    Compressed transfer sends samples to clients that do not report version 6; the native decoder now reports 6.
    Embedded-edition files (file format 1) never contain version 6. Before a downgrade, re-append such chunks
    with the setting off.
  - Measured (B8, frozen protocol): on 321 IU4 runs, force 3.02 and controller channels 2.29 bytes per sample
    instead of 6.60 and 6.52; table level 3.36 and 3.03; no chunk larger on B6's 30 inputs; same bytes on macOS
    arm64, Linux arm64 and amd64. Encoding integer counts that fit in float32 is slower (about 13–15 instead of
    62 M samples/s) for a 1–4 % gain ([results](evaluation/storage_b8/RESULTS.md)).
  - Tests: golden chunks, a cross-platform equivalence file, property and malformed-chunk tests, Kani proofs, a
    `decode_v6` fuzz target, and database tests for the setting and append verification.
- **Context values build about 4× faster (#414).** On encoded collections, `morlet_build_context_values` now
  reads a segment in one raw read (`morlet_read_interval_raw`) and computes its values from the bytes with the new
  internal `morlet_simple_values_raw`. Before, it joined 32,768-sample float8[] pieces in PL/pgSQL, and every join
  copied the growing array: about half of the time for a 220k-sample segment. `simple()` also checks and sums in one
  pass and takes the moments, peak and sum of squares in a second (it used six). Each sum adds the same terms in the
  same order from the same start, so every value is bit-identical.
  - Tests: against the six-pass version on continuous, quantised, signed-zero, tiny, maximal and offset data, and
    against the float8[] path on segments that span several pieces.
  - Measured on an M-series Mac: 7 channels of 220k samples took 82–87 ms instead of 320–346 ms (alternating, same
    session); `simple()` alone takes 1.00 ms instead of 1.40 ms.
  - Collections with float8[] chunks keep the old path.
- **Prometheus metrics from the steward (#197).** `morlet-steward metrics --listen HOST:PORT` serves `/metrics` in
  the Prometheus text format, using only the standard library. It reports:
  - the steward's overall state and items, heartbeat age, breakers, recent actions and waiting plans;
  - the ingest hold, and disk free, total and database bytes;
  - the last integrity pass per collection;
  - `morlet_collection_status` per collection and window size;
  - dead tuples and vacuum age of each collection's tables.

  A scrape only reads; queries have a 5-second timeout, and per-collection statistics are cached (60 s by default).
  It is tested offline (text format, an unreachable database) and against a database (`test_steward_db.py`).
- **`morlet_compare_summary` computes the pooled spreads once (#335).** For the duration deviation it called
  `morlet_compare_to_history`, which computed the pooled spreads only to discard them; it computed them again for
  `calibrated_score`. The comparison's body is now the internal `morlet_history_comparison`, with the spreads
  optional: `morlet_compare_to_history` calls it with them (same signature and results), `morlet_compare_summary`
  without them for the duration deviation. On a 320-segment history `morlet_compare_summary` took 23 ms instead of
  35 ms (p50), with identical results on every segment. The decision state (`tools/mcp/decision.py`) already
  compares in Python without the spreads; it calls `morlet_compare_summary` only for the summary quantile.
- **Search can leave out the same part or the whole source recording (#384).** On cyclic production
  `morlet_search_similar` returned the next cycles of the query's own recording, because it leaves out only the
  windows overlapping the query. The new, experimental `morlet_search_similar_excluding` returns the same matches
  with evidence as `morlet_search_similar_evidence` and takes `exclude`: `'window'` (the default, identical results),
  `'occurrence'` (every current context segment whose occurrence, e.g. the part, equals the query's, in any
  recording, as the history comparison excludes the same occurrence), `'recording'` or `'none'`. Excluded windows are
  left out of the scans and of the `max_candidates` count on both paths; probe search also leaves recordings
  excluded whole out of its index scans. The MCP tool
  `search_similar` and the Python SDK's `search_similar` take `exclude`. The stable search functions keep their
  signatures, statements and results; their bodies moved into internal functions that accept excluded ranges.
- **The image sizes `shared_buffers` to small memory limits (#466).** Under a container memory limit below 512 MB
  the image starts PostgreSQL with `shared_buffers` at a quarter of the limit (at least 16 MB) instead of the
  default 128 MB, unless `shared_buffers` is set on the command line, with `ALTER SYSTEM` or in `postgresql.conf`;
  `MORLET_AUTO_SHARED_BUFFERS=off` turns it off. At 256 MB the default left as little as about 20 MB that the
  kernel could not reclaim after a bulk load, and a backend was killed once (Study M1d); with 64 MB the peak fell
  by about 80 MB with no measurable change in speed. Limits of 512 MB and more, and runs without a limit, are
  unchanged. The release workflow checks every case (`deploy/test_memory_sizing.sh`).

## 0.3.13-alpha.1

Security and data-safety release: SQL 0.3.10 (`ALTER EXTENSION pg_morlet UPDATE` from 0.3.9; the update also puts the
episodic-memory tables of collections already under row security under it), Python SDK 0.1.0a6. The chunk format is
unchanged; existing collections keep their layout. Steward installations run `steward.py init` again.

- **Steward plans: the approval rules hold at the table (#439).** A trigger on `morlet_steward.plans` enforces the
  plan workflow for every write, not only through `decide()` and `apply()`: a new plan is undecided and unapplied,
  with its author, creation time and 24-hour validity set by the database; a plan's kind, target, payload, evidence
  and validity never change; a decision is made once, by an approver other than the author, before expiry; an
  application is made once, of an approved, unchanged, unexpired plan; plans are not deleted. Existing installations
  get it by running `steward.py init` again.
SQL version 0.3.10, with an update script from 0.3.9: run `ALTER EXTENSION pg_morlet UPDATE` after installing.

- **A representative keeps its samples while it represents an episode (#440).** `morlet_set_level` checked the
  representative only when an episode moved to level 2; a later move could take the representative to level 3 or 4,
  leaving the level-2 episode without a real example. Now, after all moves of a call (stored levels overlaid with the
  call's moves, so dry runs too), no level-2 episode may name a representative above level 1, or the whole call is
  refused; the members can leave level 2 in the same call. The representative row is locked while it is assigned, so
  concurrent moves cannot break the rule. Affects all releases with episodic memory.
- **Episodic memory under row-level security (#438).** `morlet_enable_row_security` now covers the memory tables
  (episodes, ledger, kept summaries: they follow their recording; memory runs: visible to the role that started
  them), and `morlet_enable_memory` applies it at once when the collection is already under it. The update to
  0.3.10 applies it to every collection already under row security, so existing memory tables are covered without
  a manual step (an update by a role that cannot alter one of them fails and rolls back).
- **Envelopes build on after compaction removed the first windows (#441).** `morlet_build_envelopes` read the stride
  from the first stored window after 0; once level-1 compaction had removed the early windows, a rebuild with the
  original stride failed (`built with stride 6144, not 2048`), new samples stayed unsearchable and the steward's
  envelope job could trip its breaker. When that first window does not match, the builder now checks that every
  stored window lies on the requested grid and every grid position without a window is one it skips itself (out of
  search, or samples removed); another stride's grid is still refused.
- **S3 import resumes objects that were cut off (#442).** `morlet_s3.py import` treated any recording carrying an
  object's key and ETag as proof that the whole object was imported, but the importer commits in batches, so an
  interrupted object was skipped on the next run and its remaining samples and channels never arrived. Objects are
  now imported one at a time and recorded as complete in `<collection>_s3_imports` only after the importer finished
  them; anything else is imported again (identical chunks are no-ops). Collections imported before have no record,
  so their objects are read once more on the next run.
- **Chunk shipping checks the target before writing (#443, #444).** An existing target recording must have the
  source's parameters (rate, channel, unit, metadata, quantum, window, stride, normalization, extractor); before,
  shipping into an empty recording at another rate succeeded and reported `identical: true`. The target's existing
  chunks must equal the source's first chunks byte for byte and on the same boundaries; before, a conflicting
  prefix was only detected after the source's later chunks had been committed, leaving a mixed recording. A run now
  ships up to the source end read at its start, so a source that keeps recording no longer fails the final check.
  The SDK's `export_file` refuses a file recording with other parameters in the same way. Affects 0.3.12-alpha.1.
- **Decision states from memory: `decision.HistoryCache` (#403).** A process that decides cut after cut passes
  `history_cache=HistoryCache()` to `decision_states` and keeps it: each collection's current segments with values and
  its active labels stay in memory, indexed by rate, channel, unit, spec and context, and each call fetches only new
  segments (and values built since for known ones). A fingerprint read in the same snapshot (highest segment and
  label ids, numbers of current segments and active labels) reloads the pool when a segment went stale or was
  deleted, and the labels when they changed. The states are identical to the uncached ones (a test changes the data
  between calls: new cuts, late values, labels added and retracted, segments rebuilt, a recording deleted). On a
  Raspberry Pi 3B+ with ~57,000 segments, p50 per decision of 9 signals 1.5 s -> 0.68 s; the fingerprint's counts
  (~0.2 s there) are the next step.
- **Decision states with long histories faster (#403).** simple-v2's grid check (`quantised_step`) ran in pure
  Python over every value column of the history; it now uses numpy with the same float64 operations. A history's
  comparison floors are computed once, and neighbours are ranked with one sort. The states are identical to before;
  a test compares the grid check with `morlet_quantised_step`. On a Raspberry Pi 3B+ with ~600 earlier segments per
  signal, these parts took about 0.7 s of each decision; the history query remains the larger cost.

## 0.3.12-alpha.1

SQL version 0.3.9, with an update script from 0.3.8: run `ALTER EXTENSION pg_morlet UPDATE` after installing.
Python SDK 0.1.0a5 (reads and transfers Grizzbit 2.1 chunks). The default chunk format is unchanged (Grizzbit 1);
Grizzbit 2.1 is opt-in. Existing collections keep their layout and their value rules (`simple-v1`); new collections
get `simple-v2`.

- **Lossless chunk shipping from edge to centre (#420).** `morlet_encoded_chunks` returns a recording's stored
  chunks as bytes; `morlet_append_encoded_chunk` appends a chunk that another MorletDB encoded, keeping its bytes,
  after decoding it and running the usual append checks (offset, identical replay a no-op, conflicting samples
  refused, ingest hold, checkpoint, summary). `tools/ingest/morlet_ship.py` ships recordings with them: it creates
  the target recording with the source's parameters, resumes at the target's end, and compares the SHA-256 of all
  chunk bytes at the end (`docs/chunk-shipping.md`).
- **MCP: negative search answers state their scope, checked by a scripted conversation (#379).**
  `tools/mcp/scope_conversation.py` asks the server, through its own tools, the questions an analyst would ask of
  a collection with a period out of search, and fails when a search without a hit does not say what it searched
  and what it did not; the transcript is in `examples/mcp-scope/TRANSCRIPT.md`, and the test runs it. It found
  one weak answer: a search whose filters matched no recording said "every period of the matching recordings
  was searchable"; it now says that no recording matched and nothing was searched.
- **Alarm and PLC messages as context events (#421).** `tools/ingest/morlet_events.py` places each message of a
  log (CSV: time and message columns) as a context event on the recordings whose time range contains it, at the
  sample its time maps to (optionally only on the recordings of the message's machine), with the recording's
  measured time uncertainty (#393) where known. An identical re-import is a no-op. `decision_state` lists the
  events inside its segment (`events`: key, value, sample, offset in seconds).
- **MCP `trend` over an order key (#334).** `order_by` (a metadata key such as `cut`) orders the recordings by
  that key, numbers numerically, instead of by time. Numbered cuts of a tool, which have no clock time, then get
  a trend and change points named by the order value (`first_change_order`). Without a start time, the error
  now points to `order_by`.
- **Label glossary (#333).** `morlet_define_label(collection, label, definition, unit, source)` records what a
  label means; `morlet_label_definitions(collection)` lists the definitions. Context enabled from SQL 0.3.9 on
  gets the table; existing collections get it with their first definition. `decision_state` returns, for the
  labels it shows, their definitions (`label_definitions`) and the labels nobody defined (`undefined_labels`),
  and logged precedents carry them. In a demo session an agent had read `not_sharp` (flank wear above 0.2 mm)
  as the 0.3 mm replacement limit.
- **MCP `search_similar`: `exclude="occurrence"` (#384).** On cyclic production, the useful answer is the same cut
  on earlier parts. `occurrence` drops hits from the query's own part, cycle or run (the occurrence of the
  context segment that contains it), but keeps the other parts in the same recording, which `exclude=recording`
  drops as well. Tested on one recording of three parts.
- **`decision.finish_recordings`: build a cut's channels on several connections (#414).** Context, segments and
  values for several recordings at once, spread over the given autocommit connections (one thread each, each
  recording in its own transaction), with the same results as one by one. On a Raspberry Pi 3B+, 4
  connections took the end of a 7-channel cut from 1.21 to 0.72 s (p50, with #423); 7 connections were slower.
- **Logged decisions keep their precedents (#418).** `decision.log_decision` stores, beside the state the model
  saw, its k nearest labelled precedents (default 3): the state's examples (labelled cases from the whole
  history), else its labelled neighbours, never logged decisions, with recording, sample range, distance and
  labels. When the state held none, `precedents_note` says so. `decisions` and the MCP tool return them without
  the full state. History grows and labels change, so the precedents of that moment are part of the evidence.
  Decision log version 2.
- **Steward: integrity checks get a minimum share under load (soak S1).** On a busy edge device the 1-minute load
  stayed above the steward's gate and the builders always had new data, so `morlet_verify` never ran ("public.live
  verified never"). A due verification now gets one batch at least every 15 minutes (`--verify-share-every`),
  before the builders and despite the load gate; disk pressure still stops it. A missing chunk summary counts as
  builder backlog (`summaries_pending`), not as damage: under continuous ingest new chunks lack one for a while,
  and counting them would have raised a false alarm on every pass.
- **`morlet_add_context` no longer scans the whole context table (#414).** Every call looks its batch up by id
  (identical retries are no-ops). Without an index that was a sequential scan, growing with the collection: 33
  of 48 ms per call on a Raspberry Pi 3B+ with 27,000 context rows. Context enabled from SQL 0.3.9 on gets an
  index on `batch_id`; `morlet_index_context(collection)` adds it to existing collections (once, idempotent).
  On the Pi, one call dropped from 48 to 24 ms.
- **Segment values faster: p75 by selection, not a full sort (#414).** `simple-v1`'s 75th percentile takes the two
  order statistics it needs by selection (O(n)) instead of sorting every sample; the values are bit-identical (a
  test compares with the sort; on a Raspberry Pi 3B+ both builds wrote the same SHA-256 over all values). One
  220,000-sample segment: 4.75 → 1.44 ms on an M-series Mac. End of a 7-channel cut on the Pi (context,
  segments, values): p50 1.38 → 1.21 s sequentially, and 0.81 → 0.72 s when the channels are built on 4
  connections.
- **Clock drift is detected and reported (#393, first part).** The importer fits the rate a CSV time column
  actually shows (`time_axis.fitted_rate_hz`, `rate_error_ppm`). When the timestamps depart from start + rate by
  more than one sample, it warns per recording and in the report. MCP `locate_time` says per match how the time
  is derived (`time_basis`: start + rate) and, when an import measured the departure, the uncertainty in
  seconds and samples. Time anchors, which would correct the drift, are not implemented yet.
- **Value rules `simple-v2`: a near-zero median on a quantised history counts as zero (#387, study V2).** A p75
  history of 0, −1 and −2 converter steps had a median of half a step, so a segment at 0 deviated by exactly 1.0
  and dominated every score. Under `simple-v2`, a history whose distinct values (at least 3) lie on multiples of
  their smallest gap is quantised, and a median within two steps of zero is treated as zero (`zero_median`), in
  `morlet_compare_to_history`, `morlet_compare_summary`, `morlet_history_neighbors`, `morlet_value_spreads` and
  the decision state (`history.value_rules`). Values that are not quantised compare exactly as before, and the
  stored values are unchanged. The rules belong to the collection: `morlet_value_rules` reads them and
  `morlet_set_value_rules` sets them. Context enabled from SQL 0.3.9 on starts with `simple-v2`; existing
  collections keep `simple-v1` until switched. Study V2 (`evaluation/values_v2/`, protocol frozen before any
  run): the artefact disappears, continuous values are unchanged, and C2's and C3's AUROCs are identical under
  both rules (0 of 37,670 and 0 of 24 history medians affected). New functions: `morlet_quantised_step`,
  `morlet_value_floors`, `morlet_value_rules`, `morlet_set_value_rules`; the 0.3.8 → 0.3.9 update script adds them.
- **Importer: wide plant exports (#388).** For CSV, `--time-column` now sets the start time (ISO 8601) and,
  without `--rate`, the rate from the median row spacing. The metadata records how far the timestamps depart
  from the even axis; they are not corrected. `--context-columns program,block` stores controller columns as
  context on every signal (runs of equal value, empty cells keep the last value) and enables context on the
  collection if needed.
- **MCP `trend` per context segment (#385).** `segment_context` (a JSON object such as `{"phase": "cut"}`) takes
  the measurement points only inside current context segments whose context contains it, from each segment's
  start (a segment shorter than `samples_per_point` is measured whole). Without it, `trend` measures from each
  recording's start, which on machining data is the idle lead-in before the cut.
- **Decision state about ten times faster, all channels of a cut in one call (#403).** `decision.decision_states`
  returns the states of several segments; `decision_state` is its one-segment form. The history of all segments
  that share a context is read in one query, and medians, quantiles and neighbour distances are computed in Python
  with the SQL functions' rules (checked against `morlet_compare_to_history` and `morlet_history_neighbors` in
  `tools/mcp/test_decision_db.py`). The SQL path read the collection three times per channel and also computed the
  pooled spreads, which the state does not use. On a synthetic history shaped like a milling study (3 tools x 315
  cuts x 7 channels), seven channels took 259 ms on an M-series Mac before and 16 ms after, and on a Raspberry Pi
  3B+ 3.8 s before and 0.26 s after (median). On the real PHM 2010 milling data on the Pi (3 tools x 315 cuts,
  100 decisions of c4 and c6 late in life, soft temperature limit active), a cut's 7 states take p50 256 ms and
  p95 296 ms, from 4.7 s and 5.1 s. `decision.segments_at` looks up several segments in one query. State version 4:
  a value's status no longer reports `no_pooled_spread` (it is `ok`), since the state carries no calibrated
  deviation; values, medians, deviations, quantiles and neighbours are unchanged.
- **Decision-state examples search the whole history and say when there is none (#404).** Examples were the
  labelled cases among the 50 nearest segments, so late in a tool's life, when the nearest segments were its own
  unlabelled cuts, a labelled case further away was missed. Now the nearest labelled cases of the whole history are
  returned, `examples_note` states when none exists, and `example_match_keys` (also an MCP tool argument) lets
  examples come from a wider context, such as other tools of the same process.
- **`morlet.chunk_format`: a misspelt value fails, never writes Grizzbit 1 quietly.** PostgreSQL keeps a value set
  before pg_morlet's library loads (`SET` early in a session, `ALTER DATABASE/ROLE ... SET`, `postgresql.conf`,
  `-c`) and, for an enum setting, only warned about an invalid one and used the default. The setting is now a
  string checked by pg_morlet: once the library is loaded, `SET` refuses an invalid value; a value from before makes
  every append fail with `invalid value for parameter "morlet.chunk_format": "..."; available values: grizzbit1,
  grizzbit21`, storing nothing. Values are exact and lower case (`grizzbit1`, `grizzbit21`). An invalid
  `morlet.verify_appends`, however it was set, already failed every append; the message now names the value
  (`invalid value for parameter "morlet.verify_appends": "..."; available values: on, off`). Before a session's
  first `morlet_*` call, `current_setting` shows only explicitly set values; check with `SHOW` after one.
- **SQL 0.3.9: `morlet_encode_chunk` and `morlet_chunk_batch` are STABLE, not IMMUTABLE.** Their output depends on
  `morlet.chunk_format`, so PostgreSQL could fold or cache an IMMUTABLE call (for example in a generic plan) and keep
  bytes encoded under another setting; the samples were exact either way. Encoding works before the update; the
  update only changes the two functions' volatility.
- **Grizzbit 2.1, chunk format version 5, opt-in (#377, study B6):** `SET morlet.chunk_format = grizzbit21` makes
  every append path keep a version-5 chunk (last-place corrections once per grid index, per-chunk LPC) wherever it
  is strictly smaller than Grizzbit 1's chunk, which is stored otherwise, byte for byte. The default stays
  `grizzbit1`; existing chunks are never rewritten.
  - **Study B6 passed** all six criteria: waveforms 12.6% smaller in total and none larger, decode ≥ 53.1 and
    encode ≥ 10.8 M samples/s per thread, identical bytes on four platforms, B3 standing kept
    (evaluation/storage_b6/RESULTS.md).
  - Write-time verification (#366) covers version 5, with no fallback. Version 4 stays reserved and rejected.
  - Every reader of this release decodes version 5 whatever the setting. **Readers older than this release cannot
    read version-5 chunks**; downgrading needs them re-appended with `grizzbit1`.
  - **Compressed transfer negotiates the version:** the native decoder (`morlet-ffi`) and
    `transfer::MAX_CHUNK_VERSION` report 5; SQL's `max_chunk_version` default stays 3, so a client that states no
    version, or a lower one, receives samples.
  - **File format 1 stays Grizzbit 1:** its writer never writes version 5 and its reader refuses it.
  - The SDK labels a Grizzbit 2.1 server's encoder. `grizzbit::encode` is unchanged (Grizzbit 1 goldens and
    `testdata/grizzbit/encoder-equivalence.bin` byte for byte); `grizzbit::encode_with(.., Format::Grizzbit21)`
    writes version 5.
  - Specification: docs/chunk-format.md, "Version 5"; overview and limits: docs/grizzbit.md.

## 0.3.11-alpha.1

SQL version 0.3.8, unchanged; Python SDK 0.1.0a4. The chunk format is unchanged; existing collections keep their
layout.

- **MCP server starts under `python -I` again (#382):** `morlet_mcp.py` loads its sibling `decision.py` by path. In
  0.3.10-alpha.1 the server fails in isolated mode with `No module named 'decision'`; a test now imports it under `-I`.

- **MCP server, findings from a field evaluation (#384, #386):**
  - `search_similar` takes `exclude`: `"recording"` drops every hit in the query's recording, and `"metadata:<key>"`
    drops hits from recordings sharing the query's value of that key (e.g. the other channels of the same part). It
    fetches up to 100 candidates so that `top_k` hits remain, and reports how many were left out. The SQL option
    remains open in #384.
  - `coverage` treats recordings that overlap in time (channels of one acquisition) as one recorded block, so covered
    time is no longer added up per channel (`covered_fraction` stays at most 1), and snapshots recorded on several
    channels are recognised as snapshots. New fields: `recorded_blocks`, `recordings_per_block`.
  - `locate_time` says when a time falls into a gap, or before the first or after the last recording, and names the
    nearest recording on each side.
  - `latest` reports a too-small `limit` by that name instead of the SQL argument `max_recordings`.
- **Docs (#389):** `morlet_read_interval_raw` returns a bare `bytea`, while `morlet_read_interval` returns a table with
  `samples`; notes for Windows (no `chmod 600` on NTFS, running the tools from a container).

- **The chunk codec is now the `grizzbit` crate (Grizzbit 1 = chunk format versions 2 and 3, unchanged):**
  `crates/grizzbit` holds the encoder, decoder, CRC-32C, sample limits, unit and property tests, golden-chunk test,
  Kani proofs and the codec's fuzz targets, with no dependencies. `morlet_core::rawcodec` re-exports it, so every
  existing path keeps compiling; `morlet_core::MAX_SAMPLES` and `MAX_AMPLITUDE` are the codec's limits.
  `CodecError::Signal` now carries `grizzbit::SampleError` (same messages; `SignalError: From<SampleError>`). No
  byte changes: a new frozen vector (testdata/grizzbit), written by the encoder before the move, must be
  reproduced exactly, and SQL function names and messages are unchanged. The crate is not published.

- **Docs: the chunk codec is named Grizzbit:** [docs/grizzbit.md](docs/grizzbit.md) describes it (what it does, why it
  is lossless, where it is strong and weak in B4, lineage, versions, the planned Grizzbit 2 of #326);
  docs/chunk-format.md is retitled "Grizzbit format specification" with its content unchanged (Grizzbit 1 = chunk format
  versions 2 and 3); the README and report 0.22 (paper Section 4, supplement Section 1) name it. No format or behaviour
  change.

- **Every append path proves at write time that a chunk decodes to its input (#366):** with
  `morlet.verify_appends` on (the default), the batch append `morlet_append_chunks_raw` decoded each encoded chunk
  again and compared it bit for bit with its input, but the single-chunk append `morlet_append_chunk` (and so
  `morlet_append_chunk_raw`, `morlet_append_chunks`, and the batch append's chunk-by-chunk fallback for retries,
  overlaps and float8[] collections) stored `morlet_encode_chunk`'s output unchecked. `morlet_encode_chunk` now
  runs the same check, from one function shared with the batch path, so no SQL function changes. The codec was
  and is lossless by design and every chunk keeps its CRC-32C; this closes the gap in the write-time proof.
  Tests: the single-chunk path stores the same bytes with the check on and off, and refuses (single and batch)
  a code that does not decode to its input, which with the check off is stored, so the check is what refuses it.

- **File and server transfers verify samples, not chunk bytes (#356):** `Client.import_file` and
  `Client.export_file` compared a hash of the chunk bytes on both sides after every 256 chunks, and to continue a
  recording. A file whose chunks another encoder version wrote (the same samples as other bytes) would have been
  refused with "chunks differ after the import", although no sample was lost. They now compare a hash of the
  decoded float64 samples, every bit (hashed by the server from `morlet_read_interval_raw`), and continue a
  recording if its samples equal the other side's first samples. The chunk bytes are still compared when both
  sides report the same encoder version, and reported: `report=[...]` collects a `TransferCheck` per recording.
  Tests import, verify and continue a file written with other chunk bytes, export server chunks written with
  other bytes, and refuse a sample changed by one ulp, a changed sign of zero, and a sample changed on the way.

- **Sample rates up to 100 MHz (#342):** recordings without feature extraction (`extractor 'none'`) accept rates up
  to 100 MHz instead of 200 kHz, so acoustic emission and ultrasound (1–10 MHz) can be stored, read and summarized
  losslessly. Nothing else depended on the rate. L1's rate points at 1, 2.5, 3.125, 10 and 100 MHz: every derived
  time exact, every sample read back identical, about 7 M samples/s per writer at every rate
  (evaluation/limits_l1/results-342). Rates above 100 MHz are refused with a clear message. Search features keep
  their domains (128 Hz–200 kHz, and 1–128 Hz).

## 0.3.10-alpha.1

SQL version 0.3.8, with an update script from 0.3.7. Python SDK 0.1.0a3. The chunk format is unchanged;
existing collections keep their layout. New: the embedded edition (experimental) and file format 1.

- **Embedded edition, experimental (#351):** MorletDB in one SQLite file, with no server. Implemented in
  `crates/morlet-sqlite`, with SQLite included, as a Rust library, a C interface and the `morlet-sqlite` command line.
  In Python: `morletdb.open("x.morlet")`, which offers ingest, append, read and stats. Chunks and summaries are byte
  for byte pg_morlet's, so interval statistics are the same bit for bit (cross-checked against pg_morlet). `Client.import_file` and `Client.export_file` move recordings between a file and a server
  chunk for chunk, checking the chunk bytes on both sides. The SDK's platform wheels carry the library, and the
  release attaches `morlet-sqlite-<platform>.tar.gz` (the command line, the library and a C header).
  [docs/embedded-edition.md](docs/embedded-edition.md).
- **File format 1, a portable format for lossless waveforms (#351):** [docs/file-format.md](docs/file-format.md)
  specifies the file (tables, meaning, rules) with a compatibility promise. [docs/chunk-format.md](docs/chunk-format.md)
  now specifies decoding exactly (bit stream, prediction, integer mappings, chunk summaries).
  `reference/python/morletfile.py` reads the format with the Python standard library alone. CI checks it and the
  library against a committed corpus covering every chunk kind (`testdata/morlet-file-1`), and against fresh files
  from the library.
- **Exact times at slow rates (#343):** converting a time to a sample (`morlet_time_to_samples`) and the time filters,
  `before_only` cutoffs, hit times of search and acquisition alignment computed with `sample_rate_hz::numeric`,
  which rounds a float8 to 15 significant digits. At 1/60 Hz (0.0166666666666667, above 1/60) a time exactly at a
  sample instant mapped to the next sample; about half of all whole-second periods were affected. A rate is now read
  as the exact fraction it stands for (`morlet_rate_ratio`: 1/60, 1/7, 25600/1, or its exact decimal) and sample
  boundaries are computed in integer arithmetic. Found by the L1 limits study; a regression test checks 2,001
  sample instants at periods of 1, 3, 6, 7 and 60 s; checked once over every whole-second period from 1 to 3,600 s.
  Rates such as 25.6 kHz and 64 kHz map exactly as before. `morlet_time_to_samples` costs about 50 µs per call
  instead of 22; where it runs per row (time filters, `before_only`) the fraction is computed once per query.
- **Interval statistics on very long recordings (#340):** on a recording of 10^9 samples, statistics over 10^6
  samples took 5.4–6.1 ms instead of about 0.6 ms. The query itself took 0.1 ms; the rest was PostgreSQL compiling
  it (JIT), because the planner's row estimate, and so its cost, grew with the table until it crossed
  `jit_above_cost`. The general path (`morlet_interval_buckets`, behind `morlet_interval_stats` for long intervals and
  `morlet_interval_overview`) now runs with `jit=off` and takes 0.6–0.8 ms there. The fast path (#348, #349) already
  avoided it for intervals below 2^20 samples.
- **Faster interval statistics (#346):** `morlet_interval_stats` over an interval shorter than a roll-up block
  (2^20 samples) on a collection without memory levels now runs the chunk aggregate directly, through a new internal
  Rust function (`morlet_interval_stats_fast`) that resolves the collection's tables through the system caches and
  keeps its prepared query per session: no catalog query and no planning per call. The same rows in the same order,
  so the same result bit for bit (tested over 305 intervals against the general path, and after new samples and
  enabled summaries). Release image, 128,000-sample intervals, alternating rounds on a loaded development machine:
  server time 113 µs against 302 µs in 0.3.9-alpha.1; end to end p50 0.41 ms against 0.62 ms (a `SELECT 1` round
  trip was 0.28 ms). Other requests take the general path as before.

## 0.3.9-alpha.1

SQL version 0.3.7, with an update script from 0.3.6. Python SDK unchanged (0.1.0a2). The chunk format is unchanged;
existing collections keep their layout.

- **Extensions on demand (#315):** pg_morlet can be loaded from a directory outside the server's installation, such
  as an image volume, on PostgreSQL 18 and later: `extension_control_path` names its control and SQL files and
  `dynamic_library_path` its library. The control file's `module_pathname` is now `pg_morlet` instead of
  `$libdir/pg_morlet`, so the C functions find the library through `dynamic_library_path` (default `$libdir`:
  ordinary installations are unchanged). The update from 0.3.6 redefines the existing C functions with the new path
  (`CREATE OR REPLACE`, same OIDs; no data or table changes). Tested in CI on PostgreSQL 18 and 19
  (`tests/on_demand.sh`): the server's own copy is moved aside, and `CREATE EXTENSION`, an append, a read and
  interval statistics work from the separate directory.
- **Extension-only image (#315):** each release publishes `ghcr.io/merkhet-io/pg_morlet:<version>-pg18` (amd64,
  arm64): pg_morlet's control, SQL and library files and nothing else, under `/share/extension` and `/lib`, with build
  provenance. Mount it as an image volume (or copy its files) and set the two paths above. The release workflow
  builds it from the Debian package's build stage and trials it mounted into a clean `postgres:18` image
  (`deploy/extension_trial.sh`: install, append, read, statistics, restart) before pushing. PostgreSQL 19 follows
  19.0.

## 0.3.8-alpha.1

SQL version 0.3.6, with an update script from 0.3.5. Python SDK 0.1.0a2. The chunk format is unchanged; existing
collections keep their layout (the update pins their bulk columns to pglz, catalog only).

- **Ingest hold and the steward (#287):** `tools/steward` keeps an edge database healthy without a DBA.
  - It runs the rebuildable upkeep (envelopes, summaries, roll-ups, context values, verify, analyze) in one budgeted
    loop, gated by load and the disk.
  - It records every action and shows one plain status.
  - At the disk reserve it sets `morlet_ingest_hold`: appends that would store new samples then fail with SQLSTATE
    53100 and the reason, before PostgreSQL itself runs out of disk. It releases the hold when space is free again.
  - Its role cannot remove stored samples.
  - Changes to stored samples and extension updates are plans: proposed by the steward or a person, approved by
    another person with `morlet_approver`, and applied by a person in one transaction. Rules: no self-approval, the
    payload tied to the approved hash, 24-hour expiry, applied once; enforced in SQL.
- **Synchronous channel groups (#292):** an acquisition sampled at the same instants (one DAQ, one rate) can be
  declared synchronous (`morlet_enable_sync`, `morlet_declare_sync`). Its members are then:
  - appended together in one transaction (`morlet_append_acquisition_raw`);
  - read by sample index, failing closed (`morlet_read_sync_raw`);
  - summarised exactly across channels (`morlet_acquisition_cross_stats`: mean(a·b), such as real power, bitwise the
    same for any chunking).

  Single-member appends, partial memory moves and new channels are refused, and `morlet_verify` reports misaligned
  groups. See [docs/context-workflow.md](docs/context-workflow.md#synchronous-channel-groups-sql-036-292).
- **Exact search is 10x faster on small machines:** prepared query matrices (exact scoring and screening) are
  used only when they fit a quarter of the CPU's last-level cache; otherwise windows are scored directly, with
  bitwise the same distances.
  - On a Raspberry Pi 3B+, an N1 query (1,341 windows of 16,384 samples) drops from 15.1 s to 1.5 s.
  - Desktops are unchanged.
  - Override with `MORLET_SCORE_CACHE_BYTES`.
  - See [evaluation/edge_latency](evaluation/edge_latency/RESULTS.md).
- **Commit notifications (#205):** `morlet_enable_notifications(collection, channel, detail)` sends one
  `pg_notify` per committed transaction that stored new chunks, with the stored sample ranges per recording
  (payload version 1). Rolled-back transactions, savepoints and identical replays send nothing.
  - `detail => false` sends counts only; row security requires it.
  - Python SDK: `Client.enable_notifications`, `Client.notifications`. The SDK now needs psycopg 3.2.
  - Tested with a real listener session (`tests/notifications.sh`).
- **PostgreSQL 19 (#196, #280):** pg_morlet builds and passes its full test suite on PostgreSQL 19 (release
  candidate 19rc1; CI with and without pgvector 0.8.7), with pgrx 0.19.3 and Rust 1.99.0 (from 0.16.1 and 1.91.1).
  - PostgreSQL 19 defaults to lz4 TOAST compression. Every column holding samples, or values derived from them, now
    names pglz, and the update pins the columns of existing collections. `morlet_pin_toast_compression(collection)`
    does the same for one collection (catalog only).
  - On the B3 set, PostgreSQL 19 stores exactly the bytes PostgreSQL 17 does
    ([evaluation/toast_compression](evaluation/toast_compression/RESULTS.md)). Unpinned, lz4 would change encoded
    chunks by 0.016% and legacy float8[] chunks by −19%.
  - Release images and Debian packages for 19 follow 19.0.
- **History counts independent observations (#224):** `morlet_compare_to_history`, `morlet_compare_summary`,
  `morlet_history_neighbors`, `morlet_level_track` and the pooled spreads take history only from segments built with
  the query segment's segmentation spec (keys, occurrence keys, `min_samples`, `trim_samples`), and never from a
  segment that overlaps the query segment's own samples. Before, building one interval's segments with several
  settings made the interval count as its own history, so a comparison could report `status = ok` without any
  independent observation. History built with other settings now gives `insufficient_history` until it is rebuilt
  with the query's settings.
- **Newest data (#206):** `morlet_latest(collection, n, metadata_filter, max_recordings)` returns every matching
  recording's last `n` samples (1..32,768) with their statistics, or with `n = 0` the statistics of its newest
  stored chunk, and the end time, at a fixed number of index lookups per recording (0.4–1.6 ms per recording on
  a laptop, the same for 10 and 10,000 chunks). Unreadable newest samples (compacted, or a gap) are reported in
  `note` without failing the call. MCP tool `latest` and SDK method `Client.latest`.
- **Not found versus not searched (#215):** `morlet_coverage(collection, recording_ids, window_size)` splits
  every recording into ranges that are searchable, not indexed, out of search by a memory level, represented,
  summarized, gone or missing. The MCP server adds a `scope` to every search result (recordings and windows
  searched, the periods not searched and why, event-library entries in range), `coverage` reports the same per
  group, and the server instructions tell agents to state the scope with every negative result.
- **Search refuses over-budget queries in seconds (#279):** screened exact search counts the eligible windows,
  refuses above `max_candidates` and only then scores the kept windows, and the screen stays linear when many
  windows tie (constant windows all have distance 1). On 2 million all-zero windows the refusal took 2 min 48 s
  and now takes 2.7 s; results and latency on E7's development gallery are unchanged.
- **Idle stretches no longer slow exact search (#284):** the screen gives an exactly constant window its known
  distance 1 with no error bound, instead of an infinite bound that sent every such window to exact scoring. On a
  dev gallery where half the windows are idle, the median screened search drops from 253 ms to 65 ms; results
  are bit-identical, and galleries without idle stretches are unchanged. Nearly constant windows keep the
  infinite bound. E7's frozen protocol describes the earlier rule.
- **Exact roll-ups (#219):** `morlet_enable_rollups` and the resumable `morlet_build_rollups` store exact merges of
  chunk summaries in blocks of 2^20, 2^25 and 2^30 samples. `morlet_interval_stats` and `morlet_interval_overview`
  take the coarsest roll-ups that fit each part of the interval (and each bucket), then finer ones and chunks at
  the edges, with bitwise the same results as from the chunks alone. On a year of one 64 kHz channel (61.6M chunks; dev machine, load about 3.5) year statistics take 17 ms instead of 173 s, 365 daily buckets 137 ms instead of 170 s, one day 9 ms instead of 0.4 s, all bit for bit equal; building the roll-ups took 11 minutes. Roll-ups survive memory levels
  2 and 3, go with the samples forgotten at level 4, follow row security, and are skipped for a reader who may not
  read them.
- **Interval statistics merge exactly (#219):** each chunk's part is still summed with compensation, but the parts
  are now merged in exact arithmetic and rounded once (`morlet_core::exactstats`), so results no longer depend on
  how an interval is split or in which order pieces are merged. Mean and RMS over more than one chunk can differ
  from 0.3.5 in the last bits; the mean of a single chunk is unchanged. Stored chunk summaries stay valid.
- **Tiny signals (#228):** normalization, distances, RMS and envelopes keep their shape for amplitudes down to
  1e-300; ordinary inputs give bit-identical results.

## 0.3.7-alpha.1

SQL version 0.3.5, with an update script from 0.3.4.

- **Integrity scrub (#193):** `morlet_verify(collection, after_recording, max_recordings)` re-reads every chunk of a
  batch of recordings and reports, per recording, every problem it finds without changing data: a chunk that does
  not decode (structure, CRC-32C) to its `sample_count`, a missing or wrong chunk summary, gaps or overlaps between
  chunks, and chunks that do not end at the checkpoint. Helper `morlet_check_chunk`. Command-line wrapper
  `tools/verify/morlet_verify.py` (batches in read-only transactions, optional pause, exit status 1 on problems).
  Operations docs explain how it complements PostgreSQL's data checksums.
- **Episodic memory, phase 1 (#221, [design](docs/memory-design.md)):** `morlet_enable_memory` adds episodes, runs, a
  ledger and kept summaries to a collection; `morlet_add_episodes` registers sample intervals with context,
  importance and an exemption flag; `morlet_set_level` moves episodes down the compaction ladder (1 not searchable,
  2 represented by another episode, 3 summarized, 4 gone) in one transaction, with a dry run, removing only rows
  entirely inside the episode that no overlapping episode at a lower level needs, and writing one ledger row per
  move (what was removed, md5 of the removed chunks). Reads of compacted samples fail with the level and ledger
  entry; interval statistics use kept summaries and stay bitwise exact on chunk boundaries; the envelope builder
  skips episodes taken out of search; `morlet_verify` accepts compacted data. `morlet_memory_status` reports
  episodes per level. Policies that decide the moves come in phase 2.
- **Compressed transfer ([design](docs/compressed-transfer.md)):** `morlet_read_interval_encoded` returns an
  interval's stored chunks unchanged in one frame, under the same visibility, checkpoint and coverage checks as
  `morlet_read_interval_raw`, without decoding them (helper `morlet_frame_chunks`); chunks of a format version the
  client does not decode are sent as samples instead. New crate `crates/morlet-ffi`: the chunk decoder behind a C
  interface. The Python SDK uses it through `ctypes` for reads of at least 32,768 samples, verifies every chunk's
  checksum, and falls back to raw reads without the library or on older servers (`MORLETDB_TRANSFER`).
- **SDK wheels:** releases attach Python SDK wheels with the native decoder for Linux x86-64 and arm64 and macOS
  arm64, each installed and tested from the installed package before release, and a pure wheel for other platforms
  (`sdk/python/build_wheel.py`, workflow `sdk-wheels.yml`, also run on SDK and decoder pull requests).
- **Chunk summaries by default:** `morlet_create_stream_collection` creates the chunk table with its `summary`
  column, so every new collection stores chunk summaries and interval statistics read them instead of decoding
  (about 2% of ingestion speed and 1% of storage). Existing collections are unchanged;
  `morlet_enable_chunk_summaries` still adds them.
- **Long reads decode on worker threads:** interval reads of at least 8 chunks (`morlet_read_interval`,
  `morlet_read_interval_raw`) decode their chunks on up to `morlet.decode_threads` threads (1..64, default up to 4;
  1 = the backend's own thread). Results are identical. Development set: 128,000-sample reads 41% faster inside
  the server, 15% from the client ([reads_r2](evaluation/reads_r2/ATTRIBUTION.md)).

## 0.3.6-alpha.1

SQL version 0.3.4, with an update script from 0.3.3 (`ALTER EXTENSION pg_morlet UPDATE`; data and policies are not
modified). Fixes from the 2026-11-04 review:

- **Search budget on the probe route (#226).** `morlet_search_similar` now passes `max_candidates` to probe search
  and rejects values below 1. When probe search falls back to exact search for a small gallery, more eligible
  windows than `max_candidates` is an error, as on the exact path; on the approximate route, more candidates
  (probes × `per_probe`) than `max_candidates` is an error. `morlet_search_envelope_probes` gains a trailing
  `max_candidates` argument (default 1,000,000).
- **Concurrent identical acquisitions (#227).** `morlet_create_acquisition` and `morlet_add_acquisition_channel`
  serialize per acquisition (and per recording) with transaction-scoped advisory locks: a concurrent identical
  call returns false instead of failing with a unique violation; conflicting attributes and a role already
  taken are still refused, with a message. Row-security behaviour is unchanged.
- **Concurrent envelope builders (#225).** `morlet_build_envelopes` serializes per recording and window size, so
  two builders with different strides cannot both commit a mixed grid; an identical concurrent build resumes
  after the other's windows.
- Regression test `tests/sql034_fixes.sh` (two sessions; run by `ci_local.sh` with pgvector).

Faster single-connection ingestion (I1, #233):
- **`morlet_append_chunks_raw(collection, recording_id, start_sample, samples bytea, chunk_size)`** appends a
  run of consecutive chunks (raw little-endian float64, up to 262,144 samples) in one call; the server cuts it
  into chunks of `chunk_size`. It stores exactly what one `morlet_append_chunk_raw` call per chunk stores
  (chunks, summaries, segments, checkpoint), with the same privileges, row security and errors; retries and
  overlaps go through the per-chunk path. Helper `morlet_chunk_batch` does the per-chunk work in one call.
- **Encoding on worker threads:** `morlet_chunk_batch` encodes a batch's chunks on up to `morlet.encode_threads`
  threads (1..64, default up to 4; 1 = the backend's own thread). Output and errors do not depend on the setting.
- **Verified appends:** with `morlet.verify_appends` on (the default), each chunk of a batch is decoded again on
  the encoding threads and compared bit for bit with its input samples, so every chunk stored through
  `morlet_append_chunks_raw` is proven lossless; off relies on the codec's tests. The chunk tables' CHECK
  constraint no longer decodes chunks the append path has just encoded itself (it still decodes every other insert
  or update in full). Development set: 4–5% faster than before with verification, 6–7% without.
- **Importer:** 256 chunks per transaction by default (was 16); `--rpc-chunks` defaults to automatic (batched
  raw appends when the server has them, otherwise one chunk per call); `import_files(..., conn=...)` reuses a
  caller-owned connection; reports add `commit_wait_s`, `raw_batch` and the resolved `rpc_chunks`.

## 0.3.5-alpha.1

The same SQL version 0.3.3 and extension code as 0.3.4-alpha.1; no `ALTER EXTENSION` update is needed.

Packages for existing servers:
- Debian packages `postgresql-17-pg-morlet` and `postgresql-18-pg-morlet` for amd64 and arm64, built against
  the PostgreSQL project's packages (apt.postgresql.org) on Debian bookworm. Before release, each one is
  installed with apt into a clean official `postgres` image and runs the quickstart, a restart and the
  quickstart again. Attached with `SHA256SUMS` and a build provenance attestation per package
  (`gh attestation verify <file>.deb --owner merkhet-io`). Tested on Debian bookworm images only.
- `compose.release.yaml` takes the data directory from `MORLET_DATA_PATH` (postgres 18 images keep data under
  `/var/lib/postgresql`); the default is unchanged.

Documentation:
- Installation starts with the prebuilt release image; the docs state that it does not include pgvector.
- X2: MorletDB on a Raspberry Pi 3B+ (all nine runs pass; 78k samples/s with search features, 258k without;
  search results identical to the desktop); report 0.17.

## 0.3.4-alpha.1

SQL version 0.3.3, with an update script from 0.3.2 (`ALTER EXTENSION pg_morlet UPDATE`; the chained updates
from earlier releases are tested). Includes a security fix for collections that use
`morlet_enable_row_security` (GHSA-pg6f-hcvw-vw34): update if you use row-level security with acquisitions.
The first release with an SPDX SBOM per image architecture and build provenance attestations.

Security: acquisitions under row-level security (SQL 0.3.3):
- With `morlet_enable_row_security`, a role that could add acquisition channels could attach a recording it
  sees to an acquisition it does not see, by naming the acquisition's ID, and then read that acquisition's
  metadata (GHSA-pg6f-hcvw-vw34; affects SQL 0.3.1 and 0.3.2, releases 0.3.1-alpha.1 to 0.3.3-alpha.1). The
  foreign key was the only check. Now a channel row can be inserted or moved only into an acquisition the
  caller can see, in `morlet_add_acquisition_channel` and in the channel table's policy (direct `INSERT` and
  `UPDATE`). An acquisition is visible through a visible channel, and to the transaction that created it until
  its first channel is added: under row security, add the first channel in the creating transaction.
  `ALTER EXTENSION pg_morlet UPDATE` re-applies the policies to collections that use row security.
  Regression test: `tests/acquisition_rls.sh` (two tenants, function and direct writes, separate transactions).

Refusing oversized requests earlier (#160; results within budget unchanged):
- `morlet_compare_summary` checked `max_candidates` after flattening the whole history into one array; it now
  counts at most `max_candidates + 1` segments first. `morlet_compare_to_history`, `morlet_history_neighbors`,
  `morlet_value_spreads` and `morlet_level_track` stop counting at the budget too.
- Screened exact search: a scan that has seen more than `max_candidates` windows stops screening and only
  counts (the `morlet_envelope_screen` aggregate takes the budget). The error still states the exact number of
  eligible windows. The budget remains a candidate limit, not a time or memory limit.

MCP distance guidance (#157):
- The MCP server no longer tells agents that distances below 0.3 are strong and above 0.6 weak, which was not
  evaluated across signal types. It explains what the distance is (1 - envelope correlation: envelope shape,
  not level, frequency content or sample identity; not a probability) and to rank and inspect hits instead.
- `search_similar` adds a `query_note` when the query interval is constant (distance 1 to everything).
- docs/mcp.md: "Reading distances"; core test `distance_semantics_for_agents` (constant, scaled, other
  carrier, other modulation).

Context writes (SQL 0.3.3):
- Concurrent context writes are serialized per recording and per batch ID (transaction advisory locks,
  `morlet_lock_context`; no extra privileges). Two transactions could both commit overlapping intervals of one
  key, and an identical batch retried concurrently was stored twice; now the second waits, then sees the first
  (overlap error, or 0 for an identical retry). `morlet_build_context_segments` takes the same recording lock.
  Use READ COMMITTED for concurrent context writers (#149).
- Context added or revised after segments were built marks the segments it can change as stale
  (`morlet_invalidate_context_segments`: the spec uses the key, and the untrimmed piece overlaps the interval).
  A part annotated after the build left the segment fresh with an empty occurrence; the next build now replaces
  it, and its values are deleted with it (#150).
- Regression tests: `tests/context_concurrency.sh` (two sessions; run by `ci_local.sh` with pgvector) and
  `late_context_invalidates_the_segments_it_changes`.

Fixes from the 0.3.3 review (SQL 0.3.3):
- Replays compare bits: `morlet_append_chunk` (and `morlet_append_chunk_raw`) acknowledged a replay whose
  samples differed only in the sign of a zero, because array equality treats -0 and +0 as equal. It now
  compares the float64 bytes and raises `conflicting replay at chunk offset`. Stored samples were never
  changed (#152).
- `morlet_value_spreads` returned the 1% floor where no context qualified, because `greatest()` ignores NULL;
  the spread now stays NULL there, so comparisons report `no_pooled_spread` and the calibrated score leaves
  the value out instead of dividing by the floor (#154).
- `morlet_build_envelopes` with a stride other than the one the recording's windows were built with returned 0
  ("complete") without building the requested grid, or mixed two grids. It is now an error naming the stride
  in use (#153).
- Screened exact search raised "invalid query envelope, max_lag or candidate pool for screening" for queries
  too large to prepare (window 16384 at lag fraction 0.5; 32768 from 0.1). Those queries now score every
  eligible window directly, with the same results; `morlet_envelope_screen_supported` reports which path a
  query takes (#151).
- Python SDK: `read()` chooses raw float64 reads per collection, so collections that kept float8[] chunks after
  an extension upgrade are read with `morlet_read_interval` instead of failing (#155).

Search time filters and evidence (SQL 0.3.3):
- `morlet_search_similar`, `morlet_search_envelope_interval` and `morlet_search_envelope_probes` take
  `time_from`, `time_to` (windows whose span lies in the range) and `before_only` (windows that end before the
  query interval starts: "has this happened before?"); `morlet_search_envelopes` takes the time range. They
  use recording start times from the metadata (`start_ns`, else `start`, `starttime`, `start_time`;
  `morlet_recording_start_ns`) and leave out recordings without one. Exact search joins per-recording
  sample bounds, so the screened parallel scan is kept; probe search applies them inside the index scan,
  so it still returns full results.
- `morlet_search_similar_evidence(...)`: the same matches with their evidence inline: UTC start and end,
  count, min, max, mean and RMS of the matched interval, and an overview in equal parts.
- Python SDK: `search(..., time_from=, time_to=, before_only=, evidence=)` with `Match.evidence`. MCP:
  `search_similar` and `search_from_time` take `before_only` (and time ranges) and return each hit's rms,
  min, max and an 8-part sketch; the server reads `start_ns` as the SDK writes it.

Faster search features at ingest (features unchanged, bit for bit; extractor versions unchanged):
- `morlet-energy-v1` and `morlet-energy-lowrate-v1` build their twelve wavelet kernels once per sample rate
  instead of once per window, and compute eight coefficients side by side, each accumulated in the same
  order as before (a unit test compares every feature's bits with the previous code).

Per-chunk summaries (SQL 0.3.3, opt-in; chunks unchanged):
- `morlet_enable_chunk_summaries(collection)` adds a `summary` column to the chunk table (no table
  rewrite): count, min, max and compensated sums of each chunk in 66 bytes (`morlet_core::intervalstats`).
  Appends then store each chunk's summary; `morlet_build_chunk_summaries(collection, recording, max_chunks)`
  covers chunks stored before. Summaries follow the chunk table's privileges and row-level security.
- `morlet_interval_stats` decodes only the chunks cut by the interval edges when summaries are enabled, and
  then accepts intervals of any length (16,777,216 samples otherwise). Results are bitwise the same with and
  without summaries: every chunk's part is accumulated on its own and merged in order.
- `morlet_interval_overview(collection, recording, start, end, buckets)`: count, min, max, mean and RMS in up
  to `buckets` consecutive parts of an interval, for example a waveform overview of an hour of data
  (evaluation S1: bitwise identical results on 3,000 comparisons; statistics of 60 s at 64 kHz in 1.7
  instead of 100 ms at p95, one hour of 64 kHz data in 36 ms; ingest 4.5% slower, chunk table 1.3% larger).
- Python SDK: `create_collection` enables chunk summaries on SQL 0.3.3 servers; new `Client.overview()`.

Screened exact envelope search (SQL 0.3.3; results unchanged, bit for bit):
- `morlet_search_envelopes`, `morlet_search_envelope_interval` and the exact path of
  `morlet_search_similar` bound every eligible window's distance with a float32 screen and a rigorous error
  bound (`morlet_core::envelope_screen`), run as a parallel aggregate (`morlet_envelope_screen`) over the
  envelope table, and score exactly only the windows that could be among the nearest. The eligibility count
  for `max_candidates` shares the scan. `SET morlet.exact_screen = off` restores the previous path
  (evaluation E7: identical lists on 100/100 queries at 0.23, 0.50 and 1.03 M windows; p95
  3.2–3.7× faster than scoring every window, e.g. 138 vs 516 ms at 0.23 M windows with eight workers).

Automatic calibration-grid detection (chunks remain readable by every 0.2+ server; format unchanged):
- The encoder detects a value grid in floats sent without a declared `sample_quantum` (calibrated ADC
  counts, fixed decimals) and codes them as integers with last-place corrections, bitwise exact. On B1's six
  inputs with quantum 1 it matches the declared-quantum size (4.1–7.8× smaller than before on float inputs)
  and encodes them faster; integer inputs are unchanged (evaluation G1).

SQL 0.3.3 (update script from 0.3.2; existing functions unchanged):
- `morlet_append_chunk_raw(collection, recording, start, bytes)` appends samples given as little-endian
  float64 bytes; it calls `morlet_append_chunk`, so checks, gaps and retry semantics are the same.
- `morlet_read_interval_raw(collection, recording, start, end)` returns the samples as little-endian float64
  bytes (up to 16,777,216 per call), with the same visibility, coverage and errors as `morlet_read_interval`.
- `morlet_read_acquisition_raw(collection, acquisition, t_start_ns, t_end_ns)` returns the rows of
  `morlet_read_acquisition` with each channel's samples as little-endian float64 bytes, read in one statement
  (up to 16,777,216 samples per channel).
- `morlet_interval_stats(collection, recording, start, end)` returns count, min, max, mean and RMS computed
  while decoding, in one pass (`morlet_core::intervalstats`: exact min and max, compensated sums, RMS scaled
  against overflow, NaN propagates).

Faster ingestion and decoding (chunks unchanged, byte for byte; SQL signatures unchanged):
- The importer core sends its statements in psycopg pipeline mode (errors surface at the next commit, which
  covers the same chunks): one connection went from 2.4 to 5.8 M samples/s on the B3 development set.
- pg_morlet's append path reads `float8[]` arguments without copying them, and float8[] results
  (`morlet_decode_interval`, `morlet_decode_chunk`, `morlet_float8_from_le_bytes`) are built in one call
  instead of element by element.
- Raw codec: Rice codes read from one 64-bit window, prediction in a second pass with the order fixed, a
  slicing-by-8 CRC-32C, and per-order residual loops in the encoder (decoder checked against the previous one
  on valid, corrupted, truncated and random streams). Real vibration chunks: decode 19.8 -> 10.4 ns/sample,
  encode 72 -> 54 ns/sample.

Faster raw codec (chunks unchanged, byte for byte):
- Word-based bit reader for decoding (tested against the bit-by-bit reader); encoder search with bottom-up
  partition costs and an early-stopping Rice parameter search (tested to write identical bytes):
  154 -> 61 ns per sample to encode a 4,096-sample grid chunk on the development machine.

Faster Python client path:
- The importer core (`import_files`, used by `morlet_import.py` and the collectors) sends numpy chunks in
  PostgreSQL's binary `float8[]` format (`tools/ingest/pg_numpy.py`) instead of formatting every sample in
  Python, and as raw float64 bytes on SQL 0.3.3 servers. On the B3 development set, one connection went from
  0.51 to 2.42 M samples/s.

Industrial collection:
- `examples/collectors/opcua`: a reference collector and a local test server with a documented information
  model. A waveform delivered in numbered blocks is appended at exact sample offsets (resume after restarts and
  reconnects, identical duplicates accepted, altered duplicates refused, gaps reported with a new recording);
  scalar tags become context events with value, status code and source time. `scenarios.sh` reruns the checks.

MQTT collection:
- `examples/collectors/mqtt`: a reference collector and test publisher for the versioned `morlet-mqtt/1` JSON
  contract (sample batches and context). Messages are acknowledged after their database commit on a persistent
  session; duplicates are idempotent, altered duplicates refused, reordered batches wait, missing batches are
  reported as gaps with a new recording, and context is placed in the recording covering its time. Plain MQTT,
  not Sparkplug. `scenarios.sh` reruns the checks.

Object storage:
- `tools/ingest/morlet_s3.py` imports supported recording files from an S3-compatible bucket prefix (each
  recording records the object's bucket, key, ETag, version and SHA-256; reruns skip imported objects and a
  changed object is refused) and exports exchange files to a bucket with file and content checksums in the
  object metadata (identical exports are skipped; uploads are read back and compared). Optional dependency:
  `tools/ingest/requirements-s3.txt` (boto3). Tested against a local SeaweedFS S3 server; `docs/object-storage.md`.

Works with:
- `docs/integrations.md` lists every documented integration with how to run it, its scope and how it was
  verified (CI, release trial or manual run), plus logo and trademark notes; the homepage shows it as a plain
  text "Works with" section grouped by role.
- **Grafana:** `examples/grafana` provisions Grafana's PostgreSQL data source (read-only role) and one
  dashboard: recordings, samples, search readiness, samples over time and a bounded recording list.
- **Viewer deep links:** the viewer opens at `?collection=…&recording=…&start=…&end=…`, which the Grafana
  recording list uses.

Data exchange and TDMS:
- **Exchange format:** `tools/ingest/morlet_export.py` writes recordings to a versioned Parquet format
  (morlet-exchange 1: the importer's chunk layout plus per-recording quantum and representation, and a
  per-recording SHA-256 in the file metadata); `--verify` checks a collection against a file.
  `morlet_import.py` reads exchange files (checksums first), and `parquet_import.py` accepts optional
  per-recording `sample_quantum` and `extractor` columns. `docs/exchange-format.md` has the schema, the
  guarantees and a DuckDB recipe.
- **TDMS import:** `morlet_import.py` reads TDMS files through npTDMS, one recording per waveform channel,
  scaled values by default (`--tdms-values raw` for stored values), refusing untimed, non-numeric and empty
  channels with the reason.

## 0.3.3-alpha.1

The extension is unchanged from 0.3.2-alpha.1 (SQL version 0.3.2; no update script is needed). This release
adds a linux/arm64 image and the tools and demos for AI agents below.

Release images for arm64:
- The release workflow builds the image natively on Linux amd64 and arm64 runners, trials each from a clean
  checkout, and publishes one multi-architecture tag (plus `<version>-amd64` and `<version>-arm64`); the
  GitHub prerelease is created only after both architectures pass a trial of the registry digest.
- `compose.release.yaml` takes `MORLET_PLATFORM` (default `linux/amd64`, `linux/arm64` on ARM machines such
  as Apple Silicon). The demos use this release without a fixed platform, so Docker picks the native image.

MCP server:
- `tools/mcp/morlet_mcp.py` is a read-only MCP server for AI agents. Its tools are
  `list_collections`, `list_recordings`, `locate_time`, `describe_interval`, `search_similar` and
  `read_interval`.
  - **Safety:** it runs in read-only transactions with statement timeouts, as the connecting role,
    so row-level security applies.
  - **Errors:** they reach the agent as tool errors with the database's message.
  - **Guide:** `docs/mcp.md`, with Claude Code and Claude Desktop set-up and a worked investigation.
- **Analysis tools:** `compare_intervals` (an interval against the background around it, a median over the
  surrounding minutes, or an explicit reference, with a warning if that reference holds an onset: power ratio
  per band in dB and how the energy above the reference splits across bands) and `find_onsets` (candidate
  onsets by STA/LTA with an optional band-pass). `describe_interval` takes your own bands and a minimum
  frequency, and reports power per band. `search_similar` can also search with the window moved a little
  (`shifts`) and merge the results, and gives metadata once per recording instead of per hit. `search_from_time` finds
  the onset near a UTC time, frames the window (2 s before the onset, `shifts=2`, chosen on the demo's
  development data) and searches.
- **Overview and trend tools:** `coverage` summarises recordings per station, sensor or asset, with the
  schedule (continuous or snapshots) and the largest gaps; `trend` follows level, impulsiveness and band
  power over time and flags the first sustained departure from an early baseline as a candidate change;
  `list_recordings` is compact by default (shared fields once, metadata on request).
- **Envelope spectrum:** `envelope_spectrum` band-passes an interval around a resonance, takes the amplitude
  envelope and reports its spectrum: the strongest lines, a noise-peak level, and the level at named
  frequencies (for example bearing defect frequencies, within a tolerance) and their harmonics.
- **Machine demo, test 3:** the demo also loads IMS test 3 (every sixth snapshot, one an hour), so a fault
  signature can be searched across tests; `search_from_time` returns one hit per snapshot for snapshot data.
- **Machine demo:** `examples/machine-demo` loads NASA/IMS bearing test 2 (984 snapshots of four bearings
  until bearing 1 failed) into the release image and runs the MCP server in Docker; three recorded Claude
  sessions, and a second tab in the homepage replay.
- **Agent demo:** `examples/agent-demo` loads four days of public seismic data (CX, GEOFON) into the release
  image and runs the MCP server in Docker for Claude Code or Claude Desktop, with a scripted replay
  (`replay.py`) that needs no language model. A second, offline MCP server (`seismo_mcp.py`) gives station
  coordinates, an EMSC catalogue snapshot and predicted P and S arrivals.

## 0.3.2-alpha.1

The image contains PostgreSQL 17 and pg_morlet only, as in 0.3.1-alpha.1; probe search needs
pgvector 0.8 or later installed separately.

Search usability (SQL version 0.3.2, with an update script from 0.3.1 as released in 0.3.1-alpha.1):
- **`morlet_search_similar(collection, recording, start, end, ...)`**, one entry point for interval
  search.
  - **Routing:** it uses probe search when probe search is enabled for the window size; probe search
    itself sends small or selective galleries to exact search. Otherwise it uses exact search.
  - **Contract:** results are unchanged; the existing functions remain for choosing a path
    explicitly.
- **Exact envelope search accepts up to 1,000,000 eligible windows by default** (was 4,096) in
  `morlet_search_envelope_interval` and `morlet_search_envelopes`. One day of 100 Hz data from one
  station already has more than 4,096 windows, so a first exact query failed. With the faster scorer
  (E6), a million windows take about 1.5 s on the development machine.
- **The error states what to do:** "N windows are eligible, more than max_candidates (M)", with a hint
  to pass `max_candidates => N`, narrow the filter, or enable probe search.
- **Upgrade test:** CI now also upgrades populated databases from v0.3.1-alpha.1.

Importer:
- `tools/ingest/morlet_import.py` imports WAV, EDF/EDF+, miniSEED or CSV files, builds search
  envelopes (and, with `--probes`, enables probe search) and prints a first query.
  - **Recordings:** one per channel, per EDF signal or per contiguous miniSEED segment.
  - **Quantum from the file:** counts for WAV and miniSEED, the calibration step for EDF, the
    decimal places for CSV. Every sample reads back bit for bit.
  - **Guide:** `docs/import.md`.
  - **Measured:** a day of seismic data (8.6 M samples) took 38 s, and a Sleep-EDF night
    (24.2 M samples) 75 s.
  - `parquet_import.import_files` accepts a reader and per-recording quantum and extractor; existing
    callers are unchanged.

Performance:
- Exact envelope search scores rows about 2.3× faster, with **bitwise identical distances** and
  results (E6). Only the library changes; SQL objects are unchanged.
  - **What changed:** `morlet_envelope_distance` builds the query's shifted copies once per query
    and backend and scores each stored envelope in one pass across lags. Each lag's products are
    still added in ascending order from the same neutral element. float16 values are widened by
    bit manipulation (identical for all 65,536 codes), and the query array is read without
    copying.
  - **Measured on 234,762 development windows:** scoring all rows took 692 → 298 ms with the
    planner's three workers.
  - **More workers:** the envelope table's `parallel_workers` storage parameter lets PostgreSQL use
    more workers on larger galleries (see `evaluation/fast_exact/RESULTS.md`).

Fixes:
- Chunk encoding with a subnormal `sample_quantum` (for example 5e-324) no longer panics with
  an integer overflow in builds with overflow checks (debug builds and `cargo pgrx test`).
  - **Cause:** the encoder tries steps within two units in the last place of a fitted step and
    computed the lower ones by unsigned subtraction, which underflowed when the fitted step
    was the smallest subnormal.
  - **Release builds:** they wrapped to a step that was never chosen. An exhaustive check of
    158,976 three-sample chunks of tiny subnormals with 23 subnormal quanta found every round
    trip bit-exact before and after the fix.
  - **Encoded bytes:** identical whenever the fitted step is at least three units in the last
    place above zero. Below that, only an unusable zero or wrapped step is no longer offered.

## 0.3.1-alpha.1

The image contains PostgreSQL 17 and pg_morlet only. Probe search needs pgvector 0.8 or later,
installed separately; exact search and everything else work without it.

Extension (SQL version 0.3.1, with an update script from 0.3.0 as released in
0.3.0-alpha.1):
- `morlet_collection_status(collection)`: operational status per envelope window size.
  - Recordings and raw samples.
  - Stored envelopes, recordings without envelopes, and raw samples not yet covered by an
    envelope window.
  - Probe rows and probe backlog.
  - Whether row security is applied.
  - Bytes per structure: recordings, chunks, segments, envelopes, probe table, probe index.
- `morlet_enable_row_security(collection)` (opt-in) closes a data leak in multi-tenant setups.
  - **The leak:** with RLS only on the recordings table, a restricted role that had the
    `SELECT` grants search needs could read other tenants' raw chunks, envelopes and probe
    vectors directly.
  - **The fix:** every companion table gets a policy following its recording's visibility.
    Writes for hidden recordings are rejected, and tables enabled later are covered
    automatically.
  - **Cost** on 234,622 windows: exact unfiltered search 946 → 995 ms; probe search +6 ms at
    p95.
  - See `docs/access-control.md` for roles, grants, the external-worker trust boundary and
    limits.
- `morlet_search_envelope_probes` routes and filters (evaluation SS3).
  - When at most `exact_threshold` windows are eligible (new argument, default 5000), it runs
    the exact search.
  - Otherwise each probe scans only the eligible recordings, using pgvector's iterative scan.
  - Before, eligibility was applied after probing, and recall fell to 0.52 under a filter
    leaving 1.8% of windows.
  - On held-out CX data at five filter levels it now reaches recall 0.977–1.0, with no
    results outside the filter.
- `morlet_build_envelopes` builds encoded collections in batches of up to 256 windows. It
  decodes each raw chunk once (`morlet_envelopes_from_chunks`) instead of reading every window
  through its own SQL statement, with byte-identical envelopes. On 33,736 windows of CX seismic
  data (4096 / 2048):
  - one session: 740 → 3,084 windows/s;
  - database CPU per window: 1.31 → 0.31 ms;
  - four sessions: 2,660 → 12,034 windows/s.
  Legacy `float8[]` collections keep the per-window path.
- Exact envelope search runs with parallel workers, with identical results.
  `morlet_envelope_ranked` (behind `morlet_search_envelopes` and
  `morlet_search_envelope_interval`) used to walk a cursor over every scored
  candidate, and PostgreSQL never parallelises a cursor. It now fetches the best rows
  in one statement, which PostgreSQL can parallelise. Overlap suppression then walks
  those rows, and the statement is repeated with a larger limit if suppression uses
  them up before `top_k` survive.
  - Checked on R2's CX 2025 gallery (234,762 windows, 100 queries) with four
    settings: unfiltered; one station; one station with top 100; one station without
    suppression. All 400 result lists were identical and distances bitwise equal.
  - Median / p95 latency, warm, one client, 2 workers launched, machine load
    average 6–7 during both measurements:

  | Gallery | Before | After |
  |---|---|---|
  | 234,762 windows, unfiltered | 3,323 / 3,798 ms | 1,255 / 1,341 ms |
  | one station (58,764 windows) | 780 / 896 ms | 306 / 364 ms |
  | one station, top 100 | 785 / 943 ms | 370 / 537 ms |
- Probe search for envelopes (opt-in, needs pgvector; pg_morlet itself does not
  depend on it). `morlet_enable_envelope_probes` keeps a float16 copy of one window
  size's envelopes with an inner-product HNSW index. `morlet_search_envelope_probes`
  retrieves candidates with zero-padded shifted query probes (`morlet_envelope_probe`)
  and re-ranks them with the exact scorer. `morlet_build_envelopes` writes the
  vector rows together with the envelopes, in the transaction that calls it.
  - It is approximate. Evaluation BL1 (`evaluation/bounded_lag`) used unfiltered
    galleries of about 235,000 windows: on held-out data, recall@10 0.976 against
    the exact search, at p95 131 ms instead of 2,854 ms.
  - Selective metadata filters lower recall.
- A history median that is rounding residue now counts as zero. This applies to
  values in channel units whose median is at most 1e-9 of the history's median rms.
  Before, a frozen channel's `std` median (about 1e-15) made any real `std` deviate
  by about 1e11. That dominated `morlet_compare_summary`, the calibrated score and
  `morlet_history_neighbors`. Per-value rows report such values as `zero_median`;
  `morlet_simple_value_floors` returns the per-value floors. Comparisons without
  such medians are unchanged.
- `morlet_level_track` (opt-in, read-only): a local-level Kalman filter (`local-level-v1`)
  over one `simple-v1` value per episode, by default ln(std). Episodes are the segment's
  history in its context on the same machine, up to the segment itself. It returns the
  predicted and filtered level, their variances, and innovations per episode. It is
  computed at query time and stores nothing. Process and observation variances are
  explicit arguments with no defaults. Evaluation L1 (synthetic) found it equal to an
  exponential moving average on evenly spaced episodes, with uncertainty and faster
  catch-up after gaps as its additions.
- Faster reads and envelope search, with identical results. On the R1b CX 2022
  windows (1,826 queries), every top 10 is identical in order and bitwise in
  distance. Median latency changed as follows:

  | Operation | Before | After |
  |---|---|---|
  | `morlet_read_interval` of 4096 samples | 2.9 ms | 1.1 ms |
  | Same-station envelope search | 9.4 ms | 6.5 ms |
  | Unfiltered envelope search (1,825 candidates) | 38 ms | 27 ms |

  Three changes produce this:
  - Encoded chunks are decoded and sliced in one Rust call (`morlet_decode_interval`)
    instead of being expanded to one row per sample.
  - `morlet_stream_relations` is PL/pgSQL, so its catalog query plan is cached.
  - Envelope cross-correlation scores 8 lags per pass while keeping each lag's
    summation order.

- `simple-v1` values are finite for tiny amplitudes (#51). Before, a nonconstant
  segment such as [-1e-100, 1e-100] returned kurtosis NaN, because m4 and m2^2
  underflowed to 0. Moments that would underflow are now taken on values divided
  by their largest magnitude. Values are unchanged bit for bit wherever m2^2 and
  peak^2 are normal floats, which covers any real sensor amplitude.
- Offset grids (chunk format version 3). Samples at offset + k·step, as EDF writes
  them when the physical range is not symmetric, are stored as grid indices instead
  of float bits. The 153-night Sleep-EDF example goes from 45.6 to 15.6 bits/sample
  (3.35 GB to 1.15 GB), bitwise identical. Chunks on the plain grid keep their
  version-2 bytes; the P2 benchmark data encodes byte-identically. Version-3 chunks
  are not readable by 0.3.0 and earlier.
- Search-path fixes (#77):
  - `morlet_enable_row_security` treated `_` in a collection name as a wildcard, so
    enabling it on `line_1` also replaced the policy on `line11`'s probe tables. It now
    matches only its own probe tables.
  - The router could raise "exceeds N candidates" when a window was committed between
    its count and the exact search. The exact branch no longer gets a second cap.
  - A build that started before `morlet_enable_envelope_probes` committed wrote
    envelopes without vector rows, leaving a permanent probe backlog. The builder now
    re-checks for the probe table after each insert.

Repository:
- Technical report *MorletDB: Recordings, Not Rows — Lag-Tolerant Waveform Retrieval in
  PostgreSQL*, version 0.11 (`research/paper/`, release `paper-v0.11`).
- Viewer and docs present `morlet_history_neighbors` as similar occurrences to look
  at, not a prediction: evaluation C4 (3W) found their labels name the event worse
  than the machine's last label.

## 0.3.0-alpha.1

Extension (SQL version 0.3.0, with an update script from 0.2.0 as released in
0.2.0-alpha.1; the chained update from 0.1.0 as released in 0.1.0-alpha.3 is also
tested):
- Acquisitions (context model phase 2):
  - `morlet_enable_acquisitions`, `morlet_create_acquisition` and
    `morlet_add_acquisition_channel`, with per-channel `offset_ns`, clock source and
    offset uncertainty;
  - exact time mapping: `morlet_time_to_samples`, `morlet_sample_time_ns`;
  - acquisition-time context (`morlet_add_acquisition_context`);
  - segments trimmed by clock uncertainty (`morlet_build_acquisition_segments`;
    `trim_samples` on `morlet_build_context_segments`);
  - aligned reads (`morlet_read_acquisition`);
  - per-channel comparison (`morlet_compare_acquisition`).
- `before_only` on `morlet_compare_to_history`, `morlet_compare_summary` and
  `morlet_compare_acquisition`: history only from segments that started earlier.
- `score_values` on `morlet_compare_summary` and `morlet_compare_acquisition`. The
  default is unchanged; add `p75` for level signals such as motor current.
- `morlet_history_neighbors`: the nearest other (or, with `before_only`, earlier)
  occurrences of a segment's context. Each comes with its values and labels.
- `morlet_search_interval` on a raw-only recording now says so, and points to
  envelope search or the context comparison, instead of a window-mismatch error.
- `morlet_version()` reports 0.3.0. A test now ties it to the SQL extension's
  default version, so the two cannot drift apart again.

Repository:
- Viewer:
  - sibling channels on the same time axis; per-channel comparison; options for
    "history before this point only" and level;
  - per-value history distributions and the nearest occurrences;
  - opt-in label entry (`--allow-labels`), guarded by a per-run token, origin and
    host checks.
- Demo: two channels per part as acquisitions.
- The 0.1.0 to 0.2.0 update script is frozen as released. The CI upgrade job also
  updates a populated 0.2.0-alpha.1 database.

## 0.2.0-alpha.1

The first release after the evidence-first research round.
- **New:** lossless, checksummed raw storage; raw-only recordings; materialized
  envelopes for search; the context model (context timeline, segments,
  compare-to-history, labels); a local viewer.
- **Evaluations behind these features** (frozen protocols, each run once on held-out
  data; see the README's measured results):
  - **Storage:** 1.7–3.3× smaller than the previous storage.
  - **Envelopes:** same results as decoding raw at about 13% of raw storage
    (R1/R1b).
  - **Context-conditioned comparison:** supported on lab milling wear (C1) and real
    CNC anomalies (C2).
  - **Calibrated score:** rejected (C3).
  - **Wavelets:** wavelet features did not beat simple baselines (H2, timing test,
    W1).
- **Upgrade:** the SQL extension moves to 0.2.0. `ALTER EXTENSION pg_morlet UPDATE`
  from 0.1.0 as released in 0.1.0-alpha.3 is tested in CI; 0.1.0-alpha.1 databases
  need a reinstall.

Extension (in the image; SQL version 0.2.0, with an update script from 0.1.0 as
released in 0.1.0-alpha.3):
- New stream collections store raw chunks losslessly encoded (`sample_count`,
  `encoded bytea`) instead of `float8[]`. Samples on or within 1/1000 step of
  the recording's grid (`sample_quantum`, default 1) use established fixed
  polynomial prediction + Rice coding with last-place corrections; other chunks
  code float64 bit patterns or are stored plain. Every chunk carries a CRC-32C
  checksum that is verified before samples are returned, and decodes bitwise to
  its input. Format: docs/chunk-format.md.
- Measured chunk tables (physical size) are 1.9-3.3x smaller than the previous
  `float8[]` storage at 32768-sample chunks and 1.7-2.9x at 4096, on held-out
  seismic and bearing data. This is relative to previous MorletDB storage, not
  to optimized Parquet.
- New trailing `sample_quantum` argument on `morlet_start_recording` and
  `morlet_ensure_recording`; new `morlet_recording_storage` (per-recording value
  sizes) and `morlet_collection_storage` (physical table sizes) reports;
  `morlet_encode_chunk` / `morlet_decode_chunk` / `morlet_encoded_chunk_kind`.
- `ALTER EXTENSION pg_morlet UPDATE TO '0.2.0'` keeps existing `float8[]`
  collections unchanged and working; re-encoding them is a separate, documented
  data transfer. alpha.1 databases need a reinstall (docs/durable-ingestion.md).
- Importer: `--sample-quantum`.
- `morlet_version()` reports 0.2.0, the crate version, in step with the SQL
  extension version.
- Raw-only recordings: `extractor => 'none'` stores samples without segments
  or features. It accepts any rate up to 200000 Hz and is skipped by feature
  search. The importer accepts `--extractor none`. Library-only change; the
  default is unchanged.

- Materialized envelopes (`xc-envelope-f16-v1`): opt-in per collection
  (`morlet_enable_envelopes`), built resumably from raw (`morlet_build_envelopes`),
  searched exactly with server-side scoring (`morlet_search_envelopes`,
  `morlet_search_envelope_interval`). They are a rebuildable representation, not
  an index. Evaluated in R1/R1b:
  - same results as decoding raw;
  - about 13% of the raw chunk table at 4096-sample windows.

  `morlet_collection_storage` gains `envelope_table_bytes`.

- Context model, phase 1 ([docs/context-workflow.md](docs/context-workflow.md)):
  - `morlet_enable_context`;
  - a context timeline (`morlet_add_context` with idempotent batches,
    `morlet_revise_context` with stale tracking);
  - `morlet_build_context_segments` (maximal intersections of context keys) and
    `morlet_build_context_values` (`simple-v1`, from `morlet_simple_values`);
  - `morlet_compare_to_history`, which returns relative deviation, robust z, a
    quantile and an explicit status;
  - labels (`morlet_add_label`, `morlet_retract_label`).

  Evaluation C1 (NASA milling) supports the context-conditioned comparison: ρ 0.91
  against 0.60 context-free.

- `morlet_compare_summary` (context model phase 2 start):
  - the evaluated score (maximum relative deviation over duration, std, crest and
    kurtosis), with its leave-one-out per-context quantile, the top value and the
    duration deviation;
  - `calibrated_score` as an experimental column.

  The spread-calibrated variant (`morlet_value_spreads`, `calibrated_deviation`)
  ranked worse in evaluation C3 and is not the default.

Repository (not in the image):
- Viewer (`tools/viewer`): a local, read-only web page.
  - Waveform with zoom; context, segment and label lanes.
  - Compare-to-history per segment; envelope search for a selected window.
  - Plus a synthetic demo collection.
- Evaluations with frozen protocols, results and reproduction scripts:
  - `evaluation/compression`, `evaluation/materialized` (R1, R1b);
  - `evaluation/wavelets` (W1);
  - `evaluation/context` (C1, C2, C3);
  - the decision milestone (`evaluation/decision`).
- Docs:
  - `docs/chunk-format.md`, `docs/context-model.md`, `docs/context-workflow.md`;
  - the README's measured results now list the frozen held-out tests. In these
    tests Morlet features did not beat simple baselines.

Linux amd64 / PostgreSQL 17 only. Production capacity, concurrent workloads and
performance on real shop-floor data with NC-block context remain unproven. See
SUPPORT.md and evaluation/README.md.

## 0.1.0-alpha.3

First release built from the rewritten public repository history (author
metadata only; see docs/history-rewrite.md). 0.1.0-alpha.2 was built and
withdrawn before announcement because its source commit was re-authored; do not
use it. alpha.3 contains the same changes.

Extension (in the image):
- Opt-in `morlet-energy-lowrate-v1` representation for native rates in [1,128) Hz,
  with identical math to v1. It adds version-selected `morlet_features` and
  `morlet_chunk_checkpoint` overloads and trailing `extractor` arguments on
  recording creation and stream search. Stored-interval search uses and returns
  the source recording's version. v1 defaults and frozen fixtures are unchanged.
- `morlet_read_interval` uses a bounded chunk lookup: about 10 ms instead of
  0.3-0.5 s for reads deep into multi-day recordings. Semantics are unchanged.

Repository (not in the image):
- `examples/seismic`, a reference application replaying public GEOFON data,
  with a reproducible evaluation in which pooled Morlet beats or ties the
  temporal representation. Its CI job runs synthetic tests against a fresh
  extension install.
- Offline wave-index PoC, visual notebook, removal of the legacy Go runtime,
  demo catalog, and CNC and wave-RAG specifications.

Still `pg_morlet` 0.1.0 with **no upgrade script**: databases created with
0.1.0-alpha.1 keep their old SQL functions; install into a fresh database.
Linux amd64 / PostgreSQL 17 only. Retrieval quality beyond simple baselines and
production capacity remain unproven. See SUPPORT.md and evaluation/README.md.

## 0.1.0-alpha.1

First packaged developer preview of the Rust/PostgreSQL recording workflow:
continuous chunk ingestion, transactional checkpoints and replay, Parquet import,
stored-interval search, overlap suppression, raw interval reconstruction and a
thin Python client. Includes numerical fixtures, SQL contracts, recovery tests,
synthetic benchmarks and a limited CWRU relevance baseline.

Linux amd64 / PostgreSQL 17 only. Fresh installations; no upgrade migration.
Exact synchronous retrieval and extraction. Morlet differentiation and production
capacity remain unproven. See SUPPORT.md and evaluation/README.md.
