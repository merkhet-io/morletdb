# MorletDB metric bridge (experimental)

Publishes metrics computed from exact waveform intervals, with provenance, to a PostgreSQL table (or TimescaleDB
hypertable), directly to InfluxDB 1.x, 2.x or 3 over HTTP, or as line protocol for Telegraf. Design and guarantees: [docs/metric-bridge.md](../../docs/metric-bridge.md), #639.

Requires pg_morlet SQL 0.3.18 or later (0.4.0-beta.7) for interpretation revisions, Python 3.10+ and `psycopg` 3.2
(`pip install -r requirements.txt`). The database comes from the libpq environment (`PGHOST`, `PGDATABASE`, …)
or `--dsn`.

## Quick start

```sh
python tools/bridge/cli.py install                                  # creates schema morlet_bridge
python tools/bridge/cli.py register public.signals pump-A-2026-11-28 pump-A vib-x --window-samples 4096
python tools/bridge/cli.py drain 1                                  # publish complete windows
python tools/bridge/cli.py add-sink dashboard postgres              # target: morlet_bridge.metrics
python tools/bridge/cli.py deliver dashboard                        # exactly once
python tools/bridge/cli.py status --sink dashboard
```

Grant dashboard readers only what they need:

```sql
GRANT USAGE ON SCHEMA morlet_bridge TO grafana_reader;
GRANT SELECT ON morlet_bridge.metrics TO grafana_reader;
```

