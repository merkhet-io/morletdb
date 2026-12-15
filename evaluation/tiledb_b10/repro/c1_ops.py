"""C1 narrowing: one operation repeated per array, default (shared) context. ops: open | write | settle | read"""
import ctypes, gc, shutil, sys, time
from pathlib import Path
import numpy as np, tiledb
op, cycles, narr, n = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4])
if op not in ("open", "read", "write", "settle") or cycles < 1 or narr < 1 or n < 4096:
    sys.exit("usage: c1_ops.py open|read|write|settle CYCLES NARRAYS NCELLS (NCELLS at least 4096)")
root = Path("/work/c1"); libc = ctypes.CDLL("libc.so.6")
def rss():
    for l in open("/proc/self/status"):
        if l.startswith("VmRSS"): return int(l.split()[1]) / 1024
data = np.cumsum(np.random.default_rng(1).standard_normal(n))
fl = tiledb.FilterList([tiledb.ByteShuffleFilter(), tiledb.ZstdFilter(level=3)])
ctx = tiledb.Ctx()   # separate setup context, so setup does not touch the default one
shutil.rmtree(root, ignore_errors=True); root.mkdir(parents=True)
uris = []
for a in range(narr):
    uri = str(root / f"r{a}"); uris.append(uri)
    dom = tiledb.Domain(tiledb.Dim(name="i", domain=(0, n - 1), tile=32768, dtype=np.uint64, ctx=ctx), ctx=ctx)
    tiledb.Array.create(uri, tiledb.ArraySchema(domain=dom, sparse=False, ctx=ctx,
                        attrs=[tiledb.Attr(name="v", dtype=np.float64, filters=fl, ctx=ctx)]), ctx=ctx)
    with tiledb.open(uri, "w", ctx=ctx) as A: A[:] = data
del ctx; gc.collect(); libc.malloc_trim(0)
print(f"op={op} arrays={narr} start {rss():.0f} MiB", flush=True)
for c in range(cycles):
    t = time.time()
    for uri in uris:
        if op == "open":
            with tiledb.open(uri) as A: pass
        elif op == "read":
            with tiledb.open(uri) as A: A[0:4096]
        elif op == "write":
            with tiledb.open(uri, "w") as A: A[0:4096] = data[:4096]
        elif op == "settle":
            with tiledb.open(uri, "w") as A: A[0:4096] = data[:4096]
            tiledb.consolidate(uri); tiledb.vacuum(uri)
    gc.collect(); libc.malloc_trim(0)
    print(f"cycle {c+1}: {time.time()-t:.1f} s  rss {rss():.0f} MiB", flush=True)
