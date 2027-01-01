#!/bin/bash
# E737 driver on the edge reference box (PROTOCOL.md). Usage:
#   e737.sh setup INPUT.bin TAG      load INPUT once with the base image, keep a snapshot of the data directory
#   e737.sh run TAG BLOCKS           A-B-B-A passes (base, new, new, base) x BLOCKS on that snapshot
# Images: morletdb:e737-base and morletdb:e737-new. Everything stays under ~/e737; records in ~/e737/out-TAG.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=~/e737
NAME=e737db
PSQL=(docker exec -i $NAME psql -U postgres -v ON_ERROR_STOP=1 -qAtX)
mkdir -p $ROOT

log() { echo "$(date -Is) $*" | tee -a "$OUT/run.log" >&2; }
temp() { vcgencmd measure_temp | grep -oE '[0-9]+\.[0-9]'; }
thr() { vcgencmd get_throttled | cut -d= -f2; }
state() { printf '{"t":"%s","temp_c":%s,"throttled":"%s","load":"%s"}' "$(date -Is)" "$(temp)" "$(thr)" "$(cut -d' ' -f1-3 /proc/loadavg)"; }
cool() {  # wait for <= 50.0 C, at most 30 min (PROTOCOL.md 3.4)
  for _ in $(seq 1 180); do awk "BEGIN{exit !($(temp) <= 50.0)}" && return 0; sleep 10; done
  log "WARN not cooled to 50.0 C after 30 min"
}
# Root helper in the image for files owned by the container's postgres user.
as_root() { docker run --rm --network none -v $ROOT:/e737 --entrypoint sh morletdb:e737-base -c "$1"; }
start_db() {  # $1 image
  docker run -d --name $NAME --network none --cpus 1 --memory 512m -e POSTGRES_PASSWORD=e737 \
    -v $ROOT/run:/var/lib/postgresql "$1" > /dev/null
  for _ in $(seq 1 300); do
    if docker logs $NAME 2>&1 | grep -q 'database system is ready to accept connections' \
       && "${PSQL[@]}" -c 'SELECT 1' > /dev/null 2>&1; then
      # The first start runs initdb and a temporary server; wait for the final one.
      if [ -z "${2:-}" ] || docker logs $NAME 2>&1 | grep -q 'init process complete'; then return 0; fi
    fi
    sleep 2
  done
  echo "database did not start" >&2; docker logs $NAME >&2; exit 1
}
stop_db() { docker stop -t 120 $NAME > /dev/null; docker rm $NAME > /dev/null; }

setup() {
  local input=$1 tag=$2
  OUT=$ROOT/out-$tag; mkdir -p "$OUT"
  [ -e $ROOT/run ] && { echo "$ROOT/run exists" >&2; exit 1; }
  mkdir -p $ROOT/run
  log "setup $tag from $input ($(sha256sum "$input" | cut -c1-16)), $(state)"
  start_db morletdb:e737-base init
  "${PSQL[@]}" <<'SQL'
CREATE EXTENSION pg_morlet;
SELECT morlet_create_stream_collection('public', 'e737');
SELECT morlet_enable_envelopes('public.e737');
SELECT morlet_start_recording('public.e737', 'rec', 64000, 'vibration_1', 'raw',
  '{"source": "B3 benchmark channel vibration_1, as built for B6/B9"}');
CREATE UNLOGGED TABLE e737_stage (s bigint PRIMARY KEY, x float8[] NOT NULL);
SQL
  python3 "$HERE/load.py" "$input" | "${PSQL[@]}" -c '\copy e737_stage FROM STDIN'
  "${PSQL[@]}" <<'SQL'
DO $$ DECLARE r record; BEGIN
  FOR r IN SELECT s, x FROM e737_stage ORDER BY s LOOP
    PERFORM morlet_append_chunk('public.e737', 'rec', r.s, r.x);
  END LOOP;
END $$;
DROP TABLE e737_stage;
VACUUM (ANALYZE) public.e737_chunks;
CHECKPOINT;
SQL
  local end; end=$("${PSQL[@]}" -c "SELECT checkpoint->>'end' FROM public.e737 WHERE recording_id = 'rec'")
  log "loaded: end=$end samples; chunks=$("${PSQL[@]}" -c 'SELECT count(*) FROM public.e737_chunks')"
  stop_db
  as_root "cd /e737 && tar -cf snap-$tag.tar run && rm -rf run"
  log "snapshot $ROOT/snap-$tag.tar ($(du -h $ROOT/snap-$tag.tar | cut -f1))"
}

