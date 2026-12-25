"""Isolates native code and commit cost from the storage/SQL work. Median of 7 after 2 warm-ups."""
import json, statistics, sys, time, numpy as np, psycopg
c = psycopg.connect(host=sys.argv[2], user="postgres", password="x", dbname="postgres", autocommit=True)
c.execute("create extension if not exists pg_morlet"); c.execute("set max_parallel_workers_per_gather=0")
g = np.random.default_rng(1); t = np.arange(4096) / 4096
x = np.round(800 * np.sin(2 * np.pi * 29 * t) + g.normal(0, 60, 4096)).astype("<f8").tobytes()
c.execute("drop table if exists k; create temp table k(s float8[], e bytea, env float8[], envb bytea, i int)")
c.execute("insert into k select s, morlet_encode_chunk(s,1), morlet_envelope(s), morlet_envelope_encode(s), i from (select morlet_float8_from_le_bytes(%s) s) z, generate_series(1,500) i", (x,))
def med(sql):
    v = []
    for _ in range(9):
        a = time.perf_counter(); c.execute(sql); v.append(time.perf_counter() - a)
    return statistics.median(v[2:])
o = {"label": sys.argv[1]}; base = med("select sum(i) from k")
for n, e in {"encode_us": "length(morlet_encode_chunk(s,1))", "decode_us": "cardinality(morlet_decode_chunk(e))", "envelope_us": "length(morlet_envelope_encode(s))", "distance_us": "morlet_envelope_distance(env,envb,30)"}.items():
    o[n] = round((med(f"select sum({e}) from k") - base) / 500 * 1e6, 2)
c.execute("drop table if exists cm; create table cm(i int)")
v = []
for i in range(400):
    a = time.perf_counter(); c.execute("insert into cm values (%s)", (i,)); v.append(time.perf_counter() - a)
o["insert_commit_ms"] = round(1e3 * statistics.median(v[50:]), 3)
v = []
for i in range(2050):
    a = time.perf_counter(); c.execute("select 1"); v.append(time.perf_counter() - a)
o["select1_ms"] = round(1e3 * statistics.median(v[50:]), 4); print(json.dumps(o))
