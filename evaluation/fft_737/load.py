#!/usr/bin/env python3
"""E737 loader: stream a B9 chunk file as COPY rows (start_sample, float8[] samples) to stdout.

Chunk file: records of (u32 LE sample count, f64 LE quantum, count f64 LE samples), one per stored chunk
(evaluation/speed_b9/b9codec). Samples are written with repr(), the shortest text that parses back to the same
double, so PostgreSQL's float8 input reads every value bit for bit.

  python3 load.py INPUT.bin | psql -c "\\copy e737_stage FROM STDIN"
"""
import struct
import sys

path = sys.argv[1]
out = sys.stdout
start = 0
with open(path, "rb") as f:
    while True:
        head = f.read(12)
        if not head:
            break
        n, _quantum = struct.unpack("<Id", head)
        values = struct.unpack(f"<{n}d", f.read(8 * n))
        # COPY text format: the array literal needs no escaping (digits, sign, '.', 'e', ',').
        out.write(f"{start}\t{{{','.join(repr(v) for v in values)}}}\n")
        start += n
sys.stderr.write(f"{path}: {start} samples\n")
