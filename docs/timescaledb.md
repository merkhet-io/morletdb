# MorletDB next to TimescaleDB

TimescaleDB is a good home for trends, events and relational context. MorletDB is a PostgreSQL extension for the
other part: kilohertz waveforms stored losslessly as recordings, read back bit for bit, with exact time and
provenance. Both are PostgreSQL extensions, so they can share one server and one database, or run on separate
servers. MorletDB images never contain TimescaleDB; you bring your own TimescaleDB installation.

## 1. Try it on your own data first

The trial reads a hypertable read-only, in slices, into a throwaway MorletDB and reports whether every value reads
back bit for bit ([trial kit](../examples/trial/README.md#from-a-postgresql-table-or-a-timescaledb-hypertable)).
Nothing is installed on the TimescaleDB server.

## 2. Same server: install the package next to TimescaleDB

The release publishes Debian packages for PostgreSQL 17, 18 and 19 (amd64 and arm64), built for the PostgreSQL
project's (PGDG) packages, the ones TimescaleDB's apt repository builds on as well.

```sh
# on the TimescaleDB server (Debian or Ubuntu with PGDG PostgreSQL 17), as root
base=https://github.com/merkhet-io/morletdb/releases/download/v0.4.0-beta.10
curl -LO "$base/postgresql-17-pg-morlet_0.4.0.beta.10-1_amd64.deb" -LO "$base/SHA256SUMS"
sha256sum --check --ignore-missing SHA256SUMS      # must print "OK" for the package
apt-get install ./postgresql-17-pg-morlet_0.4.0.beta.10-1_amd64.deb
```

```sql
CREATE EXTENSION pg_morlet;          -- in the database that already has timescaledb; no preload needed
```

pg_morlet needs no `shared_preload_libraries` entry and no restart; TimescaleDB's preload stays as it is.

For Timescale's HA container image (`timescale/timescaledb-ha`), add the package in a derived image:

```dockerfile
FROM timescale/timescaledb-ha:pg17
USER root
COPY postgresql-17-pg-morlet_*_amd64.deb /tmp/
RUN apt-get install -y --no-install-recommends /tmp/postgresql-17-pg-morlet_*_amd64.deb && rm /tmp/*.deb
USER postgres
```

Which systems the package installs on:

| System | Up to 0.4.0-beta.7 | From 0.4.0-beta.8 |
|---|---|---|
| Debian 12 or 13, Ubuntu 24.04 (PGDG PostgreSQL) | yes | yes |
| Ubuntu 22.04, including `timescale/timescaledb-ha:pg17` and `:pg18` | no: the package requires glibc 2.36, although the library needs only 2.35 | yes, trialled in the release workflow next to TimescaleDB |
| `timescale/timescaledb` (Alpine, musl) | no | no: use the HA image, a Debian or Ubuntu server, or a separate MorletDB server |

The release workflow's `timescaledb` job ([trial script](../deploy/timescaledb_trial.sh)) installs each
PostgreSQL 17 and 18 package with apt, with no forced dependencies, into the pinned HA image. It then loads both
extensions in one database, appends and reads a recording (negative zero included), computes interval statistics,
fills a hypertable across three chunks, and repeats the checks after a restart. By hand, the 0.4.0-beta.7 PostgreSQL 17
library loaded and passed the same checks in `timescale/timescaledb-ha:pg17` (TimescaleDB 2.32.1) once its
over-strict glibc requirement was bypassed.

## 3. Separate servers

Run the MorletDB release image (`ghcr.io/merkhet-io/morletdb:<version>`) next to TimescaleDB, which needs nothing
from MorletDB installed. Grafana reads both with its PostgreSQL data source. The metric bridge delivers metrics into
a hypertable on the TimescaleDB server (#654):

```sh
python tools/bridge/cli.py add-sink trends postgres --remote-dsn-env MORLET_SINK_TRENDS_DSN plant.metrics
# once, as the owner of the plant database (CREATE EXTENSION may need a superuser on your server)
OWNER='host=timescale.example dbname=plant user=plant_owner sslmode=verify-full'
psql "$OWNER" -c "CREATE EXTENSION IF NOT EXISTS timescaledb"
MORLET_SINK_TRENDS_DSN="$OWNER" python tools/bridge/cli.py install-target trends   # creates plant.metrics if missing
psql "$OWNER" -c "SELECT create_hypertable('plant.metrics', by_range('time_ns', 86400000000000::bigint))"
psql "$OWNER" -c "GRANT USAGE ON SCHEMA plant TO morlet_bridge" -c "GRANT INSERT, SELECT ON plant.metrics TO morlet_bridge" \
  -c "GRANT CONNECT, TEMPORARY ON DATABASE plant TO morlet_bridge"
# then, as the delivery role
export MORLET_SINK_TRENDS_DSN='host=timescale.example dbname=plant user=morlet_bridge sslmode=verify-full'
python tools/bridge/cli.py run                          # or deliver trends, from a timer
python tools/bridge/cli.py verify trends --limit 10000  # read back the newest 10,000 delivered rows and compare
```

The connection string stays in the environment; only the variable's name is stored. `sslmode=verify-full` checks the
server against the system's trusted CAs; for a private CA add `sslrootcert=/path/to/ca.crt`. Keep the password in
`~/.pgpass` (or a `passfile=` named in the string) rather than in the string itself. Delivery is effectively once:
- The rows go into the hypertable in one transaction.
- Each row is compared with the ledger, floats by their bits.
- The delivery is recorded in MorletDB only after the TimescaleDB commit. After a crash between the two commits,
  the next round finds the same rows and only records them.
- A row that differs on the TimescaleDB side stops delivery and is reported; it is never overwritten.

This is tested in CI against `timescale/timescaledb-ha:pg17` as a separate server: chunks, compression, a simulated
crash and a changed value (`tools/bridge/test_bridge_timescale_remote.py`). One remote table takes the metrics of
one MorletDB database; several MorletDB databases need one table each.

## 4. Metrics in a hypertable

The bridge's metrics table can be a TimescaleDB hypertable on `time_ns`, with compression and continuous
aggregates. This is tested with TimescaleDB 2.32.1, including dump and restore
([bridge](../tools/bridge/README.md), [details](metric-bridge.md#relation-to-timescaledb)).

## Status

MorletDB is in beta (0.4.0-beta.10). The TimescaleDB-specific tests (hypertable target, trial from a hypertable,
package next to TimescaleDB) use TimescaleDB 2.32.1. Questions and reports:
[GitHub issues](https://github.com/merkhet-io/morletdb/issues).
