#!/usr/bin/env bash
# Upgrade test from a 0.2.0 or later release against a real database.
#
#   tests/upgrade_from_release.sh [OLD_REF [OLD_VERSION]]   (default v0.2.0-alpha.1 0.2.0)
#
# Installs OLD_REF into the pgrx-managed PostgreSQL 17, populates a database through the
# 0.2.0 API (encoded chunks, envelopes, context, segments, values, labels), installs this
# checkout, then checks that:
#  1. the old SQL keeps working with the new shared library (before UPDATE);
#  2. ALTER EXTENSION ... UPDATE reaches the control file's default version (a no-op when the release already has
#     it) and every
#     read, search and comparison returns identical results;
#  3. the new acquisition API works on the upgraded data (before_only included);
#  4. the upgraded catalog equals a fresh installation.
# It drops and recreates the databases morlet_upgrade_rel_{old,fresh}.
set -euo pipefail
OLD_REF=${1:-v0.2.0-alpha.1}
OLD_VERSION=${2:-0.2.0}
EXT=$(cd "$(dirname "$0")/.." && pwd)
ROOT=$(cd "$EXT/../.." && pwd)
. "$(dirname "$0")/pg_env.sh"  # PG_CONFIG, PG_MAJOR, PORT, BIN
NEW_VERSION=$(sed -n "s/^default_version = '\(.*\)'/\1/p" "$EXT/pg_morlet.control")
WORK=$(mktemp -d)
trap 'git -C "$ROOT" worktree remove --force "$WORK/old" >/dev/null 2>&1 || true; rm -rf "$WORK"' EXIT
psql() { "$BIN/psql" -h localhost -p "$PORT" -v ON_ERROR_STOP=1 -qAtX "$@"; }
# A ref builds with the cargo-pgrx of its own Cargo.lock. Released refs use pgrx 0.16.1; when this checkout uses
# another version, MORLET_RELEASE_CARGO_PGRX names a cargo-pgrx binary of the released version.
pgrx_for() {
  local want have
  want=$(awk '$0=="name = \"pgrx\"" {getline; gsub(/version = |"/,""); print}' "$1/Cargo.lock")
  have=$(cargo pgrx --version | awk '{print $2}')
  if [ "$want" = "$have" ]; then echo "cargo pgrx"; return; fi
  if [ -z "${MORLET_RELEASE_CARGO_PGRX:-}" ] || [ "$("$MORLET_RELEASE_CARGO_PGRX" pgrx --version | awk '{print $2}')" != "$want" ]; then
    echo "$1 needs cargo-pgrx $want (this checkout: $have): set MORLET_RELEASE_CARGO_PGRX to one" >&2; return 1
  fi
  echo "$MORLET_RELEASE_CARGO_PGRX pgrx"
}
install() {
  local pgrx; pgrx=$(pgrx_for "$1")
  (cd "$1/extensions/pg_morlet" && CARGO_TARGET_DIR="$1/target" $pgrx install --release --pg-config "$PG_CONFIG" >/dev/null)
}
# A released ref never changes: with MORLET_UPGRADE_CACHE set, its packaged files (library, control and SQL,
# at their absolute install paths) are built once, kept there and copied into place on later runs.
install_release() {
  local cache=${MORLET_UPGRADE_CACHE:-} key
  if [ -z "$cache" ]; then install "$1"; return; fi
  key="$cache/$OLD_REF-pg$PG_MAJOR"
  if [ ! -d "$key" ]; then
    rm -rf "$key.tmp"
    local pgrx; pgrx=$(pgrx_for "$1")
    (cd "$1/extensions/pg_morlet" && CARGO_TARGET_DIR="$1/target" $pgrx package --pg-config "$PG_CONFIG" --out-dir "$key.tmp" >/dev/null)
    mv "$key.tmp" "$key"
  else
    echo "$OLD_REF: packaged build from $cache"
  fi
  cp -R "$key/." /
}
restart() { (cd "$EXT" && cargo pgrx stop "pg$PG_MAJOR" >/dev/null 2>&1 || true; cargo pgrx start "pg$PG_MAJOR" >/dev/null); }

