"""HISTORICAL: frozen 0.3.20 -> 0.3.21 generator.
Generate sql/pg_morlet--0.3.20--0.3.21.sql. Usage: gen_upgrade.py NEW.sql [--check]
(NEW.sql from `cargo pgrx schema pg17 -o NEW.sql`; --check compares instead of writing and fails when the committed
script is stale)

0.3.20 is released (0.4.0-beta.9). 0.3.21 adds triggered captures (#688, experimental): morlet_enable_captures,
morlet_create_capture_series, morlet_append_capture, morlet_list_captures, morlet_capture_gaps, morlet_compare_capture
and morlet_capture_fingerprint, with their helpers and the Rust function that validates a setup and writes its RFC 8785
canonical JSON. It replaces morlet_enable_row_security, which covers the three capture tables. It also adds the
recording end as a stored generated column, end_sample (#698): new functions morlet_add_recording_end,
morlet_recording_end_valid and morlet_recording_end_sql; morlet_create_stream_collection creates it, and the functions that scan a collection
(morlet_latest_per_stream, morlet_collection_status, morlet_collection_storage, morlet_coverage) read it. Everything is
taken verbatim from the generated schema, so tests/upgrade.sh and tests/upgrade_from_release.sh find an upgraded
catalog equal to a fresh 0.3.21 installation. One table change: the update adds end_sample to every existing stream
collection (ADD COLUMN of a stored generated column rewrites each recordings table once). Capture tables only exist
after morlet_enable_captures. The scripts of earlier steps are frozen.

0.3.21 is released (0.4.0-beta.10), so sql/pg_morlet--0.3.20--0.3.21.sql is frozen as well. The next SQL version keeps
this file as gen_upgrade_0.3.21.py (marked HISTORICAL), writes a new gen_upgrade.py for 0.3.21 -> next, and adds a
0.3.21 BLOCKER (a function new in that step) to tests/upgrade_from_release.sh."""
import re
import sys
from pathlib import Path

EXT = Path(__file__).resolve().parent.parent
OUT = EXT / "sql/pg_morlet--0.3.20--0.3.21.sql"
schema = Path(sys.argv[1]).read_text()
CHECK = "--check" in sys.argv[2:]
control = (EXT / "pg_morlet.control").read_text()
assert "default_version = '0.3.21'" in control, "control file"

C_FUNCTIONS = ("morlet_capture_setup_canonical",)
# In dependency order: SQL-language functions are checked when they are created.
NEW = ("morlet_recording_end_valid", "morlet_add_recording_end", "morlet_recording_end_sql",
       "morlet_capture_fingerprint", "morlet_capture_digest", "morlet_enable_captures", "morlet_capture_relations",
       "morlet_create_capture_series", "morlet_append_capture", "morlet_capture_sequence_sql", "morlet_list_captures",
       "morlet_capture_gaps", "morlet_capture_indicator_cache", "morlet_capture_indicators",
       "morlet_compare_capture")
REPLACED = ("morlet_enable_row_security", "morlet_create_stream_collection", "morlet_latest_per_stream",
            "morlet_collection_status", "morlet_collection_storage", "morlet_coverage")
# After the functions: every existing stream collection gets the generated end column. A stream collection has a
# checkpoint column and a <name>_chunks table in its schema whose single-column foreign key recording_id references
# its recording_id (an unrelated table that merely shares the names is left alone).
ADD_END = ("""DO $$
DECLARE t regclass;
BEGIN
  FOR t IN SELECT p.oid::regclass FROM pg_catalog.pg_class p
    WHERE p.relkind IN ('r','p')
      AND EXISTS(SELECT 1 FROM pg_catalog.pg_attribute a WHERE a.attrelid=p.oid AND a.attname='checkpoint' AND NOT a.attisdropped)
      AND EXISTS(SELECT 1 FROM pg_catalog.pg_constraint f JOIN pg_catalog.pg_class k ON k.oid=f.conrelid
        JOIN pg_catalog.pg_attribute fa ON fa.attrelid=f.conrelid AND fa.attnum=f.conkey[1]
        JOIN pg_catalog.pg_attribute pa ON pa.attrelid=f.confrelid AND pa.attnum=f.confkey[1]
        WHERE f.contype='f' AND f.confrelid=p.oid AND cardinality(f.conkey)=1 AND fa.attname='recording_id'
          AND pa.attname='recording_id' AND k.relnamespace=p.relnamespace AND k.relname=p.relname||'_chunks')
      AND NOT p.relispartition
    ORDER BY 1
  LOOP
    PERFORM public.morlet_add_recording_end(t);
  END LOOP;
END $$;""")


def definitions(name, replace):
    """Every CREATE FUNCTION public.<name>(...) statement of the schema (overloads in schema order), each through the
    end of its dollar-quoted body; CREATE OR REPLACE for an existing function."""
    starts = [m.start() for m in re.finditer(r"^CREATE (?:OR REPLACE )?FUNCTION public\." + name + r"\(", schema, re.M)]
    assert starts, f"{name}: not in the schema"
    out = []
    for start in starts:
        body = re.compile(r"\bAS\s+(\$\w*\$)").search(schema, start)
        end = schema.index(";", schema.index(body.group(1), body.end()) + len(body.group(1))) + 1
        verb = "CREATE OR REPLACE FUNCTION" if replace else "CREATE FUNCTION"
        out.append(re.sub(r"^CREATE (?:OR REPLACE )?FUNCTION", verb, schema[start:end]))
    return out


def c_definition(name):
    """The generated definition of a new Rust (C) function, before the SQL functions that call it."""
    m = re.search(r'CREATE  FUNCTION "' + name + r'"\(.*?;\n', schema, re.S)
    assert m, f"{name}: not in the schema"
    return re.sub(r"\s+/\*.*?\*/", "", m.group(0)).replace("CREATE  FUNCTION", "CREATE FUNCTION").rstrip()


script = ("-- pg_morlet 0.3.20 -> 0.3.21 (generated by tests/gen_upgrade.py; do not edit).\n"
          "-- Triggered captures (#688, experimental); morlet_enable_row_security covers the capture tables.\n"
          "-- The recording end as a generated column, end_sample, for scans of a collection (#698); added to every\n"
          "-- existing stream collection below.\n"
          "\\echo Use \"ALTER EXTENSION pg_morlet UPDATE TO '0.3.21'\" to load this file. \\quit\n\n"
          + "\n\n".join([c_definition(n) for n in C_FUNCTIONS] + [d for n in NEW for d in definitions(n, False)]
                        + [d for n in REPLACED for d in definitions(n, True)] + [ADD_END]) + "\n")
if CHECK:
    if OUT.read_text() != script:
        sys.exit(f"{OUT.name} differs from the schema, but it is released and frozen: change the SQL in a new version")
    print(f"{OUT.name} up to date")
else:
    # 0.3.21 is released (0.4.0-beta.10): never rewrite its script; --check still verifies it
    sys.exit(f"{OUT.name} is released in 0.4.0-beta.10 and frozen; only --check is allowed. A new SQL version starts "
             "a new tests/gen_upgrade.py (see this file's docstring)")
