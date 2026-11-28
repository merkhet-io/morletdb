"""Read signals from a PostgreSQL table, for example a TimescaleDB hypertable, exactly, into a line-protocol file.

For trying MorletDB on data that already lives in PostgreSQL, without an export. Read-only: the session is set to
read-only transactions and only SELECTs are sent; a role with SELECT on the table is enough. The connection string comes
from the environment (MORLET_SOURCE_DSN, or the usual PG* variables), never from the command line.

Layouts:
- narrow: one value column and one or more series columns, e.g. (time, sensor_id, value);
- wide: several value columns, e.g. (time, device, ax, ay, az); each becomes its own series.

Time: `timestamptz`/`timestamp` columns are read at their real resolution, 1 microsecond, and written as microsecond
timestamps, so the importer records that resolution in the time anchors' uncertainty; integer time columns are read
in the unit given (`ns` by default). Values: `double precision` and `real` exactly (a real is widened exactly to
float64), integers exactly; anything else (`numeric`, text, booleans) and non-finite values are left out of the file
and reported, never converted. Gentle on the source: the window is read in slices with a pause between them, and
reading stops at a point limit. Uses psycopg 3.
"""
import math
import os
import re
import time

from influx_source import SourceError, _rfc3339, lp_line

FLOAT_TYPES = {"double precision", "real"}
INT_TYPES = {"smallint", "integer", "bigint"}
TS_TYPES = {"timestamp with time zone", "timestamp without time zone"}
UNIT_NS = {"ns": 1, "us": 1_000, "ms": 1_000_000, "s": 1_000_000_000}


def _columns(conn, table):
    from psycopg import sql
    rel = conn.execute("SELECT to_regclass(%s)::oid", (table,)).fetchone()[0]
    if rel is None:
        raise SourceError(f"table {table!r} not found, or not visible to this role")
    rows = conn.execute("""SELECT a.attname, format_type(a.atttypid, a.atttypmod) FROM pg_attribute a
        WHERE a.attrelid = %s AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum""", (rel,)).fetchall()
    name = conn.execute("SELECT format('%%I.%%I', n.nspname, c.relname), c.relname FROM pg_class c "
                        "JOIN pg_namespace n ON n.oid = c.relnamespace WHERE c.oid = %s", (rel,)).fetchone()
    # drop only type modifiers: "timestamp(3) with time zone" is a timestamp with time zone
    return sql.SQL(name[0]), name[1], {r[0]: re.sub(r"\(\d+(,\d+)?\)", "", r[1]) for r in rows}