snapshot() {
  psql -d "$1" <<'SQL'
SELECT 'status', recording_id, s.* FROM line r, morlet_stream_status('line', r.recording_id) s ORDER BY 2;
SELECT 'read', r.recording_id, md5(i.samples::text) FROM line r, morlet_read_interval('line', r.recording_id, 1000, 7000) i ORDER BY 2;
SELECT 'storage', recordings, samples FROM morlet_collection_storage('line');
SELECT 'envelopes', recording_id, start_sample, round(distance::numeric, 12) FROM morlet_search_envelope_interval('line','p1',4096,8192,'{}',5);
SELECT 'segments', recording_id, start_sample, end_sample, context, occurrence FROM line_ctx_segments ORDER BY 2, 3;
SELECT 'compare', value_name, round(relative_deviation::numeric, 12), hist_n, status
  FROM morlet_compare_to_history('line', (SELECT max(segment_id) FROM line_ctx_segments), min_history=>1) ORDER BY 2;
SELECT 'summary', round(score::numeric, 12), round(score_quantile::numeric, 12), top_value, hist_n, status
  FROM morlet_compare_summary('line', (SELECT max(segment_id) FROM line_ctx_segments), min_history=>1);
SELECT 'labels', recording_id, label, start_sample, end_sample FROM line_labels ORDER BY 2;
SQL
  # Derived data of later releases (#195): chunk summaries (0.3.3), the integrity check (0.3.5), roll-ups and
  # coverage (0.3.6), written by the old release and read back after the update.
  if ver_ge "$OLD_VERSION" 0.3.3; then psql -d "$1" <<'SQL'
SELECT 'stats', r.recording_id, iv.a, s.sample_count, s.min, s.max, round(s.mean::numeric, 12), round(s.rms::numeric, 12)
  FROM line r, (VALUES (0::bigint, 16000::bigint), (100, 15900), (4096, 8192)) iv(a, b),
       morlet_interval_stats('line', r.recording_id, iv.a, iv.b) s ORDER BY 2, 3;
SQL
  fi
  if ver_ge "$OLD_VERSION" 0.3.5; then
    psql -d "$1" -c "SELECT 'verify', recording_id, chunks, samples, problems FROM morlet_verify('line') ORDER BY 2"
  fi
  if ver_ge "$OLD_VERSION" 0.3.6; then psql -d "$1" <<'SQL'
SELECT 'rollups', level, block, start_sample, end_sample, md5(summary::text) FROM roll_rollups ORDER BY 2, 3;
SELECT 'rollup-stats', iv.a, s.sample_count, s.min, s.max, round(s.mean::numeric, 9), round(s.rms::numeric, 9)
  FROM (VALUES (0::bigint, 1310720::bigint), (0, 1048576), (12345, 1300000)) iv(a, b),
       morlet_interval_stats('roll', 'r1', iv.a, iv.b) s ORDER BY 2, 3;
SELECT 'coverage', recording_id, start_sample, end_sample, state, windows FROM morlet_coverage('line') ORDER BY 2, 3;
SELECT 'verify-roll', recording_id, chunks, samples, problems FROM morlet_verify('roll') ORDER BY 2;
SQL
  fi
}
ver_ge() { [ "$(printf '%s\n%s\n' "$1" "$2" | sort -V | head -1)" = "$2" ]; }

catalog() {
  psql -d "$1" <<'SQL'
SELECT pg_describe_object(d.classid, d.objid, 0),
  CASE WHEN d.classid = 'pg_proc'::regclass THEN CASE
    WHEN (SELECT prokind FROM pg_proc WHERE oid = d.objid) = 'a'
      THEN md5((SELECT row(a.aggtransfn, a.aggfinalfn, a.aggcombinefn, a.aggserialfn, a.aggdeserialfn,
                           a.aggfinalmodify, a.aggtranstype, p.proparallel, pg_get_function_arguments(p.oid))::text
                FROM pg_aggregate a JOIN pg_proc p ON p.oid = a.aggfnoid WHERE a.aggfnoid = d.objid))
    ELSE md5(pg_get_functiondef(d.objid)) END END
FROM pg_depend d JOIN pg_extension e ON e.oid = d.refobjid
WHERE e.extname = 'pg_morlet' AND d.deptype = 'e' ORDER BY 1;
SQL
}

