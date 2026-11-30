"""Studio behind a reverse proxy (#690): base path, Unix socket and delegated login (JWT or proxy header), plus the
unchanged loopback and access-token modes. No database: the requests used here stop before any query
(/api/assistant/status, the page, refusals)."""
import base64
import http.client
import json
import os
import socket
import stat
import sys
import tempfile
import threading
import time
import unittest
from http.server import ThreadingHTTPServer
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import viewer  # noqa: E402

try:
    import jwt
    from cryptography.hazmat.primitives import serialization
    from cryptography.hazmat.primitives.asymmetric import ec, rsa
except ImportError:   # pragma: no cover - CI installs requirements.txt
    jwt = None


class UsageError(Exception):
    pass


def error(msg):
    raise UsageError(msg)


def configure(*args, env=None):
    a = viewer.build_parser().parse_args(["--dsn", "x", *args])
    old = os.environ.pop("MORLET_VIEWER_ACCESS_TOKEN", None)
    try:
        if env:
            os.environ["MORLET_VIEWER_ACCESS_TOKEN"] = env
        viewer.configure(a, error)
    finally:
        os.environ.pop("MORLET_VIEWER_ACCESS_TOKEN", None)
        if old is not None:
            os.environ["MORLET_VIEWER_ACCESS_TOKEN"] = old
    return a


class UnixConnection(http.client.HTTPConnection):
    def __init__(self, path):
        super().__init__("localhost")
        self.path = path

    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.connect(self.path)


