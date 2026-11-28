#!/usr/bin/env python3
"""Registration helper for examples/edge: installs the bridge, defines its Telegraf sink, and registers every
recording the OPC UA collector starts (a new one after each gap or restart) with the bridge, so its windows are
published. The collector itself knows nothing about the bridge.

Asset name: the part of the recording's metadata prefix before the first dot (pump-A.vibration -> pump-A), the same
name Telegraf puts on the slow tags. Window: 5,120 samples, one second at 5,120 Hz.

Recordings without an integer `start_ns` in their metadata (made by the OPC UA collector before it recorded one)
cannot be placed in time by the bridge; they are skipped and named once, not registered.
"""
import os
import sys
import time

import psycopg

sys.path.insert(0, "/opt/morlet/bridge")
from morlet_bridge import Bridge  # noqa: E402

COLLECTION, WINDOW = "public.machine", 5120


def main():
    skipped = set()                                 # named once, also across reconnects
    while True:
        try:
            with psycopg.connect(os.environ["DATABASE_URL"], autocommit=True) as conn:
                b = Bridge(conn)
                if conn.execute("SELECT to_regnamespace('morlet_bridge')").fetchone()[0] is None:
                    b.install()
                with b.transaction():
                    b.add_sink("telegraf", "line", options={"measurement": "vibration", "tags": {"site": "edge-demo"}})
                print("follow: bridge ready", flush=True)
                while True:
                    if conn.execute("SELECT to_regclass(%s)", (COLLECTION,)).fetchone()[0] is not None:
                        new = conn.execute(f"""SELECT recording_id, split_part(metadata->>'prefix', '.', 1),
                            jsonb_typeof(metadata->'start_ns') = 'number' FROM {COLLECTION} m
                            WHERE NOT EXISTS (SELECT 1 FROM morlet_bridge.sources s
                              WHERE s.collection = %s AND s.recording_id = m.recording_id)""", (COLLECTION,)).fetchall()
                        for rid, asset, timed in new:
                            if not timed:
                                if rid not in skipped:
                                    print(f"follow: skipped {rid}: no start_ns in its metadata (recorded by an older "
                                          "collector); the bridge cannot place its windows in time", flush=True)
                                    skipped.add(rid)
                                continue
                            with b.transaction():
                                sid = b.register(COLLECTION, rid, asset, "vibration", WINDOW)
                            print(f"follow: registered {rid} as source {sid} (asset {asset})", flush=True)
                    time.sleep(5)
        except (psycopg.Error, ValueError) as exc:
            print(f"follow: {exc}; retrying in 5 s", flush=True)
            time.sleep(5)


if __name__ == "__main__":
    main()
