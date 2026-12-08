#!/usr/bin/env bash
# Regression test: triggered captures (#688) under morlet_enable_row_security, with captures enabled before and
# after row security. Non-owner tenant roles append captures through the functions; another tenant sees none of
# their series, setups or capture rows by direct SELECT or through the read functions, cannot write a capture row or
# a series in another role's name by direct INSERT, cannot append to or claim another tenant's series, and can reuse
# a setup another tenant stored (same fingerprint) without seeing it. Each statement runs in its own transaction.
#
#   tests/capture_rls.sh        (needs the installed extension)
#
# It drops and recreates the database morlet_capture_rls and the roles morlet_caprls_a and morlet_caprls_v.
set -euo pipefail
. "$(dirname "$0")/pg_env.sh"  # PG_CONFIG, PG_MAJOR, PORT, BIN
DB=morlet_capture_rls
psql() { "$BIN/psql" -h localhost -p "$PORT" -v ON_ERROR_STOP=1 -qAtX "$@"; }

fail=0
as() { local role=$1; shift; psql -d "$DB" -c "SET ROLE $role" -c "$1" 2>&1 || true; }
expect() {  # expect NAME PATTERN OUTPUT
  if grep -q -- "$2" <<<"$3"; then echo "ok   $1"; else echo "FAIL $1: expected /$2/, got: $3"; fail=1; fi
}
SETUP='{"roles":{"x":{"rate_hz":"1000","buffer_samples":4,"pretrigger_samples":1}}}'
append() {  # append SERIES SEQ TENANT: one complete capture with the shared setup
  echo "SELECT morlet_append_capture('sig','$1','boot',$2,1767225600000000000+$2,NULL,'daq',1,'$SETUP',ARRAY['x'],
    ARRAY[morlet_float8_le_bytes(ARRAY[1,2,3,$2]::float8[])],true,'{\"tenant\":\"$3\"}')"
}

for order in before after; do
  echo "== captures enabled $order row security"
  psql -d postgres -c "DROP DATABASE IF EXISTS $DB" -c "CREATE DATABASE $DB" \
    -c "DROP ROLE IF EXISTS morlet_caprls_a" -c "DROP ROLE IF EXISTS morlet_caprls_v" \
    -c "CREATE ROLE morlet_caprls_a" -c "CREATE ROLE morlet_caprls_v"
  before=""; after=""
  if [ "$order" = before ]; then before="SELECT morlet_enable_captures('sig');"; else after="SELECT morlet_enable_captures('sig');"; fi
  psql -d "$DB" >/dev/null <<SQL
SET client_min_messages=warning;
CREATE EXTENSION pg_morlet;
SELECT morlet_create_stream_collection('public','sig');
SELECT morlet_enable_acquisitions('sig');
$before
ALTER TABLE sig ENABLE ROW LEVEL SECURITY;
CREATE POLICY tenant_a ON sig TO morlet_caprls_a USING (metadata->>'tenant'='a');
CREATE POLICY tenant_v ON sig TO morlet_caprls_v USING (metadata->>'tenant'='v');
SELECT morlet_enable_row_security('sig');
$after
GRANT USAGE ON SCHEMA public TO morlet_caprls_a, morlet_caprls_v;
GRANT SELECT,INSERT,UPDATE ON sig, sig_chunks, sig_segments, sig_acq, sig_acq_channels,
  sig_capture_series, sig_capture_setups, sig_captures, sig_cap_indicators TO morlet_caprls_a, morlet_caprls_v;
