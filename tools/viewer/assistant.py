"""The viewer's assistant: Claude with read-only tools over the viewer's own analyses.

The assistant runs on the local viewer server. It never writes to the database and never sees raw samples: its tools
return metadata, or computed results (spectrum peaks, indicators) when the data access level allows it. What leaves
this machine is the conversation and those tool results, sent to the model provider with the API key the user
configured. The key comes from the page (kept in the browser only) or from the server's environment, and is never
stored, logged or returned.

Data access levels, chosen in the page:
- "metadata": collection and recording names, rates, units and durations, fault-frequency arithmetic and page actions;
  no values computed from samples.
- "results": additionally spectrum peaks and condition indicators computed in the database.
"""
from __future__ import annotations

import math
import secrets
import threading
from collections import OrderedDict

DEFAULT_MODEL = "claude-opus-5-5"
LEVELS = ("metadata", "results")
MAX_TURNS = 8               # tool rounds per question
MAX_CONVERSATIONS = 20
MAX_QUESTION = 4000
MAX_HISTORY = 80            # messages per conversation; a longer one must be started anew
MAX_METADATA = 2000         # characters of a recording's metadata passed on
MAX_INTERVAL = 1 << 22      # samples, as the viewer's analyses

SYSTEM = """You are the analysis assistant of MorletDB, a database that stores machine waveforms (vibration, current,
acoustics) losslessly. You work inside its local viewer and help a maintenance or vibration engineer understand the
recordings in front of them.

How to work:
- Use the tools to get evidence before you conclude. Name the tool results you rely on (frequencies, values, units).
- Spectra and indicators are computed on request from the stored samples; quote their resolution and unit.
- Fault frequencies are kinematic (no slip). Real peaks can sit a few percent lower; say how close a match is.
- Say what the evidence does not show. A peak near a fault frequency is a finding to check, not a diagnosis.
- When you need the shaft speed or bearing geometry and it is not in the recording metadata, ask for it.
- To show the user something, call show_in_viewer; the page then opens it. Keep answers short and concrete.
- You cannot change data. If a tool says the data access level does not allow it, explain what the user can enable.
"""


def _schema(props, required):
    return {"type": "object", "properties": props, "required": required, "additionalProperties": False}


_REF = {"collection": {"type": "string", "description": "schema-qualified collection, e.g. public.demo_bearing"},
        "recording": {"type": "string"}}
_INTERVAL = {**_REF, "start": {"type": "integer", "description": "first sample (inclusive)"},
             "end": {"type": "integer", "description": "last sample (exclusive)"}}

TOOLS = [
    {"name": "list_collections", "description": "The collections this viewer can read, with their features.",
     "input_schema": _schema({}, [])},
    {"name": "list_recordings",
     "description": "Recordings of a collection: id, channel, unit, sample rate, number of samples, metadata.",
     "input_schema": _schema({"collection": _REF["collection"],
                              "filter": {"type": "string", "description": "substring of the recording id"}},
                             ["collection"])},
    {"name": "spectrum_peaks",
     "description": "The highest peaks of the spectrum of an interval (Welch, Hann, computed in the database), or of "
                    "the envelope spectrum of a band when envelope_band_hz is given. Needs data access 'results'.",
     "input_schema": _schema({**_INTERVAL,
                              "lines": {"type": "integer", "description": "analysis lines; omit for about 1 Hz"},
                              "envelope_band_hz": {"type": "array", "items": {"type": "number"}, "minItems": 2,
                                                   "maxItems": 2, "description": "[low, high] Hz for an envelope"},
                              "max_frequency_hz": {"type": "number"},
                              "top": {"type": "integer", "description": "number of peaks, at most 25"}},
                             ["collection", "recording", "start", "end"])},
    {"name": "interval_indicators",
     "description": "RMS, peak, peak-to-peak, crest factor, kurtosis, skewness, mean and band RMS of an interval. "
                    "Needs data access 'results'.",
     "input_schema": _schema({**_INTERVAL,
                              "bands_hz": {"type": "array", "items": {"type": "array", "items": {"type": "number"},
                                                                      "minItems": 2, "maxItems": 2}}},
                             ["collection", "recording", "start", "end"])},
    {"name": "fault_frequencies",
     "description": "Kinematic fault frequencies from shaft speed and geometry: shaft (1x), outer race (BPFO), "
                    "inner race (BPFI), rolling element (BSF), cage (FTF) and gear mesh (GMF).",
     "input_schema": _schema({"shaft_rpm": {"type": "number"}, "rolling_elements": {"type": "integer"},
                              "element_diameter_mm": {"type": "number"}, "pitch_diameter_mm": {"type": "number"},
                              "contact_angle_deg": {"type": "number"}, "gear_teeth": {"type": "integer"}},
                             ["shaft_rpm"])},
    {"name": "show_in_viewer",
     "description": "Open something in the viewer for the user: a recording and interval, a tab (spectrum, "
                    "spectrogram, indicators), an envelope band, and the fault-frequency geometry to mark.",
     "input_schema": _schema({**_REF, "start": {"type": "integer"}, "end": {"type": "integer"},
                              "tab": {"type": "string", "enum": ["spectrum", "spectrogram", "indicators"]},
                              "envelope_band_hz": {"type": "array", "items": {"type": "number"}, "minItems": 2,
                                                   "maxItems": 2},
                              "geometry": {"type": "object", "additionalProperties": False, "properties": {
                                  "shaft_rpm": {"type": "number"}, "rolling_elements": {"type": "integer"},
                                  "element_diameter_mm": {"type": "number"}, "pitch_diameter_mm": {"type": "number"},
                                  "contact_angle_deg": {"type": "number"}, "gear_teeth": {"type": "integer"}}}},
                             ["collection", "recording"])},
]
NEEDS_RESULTS = {"spectrum_peaks", "interval_indicators"}


