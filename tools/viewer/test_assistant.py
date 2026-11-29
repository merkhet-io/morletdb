"""Tests of the viewer's assistant with a fake model client: the tool loop, the data access levels, page actions, the
request guard and the handling of the API key. No request reaches a model provider."""
import http.client
import json
import math
import threading
import unittest
from http.server import ThreadingHTTPServer
from types import SimpleNamespace as NS
from unittest import mock

import assistant
import viewer

KEY = "sk-ant-test-key-never-echoed"
RECS = [{"recording_id": "pump-7-de-2026-10-15", "channel": "accel", "unit": "m/s^2", "sample_rate_hz": 25600,
         "samples": 768000, "metadata": {"shaft_speed_rpm": 1476}}]


def text(t):
    return NS(type="text", text=t)


def use(i, name, inp):
    return NS(type="tool_use", id=f"tu{i}", name=name, input=inp)


class FakeClient:
    """Answers with the scripted responses in order and records every request."""

    def __init__(self, script):
        self.script, self.calls = list(script), []
        self.beta = NS(messages=NS(create=self.create))

    def create(self, **kw):
        self.calls.append({**kw, "messages": list(kw["messages"])})
        content, stop = self.script.pop(0)
        return NS(content=content, stop_reason=stop, model=kw["model"])


def fake_api(path, q):
    if path == "/api/collections":
        return {"collections": [{"name": "public.demo_bearing", "context": True, "envelopes": True,
                                 "acquisitions": False}]}
    if path == "/api/recordings":
        return {"recordings": RECS}
    if path == "/api/spectrum":
        values = [0.0] * 1000
        values[88], values[176], values[50] = 0.9, 0.4, 0.2
        return {"spectrum": {"bin_width_hz": 1.0, "segment_samples": 32768, "segments_averaged": 45,
                             "window_function": "hann", "value_scaling": "amplitude", "unit": "m/s^2",
                             "spectrum": values}}
    if path == "/api/indicators":
        return {"bands": [[10, 1000]], "indicators": {"sample_count": 768000, "mean": 0.0, "peak": 3.1,
                                                      "peak_to_peak": 6.0, "rms": 0.7, "crest_factor": 4.4,
                                                      "skewness": 0.0, "kurtosis": 5.2, "unit": "m/s^2",
                                                      "band_rms": [0.6]}}
    raise LookupError(path)


def run(script, **kw):
    client = FakeClient(script)
    a = assistant.Assistant(fake_api, client_factory=lambda key, base: client)
    out = a.ask(question="What stands out?", api_key=KEY, **kw)
    return out, client, a


