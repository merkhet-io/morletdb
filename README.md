<p align="center"><img src="assets/brand/readme-hero.svg" alt="MorletDB — The waveform database for machines. Physics-aware database, open source, on PostgreSQL." width="100%"></p>

<p align="center">
<b>MorletDB keeps vibration, current and acoustic recordings bit for bit inside PostgreSQL,</b>
with their units, timing and operating context. Analyse them in MorletDB Studio, find what happened
before, and give your AI agents the original evidence.
</p>

<p align="center">
<a href="LICENSE"><img alt="License: Apache 2.0" src="https://img.shields.io/badge/license-Apache_2.0-a8df73?labelColor=090c0d"></a>
<a href="https://github.com/merkhet-io/morletdb/actions/workflows/rust.yml"><img alt="Rust & Postgres checks" src="https://github.com/merkhet-io/morletdb/actions/workflows/rust.yml/badge.svg"></a>
<img alt="PostgreSQL 17 | 18 | 19" src="https://img.shields.io/badge/PostgreSQL-17_|_18_|_19-a8df73?labelColor=090c0d&logo=postgresql&logoColor=e4e8e6">
<img alt="Rust + pgrx" src="https://img.shields.io/badge/Rust-pgrx_0.19-a8df73?labelColor=090c0d&logo=rust&logoColor=e4e8e6">
<img alt="Status: beta" src="https://img.shields.io/badge/status-beta-24302e?labelColor=090c0d">
</p>

<p align="center">
<a href="#morletdb-studio">Studio</a> · <a href="#mcp-server-for-ai-agents">Agents</a> · <a href="#performance">Performance</a> · <a href="#integrations">Integrations</a> · <a href="#use-cases">Use cases</a> · <a href="#install">Install</a> · <a href="https://merkhet-io.github.io/morletdb/docs.html">Docs</a> · <a href="https://merkhet-io.github.io/morletdb/">Website</a>
</p>

<table>
<tr>
<td align="center" width="25%"><a href="https://merkhet-io.github.io/morletdb/benchmarks.html#benchmarks"><b>100%</b></a><br><sub>of samples back bit for bit, signed zero included</sub></td>
<td align="center" width="25%"><a href="https://merkhet-io.github.io/morletdb/benchmarks.html#benchmarks"><b>30% smaller</b></a><br><sub>than QuestDB’s best compression on the same recordings</sub></td>
<td align="center" width="25%"><a href="https://merkhet-io.github.io/morletdb/benchmarks.html#benchmarks"><b>15× faster</b></a><br><sub>ingestion than TimescaleDB and InfluxDB 3 Core</sub></td>
<td align="center" width="25%"><a href="https://merkhet-io.github.io/morletdb/benchmarks.html#edge"><b>1 GB</b></a><br><sub>Raspberry Pi runs the full workflow: ingest, search, read</sub></td>
</tr>
</table>

---

## From the sensor to the answer, in one database

General time-series databases store rows of timestamps. MorletDB stores **recordings**: rate, unit, channel and
context once, and every sample exactly as measured.

| | |
|---|---|
| **01 · Record** — keep every sample | Lossless storage on the signal’s own value grid. Contiguous appends, safe retries, multi-channel acquisitions with their clocks. |
| **02 · Context** — know the conditions | Program, tool, speed and load become segments. Units, calibration and time anchors are stored with each recording. |
| **03 · Analyse** — compute in physical units | Spectra, envelope spectra, spectrograms and condition indicators, straight from the stored samples, with fault-frequency markers from shaft speed and geometry. |
| **04 · Recall** — find what happened before | Similarity search across years of recordings, filtered by metadata, returning the original samples. Compare a segment with the same operating context in its history. |

## MorletDB Studio

**See every sample. Explain every peak.** A web app on top of your database for vibration and condition-monitoring
work. Open a recording, zoom from years to single samples, and analyse what you see.

![MorletDB Studio: the spectrum of a pump bearing with the bearing fault-frequency markers drawn from shaft speed and geometry.](assets/screenshots/studio-spectrum.jpg)

- **Waveforms at any zoom:** min/max per pixel over millions of samples, with program, tool and label lanes.
- **Spectrum, envelope and spectrogram:** harmonic and sideband cursors, linear or dB, in the recording’s unit.
- **Bearing and gear fault frequencies:** BPFO, BPFI, BSF, FTF and gear mesh, drawn from shaft speed and geometry.
- **Indicators, history and similar windows:** RMS, crest factor, kurtosis and band RMS; compare a segment with its
  own history; find similar windows in one click.
