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
base=https://github.com/merkhet-io/morletdb/releases/download/v0.4.0-beta.7
curl -LO "$base/postgresql-17-pg-morlet_0.4.0.beta.7-1_amd64.deb" -LO "$base/SHA256SUMS"
sha256sum --check --ignore-missing SHA256SUMS      # must print "OK" for the package
apt-get install ./postgresql-17-pg-morlet_0.4.0.beta.7-1_amd64.deb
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

| System | 0.4.0-beta.7 | From the next release |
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

Run the MorletDB release image (`ghcr.io/merkhet-io/morletdb:<version>`) next to TimescaleDB. Grafana reads both
with its PostgreSQL data source. The metric bridge's PostgreSQL sink writes to a table in the MorletDB database
itself, exactly once. Writing metrics straight into a hypertable on a different server is not supported yet:
there, put the bridge's metrics table in the same server, or read it from TimescaleDB with `postgres_fdw`.

## 4. Metrics in a hypertable

The bridge's metrics table can be a TimescaleDB hypertable on `time_ns`, with compression and continuous
aggregates. This is tested with TimescaleDB 2.32.1, including dump and restore
([bridge](../tools/bridge/README.md), [details](metric-bridge.md#relation-to-timescaledb)).

## Status

MorletDB is in beta (0.4.0-beta.7). The TimescaleDB-specific tests (hypertable target, trial from a hypertable,
package next to TimescaleDB) use TimescaleDB 2.32.1. Questions and reports:
[GitHub issues](https://github.com/merkhet-io/morletdb/issues).