The target may be a TimescaleDB hypertable (bring your own TimescaleDB; it is not part of MorletDB images). Its key
includes `time_ns` for this. Tested with TimescaleDB 2.32.1, including compression, a continuous aggregate and dump
and restore (`test_bridge_timescale.py`, [details](../../docs/metric-bridge.md#relation-to-timescaledb)):

```sql
SELECT create_hypertable('morlet_bridge.metrics', by_range('time_ns', 86400000000000::bigint), migrate_data => true);
-- continuous aggregates on an integer time column need a "now" in the same unit
CREATE FUNCTION morlet_bridge.now_ns() RETURNS bigint LANGUAGE sql STABLE
  AS $$ SELECT (extract(epoch FROM now()) * 1e9)::bigint $$;
SELECT set_integer_now_func('morlet_bridge.metrics', 'morlet_bridge.now_ns');
```

The hypertable tests need a server with both extensions; `timescale/Dockerfile` builds a local, unpublished test
image from the MorletDB release image and Timescale's apt repository:

```sh
docker build -t morlet-bridge-timescale-test tools/bridge/timescale
docker run -d --name morlet-bridge-ts -e POSTGRES_PASSWORD=... -p 127.0.0.1:28933:5432 morlet-bridge-timescale-test
export PGPASSWORD=...                   # the POSTGRES_PASSWORD given to the container
MORLET_BRIDGE_TIMESCALE_DSN='host=127.0.0.1 port=28933 user=postgres dbname=postgres' \
  MORLET_PG_BIN=/usr/lib/postgresql/17/bin python -m unittest tools/bridge/test_bridge_timescale.py
```

## PostgreSQL or TimescaleDB on another server

```sh
python tools/bridge/cli.py add-sink trends postgres --remote-dsn-env MORLET_SINK_TRENDS_DSN plant.metrics
# once, as a role allowed to create the schema and table (or create the table yourself)
MORLET_SINK_TRENDS_DSN='host=timescale.example dbname=plant user=plant_owner sslmode=verify-full' \
  python tools/bridge/cli.py install-target trends    # creates plant.metrics with the metrics columns and key
# from then on as the delivery role
export MORLET_SINK_TRENDS_DSN='host=timescale.example dbname=plant user=morlet_bridge sslmode=verify-full'
python tools/bridge/cli.py deliver trends             # effectively once; compares every row with the ledger
python tools/bridge/cli.py verify trends              # reads back the newest 1000 delivered rows (--limit N)
```

Only the variable's name is stored in the sinks table. The target needs the columns of `morlet_bridge.metrics` and a
unique key on `(time_ns, ledger_id)`; `install-target` creates it if missing, and it may then be turned into a
TimescaleDB hypertable on `time_ns`. The delivery role needs only `CONNECT` and `TEMPORARY` on the database, `USAGE`
on the target's schema, and `INSERT` and `SELECT` on the table (tested); it needs no `CREATE`. `sslmode=verify-full`
checks the server against the system's trusted CAs; for a private CA add `sslrootcert=/path/to/ca.crt`. Details:
[docs/timescaledb.md](../../docs/timescaledb.md#3-separate-servers).

## InfluxDB directly (1.x, 2.x, 3)

No Telegraf needed. The bridge asks `/ping` for the version and writes to that version's endpoint (`/write`,
`/api/v2/write` or `/api/v3/write_lp`, nanosecond precision). A batch counts as delivered only after InfluxDB
acknowledged it. Credentials come from the environment, never from the sinks table or the command line:
`INFLUX_TOKEN` (sent as `Bearer` to 3 and as `Token` to 2.x and 1.x), or `INFLUX_USERNAME` and `INFLUX_PASSWORD`
(1.x only). Plain `http://` sends them and the metrics unencrypted: use it only on a trusted local network, and
`https://` otherwise. Several MorletDB databases writing to one measurement must be told apart with a fixed tag
(`--tag site=plant-a`), as for line sinks.

```sh
python tools/bridge/cli.py add-sink trends influx --url http://influxdb:8086 --db plant --measurement vibration # 1.x
python tools/bridge/cli.py add-sink trends influx --url http://influxdb:8086 --org plant --bucket machines \
  --measurement vibration                                                                                   # 2.x
python tools/bridge/cli.py add-sink trends influx --url http://influxdb:8181 --db plant --measurement vibration # 3
python tools/bridge/cli.py deliver trends
python tools/bridge/cli.py verify trends --limit 1000   # read back the newest 1000 points, compare with the ledger
```

`verify` reads the points back with the trial's exact readers (InfluxQL for 1.x, Flux for 2.x, SQL for 3) and
compares each with the point the bridge writes for its ledger row: the same set of fields (an extra or missing field
counts as a difference), floats bit for bit. It exits 1 if a point is missing or differs. It needs read access to
the measurement; other series in the same time range are read too, up to 10 million values.

To run the bridge as a service next to InfluxDB or TimescaleDB, `run` publishes new windows of every source and
delivers to every PostgreSQL and InfluxDB sink, every 10 seconds by default; a failing sink is logged and retried
on the next round. The image needs only the bridge and its exact readers:

```sh
docker build -f tools/bridge/Dockerfile -t morlet-bridge .          # from the repository root
docker run -d --name morlet-bridge -e PGHOST=... -e PGUSER=... -e PGPASSWORD=... -e PGDATABASE=... \
  -e INFLUX_TOKEN=... morlet-bridge run --interval 10
```

Tested against InfluxDB 1.8.10, 2.7.12 and 3 Core 3.12.3 (`test_bridge_influx_live.py`, which writes to the servers
given; use disposable local containers). Put the server URLs, with their test credentials, in a protected file
rather than on the command line; the URL forms are in the test's docstring:

```sh
set -a; . ./influx-test.env; set +a   # MORLET_BRIDGE_TEST_DSN and MORLET_TEST_INFLUX1/2/3, chmod 600
python -m unittest tools/bridge/test_bridge_influx_live.py
```

## Telegraf

```sh
python tools/bridge/cli.py add-sink telegraf line --measurement vibration
```

Then let Telegraf run the bridge as an `execd` input. At each interval Telegraf writes a newline, and the bridge
publishes new windows and answers with the pending points. See [telegraf.conf](telegraf.conf):

```toml
[[inputs.execd]]
  command = ["python3", "/opt/morletdb/tools/bridge/cli.py", "telegraf", "telegraf", "--drain-all"]
  signal = "STDIN"
  data_format = "influx"
  environment = ["PGHOST=localhost", "PGDATABASE=plant", "PGUSER=morlet_bridge"]
```

The bridge hands each point to Telegraf at least once. Telegraf does not acknowledge receipt to an input and
buffers in memory, so delivery beyond that handoff, to Telegraf's outputs, is best effort. It is tested end to end with
Telegraf 1.36.4 and InfluxDB 2.7.12 in [examples/influxdb](../../examples/influxdb/README.md), which also shows the
Telegraf image with Python 3 and psycopg: Telegraf itself needs neither, but the bridge command its `execd` input
starts runs in Telegraf's container and does. The ledger keeps every point; `status --sink telegraf`
shows what was handed over.

Atomic append and publication from Python, on one connection:

```python
import psycopg
from morlet_bridge import Bridge            # tools/bridge on PYTHONPATH

WINDOW = 4096                               # must equal the registered window_samples
with psycopg.connect(autocommit=True) as conn:
    b = Bridge(conn)
    with b.transaction():
        source_id = b.register("public.signals", rid, "pump-A", "vib-x", WINDOW)   # idempotent
    with b.transaction():
        conn.execute("SELECT morlet_append_chunk('signals', %s, %s, %s::float8[])", (rid, offset, values))
        b.publish(source_id, offset, offset + WINDOW)   # offset: a multiple of WINDOW; values: WINDOW samples
```

## Tests

The remote PostgreSQL sink runs against a second database in `test_bridge.py` and against a separate TimescaleDB
server in `test_bridge_timescale_remote.py` (`MORLET_BRIDGE_REMOTE_TIMESCALE_DSN`; see its docstring).

```sh
python -m unittest discover -s tools/bridge                         # line protocol only
MORLET_BRIDGE_TEST_DSN='host=localhost port=28817 dbname=postgres' python -m unittest discover -s tools/bridge
```

The database tests create and drop their own databases and roles.