SQL
  expect "$order: the four capture tables follow row security" '^4$' "$(psql -d "$DB" -c "SELECT count(*) FROM pg_policy p
    JOIN pg_class c ON c.oid=p.polrelid WHERE p.polname='morlet_follows_recording' AND c.relrowsecurity
      AND c.relname IN ('sig_capture_series','sig_capture_setups','sig_captures','sig_cap_indicators')")"

  # Tenant v stores a capture as a non-owner.
  expect "$order: v creates its series" '^t$' "$(as morlet_caprls_v "SELECT morlet_create_capture_series('sig','v-axis','M','triggered','{\"serial\":\"V1\"}')")"
  expect "$order: v appends a capture" '^t$' "$(as morlet_caprls_v "$(append v-axis 1 v)")"
  expect "$order: v's identical retry" '^f$' "$(as morlet_caprls_v "$(append v-axis 1 v)")"
  expect "$order: v sees its series, setup and capture" '^1/1/1$' "$(as morlet_caprls_v "SELECT (SELECT count(*) FROM sig_capture_series)||'/'||(SELECT count(*) FROM sig_capture_setups)||'/'||(SELECT count(*) FROM sig_captures)")"
  vacq=$(psql -d "$DB" -c "SELECT acquisition_id FROM sig_captures WHERE series_id='v-axis'")
  # Comparing fills v's indicator cache (#699), which follows v's recording.
  expect "$order: v compares its capture" '^4$' "$(as morlet_caprls_v "SELECT count(*) FROM morlet_compare_capture('sig','$vacq')")"
  expect "$order: v's indicators are cached" '^1$' "$(as morlet_caprls_v "SELECT count(*) FROM sig_cap_indicators")"
  vrec=$(psql -d "$DB" -c "SELECT recording_id FROM sig_cap_indicators")

  # Tenant a sees none of it, directly or through the functions.
  expect "$order: hidden from a (direct SELECT)" '^0/0/0$' "$(as morlet_caprls_a "SELECT (SELECT count(*) FROM sig_capture_series)||'/'||(SELECT count(*) FROM sig_capture_setups)||'/'||(SELECT count(*) FROM sig_captures)")"
  expect "$order: hidden from a (list)" '^0$' "$(as morlet_caprls_a "SELECT count(*) FROM morlet_list_captures('sig','v-axis',0,9223372036854775807)")"
  expect "$order: hidden from a (gaps)" '^0$' "$(as morlet_caprls_a "SELECT count(*) FROM morlet_capture_gaps('sig','v-axis',0,9223372036854775807)")"
  expect "$order: hidden from a (compare)" 'does not exist or is not visible' "$(as morlet_caprls_a "SELECT * FROM morlet_compare_capture('sig','$vacq')")"
  expect "$order: v's cached indicators are hidden from a" '^0$' "$(as morlet_caprls_a "SELECT count(*) FROM sig_cap_indicators")"
  expect "$order: a cannot plant indicators for v's recording (INSERT)" 'violates row-level security policy for table "sig_cap_indicators"' \
    "$(as morlet_caprls_a "INSERT INTO sig_cap_indicators(recording_id,bands,version,end_sample,indicators) VALUES ('$vrec','{}','v1',99,'{1}')")"
  expect "$order: a cannot append to v's series" 'does not exist or is not visible' "$(as morlet_caprls_a "$(append v-axis 2 a)")"
  expect "$order: a cannot claim v's series" 'already exists and is not visible' "$(as morlet_caprls_a "SELECT morlet_create_capture_series('sig','v-axis','M','triggered')")"
  expect "$order: a cannot write a capture row for v's acquisition (INSERT)" 'violates row-level security policy for table "sig_captures"' \
    "$(as morlet_caprls_a "INSERT INTO sig_captures(acquisition_id,series_id,epoch,seq,fingerprint,trigger_utc_ns,clock_source,trigger_sample,reference_role,complete)
      SELECT '$vacq','v-axis','other',1,morlet_capture_fingerprint('$SETUP'),0,'daq',1,'x',true")"
  expect "$order: a cannot create a series in v's name (INSERT)" 'violates row-level security policy for table "sig_capture_series"' \
    "$(as morlet_caprls_a "INSERT INTO sig_capture_series(series_id,machine,kind,created_by) VALUES ('fake','M','triggered','morlet_caprls_v')")"
  expect "$order: a cannot change v's series (UPDATE)" '^0$' "$(as morlet_caprls_a "WITH u AS (UPDATE sig_capture_series SET machine='X' WHERE series_id='v-axis' RETURNING 1) SELECT count(*) FROM u")"
  # Recordings must pass the collection's own policies: without the tenant key, a's append is refused and leaves nothing.
  expect "$order: a series of a's own" '^t$' "$(as morlet_caprls_a "SELECT morlet_create_capture_series('sig','a-axis','M','triggered')")"
  expect "$order: recordings follow the collection's policy" 'violates row-level security policy for table "sig"' "$(as morlet_caprls_a "$(append a-axis 1 v)")"
  # The same setup as v's: stored once, reused without being visible to a beforehand.
  expect "$order: a appends with v's setup" '^t$' "$(as morlet_caprls_a "$(append a-axis 1 a)")"
  expect "$order: capture members cannot grow" 'cannot be extended' "$(as morlet_caprls_a "SELECT morlet_append_chunk('sig',(SELECT recording_id FROM sig LIMIT 1),4,ARRAY[99.]::float8[])")"
  expect "$order: refused extension leaves the capture unchanged" '^4$' "$(as morlet_caprls_a "SELECT end_sample FROM sig")"
  expect "$order: a's identical retry" '^f$' "$(as morlet_caprls_a "$(append a-axis 1 a)")"
  expect "$order: a sees only its own" '^a-axis/1/1$' "$(as morlet_caprls_a "SELECT (SELECT string_agg(series_id,',') FROM sig_capture_series)||'/'||(SELECT count(*) FROM sig_capture_setups)||'/'||(SELECT count(*) FROM sig_captures)")"
  expect "$order: a lists its capture" '^1$' "$(as morlet_caprls_a "SELECT count(*) FROM morlet_list_captures('sig','a-axis',0,9223372036854775807)")"
  expect "$order: v still sees only its own" '^v-axis/1/1$' "$(as morlet_caprls_v "SELECT (SELECT string_agg(series_id,',') FROM sig_capture_series)||'/'||(SELECT count(*) FROM sig_capture_setups)||'/'||(SELECT count(*) FROM sig_captures)")"
  expect "$order: owner sees everything once" '^2/1/2/2$' "$(psql -d "$DB" -c "SELECT (SELECT count(*) FROM sig_capture_series)||'/'||(SELECT count(*) FROM sig_capture_setups)||'/'||(SELECT count(*) FROM sig_captures)||'/'||(SELECT count(*) FROM sig)" 2>&1)"
done

psql -d postgres -c "DROP DATABASE $DB" -c "DROP ROLE morlet_caprls_a" -c "DROP ROLE morlet_caprls_v" >/dev/null
exit $fail
