# Two collectors on one machine: Telegraf for trends, MorletDB for waveforms

The set-up most plants start from: an edge PC next to the machine, where Telegraf already reads OPC UA tags into
InfluxDB. MorletDB adds a second collector for the kHz waveform and leaves the existing path as it is. The bridge,
as one more Telegraf input, puts a metric per waveform window next to the trends, under the same asset name.

```
                     ┌───────────────────────── edge PC ──────────────────────────┐
                     │ Telegraf     inputs.opcua: speed, load, state (slow tags)  │──► InfluxDB ──► Grafana
 machine ── OPC UA ─►│              inputs.execd: the bridge (metric per window)  │       ▲
 (test server)       │                                ▲                           │       │
                     │ MorletDB collector: waveform ──┴─► MorletDB (bit for bit)  │───────┘ asset=pump-A
                     └────────────────────────────────────────────────────────────┘
```

Everything runs on one machine with Docker. The "machine" is the OPC UA test server of the
[reference collector](../collectors/opcua/README.md): synthetic signals, a 5,120 Hz vibration waveform served in
blocks of 1,024 samples, and speed, load and state as scalar tags that change irregularly.

## Run it

```sh
cd examples/edge
docker compose up -d --build              # Grafana on http://127.0.0.1:3001 (admin / edge-demo-only)
pip install "psycopg[binary]==3.2.10" numpy==2.2.6   # for the check, on the host
python check.py                           # waits for the first minute of data
docker compose down -v                    # removes everything
```

`check.py` prints, for example:

```
1. Telegraf, slow tags: speed 37, load 38, state 11 points, assets ['pump-A']: ok
2. MorletDB collector, waveform: 1 recording(s), 210944 samples at 5120 Hz, identical to the source bit for bit: ok
3. bridge: 40 window metrics handed to Telegraf, missing in InfluxDB 0, differing 0: ok
4. together: highest RMS 0.1567 g in window pump-A.vibration.143399523 [87040, 92160); speed readings within 2 s: 1495.8, 1495.0, 1484.6, 1485.8 rpm: ok
PASS
```

1. Telegraf reads the slow tags as before, with the source timestamp.
2. The MorletDB collector stores the waveform. Every sample equals the server's signal, bit for bit.
3. The bridge publishes one metric per second of waveform (5,120 samples) through Telegraf. In this run, every
   point handed to Telegraf arrived in InfluxDB as the bridge wrote it: the same fields, floats bit for bit. The
   bridge only knows that Telegraf received a point. If Telegraf restarts or its output fails, points it held can
   be lost: delivery beyond Telegraf is best effort. The direct InfluxDB sink records a point only after InfluxDB
   acknowledged it.
4. Both share `asset=pump-A` and one clock. For the loudest window, InfluxDB has the speed readings of the same
   seconds, and the window names the recording and sample interval of its waveform.

The Grafana dashboard shows speed and load above, and vibration RMS and peak per second below, on one time axis.

**Outages.** Stop the machine for longer than the server buffers (64 blocks, 12.8 s):
`docker compose stop machine`, wait 30 s, then `docker compose start machine`.
- The MorletDB collector logs a `gap` with the exact number of missing samples, starts a new recording at the oldest
  block still available, and never fills the gap.
- `follow` registers the new recording with the bridge, and Telegraf reconnects by itself.
- `check.py` passes again, now over two recordings.

CI runs this example, including the outage (`.github/workflows/influxdb-compat.yml`, job `edge-example`).

## What runs

| Service | Role |
|---|---|
| `machine` | OPC UA test server (`examples/collectors/opcua/server.py`) |
| `telegraf` | Telegraf 1.36.4 with [telegraf.conf](telegraf.conf): `inputs.opcua` for the slow tags, `inputs.execd` for the bridge |
| `collector` | MorletDB's reference OPC UA collector: waveform blocks into `public.machine`, contiguous appends that can be retried |
| `follow` | [follow.py](follow.py): installs the bridge and registers each new recording, with the asset taken from its prefix |
| `morletdb`, `influxdb`, `grafana` | MorletDB 0.4.0-beta.10, InfluxDB 2.7.12, Grafana 11.2.2 |

## Taking it to a real machine

- **Your Telegraf.** Keep your configuration and add the `[[inputs.execd]]` block from `telegraf.conf`. If you do not
  want to touch Telegraf at all, the bridge can write to InfluxDB 1.x, 2.x or 3 itself
  ([bridge](../../tools/bridge/README.md#influxdb-directly-1x-2x-3)).
- **The waveform source.** Waveforms rarely come from PLC tags. They come from a vibration or acquisition module that
  delivers blocks with a sample counter, as this test server does. The reference collector reads exactly this test
  server's information model. A real device needs an adapted mapping, the MQTT collector (`morlet-mqtt/1`) or the
  SDK. None of these has been tested against a commercial device.
- **One name per asset.** Use the same asset name in Telegraf's tags (`[inputs.opcua.tags]`) and in MorletDB, so a
  dashboard can filter both the same way. Here the asset is the part of the collector's `--prefix` before the
  first dot: `pump-A.vibration` gives `pump-A`. `follow.py` derives it that way.
- **Older recordings.** The bridge places windows by `start_ns` in the recording's metadata, which the OPC UA
  collector records from this version on. `follow.py` skips, and names, recordings made by an older collector.
- **One clock.** Run NTP or PTP on the edge PC. Telegraf uses the source timestamps. MorletDB places windows by the
  recording's start time (the source timestamp of its first block) and the sample rate.
- **Quality.** Telegraf drops readings whose OPC UA status is not Good (its log shows `StatusUncertain`). The MorletDB
  collector keeps the value and stores the status as context.
- **Security.** The test server runs without OPC UA security, which is only for this local demo. On a plant network,
  use signed and encrypted sessions and keep the demo passwords out.

Status: experimental, one machine, synthetic data.
