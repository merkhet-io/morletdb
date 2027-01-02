# E1: what polling and subscriptions do to a PLC waveform (Apache PLC4X)

Status: **DRAFT for the owner's review** (2026-12-18). Not frozen: nothing below has been measured. A dry run comes
first and is not counted; every change it causes is recorded under "Dry-run changes" before freezing. Changes after
freezing are dated amendments at the end.

## Question

When a client reads a 1 kHz waveform from a PLC-like device through Apache PLC4X, by polling (Modbus TCP) or by
subscription (OPC UA), how much of the waveform arrives, how far are its timestamps from the device's own sample
times, and what does that do to a spectrum feature and to similarity search, compared with capturing every sample
in the device's own cycle?

And, as a check of MorletDB's own claims: when the received stream is imported with its client timestamps, do the
time anchors' reported uncertainties cover the true sample times, and is every lost stretch a visible gap, never
interpolated?

## Why

Polling a PLC at its own interval, out of step with the PLC cycle, is still the common way to collect PLC data.
Values between polls are lost and the timestamps carry the poll's jitter. That is widely said and rarely measured on
a waveform with a known ground truth. MorletDB stores waveforms losslessly with time anchors and their uncertainty,
so the study measures both what the collection path loses and whether MorletDB reports it honestly.

## Setup

- **The device (software, no PLC hardware).** A small server with a 1 ms cycle on its own monotonic clock. At sample
  index n it exposes:
  - the value x[n] as an INT16 count;
  - a 32-bit cycle counter n, read in the same request as the value (Modbus: three consecutive holding registers,
    one function-3 read; OPC UA: two variables in one subscription).

  x[n] is a deterministic function of n (below), so the ground truth is regenerated, never logged. Implementations:
  Modbus TCP with `pymodbus`; OPC UA with `open62541` or `asyncua`, chosen in the dry run by whichever holds the
  1 ms cycle. Both pinned by version in a Docker image recorded at freezing.
- **The client: Apache PLC4X 1.0.0** (`plc4j-api`, `plc4j-driver-modbus`, `plc4j-driver-opcua`; Maven Central,
  published 2026-09-03). A small Java program in a pinned `eclipse-temurin` image (digest recorded at freezing).
  For every value received it writes the counter, the value, the client receive time (`CLOCK_REALTIME`, ns) and,
  for OPC UA, the source and server timestamps. PLC4X is used as documented, with no patches.
- **The signal** (seeded, at 1 kHz, INT16 counts):
  - a 50 Hz fundamental and its 2nd and 3rd harmonics;
  - a bearing-fault pattern: an impulse train at 87.3 Hz with decaying 240 Hz ringing, amplitude-modulated at 1 Hz;
  - white noise of about 1% of full scale;
  - every 60 s, a 2 s "event" with the fault amplitude doubled, used as the search query.
- **Arms** (each 600 s, the device restarted between arms):

  | arm | client path | requested rate |
  |---|---|---|
  | R | reference: the device's own samples (what a PLC that writes its own time series would deliver) | every cycle |
  | M1 | Modbus TCP polling | every 1 ms |
  | M10 | Modbus TCP polling | every 10 ms |
  | U1 | OPC UA subscription, sampling 1 ms, publishing 100 ms, queue 1,000 | every cycle |
  | U10 | OPC UA subscription, sampling 10 ms, publishing 100 ms, queue 100 | every 10 ms |

- **Placement** (both reported, never mixed):
  - **L (loopback):** device and client on the same Raspberry Pi 3B+, the best case;
  - **N (network):** device on the Pi, client on a second machine on the same wired LAN.

  Each arm runs three times per placement, in a seeded random order.

## Measures (per arm, run and placement)

1. **Coverage:** the fraction of the device's counter values received, plus duplicates, longest run of missing
   counters, and counters received out of order.
2. **Value correctness:** whether every received (counter, value) pair equals x[counter]. Expected to hold; a
   failure is a defect and stops the study.
3. **Timestamp error:**
   - client receive time minus the device's sample time n·1 ms, after removing the best constant offset per run
     (the two clocks are not synchronised in N);
   - the p50, p99 and maximum of that error, and its spread across the run;
   - for OPC UA, the same for the source timestamp.
4. **What a historian would store:** the received values on the client's timestamps, put on a 1 kHz grid by
   zero-order hold, compared with the truth by:
   - RMS error;
   - the envelope spectrum's amplitude at the fault frequency (87.3 Hz) and its first two harmonics, relative to
     the reference arm;
   - the strongest spectral line that is not in the signal.
5. **Search:**
   - The reference and each arm's 1 kHz series are stored in MorletDB, the arm's as received (not resampled), with
     its client timestamps imported through the line-protocol importer's anchor logic.
   - For each of the ten events, `morlet_search_similar` finds the ten most similar windows (window 512 samples).
   - Reported: the overlap with the reference's top 10 (recall@10) and how far each arm's query window lies from
     the event's true samples.
6. **MorletDB's own reporting** (the checks):
   - **C1:** for every received sample, the anchor mapping's reported uncertainty covers its true time:
     |`morlet_sample_utc`(n) − true time| ≤ the reported uncertainty, with the run's constant offset removed.
   - **C2:** every missing stretch of two or more counters appears as a break in the time axis, or as a jump that
     `locate_time` reports, never as samples MorletDB made up.

## Pass and fail

E1 compares collection paths; the descriptive measures 1, 3, 4 and 5 have no pass/fail, and are reported in full.
Two things can fail:

- **Measure 2 (value correctness):** any mismatch stops E1 and is reported as a defect: of the device, of PLC4X or
  of the study's client.
- **MorletDB's checks:**
  - **C1** holds if at least 99.9% of received samples per run are covered and none is off by more than twice its
    reported uncertainty.
  - **C2** holds if every missing stretch of two or more counters is visible.

  A failure of C1 or C2 is a MorletDB defect: it is filed and reported at the top of the results, with its figures.

**Expected, stated in advance** (not criteria):
- M10 and U10 receive about 10% of the samples by design.
- M1 receives fewer than all, with gaps and duplicates.
- U1 receives most samples, but with timestamps bunched at the publishing interval.
- Only R keeps the fault line at its true amplitude.

## Budget

Dry run: one day. Study: 5 arms × 2 placements × 3 runs × about 12 minutes ≈ 6 hours plus setup. Analysis: one
day.

## Results

`evaluation/plc4x_e1/results/` (raw client logs, the device image and client image digests, the PLC4X version and
the per-run tables) and `RESULTS.md`, labelled as a software study.

## Not covered

- **No PLC hardware and no vendor's PLC behaviour.** Real PLCs have other cycle jitter, communication
  priorities and request limits. A run on real hardware (for example a Beckhoff controller with ADS notifications of
  oversampled arrays, which PLC4X 1.0.0 also supports) is a separate study.
- **No load on the device or the network** beyond the study itself.
- **Not a judgement of PLC4X's quality.** The study measures the protocols' read models (polling, subscription) as
  PLC4X exposes them; PLC4X's own defects, if any are found, are reported upstream.
- **ADS and S7:** not in E1.

## Dry-run changes (recorded before freezing)

(none yet)

## Amendments

(none)