def fetch(dsn, out_path, table, time_column, value_columns, series_columns, start_ns, end_ns, *, time_unit="ns",
          slice_s=60.0, pause_s=0.5, max_points=10_000_000, log=None):
    """Write the table's points in [start_ns, end_ns) as line protocol (measurement: the table name; tags: the series
    columns; fields: the value columns), all or nothing. Returns provenance (no credentials) with the precision of the
    written timestamps and the value columns or series left out."""
    import psycopg
    from psycopg import sql
    if end_ns <= start_ns:
        raise SourceError("--end must be after --start")
    if not (math.isfinite(slice_s) and slice_s >= 1e-6 and math.isfinite(pause_s) and pause_s >= 0):
        raise SourceError("--slice-s must be at least 1 us and --pause-s zero or more, both finite")
    if time_unit not in UNIT_NS:
        raise SourceError(f"--time-unit must be one of {', '.join(UNIT_NS)}")
    if not value_columns:
        raise SourceError("give at least one value column")
    with psycopg.connect(dsn, autocommit=True,
                         options="-c default_transaction_read_only=on -c statement_timeout=60000") as conn:
        conn.execute("SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY")
        read_only = conn.execute("SHOW transaction_read_only").fetchone()[0]
        if read_only != "on":
            raise SourceError("could not make the source session read-only")
        qualified, measurement, types = _columns(conn, table)
        for c in [time_column, *value_columns, *series_columns]:
            if c not in types:
                raise SourceError(f"column {c!r} not in {table}")
        ttype = types[time_column]
        if ttype in TS_TYPES:
            precision, step = "us", 1_000                        # PostgreSQL timestamps resolve microseconds
        elif ttype in INT_TYPES:
            precision, step = time_unit, UNIT_NS[time_unit]
        else:
            raise SourceError(f"time column {time_column!r} is {ttype}; use timestamptz or an integer time column")
        left_out = {c: f"{types[c]} values are not stored as samples (only double precision, real and integers)"
                    for c in value_columns if types[c] not in FLOAT_TYPES | INT_TYPES}
        values = [c for c in value_columns if c not in left_out]
        if not values:
            raise SourceError("none of the value columns is double precision, real or an integer type")
        kinds = {c: "float" if types[c] in FLOAT_TYPES else "integer" for c in values}
        tcol = sql.Identifier(time_column)
        if ttype == "timestamp without time zone":          # read as UTC
            tex = sql.SQL("(extract(epoch FROM {t} AT TIME ZONE 'UTC') * 1000000)::bigint").format(t=tcol)
        elif ttype in TS_TYPES:
            tex = sql.SQL("(extract(epoch FROM {t}) * 1000000)::bigint").format(t=tcol)
        else:
            tex = tcol
        # exact bounds in whole microseconds (below 2^53, so the interval product is exact)
        bound = {"timestamp with time zone": sql.SQL("(timestamptz 'epoch' + %s::bigint * interval '1 microsecond')"),
                 "timestamp without time zone": sql.SQL("(timestamp 'epoch' + %s::bigint * interval '1 microsecond')")
                 }.get(ttype, sql.SQL("%s::bigint"))
        select = sql.SQL(", ").join([tex, *map(sql.Identifier, series_columns), *map(sql.Identifier, values)])
        query = sql.SQL("SELECT {sel} FROM {tbl} WHERE {t} >= {lo} AND {t} < {hi} ORDER BY {t}").format(
            sel=select, tbl=qualified, t=tcol, lo=bound, hi=bound)
        refused = {}                                         # series -> reason (non-finite values, blank identity)
        nonfinite = False                                    # only non-finite refusals need lines removed later
        lines, points, n = [], 0, 0
        tmp = f"{out_path}.partial"
        unit_start, unit_end = -(-start_ns // step), -(-end_ns // step)      # first unit at or after each bound
        slice_units = max(1, int(slice_s * 1e9) // step)
        try:
            with open(tmp, "w", encoding="utf-8") as f:
                a = unit_start
                while a < unit_end:
                    b = min(unit_end, a + slice_units)
                    n += 1
                    rows = conn.execute(query, (a, b)).fetchall()     # [a, b) in the written unit
                    out = []
                    for r in rows:
                        t, tags = int(r[0]), {k: ("" if v is None else str(v)) for k, v in zip(series_columns, r[1:1 + len(series_columns)])}
                        key = tuple(sorted((k, v) for k, v in tags.items() if v != ""))   # the tags actually written
                        blank = [k for k, v in tags.items() if v == ""]
                        if blank:
                            # line protocol has no empty tag value: NULL, '' and a missing tag would become one
                            # series identity (#658), so such a series is refused whole rather than merged
                            for c in values:
                                refused.setdefault((c, key), f"series column {', '.join(blank)} is NULL or empty at {t} "
                                                   f"{precision}: NULL and '' cannot be told apart in line protocol")
                            continue
                        fields = []
                        for c, v in zip(values, r[1 + len(series_columns):]):
                            if v is None or (c, key) in refused:
                                continue
                            if kinds[c] == "float" and not math.isfinite(v):
                                refused[(c, key)] = f"non-finite value {v!r} at {t} {precision}"
                                nonfinite = True
                                continue
                            fields.append((c, kinds[c], v))
                        if fields:
                            out.append(lp_line(measurement, tags, fields, t))
                            points += len(fields)
                    if points > max_points:
                        raise SourceError(f"more than {max_points} points (values); the run stops here: shorten the "
                                          "window or raise --max-points")
                    f.write("".join(x + "\n" for x in out))
                    lines += [len(out)]
                    if log:
                        log(f"slice {n}: {len(out)} rows")
                    a = b
                    time.sleep(pause_s)
            if nonfinite:                                     # drop the lines already written for such a series
                nlines, points = _drop_refused(tmp, measurement, refused)
                lines = [nlines]
            os.replace(tmp, out_path)
        finally:
            if os.path.exists(tmp):
                os.remove(tmp)
        server = conn.execute("SELECT current_setting('server_version'), "
                              "(SELECT extversion FROM pg_extension WHERE extname = 'timescaledb')").fetchone()
        hyper = conn.execute("""SELECT EXISTS (SELECT 1 FROM pg_extension WHERE extname = 'timescaledb')""").fetchone()[0] and \
            conn.execute("""SELECT count(*) > 0 FROM timescaledb_information.hypertables
                WHERE format('%%I.%%I', hypertable_schema, hypertable_name) = %s""", (qualified.as_string(conn),)).fetchone()[0]
    return {"source": "postgresql", "read_only": read_only, "postgresql": server[0], "timescaledb": server[1], "hypertable": bool(hyper),
            "table": qualified.as_string(conn), "time_column": time_column, "time_type": ttype,
            "precision": precision, "value_columns": values, "series_columns": list(series_columns),
            "left_out_columns": left_out, "refused_series": {f"{c} {dict(k)}": r for (c, k), r in refused.items()},
            "start": _rfc3339(start_ns), "end": _rfc3339(end_ns), "slices": n, "lines": sum(lines), "points": points,
            "slice_s": slice_s, "pause_s": pause_s}


def _drop_refused(path, measurement, refused):
    """Remove the fields of refused series from the file, streaming into a second file (a series is refused whole,
    not in part). Returns (lines, points) left."""
    import influx_lp
    nlines = points = 0
    tmp2 = f"{path}.filtered"
    try:
        with open(path, encoding="utf-8") as f, open(tmp2, "w", encoding="utf-8") as g:
            for line in f:
                rows = influx_lp.parse_line(line)
                fields = [(fk, kind, v) for m, tags, fk, kind, v, _t, t in rows if (fk, tags) not in refused]
                if fields:
                    g.write(lp_line(measurement, dict(rows[0][1]), fields, rows[0][6]) + "\n")
                    nlines += 1
                    points += len(fields)
        os.replace(tmp2, path)
    finally:
        if os.path.exists(tmp2):
            os.remove(tmp2)
    return nlines, points
