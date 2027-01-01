"""MorletDB on PostgreSQL vs pgrust: same SQL, same morlet-core. One fresh database per run, dropped afterwards even\nafter an error; prints one JSON line."""
import hashlib, json, os, statistics, sys, threading, time
import numpy as np, psycopg
label, host, port, user, screen = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4], sys.argv[5]
R, N, FS, B, C = 6, 1 << 20, 4096.0, 1 << 16, 4096      # recordings, samples each, rate, batch, chunk
dsn = dict(host=host, port=port, user=user, password="x")
db = "mb_%d" % time.time_ns()
with psycopg.connect(**dsn, dbname="postgres", autocommit=True) as c:
    version = c.execute("select version()").fetchone()[0]
    c.execute(f"create database {db}")
c = None
try:
    con = lambda: psycopg.connect(**dsn, dbname=db, autocommit=True)
    def signal(r):
        g = np.random.default_rng(1000 + r); t = np.arange(N) / FS
        x = 800 * np.sin(2 * np.pi * (29 + r) * t) + 300 * np.sin(2 * np.pi * (157 + 3 * r) * t) + g.normal(0, 60, N)
        for s in g.integers(0, N - 2048, 120):
            x[s:s + 2048] += 4000 * np.exp(-np.arange(2048) / 300) * np.sin(2 * np.pi * 900 * t[:2048])
        return np.round(x).astype("<f8")
    sig = [signal(r) for r in range(R)]
    def lat(v):
        # p50 is the median; p95 is the nearest-rank value at index floor(0.95 * (n - 1)) of the sorted sample, with no
        # interpolation (for the 30 reads of read_1M: the 28th smallest). It reads slightly low for small samples.
        v = sorted(v); return {"p50_ms": round(1e3 * statistics.median(v), 3), "p95_ms": round(1e3 * v[int(.95 * (len(v) - 1))], 3), "n": len(v)}
    out = {"label": label, "version": version, "load1": os.getloadavg()[0]}
    c = con(); q = lambda s, *a: c.execute(s, a, prepare=True)
    c.execute("create extension pg_morlet"); c.execute(f"set morlet.exact_screen={screen}"); c.execute("set max_parallel_workers_per_gather=2")
    out["settings"] = {s: c.execute(f"show {s}").fetchone()[0] for s in ("shared_buffers", "fsync", "synchronous_commit", "work_mem", "io_method")}
    c.execute("select morlet_create_stream_collection('public','v')")
    for r in range(R): q("select morlet_start_recording('v',%s,%s,'x','g','{}',512,256,'zscore','none')", f"r{r}", FS)
    def append(r, fn, start, step, extra=""):
        v = []
        for s in range(start[0], start[1], step):
            raw = sig[r][s:s + step].tobytes(); t = time.perf_counter()
            q(f"select {fn}('v',%s,%s,%s{extra})", f"r{r}", s, raw); v.append(time.perf_counter() - t)
        return v
    # 1. single-chunk appends (each its own commit), 2. 65,536-sample batches (each its own commit)
    q("select 1"); append(0, "morlet_append_chunk_raw", (0, 20 * C), C)
    out["append_4096"] = lat(append(0, "morlet_append_chunk_raw", (20 * C, 128 * C), C))
    t = time.perf_counter(); n = 0
    v = append(0, "morlet_append_chunks_raw", (128 * C, N), B, f",{C}"); n += N - 128 * C
    for r in range(1, R): v += append(r, "morlet_append_chunks_raw", (0, N), B, f",{C}"); n += N
    out["append_65536"] = lat(v); out["append_Msamples_s"] = round(n / (time.perf_counter() - t) / 1e6, 3)
    c.execute("select morlet_enable_envelopes('v')")
    # 3. envelopes
    t = time.perf_counter(); w = sum(q("select morlet_build_envelopes('v',%s,4096,1024)", f"r{r}").fetchone()[0] for r in range(R))
    out["envelopes"] = w; out["envelopes_per_s"] = round(w / (time.perf_counter() - t))
    c.execute("vacuum analyze")
    # 4. reads, every value compared bit for bit
    def reads(cur, length, k, seed):
        g = np.random.default_rng(seed); v = []
        for _ in range(k):
            r, s = int(g.integers(R)), int(g.integers(N - length + 1)); t = time.perf_counter()
            b = cur.execute("select morlet_read_interval_raw('v',%s,%s,%s)", (f"r{r}", s, s + length), prepare=True, binary=True).fetchone()[0]
            v.append(time.perf_counter() - t); assert b == sig[r][s:s + length].tobytes(), "samples differ"
        return v
    reads(c, 4096, 50, 1); out["read_4096"] = lat(reads(c, 4096, 800, 2)); out["read_1M"] = lat(reads(c, N, 30, 3))
    def many(k, each):
        cs = []
        try:
            cs = [con() for _ in range(k)]
            for i, x in enumerate(cs): reads(x, 4096, 20, 50 + i)
            bad = []
            def job(i):
                try: reads(cs[i], 4096, each, 100 + i)
                except Exception as e: bad.append(repr(e))
            th = [threading.Thread(target=job, args=(i,)) for i in range(k)]; t = time.perf_counter()
            [x.start() for x in th]; [x.join() for x in th]; assert not bad, bad[:1]
            return round(k * each / (time.perf_counter() - t))
        finally:
            for x in cs: x.close()
    out["reads_per_s_8conn"] = many(8, 600)
    # 5. search: top 10, source recording excluded
    def search(k, seed):
        g = np.random.default_rng(seed); v = []; hits = []
        for _ in range(k):
            r, s = int(g.integers(R)), 1024 * int(g.integers((N - 4096) // 1024)); t = time.perf_counter()
            rows = q("select recording_id,start_sample,distance from morlet_search_envelope_interval('v',%s,%s,%s)", f"r{r}", s, s + 4096).fetchall()
            v.append(time.perf_counter() - t); hits.append([(a, b, float(d).hex()) for a, b, d in rows])
        return v, hits
    search(5, 7); v, hits = search(60, 8); out["search"] = lat(v)
    c.execute("set max_parallel_workers_per_gather=0"); search(3, 7); v, serial = search(40, 8); out["search_serial"] = lat(v); assert serial == hits[:40]
    h = lambda b: hashlib.sha256(b).hexdigest()[:16]
    out["hash_search"] = h(json.dumps(hits).encode())
    out["hash_chunks"] = q("select md5(string_agg(md5(encoded),'' order by recording_id,start_sample)) from v_chunks").fetchone()[0][:16]
    out["hash_envelopes"] = q("select md5(string_agg(md5(envelope),'' order by recording_id,window_size,start_sample)) from v_envelopes").fetchone()[0][:16]
    out["bytes_chunks"] = q("select pg_total_relation_size('v_chunks')").fetchone()[0]
    print(json.dumps(out))
finally:
    if c is not None: c.close()
    with psycopg.connect(**dsn, dbname="postgres", autocommit=True) as a: a.execute(f"drop database if exists {db}")
