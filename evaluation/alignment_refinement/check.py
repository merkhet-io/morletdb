"""Independently verify the #791 Rust counts and compare both baselines with #156."""
import csv
import sys
from itertools import product
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from grid_offsets.check import EVENTS, W, envelope, signal  # noqa: E402

SETTINGS = list(product((0.075, 0.15), (1, 2, 5, 12)))
METRICS = ("coarse_hits", "hits", "gained", "lost", "dense_hits", "same_winner",
           "dense_hits_lost", "dense_miss_hit", "near", "extra_windows", "raw_bytes")


def verify_case(family, duration, original):
    q = envelope(signal(family, duration, 1)[W:2*W], False)
    other = "impact" if family == "chirp" else "chirp"
    totals = {key: [0] * len(METRICS) for key in SETTINGS}

    def scores(x, start):
        g = envelope(x[start:start+W], True)
        corr = np.correlate(q, g, "full") / len(q)
        center = len(q) - 1
        return {f: 1 - max(corr[center-lag:center+lag+1])
                for f, lag in [(0.075, 30), (0.15, 61)]}

    traces = [(signal(family, duration//2, 2), 2048),
              (signal(family, 3*duration//2, 3), 2048-179),
              (signal(other, duration, 4), 2048+295)]
    distances = {(i, j): scores(x, start+j) for i, (x, start) in enumerate(traces)
                 for j in range(0, W+1, 512)}
    target = signal(family, duration, 5)
    for offset in range(2048):
        # The source event is centered at 3W/2. Cropping shifts it to
        # midpoint in the trace, so the two starts move in opposite directions.
        midpoint = W + offset
        crop_start = 3 * W // 2 - midpoint
        aligned_start = midpoint - W // 2
        for j in range(0, W+1, 512):
            distances[3, j] = scores(target, crop_start + j)
        coarse = [key for key in distances if key[1] % 2048 == 0]

        def hit(key):
            rid, start = key
            return rid == 3 and start <= midpoint < start + W

        def final(key):
            return distances[key][0.075], key

        base = min(coarse, key=final)
        dense = min(distances, key=final)
        assert hit(base) == (original[family, duration, 2048][offset] == "H")
        assert hit(dense) == (original[family, duration, 512][offset] == "H")
        for selector, budget in SETTINGS:
            picked = sorted(coarse, key=lambda k: (distances[k][selector], k))[:budget]
            # Filter the entire dense set by proximity to a selected start. This
            # independently checks Rust's explicit offset enumeration at the edges.
            eligible = [k for k in distances if k in coarse or any(
                k[0] == i and abs(k[1]-j) <= 1024 for i, j in picked)]
            winner = min(eligible, key=final)
            assert (winner == dense) == (dense in eligible)
            if budget == 12:
                assert len(eligible) == 36 and winner == dense
            near = any(i == 3 and abs(j - aligned_start) <= 300 for i, j in eligible)
            extra = len(eligible) - len(coarse)
            before, after, fine = map(hit, (base, winner, dense))
            row = (before, after, after and not before, before and not after,
                   fine, winner == dense, fine and not after, after and not fine,
                   near, extra, extra*W*8)
            counts = totals[selector, budget]
            for i, value in enumerate(row):
                counts[i] += value
    return totals


def main():
    if not __debug__:
        raise SystemExit("Run without -O so that verification assertions are enabled.")
    with (HERE.parent / "grid_offsets" / "placements.csv").open() as f:
        original = {(r["family"], int(r["duration"]), int(r["stride"])): r["placements"]
                    for r in csv.DictReader(f) if float(r["fraction"]) == 0.075}
    with (HERE / "results.csv").open() as f:
        rows = list(csv.DictReader(f))
    expected = {(r["family"], int(r["duration"]), float(r["selector"]), int(r["budget"])):
                [int(r[name]) for name in METRICS] for r in rows}
    assert len(rows) == len(expected) == len(EVENTS)*len(SETTINGS)
    for family, duration in EVENTS:
        actual = verify_case(family, duration, original)
        for (f, k), row in actual.items():
            key = family, duration, f, k
            assert row == expected[key], (key, row, expected[key])
    print("Both baselines and all 48 rows agree. Totals across six cases follow.")
    print("selector,budget," + ",".join(METRICS))
    for f, k in SETTINGS:
        combined = zip(*(expected[family, d, f, k] for family, d in EVENTS))
        print(f, k, *map(sum, combined), sep=",")


if __name__ == "__main__":
    main()
