#!/usr/bin/env python3
"""Amendment B9.3 (draft): split a B9 input into K parts of consecutive whole chunks, without changing a byte.

  python3 -I split_input.py INPUT.bin K OUT_DIR

A B9 input is a sequence of chunk records (u32 sample count n, f64 quantum, then n f64 LE samples). Part i gets
chunks [i*N/K, (i+1)*N/K); concatenated, the parts are the input byte for byte (checked before writing). Prints
each part's name, chunk count, samples and SHA-256. Standard library only."""
import hashlib
import os
import struct
import sys


def records(b):
    i, out = 0, []
    while i < len(b):
        (n,) = struct.unpack_from("<I", b, i)
        j = i + 12 + 8 * n
        if j > len(b):
            raise SystemExit("truncated chunk record")
        out.append((i, j, n))
        i = j
    return out


def main(path, k, out):
    b = open(path, "rb").read()
    rec = records(b)
    name = os.path.basename(path).rsplit(".", 1)[0]
    cuts = [len(rec) * i // k for i in range(k + 1)]
    parts = [b[rec[cuts[i]][0]:rec[cuts[i + 1] - 1][1]] for i in range(k)]
    if b"".join(parts) != b:
        raise SystemExit("parts do not add up to the input")
    os.makedirs(out, exist_ok=True)
    for i, p in enumerate(parts):
        fn = f"{name}.part{i + 1}of{k}.bin"
        open(os.path.join(out, fn), "wb").write(p)
        n = sum(r[2] for r in rec[cuts[i]:cuts[i + 1]])
        print(fn, cuts[i + 1] - cuts[i], n, hashlib.sha256(p).hexdigest())


if __name__ == "__main__":
    main(sys.argv[1], int(sys.argv[2]), sys.argv[3])
