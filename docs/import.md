# From files to a first search

`tools/ingest/morlet_import.py` imports WAV, EDF/EDF+, miniSEED, TDMS or CSV files, or MorletDB exchange files, into a collection, builds the
envelopes that search uses, and prints a query to try. The first time through takes about ten minutes;
most of it is starting the database.

## 1. A database with pg_morlet

The release image (PostgreSQL 18 with pg_morlet from 0.4.0-beta.11, PostgreSQL 17 before and on the `-pg17` tag; linux/amd64 and, from 0.3.3-alpha.1, linux/arm64 — on ARM
machines add `MORLET_PLATFORM=linux/arm64`):

```sh
MORLET_IMAGE=ghcr.io/merkhet-io/morletdb:0.4.0-beta.11 docker compose -f compose.release.yaml up -d db
# an existing PostgreSQL 17 volume: MORLET_IMAGE=ghcr.io/merkhet-io/morletdb:0.4.0-beta.11-pg17 \
#   MORLET_DATA_PATH=/var/lib/postgresql/data docker compose -f compose.release.yaml up -d db
export DATABASE_URL=postgresql://morlet:morlet-demo-only@127.0.0.1:54329/morlet
psql "$DATABASE_URL" -c 'CREATE EXTENSION IF NOT EXISTS pg_morlet'
```

Or build from source ([installation guide](installation-and-queries.md)). Probe search additionally needs
pgvector 0.8 or later (`CREATE EXTENSION vector`); exact search does not.

## 2. Import

```sh
python -m pip install -r tools/ingest/requirements.txt      # includes npTDMS; add obspy for miniSEED
python tools/ingest/morlet_import.py night.edf --collection public.sleep --create
python tools/ingest/morlet_import.py station/*.mseed --collection public.seismic --create --probes
python tools/ingest/morlet_import.py pump/*.wav --collection public.pumps --create
python tools/ingest/morlet_import.py log.csv --rate 1000 --time-column time --unit g \
    --collection public.rig --create
python tools/ingest/morlet_import.py plant_export.csv --time-column time --context-columns program,block \
    --collection public.line3 --create     # wide plant export: rate and start from the time column
python tools/ingest/morlet_import.py bench/*.tdms --collection public.bench --create
python tools/ingest/morlet_import.py export.parquet --collection public.copy --create   # exchange file
python tools/ingest/morlet_import.py influx-export.lp --collection public.plant --create  # InfluxDB line protocol
python tools/ingest/morlet_import.py plc.tsfile --precision ms --collection public.plc --create  # Apache TsFile
```

`--dry-run` reads and validates the files without a database and prints what would be imported.

What becomes a recording, and how it is stored:

| Format | One recording per | Values stored | Quantum (sample grid) | Unit |
|---|---|---|---|---|
| WAV (PCM 8/16/24-bit) | channel | integer counts | 1 | `counts` |
| WAV (PCM 32-bit) | channel | counts × 2⁻³¹ (exact) | 2⁻³¹ | `full-scale` |
| EDF, EDF+C | ordinary signal (annotations skipped) | physical values, as EDF readers compute them | the calibration step | the signal's physical dimension |
| miniSEED (ObsPy) | contiguous segment (touching records joined, gaps kept) | counts as stored | 1 | `counts` for integer data |
| CSV with a header row (also wide plant exports) | numeric column, except the time and context columns | the values as parsed | 10⁻ᵈ for the most decimal places d in the column | `--unit` |
| TDMS (npTDMS) | numeric waveform channel (with `wf_increment`) | scaled (physical) values as npTDMS computes them from the file's scaling; `--tdms-values raw` for the stored values | 1 (values stored exactly either way) | the channel's `unit_string` |
| MorletDB exchange (Parquet) | recording | the exported samples, checked against the file's SHA-256 per recording | as exported | as exported |
| InfluxDB line protocol (`.lp`) | numeric series (measurement, tag set, field) at `--min-rate` (default 100 Hz) or faster | the values as InfluxDB stores them (float64; integers up to 2⁵³) | 10⁻ᵈ for the most decimal places d of a float series, 1 for integers | `--unit` |
| Apache TsFile (`.tsfile`, tree or table model) | numeric series (table, tag values and field; or device and measurement) at `--min-rate` or faster | INT32 and INT64 as counts (up to 2⁵³), FLOAT and DOUBLE exactly | 1 (values stored exactly) | `--unit` if given, else `counts` for integers and `unknown` for floats |

