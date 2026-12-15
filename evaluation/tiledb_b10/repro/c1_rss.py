"""C1 minimal repro: repeat write -> consolidate -> vacuum -> read -> delete cycles on many 1-D float64 arrays
in one process and print RSS after each cycle.  mode: shared (default ctx) | freshctx (new Ctx per cycle)."""
import ctypes, gc, shutil, sys, time
from pathlib import Path
import numpy as np, tiledb

mode, cycles, narr, n = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4])
if mode not in ("shared", "freshctx") or cycles < 1 or narr < 1 or n < 4 or n % 4:
    sys.exit("usage: c1_rss.py shared|freshctx CYCLES NARRAYS NCELLS (NCELLS a positive multiple of 4)")
root = Path("/work/c1")
libc = ctypes.CDLL("libc.so.6")

def rss():
    for l in open("/proc/self/status"):
        if l.startswith("VmRSS"): return int(l.split()[1]) / 1048576
rng = np.random.default_rng(1)
data = np.cumsum(rng.standard_normal(n)).astype(np.float64)   # smooth-ish, compressible like vibration
fl = tiledb.FilterList([tiledb.ByteShuffleFilter(), tiledb.ZstdFilter(level=3)])
print(f"tiledb-py {tiledb.__version__} core {tiledb.libtiledb.version()} mode={mode} start rss={rss():.2f} GiB", flush=True)
for c in range(cycles):
    ctx = tiledb.Ctx() if mode == "freshctx" else None
    shutil.rmtree(root, ignore_errors=True); root.mkdir(parents=True)
    t = time.time()
    for a in range(narr):
        uri = str(root / f"r{a}")
        dom = tiledb.Domain(tiledb.Dim(name="i", domain=(0, n - 1), tile=32768, dtype=np.uint64, ctx=ctx), ctx=ctx)
        tiledb.Array.create(uri, tiledb.ArraySchema(domain=dom, sparse=False, ctx=ctx,
                            attrs=[tiledb.Attr(name="v", dtype=np.float64, filters=fl, ctx=ctx)]), ctx=ctx)
        for s in range(0, n, n // 4):                      # four fragments, then consolidate
            with tiledb.open(uri, "w", ctx=ctx) as A: A[s:s + n // 4] = data[s:s + n // 4]
        tiledb.consolidate(uri, ctx=ctx); tiledb.vacuum(uri, ctx=ctx)
        with tiledb.open(uri, ctx=ctx) as A: x = A[0:n]["v"]
        assert np.array_equal(x, data)
        for k in range(10):
            with tiledb.open(uri, ctx=ctx) as A: A[k * 4096:(k + 1) * 4096]
    shutil.rmtree(root)
    del ctx; gc.collect()
    r1 = rss(); libc.malloc_trim(0); r2 = rss()
    print(f"cycle {c+1}: {time.time()-t:.1f} s  rss {r1:.2f} GiB  after malloc_trim {r2:.2f} GiB", flush=True)