echo "== installing $OLD_REF"
git -C "$ROOT" worktree add -q --detach "$WORK/old" "$OLD_REF"
install_release "$WORK/old"
restart
for db in morlet_upgrade_rel_old morlet_upgrade_rel_fresh; do
  psql -d postgres -c "DROP DATABASE IF EXISTS $db" -c "CREATE DATABASE $db"
done
psql -d morlet_upgrade_rel_old <<'SQL'
CREATE EXTENSION pg_morlet;
SELECT morlet_create_stream_collection('public', 'line');
SELECT morlet_enable_envelopes('line');
SELECT morlet_enable_context('line');
SELECT morlet_start_recording('line', p, 1000, 'vib', 'g', '{"machine":"M1"}', 512, 256, 'zscore', 'none', 0.001)
  FROM unnest(ARRAY['p1','p2','p3']) p;
SELECT morlet_append_chunk('line', p, 0, ARRAY(SELECT round((k*sin(i/3.)+0.2*sin(i/17.))::numeric, 3)::float8
  FROM generate_series(0, 15999) i)) FROM (VALUES ('p1',1.0),('p2',1.05),('p3',1.6)) v(p,k);
SELECT morlet_build_envelopes('line', p, 4096, 2048) FROM unnest(ARRAY['p1','p2','p3']) p;
SELECT morlet_add_context('line', 'c-'||p, jsonb_build_array(
  jsonb_build_object('recording_id',p,'key','block','value','N1','start_sample',0,'end_sample',8000),
  jsonb_build_object('recording_id',p,'key','block','value','N2','start_sample',8000,'end_sample',16000),
  jsonb_build_object('recording_id',p,'key','part','value',p,'start_sample',0,'end_sample',16000)))
  FROM unnest(ARRAY['p1','p2','p3']) p;
SELECT morlet_build_context_segments('line', p, ARRAY['block'], ARRAY['part']) FROM unnest(ARRAY['p1','p2','p3']) p;
SELECT morlet_build_context_values('line', p) FROM unnest(ARRAY['p1','p2','p3']) p;
SELECT morlet_add_label('line', 'p2', 8000, 16000, 'checked', 'upgrade test');
SQL
if ver_ge "$OLD_VERSION" 0.3.3; then psql -d morlet_upgrade_rel_old <<'SQL'
SELECT morlet_enable_chunk_summaries('line');
SELECT morlet_build_chunk_summaries('line', p, 1000) FROM unnest(ARRAY['p1','p2','p3']) p;
SQL
fi
if ver_ge "$OLD_VERSION" 0.3.6; then psql -d morlet_upgrade_rel_old <<'SQL'
SELECT morlet_create_stream_collection('public', 'roll');
SELECT morlet_enable_chunk_summaries('roll');
SELECT morlet_enable_rollups('roll');
SELECT morlet_start_recording('roll', 'r1', 1000, 'vib', 'g', '{}', 512, 256, 'zscore', 'none', 0.001);
SELECT morlet_append_chunk('roll', 'r1', c*32768, ARRAY(SELECT round(sin(i/7.)::numeric + (i % 1000) / 1000., 3)::float8
  FROM generate_series(c*32768, c*32768+32767) i)) FROM generate_series(0, 39) c;
SELECT morlet_build_chunk_summaries('roll', 'r1', 1000);
SELECT morlet_build_rollups('roll', 'r1');
DO $$ BEGIN IF (SELECT count(*) FROM roll_rollups) = 0 THEN RAISE EXCEPTION 'no roll-ups built'; END IF; END $$;
SQL
fi
# Episodic memory under row security, set up by the old release (#438): before 0.3.10 the memory tables had no
# policy; the update must cover them without a manual call.
if ver_ge "$OLD_VERSION" 0.3.7 && ! ver_ge "$OLD_VERSION" 0.3.10; then psql -d morlet_upgrade_rel_old <<'SQL'
SELECT morlet_create_stream_collection('public', 'mem');
SELECT morlet_enable_memory('mem');
SELECT morlet_enable_row_security('mem');
SQL
MEM_RLS=1
fi
test "$(psql -d morlet_upgrade_rel_old -c "SELECT extversion FROM pg_extension WHERE extname='pg_morlet'")" = "$OLD_VERSION"
snapshot morlet_upgrade_rel_old > "$WORK/before.txt"
test "$(wc -l < "$WORK/before.txt")" -gt 20

