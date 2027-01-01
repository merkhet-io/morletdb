"""Development comparison of two local servers with pg_morlet already installed."""
from contextlib import ExitStack
from statistics import median
import sys
import time

import psycopg


def measure(c, n):
    # Populate only the tables the summary reads. Every segment is a
    # nonoverlapping 16-sample interval with its own occurrence.
    c.execute("""
        SELECT morlet_create_stream_collection('public','rank_trial');
        SELECT morlet_enable_context('rank_trial');
        SELECT morlet_start_recording('rank_trial','s',4096,'x','V','{}',512,256,'none','none')
    """)
    c.execute("SELECT morlet_append_chunk('rank_trial','s',0,ARRAY(SELECT "
              "sin(i*0.151)*(1+0.3*sin(i*0.003))+sin(i*0.63) FROM generate_series(0,%s) i))",
              (16*(n+1)-1,))
    c.execute("""
        INSERT INTO rank_trial_ctx_segments(recording_id,start_sample,end_sample,context,occurrence,ctx_ids,spec)
        SELECT 's',16*j,16*j+16,'{"block":"A"}',jsonb_build_object('part',j),'{}','{}'
        FROM generate_series(0,%s) j ORDER BY j
    """, (n,))
    c.execute("""
        INSERT INTO rank_trial_ctx_values
        SELECT segment_id,'simple-v1',morlet_simple_values(ARRAY(SELECT
          sin(i*0.151)*(1+0.3*sin(i*0.003))+sin(i*0.63) FROM generate_series(start_sample,end_sample-1) i),4096)
        FROM rank_trial_ctx_segments
    """)
    c.execute("ANALYZE rank_trial_ctx_segments")
    c.execute("ANALYZE rank_trial_ctx_values")
    query = "SELECT * FROM morlet_compare_summary('rank_trial',1)"
    row = c.execute(query).fetchone()
    assert row[6] == n and row[7] == 'ok', row
    times = []
    for _ in range(5):
        start = time.perf_counter_ns()
        actual = c.execute(query).fetchone()
        times.append((time.perf_counter_ns()-start)/1e6)
        assert actual == row
    return row, median(times)


def main(old, new):
    with ExitStack() as stack:
        servers = [stack.enter_context(psycopg.connect(url, autocommit=True)) for url in (old,new)]
        for c in servers:
            print(c.execute("SELECT extversion FROM pg_extension WHERE extname='pg_morlet'").fetchone())
        for n in (200, 1000, 2000):
            results = []
            for c in servers:
                with c.transaction(force_rollback=True):
                    results.append(measure(c,n))
            assert results[0][0] == results[1][0], results
            print(n, "rows, median milliseconds", *(round(t,3) for _, t in results))


if __name__ == "__main__":
    main(*sys.argv[1:])