- **A built-in assistant:** ask about the recording on screen; it answers with Claude through the same read-only tools.

```sh
cd examples/studio
docker compose up -d --build        # synthetic spindle and pump-bearing data
docker compose logs viewer          # the address of Studio, with its access token
```

<table>
<tr>
<td width="50%"><img src="assets/screenshots/studio-envelope.jpg" alt="The envelope spectrum of a pump bearing with an outer-race defect: the outer-race frequency (88 Hz) and its harmonics sit on the fault-frequency markers."></td>
<td width="50%"><img src="assets/screenshots/studio-spectrogram.jpg" alt="A spectrogram of a CNC spindle: each program block has its own tooth-passing line, and block N20 adds chatter at 870 Hz."></td>
</tr>
</table>

[Try it in one command](examples/studio/README.md) · [Studio guide](tools/viewer/README.md) ·
[spectral analysis](docs/spectral-analysis.md) · [compare a machine with its own history](docs/context-workflow.md) ·
[visual notebook](examples/notebooks/README.md) · [sleep staging by example](examples/sleep/README.md) (a research demo, not a medical device)

## MCP server for AI agents

**Agents that cite the waveform.** Connect Claude or any MCP client to your recordings. Typed, read-only tools do
the signal processing in the database, and every answer points to a recording and sample range an engineer can open.

`coverage` · `locate_time` · `trend` · `envelope_spectrum` · `search_similar` · `find_onsets` · `compare_intervals` ·
`search_from_time` · `read_interval`

> **A real session on the NASA/IMS bearing data** (condensed): *“Bearing 1 failed with an outer-race fault. Find when it first
> started to change, and check whether the other three bearings show anything similar.”* Claude ran `coverage`,
> `trend`, `compare_intervals` and `trend` on the other bearings, and answered: bearing 1 first changed at the
> snapshot of 2004‑02‑16 03:22:39, as a rise in the 3–5 kHz band; none of the others changed then.
> [Full transcript](examples/machine-demo/sessions/2026-11-02-bearing-onset-run3.md)

[Connect an agent](docs/mcp.md) · [machine demo](examples/machine-demo/README.md) (bearing run to failure) ·
[agent demo](examples/agent-demo/README.md) (public seismic recordings) ·
[one-call investigation](docs/mcp.md) (`investigate_interval`, experimental). The MCP server only reads; actions
and approvals stay in your application.

## Performance

**Smaller archives. Faster reads. Faster ingest.** The same 101.6 million samples of bearing vibration and motor
current, loaded into each database on the same machine, read back bit for bit.

| | vs QuestDB 10.1 | vs TimescaleDB 2.31 | vs InfluxDB 3 Core |
|---|---|---|---|
| Data on disk | 30% smaller | ⅕ of its compressed size | 2.5× less |
| Ingestion | 1.6× faster (8 writers) | 15× faster | 15× faster (one connection) |
| Reads | 3.0× faster (three channels × 64,000 samples) | 5.0× faster (long exact read) | 4.3× faster (long exact read) |
| Interval statistics | 5.4× faster | 3.9× faster | 26× faster |