echo "== installing this checkout ($NEW_VERSION)"
install "$ROOT"
restart
snapshot morlet_upgrade_rel_old > "$WORK/library.txt"
diff "$WORK/before.txt" "$WORK/library.txt"
echo "ok: $OLD_VERSION SQL with the new library returns identical results"

# A failed update must roll back completely (pilot Stage 2, B7): block it with an object that
# already has the signature of a function the update creates, check that nothing changed,
# then remove the blocker and update for real. The blocker is a function new in the first
# update step after OLD_VERSION.
case "$OLD_VERSION" in
  0.3.1) BLOCKER="public.morlet_search_similar(regclass, text, bigint, bigint, jsonb, integer, double precision, boolean, boolean, integer)" ;;
  0.3.2) BLOCKER="public.morlet_decode_interval_raw(bytea[], bigint[], bigint, bigint)" ;;
  0.3.4) BLOCKER="public.morlet_verify(regclass, text, integer)" ;;
  0.3.5) BLOCKER="public.morlet_coverage(regclass, text[], integer)" ;;
  0.3.6) BLOCKER="" ;;   # 0.3.6 -> 0.3.7 only redefines C functions with a new library path: nothing new to block
  0.3.7) BLOCKER="public.morlet_samples_to_ns(numeric, double precision)" ;;
  0.3.8) BLOCKER="" ;;   # 0.3.8 -> 0.3.9 only changes the volatility of two functions: nothing new to block
  0.3.9) BLOCKER="" ;;   # 0.3.9 -> 0.3.10 only replaces existing functions: nothing new to block
  0.3.11) BLOCKER="" ;;  # 0.3.11 -> 0.3.12 only replaces existing functions: nothing new to block
  0.3.12) BLOCKER="public.morlet_time_axis_version(regclass, text)" ;;
  0.3.13) BLOCKER="public.morlet_latest_per_stream(regclass, text[], integer, jsonb, integer)" ;;
  0.3.14) BLOCKER="" ;;  # 0.3.14 -> 0.3.15 only replaces an existing function: nothing new to block
  0.3.15) BLOCKER="public.morlet_explain_match(regclass, text, bigint, bigint, text, bigint, double precision, integer, boolean)" ;;
  0.3.16) BLOCKER="public.morlet_enable_interpretation(regclass)" ;;
  0.3.17) BLOCKER="public.morlet_calibration_bind_refs(regclass)" ;;
  0.3.18) BLOCKER="public.morlet_spectrum(regclass, text, bigint, bigint, integer, double precision, integer, double precision, text, text, text)" ;;
  0.3.19) BLOCKER="" ;;  # 0.3.19 -> 0.3.20 only replaces existing functions: nothing new to block
  0.3.20) BLOCKER="public.morlet_enable_captures(regclass)" ;;
  0.3.22) BLOCKER="public.morlet_value_representation(regclass)" ;;
  0.3.21) BLOCKER="public.morlet_capture_append_guard()" ;;
  0.3.10) BLOCKER="public.morlet_history_comparison(regclass, bigint, text[], jsonb, text[], integer, integer, boolean, boolean)" ;;
  0.3.3) BLOCKER="public.morlet_search_envelope_probes(regclass, text, bigint, bigint, jsonb, integer, double precision, boolean, boolean, integer, integer, integer, timestamp with time zone, timestamp with time zone, boolean, integer)" ;;
  *) BLOCKER="public.morlet_decode_interval(bytea[], bigint[], bigint, bigint)" ;;
esac
if [ "$OLD_VERSION" = "$NEW_VERSION" ]; then
  # The latest release has the checkout's SQL version: no update step exists yet, so this run checks the checkout's
  # library against the released catalog (above) and that a fresh install still equals it (below).
  echo "skip: $OLD_VERSION is this checkout's SQL version, so there is no update step to block"
elif [ -z "$BLOCKER" ]; then
  echo "skip: the update from $OLD_VERSION creates no function, so a failed update cannot be provoked by a blocker"
