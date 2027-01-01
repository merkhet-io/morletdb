# E737: envelope building inside PostgreSQL on the edge box, before and after the FFT loop reorder

**Status: frozen by the commit that adds this file, before any timed pass on the benchmark input.** The dry run in
section 5 ran before the freeze and used a different input. Nothing in this file may change after the benchmark
run starts. Deviations are recorded in RESULTS.md; they never change a criterion.

## 1. Question

PR #738 (issue #737) reorders the loops of the shared radix-2 FFT in `morlet-core` and reads twiddles from a table.
Its output is bit-identical. This is checked by tests and, for the stage reordering, proved in Lean.

Standalone development measurements found the FFT about 2× faster at n = 4096 on the Pi 3B+, and
`morlet_core::envelope::envelope` about 2.3× faster there. Both were measured outside PostgreSQL.

**Question:** how much faster is envelope building **inside PostgreSQL** (`morlet_build_envelopes`) on the edge
reference box? Inside the database the builder also reads and decodes chunks, writes rows and WAL, and commits. The
answer says whether the change matters to an operator on edge hardware, and what share of the builder the FFT is.

## 2. Arms, build and machine

| arm | source | image |
|---|---|---|
| base | `17c5bd82` (main when #738 was opened) | `morletdb:e737-base` |
| new | `e425a246` (head of #738; its Rust code equals `954f673d`) | `morletdb:e737-new` |

**Build:**
- Both images come from `deploy/Dockerfile`, built for `linux/arm64` from `git archive` of each revision: PostgreSQL 18.7, Rust 1.99.0, cargo-pgrx 0.19.3.
- The extension SQL files are byte-identical in both images (SQL 0.3.22). Only `pg_morlet.so` differs.
- Image IDs and the SHA-256 of each `pg_morlet.so` are recorded in `images.jsonl` before the first pass.

**Machine:** the edge reference box, a Raspberry Pi 3B+ (4× Cortex-A53, 1 GB RAM, SD card), the same box as B9's Pi passes.
- Each database runs with `docker run --network none --cpus 1 --memory 512m`. The image's entrypoint sizes `shared_buffers` for the memory limit (#466).
- Every PostgreSQL setting is the image default, identical in both arms. This includes checkpoints, so WAL and checkpoint work are part of what is measured, as an operator would see it.

## 3. Workload and procedure

**3.1 Input.** B3's benchmark channel `vibration_1` as built for B6/B9 (`b3-vibration_1.bin`: 26,744,663 samples, 6,579 chunk records, quantum 1.0, acquisitions concatenated in B3's file order). It is recorded as one recording at 64 kHz.
- This is real machine vibration.
- It was timed before only as codec input (B6, B9); it was never used for envelope building or for developing #738.
- It is stored as 4,096-sample chunks, the default.

**3.2 Setup, once.**
- Loading uses the base image: `load.py` streams the input through `COPY` into a staging table, then `morlet_append_chunk` appends the records in order.
- Then `VACUUM (ANALYZE)` on the chunks and `CHECKPOINT`. The data directory is kept as a tar snapshot.
- Both arms start every pass from a fresh copy of this snapshot. The extension version is the same, so the same data directory is valid for both images.

**3.3 Build.** `morlet_build_envelopes('public.e737', 'rec', 4096, 2048, 64)` is called in a loop, committing after each call, until it returns 0. That gives 13,058 windows of 4,096 samples with stride 2,048 and batches of 64: CW1's parameters (`evaluation/external_worker/cw1.py`).
- Each build runs in one session, measured from that session:
  - wall time: `clock_timestamp()`;
  - backend CPU: user+system from `/proc/self/stat`;
  - WAL bytes: `pg_stat_wal`;
  - checkpoints: `pg_stat_checkpointer`.
- Afterwards the same session computes the window count and the SHA-256 of all (start_sample, envelope) rows in order. This is outside the timed part.

**3.4 Passes.**
- The order is A-B-B-A (base, new, new, base), in **3 blocks**: 12 passes, 6 per arm.
- Each pass restores the snapshot, starts the arm's container, and reads every chunk twice so the page cache is warm alike. It then waits until the SoC temperature is at or below 50.0 °C (at most 30 min) and runs the timed build.
- Temperature, `get_throttled` and load average are recorded before and after each build.
- No other workload runs on the box during the run. Its own services are left as they are and recorded.

## 4. Measures and decision rules (fixed before the benchmark run)

**H1, identity (must hold).** All 12 passes produce 13,058 windows with the same SHA-256, and both arms report `xc-envelope-f16-v1`. Any difference is a defect of #738: the run stops and #738 must not be merged.

**Primary estimand.** R = median wall time of the 6 base passes ÷ median wall time of the 6 new passes. Reported with both ranges and the per-block ratios.

**Relevance, decided by R:**
- R ≥ 1.25: **relevant** on edge hardware. Envelope building inside the database is at least 25% faster.
- 1.05 ≤ R < 1.25: **measurable but minor.**
- R < 1.05: **not relevant** end to end. The FFT is a small share of the builder there.

**Secondary (reported, no decision):**
- The same ratio for backend CPU seconds.
- WAL bytes and checkpoint counts per pass. WAL bytes are expected to be nearly equal across arms, because the rows are identical; the dry run showed differences of about 1% from background activity (hint bits, statistics).
- The implied share of builder wall time that the FFT reorder removed: 1 − 1/R.

**Validity flags.** A pass is flagged if, during its build, `get_throttled` shows a current-state bit (0x1, 0x2, 0x4 or 0x8), or if its start temperature is above 51.0 °C.
- The primary estimand uses all passes.
- A sensitivity figure without flagged passes is reported next to it.
- The sticky bit 0x80000 from earlier runs is not a current-state bit.

## 5. Dry run (before the freeze, not reported as a result)

The harness was exercised on B3's `force` channel (`b3-force.bin`, 1,664,202 samples) with one block: load, snapshot, four passes, identity check. Its only purpose is to find harness faults. Its timings are not part of any result and did not influence the criteria above, which were written before it ran.

It ran on 2027-01-01 and found no harness fault:
- all four passes produced 811 windows with one SHA-256, and `images.jsonl` was complete;
- the only change made after it is the wording of the WAL expectation in section 4, a secondary measure without a decision.

Its records stay on the box and are not published.

## 6. Not claimed

- One input, one window size and stride, one machine class, PostgreSQL 18.
- No claim about servers, other CPUs, searches, spectra or the real-input transform (#737, second step). No claim about builder throughput with probe search enabled (not enabled here).
- Results go into RESULTS.md next to this file and into #738. Nothing goes into the README, the site or the paper without a separate decision.

## Files

- `e737.sh`: driver on the box (`setup INPUT TAG`, `run TAG BLOCKS`).
- `load.py`: chunk file to `COPY` rows, with bit-exact float text.
- `RESULTS.md` and the records `images.jsonl`, `passes.jsonl`, `run.log`: added after the run.
