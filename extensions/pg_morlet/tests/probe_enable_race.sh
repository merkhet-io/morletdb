#!/usr/bin/env bash
# Regression test for enabling probe search while envelopes are being built (two sessions).
#
#   tests/probe_enable_race.sh        (needs the installed extension and pgvector)
#
# Session 1 enables probe search and holds its transaction open; session 2 builds envelopes for new
# samples, which waits for session 1's lock on the envelope table. After session 1 commits and session 2
# finishes, every envelope must have its vector row (probe_backlog = 0). Before the fix, session 2 kept
# the "no probe table" it had looked up before waiting and wrote envelopes without vector rows.
# It runs twice: on the batch path, and with an episode at memory level 1 over the new samples, which makes
# the build go window by window (#722: that path did not look again after waiting).
# It drops and recreates the database morlet_probe_race.
set -euo pipefail
. "$(dirname "$0")/pg_env.sh"  # PG_CONFIG, PG_MAJOR, PORT, BIN
DB=morlet_probe_race
psql() { "$BIN/psql" -h localhost -p "$PORT" -v ON_ERROR_STOP=1 -qAtX "$@"; }

psql -d postgres -c "DROP DATABASE IF EXISTS $DB" -c "CREATE DATABASE $DB"
psql -d "$DB" -c "CREATE EXTENSION pg_morlet" -c "CREATE EXTENSION vector" >/dev/null

FIFO=$(mktemp -u); mkfifo "$FIFO"
trap 'rm -f "$FIFO"' EXIT

race() {  # $1: collection, $2: yes to put an episode at level 1 over part of the new samples
  local c=$1
  psql -d "$DB" >/dev/null <<SQL
SELECT morlet_create_stream_collection('public','$c');
SELECT morlet_enable_envelopes('$c');
SELECT morlet_start_recording('$c','r',100,'HHZ','counts','{}',512,256,'zscore','none');
SELECT morlet_append_chunk('$c','r',0,ARRAY(SELECT round(100*sin(i/7.0))::float8 FROM generate_series(0,16383) i));
SELECT morlet_build_envelopes('$c','r',2048,1024);
SELECT morlet_append_chunk('$c','r',16384,ARRAY(SELECT round(100*sin(i/5.0))::float8 FROM generate_series(0,16383) i));
SQL
  if [ "$2" = yes ]; then
    psql -d "$DB" >/dev/null <<SQL
SELECT morlet_enable_memory('$c');
SELECT morlet_add_episodes('$c','[{"recording_id":"r","start_sample":20480,"end_sample":24576}]');
SELECT * FROM morlet_set_level('$c',morlet_start_memory_run('$c','race','1'),'[{"episode_id":1,"level":1}]');
SQL
  fi
  # Session 1: enable inside an open transaction; commit only when told to.
  ( { echo "BEGIN; SELECT morlet_enable_envelope_probes('$c',2048);"; read -r _ < "$FIFO"; echo "COMMIT;"; } \
    | "$BIN/psql" -h localhost -p "$PORT" -v ON_ERROR_STOP=1 -qAtX -d "$DB" >/dev/null ) &
  local s1=$!
  until [ "$(psql -d "$DB" -c "SELECT count(*) FROM pg_stat_activity WHERE datname='$DB' AND state='idle in transaction'")" = 1 ]; do sleep 0.2; done
  # Session 2: build envelopes for the new samples; it must wait for session 1's lock.
  psql -d "$DB" -c "SELECT morlet_build_envelopes('$c','r',2048,1024)" >/dev/null &
  local s2=$!
  until [ "$(psql -d "$DB" -c "SELECT count(*) FROM pg_stat_activity WHERE datname='$DB' AND wait_event_type='Lock'")" = 1 ]; do sleep 0.2; done
  echo go > "$FIFO"
  wait "$s1"; wait "$s2"

  local backlog built skipped
  backlog=$(psql -d "$DB" -c "SELECT probe_backlog FROM morlet_collection_status('$c') WHERE window_size=2048")
  built=$(psql -d "$DB" -c "SELECT count(*) FROM ${c}_envelopes WHERE window_size=2048 AND start_sample>=16384")
  echo "$c: envelopes built while waiting: $built, probe_backlog: $backlog"
  [ "$built" -gt 0 ] || { echo "FAIL: session 2 built nothing"; exit 1; }
  [ "$backlog" = 0 ] || { echo "FAIL: envelopes without vector rows"; exit 1; }
  if [ "$2" = yes ]; then  # the episode's own window was skipped, so the window-by-window path ran
    skipped=$(psql -d "$DB" -c "SELECT count(*) FROM ${c}_envelopes WHERE window_size=2048 AND start_sample=20480")
    [ "$skipped" = 0 ] || { echo "FAIL: the window inside the level-1 episode was built"; exit 1; }
  fi
}
race race no
race racemem yes
psql -d postgres -c "DROP DATABASE $DB"
echo "probe enable race: ok"