else
psql -d morlet_upgrade_rel_old -c "CREATE FUNCTION $BLOCKER RETURNS void LANGUAGE sql AS ''"
if psql -d morlet_upgrade_rel_old -c "ALTER EXTENSION pg_morlet UPDATE" 2>/dev/null; then
  echo "FAIL: the blocked update succeeded"; exit 1
fi
test "$(psql -d morlet_upgrade_rel_old -c "SELECT extversion FROM pg_extension WHERE extname='pg_morlet'")" = "$OLD_VERSION"
snapshot morlet_upgrade_rel_old > "$WORK/failed.txt"
diff "$WORK/before.txt" "$WORK/failed.txt"
psql -d morlet_upgrade_rel_old -c "DROP FUNCTION $BLOCKER"
echo "ok: a failed update rolls back; $OLD_VERSION stays installed and reads are identical"
fi

# Time anchors set up by the old release (#607): their triggers keep the collection's OID argument after the update
# (dropping them would reset their firing mode); the 0.3.17 functions ignore it.
if ver_ge "$OLD_VERSION" 0.3.13 && ! ver_ge "$OLD_VERSION" 0.3.17; then psql -d morlet_upgrade_rel_old <<'SQL'
SELECT morlet_create_stream_collection('public', 'anch');
SELECT morlet_ensure_recording('anch'::regclass, r, 1000.0, 'x', 'u', '{}'::jsonb) FROM unnest(ARRAY['a1','a2']) r;
SELECT morlet_enable_time_anchors('anch');
SELECT morlet_add_time_anchors('anch', 'b1', '[{"recording_id":"a1","sample_offset":0,"utc_ns":1,"uncertainty_ns":0,"source":"gps"},
  {"recording_id":"a2","sample_offset":0,"utc_ns":1,"uncertainty_ns":0,"source":"gps"}]');
SQL
ANCHORS=1
fi
# Calibration sets of the old release (#621): the update gives every revision references to its recordings; a member
# whose recording was deleted and recreated before the update starts cut, and recreating it again does not restore it.
if ver_ge "$OLD_VERSION" 0.3.17 && ! ver_ge "$OLD_VERSION" 0.3.18; then psql -d morlet_upgrade_rel_old <<'SQL'
DO $$ BEGIN IF NOT EXISTS(SELECT 1 FROM pg_roles WHERE rolname='morlet_upgrade_cal_approver') THEN
  CREATE ROLE morlet_upgrade_cal_approver; END IF; END $$;
SELECT morlet_create_stream_collection('public', 'cal');
SELECT morlet_enable_context('cal');
SELECT morlet_start_recording('cal', r, 1000, 'x', 'g', '{}') FROM unnest(ARRAY['k1','k2']) r;
SELECT morlet_append_chunk('cal', r, 0, ARRAY[0,1,2,3]::float8[]) FROM unnest(ARRAY['k1','k2']) r;
SELECT morlet_add_label('cal', r, 0, 4, 'normal') FROM unnest(ARRAY['k1','k2']) r;
SELECT morlet_enable_calibration_sets('cal', 'morlet_upgrade_cal_approver');
BEGIN ISOLATION LEVEL REPEATABLE READ;
SELECT morlet_put_calibration_set('cal', 's'||r, 1, jsonb_build_array(jsonb_build_object('recording_id',r,
  'start_sample',0,'end_sample',4,'label_id',(SELECT label_id FROM cal_labels l WHERE l.recording_id=r))))
  FROM unnest(ARRAY['k1','k2']) r;