timed() {  # one build in one session; prints one JSON object
  "${PSQL[@]}" <<'SQL'
CREATE TEMP TABLE t0 AS SELECT clock_timestamp() AS t,
  string_to_array(pg_read_file('/proc/self/stat'), ' ') AS st,
  (SELECT wal_bytes FROM pg_stat_wal) AS wal,
  (SELECT num_timed + num_requested FROM pg_stat_checkpointer) AS ck;
DO $$ DECLARE n bigint; BEGIN
  LOOP
    n := morlet_build_envelopes('public.e737', 'rec', 4096, 2048, 64);
    COMMIT;
    EXIT WHEN n = 0;
  END LOOP;
END $$;
WITH t1 AS (SELECT clock_timestamp() AS t, string_to_array(pg_read_file('/proc/self/stat'), ' ') AS st,
  (SELECT wal_bytes FROM pg_stat_wal) AS wal, (SELECT num_timed + num_requested FROM pg_stat_checkpointer) AS ck)
SELECT json_build_object(
  'wall_s', extract(epoch FROM t1.t - t0.t),
  'backend_cpu_s', ((t1.st[14]::bigint + t1.st[15]::bigint) - (t0.st[14]::bigint + t0.st[15]::bigint)) / 100.0,
  'wal_bytes', t1.wal - t0.wal,
  'checkpoints', t1.ck - t0.ck,
  'windows', (SELECT count(*) FROM public.e737_envelopes WHERE recording_id = 'rec' AND window_size = 4096),
  'sha256', (SELECT encode(sha256(string_agg(int8send(start_sample) || envelope, ''::bytea ORDER BY start_sample)), 'hex')
             FROM public.e737_envelopes WHERE recording_id = 'rec' AND window_size = 4096),
  'representation', morlet_envelope_version(),
  'extversion', (SELECT extversion FROM pg_extension WHERE extname = 'pg_morlet'))
FROM t0, t1;
SQL
}

run() {
  local tag=$1 blocks=$2
  OUT=$ROOT/out-$tag; mkdir -p "$OUT"
  [ -e $ROOT/run ] && { echo "$ROOT/run exists" >&2; exit 1; }
  for img in base new; do
    echo "{\"image\":\"morletdb:e737-$img\",\"id\":\"$(docker image inspect morletdb:e737-$img --format '{{.Id}}')\",\"rev\":\"$(docker image inspect morletdb:e737-$img --format '{{index .Config.Labels "e737.rev"}}')\",\"so_sha256\":\"$(docker run --rm --network none --entrypoint sh morletdb:e737-$img -c 'sha256sum /usr/lib/postgresql/*/lib/pg_morlet.so' | cut -c1-64)\"}" >> "$OUT/images.jsonl"
  done
  local pass=0
  for blk in $(seq 1 "$blocks"); do
    for arm in base new new base; do
      pass=$((pass + 1))
      as_root "cd /e737 && tar -xf snap-$tag.tar"
      start_db morletdb:e737-$arm
      "${PSQL[@]}" -c 'SELECT sum(length(encoded)) FROM public.e737_chunks' > /dev/null  # warm the page cache
      "${PSQL[@]}" -c 'SELECT sum(length(encoded)) FROM public.e737_chunks' > /dev/null
      cool
      local before after res; before=$(state)
      res=$(timed)
      after=$(state)
      echo "{\"pass\":$pass,\"block\":$blk,\"arm\":\"$arm\",\"before\":$before,\"after\":$after,\"result\":$res}" >> "$OUT/passes.jsonl"
      log "pass $pass block $blk $arm: $res"
      stop_db
      as_root "rm -rf /e737/run"
    done
  done
  log "done $(state)"; touch "$OUT/DONE"
}

case "${1:-}" in
  setup) setup "$2" "$3" ;;
  run) run "$2" "$3" ;;
  *) echo "usage: $0 setup INPUT TAG | run TAG BLOCKS" >&2; exit 2 ;;
esac