Paderborn bearing dataset, 124 acquisitions at 64 kHz, 4 kHz and 1 Hz; identical containers on one machine,
recommended client paths, medians (p50). Also measured against TDengine, CrateDB, Apache IoTDB, CedarDB and
GreptimeDB: [all benchmarks and how to rerun them](https://merkhet-io.github.io/morletdb/benchmarks.html#benchmarks).

## Waveform analytics in plain SQL

MorletDB is a PostgreSQL extension. Join recordings with your own tables, use row-level security, transactions,
backups and every standard driver.

- **PostgreSQL 17, 18 and 19:** Docker images, Debian packages for amd64 and arm64, and packages for TimescaleDB-HA.
- **Exact statistics over years:** min, max, mean and RMS from chunk summaries, bit for bit the same as decoding every sample.
- **Python SDK:** NumPy arrays in and out, ready for Jupyter.

```sql
-- a collection holds recordings, raw chunks and search representations
SELECT morlet_create_stream_collection('public', 'signals');
SELECT morlet_enable_envelopes('signals');

-- one recording = one channel: id, sample rate, channel, unit, metadata
SELECT morlet_start_recording('signals', 'pump-7', 25600, 'accel_x', 'g', '{"asset": "P7"}');

-- append samples at their global offset; repeating an identical append is a no-op
SELECT morlet_append_chunk('signals', 'pump-7', 0,
  ARRAY(SELECT sin(i / 40.0) * (1 + (i / 3000) % 3) FROM generate_series(0, 32767) i));

-- build envelopes (4096-sample windows, stride 2048); call it in the append
-- transaction to make new windows searchable at commit
SELECT morlet_build_envelopes('signals', 'pump-7');

-- where else does samples 8192..12288 occur? shift-tolerant search
SELECT recording_id, start_sample, end_sample, distance
FROM morlet_search_similar('signals', 'pump-7', 8192, 12288, '{}', 5);

-- read any match back as original samples
SELECT samples FROM morlet_read_interval('signals', 'pump-7', 26624, 30720);

-- progress and backlog per window size
SELECT * FROM morlet_collection_status('signals');
```

For large archives, enable **probe search** (needs pgvector): it finds candidates
through an HNSW index and re-ranks them with the same exact score. It is
approximate in which windows it considers, never in the distances it returns.

```sql
SELECT morlet_enable_envelope_probes('signals', 4096);
SELECT * FROM morlet_search_similar('signals', 'pump-7', 8192, 12288);   -- now uses probes
```

From Python, one call gathers a first investigation in a single snapshot (experimental):

```python
import morletdb
with morletdb.Client.connect("postgresql://...") as db:
    report = db.investigate("public.signals", "pump-7", 8192, 12288, metadata_filter={"asset": "P7"})
print(report.search.matches, report.coverage_summary, report.evidence_states)  # matches, coverage, caveats
```

`morlet_search_similar` uses probe search when it is enabled for the window size and exact search
otherwise; `morlet_search_envelope_interval` and `morlet_search_envelope_probes` choose a path
explicitly.

The fifth argument of the interval searches is a metadata filter (`'{"asset": "P7"}'`).
Small filtered galleries are routed to exact search automatically. Searches run with
the caller's permissions, including row-level security.

More: [SQL reference](extensions/pg_morlet/README.md) · [search contract](docs/search-contract.md) ·
[recording workflow](docs/recording-workflow.md) · [operations](docs/operations.md) ·
[access control](docs/access-control.md) · [Parquet import](tools/ingest/README.md)


| Task | Main functions |
| --- | --- |
| Create a collection and recording | `morlet_create_stream_collection`, `morlet_start_recording` |
| Append and inspect progress | `morlet_append_chunk`, `morlet_stream_status`, `morlet_collection_status` |
| Read original samples | `morlet_read_interval` |
| Search Morlet/statistical features | `morlet_search_streams`, `morlet_search_interval` |
| Materialize envelopes | `morlet_enable_envelopes`, `morlet_build_envelopes` |
| Search similar intervals (probes if enabled, else exact) | `morlet_search_similar` |
| Search bounded-lag envelopes exactly | `morlet_search_envelopes`, `morlet_search_envelope_interval` |
| Enable and query optional indexed probes | `morlet_enable_envelope_probes`, `morlet_search_envelope_probes` |
| Spectra, spectrograms and condition indicators (experimental) | `morlet_spectrum`, `morlet_envelope_spectrum`, `morlet_spectrogram`, `morlet_interval_indicators` |
| Inspect storage | `morlet_recording_storage`, `morlet_collection_storage` |

The [SQL guide](docs/installation-and-queries.md#store-search-read-back) walks
through storing two synthetic recordings, building envelopes, filtering a query,
and reading its matches. Intervals are zero-based and half-open; feature and
envelope search use different scorers. Envelopes require an explicit builder;
raw ingestion alone does not make a recording searchable through that path.
Probe candidate selection is approximate above the exact-routing threshold.
See the [search contract](docs/search-contract.md) for budgets, permissions,
source exclusion, overlap suppression and snapshot semantics.


## Integrations

**Fits the stack you already run.** Keep your historian and dashboards for trends. Add MorletDB for the high-rate
recordings behind them, and publish their metrics back.

| | |
|---|---|
| **Ingest** | [OPC UA](docs/integrations.md#opc-ua-reference-collector) · [MQTT](docs/integrations.md#mqtt-collector) · [Modbus TCP](docs/integrations.md#akhet-edge-collector-mqtt-modbus-tcp) · [WAV, EDF, CSV](docs/integrations.md#wav-edfedf-and-csv-files) · [TDMS](docs/integrations.md#tdms-files) · [miniSEED](docs/integrations.md#miniseed-files-via-obspy) · [InfluxDB import](docs/import.md) |
| **Analyse & visualise** | [MorletDB Studio](#morletdb-studio) · [Grafana](docs/integrations.md#grafana-dashboards) · [Python & Jupyter](docs/integrations.md#python-and-jupyter) · [Claude & MCP clients](docs/mcp.md) · [DuckDB](docs/integrations.md#duckdb) |
| **Publish & operate** | [TimescaleDB](docs/timescaledb.md) · [InfluxDB 1, 2, 3](docs/influxdb.md) · [Telegraf](docs/metric-bridge.md) · [Parquet](docs/integrations.md#apache-parquet-exchange) · [S3 object storage](docs/integrations.md#s3-compatible-object-storage) · [Prometheus](docs/integrations.md#prometheus-metrics) · [OpenTelemetry](docs/integrations.md#opentelemetry-collector) |

## Use cases

**Built for the signals behind the trend line.**

- **Rotating equipment** (condition monitoring): pumps, motors, gearboxes and fans. Keep the raw vibration, trend
  bands and catch the bearing that changed.
- **CNC and process** (manufacturing): spindle vibration and current per program block, tool and part, compared
  with the same cut last week.
- **Test benches** (test & measurement): every run of every test in one searchable archive, beside the test
  metadata, at full sample rate.
- **On the machine** (edge): runs on arm64 boards next to the sensor, then ships compressed chunks to the central archive.

## Install

Full setup and query examples: [installation and query guide](docs/installation-and-queries.md).
Source builds use Rust 1.99.0 and pgrx 0.19.3.

**Run the release image** (prebuilt: PostgreSQL 18 with pg_morlet, `<version>-pg17` for PostgreSQL 17, Linux amd64 and arm64, with SBOM and
build provenance; no pgvector, so no probe search; choose your own password):

```sh
docker run -d --name morletdb -e POSTGRES_USER=morlet -e POSTGRES_PASSWORD=change-me \
  -e POSTGRES_DB=morlet -p 127.0.0.1:54329:5432 -v morletdb-data:/var/lib/postgresql \
  ghcr.io/merkhet-io/morletdb:0.4.0-beta.10
docker exec morletdb psql -U morlet -d morlet -c "CREATE EXTENSION pg_morlet"
```

For a new volume. A volume from 0.4.0-beta.9 or earlier holds PostgreSQL 17 data and does not start on this tag: run it on `0.4.0-beta.10-pg17` with the old mount `/var/lib/postgresql/data`, or move it to 18 with a dump and restore ([operations](docs/operations.md#upgrades)).

**Try the walkthrough** (builds a PostgreSQL 18 preview from this checkout for your machine, amd64 or arm64; imports
synthetic data, finds a known interval and reconstructs its matches):

```sh
docker compose run --rm walkthrough
```

**Build from source** with Rust and [pgrx](https://github.com/pgcentralfoundation/pgrx)
(PostgreSQL 17, 18 or 19; on Debian/Ubuntu install `build-essential bison flex
libreadline-dev zlib1g-dev libclang-dev clang pkg-config libssl-dev` first):

```sh
cargo install cargo-pgrx --version 0.19.3 --locked
cargo pgrx init --pg17 download          # or --pg18, --pg19 /path/to/pg_config, or --pg17 /path/to/pg_config
cd extensions/pg_morlet
cargo pgrx install --release --pg-config "$(sed -n 's/^pg17 = "\(.*\)"/\1/p' ~/.pgrx/config.toml)"
```

Then, in your database:

```sql
CREATE EXTENSION pg_morlet;
CREATE EXTENSION vector;   -- optional: only for probe search (pgvector 0.8 or later)
```

**Use it from Python**: ingest a NumPy waveform, read exact intervals and search similar ones with the
[Python SDK](docs/python-sdk.md) (`sdk/python`, beta), starting with a [runnable quickstart](examples/python/quickstart.py).
Its platform wheels also carry the [embedded edition](docs/embedded-edition.md) (experimental): a recording in one
SQLite file, with no server, and no search yet.

**Let an AI agent investigate your recordings** through a read-only MCP server (Claude Code,
Claude Desktop and other MCP clients): [MorletDB for AI agents](docs/mcp.md).

**What MorletDB works with** (PostgreSQL, pgvector, Docker, MCP, Grafana, Prometheus,
OpenTelemetry, Python and Jupyter, file formats),
with how each is verified: [integrations](docs/integrations.md).

**Import your own files** (WAV, EDF, miniSEED, CSV) and get a first search query:
[from files to a first search](docs/import.md).

Supported versions, CI coverage and local test commands:
[PostgreSQL compatibility](docs/compatibility.md). Upgrading an existing
installation: [existing installations](extensions/pg_morlet/README.md#existing-installations).

## How it works

<p align="center"><img src="assets/brand/readme-pipeline.svg" alt="From recording to evidence: a recording is appended as lossless raw chunks; envelopes and their index rows are written in the same transaction; a query interval is searched exactly or through probes with exact re-ranking; each match is read back as original samples with its context." width="100%"></p>

1. **Append** chunks of a recording at their global sample offset.
2. **Build** search representations, such as amplitude envelopes of 4096-sample
   windows, in the same transaction, so new windows are searchable at commit.
3. **Search** with a query interval: exact scoring of every eligible window, or
   approximate candidates from a vector index followed by exact re-ranking.
4. **Read back** each match as the original samples, with its recording metadata.

## Grizzbit, the codec

**Grizzbit** is MorletDB's lossless chunk codec: what goes in comes back **bit for bit**. Each chunk of up to
32,768 float64 samples is stored in the smallest of three exact forms: integer steps on the value grid the
encoder detects (predicted and Rice-coded as in FLAC, with last-place corrections where needed), the float64 bit
patterns coded the same way, or plain float64. Every chunk carries a CRC-32C checksum.

- **No precision parameter.** Nothing can be configured to drop detail. Finite values up to ±10⁹ are stored
  exactly; anything else is refused at write time, never altered.
- **Checked when written.** With `morlet.verify_appends` on (the default), every append decodes each chunk again
  and compares it bit for bit before storing it.
- **Strong on gridded signals, weaker without a grid.** On ADC counts, fixed decimals and calibrated waveforms it
  is among the smallest codecs measured (B4); on floats without a clean grid it is 1.6–4× larger than the best.
  Grizzbit 2, an attempt to close that gap, failed study B5 and was not shipped (#326).
- **Float32 codings, on by default** (chunk format version 6): samples that are float32 values, such as PLC and
  CNC controller signals, are coded in float32 terms where that is smaller. It passed study B8: on IU4 force and
  controller channels 3.02 and 2.29 bytes per sample instead of 6.60 and 6.52, never a larger chunk
  ([results](evaluation/storage_b8/RESULTS.md); `SET morlet.float32_chunks = off` turns it off).
- **Grizzbit 2.1, opt-in** (`morlet.chunk_format = grizzbit21`): a per-chunk linear predictor and corrections per
  grid index, kept only where smaller. It passed study B6: waveforms 12.6% smaller in total, never larger
  ([how to use it](docs/grizzbit.md#using-grizzbit-21)).
- **Nothing here is novel**, and the docs say so: Grizzbit is a named, specified format built from established
  lossless techniques (FLAC's fixed predictors and Rice coding, SEED and EDF style gain and offset).

More: [docs/grizzbit.md](docs/grizzbit.md) · [codecs at a glance](docs/grizzbit.md#codecs-at-a-glance) · [format specification](docs/chunk-format.md) · [crates/grizzbit](crates/grizzbit)

## Benchmarks and research

Every figure above comes from a published study; [the benchmarks page](https://merkhet-io.github.io/morletdb/benchmarks.html) has the measurements, their
conditions and how to rerun them.


<table>
<tr>
<td width="62%">

**[MorletDB: Recordings, Not Rows — Lag-Tolerant Waveform Retrieval in PostgreSQL](research/paper/morletdb.pdf)**<br>
Version <span data-version="report">0.31</span>

Bounded-lag cross-correlation is the right score when matches may be shifted in
time, but standard vector indexes rank by an unshifted metric. Because each lag term
is an inner product with a shifted copy of the query, a sparse grid of **shifted
probes** into an ordinary pgvector HNSW index, re-ranked with the exact score,
recovers the shift-tolerant top ten.

</td>
<td>

On held-out seismic data (234,622 windows):

- **97.7%** of the exact top ten
- **57 ms** p95, against **740 ms** for the fastest in-database exact path
- zero-lag candidates from the same index: **64–66%**

</td>
</tr>
</table>

What it costs and where it is not shown: a probe table and index of about the size
of the raw data, slower search under filters that exclude a query's neighbours, and
extra write-ahead logging for index maintenance. The paper's retrieval results are seismic. Study
[N1](evaluation/nilm_n1/RESULTS.md) added appliance identification from current transients (PLAID): exact
envelope search named the appliance about as well as a current-feature 1-NN (H1 passed), but its distances did
not flag unknown appliances (H2 failed). Other signals, diagnostic relevance and long-running operation are not
shown.
[Supplement](research/paper/supplement.pdf) · [study overview](research/paper/STUDIES.md) ·
[reproduce the numbers](research/paper/ARTIFACT.md) · [main results](research/paper/README.md#main-numbers)

### What has been measured

Every evaluation fixes its protocol before reading the data, runs once, and reports
the result, including negative ones. In short:

- **Held up:** lossless storage (1.2–6× smaller than TimescaleDB compression on the
  same samples), exact and shift-tolerant search, probe search on standard indexes,
  retrieval of labelled examples as explanation, comparison under the same operating
  context, access control.
- **Did not hold up:** Morlet features have not beaten simple FFT band powers on
  bearings, ECG or sleep EEG; no wavelet or filter type has beaten a plain band-pass
  filter for bearing faults; own-history comparison has not warned earlier than a plain
  RMS alarm on run-to-failure bearings.

Every evaluation with its data, baselines, confidence intervals and verdict:
**[docs/evaluations.md](docs/evaluations.md)**.

## Boundaries

Append-only recordings; 1–32,768 samples per chunk; explicit channel and unit; no
resampling, gap interpolation, background extraction worker or cross-channel search.
Exact search scans eligible windows; probe search is approximate and opt-in. Beta: the
[API and on-disk promises](docs/api-stability.md) apply to the server edition; the embedded SQLite edition is experimental, though its
file format 1 stays readable by later releases, and the WinCC OA integration is experimental. Semantic versioning starts at 1.0. Maturity of every part:
[architecture](docs/architecture.md#editions-and-maturity). Details: [support boundaries](SUPPORT.md) ·
[compatibility](docs/compatibility.md) · [numerical contract](docs/morlet-extractor.md).

**The name.** MorletDB honours Jean Morlet and the project's starting hypothesis that
Morlet wavelets would suit search in technical signal archives. The system is not tied
to that transform, and our evaluations have not shown a general advantage for it.

## Repository

| Path | What |
|---|---|
| [extensions/pg_morlet](extensions/pg_morlet) | the PostgreSQL extension: storage, ingestion, interval reads, search |
| [crates/grizzbit](crates/grizzbit) | [Grizzbit](docs/grizzbit.md), the lossless chunk codec ([specification](docs/chunk-format.md)) |
| [crates/morlet-core](crates/morlet-core) | portable Rust core: envelopes, features, checkpoints; re-exports the codec |
| [crates/morlet-sqlite](crates/morlet-sqlite) · [crates/morlet-ffi](crates/morlet-ffi) | the [embedded edition](docs/embedded-edition.md) (experimental); a C chunk decoder for [compressed transfer](docs/compressed-transfer.md) |
| [sdk/python](sdk/python) | the [Python SDK](docs/python-sdk.md) (beta) |
| [tools](tools) | importers and the edge shipper, the [steward](tools/steward/README.md), the read-only [MCP server](docs/mcp.md), [MorletDB Studio](tools/viewer/README.md) (waveforms and analysis), the [metric bridge](tools/bridge/README.md), independent numerical reference |
| [integrations/winccoa](integrations/winccoa) | WinCC OA companion and adapter (experimental) |
| [examples](examples) | [MorletDB Studio in Docker](examples/studio/README.md), agent and machine demos, InfluxDB and edge setups, sleep staging, notebooks |
| [evaluation](evaluation) · [benchmarks](benchmarks) | frozen evaluations and workload benchmarks |
| [research/paper](research/paper) | the paper, supplement and reproduction package |

```sh
make test       # Rust core and formatting
make pg-test    # needs a pgrx-managed PostgreSQL
```

[Contributing](CONTRIBUTING.md) · [Development](docs/development.md) · [Support](SUPPORT.md) ·
[Security](SECURITY.md) · [Roadmap](docs/product-roadmap.md) · [Brand assets](assets/brand/README.md)

## License

**Apache 2.0. All of it.** No enterprise edition, no feature gates, no contributor licence agreement.

Copyright 2026 MorletDB contributors. Code, documentation and original brand artwork
are licensed under the [Apache License, Version 2.0](LICENSE). Every part of MorletDB, integrations included, is open source under
that licence; there is no enterprise edition ([licensing](docs/licensing.md)). The technical report's text and
figures are licensed under [CC BY 4.0](research/paper/LICENSE.md). A
[Merkhet](https://github.com/merkhet-io) project.

<p align="center"><img src="assets/brand/mark.svg" alt="MorletDB mark" width="56"></p>