The quantum is what lets the codec store calibrated values as integers. It decodes every sample bit for
bit either way, but with the right quantum, EDF and seismic data take a fraction of their float64 size
(on one Sleep-EDF night, 14.3 bits per sample; on a day of CX seismic data, 4.7). Recording identifiers are
`<file stem>.<channel>`, and miniSEED adds the segment's start time. `--prefix` adds a common prefix. EDF
patient and recording identification fields are not copied into metadata.

Segment features use `morlet-energy-v1` for rates of at least 128 Hz and `morlet-energy-lowrate-v1` below.
Envelopes for search are built for every recording with windows of `--window` samples (default 4096)
at half-window stride.

## 3. First search

The importer ends with a query you can run as printed: the ten intervals most similar to a window in the
middle of the longest recording, for example

```sql
SELECT * FROM morlet_search_similar('public.seismic', 'CX.PB01..HHZ.20250228T235958',
  4317184, 4321280, '{}'::jsonb, 10);
```

Each row is a recording, an interval and its distance; `morlet_read_interval` returns the original samples
of any of them. `morlet_search_similar` (SQL 0.3.2) uses probe search when it is enabled and exact search
otherwise. On an older server (0.3.1-alpha.1 or earlier), the importer prints an explicit query instead,
because exact search there refuses galleries of more than 4,096 windows by default.

## Measured on this machine (Apple M5 Max, PostgreSQL 17, local)

| Input | Samples | Import, envelopes (and probes) | First search |
|---|---|---|---|
| one day of CX seismic data (miniSEED, 100 Hz), `--probes` | 8.6 M | 38 s | 56 ms |
| one Sleep-EDF night (7 signals, 100 Hz and 1 Hz) | 24.2 M | 75 s | 55 ms |
| the same night into the release image (`docker compose`, amd64 emulated on arm64) | 24.2 M | 115 s (database up in 26 s, image already pulled) | 159 ms |

Every sample read back bit for bit identical to the source file.

### TDMS

A recording per numeric waveform channel: rate `1 / wf_increment`, start time `wf_start_time` plus
`wf_start_offset` when present, identifier `<file>.<group>.<channel>`. Metadata records the group and channel,
whether the values are `scaled` or `raw`, the TDMS data type and the file's NI scaling properties. Channels without
waveform timing (irregular or timed by a separate time channel), non-numeric channels and empty channels are not
imported; their names and reasons are printed, and a file with no importable channel fails.

Tested on 2026-11-02 with files written by npTDMS 1.9.0 (scaled int16 with a linear scale, float, untimed and
string channels): stored samples are bit for bit what npTDMS reads, with rate, unit and start time. Files written
by NI software were not available for testing. A TDMS file has no gaps within a channel; a recording that
continues in another file is a separate recording. LabVIEW is a trademark of National Instruments; MorletDB is
not affiliated with, endorsed by or sponsored by National Instruments.

### InfluxDB line protocol

For exports from InfluxDB (`influx_inspect export` in 1.x, `influxd inspect export-lp` in 2.x, or line protocol
written from 3.x). Each numeric series, that is measurement, tag set and field key, becomes one recording
`<file stem>.<measurement>[<tags>].<field>`; metadata keeps the measurement, the tags and the field. Points are put
in time order and a repeated timestamp with the same value is dropped. The rate is that of the longest unbroken
run of regular steps, end to end, so timestamp jitter does not skew it. The real timestamps become
[time anchors](clock-drift.md), exactly as for a CSV time column, and gaps or clock steps start a new block. An
anchor's uncertainty is the export's timestamp resolution (`--precision`, default `ns`) plus the largest departure
of a timestamp from the line through its neighbouring anchors, because MorletDB interpolates between anchors: with
jittered timestamps that residual dominates.

