"""The bridge's influx sink against real InfluxDB 1.x, 2.x and 3: deliver directly over HTTP, read back with `verify`,
and catch a point changed in InfluxDB. Runs only for the servers given (it writes to them; use disposable containers),
and needs MORLET_BRIDGE_TEST_DSN as test_bridge.py does:

  MORLET_TEST_INFLUX1=http://admin:adminpw@127.0.0.1:18086/plant              # 1.x: user:password@host/db
  MORLET_TEST_INFLUX2=http://127.0.0.1:18087/plant/machines?token=admintoken  # 2.x: /org/bucket?token=
  MORLET_TEST_INFLUX3=http://127.0.0.1:18181/plant?token=apiv3_...            # 3:   /db?token=
"""
import os
from pathlib import Path
import secrets
import sys
import unittest
import urllib.parse
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import cli  # noqa: E402
from test_bridge import DSN, DatabaseBase  # noqa: E402

SERVERS = {v: os.environ.get(f"MORLET_TEST_INFLUX{v}") for v in ("1", "2", "3")}


def parse(url):
    u = urllib.parse.urlsplit(url)
    base = f"{u.scheme}://{u.hostname}:{u.port}"
    parts = u.path.strip("/").split("/")
    token = urllib.parse.parse_qs(u.query).get("token", [None])[0]
    env = {"INFLUX_TOKEN": token} if token else {"INFLUX_USERNAME": u.username, "INFLUX_PASSWORD": u.password or ""}
    opts = {"db": parts[0]} if len(parts) == 1 else {"org": parts[0], "bucket": parts[1]}
    return base, opts, env


@unittest.skipUnless(DSN and any(SERVERS.values()), "needs MORLET_BRIDGE_TEST_DSN and a MORLET_TEST_INFLUX<n>")
class LiveInflux(DatabaseBase):
    def test_deliver_verify_and_catch_a_changed_point(self):
        self.append("a", 1024)
        self.b.drain(self.sid, 10)
        for v, url in SERVERS.items():
            if not url:
                continue
            with self.subTest(influxdb=v):
                base, opts, env = parse(url)
                name = f"live{v}"
                measurement = "bridge_" + secrets.token_hex(4)          # fresh, so earlier runs do not interfere
                self.b.add_sink(name, "influx", options={"url": base, "measurement": measurement,
                                                         "tags": {"site": "test"}, **opts})
                with mock.patch.dict(os.environ, {k: v for k, v in env.items() if v is not None}):
                    self.assertEqual(self.b.deliver(name), 2)
                    report = cli.verify(self.b, name, 100)
                    self.assertEqual((report["checked"], report["missing"], report["differing"]), (2, 0, 0), report)
                    # change one delivered value in InfluxDB itself: verify must notice
                    row = self.b.delivered_rows(name, 1)[1][0]
                    body = (f"{measurement},asset={row['asset']},calculation={row['calculation']},"
                            f"channel={row['channel']},site=test rms=99.0 {row['time_ns']}").encode()
                    from morlet_bridge import influx_write
                    influx_write({"url": base, **opts}, body)
                    report = cli.verify(self.b, name, 100)
                    self.assertFalse(report["ok"])
                    self.assertEqual(report["examples"][0]["fields"], ["rms"])


if __name__ == "__main__":
    unittest.main()