COMMIT;
DELETE FROM cal WHERE recording_id='k1';
SELECT morlet_start_recording('cal', 'k1', 1000, 'x', 'g', '{}');
SQL
CALIBRATION=1
fi
# Captures already published on 0.3.21 must receive the append guard during UPDATE.
if ver_ge "$OLD_VERSION" 0.3.21; then psql -d morlet_upgrade_rel_old <<'SQL'
-- Keep the capture fixture separate from the historical public-schema compression assertions.
CREATE SCHEMA capture_upgrade_existing;
SET search_path=capture_upgrade_existing,public;
SELECT morlet_create_stream_collection('capture_upgrade_existing', 'old_captures');
SELECT morlet_enable_acquisitions('old_captures');
SELECT morlet_enable_captures('old_captures');
SELECT morlet_create_capture_series('old_captures', 'axis', 'M1', 'triggered');
SELECT morlet_append_capture('old_captures', 'axis', 'boot', 1, 1767225600000000000, NULL, 'controller', 2,
  '{"roles":{"i":{"rate_hz":"1000","buffer_samples":4,"pretrigger_samples":2}}}', ARRAY['i'],
  ARRAY[morlet_float8_le_bytes(ARRAY[1,2,3,4]::float8[])], true);
SQL
fi
if ver_ge "$OLD_VERSION" 0.3.21; then
  psql -d morlet_upgrade_rel_old -f "$(dirname "$0")/capture_upgrade_decoys.sql"
fi
psql -d morlet_upgrade_rel_old -c "ALTER EXTENSION pg_morlet UPDATE"
test "$(psql -d morlet_upgrade_rel_old -c "SELECT extversion FROM pg_extension WHERE extname='pg_morlet'")" = "$NEW_VERSION"
if ver_ge "$OLD_VERSION" 0.3.21; then psql -d morlet_upgrade_rel_old <<'SQL'
SET search_path=capture_upgrade_existing,public;
DO $$ DECLARE r text; rejected boolean := false;
BEGIN
  IF EXISTS(SELECT 1 FROM pg_trigger t JOIN pg_class c ON c.oid=t.tgrelid
      JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='capture_upgrade_decoys'
      AND t.tgname='morlet_capture_append_guard') THEN
    RAISE EXCEPTION 'upgrade installed a capture guard on an unrelated table';
  END IF;
  SELECT recording_id INTO STRICT r FROM old_captures;
  BEGIN
    PERFORM morlet_append_chunk('old_captures', r, 4, ARRAY[99]::float8[]);
  EXCEPTION WHEN raise_exception THEN
    IF SQLERRM NOT LIKE 'capture recording % cannot be extended' THEN RAISE; END IF;
    rejected := true;
  END;
  IF NOT rejected OR (SELECT end_sample FROM old_captures WHERE recording_id=r) <> 4 THEN
    RAISE EXCEPTION 'upgrade did not freeze the existing capture';
  END IF;
END $$;
-- Remove only these disposable fixtures after their assertions, before generic historical catalog checks.
DROP SCHEMA capture_upgrade_existing CASCADE;
DROP SCHEMA capture_upgrade_decoys CASCADE;
SQL
fi
if [ -n "${ANCHORS:-}" ]; then
  args=$(psql -d morlet_upgrade_rel_old -c "SELECT count(*)||' '||max(tgnargs) FROM pg_trigger
    WHERE tgrelid='anch_time_anchors'::regclass AND NOT tgisinternal")
  psql -d morlet_upgrade_rel_old -c "SELECT morlet_add_time_anchors('anch', 'b2',
    '[{\"recording_id\":\"a1\",\"sample_offset\":5,\"utc_ns\":5000001,\"uncertainty_ns\":0,\"source\":\"gps\"}]')" >/dev/null
  psql -d morlet_upgrade_rel_old -c "DELETE FROM anch WHERE recording_id='a2'"
  left=$(psql -d morlet_upgrade_rel_old -c "SELECT string_agg(recording_id,',' ORDER BY anchor_id) FROM anch_time_anchors")
  [ "$args" = "4 1" ] && [ "$left" = a1,a1 ] || { echo "FAIL: anchor triggers after the update: $args, anchors left: $left"; exit 1; }
  echo "ok: existing time-anchor triggers keep working after the update; a recording with anchors can be deleted (#607)"
