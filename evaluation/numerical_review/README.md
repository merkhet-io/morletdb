# Numerical review development experiments

All inputs are synthesized locally. These are engineering checks and exploratory measurements.
No held-out data or confirmation claims. Keep the existing chunk and envelope formats unchanged.

- **#768.** Compare Grizzbit 1 with the same encoder refining only the final partition writer. Use 32 chunks of 4,096 samples per family, quantized sinusoids, sparse spikes, constant levels, signed zeros and floating noise. Check every decoded bit and measure total sealed bytes and median batch encode time over seven alternating trials. Check the three-candidate minimum against exhaustive search including escape separately.
- **#766 and #767.** Use 4,096 Hz and integer-bin carriers. Compare zero-extended 50-point averaging to valid-tap normalization, with and without a centered anti-alias FIR before decimation. Measure the first and last three positions' share of squared normalized energy, relative interior variation, and modulation leakage before and after z-scoring. Check shifted synthetic pulses and genuine window-edge pulses separately. Measure costs with a reused filter. These are representation diagnostics only. A task-level study needs a frozen protocol, independent real events, lag and event labels and separate exact and ANN baselines.
- **#763 and #764.** Compare the existing SQL summary on beta.12 and the revised extension on one synthetic context at 200, 1,000 and 2,000 history rows. Check returned fields, then report medians of five warm local calls after one warm-up. This includes history loading and spread estimation. Synthetic values are for timing only.

## Supplemental development controls

These were specified after the first boundary, SQL and writer measurements. Use no confirmation data.

- Time the Rust ranking work alone with four of eight columns active and unit spreads, and then the second score with all eight spreads. Include the old repeated deviations and the discarded second rank. Compare every field against the previous source, alternate order and take the median of five trials at the SQL study sizes.
- Compare unmodulated on-bin and half-bin carriers, short bursts and modulation at 25.6 and 384 Hz across 512, 2048, 4096 and 32768 samples. Shift the carrier phase by raw offsets 0 through 9. Count when a diagnostic of interior coefficient of variation below 1e-10 would flag a match. Keep the scores available even when flagged. Compare the 384 Hz query with its 25.6 Hz alias and a 32 Hz control using exact scoring. These synthetic pairs have distinct modulation frequencies. They supply no real event labels.

See [development results and commands](RESULTS.md).
