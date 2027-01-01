# E737 results: envelope building inside PostgreSQL on the edge box, before and after #738

Confirmation run under the frozen protocol (`PROTOCOL.md`, frozen in `a310b6cb` before any timed pass). It ran on
2027-01-01 from 17:37 to 18:40 UTC on the edge reference box (Raspberry Pi 3B+). Records: `images.jsonl`,
`passes.jsonl` and `run.log` in this folder (home-directory paths in `run.log` shortened to `~`).

## Verdict

- **H1 (identity) holds.** All 12 passes built the same 13,057 windows: one SHA-256 over all (start_sample, envelope)
  rows, `8bdec381698c78b497e361e9813feb420c40037edc779b45743031056e7bd57a`, representation `xc-envelope-f16-v1`, SQL
  0.3.22 in both arms.
- **R = 1.51: relevant** (rule: R ≥ 1.25). The median wall time of a full build fell from 70.0 s (main, `17c5bd82`) to
  46.3 s (#738, `e425a246`).
- **Backend CPU ratio 1.91** (median 63.1 s → 33.0 s).
- 1 − 1/R = 0.34: on this box, the reorder removes about a third of the builder's wall time, and almost half of
  the CPU time its backend spends.

## Measurements

| | base (main) | new (#738) |
|---|---|---|
| wall time, s (sorted) | 66.86, 67.97, 69.21, 70.78, 79.17, 88.06 | 37.11, 37.32, 38.54, 54.09, 55.08, 78.06 |
| median wall time, s | 70.00 | 46.31 |
| backend CPU, s (sorted) | 61.35, 61.42, 63.12, 63.16, 63.20, 63.24 | 32.89, 32.96, 32.99, 33.02, 33.85, 34.82 |
| median backend CPU, s | 63.14 | 33.01 |

- **Per-block wall ratios** (mean base ÷ mean new): block 1 1.56, block 2 1.50, block 3 1.38.
- **Validity flags:** none. No pass showed a current throttling bit; every pass had only the sticky 0x80000 bit
  from earlier runs. No pass started above 51.0 °C; the warmest start was 51.0 °C. The sensitivity figure without
  flagged passes is therefore the primary figure, 1.51.
- **Checkpoints:** one during pass 1 (base), none in the others.

## Observation: wall time varies, CPU time does not

- Backend CPU is tight within each arm: 61.4–63.2 s in base and 32.9–34.8 s in new.
- Wall time varies by up to 41 s per arm. Wall time minus backend CPU ranges from 3.7 to 43.2 s. That difference is
  time the backend spent waiting, almost certainly for the SD card.
- Four passes wrote about 53.2 MB of WAL instead of about 13.5 MB: passes 4 and 12 (base) and 6 and 10 (new). They
  are among the slowest in each arm. They were spread evenly over the arms and the order, so they widen both
  ranges without favouring either arm. We did not establish why these passes wrote four times the WAL. Full-page
  images after a checkpoint started by the container before the measurement is one candidate; the checkpoint
  counter did not change during those builds.
- The primary estimand is a ratio of medians, so it is robust to these passes. The CPU ratio, which they barely
  affect, is 1.91.

## Deviations

1. **Window count.** Sections 3.3 and 4 (H1) of the protocol say 13,058 windows. The correct count for 26,744,663
   samples, window 4,096 and stride 2,048 is ⌊(26,744,663 − 4,096) / 2,048⌋ + 1 = **13,057**: an arithmetic slip
   when the protocol was written. The builder determines the count, and all 12 passes agree on 13,057 with one
   digest. H1's substance (the same windows and bytes in both arms) holds. The frozen text is left unchanged.
2. None other. The protocol's harness, parameters and order ran as written.

## What this does and does not show

- It shows the reorder matters **end to end** on edge hardware: inside PostgreSQL, with chunk decoding, row writes,
  WAL and commits included, a full envelope build of a 7-minute 64 kHz vibration recording takes about a third less
  time and about half the backend CPU.
- It covers one input, window 4,096 with stride 2,048, one machine class and PostgreSQL 18, as the protocol limits
  (section 6). It makes no claim about servers, spectra, searches or probe search. Development measurements for
  those are in #737 and #738 and are labelled as such there.
- The protocol says nothing goes into the README, the site or the paper without a separate decision. On
  2027-01-01 the owner asked for a blog post about the FFT work, which cites these results.