fi
if [ -n "${CALIBRATION:-}" ]; then
  refs_now() { psql -d morlet_upgrade_rel_old -c "SELECT string_agg(r.recording_id||'='||coalesce(r.live,'cut'),',' ORDER BY r.recording_id)
    FROM cal_calibration_refs r JOIN cal_calibration_sets x ON x.ref_key=r.ref_key"; }
  # the update itself: k1 was deleted and recreated under 0.3.17, so its member starts cut; k2 is intact
  refs=$(refs_now)
  [ "$refs" = "k1=cut,k2=k2" ] || { echo "FAIL: calibration references right after the update: $refs"; exit 1; }
  # then a deletion under 0.3.18 cuts k2, and recreating it does not restore the reference
  psql -d morlet_upgrade_rel_old -c "DELETE FROM cal WHERE recording_id='k2'" \
    -c "SELECT morlet_start_recording('cal', 'k2', 1000, 'x', 'g', '{}')" >/dev/null
  refs=$(refs_now)
  [ "$refs" = "k1=cut,k2=cut" ] || { echo "FAIL: calibration references after deleting and recreating k2: $refs"; exit 1; }
  echo "ok: the update cut the member recreated before it; a deletion afterwards cuts for good (#621)"
fi
snapshot morlet_upgrade_rel_old > "$WORK/after.txt"
diff "$WORK/before.txt" "$WORK/after.txt"
echo "ok: updated to $NEW_VERSION; reads, envelope search and comparisons are identical"
# The update pins TOAST compression of every existing collection's bulk columns to pglz (#280).
pins=$(psql -d morlet_upgrade_rel_old -c "SELECT count(*) FILTER (WHERE a.attcompression='p')||' '||count(*)
  FROM pg_attribute a JOIN pg_class c ON c.oid=a.attrelid
  WHERE c.relnamespace='public'::regnamespace AND c.relkind='r' AND a.attnum>0 AND NOT a.attisdropped
    AND a.atttypid IN ('bytea'::regtype,'float8[]'::regtype)")
read -r pinned total <<<"$pins"
[ "$total" -gt 0 ] && [ "$pinned" = "$total" ] || { echo "FAIL: $pinned of $total bulk columns pinned to pglz"; exit 1; }
echo "ok: all $total bulk columns of the existing collections are pinned to pglz"
# The update to 0.3.21 adds the generated recording end to every existing stream collection (#698).
ends=$(psql -d morlet_upgrade_rel_old -c "SELECT count(*) FILTER (WHERE e.attgenerated='s')||' '||count(*)
  FROM pg_class c JOIN pg_attribute k ON k.attrelid=c.oid AND k.attname='checkpoint' AND NOT k.attisdropped
  LEFT JOIN pg_attribute e ON e.attrelid=c.oid AND e.attname='end_sample' AND NOT e.attisdropped
  WHERE c.relkind IN ('r','p') AND NOT c.relispartition
    AND EXISTS(SELECT 1 FROM pg_constraint f JOIN pg_class x ON x.oid=f.conrelid
      JOIN pg_attribute fa ON fa.attrelid=f.conrelid AND fa.attnum=f.conkey[1]
      JOIN pg_attribute pa ON pa.attrelid=f.confrelid AND pa.attnum=f.confkey[1]
      WHERE f.contype='f' AND f.confrelid=c.oid AND cardinality(f.conkey)=1 AND fa.attname='recording_id'
        AND pa.attname='recording_id' AND x.relnamespace=c.relnamespace AND x.relname=c.relname||'_chunks')")
read -r with_end streams <<<"$ends"
[ "$streams" -gt 0 ] && [ "$with_end" = "$streams" ] || { echo "FAIL: $with_end of $streams stream collections have end_sample"; exit 1; }
psql -d morlet_upgrade_rel_old <<'SQL'
DO $$ DECLARE t regclass; bad bigint; BEGIN
  FOR t IN SELECT c.oid::regclass FROM pg_class c JOIN pg_attribute e ON e.attrelid=c.oid AND e.attname='end_sample'
      AND e.attgenerated='s' AND NOT e.attisdropped
      WHERE c.relkind IN ('r','p') AND NOT c.relispartition LOOP
    IF NOT public.morlet_recording_end_valid(t) THEN RAISE EXCEPTION '%: end_sample is not the generated end',t; END IF;
    EXECUTE format('SELECT count(*) FROM %s WHERE end_sample IS DISTINCT FROM (checkpoint->>''end'')::bigint',t) INTO bad;
    IF bad>0 THEN RAISE EXCEPTION '%: % recordings with end_sample unlike the checkpoint',t,bad; END IF;
  END LOOP;
END $$;
SQL
echo "ok: all $streams stream collections have end_sample, equal to the checkpoint's end"
if [ -n "${MEM_RLS:-}" ]; then
  covered=$(psql -d morlet_upgrade_rel_old -c "SELECT count(*) FROM pg_policy p JOIN pg_class c ON c.oid=p.polrelid
    WHERE p.polname='morlet_follows_recording' AND c.relname IN ('mem_episodes','mem_ledger','mem_kept_summaries','mem_memory_runs')
      AND c.relrowsecurity")
  runs=$(psql -d morlet_upgrade_rel_old -c "SELECT count(*) FROM pg_attribute
    WHERE attrelid='mem_memory_runs'::regclass AND attname='started_by' AND NOT attisdropped")
  [ "$covered" = 4 ] && [ "$runs" = 1 ] || { echo "FAIL: after the update $covered of 4 memory tables follow row security, started_by: $runs"; exit 1; }
  echo "ok: the update put the existing collection's 4 memory tables under row security (#438)"
fi

psql -d morlet_upgrade_rel_old <<'SQL'
SELECT morlet_enable_acquisitions('line');
SELECT morlet_create_acquisition('line', 'a-'||p, 'M1', ('2026-03-0'||n||' 08:00Z')::timestamptz)
  FROM (VALUES ('p1',1),('p2',2),('p3',3)) v(p,n);
SELECT morlet_add_acquisition_channel('line', 'a-'||p, p, 'vib') FROM unnest(ARRAY['p1','p2','p3']) p;
DO $$ BEGIN
  IF (SELECT hist_n FROM morlet_compare_summary('line',
        (SELECT segment_id FROM line_ctx_segments WHERE recording_id='p3' AND context->>'block'='N1'),
        min_history=>1, before_only=>true)) <> 2
    OR (SELECT hist_n FROM morlet_compare_summary('line',
        (SELECT segment_id FROM line_ctx_segments WHERE recording_id='p1' AND context->>'block'='N1'),
        min_history=>1, before_only=>true)) <> 0
    OR (SELECT count(*) FROM morlet_read_acquisition('line', 'a-p1', 0, 1000000000)) <> 1
  THEN RAISE EXCEPTION 'acquisitions on upgraded data failed'; END IF;
END $$;
SQL
echo "ok: acquisitions, aligned reads and before_only work on upgraded data"

# Triggered captures (SQL 0.3.21) on a collection created by the old release.
psql -d morlet_upgrade_rel_old <<'SQL'
SELECT morlet_enable_captures('line');
SELECT morlet_create_capture_series('line', 'axis', 'M1', 'triggered');
DO $$ BEGIN
  -- in its own statement: the checks below must see the stored capture
  IF NOT morlet_append_capture('line', 'axis', 'boot', 1, 1767225600000000000, NULL, 'controller', 2,
       '{"roles":{"i":{"rate_hz":"1000","buffer_samples":4,"pretrigger_samples":2}}}', ARRAY['i'],
       ARRAY[morlet_float8_le_bytes(ARRAY[1,2,3,4]::float8[])], true) THEN
    RAISE EXCEPTION 'capture append on upgraded data returned false';
  END IF;
  IF (SELECT count(*) FROM morlet_list_captures('line', 'axis', 0, 9223372036854775807)) <> 1
    OR (SELECT string_agg(start_sample||':'||end_sample, ',') FROM morlet_read_acquisition_raw('line',
         (SELECT acquisition_id FROM line_captures), -2000000, 0)) <> '0:2'
  THEN RAISE EXCEPTION 'captures on upgraded data failed'; END IF;
END $$;
SQL
echo "ok: triggered captures work on upgraded data"

psql -d morlet_upgrade_rel_fresh -c "CREATE EXTENSION pg_morlet"
catalog morlet_upgrade_rel_old > "$WORK/upgraded.cat"
catalog morlet_upgrade_rel_fresh > "$WORK/fresh.cat"
diff "$WORK/fresh.cat" "$WORK/upgraded.cat"
echo "ok: upgraded catalog equals a fresh $NEW_VERSION install ($(wc -l < "$WORK/fresh.cat") objects)"
echo "PASS"
