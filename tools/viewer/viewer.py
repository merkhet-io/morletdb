#!/usr/bin/env python3
"""MorletDB Studio (tools/viewer): a local, read-only web page for recordings, context and comparisons.

    DATABASE_URL=postgresql://... python tools/viewer/viewer.py [--port 8765]

Binds to 127.0.0.1 by default and answers only requests addressed to 127.0.0.1/localhost on its
port (DNS-rebinding guard). With --listen on another address (a container) every request also
needs an access token, given once in the printed address and then kept as a cookie. Reads use read-only sessions (default_transaction_read_only) with a
statement timeout. With --allow-labels it also accepts two writes, adding and retracting
labels, on a separate connection; each write needs this run's random token (only the served
page has it, sent as a custom header), a JSON body and, if the browser sends one, this
server's Origin. It uses the caller's role, so table permissions and row-level security apply
unchanged. Behind a reverse proxy (#690) it can listen on a Unix socket, serve under a base path and take
the proxy's login instead (--auth jwt: a bearer token verified offline; --auth header: the proxy's identity header,
Unix socket or loopback only); see README.md. Collection names are only accepted if they are discovered stream
collections; all values go through query parameters.
"""
from __future__ import annotations

import argparse
import grp
import hmac
import ipaddress
import json
import os
import re
import secrets
import socket
import socketserver
import stat
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from http.cookies import SimpleCookie
from urllib.parse import parse_qs, urlencode, urlparse

import numpy as np

import assistant as assistant_mod
import proxyauth
import psycopg
from psycopg.rows import dict_row
from psycopg.types.json import Jsonb

HERE = Path(__file__).resolve().parent
READ_PIECE = 32768          # morlet_read_interval limit per call
MAX_SPAN = 1 << 22          # samples per overview request (about 2.7 min at 25.6 kHz)
MAX_BUCKETS = 4000
ENVELOPE_WINDOWS = (512, 1024, 2048, 4096, 8192, 16384, 32768)
PUBLIC = ("name", "context", "envelopes", "acquisitions")
SCORE_VALUES = ["duration_s", "std", "crest", "kurtosis"]   # evaluated default (C2, C3)
LEVEL_VALUES = ["p75"]                                      # level signals such as current (C1)
SPECTRUM_SPAN = 1 << 22     # samples per spectrum or indicator request (the SQL functions' limit)
SPECTROGRAM_SPAN = 1 << 26  # samples per spectrogram request
WINDOWS = ("hann", "hamming", "blackman-harris", "flattop", "rectangular")
SCALINGS = ("amplitude", "rms", "psd")


def spectral_args(q: dict, arg):
    """The optional spectrum arguments of a request, validated before they reach SQL."""
    out = {}
    for k, cast in (("segment", int), ("lines", int), ("resolution_hz", float)):
        v = q.get(k, [None])[0]
        if v not in (None, ""):
            out[k] = cast(v)
    if len(out) > 1:
        raise ValueError("give at most one of segment, lines and resolution_hz")
    window, scaling = arg("window", str, "hann"), arg("scaling", str, "amplitude")
    if window not in WINDOWS or scaling not in SCALINGS:
        raise ValueError("unknown window or scaling")
    overlap = arg("overlap", float, "0.5")
    if not 0 <= overlap < 1:
        raise ValueError("overlap must be in [0, 1)")
    return out, window, scaling, overlap


def parse_bands(text: str):
    """Bands as "lo-hi,lo-hi" in Hz, for example "10-1000,1000-5000"."""
    bands = []
    for part in (text or "").split(","):
        part = part.strip()
        if not part:
            continue
        lo, sep, hi = part.partition("-")
        if not sep:
            raise ValueError(f"band {part!r}: use low-high in Hz")
        lo, hi = float(lo), float(hi)
        if not 0 <= lo < hi:
            raise ValueError(f"band {part!r}: need 0 <= low < high")
        bands.append([lo, hi])
    if len(bands) > 32:
        raise ValueError("at most 32 bands")
    return bands


def min_max_buckets(samples: np.ndarray, buckets: int):
    """Per-bucket min and max of consecutive samples (the waveform's pixel envelope)."""
    n = len(samples)
    buckets = max(1, min(buckets, n))
    edges = np.linspace(0, n, buckets + 1).astype(int)
    lo = np.minimum.reduceat(samples, edges[:-1])
    hi = np.maximum.reduceat(samples, edges[:-1])
    return edges[:-1].tolist(), lo.tolist(), hi.tolist()