def _positive(g, key, kind=float):
    v = g.get(key)
    if v is None:
        return None
    if isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(v) or v <= 0 or (
            kind is int and v != int(v)):
        raise ToolError(f"{key} must be a positive {'integer' if kind is int else 'number'}")
    return kind(v)


def check_geometry(g):
    """Positive speed, counts and diameters, a contact angle in [0, 90): as the page requires."""
    out = {"shaft_rpm": _positive(g, "shaft_rpm"), "rolling_elements": _positive(g, "rolling_elements", int),
           "element_diameter_mm": _positive(g, "element_diameter_mm"),
           "pitch_diameter_mm": _positive(g, "pitch_diameter_mm"), "gear_teeth": _positive(g, "gear_teeth", int)}
    a = g.get("contact_angle_deg")
    if a is not None:
        if isinstance(a, bool) or not isinstance(a, (int, float)) or not 0 <= a < 90:
            raise ToolError("contact_angle_deg must be in [0, 90)")
        out["contact_angle_deg"] = float(a)
    return {k: v for k, v in out.items() if v is not None}


def fault_frequencies(g):
    """As the page's faultFrequencies(): kinematic, without slip. Geometry must be positive."""
    g = check_geometry(g)
    fr = float(g.get("shaft_rpm") or 0) / 60
    out = []
    if not fr > 0:
        return out
    out.append({"key": "1x", "hz": fr})
    n, bd, pd = g.get("rolling_elements"), g.get("element_diameter_mm"), g.get("pitch_diameter_mm")
    if n and bd and pd and pd > bd > 0:
        r = bd / pd * math.cos(math.radians(g.get("contact_angle_deg") or 0))
        out += [{"key": "BPFO", "hz": n / 2 * fr * (1 - r)}, {"key": "BPFI", "hz": n / 2 * fr * (1 + r)},
                {"key": "BSF", "hz": pd / (2 * bd) * fr * (1 - r * r)}, {"key": "FTF", "hz": fr / 2 * (1 - r)}]
    if g.get("gear_teeth"):
        out.append({"key": "GMF", "hz": g["gear_teeth"] * fr})
    return [{**f, "hz": round(f["hz"], 4)} for f in out]


def peaks(values, width, top, fmax=None):
    """Local maxima above their neighbours, highest first: bins 1 .. the last bin at or below fmax that still has a
    right neighbour (DC and the final bin excluded)."""
    found = []
    last = len(values) - 2 if fmax is None else min(len(values) - 2, int(math.floor(fmax / width + 1e-9)))
    for k in range(1, last + 1):
        v = values[k]
        left = values[k - 1] if k > 1 else -math.inf      # DC is not a neighbour: it is excluded, not compared
        if v > left and v >= values[k + 1]:
            found.append((v, k))
    found.sort(reverse=True)
    return [{"hz": round(k * width, 3), "value": float(f"{v:.6g}")} for v, k in found[:top]]


class ToolError(Exception):
    pass