class Loop(unittest.TestCase):
    def test_tools_then_answer(self):
        out, client, a = run([([use(1, "list_recordings", {"collection": "public.demo_bearing"})], "tool_use"),
                              ([text("One recording, 30 s at 25.6 kHz.")], "end_turn")])
        self.assertEqual(out["answer"], "One recording, 30 s at 25.6 kHz.")
        self.assertEqual(out["steps"], [{"tool": "list_recordings", "input": {"collection": "public.demo_bearing"},
                                         "ok": True}])
        result = client.calls[1]["messages"][-1]["content"][0]
        self.assertEqual((result["type"], result["tool_use_id"], result["is_error"]), ("tool_result", "tu1", False))
        self.assertEqual(json.loads(result["content"])[0]["seconds"], 30.0)
        # the conversation is append-only: the second request starts with the first request's messages unchanged
        self.assertEqual(client.calls[1]["messages"][:1], client.calls[0]["messages"])
        self.assertIn(out["conversation"], a.conversations)

    def test_request_shape(self):
        _, client, _ = run([([text("ok")], "end_turn")])
        c = client.calls[0]
        self.assertEqual(c["model"], assistant.DEFAULT_MODEL)
        self.assertEqual(c["cache_control"], {"type": "ephemeral"})
        self.assertEqual(c["output_config"], {"effort": "medium"})
        self.assertEqual((c["betas"], c["fallbacks"]), (["server-side-fallback-2026-07-01"], "default"))
        self.assertNotIn("tool_choice", c)
        _, client, _ = run([([text("ok")], "end_turn")], fallback=False, model="claude-sonnet-5-5")
        self.assertNotIn("fallbacks", client.calls[0])
        self.assertEqual(client.calls[0]["model"], "claude-sonnet-5-5")

    def test_metadata_level_refuses_computed_values(self):
        out, client, _ = run([([use(1, "spectrum_peaks", {"collection": "public.demo_bearing",
                                                           "recording": RECS[0]["recording_id"], "start": 0,
                                                           "end": 768000})], "tool_use"),
                              ([text("I need computed results.")], "end_turn")])
        result = client.calls[1]["messages"][-1]["content"][0]
        self.assertTrue(result["is_error"])
        self.assertIn("metadata", result["content"])
        self.assertFalse(out["steps"][0]["ok"])

    def test_results_level_returns_peaks_not_samples(self):
        args = {"collection": "public.demo_bearing", "recording": RECS[0]["recording_id"], "start": 0, "end": 768000,
                "top": 2}
        out, client, _ = run([([use(1, "spectrum_peaks", args)], "tool_use"), ([text("88 Hz")], "end_turn")],
                             level="results")
        body = json.loads(client.calls[1]["messages"][-1]["content"][0]["content"])
        self.assertEqual([p["hz"] for p in body["peaks"]], [88.0, 176.0])
        self.assertNotIn("spectrum", body)
        self.assertEqual(body["resolution_hz"], 1.0)

    def test_show_in_viewer_becomes_a_page_action(self):
        act = {"collection": "public.demo_bearing", "recording": RECS[0]["recording_id"], "tab": "spectrum",
               "envelope_band_hz": [2000, 6000], "geometry": {"shaft_rpm": 1476, "rolling_elements": 9}}
        out, _, _ = run([([text("Opening it."), use(1, "show_in_viewer", act)], "tool_use"),
                         ([text("Shown.")], "end_turn")])
        self.assertEqual(out["actions"], [act])

    def test_refusal_pause_and_turn_limit(self):
        out, _, _ = run([([], "refusal")])
        self.assertEqual(out["stop_reason"], "refusal")
        out, client, _ = run([([text("…")], "pause_turn"), ([text("done")], "end_turn")])
        self.assertEqual((out["answer"], len(client.calls)), ("done", 2))
        script = [([use(i, "list_collections", {})], "tool_use") for i in range(assistant.MAX_TURNS)]
        out, client, _ = run(script)
        self.assertEqual((out["stop_reason"], len(client.calls)), ("max_turns", assistant.MAX_TURNS))

    def test_conversation_continues_and_is_bounded(self):
        out, client, a = run([([text("first")], "end_turn")])
        a.client_factory = lambda key, base: FakeClient([([text("second")], "end_turn")])
        second = a.ask(question="And then?", api_key=KEY, conversation=out["conversation"])
        self.assertEqual(second["conversation"], out["conversation"])
        self.assertEqual(len(a.conversations[out["conversation"]]), 4)
        for _ in range(assistant.MAX_CONVERSATIONS + 3):
            a.client_factory = lambda key, base: FakeClient([([text("x")], "end_turn")])
            a.ask(question="new", api_key=KEY)
        self.assertEqual(len(a.conversations), assistant.MAX_CONVERSATIONS)

    def test_refused_inputs(self):
        a = assistant.Assistant(fake_api, client_factory=lambda key, base: FakeClient([]))
        for kw in ({"question": "q", "api_key": ""}, {"question": "", "api_key": KEY},
                   {"question": "x" * (assistant.MAX_QUESTION + 1), "api_key": KEY},
                   {"question": "q", "api_key": KEY, "level": "samples"}):
            with self.assertRaises(ValueError):
                a.ask(**kw)


