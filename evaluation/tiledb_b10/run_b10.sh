#!/bin/bash
# B10 run (PROTOCOL.md): every stage in order, each system alone in its own container with --cpus 8 --memory 16g.
#   evaluation/tiledb_b10/run_b10.sh STAGE_DIR [FROM_STEP]
# Results go to evaluation/tiledb_b10/results/. A stage does not start while the host load average is above 2.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
STAGE=$1
FROM=${2:-1}
RES=$HERE/results
mkdir -p "$RES"
LIMITS=(--cpus 8 --memory 16g)
PW=$(openssl rand -hex 16)
export PGPASSWORD=$PW

log() { echo "$(date -u +%FT%TZ) $*" | tee -a "$RES/run.log"; }
calm() {   # PROTOCOL.md: no timed stage starts with a host load average above 2
  while :; do l=$(sysctl -n vm.loadavg | awk '{print $2}'); awk -v l="$l" 'BEGIN{exit !(l<2)}' && break
    log "host load $l > 2, waiting"; sleep 60; done
  log "host load $(sysctl -n vm.loadavg)"; }
client() { calm; docker run --rm --name b10-client --network b10net "${LIMITS[@]}" -e PGPASSWORD -e B10_DSN="host=b10-morletdb user=morlet dbname=morlet" \
  -v "$STAGE":/stage:ro -v "$RES":/results -v "$HERE":/b10:ro -v b10-work:/work b10-harness python "$@" 2>&1 | tee -a "$RES/run.log"; }
harness() { calm; docker run --rm --name b10-harness "${LIMITS[@]}" \
  -v "$STAGE":/stage:ro -v "$RES":/results -v "$HERE":/b10:ro -v b10-work:/work b10-harness python "$@" 2>&1 | tee -a "$RES/run.log"; }
server_start() {
  docker network inspect b10net >/dev/null 2>&1 || docker network create b10net >/dev/null
  docker rm -f b10-morletdb >/dev/null 2>&1 || true
  docker run -d --name b10-morletdb --network b10net "${LIMITS[@]}" -e POSTGRES_USER=morlet -e POSTGRES_PASSWORD="$PW" \
    -e POSTGRES_DB=morlet -v b10-pg:/var/lib/postgresql b10-morletdb:0.4.0-beta.10 >/dev/null
  until docker exec b10-morletdb pg_isready -U morlet -d morlet >/dev/null 2>&1; do sleep 1; done
  sleep 5   # the entrypoint restarts the server once after initdb
  until docker exec b10-morletdb pg_isready -U morlet -d morlet >/dev/null 2>&1; do sleep 1; done
  docker exec b10-morletdb psql -U morlet -d morlet -c "ALTER ROLE morlet PASSWORD '$PW'" >/dev/null; }
server_stop() { docker stop -t 120 b10-morletdb >/dev/null 2>&1 || true; }
step() { [ "$1" -ge "$FROM" ]; }

log "B10 run from step $FROM, commit $(git -C "$HERE" rev-parse --short HEAD)"
docker image inspect b10-harness --format '{{.Id}}' | tee -a "$RES/run.log"
docker run --rm b10-harness cat /opt/pip-freeze.txt > "$RES/pip-freeze.txt"
if step 1; then docker rm -f b10-morletdb >/dev/null 2>&1 || true; docker volume rm b10-pg b10-work >/dev/null 2>&1 || true; fi
server_start
if step 1; then log "1 setup and Set A"; client msrv.py setup; client msrv.py load-a; client msrv.py storage a; client msrv.py reads-a; fi
n=2
for t in t0 t1 t2; do
  if step $n; then log "$n Set B $t: load, search, export"; client msrv.py load-b $t; client msrv.py ranks
    client msrv.py search $t; client retr.py export $t; fi
  n=$((n+1))
done
if step 5; then log "5 Set B storage, gate 1, R6"; client msrv.py storage b_t2; client msrv.py gate-b; client msrv.py r6; fi
server_stop
for t in t0 t1 t2; do
  if step 6; then log "6 T-exact $t"; harness retr.py exact $t; fi
  if step 7; then log "7 T-ann $t"; harness retr.py ann $t; fi
done
if step 8; then log "8 M-emb"; harness memb.py load; harness memb.py reads; harness memb.py storage; fi
# one process per TDB-f member (deviation D4): memory held across members in one process grew until the
# container was killed, and late members ran slower than the same work in a fresh process
if step 9; then log "9 TDB-f Set A"; for i in $(seq 0 29); do harness tdb.py f a $i $((i+1)); done; fi
if step 10; then log "10 TDB-f Set B"; for i in $(seq 0 29); do harness tdb.py f b $i $((i+1)); done; fi
if step 11; then log "11 TDB-i"; harness tdb.py i; fi
cp "$HERE/docker/harness/vendor/tvs-build.log" "$RES/" 2>/dev/null || true
log "B10 run done"