class Assistant:
    """Runs one question at a time per conversation; conversations are kept in memory, newest 20."""

    def __init__(self, api, client_factory=None):
        self.api = api                       # viewer.api bound to the database: api(path, query) -> dict
        self.client_factory = client_factory or self._anthropic
        self.conversations: OrderedDict[str, dict] = OrderedDict()   # id -> {"history": [...], "lock": Lock}
        self.lock = threading.Lock()

    @staticmethod
    def _anthropic(api_key, base_url=None):
        import anthropic
        return anthropic.Anthropic(api_key=api_key, base_url=base_url or None, max_retries=2, timeout=120)

    # ---- tools
    def run_tool(self, name, args, level, actions):
        if name in NEEDS_RESULTS and level != "results":
            raise ToolError("the data access level is 'metadata': computed values are not shared. The user can "
                            "allow 'computed results' in the assistant settings.")
        q = lambda **kw: {k: [str(v)] for k, v in kw.items() if v is not None}   # noqa: E731
        if name == "list_collections":
            return [{k: c[k] for k in ("name", "context", "envelopes", "acquisitions")}
                    for c in self.api("/api/collections", {})["collections"]]
        if name == "list_recordings":
            rows = self.api("/api/recordings", q(collection=args["collection"]))["recordings"]
            f = (args.get("filter") or "").lower()
            rows = [r for r in rows if f in r["recording_id"].lower()][:100]
            return [{"recording": r["recording_id"], "channel": r["channel"], "unit": r["unit"],
                     "sample_rate_hz": r["sample_rate_hz"], "samples": r["samples"],
                     "seconds": round(r["samples"] / r["sample_rate_hz"], 3),
                     "metadata": short_metadata(r["metadata"])} for r in rows]
        if name == "fault_frequencies":
            return fault_frequencies(args)
        if name == "show_in_viewer":
            actions.append(self.check_action(args))
            return "shown in the viewer"
        base = q(collection=args["collection"], recording=args["recording"], start=args["start"], end=args["end"])
        if name == "spectrum_peaks":
            band = args.get("envelope_band_hz")
            r = self.api("/api/spectrum", {**base, **q(lines=args.get("lines")),
                                           **({"envelope": [f"{band[0]}-{band[1]}"]} if band else {})})["spectrum"]
            top = max(1, min(int(args.get("top") or 12), 25))
            return {"kind": "envelope spectrum" if band else "spectrum", "band_hz": band,
                    "resolution_hz": r["bin_width_hz"], "segment_samples": r["segment_samples"],
                    "segments_averaged": r["segments_averaged"], "window": r["window_function"],
                    "values": r["value_scaling"], "unit": r["unit"],
                    "peaks": peaks(r["spectrum"], r["bin_width_hz"], top, args.get("max_frequency_hz"))}
        if name == "interval_indicators":
            bands = args.get("bands_hz") or []
            r = self.api("/api/indicators", {**base, "bands": [",".join(f"{lo}-{hi}" for lo, hi in bands)]})
            i = r["indicators"]
            return {k: i[k] for k in ("sample_count", "mean", "peak", "peak_to_peak", "rms", "crest_factor",
                                      "skewness", "kurtosis", "unit")} | {"bands_hz": r["bands"],
                                                                         "band_rms": i["band_rms"]}
        raise ToolError(f"unknown tool {name}")

    def check_action(self, args):
        """A page action only for a recording that exists, with an interval inside it (at most 2^22 samples), a band
        within [0, Nyquist], a known tab and positive geometry; otherwise the model gets the reason."""
        rows = self.api("/api/recordings", {"collection": [str(args["collection"])]})["recordings"]
        rec = next((r for r in rows if r["recording_id"] == args["recording"]), None)
        if rec is None:
            raise ToolError(f"no recording {args['recording']!r} in {args['collection']}")
        act = {"collection": args["collection"], "recording": args["recording"]}
        start, end = args.get("start"), args.get("end")
        if start is not None or end is not None:
            if not (isinstance(start, int) and isinstance(end, int) and 0 <= start < end <= rec["samples"]):
                raise ToolError(f"the interval must satisfy 0 <= start < end <= {rec['samples']}")
            if end - start > MAX_INTERVAL:
                raise ToolError(f"the interval may span at most {MAX_INTERVAL} samples")
            act |= {"start": start, "end": end}
        if args.get("tab") is not None:
            if args["tab"] not in ("spectrum", "spectrogram", "indicators"):
                raise ToolError("tab must be spectrum, spectrogram or indicators")
            act["tab"] = args["tab"]
        band = args.get("envelope_band_hz")
        if band is not None:
            nyq = rec["sample_rate_hz"] / 2
            if not (isinstance(band, list) and len(band) == 2 and all(isinstance(v, (int, float)) for v in band)
                    and 0 <= band[0] < band[1] <= nyq):
                raise ToolError(f"envelope_band_hz must be [low, high] with 0 <= low < high <= {nyq}")
            act["envelope_band_hz"] = band
        if args.get("geometry") is not None:
            act["geometry"] = check_geometry(args["geometry"])
        return act

    # ---- conversation
    def ask(self, *, question, conversation=None, context=None, api_key=None, model=None, level="metadata",
            fallback=True, base_url=None):
        """One user question: the tool loop until the model answers. Returns the answer, the tool steps (names and
        arguments, for the page to show), the page actions and the conversation id. Errors are returned, not
        raised, without the key."""
        if level not in LEVELS:
            raise ValueError("unknown data access level")
        question = (question or "").strip()
        if not question or len(question) > MAX_QUESTION:
            raise ValueError(f"the question must have 1..{MAX_QUESTION} characters")
        if not api_key:
            raise ValueError("no API key: enter one in the assistant settings, or start the viewer with "
                             "ANTHROPIC_API_KEY set")
        with self.lock:
            cid = conversation if conversation in self.conversations else secrets.token_hex(8)
            conv = self.conversations.pop(cid, None) or {"history": [], "lock": threading.Lock()}
            self.conversations[cid] = conv
            while len(self.conversations) > MAX_CONVERSATIONS:
                self.conversations.popitem(last=False)
        if len(conv["history"]) >= MAX_HISTORY:
            raise ValueError("this conversation is long: start a new one (New)")
        if not conv["lock"].acquire(blocking=False):     # one question at a time per conversation, in order
            raise ValueError("a question is still running in this conversation")
        try:
            return self._turn(cid, conv["history"], question, context, api_key, model, level, fallback, base_url)
        finally:
            conv["lock"].release()

    def _turn(self, cid, history, question, context, api_key, model, level, fallback, base_url):
        if context and context.get("metadata"):
            context = {**context, "metadata": short_metadata(context["metadata"])}
        note = "" if not context else (
            "Viewer state: " + ", ".join(f"{k} {v}" for k, v in context.items() if v not in (None, "", [])) +
            f". Data access level: {level}.\n\n")
        history.append({"role": "user", "content": note + question})
        client = self.client_factory(api_key, base_url)
        steps, actions, extra = [], [], {}
        if fallback:
            extra = {"betas": ["server-side-fallback-2026-07-01"], "fallbacks": "default"}
        for _ in range(MAX_TURNS):
            response = client.beta.messages.create(
                model=model or DEFAULT_MODEL, max_tokens=16000, system=SYSTEM, tools=TOOLS, messages=history,
                output_config={"effort": "medium"}, cache_control={"type": "ephemeral"}, **extra)
            history.append({"role": "assistant", "content": response.content})   # unchanged, thinking included
            if response.stop_reason == "refusal":
                return {"conversation": cid, "answer": "The model declined this request.", "steps": steps,
                        "actions": actions, "stop_reason": "refusal"}
            if response.stop_reason == "pause_turn":
                continue
            uses = [b for b in response.content if b.type == "tool_use"]
            if response.stop_reason != "tool_use" or not uses:
                text = "\n\n".join(b.text for b in response.content if b.type == "text").strip()
                return {"conversation": cid, "answer": text, "steps": steps, "actions": actions,
                        "stop_reason": response.stop_reason, "model": getattr(response, "model", None)}
            results = []
            for u in uses:
                try:
                    out, ok = self.run_tool(u.name, dict(u.input or {}), level, actions), True
                except (ToolError, ValueError, LookupError, KeyError, TypeError) as e:
                    out, ok = f"Error: {e}", False
                except Exception as e:                      # noqa: BLE001 - database errors become tool errors
                    out, ok = f"Error: {type(e).__name__}: {e}", False
                steps.append({"tool": u.name, "input": dict(u.input or {}), "ok": ok})
                results.append({"type": "tool_result", "tool_use_id": u.id, "is_error": not ok,
                                "content": out if isinstance(out, str) else _json(out)})
            history.append({"role": "user", "content": results})
        return {"conversation": cid, "answer": "Stopped after the maximum number of tool rounds; ask a narrower "
                                               "question.", "steps": steps, "actions": actions,
                "stop_reason": "max_turns"}


def short_metadata(m):
    """Recording metadata as stored, cut to MAX_METADATA characters: it is free-form and is sent as it is."""
    s = m if isinstance(m, str) else _json(m)
    return s if len(s) <= MAX_METADATA else s[:MAX_METADATA] + " …(cut)"


def _json(v):
    import json
    return json.dumps(v, default=str)
