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
- **Throttling during a build.** `get_throttled` was read only before and after each build, as the protocol says,
  so a current bit that appeared and cleared during a build would not be seen directly. The firmware's sticky bits
  would record it, though: under-voltage (0x10000), frequency capping (0x20000) and throttling (0x40000) stay set
  until reboot once they occur, and none was set after any pass. The remaining sticky bit, the soft temperature
  limit (0x80000), was already set before the run, so it cannot show an event during a build. The highest
  temperature after any build was 56.4 °C, below the Pi 3B+'s default soft limit of 60 °C.
- **Checkpoints:** one during pass 1 (base), none in the others.

## Observation: wall time varies, CPU time does not

- Backend CPU is tight within each arm: 61.4–63.2 s in base and 32.9–34.8 s in new.
- Wall time varies by up to 41 s per arm. Wall time minus backend CPU ranges from 3.7 to 43.2 s. That difference is
  elapsed time the backend did not spend on its own CPU. Storage waits on the SD card are the likely cause, given
  the WAL pattern below, but the run did not separate I/O waits from scheduling or other processes: a hypothesis,
  not a measurement.
- Four passes wrote about 53.2 MB of WAL instead of about 13.5 MB: passes 4 and 12 (base) and 6 and 10 (new). They
  are among the slowest in each arm. They were spread evenly over the arms and the order, so they widen both
  ranges without favouring either arm. We did not establish why these passes wrote four times the WAL. Full-page
  images after a checkpoint started by the container before the measurement is one candidate; the checkpoint
  counter did not change during those builds.
- The medians are **not** insensitive to these passes. With six passes per arm, each median is the mean of the
  third and fourth values, and new pass 6 (a WAL pass, 54.09 s) is one of the two in the new arm's median.
  Sensitivity, computed after the run and not pre-specified: without the four WAL passes, R = 68.59 s / 37.93 s =
  **1.81**. The pre-specified all-pass estimate, 1.51, stays the reported figure. Both are above the 1.25
  threshold, and so is every per-block ratio. The CPU ratio, which the WAL passes barely affect, is 1.91.

## Deviations

1. **Window count.** Sections 3.3 and 4 (H1) of the protocol say 13,058 windows. The correct count for 26,744,663
   samples, window 4,096 and stride 2,048 is ⌊(26,744,663 − 4,096) / 2,048⌋ + 1 = **13,057**: an arithmetic slip
   when the protocol was written. The builder determines the count, and all 12 passes agree on 13,057 with one
   digest. Read literally, H1 as written could not be met by any correct pass. We judge H1 on its substance (the
   same windows and bytes in every pass, in both arms), and that holds. The frozen text is left unchanged.
2. **H1 was checked after the run, not by the harness.** Section 4 says the run stops on any difference. `e737.sh`
   records each pass's window count, digest and representation but does not compare them or stop. We compared all
   12 records after the run (one digest, one count, one representation), so the stop rule was never needed, but the
   harness did not implement it.
3. None other. The protocol's parameters and order ran as written.

## Harness limitations found in review

The scripts in this folder are kept exactly as they ran, so they match the records. Review found limits that a
reuse should fix first:
- `setup` and `run` pass the tag into a root `sh -c` command inside a container, without validation. On this run
  the tags were `dry` and `bench`, typed by the operator on their own box.
- `run` appends to `out-TAG/passes.jsonl` without checking for an earlier run. `out-bench` was created fresh for
  this run and holds exactly passes 1–12 in order.
- `setup` logs only the first 16 hex digits of the input's SHA-256. The full digest of `b3-vibration_1.bin`, taken
  on the box after the run, is `61986127eccb936ec8c1a633240592a08399aa5b05c040a2843f9c88035b8559`. It matches the
  logged prefix.
- H1 is not enforced by the harness (deviation 2).

## Note on the protocol's description of the Lean proof

Section 1 says the stage reordering is proved in Lean. That proof (`Fft.fft_eq`) holds for any butterfly
arithmetic, but it assumes the table entries equal the old twiddles. At freeze time that premise rested on
`ScalesExactly`, which Rust tests checked for every size the code uses but Lean did not prove. It has since been
proved in a binary64 model (#742, `Binary64.table_entry_eq_binary64`, sizes up to 2^17). The values of `sin_cos`
themselves come from the platform and are outside every proof. The frozen text is left unchanged.

## What this does and does not show

- It shows the reorder matters **end to end** on edge hardware: inside PostgreSQL, with chunk decoding, row writes,
  WAL and commits included, a full envelope build of a 7-minute 64 kHz vibration recording takes about a third less
  time and about half the backend CPU.
- It covers one input, window 4,096 with stride 2,048, one machine class and PostgreSQL 18, as the protocol limits
  (section 6). It makes no claim about servers, spectra, searches or probe search. Development measurements for
  those are in #737 and #738 and are labelled as such there.
- The protocol says nothing goes into the README, the site or the paper without a separate decision. On
  2027-01-01 the owner asked for a blog post about the FFT work, which cites these results.
