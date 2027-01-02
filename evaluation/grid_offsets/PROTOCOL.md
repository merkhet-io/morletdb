# Exact search across grid offsets (#156)

Freeze this synthetic engineering protocol in git before the first full sweep.
No held-out data, tuning, hypothesis test or production performance claim.
Use the shipped `xc-envelope-f16-v1` functions in morlet-core. Change no stored
bytes, search defaults or eligibility rules.

## Paired trials

For each of two signals and three durations (128, 512 and 1,536 samples),
synthesize a 4,096-sample query and four 8,192-sample recordings. Use an
integer midpoint and half-open event support. The event is either a decaying
vibration impact or a tapered acoustic chirp. At normalized position `u=i/d`
in an event of duration `d` their values are

- `exp(-5u) sin(2π · 0.13i)`
- `sin²(πu) sin(2πi · (0.04 + 0.10u))`

Each trace has independent deterministic uniform background noise in
[-0.06, 0.06). Use the same query, negative gallery and target background for
all placements within a condition. Translate the entire target waveform,
including its noise, so that comparing at the aligned start gives exactly
the same input at every placement. See the [reproduction addendum](#reproduction-addendum) for the exact noise sequence.

- Query event midpoint at 2,048. Target midpoint at `4096 + p` for every
  integer `p` from 0 to 2,047. The aligned target window starts at `2048 + p`.
- Three fixed distractors in order. Same family at half duration centered at
  4,096, same family at 1.5 times duration centered at 4,275, and other family
  at the query duration centered at 3,801.
- Use strides 2,048, 1,024 and 512 and lag fractions 0, 0.075 and 0.15.
  Each residue modulo the stride occurs equally often. Keep all 2,048
  placements for each combination, including different distances to the
  recording boundaries. The sweep has 54 cells.

## Endpoint and controls

For each recording include every complete 4,096-sample window on its grid.
Use the full precision query, encoded then decoded stored windows and
`floor(fraction × 410)` lag steps. Rank by ascending distance, recording
(distractors first, then target) and start. A top-1 hit requires the target
recording and a returned interval containing the event midpoint.

For every miss, allow one extra encoded target window at the true aligned
start, keeping all other candidates fixed. Record a grid loss if that
counterfactual repairs the miss. Report other misses separately. Keep the
per-placement outcomes. Do not equate lag radius with event recall. No
approximate candidate selection runs here, so no ANN recall is estimated.

## Cost

Report complete windows, encoded envelope payload bytes and scalar lag
products for an exhaustive scan of these four recordings. Exclude row,
index and raw storage overhead. In a separate local release run measure
envelope construction and exhaustive decode plus distance from an already
prepared query. Use the 512-sample impact at placement 1,024 and the same
gallery. For each configuration discard a warm-up, then take the median
of eleven batches, three builds or 100 scans per batch. Record host and
toolchain. These costs exclude ingestion, SQL, query preparation, I/O,
network and index maintenance. Do not extrapolate to a deployment.

## Reproduction addendum

Added after the sweep to document the generator in the measured code
(`e83e93ca`). The original protocol commit `4917d7c3` specified the noise
range and pairing but omitted the recurrence and seeds. This clarification
leaves the recorded results and all settings unchanged.

For each family and duration, restart the query at seed 1, the three
distractors in the listed order at seeds 2, 3 and 4, and the target at seed
5. For each trace generate 12,288 samples in order. Update before emitting
the first sample, with integer arithmetic for the state.

```text
state = (6364136223846793005 * state + 1) mod 2^64
noise = 0.12 * ((state >> 11) / 2^53 - 0.5)
```

Use binary64 for the noise conversion and addition. Add the event to noise
starting at sample `6144 - d/2` of the full trace. Slice the query at
`[4096, 8192)`. For a requested recording midpoint `m`, take 8,192 samples
starting at `6144 - m`. This fixes noise phase as well as event alignment.