class Served(unittest.TestCase):
    """Starts the handler as configured by the test, on a TCP port or a Unix socket."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.server = None

    def start(self, *args, env=None, unix=False):
        if unix:
            path = os.path.join(self.tmp.name, "studio.sock")
            configure("--unix-socket", path, *args, env=env)
            self.server = viewer.UnixHTTPServer(path, viewer.Handler)
            self.conn = lambda: UnixConnection(path)
        else:
            a = configure(*args, env=env)
            self.server = ThreadingHTTPServer(("127.0.0.1", 0), viewer.Handler)
            viewer.Handler.port = self.server.server_address[1]
            port = viewer.Handler.port
            self.conn = lambda: http.client.HTTPConnection("127.0.0.1", port)
            self.assertEqual(a.port, 8765)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)

    def request(self, method, path, headers=None, body=None):
        c = self.conn()
        c.request(method, path, body=body, headers=headers or {})
        r = c.getresponse()
        data = r.read()
        c.close()
        return r.status, dict(r.getheaders()), data

    def host(self):
        return {"Host": f"127.0.0.1:{viewer.Handler.port}"}


class LegacyModes(Served):
    def test_loopback_keeps_the_host_check(self):
        self.start()
        self.assertEqual(self.request("GET", "/api/assistant/status", self.host())[0], 200)
        self.assertEqual(self.request("GET", "/api/assistant/status", {"Host": "evil.example"})[0], 421)
        status, _, page = self.request("GET", "/", self.host())
        self.assertEqual(status, 200)
        self.assertIn(b'get("api/collections"', page)
        self.assertIn(b'<meta name="morlet-base" content="">', page)   # relative without a base path
        self.assertNotIn(b'"/api/', page)

    def test_access_token_beyond_loopback_is_unchanged(self):
        self.start("--listen", "0.0.0.0", env="t" * 20)
        self.assertEqual(viewer.Handler.access, "t" * 20)
        self.assertEqual(self.request("GET", "/api/assistant/status", self.host())[0], 401)
        status, headers, _ = self.request("GET", "/?access=" + "t" * 20, self.host())
        self.assertEqual((status, headers["Location"]), (302, "/"))
        self.assertIn("Path=/", headers["Set-Cookie"])
        ok = {**self.host(), "Cookie": "morlet_access=" + "t" * 20}
        self.assertEqual(self.request("GET", "/api/assistant/status", ok)[0], 200)

    def test_base_path_with_and_without_prefix_stripping(self):
        self.start("--base-path", "/apps/morlet")
        h = self.host()
        self.assertEqual(self.request("GET", "/apps/morlet/api/assistant/status", h)[0], 200)
        self.assertEqual(self.request("GET", "/api/assistant/status", h)[0], 200)   # the proxy stripped it
        page = self.request("GET", "/apps/morlet/", h)[2]
        self.assertIn(b'<meta name="morlet-base" content="/apps/morlet/">', page)   # absolute: prefix stripped or not
        self.assertIn(b'<meta name="morlet-base" content="/apps/morlet/">', self.request("GET", "/", h)[2])
        status, headers, _ = self.request("GET", "/apps/morlet", h)
        self.assertEqual((status, headers["Location"]), (301, "/apps/morlet/"))
        self.assertEqual(self.request("GET", "/apps/morlet/", h)[0], 200)
        self.assertEqual(self.request("GET", "/apps/morletx/api/assistant/status", h)[0], 404)


class Configuration(unittest.TestCase):
    def test_refusals(self):
        for args, msg in [
            (["--base-path", "/morlet/"], "base-path"),
            (["--base-path", "morlet"], "base-path"),
            (["--unix-socket", "/tmp/x.sock"], "delegated login"),
            (["--auth", "header", "--listen", "0.0.0.0"], "trusts a header"),
            (["--auth", "jwt"], "--jwt-key"),
            (["--public-origin", "https://a.example"], "need --auth"),
            (["--auth", "header", "--read-scope", "ops"], "groups header"),
            (["--auth", "header", "--allow-labels"], "--label-scope"),
        ]:
            with self.subTest(args=args), self.assertRaisesRegex(UsageError, msg):
                configure(*args)

    def test_loopback_is_decided_by_address(self):
        self.assertTrue(viewer.is_loopback("127.0.0.2"))
        self.assertTrue(viewer.is_loopback("::1"))
        self.assertFalse(viewer.is_loopback("0.0.0.0"))
        self.assertFalse(viewer.is_loopback("192.0.2.1"))
        configure("--auth", "header", "--listen", "127.0.0.2")     # allowed: a loopback address
        self.assertIsNone(viewer.Handler.access)

    def test_custom_loopback_listener_hosts_and_origins(self):
        self.assertEqual(viewer.host_literal("::1"), "[::1]")
        self.assertEqual(viewer.host_literal("127.0.0.2"), "127.0.0.2")
        configure("--listen", "127.0.0.2", "--port", "9000")
        h = viewer.Handler.__new__(viewer.Handler)
        for host, origin, ok in [("127.0.0.2:9000", "http://127.0.0.2:9000", True),
                                 ("127.0.0.1:9000", "http://127.0.0.1:9000", True),
                                 ("127.0.0.2:9000", "http://evil.example", False),
                                 ("evil.example", None, False)]:
            h.headers = {"Host": host, **({"Origin": origin} if origin else {})}
            with self.subTest(host=host, origin=origin):
                self.assertEqual(h.origin_ok(), ok)
        configure("--listen", "::1", "--port", "9000")
        h.headers = {"Host": "[::1]:9000", "Origin": "http://[::1]:9000"}
        self.assertTrue(h.origin_ok())

    def test_delegated_modes_drop_the_access_token(self):
        configure("--auth", "header", "--listen", "127.0.0.1")
        self.assertIsNone(viewer.Handler.access)
        self.assertIsInstance(viewer.Handler.auth, viewer.proxyauth.HeaderAuth)
        configure()
        self.assertIsNone(viewer.Handler.auth)


class HeaderMode(Served):
    def test_identity_header_on_a_unix_socket(self):
        self.start("--auth", "header", "--groups-header", "X-Forwarded-Groups", "--read-scope", "ops",
                   "--base-path", "/morlet", unix=True)
        mode = stat.S_IMODE(os.stat(os.path.join(self.tmp.name, "studio.sock")).st_mode)
        self.assertEqual(mode, 0o660)
        path = "/morlet/api/assistant/status"
        self.assertEqual(self.request("GET", path)[0], 401)
        self.assertEqual(self.request("GET", path, {"X-Forwarded-User": "ana"})[0], 403)   # no group
        ok = {"X-Forwarded-User": "ana", "X-Forwarded-Groups": "viewers, ops"}
        self.assertEqual(self.request("GET", path, {**ok, "Host": "studio.example"})[0], 200)   # any Host
        status, _, page = self.request("GET", "/morlet/", ok)
        self.assertEqual(status, 200)
        self.assertIn(b"<html", page.lower())

    def test_a_stale_socket_is_replaced_and_the_group_set(self):
        path = os.path.join(self.tmp.name, "stale.sock")
        dead = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        dead.bind(path)
        dead.close()                       # the file stays, nobody listens: connecting is refused
        group = __import__("grp").getgrgid(os.getgid()).gr_name
        configure("--auth", "header", "--unix-socket", path, "--socket-group", group)
        server = viewer.UnixHTTPServer(path, viewer.Handler, group)
        self.addCleanup(server.server_close)
        st = os.stat(path)
        self.assertEqual((stat.S_IMODE(st.st_mode), st.st_gid), (0o660, os.getgid()))
        with self.assertRaisesRegex(UsageError, "no group"):
            configure("--auth", "header", "--unix-socket", path, "--socket-group", "no-such-group-morlet")
        with self.assertRaisesRegex(UsageError, "needs --unix-socket"):
            configure("--auth", "header", "--socket-group", group)

    def test_a_live_socket_is_not_replaced(self):
        self.start("--auth", "header", unix=True)
        with self.assertRaisesRegex(SystemExit, "another server"):
            viewer.UnixHTTPServer(os.path.join(self.tmp.name, "studio.sock"), viewer.Handler)
        other = Path(self.tmp.name, "file")
        other.write_text("x")
        with self.assertRaisesRegex(SystemExit, "not a socket"):
            viewer.UnixHTTPServer(str(other), viewer.Handler)

    def test_labels_need_the_label_group_and_the_page_token(self):
        self.start("--auth", "header", "--groups-header", "X-G", "--label-scope", "editors", "--allow-labels")
        body = json.dumps({"collection": "c", "label_id": 1}).encode()
        base = {"X-Forwarded-User": "ana", "Content-Type": "application/json", "X-Morlet-Token": viewer.Handler.token,
                "Host": "studio.example"}
        status, _, data = self.request("POST", "/api/retract_label", {**base, "X-G": "viewers"}, body)
        self.assertEqual(status, 403)
        self.assertIn(b"labels", data)
        editor = {**base, "X-G": "editors"}
        status, _, _ = self.request("POST", "/api/retract_label", {**editor, "X-Morlet-Token": "wrong"}, body)
        self.assertEqual(status, 403)
        status, _, _ = self.request("POST", "/api/retract_label", {**editor, "Origin": "https://evil.example"}, body)
        self.assertEqual(status, 403)
        # Past every guard the request reaches the database: none here, so the connection error comes back as 400.
        old_db = viewer.Handler.db
        self.addCleanup(setattr, viewer.Handler, "db", old_db)
        viewer.Handler.db = viewer.Database("host=/nonexistent-morlet-test dbname=x connect_timeout=1")
        status, _, data = self.request("POST", "/api/retract_label", {**editor, "Origin": "https://studio.example"},
                                       body)
        self.assertEqual(status, 400)
        self.assertIn("nonexistent-morlet-test", json.loads(data)["error"])


@unittest.skipUnless(jwt, "needs PyJWT and cryptography (tools/viewer/requirements.txt)")
class JwtMode(Served):
    def setUp(self):
        super().setUp()
        self.key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
        self.pub = os.path.join(self.tmp.name, "key.pem")
        Path(self.pub).write_bytes(self.key.public_key().public_bytes(
            serialization.Encoding.PEM, serialization.PublicFormat.SubjectPublicKeyInfo))

    def token(self, key=None, alg="RS256", **claims):
        payload = {"sub": "ana", "exp": int(time.time()) + 300, "iss": "https://idp.example", "aud": "studio",
                   "scope": "studio.read", **claims}
        payload = {k: v for k, v in payload.items() if v is not None}
        return jwt.encode(payload, key or self.key, algorithm=alg)

    def get(self, token, path="/api/assistant/status", **headers):
        h = {"Host": "studio.example", **headers}
        if token is not None:
            h["Authorization"] = "Bearer " + token
        return self.request("GET", path, h)

    def test_tokens(self):
        self.start("--auth", "jwt", "--jwt-key", self.pub, "--jwt-issuer", "https://idp.example",
                   "--jwt-audience", "studio", "--read-scope", "studio.read", "--listen", "0.0.0.0")
        self.assertIsNone(viewer.Handler.access)
        self.assertEqual(self.get(self.token())[0], 200)
        other = rsa.generate_private_key(public_exponent=65537, key_size=2048)
        for name, tok, want in [
            ("missing", None, 401),
            ("expired", self.token(exp=int(time.time()) - 3600), 401),
            ("no expiry", self.token(exp=None), 401),
            ("wrong issuer", self.token(iss="https://other.example"), 401),
            ("wrong audience", self.token(aud="other"), 401),
            ("other key", self.token(key=other), 401),
            ("no scope", self.token(scope="profile"), 403),
            ("none algorithm", jwt.encode({"sub": "ana", "exp": int(time.time()) + 300, "iss": "https://idp.example",
                                           "aud": "studio", "scope": "studio.read"}, None, algorithm="none"), 401),
            ("HMAC with the public key", jwt.encode({"sub": "ana", "exp": int(time.time()) + 300,
                                                     "iss": "https://idp.example", "aud": "studio",
                                                     "scope": "studio.read"}, b"k" * 32, algorithm="HS256"), 401),
            ("garbage", "not.a.token", 401),
        ]:
            with self.subTest(name):
                self.assertEqual(self.get(tok)[0], want)
        self.assertEqual(self.get(self.token(scope=["openid", "studio.read"]))[0], 200)   # scopes as a list

    def test_cookie_nested_claims_and_jwks(self):
        ec_key = ec.generate_private_key(ec.SECP256R1())
        jwks = {"keys": [json.loads(jwt.algorithms.ECAlgorithm.to_jwk(ec_key.public_key())) | {"kid": "k1"},
                         json.loads(jwt.algorithms.RSAAlgorithm.to_jwk(self.key.public_key())) | {"kid": "k2"}]}
        path = os.path.join(self.tmp.name, "jwks.json")
        Path(path).write_text(json.dumps(jwks))
        self.start("--auth", "jwt", "--jwt-key", path, "--jwt-cookie", "session", "--scope-claim",
                   "realm_access.roles", "--read-scope", "viewer", "--user-claim", "preferred_username")
        tok = jwt.encode({"preferred_username": "ana", "exp": int(time.time()) + 300,
                          "realm_access": {"roles": ["viewer"]}}, ec_key, algorithm="ES256", headers={"kid": "k1"})
        self.assertEqual(self.get(None, Cookie=f"session={tok}")[0], 200)
        wrong_kid = jwt.encode({"preferred_username": "ana", "exp": int(time.time()) + 300,
                                "realm_access": {"roles": ["viewer"]}}, ec_key, algorithm="ES256",
                               headers={"kid": "k2"})
        self.assertEqual(self.get(wrong_kid)[0], 401)
        b64 = lambda o: base64.urlsafe_b64encode(json.dumps(o).encode()).rstrip(b"=").decode()   # noqa: E731
        for kid in (["k1"], {"k": 1}, 7):    # unhashable or not a string: refused, never a crash
            forged = f'{b64({"alg": "ES256", "kid": kid})}.{b64({"preferred_username": "ana"})}.AAAA'
            with self.subTest(kid=kid):
                self.assertEqual(self.get(forged)[0], 401)
        no_user = jwt.encode({"exp": int(time.time()) + 300, "realm_access": {"roles": ["viewer"]}}, ec_key,
                             algorithm="ES256", headers={"kid": "k1"})
        self.assertEqual(self.get(no_user)[0], 401)

    def test_key_files_that_are_refused(self):
        priv = os.path.join(self.tmp.name, "priv.pem")
        Path(priv).write_bytes(self.key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8,
                                                      serialization.NoEncryption()))
        sym = os.path.join(self.tmp.name, "sym.json")
        Path(sym).write_text(json.dumps({"keys": [{"kty": "oct", "k": "c2VjcmV0c2VjcmV0c2VjcmV0", "kid": "s"}]}))
        bad = os.path.join(self.tmp.name, "bad.json")
        Path(bad).write_text(json.dumps({"keys": []}))
        broken = os.path.join(self.tmp.name, "broken.json")
        Path(broken).write_text("{not json")
        for path, msg in [(priv, "private key"), (sym, "symmetric"), (os.path.join(self.tmp.name, "none"), ""),
                          (bad, "JWKS"), (broken, "")]:
            with self.subTest(path=path), self.assertRaisesRegex(UsageError, "--jwt-key" + (f".*{msg}" if msg else "")):
                configure("--auth", "jwt", "--jwt-key", path)


def tearDownModule():
    configure()   # leave the handler in its default mode for other test modules


if __name__ == "__main__":
    unittest.main()
