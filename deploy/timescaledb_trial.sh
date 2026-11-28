#!/usr/bin/env bash
# Trial of the Debian package next to TimescaleDB: install it with apt (no forced dependencies) into a TimescaleDB
# image, then load both extensions in one database and check that each works and keeps working after a restart.
# Used by the release workflow before the packages are attached; runnable locally:
#
#   deploy/timescaledb_trial.sh PACKAGE.deb TIMESCALEDB_IMAGE [PLATFORM]
#   deploy/timescaledb_trial.sh dist/postgresql-17-pg-morlet_*_amd64.deb timescale/timescaledb-ha:pg17
#
# The TimescaleDB image is only used here, never shipped: MorletDB images do not contain TimescaleDB.
set -euo pipefail
DEB=$1 BASE=$2 PLATFORM=${3:-}
NAME=pg-morlet-timescaledb-trial TAG=pg-morlet-timescaledb-trial:local
WORK=$(mktemp -d)
cleanup() { docker rm -fv "$NAME" >/dev/null 2>&1 || true; rm -rf "$WORK"; }   # -v: also its data volume
trap cleanup EXIT
plat=(); [ -n "$PLATFORM" ] && plat=(--platform "$PLATFORM")

cp "$DEB" "$WORK/pg_morlet.deb"
cat > "$WORK/Dockerfile" <<DOCKERFILE
FROM $BASE
USER root
COPY pg_morlet.deb /tmp/pg_morlet.deb
RUN apt-get install -y --no-install-recommends /tmp/pg_morlet.deb && rm /tmp/pg_morlet.deb
USER postgres
DOCKERFILE
docker build ${plat[@]+"${plat[@]}"} -q -t "$TAG" "$WORK" >/dev/null
docker run -d ${plat[@]+"${plat[@]}"} --name "$NAME" -e POSTGRES_PASSWORD=trial-only "$TAG" >/dev/null

wait_ready() {
  for _ in $(seq 90); do
    if docker exec "$NAME" psql -U postgres -d postgres -Atqc "SELECT 1" >/dev/null 2>&1; then return 0; fi
    sleep 2
  done
  docker logs "$NAME"; return 1
}
sql() { docker exec "$NAME" psql -U postgres -d trial -v ON_ERROR_STOP=1 -Atq "$@"; }
check() {  # name, query, expected
  got=$(sql -c "$2")
  if [ "$got" != "$3" ]; then echo "FAIL $1: got [$got], expected [$3]" >&2; exit 1; fi
  echo "ok   $1"
}

wait_ready
docker exec "$NAME" psql -U postgres -d postgres -Atqc "CREATE DATABASE trial" >/dev/null
sql -c "CREATE EXTENSION IF NOT EXISTS timescaledb" -c "CREATE EXTENSION pg_morlet" >/dev/null
sql -c "SELECT extname || ' ' || extversion FROM pg_extension WHERE extname IN ('timescaledb', 'pg_morlet') ORDER BY 1"
sql -c "SELECT morlet_create_stream_collection('public', 'signals')" \
    -c "SELECT morlet_start_recording('signals', 'pump-A', 1000, 'vibration', 'g', '{\"start_ns\": 0}'::jsonb, extractor => 'none')" \
    -c "SELECT morlet_append_chunk('signals', 'pump-A', 0, ARRAY['-0'::float8, 1.5, 2.25, -4.0])" \
    -c "CREATE TABLE trend (time timestamptz NOT NULL, asset text, rms double precision)" \
    -c "SELECT create_hypertable('trend', by_range('time', INTERVAL '1 day'))" \
    -c "INSERT INTO trend SELECT timestamptz '2026-01-01' + i * INTERVAL '1 hour', 'pump-A', i FROM generate_series(0, 71) i" \
    >/dev/null

run_checks() {
  check "exact read, negative zero kept" \
    "SELECT (morlet_read_interval('signals', 'pump-A', 0, 4)).samples::text" "{-0,1.5,2.25,-4}"
  check "interval statistics" \
    "SELECT s.sample_count || ' ' || s.min || ' ' || s.max FROM morlet_interval_stats('signals', 'pump-A', 0, 4) s" \
    "4 -4 2.25"
  check "hypertable chunks" "SELECT count(*) FROM show_chunks('trend')" "3"
  check "hypertable rows" "SELECT count(*) || ' ' || sum(rms) FROM trend" "72 2556"
}
run_checks
docker restart "$NAME" >/dev/null
wait_ready
echo "== after restart"
run_checks
echo "pg_morlet and TimescaleDB work side by side in one server ($BASE)"