Left out, with the reason in the report (`skipped`), not silently: series slower than `--min-rate` (trends,
best left in InfluxDB), booleans and strings, series with two different values at one timestamp, integers beyond
2⁵³ (no exact float64), values beyond ±1e9, series with fewer than two points and series spanning more than about
104 days (split the export). Signed zero counts: `0.0` and `-0.0` at one timestamp are two values. A line without a
timestamp fails the file: its time was the server's clock, which the export does not contain. `--max-points`
(default 10 million, about 1 GB of memory) bounds memory; split larger exports.

To try MorletDB on an export without changing anything, use the trial: it imports into a disposable database,
proves every recording bit for bit and the time of the samples against the original timestamps, and writes a local
report (see [MorletDB for InfluxDB users](influxdb.md)):

```sh
DATABASE_URL='host=localhost port=54329 dbname=trial user=morlet' python tools/ingest/morlet_trial.py influx-export.lp
```

### Apache TsFile

For files of [Apache TsFile](https://tsfile.apache.org), the file format of Apache IoTDB, in the tree model
(`root.plant.device.sensor`) or the table model (table, tag columns, field columns). Needs the `tsfile` package:
`python -m pip install -r tools/ingest/requirements-tsfile.txt` (prebuilt for Linux x86-64 and aarch64, macOS and
Windows). Each numeric series becomes one recording `<file stem>.<table or device>.<tags>.<field>~<hash>`; metadata
keeps the model, the table and tags or the device, the measurement, its data type, encoding and compression, and
the timestamp unit.

- **The timestamp unit is required** (`--precision ms|us|ns|s`): a TsFile does not record it. IoTDB writes
  milliseconds unless it is configured otherwise.
- **Time** is handled as for line protocol: points in time order, a repeated timestamp with the same value dropped,
  the rate from the longest run of regular steps, and the real timestamps as [time anchors](clock-drift.md) with the
  timestamp unit as part of their uncertainty. A null field is a missing point, not a sample.
- **Values are imported as the file holds them**, never rounded or repaired. Integers are counts. FLOAT and DOUBLE
  are stored bit for bit, including `-0.0`. TsFile's TS_2DIFF and RLE encodings keep floats only to a fixed number
  of decimals (default 2), and its CAMEL encoding in tsfile 2.5.1 decodes a page wrongly after a NaN that is not
  its first value ([apache/tsfile#1253](https://github.com/apache/tsfile/issues/1253)). Such series get an
  `encoding_note` in their metadata, because the file may already differ from what was measured.
- **Left out**, with the reason in the report: BOOLEAN, TEXT, STRING, BLOB, DATE and TIMESTAMP columns; series slower
  than `--min-rate` (trends, best left in IoTDB); series with NaN or infinite values (samples must be finite);
  two different values at one timestamp; integers beyond 2⁵³; values beyond ±1e9; fewer than two points; spans over
  about 104 days. `--max-points` (default 10 million) bounds memory: it counts the points kept (null fields are not
  points), and a file with more is refused whole, with nothing imported, so split it or raise the limit.

### PostgreSQL tables and TimescaleDB hypertables

`morlet_trial.py --pg-table` reads signals straight from a table in another (or the same) PostgreSQL database,
for example a TimescaleDB hypertable, read-only and in slices, and runs the trial on them; the connection string
comes from `MORLET_SOURCE_DSN`. `--value-columns` names the value columns and `--series-columns` the columns that
identify a series. `timestamptz`/`timestamp` columns are read at 1 µs, integer time columns in `--time-unit`.
`double precision`, `real` and integers (up to 2^53) are read exactly; other types and series with non-finite
values are left out and reported, and the importer's own limits apply as for line protocol (values beyond ±1e9,
fewer than two points, spans over about 104 days, slower than `--min-rate`). See the [trial kit](../examples/trial/README.md#from-a-postgresql-table-or-a-timescaledb-hypertable).

### Exchange files

[Exchange files](exchange-format.md) written by `morlet_export.py` import with their recording ids, rates, units,
metadata and sample quanta, after every recording's samples match the file's SHA-256.

## Not yet supported

Float WAV, compressed WAV, BDF, discontinuous EDF+ (EDF+D), ASAM MDF (MF4), TDMS channels without waveform timing
and timestamps that are not uniformly sampled.
**Wide plant exports (CSV).** One time column, one column per signal, and controller columns such as program
and block. `--time-column` names the time column: ISO 8601 times (UTC when no offset is given) also set each
recording's start time; numbers are read as seconds. Without `--rate`, the rate is the median row spacing,
rounded to 9 significant digits. The samples are stored on that even time axis. How far the real timestamps
depart from it is recorded in the metadata (`time_axis`: largest and final offset in seconds, and how often
time stepped backward or not at all), so block-stamped or drifting clocks (#383, #393) show up. The samples
are never moved or resampled. **Time anchors** (SQL 0.3.13 or later): the importer also writes the real timestamps
as [time anchors](clock-drift.md), so `morlet_utc_to_sample` and `morlet_sample_utc` map between UTC and samples
by them instead of by start + rate:
- A new **block** starts where the step between two rows departs from the declared period by more than half a period
  (`--anchor-tolerance-s` changes it; it must be positive), for example after a jump; a backward or zero step
  always starts one, whatever the tolerance. Every block start is
  an anchor with `break_before`, so a lookup at a block's timestamp returns its first sample exactly, and a time
  that a backward step puts into two blocks returns both, marked `ambiguous`.
- Inside a block, one anchor suffices while start + declared rate stays within the tolerance of every row. A
  drifting clock gets more anchors, until the line through them is within the tolerance of every timestamp.
- Each anchor's uncertainty is the time column's resolution (1 µs for ISO times with microseconds) plus the largest
  amount by which a row next to it departs from the mapping through the anchors (computed exactly, rounded up to
  whole ns). Rows within the tolerance are approximated, not stored, so the reported uncertainty covers every row's
  own timestamp, not only the anchors (#561). A clock with jitter up to the tolerance therefore reports up to the
  tolerance plus the resolution, and the clock-bound term grows it further with the distance from an anchor. Its
  source is `import:<file>`. A rerun writes nothing new (identical batches). Anchors written by an importer from
  before #561 are revised to the wider uncertainty by a rerun; their earlier rows are kept.
- Anchors need an absolute time: ISO 8601 times (fractions up to nanoseconds are kept exactly), or a column of
  seconds with `--time-origin <ISO time>`. Without one, or with `--no-anchors`, no anchors are written; the
  `time_axis` summary and, for ISO times, the start time are stored as before. On a server older than SQL 0.3.13 the
  report says the anchors were not written.
- Each mapping call reads all of a recording's anchors. On the development machine (M5 Max, single runs, not a
  benchmark) a lookup took about 18 ms at 1,000 anchors, 0.1 s at 10,000 and 1.3 s at 100,000. That suits drift
  and block-stamped files of minutes; recordings stamped per block for hours need the indexed lookup of #546.

The rate the timestamps actually show is fitted (`fitted_rate_hz`, and `rate_error_ppm` against
the rate used). When the timestamps depart from start + rate by more than one sample, the recording gets a
`warning`, and the import report lists it under `warnings`. MCP's `locate_time` then reports that departure as
the uncertainty of the sample it finds. `--context-columns program,block` stores those columns as context on every signal of the file,
not as recordings. A run of equal values becomes one context row; an empty cell keeps the last value, as
controllers often write only on change. Build segments from them with `morlet_build_context_segments`.

**Alarm, PLC and operator messages (`morlet_events.py`, #421).** A message log (CSV with a time column and the
columns that describe the message) becomes context events: each message is stored under `--key` (e.g. `alarm`) on
every recording whose time range contains it, at the sample its time maps to through the recording's start time
and rate. `--match machine` restricts a message to recordings whose metadata `machine` equals its own column.
When the recording's import measured how its timestamps departed from start + rate, the event carries that as
`time_uncertainty_s`. Messages outside every recording are counted, not stored; an identical re-import adds
nothing. The decision state lists the events inside a segment, with their offset in seconds.

```sh
python tools/ingest/morlet_events.py alarms.csv --collection public.line3 --time-column time \
    --key alarm --value-columns code,text --match machine
```

CSV files are read into memory. For Parquet sources and other layouts, use
[`parquet_import.py`](../tools/ingest/README.md), which this importer builds on.
