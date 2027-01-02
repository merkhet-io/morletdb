"""Recount all #156 cells and independently check every ranking with NumPy."""
import csv
from itertools import product
from pathlib import Path

import numpy as np

HERE = Path(__file__).parent
W = 4096
SETTINGS = list(product((2048, 1024, 512), (0.0, 0.075, 0.15)))
EVENTS = list(product(("impact", "chirp"), (128, 512, 1536)))


def signal(family, d, state):
    noise = np.empty(3 * W)
    for i in range(len(noise)):
        state = (6364136223846793005 * state + 1) % (1 << 64)
        noise[i] = 0.12 * ((state >> 11) / 2**53 - 0.5)
    i = np.arange(d)
    u = i / d
    if family == "impact":
        event = np.exp(-5*u) * np.sin(2*np.pi*0.13*i)
    else:
        event = np.sin(np.pi*u)**2 * np.sin(2*np.pi*i*(0.04+0.10*u))
    start = 3*W//2 - d//2
    noise[start:start+d] += event
    return noise


def z(x):
    return (x - x.mean()) / x.std()


def envelope(x, stored):
    spectrum = np.fft.fft(z(x))
    spectrum[1:W//2] *= 2
    spectrum[W//2+1:] = 0
    magnitude = np.abs(np.fft.ifft(spectrum))
    smooth = np.convolve(magnitude, np.ones(50)/50, mode="same")
    env = z(smooth[::10])
    return z(env.astype(np.float16).astype(np.float64)) if stored else env


def reference(family, d, placements):
    """Use full correlations, independent window slices and ordinary tuple sorting."""
    q = envelope(signal(family, d, 1)[W:2*W], False)
    other = "impact" if family == "chirp" else "chirp"
    # Origins in the full generated traces, relative to their aligned start.
    negatives = [(signal(family, d//2, 2), 2048), (signal(family, 3*d//2, 3), 2048-179),
                 (signal(other, d, 4), 2048+295)]
    target = signal(family, d, 5)

    def correlation(x, start):
        return np.correlate(q, envelope(x[start:start+W], True), "full") / len(q)

    aligned = correlation(target, W)
    for p in placements:
        windows = [(rid, start, correlation(x, origin+start))
                   for rid, (x, origin) in enumerate(negatives + [(target, 2048-p)])
                   for start in range(0, W+1, 512)]
        for stride, fraction in SETTINGS:
            lag = int(len(q)*fraction)

            def score(corr):
                return 1 - max(corr[len(q)-1-lag:len(q)+lag])

            options = [(score(corr), rid, start) for rid, start, corr in windows if start % stride == 0]
            _, rid, start = min(options)
            if rid == 3 and start <= W+p < start+W:
                code = "H"
            elif min(options + [(score(aligned), 3, 2048+p)]) < min(options):
                code = "G"
            else:
                code = "M"
            yield stride, fraction, p, code


def main():
    with (HERE / "placements.csv").open() as f:
        rows = list(csv.DictReader(f))
    outcomes = {}
    for row in rows:
        key = (row["family"], int(row["duration"]), int(row["stride"]), float(row["fraction"]))
        codes = row["placements"]
        assert key not in outcomes and len(codes) == 2048 and set(codes) <= set("HGM")
        assert "G" not in codes[::key[2]]
        for code, name in zip("HGM", ["hits", "grid_losses", "other_misses"]):
            assert codes.count(code) == int(row[name])
        outcomes[key] = codes
    assert set(outcomes) == {event + setting for event in EVENTS for setting in SETTINGS}
    checked = 0
    for family, duration in EVENTS:
        for stride, fraction, p, code in reference(family, duration, range(2048)):
            key = family, duration, stride, fraction
            assert outcomes[key][p] == code, (key, p)
            checked += 1
    print(f"Verified {checked} rankings with NumPy.")
    with (HERE / "cost.csv").open() as f:
        costs = list(csv.DictReader(f))
    assert [(int(r["stride"]), float(r["fraction"])) for r in costs] == SETTINGS
    for (stride, fraction), row in zip(SETTINGS, costs):
        n = 4*(1 + W//stride)
        lag = int(410*fraction)
        assert int(row["lag_steps"]) == lag and int(row["windows"]) == n
        assert int(row["payload_bytes"]) == 821*n
        assert int(row["products"]) == n*sum(410-abs(k) for k in range(-lag, lag+1))
        codes = "".join(outcomes[event + (stride, fraction)] for event in EVENTS)
        print(stride, fraction, codes.count("H"), codes.count("G"), codes.count("M"))


if __name__ == "__main__":
    main()
