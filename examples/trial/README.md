# Try MorletDB on your own data: InfluxDB or PostgreSQL

One command on a laptop in your network reads a few minutes of signals from your InfluxDB 1.x, 2.x or 3 (tested
with 3 Core), or from a PostgreSQL table or TimescaleDB hypertable, stores them in a throwaway MorletDB, verifies
every value bit for bit, checks the timestamps at every time anchor and at a sample of points (reporting the largest deviation), and writes a report. Nothing is installed on the
controller or the InfluxDB host, no export is needed, and nothing leaves your network.

## What you need

- A laptop with Docker (Docker Desktop on Windows or macOS, or Docker Engine on Linux) that can reach the InfluxDB.
- Read access only: in **InfluxDB 1.x** a user with `READ` on the database; in **InfluxDB 2.x** a read token for the
  bucket; in **InfluxDB 3** a token with read access to the database; for a **PostgreSQL table or TimescaleDB
  hypertable**, a role with `SELECT` on it and `USAGE` on its schema (see below).
- One measurement with signals sampled at 100 Hz or faster (vibration, current, acoustics), and its time window.
  Start with about 10 minutes.
- About 15 minutes, most of it the first build of the trial container.

## Run it

```sh
git clone https://github.com/merkhet-io/morletdb && cd morletdb/examples/trial

# InfluxDB 1.x: a read-only user (kept in the environment, never on the command line)
export INFLUX_USERNAME=reader INFLUX_PASSWORD='...'
docker compose run --rm trial --influx-url http://192.168.0.10:8086 --influx-db plant \
  --measurement vibration --start 2026-11-28T10:00:00Z --end 2026-11-28T10:10:00Z

# InfluxDB 2.x: a read token
export INFLUX_TOKEN='...'
docker compose run --rm trial --influx-url http://192.168.0.10:8086 --influx-org plant --influx-bucket machines \
  --measurement vibration --start 2026-11-28T10:00:00Z --end 2026-11-28T10:10:00Z

# InfluxDB 3 (Core or Enterprise, port 8181 by default): a token with read access to the database
export INFLUX_TOKEN='...'
docker compose run --rm trial --influx-url http://192.168.0.10:8181 --influx-db plant \
  --measurement vibration --start 2026-11-28T10:00:00Z --end 2026-11-28T10:10:00Z
```

Times are UTC. Use your InfluxDB's address; for one running on the laptop itself, `http://host.docker.internal:8086`.
**Plain `http://` sends the password or token and the data unencrypted:** use it only on a trusted local network,
otherwise `https://`. Credentials can also go in a `.env` file next to `compose.yaml` (it is ignored by Git).
On **Linux**, run `export TRIAL_UID=$(id -u) TRIAL_GID=$(id -g)` first, so the report folder stays writable.
Already have a line-protocol export? Put it in `input/` and run `docker compose run --rm trial /input/export.lp`.

### From a PostgreSQL table or a TimescaleDB hypertable

The same kit reads signals that already live in PostgreSQL. A role with `SELECT` on the table and `USAGE` on its
schema is enough; the session is read-only. Narrow tables (`time, sensor_id, value`) and wide ones
(`time, device, ax, ay, az`) both work. Ask for an encrypted connection (`sslmode=require`, or `verify-full` with
the server's CA) unless the database is on a trusted local network:

```sh
export MORLET_SOURCE_DSN='host=192.168.0.20 dbname=plant user=reader password=... sslmode=require'
docker compose run --rm trial --pg-table public.vibration --time-column time \
  --value-columns value --series-columns sensor_id \
  --start 2026-11-28T10:00:00Z --end 2026-11-28T10:10:00Z
```

- **Time:** `timestamptz` and `timestamp` (read as UTC) at their real resolution of 1 µs, or an integer time column
  in the unit given by `--time-unit` (default `ns`).
- **Values:** `double precision`, `real` and integer columns, exactly (integers up to 2^53). `numeric`, text and
  booleans are left out, and a series with a NaN or infinity is left out whole; so is a series the importer cannot
  store exactly (values beyond ±1e9, fewer than two points, a span of more than about 104 days, slower than
  `--min-rate`). A series is left out whole too when any of its `--series-columns` values is NULL or empty: line
  protocol cannot tell NULL from `''`, so the two would merge into one series. The report lists each with its
  reason.
- Reading works in slices (`--slice-s`, `--pause-s`). Beyond `--max-points` the run stops with an error and imports
  nothing; shorten the window or raise the limit.
- Without `MORLET_SOURCE_DSN` the source connection uses the usual `PG*` environment variables.

When you are done:

```sh
docker compose down -v        # removes the trial database and everything in it
```

## What happens on your InfluxDB

Only read queries: one `SHOW FIELD KEYS` (1.x) and then one query per 60 seconds of data, with half a second's
pause between queries (`--slice-s`, `--pause-s` change both). Beyond 10 million values (`--max-points`) the run
stops with an error and keeps nothing; choose a shorter window or raise the limit. On a busy controller, choose a
shorter window or a longer pause.

## What you get

`morlet-trial-report/report.md` (and `report.json`):

- which series became recordings, and which were left out and why (slow trends, booleans, strings, ...);
- **bit-exact:** every value read back from MorletDB compared with what InfluxDB returned;
- **time:** MorletDB's time of the samples against the original timestamps, at every time anchor and at a sample
  of up to 2,000 points per recording;
- storage per sample and import time on this laptop.

`source.lp` is the data that was read (line protocol) and `source.json` where it came from (without credentials).
The report contains series names and numbers, no samples; if you share it with us, check the names first.
`source.lp` contains your data: keep it.

This is a trial of your data on your laptop, not a benchmark. Questions:
[GitHub issues](https://github.com/merkhet-io/morletdb/issues).