def snap_window(start: int, end: int, recording_end: int):
    """Largest supported envelope window within the selection, centred on it."""
    length = end - start
    fitting = [w for w in ENVELOPE_WINDOWS if w <= length]
    if not fitting:
        return None
    w = fitting[-1]
    s = max(0, min(start + (length - w) // 2, recording_end - w))
    return s, s + w


class Database:
    def __init__(self, dsn: str):
        self.dsn = dsn

    def connect(self):
        # Read-only from the first statement on: as session options (applied at connection
        # start) and as psycopg's transaction characteristic. A SET issued after connecting
        # would leave the transaction it opens read-write.
        conn = psycopg.connect(self.dsn, row_factory=dict_row,
                               options="-c default_transaction_read_only=on -c statement_timeout=20s")
        conn.read_only = True
        return conn

    def collections(self, conn):
        rows = conn.execute("""
            SELECT format('%I.%I', n.nspname, c.relname) AS name,
                   to_regclass(format('%I.%I', n.nspname, c.relname || '_ctx')) IS NOT NULL AS context,
                   to_regclass(format('%I.%I', n.nspname, c.relname || '_envelopes')) IS NOT NULL AS envelopes,
                   to_regclass(format('%I.%I', n.nspname, c.relname || '_acq_channels')) IS NOT NULL AS acquisitions,
                   format('%I.%I', n.nspname, c.relname || '_acq') AS acq_rel,
                   format('%I.%I', n.nspname, c.relname || '_acq_channels') AS channels_rel,
                   format('%I.%I', n.nspname, c.relname || '_ctx') AS ctx_rel,
                   format('%I.%I', n.nspname, c.relname || '_ctx_segments') AS segments_rel,
                   format('%I.%I', n.nspname, c.relname || '_labels') AS labels_rel
            FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
            WHERE c.relkind = 'r' AND n.nspname NOT IN ('pg_catalog', 'information_schema')
              AND to_regclass(format('%I.%I', n.nspname, c.relname || '_chunks')) IS NOT NULL
              AND EXISTS (SELECT 1 FROM pg_attribute a WHERE a.attrelid = c.oid AND a.attname = 'checkpoint'
                          AND NOT a.attisdropped)
              AND has_table_privilege(c.oid, 'SELECT')
            ORDER BY 1""").fetchall()
        return rows

    def collection(self, conn, name: str):
        for c in self.collections(conn):
            if c["name"] == name:
                return c
        raise LookupError("unknown collection")


def api(db: Database, path: str, q: dict):
    def arg(name, cast=str, default=None):
        v = q.get(name, [default])[0]
        if v is None:
            raise ValueError(f"missing parameter {name}")
        return cast(v)

    with db.connect() as conn:
        if path == "/api/collections":
            spectral = conn.execute("SELECT to_regprocedure('public.morlet_spectrum(regclass,text,bigint,bigint,"
                                    "integer,double precision,integer,double precision,text,text,text)') IS NOT NULL AS ok"
                                    ).fetchone()["ok"]
            version = conn.execute("SELECT extversion FROM pg_extension WHERE extname = 'pg_morlet'").fetchone()
            return {"collections": [{k: c[k] for k in PUBLIC} for c in db.collections(conn)],
                    "spectral": spectral, "sql_version": version and version["extversion"]}
        if path == "/api/fleet":
            out = []
            for c in db.collections(conn):
                r = conn.execute(f"""SELECT count(*) AS recordings, count(DISTINCT channel) AS channels,
                        coalesce(sum((checkpoint->>'end')::bigint), 0) AS samples,
                        coalesce(sum((checkpoint->>'end')::bigint / sample_rate_hz), 0) AS seconds,
                        max(sample_rate_hz) AS max_rate_hz FROM {c['name']}""").fetchone()
                out.append({**{k: c[k] for k in PUBLIC}, **r})
            return {"collections": out}
        coll = db.collection(conn, arg("collection"))
        name = coll["name"]
        if path == "/api/recordings":
            rows = conn.execute(f"""
                SELECT recording_id, sample_rate_hz, channel, unit, metadata,
                       (checkpoint->>'end')::bigint AS samples, checkpoint->>'extractor_version' AS extractor
                FROM {name} ORDER BY recording_id LIMIT 5000""").fetchall()
            return {"collection": {k: coll[k] for k in PUBLIC}, "recordings": rows}
        if path == "/api/compare":
            if not coll["context"]:
                raise ValueError("context is not enabled for this collection")
            seg = arg("segment", int)
            labels = []
            if q.get("exclude_labelled", ["1"])[0] == "1":
                labels = [r["label"] for r in conn.execute(
                    f"SELECT DISTINCT label FROM {coll['labels_rel']} WHERE NOT retracted").fetchall()]
            before = q.get("before_only", ["0"])[0] == "1"
            score_values = SCORE_VALUES + (LEVEL_VALUES if q.get("levels", ["0"])[0] == "1" else [])
            summary = conn.execute("""SELECT * FROM morlet_compare_summary(%s, %s, exclude_labels => %s,
                                      before_only => %s, score_values => %s)""",
                                   (name, seg, labels, before, score_values)).fetchone()
            values = conn.execute("SELECT * FROM morlet_compare_to_history(%s, %s, exclude_labels => %s, before_only => %s)",
                                  (name, seg, labels, before)).fetchall()
            channels = []
            if coll["acquisitions"]:
                s = conn.execute(f"""SELECT c.acquisition_id, s.context, s.occurrence FROM {coll['segments_rel']} s
                                     JOIN {coll['channels_rel']} c ON c.recording_id = s.recording_id
                                     WHERE s.segment_id = %s""", (seg,)).fetchone()
                if s:
                    channels = conn.execute("""SELECT * FROM morlet_compare_acquisition(%s, %s, %s, %s,
                                                 exclude_labels => %s, before_only => %s, score_values => %s)""",
                                            (name, s["acquisition_id"], Jsonb(s["context"]),
                                             Jsonb(s["occurrence"]), labels, before,
                                             score_values)).fetchall()
            neighbors = conn.execute("""SELECT * FROM morlet_history_neighbors(%s, %s, exclude_labels => %s,
                                          before_only => %s, score_values => %s, top_k => 1000)""",
                                     (name, seg, labels, before, score_values)).fetchall()
            return {"segment": seg, "summary": summary, "values": values, "channels": channels,
                    "score_values": score_values, "neighbors": neighbors}
        rec = arg("recording")
        meta = conn.execute(f"""SELECT recording_id, sample_rate_hz, channel, unit, metadata,
                                       (checkpoint->>'end')::bigint AS samples FROM {name} WHERE recording_id = %s""",
                            (rec,)).fetchone()
        if meta is None:
            raise LookupError("unknown recording")
        if path == "/api/acquisition":
            if not coll["acquisitions"]:
                return {"acquisition": None, "channels": []}
            acq = conn.execute(f"""SELECT a.* FROM {coll['acq_rel']} a JOIN {coll['channels_rel']} c
                                   ON c.acquisition_id = a.acquisition_id WHERE c.recording_id = %s""", (rec,)).fetchone()
            if acq is None:
                return {"acquisition": None, "channels": []}
            channels = conn.execute(f"""SELECT c.role, c.recording_id, c.offset_ns, c.clock_source, c.offset_uncertainty_ns,
                                               r.sample_rate_hz, r.channel, r.unit, (r.checkpoint->>'end')::bigint AS samples
                                        FROM {coll['channels_rel']} c JOIN {name} r ON r.recording_id = c.recording_id
                                        WHERE c.acquisition_id = %s ORDER BY c.role""", (acq["acquisition_id"],)).fetchall()
            return {"acquisition": acq, "channels": channels}
        if path == "/api/overview":
            start, end = max(0, arg("start", int)), min(meta["samples"], arg("end", int))
            if end <= start:
                raise ValueError("empty interval")
            if end - start > MAX_SPAN:
                raise ValueError(f"interval longer than {MAX_SPAN} samples; zoom in")
            parts = []
            for s in range(start, end, READ_PIECE):
                r = conn.execute("SELECT samples FROM morlet_read_interval(%s, %s, %s, %s)",
                                 (name, rec, s, min(s + READ_PIECE, end)), binary=True).fetchone()
                parts.append(np.asarray(r["samples"], float))
            samples = np.concatenate(parts)
            buckets = min(arg("buckets", int, "1200"), MAX_BUCKETS)
            if end - start <= buckets:
                return {"recording": meta, "start": start, "end": end, "raw": samples.tolist()}
            offsets, lo, hi = min_max_buckets(samples, buckets)
            return {"recording": meta, "start": start, "end": end,
                    "offsets": [start + o for o in offsets], "min": lo, "max": hi}
        if path == "/api/context":
            out = {"recording": meta, "intervals": [], "events": [], "segments": [], "labels": []}
            if not coll["context"]:
                return out
            start, end = arg("start", int), arg("end", int)
            ctx, seg, lab = coll["ctx_rel"], coll["segments_rel"], coll["labels_rel"]
            rows = conn.execute(f"""
                SELECT x.ctx_id, x.kind, x.key, x.value, x.start_sample, x.end_sample FROM {ctx} x
                WHERE x.recording_id = %s AND NOT x.retracted
                  AND NOT EXISTS (SELECT 1 FROM {ctx} y WHERE y.supersedes = x.ctx_id)
                  AND x.start_sample < %s AND coalesce(x.end_sample, x.start_sample + 1) > %s
                ORDER BY x.key, x.start_sample LIMIT 5000""", (rec, end, start)).fetchall()
            out["intervals"] = [r for r in rows if r["kind"] == "interval"]
            out["events"] = [r for r in rows if r["kind"] == "event"]
            out["segments"] = conn.execute(f"""
                SELECT segment_id, start_sample, end_sample, context, occurrence FROM {seg}
                WHERE recording_id = %s AND NOT stale AND start_sample < %s AND end_sample > %s
                ORDER BY start_sample LIMIT 5000""", (rec, end, start)).fetchall()
            out["labels"] = conn.execute(f"""
                SELECT label_id, label, note, author, start_sample, end_sample FROM {lab}
                WHERE recording_id = %s AND NOT retracted AND start_sample < %s AND end_sample > %s
                ORDER BY start_sample LIMIT 5000""", (rec, end, start)).fetchall()
            return out
        if path in ("/api/spectrum", "/api/spectrogram", "/api/indicators"):
            start, end = max(0, arg("start", int)), min(meta["samples"], arg("end", int))
            if end <= start:
                raise ValueError("empty interval")
            limit = SPECTROGRAM_SPAN if path == "/api/spectrogram" else SPECTRUM_SPAN
            if end - start > limit:
                raise ValueError(f"interval longer than {limit} samples; zoom in")
            if path == "/api/indicators":
                bands = parse_bands(arg("bands", str, ""))
                row = conn.execute("SELECT * FROM morlet_interval_indicators(%s, %s, %s, %s, %s)",
                                   (name, rec, start, end, bands or None)).fetchone()
                return {"start": start, "end": end, "bands": bands, "indicators": row}
            extra, window, scaling, overlap = spectral_args(q, arg)
            named = "".join(f", {k} => %s" for k in extra)
            common = (name, rec, start, end, *extra.values(), overlap, window, scaling)
            if path == "/api/spectrum":
                band = parse_bands(arg("envelope", str, ""))
                if len(band) > 1:
                    raise ValueError("give one envelope band, low-high in Hz")
                if band:
                    row = conn.execute(f"""SELECT * FROM morlet_envelope_spectrum(%s, %s, %s, %s, %s, %s{named},
                                             overlap => %s, "window" => %s, scaling => %s)""",
                                       (name, rec, start, end, *band[0], *extra.values(), overlap, window, scaling)
                                       ).fetchone()
                    row = {**row, "trend_removal": "mean", "envelope_band": band[0]}
                else:
                    row = conn.execute(f"""SELECT * FROM morlet_spectrum(%s, %s, %s, %s{named}, overlap => %s,
                                             "window" => %s, scaling => %s)""", common).fetchone()
                return {"start": start, "end": end, "spectrum": row}
            columns = max(1, min(arg("columns", int, "600"), 2000))
            bins = max(16, min(arg("bins", int, "256"), 2048))
            rows = conn.execute(f"""SELECT * FROM morlet_spectrogram(%s, %s, %s, %s{named}, overlap => %s,
                                      "window" => %s, scaling => %s, max_columns => %s, max_bins => %s)""",
                                (*common, columns, bins)).fetchall()
            return {"start": start, "end": end, "columns": rows}
        if path == "/api/similar":
            if not coll["envelopes"]:
                raise ValueError("envelopes are not enabled for this collection (morlet_enable_envelopes)")
            window = snap_window(arg("start", int), arg("end", int), meta["samples"])
            if window is None:
                raise ValueError("select at least 512 samples")
            hits = conn.execute("SELECT * FROM morlet_search_envelope_interval(%s, %s, %s, %s, '{}', 10)",
                                (name, rec, *window)).fetchall()
            return {"window": window, "hits": hits}
    raise LookupError("unknown endpoint")


def write_label(db: Database, path: str, body: dict):
    """The only writes: morlet_add_label and morlet_retract_label, validated like reads."""
    with db.connect() as rconn:
        coll = db.collection(rconn, str(body.get("collection", "")))
    if not coll["context"]:
        raise ValueError("context is not enabled for this collection")
    with psycopg.connect(db.dsn, row_factory=dict_row, options="-c statement_timeout=20s") as conn:
        if path == "/api/label":
            label = str(body.get("label", "")).strip()
            if not label or len(label) > 100 or len(str(body.get("note", ""))) > 1000:
                raise ValueError("label must have 1..100 characters and the note at most 1000")
            row = conn.execute("SELECT morlet_add_label(%s, %s, %s, %s, %s, %s) AS label_id",
                               (coll["name"], str(body["recording"]), int(body["start"]), int(body["end"]), label,
                                str(body.get("note", "")))).fetchone()
            return {"label_id": row["label_id"]}
        if path == "/api/retract_label":
            conn.execute("SELECT morlet_retract_label(%s, %s)", (coll["name"], int(body["label_id"])))
            return {"retracted": int(body["label_id"])}
    raise LookupError("unknown endpoint")


class Handler(BaseHTTPRequestHandler):
    def assistant_post(self):
        if (not self.origin_ok()
                or not hmac.compare_digest(self.headers.get("X-Morlet-Session", ""), self.session)
                or not (self.headers.get("Content-Type") or "").startswith("application/json")):
            return self.send(403, b'{"error": "the request is not from this viewer"}', "application/json")
        try:
            n = int(self.headers.get("Content-Length") or 0)
            if not 0 <= n <= 20_000:
                raise ValueError("the request must have 0 to 20000 bytes")
            payload = json.loads(self.rfile.read(n) or b"{}")
            if not isinstance(payload, dict):
                raise ValueError("the request must be a JSON object")
            body, code = assistant_reply(self, payload)
        except (ValueError, TypeError) as e:
            body, code = {"error": str(e)}, 400
        self.send(code, json.dumps(body, default=str).encode(), "application/json")

    db: Database = None
    port: int = 0
    token: str = None   # set only with --allow-labels
    access: str = None  # set when listening beyond loopback: every request needs this token (cookie)
    session: str = secrets.token_urlsafe(32)   # per run: the assistant's POST needs it (only the served page has it)
    assistant: assistant_mod.Assistant = None
    auth = None           # a proxyauth mode (#690): every request needs a delegated identity, not the Host check
    base_path = ""        # for example "/morlet": stripped from request paths when the proxy forwards it
    public_origins = ()   # Origin values a POST may come from in a delegated mode (default: the forwarded host)
    identity = None       # the delegated identity of the current request

    listen: str = "127.0.0.1"

    def local_hosts(self):
        """Host values (host:port) of this server in the loopback and access-token modes."""
        return {f"127.0.0.1:{self.port}", f"localhost:{self.port}", f"{host_literal(self.listen)}:{self.port}"}

    def host_ok(self):
        return self.headers.get("Host") in self.local_hosts()

    def origin_ok(self):
        """A POST's Origin, if the browser sends one, must be this server's. Loopback mode also checks the Host
        (DNS rebinding); a delegated mode relies on the authentication instead, since behind a proxy the Host is the
        proxy's name."""
        origin = self.headers.get("Origin")
        if self.auth:
            if origin is None:
                return True
            if self.public_origins:
                return origin in self.public_origins
            host = self.headers.get("X-Forwarded-Host") or self.headers.get("Host")
            return bool(host) and origin in (f"https://{host}", f"http://{host}")
        allowed = {f"http://{h}" for h in self.local_hosts()}
        return self.host_ok() and (origin is None or origin in allowed)

    def route(self):
        """The request path without the base path, and whether to redirect to the base path's slash form (relative
        API addresses in the page need it)."""
        path = urlparse(self.path).path
        if self.base_path:
            if path == self.base_path:
                return path, True
            if path.startswith(self.base_path + "/"):
                path = path[len(self.base_path):]
        return path, False

    def delegated(self):
        """In a delegated mode: the request's identity, or None after answering 401 or 403."""
        try:
            ident = self.auth.identify(self.headers, SimpleCookie(self.headers.get("Cookie") or ""))
        except proxyauth.AuthError as e:
            self.send(e.status, json.dumps({"error": str(e)}).encode(), "application/json")
            return None
        if not ident.can_read:
            self.send(403, b'{"error": "the identity lacks the scope or group needed to read"}', "application/json")
            return None
        self.identity = ident
        return ident

    def redirect(self, location):
        self.send_response(301)
        self.send_header("Location", location)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def access_ok(self):
        """Loopback-only servers rely on the Host check; a server reachable from other hosts (--listen 0.0.0.0, a
        container) additionally needs the access token, which a Host header cannot fake."""
        if not self.access:
            return True
        cookie = SimpleCookie(self.headers.get("Cookie") or "").get("morlet_access")
        return cookie is not None and hmac.compare_digest(cookie.value, self.access)

    def log_message(self, fmt, *args):  # quiet; errors are returned to the page
        pass

    def send(self, code, body: bytes, ctype):
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Content-Security-Policy", "default-src 'self'; style-src 'self' 'unsafe-inline'; "
                         "script-src 'self' 'unsafe-inline'; img-src 'self' data:")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        path, slash = self.route()
        url = urlparse(self.path)
        if self.auth:
            if self.delegated() is None:
                return
            if slash:
                return self.redirect(self.base_path + "/" + ("?" + url.query if url.query else ""))
        elif not self.host_ok():
            return self.send(421, b"misdirected request", "text/plain")
        elif slash:
            return self.redirect(self.base_path + "/" + ("?" + url.query if url.query else ""))
        if self.access:
            q = parse_qs(url.query)
            given = q.pop("access", [""])[0]
            if given and hmac.compare_digest(given, self.access):   # the printed address: set the cookie, drop it
                self.send_response(302)
                self.send_header("Set-Cookie", f"morlet_access={self.access}; HttpOnly; SameSite=Strict; "
                                 f"Path={self.base_path or '/'}")
                self.send_header("Location", self.base_path + "/" + ("?" + urlencode(q, doseq=True) if q else ""))
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            if not self.access_ok():
                return self.send(401, b"open the address the viewer printed at startup (it carries ?access=...)",
                                 "text/plain")
        if path in ("/", "/index.html"):
            page = (HERE / "index.html").read_text().replace('<meta name="morlet-write" content="">',
                                                             f'<meta name="morlet-write" content="{self.token or ""}">'
                                                             ).replace('<meta name="morlet-session" content="">',
                                                                       f'<meta name="morlet-session" content="{self.session}">'
                                                                       ).replace('<meta name="morlet-base" content="">',
                                                                                 f'<meta name="morlet-base" content="'
                                                                                 f'{self.base_path + "/" if self.base_path else ""}">')
            return self.send(200, page.encode(), "text/html; charset=utf-8")
        if not path.startswith("/api/"):
            return self.send(404, b"not found", "text/plain")
        if path == "/api/assistant/status":
            return self.send(200, json.dumps({"server_key": bool(os.environ.get("ANTHROPIC_API_KEY")),
                                              "default_model": assistant_mod.DEFAULT_MODEL,
                                              "levels": list(assistant_mod.LEVELS)}).encode(), "application/json")
        try:
            body = api(self.db, path, parse_qs(url.query))
            code = 200
        except (LookupError, ValueError) as e:
            body, code = {"error": str(e)}, 400
        except psycopg.Error as e:
            body, code = {"error": (e.diag.message_primary or str(e)).strip()}, 400
        self.send(code, json.dumps(body, default=str).encode(), "application/json")

    def do_POST(self):
        path, _ = self.route()
        if self.auth:
            if self.delegated() is None:
                return
        elif not self.access_ok():
            return self.send(401, b'{"error": "missing access token"}', "application/json")
        if path == "/api/assistant":
            return self.assistant_post()
        if self.auth and self.token and not self.identity.can_label:
            return self.send(403, b'{"error": "the identity lacks the scope or group needed for labels"}',
                             "application/json")
        if (not self.token or not self.origin_ok()
                or not hmac.compare_digest(self.headers.get("X-Morlet-Token", ""), self.token)
                or not (self.headers.get("Content-Type") or "").startswith("application/json")):
            return self.send(403, b'{"error": "writes are disabled or the request is not from this viewer"}',
                             "application/json")
        try:
            n = int(self.headers.get("Content-Length") or 0)
            if n > 10_000:
                raise ValueError("request too large")
            body, code = write_label(self.db, path, json.loads(self.rfile.read(n) or b"{}")), 200
        except (LookupError, ValueError, KeyError, TypeError) as e:
            body, code = {"error": str(e)}, 400
        except psycopg.Error as e:
            body, code = {"error": (e.diag.message_primary or str(e)).strip()}, 400
        self.send(code, json.dumps(body, default=str).encode(), "application/json")


def assistant_reply(handler, body: dict):
    """The assistant's answer to one question. The API key comes from the request (the page's settings) or the
    server's ANTHROPIC_API_KEY; it is passed to the client only, never stored, logged or returned."""
    try:
        import anthropic
    except ImportError:
        return {"error": "the assistant needs the anthropic package: pip install -r tools/viewer/requirements.txt"}, 501
    key = str(body.get("api_key") or "") or os.environ.get("ANTHROPIC_API_KEY", "")
    try:
        return handler.assistant.ask(question=str(body.get("question", "")), conversation=body.get("conversation"),
                                     context=body.get("context") if isinstance(body.get("context"), dict) else None,
                                     api_key=key, model=str(body.get("model") or "") or None,
                                     level=str(body.get("level") or "metadata"),
                                     fallback=body.get("fallback", True) is not False), 200
    except anthropic.AuthenticationError:
        return {"error": "the API key was rejected"}, 400
    except anthropic.RateLimitError:
        return {"error": "rate limited by the model provider; try again shortly"}, 429
    except anthropic.BadRequestError as e:
        return {"error": "the model provider refused the request: " + (e.message.replace(key, "…") if key else e.message)}, 400
    except anthropic.APIStatusError as e:
        return {"error": f"the model provider answered {e.status_code}"}, 502
    except anthropic.APIConnectionError:
        return {"error": "cannot reach the model provider"}, 502


class UnixHTTPServer(socketserver.ThreadingMixIn, socketserver.UnixStreamServer):
    """Studio on a Unix socket (#690), created with mode 0660 so that only the owner and its group (the proxy) can
    connect. A stale socket file is replaced; a live one (another server answers) or any other file is refused."""
    daemon_threads = True

    def __init__(self, path: str, handler, group: str | None = None):
        p = Path(path)
        if p.is_symlink() or p.exists():
            if not stat.S_ISSOCK(p.lstat().st_mode):
                raise SystemExit(f"{path} exists and is not a socket")
            probe = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            try:
                probe.connect(str(p))
            except ConnectionRefusedError:   # nobody listens: a stale socket file
                p.unlink()
            except OSError as e:             # permissions or anything else: never remove what may be live
                raise SystemExit(f"cannot check whether {path} is in use ({e}); remove it yourself if it is stale")
            else:
                raise SystemExit(f"another server is listening on {path}")
            finally:
                probe.close()
        old = os.umask(0o117)
        try:
            super().__init__(str(p), handler)
        finally:
            os.umask(old)
        if group:
            os.chown(p, -1, grp.getgrnam(group).gr_gid)
        os.chmod(p, 0o660)


def host_literal(host: str) -> str:
    """A host as it appears in a URL or a Host header: IPv6 literals in brackets."""
    return f"[{host}]" if ":" in host and not host.startswith("[") else host


def is_loopback(host: str) -> bool:
    """Whether every address the listen host resolves to is a loopback address (127.0.0.0/8, ::1)."""
    try:
        infos = socket.getaddrinfo(host, None, proto=socket.IPPROTO_TCP)
        return bool(infos) and all(ipaddress.ip_address(i[4][0].split("%")[0]).is_loopback for i in infos)
    except (OSError, ValueError):
        return False


def configure(a, error):
    """Checks the command line and sets up the handler (everything except the database). ``error`` reports a usage
    error and does not return."""
    loopback = is_loopback(a.listen)
    if a.socket_group and not a.unix_socket:
        error("--socket-group needs --unix-socket")
    if a.socket_group:
        try:
            grp.getgrnam(a.socket_group)
        except KeyError:
            error(f"--socket-group: no group named {a.socket_group!r}")
    if a.base_path and not re.fullmatch(r"(/[A-Za-z0-9._~-]+)+", a.base_path):
        error("--base-path must look like /morlet or /apps/morlet (no trailing slash)")
    if a.unix_socket and a.auth == "none":
        error("--unix-socket needs a delegated login (--auth jwt or --auth header): behind a proxy the Host check "
              "and the access token do not apply")
    if a.auth == "header" and not (a.unix_socket or loopback):
        error("--auth header trusts a header anyone could send; use it only with --unix-socket or a loopback --listen")
    if a.auth == "jwt" and not a.jwt_key:
        error("--auth jwt needs --jwt-key (a PEM public key or certificate, or a JWKS file)")
    if a.auth == "none" and (a.public_origin or a.jwt_key or a.read_scope or a.label_scope):
        error("--public-origin, --jwt-key, --read-scope and --label-scope need --auth jwt or --auth header")
    Handler.port = a.port
    Handler.listen = a.listen
    Handler.base_path = a.base_path or ""
    Handler.token = secrets.token_urlsafe(32) if a.allow_labels else None
    Handler.public_origins = tuple(a.public_origin or ())
    if a.auth == "jwt":
        try:
            Handler.auth = proxyauth.JwtAuth(a.jwt_key, issuer=a.jwt_issuer, audience=a.jwt_audience,
                                             scope_claim=a.scope_claim, user_claim=a.user_claim,
                                             read_scopes=a.read_scope or (), label_scopes=a.label_scope or (),
                                             cookie=a.jwt_cookie)
        except ImportError:
            error("--auth jwt needs PyJWT and cryptography: pip install -r tools/viewer/requirements.txt")
        except (OSError, ValueError) as e:
            error(f"--jwt-key: {e}")
    elif a.auth == "header":
        try:
            Handler.auth = proxyauth.HeaderAuth(a.user_header, groups_header=a.groups_header,
                                                read_groups=a.read_scope or (), label_groups=a.label_scope or ())
        except ValueError as e:
            error(str(e))
    else:
        Handler.auth = None
    if a.allow_labels and Handler.auth and not a.label_scope:
        error("--allow-labels with a delegated login needs --label-scope (the scope or group that may write labels)")
    configured = os.environ.get("MORLET_VIEWER_ACCESS_TOKEN") or ""
    if configured and not re.fullmatch(r"[A-Za-z0-9_-]{16,256}", configured):
        error("MORLET_VIEWER_ACCESS_TOKEN must be 16 to 256 characters of A-Z, a-z, 0-9, '_' or '-' "
              "(it goes into a URL and a cookie)")
    # The access token guards a TCP port beyond loopback when nothing else authenticates.
    Handler.access = None if (loopback or Handler.auth) else (configured or secrets.token_urlsafe(24))


def build_parser():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--port", type=int, default=8765)
    p.add_argument("--listen", default="127.0.0.1",
                   help="address to bind (default 127.0.0.1). Any other address (a container: 0.0.0.0) also requires "
                        "an access token: MORLET_VIEWER_ACCESS_TOKEN or a random one, printed in the address to open")
    p.add_argument("--dsn", default=os.environ.get("DATABASE_URL"))
    p.add_argument("--allow-labels", action="store_true",
                   help="allow adding and retracting labels from the page (the only writes)")
    g = p.add_argument_group("behind a reverse proxy (#690)")
    g.add_argument("--unix-socket", metavar="PATH", help="listen on this Unix socket (mode 0660) instead of TCP")
    g.add_argument("--socket-group", metavar="GROUP",
                   help="give the socket to this group (the proxy's), so that the proxy can connect")
    g.add_argument("--base-path", metavar="/PREFIX", default="",
                   help="the path the proxy serves Studio under, for example /morlet; works whether or not the proxy "
                        "strips it")
    g.add_argument("--auth", choices=("none", "jwt", "header"), default="none",
                   help="delegated login: jwt verifies a bearer token, header trusts the proxy's identity header "
                        "(Unix socket or loopback only); none keeps the loopback and access-token modes")
    g.add_argument("--jwt-key", metavar="FILE", help="PEM public key or certificate, or a JWKS file")
    g.add_argument("--jwt-issuer", help="required issuer (iss)")
    g.add_argument("--jwt-audience", help="required audience (aud)")
    g.add_argument("--jwt-cookie", metavar="NAME", help="also accept the token from this cookie")
    g.add_argument("--user-claim", default="sub", help="claim with the user name (default sub)")
    g.add_argument("--scope-claim", default="scope",
                   help="claim with the scopes, as a list or a space-separated string; a dotted path reaches nested "
                        "claims (default scope)")
    g.add_argument("--user-header", default="X-Forwarded-User", help="identity header for --auth header")
    g.add_argument("--groups-header", help="groups header for --auth header (comma- or space-separated)")
    g.add_argument("--read-scope", action="append", metavar="SCOPE",
                   help="scope (jwt) or group (header) that may read; repeat for alternatives; default: any "
                        "authenticated identity")
    g.add_argument("--label-scope", action="append", metavar="SCOPE",
                   help="scope or group that may add and retract labels (with --allow-labels)")
    g.add_argument("--public-origin", action="append", metavar="URL",
                   help="origin the page is served from, for example https://studio.example; "
                        "default: the forwarded host")
    return p


def main():
    p = build_parser()
    a = p.parse_args()
    if not a.dsn:
        sys.exit("set DATABASE_URL or pass --dsn")
    configure(a, p.error)
    Handler.db = Database(a.dsn)
    Handler.assistant = assistant_mod.Assistant(lambda path, q: api(Handler.db, path, q))
    with Handler.db.connect() as conn:
        conn.execute("SELECT morlet_version()")
    mode = "labels can be added and retracted" if a.allow_labels else "read-only"
    login = {"jwt": "bearer tokens", "header": f"the {a.user_header} header"}.get(a.auth)
    if a.unix_socket:
        server = UnixHTTPServer(a.unix_socket, Handler, a.socket_group)
        print(f"MorletDB Studio on unix:{a.unix_socket}{Handler.base_path}/ ({mode}; login by {login})", flush=True)
    else:
        server = ThreadingHTTPServer((a.listen, a.port), Handler)
        shown = "127.0.0.1" if a.listen in ("0.0.0.0", "::", "") else host_literal(a.listen)
        url = f"http://{shown}:{a.port}{Handler.base_path}/" + (f"?access={Handler.access}" if Handler.access else "")
        print(f"MorletDB Studio on {url} ({mode}; listening on {a.listen}"
              + (f"; login by {login}" if login else "") + ")", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
