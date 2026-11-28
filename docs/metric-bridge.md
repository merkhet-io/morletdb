# Metric bridge (experimental)

Status: experimental, phase 1 of [#639](https://github.com/merkhet-io/morletdb/issues/639). Code in
[`tools/bridge`](../tools/bridge/README.md). The schema and the command line may change between releases.

MorletDB keeps waveforms losslessly and finds similar intervals. Trends, dashboards and alerts usually live
elsewhere: in InfluxDB, TimescaleDB, a plant historian, or whatever Telegraf feeds. The bridge publishes small
metrics computed from exact waveform intervals to those systems, and keeps the way back to the original samples.
MorletDB stays the store of record for the raw samples and for **what was published from them**. Every external
store is a copy.

## What it guarantees

| | Guarantee |
|---|---|
| Values | Computed by MorletDB from the stored samples (`morlet_interval_stats`); callers cannot supply them |
| Identity | Collection, recording, zero-based half-open sample interval and calculation version. An identical retry is a no-op; a changed payload under the same identity fails |
| Time | Exact bigint nanoseconds, from the time anchors (`morlet_sample_utc`) or start + rate. Fractional endpoints and windows across a clock break are refused, never rounded |
| Provenance | The recording's specification, time-axis version and interpretation revision are fixed at registration. If any changes, including a calibration correction that was later reverted (#620), publication of that source stops until someone reviews it |
| Evidence | Each ledger row stores the SHA-256 of the raw interval bytes (signed zero included), so a copy can be checked against the samples it came from |
| PostgreSQL sink | Exactly once: the copy and its delivery record commit in one transaction. A target row that differs from the ledger is reported as an error, not kept silently |
| PostgreSQL sink on another server | Effectively once (#654): the rows go into the remote table in one remote transaction and are compared with the ledger, floats by their bits; the delivery is recorded locally only after the remote commit. A redelivery after a crash between the two commits finds identical rows and only records them. A differing remote row stops the batch and is reported, never overwritten. The connection string comes from an environment variable named by the sink, never stored. One remote table per MorletDB database |
| InfluxDB sink (1.x, 2.x, 3) | At least once: a batch is recorded as delivered only after InfluxDB acknowledged the write (HTTP 2xx); after a failure or crash it is written again, and the repeat overwrites itself with the same values. `verify` reads delivered points back and compares every field with the ledger |
| Line-protocol sink | Handed over at least once: a batch is recorded as delivered only after it was written; after a crash it is written again. InfluxDB identifies a point by measurement, tags and timestamp, so the repeat overwrites itself with the same values. Beyond the handoff (Telegraf's buffer and outputs) delivery is best effort |
| No overwrites downstream | Within one database: one asset, channel and calculation carries at most one ledger row per timestamp, whether a second one would come from another recording, from another interval of the same recording after a clock reset, or from a concurrent transaction. A unique key in `morlet_bridge.points` enforces this (#657). The second is refused, because downstream one point would replace the other; an identical retry is a no-op. **Not covered across databases:** several MorletDB databases writing to one InfluxDB bucket must be told apart by a fixed tag per line sink (`add-sink NAME line --tag site=plant-a`), or use separate buckets |
| Access | Readers of metrics need explicit grants; nothing is granted to PUBLIC. A metric's interval reference grants no access to the waveform |

## What it does not do (yet)

- **No sources with row security.** The ledger and its copies do not inherit recording policies, so the bridge
  refuses a collection whose table or chunks have row security. Use one database per trust domain (#633).
- **One calculation:** `interval-stats-v1` (minimum, maximum, mean, RMS) over fixed windows aligned to sample 0.
  Windows are bucketed by their start; they are not split at calendar boundaries.
- **No retention or lifecycle coordination** with InfluxDB (#634). `verify` checks the newest points on request;
  it does not run by itself.
- **Tested against real servers:** the direct InfluxDB sink and `verify` with InfluxDB 1.8.10, 2.7.12 and 3 Core
  3.12.3 (`tools/bridge/test_bridge_influx_live.py`, including a point changed in InfluxDB that `verify` must
  report), and end to end with Telegraf 1.36.4 and InfluxDB 2.7.12 in
  [examples/influxdb](../examples/influxdb/README.md).
- **Not a steward job yet.** Run `cli.py run` as a service (or `drain` and `deliver` from a timer), or `telegraf`
  under Telegraf.
- **Telegraf into MorletDB** (context and events) is a later phase. Waveforms through Telegraf are out of scope:
  its points carry their own timestamps and decimal text, so uniform sampling and bit-exact values are not given.

## Shape

```
waveform samples ──► MorletDB collection ──► morlet_bridge.ledger ──┬─► PostgreSQL table (exact; may be a hypertable)
  (append)             (store of record)      (one row per window)   └─► line protocol ─► Telegraf ─► InfluxDB, MQTT,
                                                                                                     Kafka, Prometheus, …
```

- `morlet_bridge.sources`: a registered recording with its asset, channel, window and fixed provenance.
- `morlet_bridge.ledger`: one row per published window: interval, exact times, values, raw hash, provenance.
- `morlet_bridge.sinks` and `morlet_bridge.deliveries`: each sink and which ledger rows it has been given.
  Deliveries are tracked per row, not by a high-water mark, so a publication that commits late is not skipped.
- `morlet_bridge.metrics`: the default PostgreSQL sink target, an ordinary table.

Publication can share a transaction with the append, so a waveform and its metric commit or roll back together, or
run afterwards with `drain`, which commits one window per transaction and resumes after an interruption.

## Line protocol

One point per window:

```
morlet_metric,asset=pump-A,calculation=interval-stats-v1,channel=vib-x minimum=-1.0,maximum=2.0,mean=0.5,rms=1.224744871391589,sample_count=1024i,start_sample=0i,end_sample=1024i,ledger_id=1i,end_time_ns=1767225601000000000i,recording_id="a",collection="public.signals" 1767225600000000000
```

- Tags are asset, calculation and channel, plus any fixed tags of the sink (such as `site`), so the number of
  series does not grow with every recording.
  Recording, interval and ledger ID are fields: enough to open the original samples (for example from a Grafana
  data link to the MorletDB viewer).
- Floats are written in their shortest round-trip form and parse back to the same float64. NaN and infinities have
  no line-protocol form: they are left out and named in the `nonfinite` field.
- Timestamps are nanoseconds (Telegraf's and InfluxDB's default precision).

## Relation to TimescaleDB

The PostgreSQL sink works with an ordinary table or a TimescaleDB hypertable on `time_ns`; the bridge never requires
TimescaleDB. How to install MorletDB next to an existing TimescaleDB: [MorletDB next to TimescaleDB](timescaledb.md). Tested on 2026-11-28 with TimescaleDB 2.32.1 on PostgreSQL 17.12 and pg_morlet SQL 0.3.18
(`tools/bridge/test_bridge_timescale.py`). The suite runs by hand against the local test image (it needs
`MORLET_BRIDGE_TIMESCALE_DSN`, and `MORLET_PG_BIN` for dump and restore); it is not part of CI yet:

- both extensions in one database, in either installation order;
- the metrics table turned into a hypertable with 1-day chunks, rows delivered before the conversion migrated;
- exactly-once delivery across chunks, also from four concurrent deliverers;
- delivery into a **compressed** chunk exactly once, and a differing copy placed in that compressed chunk reported as
  an error;
- a continuous aggregate per minute and asset equal to the same aggregate computed directly;
- a reader role that needs its own grants on the hypertable and the aggregate and gets no access to the ledger or
  the waveforms;
- `pg_dump`/`pg_restore` with TimescaleDB's pre- and post-restore steps, after which delivery continues exactly once
  and the samples read back bit for bit.

TimescaleDB's continuous aggregates and compression are under the Timescale License, and they do not work on tables
with row security, which the bridge refuses as sources anyway. MorletDB images do not include TimescaleDB; use your
own installation (the test image in `tools/bridge/timescale` is for local tests only and is not published).
Not tested: retention policies and scheduled jobs on the hypertable, TimescaleDB versions other than 2.32.1, and
upgrades of either extension. TimescaleDB-specific isolation, lifecycle and the Grafana example are tracked in #631,
#633, #634 and #635.
