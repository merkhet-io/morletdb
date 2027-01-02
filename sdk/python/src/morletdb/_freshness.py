"""One recording and one envelope grid, with optional probe rows (#159)."""
from __future__ import annotations

import operator
from contextlib import contextmanager
from typing import TYPE_CHECKING

import numpy as np
from psycopg import sql
from psycopg.pq import TransactionStatus

from ._errors import InvalidInputError, NotFoundError, SearchIncompleteError, UnsupportedError
from ._types import SearchProgress

if TYPE_CHECKING:
    from ._client import Client


@contextmanager
def append_transaction(db: Client):
    conn = db.connection
    if conn.autocommit or conn.info.transaction_status != TransactionStatus.IDLE:
        # A transaction on idle autocommit, otherwise a savepoint.
        with conn.transaction():
            yield
        return

    # On a default idle connection let the first statement start the
    # implicit transaction. Success leaves it to the caller to commit.
    # A failure must undo only the transaction this call started.
    try:
        yield
    except BaseException:
        if conn.info.transaction_status != TransactionStatus.IDLE:
            conn.rollback()
        raise


def positive_integer(name, value, upper):
    try:
        if not isinstance(value, (bool, np.bool_)):
            n = operator.index(value)
            if 1 <= n <= upper:
                return n
    except TypeError:
        pass
    raise InvalidInputError(f"{name} must be an integer in 1..{upper}")


def grid(window, stride):
    window = positive_integer("window", window, 32768)
    if window < 512 or window & (window - 1):
        raise InvalidInputError("window must be a power of two in 512..32768")
    return window, window // 2 if stride is None else positive_integer("stride", stride, 32768)


def progress(db: Client, collection: str, recording_id: str, window: int, stride: int) -> SearchProgress:
    if not db._has("public.morlet_envelope_probe_relation(regclass,integer)"):
        raise UnsupportedError("checking searchable ingestion requires envelope probe metadata")

    # Ask the extension for the real companion tables. Use catalog identifiers
    # (including the schema), never user-supplied SQL or an unqualified name.
    names = db._execute("""
        SELECT en.nspname, e.relname, e.oid, pn.nspname, p.relname, p.oid
        FROM pg_catalog.pg_class e
        JOIN pg_catalog.pg_namespace en ON en.oid = e.relnamespace
        LEFT JOIN pg_catalog.pg_class p
          ON p.oid = public.morlet_envelope_probe_relation(%s::regclass, %s)
        LEFT JOIN pg_catalog.pg_namespace pn ON pn.oid = p.relnamespace
        WHERE e.oid = public.morlet_envelope_relation(%s::regclass)
    """, (collection, window, collection)).fetchone()
    if names is None:
        raise NotFoundError("no visible envelope relation")
    ens, env, env_oid, pns, probes, probe_oid = names

    # Each table has a unique key on starts for this recording and width.
    # Count all and only the requested starts, in one snapshot with the raw
    # checkpoint. A final offset could conceal holes. A finer grid would
    # contain all requested starts but cannot be resumed at this stride.
    counts = sql.SQL("""
        SELECT count(*) FILTER (WHERE w.start_sample BETWEEN 0 AND s.received_samples - a.win
                                 AND mod(w.start_sample, a.step) = 0) AS ready,
               count(*) AS total
        FROM {} w WHERE w.recording_id = a.rid AND w.window_size = a.win
    """)
    envelope_counts = counts.format(sql.Identifier(ens, env))
    probe_counts = (counts.format(sql.Identifier(pns, probes)) if probes else
                    sql.SQL("SELECT NULL::bigint AS ready"))
    query = sql.SQL("""
        WITH args AS (SELECT %s::regclass AS coll, %s::text AS rid, %s::int AS win, %s::int AS step)
        SELECT s.received_samples, e.ready, p.ready, e.total - e.ready,
               public.morlet_envelope_relation(a.coll)::oid IS NOT DISTINCT FROM %s::oid AND
               public.morlet_envelope_probe_relation(a.coll, a.win)::oid IS NOT DISTINCT FROM %s::oid
        FROM args a CROSS JOIN LATERAL public.morlet_stream_status(a.coll, a.rid) s
        CROSS JOIN LATERAL ({}) e CROSS JOIN LATERAL ({}) p
    """).format(envelope_counts, probe_counts)
    row = db._execute(query, (collection, recording_id, window, stride, env_oid, probe_oid)).fetchone()
    if row is None:
        raise NotFoundError(f"recording {recording_id!r} does not exist in {collection} or is not visible")
    end, envelopes, vectors, off_grid, same_relations = row
    if not same_relations:
        raise SearchIncompleteError("search configuration changed during the check, retry the operation")
    return SearchProgress(collection, recording_id, window, stride, end, envelopes, vectors, off_grid)