class Arithmetic(unittest.TestCase):
    def test_fault_frequencies_match_the_demo_bearing(self):
        import demo
        f = {x["key"]: x["hz"] for x in assistant.fault_frequencies({"shaft_rpm": demo.SHAFT_RPM, **demo.GEOMETRY,
                                                                      "gear_teeth": 20})}
        self.assertAlmostEqual(f["BPFO"], demo.bpfo(), places=3)
        self.assertAlmostEqual(f["1x"], demo.SHAFT_RPM / 60, places=3)
        self.assertAlmostEqual(f["GMF"], 20 * demo.SHAFT_RPM / 60, places=3)
        self.assertAlmostEqual(f["BPFO"] + f["BPFI"], demo.GEOMETRY["rolling_elements"] * demo.SHAFT_RPM / 60,
                               places=3)
        self.assertEqual(assistant.fault_frequencies({"shaft_rpm": 0}), [])

    def test_peaks(self):
        v = [5.0, 0, 1, 0, 3, 2, 0, 2, 0]
        self.assertEqual([p["hz"] for p in assistant.peaks(v, 0.5, 5)], [2.0, 3.5, 1.0])
        self.assertEqual([p["hz"] for p in assistant.peaks(v, 0.5, 5, fmax=2.5)], [2.0, 1.0])
        self.assertFalse(any(math.isnan(p["value"]) for p in assistant.peaks(v, 1, 3)))


class Endpoint(unittest.TestCase):
    """The POST needs the page's session token, a same-origin JSON request, and never returns the key."""

    def setUp(self):
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), viewer.Handler)
        viewer.Handler.port = self.server.server_address[1]
        self.client = FakeClient([([text("hello")], "end_turn")] * 3)
        self.seen_keys = []

        def factory(key, base):
            self.seen_keys.append(key)
            return self.client
        viewer.Handler.assistant = assistant.Assistant(fake_api, client_factory=factory)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.shutdown)

    def post(self, body, headers):
        c = http.client.HTTPConnection("127.0.0.1", viewer.Handler.port, timeout=10)
        c.request("POST", "/api/assistant", body=json.dumps(body),
                  headers={"Host": f"127.0.0.1:{viewer.Handler.port}", **headers})
        r = c.getresponse()
        return r.status, r.read().decode()

    def test_guard_and_key(self):
        ok = {"Content-Type": "application/json", "X-Morlet-Session": viewer.Handler.session}
        body = {"question": "hi", "api_key": KEY}
        for bad in ({**ok, "X-Morlet-Session": "nope"}, {k: v for k, v in ok.items() if k != "X-Morlet-Session"},
                    {**ok, "Origin": "http://evil.example"}, {**ok, "Content-Type": "text/plain"}):
            self.assertEqual(self.post(body, bad)[0], 403, bad)
        self.assertEqual(self.seen_keys, [])
        status, out = self.post(body, {**ok, "Origin": f"http://127.0.0.1:{viewer.Handler.port}"})
        self.assertEqual((status, json.loads(out)["answer"]), (200, "hello"))
        self.assertEqual(self.seen_keys, [KEY])
        self.assertNotIn(KEY, out)
        for msg in self.client.calls[0]["messages"]:
            self.assertNotIn(KEY, json.dumps(msg, default=str))

    def test_server_key_and_missing_key(self):
        ok = {"Content-Type": "application/json", "X-Morlet-Session": viewer.Handler.session}
        with mock.patch.dict("os.environ", {"ANTHROPIC_API_KEY": "sk-ant-server"}):
            self.assertEqual(self.post({"question": "hi"}, ok)[0], 200)
        self.assertEqual(self.seen_keys, ["sk-ant-server"])
        with mock.patch.dict("os.environ", {}, clear=True):
            status, out = self.post({"question": "hi"}, ok)
        self.assertEqual(status, 400)
        self.assertIn("no API key", out)

    def test_provider_errors_do_not_echo_the_key(self):
        import anthropic
        import httpx2
        req = httpx2.Request("POST", "https://api.example/v1/messages")
        ok = {"Content-Type": "application/json", "X-Morlet-Session": viewer.Handler.session}
        for cls, code in ((anthropic.AuthenticationError, 401), (anthropic.BadRequestError, 400),
                          (anthropic.RateLimitError, 429), (anthropic.InternalServerError, 500)):
            def boom(**kw):
                raise cls(f"bad key {KEY}", response=httpx2.Response(code, request=req), body=None)
            self.client.beta.messages.create = boom
            status, out = self.post({"question": "hi", "api_key": KEY}, ok)
            self.assertIn(status, (400, 429, 502), cls)
            self.assertNotIn(KEY, out, cls)


if __name__ == "__main__":
    unittest.main()
