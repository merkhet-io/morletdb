# Study B9: Grizzbit 2.2 speed, no format change — protocol (FROZEN)

**FROZEN 2026-11-16** in the commit that adds this file, on branch `perf/394-simd-lpc` on top of `345eb26` (the
#394 speed work merged with main at `9361aba`, which includes #507). The criteria are the done criteria of #394 as
the owner amended them on 2026-11-16. Everything else here (inputs, arms, tolerances, order, statistics) is fixed
now, before any benchmark input has been read by any build of the #394 work.

**Local and unpublished.** The branch is not pushed. Nothing of B9 is pushed or cited before the owner approves.
The owner reviews this protocol before the run. A change after that review is allowed only as a dated amendment
in section 10, written before any benchmark input is read. After the first benchmark input is read, nothing above
section 10 changes.

**Labels.** Every figure quoted here from the #394 commits or their logs is a **development measurement** on
development and synthetic inputs (KA09 of B3's development set, three synthetic inputs). None is a result.

## 1. Question

Grizzbit 2.1 (chunk format version 5) passed B6 with thin speed margins, and on the Raspberry Pi 3B+ it decodes
the B3 phase currents at about 4.6 M samples/s (development, `evaluation/codec_g21`). #394 changes only the
implementation, not the format:
- a SIMD LPC prediction kernel (NEON; SSE2 or AVX2 chosen at run time) with a narrow i32 path;
- first-occurrence slots through an open-addressing table;
- the Rice/escape decode loop keeping the bit position in a local;
- the LPC encoder checking and copying a chunk to i32 once;
- the fixed-predictor restore fused into the partition decode loop.

Does this make decoding at least 1.3× faster on the edge reference box, with no input slower on either machine,
and with every byte unchanged?

## 2. Hypotheses and pass criteria

All four must hold. Each is reported as **holds**, **fails** or **not demonstrated** (a measurement it needs was
not obtained under section 6), with its figures. "Not demonstrated" counts as not holding for the verdict.

Terms used below:
- **The 12 inputs:** B6's six waveforms (CX counts, IMS decimals, Sleep-EDF, ECG, Paderborn counts (B6), Paderborn
  physical (B6)) and B6's six B3 machine channels (vibration_1, phase_current_1, phase_current_2, force, speed,
  torque). These are the inputs of B6's section 4A criterion, the set #394 names as "the B6 waveforms and B3
  channels" (section 4).
- **Configurations** (encoder settings that ship, section 3): **G1** (Grizzbit 1, version 6 off), **G1+6**
  (Grizzbit 1 with version 6, the default), **G21** (Grizzbit 2.1, version 6 off) and **G21+6** (Grizzbit 2.1 with
  version 6: `morlet.chunk_format = grizzbit21` with the default `morlet.float32_chunks = on`).
- **Ratio:** candidate speed / baseline speed for one machine, input, configuration and operation (encode or
  decode), computed as in section 7 (best of 3 per run, as B6's section 4A, best run per commit within an A-B-B-A
  block).

**H1 (Pi decode at least 1.3× faster).** On the Raspberry Pi 3B+, in configuration **G21+6**, the decode ratio
is **at least 1.30 on each of the 12 inputs**.
- Per input, as B6 judged section 4A per input. No aggregate, mean or subset replaces a failing input.
- The sample-weighted aggregate over the 12 inputs is reported, without a criterion.
- G21+6 is the configuration the issue is about: Grizzbit 2.1 as a user who opts in gets it today, version 6 being
  on by default. It equals G21 on 10 of the 12 inputs; on CX counts and Paderborn counts (B6) version 6 replaces
  most chunks (B8). G1, G1+6 and G21 decode ratios on the Pi, and every ratio on the M5 Max, are reported without a
  1.3× criterion. A gain on the M5 Max is reported, not required (owner's amendment).
- The threshold is applied to the unrounded ratio; 1.2999 fails.

**H2 (no input slower, on either machine).** On the Apple M5 Max **and** on the Raspberry Pi 3B+, for each of
the 12 inputs, each of the four configurations, encode and decode:
- **decode ratio ≥ 0.97** and **encode ratio ≥ 0.95**.
- A ratio below its bound means that input is slower, and H2 fails. A ratio between the bound and 1.00 is
  reported as "within the noise tolerance", neither as a loss nor as a gain.
- That is 12 × 4 × 2 = 96 comparisons per machine, 192 in all. Each is listed.

Why these tolerances (decided now, from B6's and B8's published variance on the M5 Max and the development logs
on the Pi):
- Within one B6 session (`storage_b6/results/b6_speed.json`), the three passes of an input differ by at most
  1.4% in decode on the 12 inputs (median 0.4%), and by at most 4.1% in encode, apart from Sleep-EDF's first
  encode pass (16%, a cold first pass that best of 3 absorbs).
- Between sessions three days apart, Grizzbit 1's best of 3 on the same inputs and the same Grizzbit 1 chunks
  (B6 on 2026-11-11, B8 on 2026-11-14) differs by at most 1.8% in decode (ratios 0.982–1.001) and 4.1% in encode
  (0.983–1.041). B3 speed's encode (0.744) is left out. It is most likely a code change, not noise: B8's build
  changed Grizzbit 1's grid detection (one shared sort, B8 build record), which float inputs such as B3 speed
  run through.
- On the Pi (development logs, A-B-B-A, same binary in one block), the two runs of one binary differ by at most
  about 3% in decode, and in encode usually by under 1% but by up to 9% in a single low run. Taking each
  commit's best run removes such single low runs.
- B9 compares within one session, interleaved, with four runs per commit (section 6), so its noise is below the
  between-session figures. 3% for decode is about 1.7× the largest between-session decode difference; 5% for
  encode is about 1.2× the largest encode difference. Smaller bounds would fail on noise alone; larger ones
  would hide a real loss of the size #394 is about (the thin B6 margins are 6–8%).

**H3 (no format change: byte identity on four platforms).** All of the following:
- **(a) Benchmark inputs.** For every input of section 4 (the 12 inputs, the 18 Elf series and the four
  development Elf series) and every configuration, the SHA-256 of the input's concatenated chunk bytes written by
  the candidate equals the baseline's. This is checked on:
  - **macOS/arm64**, native, on the M5 Max;
  - **Linux/arm64**, in Docker on the M5 Max (`rust:1.99.0-bookworm`, linux/arm64);
  - **the Raspberry Pi 3B+**, native aarch64 (Cortex-A53), the 12 inputs only;
  - **Linux/x86_64**, in Docker on the M5 Max under emulation (linux/amd64), as B6 did. The LPC kernel the
    emulated CPU selects (SSE2 or AVX2) is recorded. If the owner provides a native x86_64 Linux host before the
    run, the same hashes are also computed there, and that run counts as well.

  The hashes must also agree across all platforms for each input and configuration.
- **(b) Native tests on every platform.** On the candidate commit these tests pass natively:
  - `codec_golden`, `encoder_equivalence` and `float32_equivalence`;
  - the LPC kernel equivalence unit tests (`kernels_match_the_definition_on_extremes`,
    `kernels_match_the_definition_on_random_windows`, `kernels_agree_on_streams`,
    `narrow_path_switches_over_mid_chunk`, `detected_kernel_is_available`);
  - the corpus test of gate 5 (section 5).

  The platforms are:
  - macOS/arm64: locally and in CI (`macos-15`);
  - Linux/arm64: in CI (`ubuntu-24.04-arm`);
  - **Linux/x86_64: natively in CI** (`ubuntu-24.04`, the `core` job and the native job). The log line
    `LPC kernels: [...], detected ...` must show both `Sse2` and `Avx2` compared, so both x86_64 kernels are
    checked natively against the scalar kernel and the format's definition;
  - the Pi: the test binaries built for linux/arm64 (glibc) and run there in the container of section 6.

  The CI part needs the candidate pushed. **Pushing needs the owner's approval.** Until that CI run exists, H3 is
  reported as **pending**, never as holding.
- **(c) No golden changes.** `git diff 9361aba <candidate> -- testdata/` is empty.

A single differing byte fails H3. The measurement then stops and the cause is reported.

**H4 (fuzzing and proofs).** These are judged as gates (section 5, gates 3 and 4), before any benchmark input is
read:
- **Fuzzing on the candidate.** Each target at least **2 CPU-hours**, with no crash, timeout, memory-limit
  violation, failed assertion or mismatch:
  - `decode_v5` and `roundtrip`, as #394 requires;
  - **`decode_sealed` and `decode_v6`** too. The fused fixed-predictor restore changes `decode_stream`, which
    every chunk version uses. `decode_sealed` reaches the version-2 and version-3 parsers, and `decode_v6`
    reaches the LPC kernel and the fused restore through version 6. `decode_v5` alone covers neither.
- **Kani.** All **20** harnesses verify on the candidate. That is the 18 in CI's list today plus the two new ones,
  `lpc_kernel::proofs::narrow_product_is_the_wrapping_product` and
  `lpc_kernel::proofs::narrow_sum_of_format_coefficients_cannot_wrap`. `.github/workflows/verification.yml` must
  list all 20 on the candidate commit (gate 1), and CI's Kani job must pass there. Like H3(b), the CI part waits
  for an approved push and is "pending" until then.

**Verdict.** #394's done criteria are met only if H1–H4 all hold. Whatever the outcome, every figure is reported,
including the M5 Max gains, the Elf series and the reported-only arms.

## 3. Arms and the build

- **Baseline: `9361aba`**, main with #507. This is the reference for every criterion.
- **Candidate:** the commit recorded in the build record (section 5, gate 8). Its `crates/grizzbit/src` must be
  identical to `345eb26`'s: `git diff 345eb26 <candidate> -- crates/grizzbit/src` is empty. Commits between
  `345eb26` and the candidate may change only CI workflows, tests, docs and `evaluation/`. A codec source change
  before the build record needs a dated amendment in section 10 that names the new codec tree. After the build
  record there is none.
- **The candidate hash is written at the top of `results/build.json` and of every results file before the first
  benchmark input is read.**

**Why `9361aba` and not `c7113c9`.** `c7113c9` is main just before the speed work. #507 (`a74c88c`, merged in
`9361aba`) changed encoder selection on main in between. It now writes a version-5 or version-6 LPC stream only
when the written stream is strictly shorter, and it adds new correction-section skips. It changed no decoder
code. So, against `c7113c9`:
- **Bytes:** some version-5 and version-6 chunks differ by design (three version-6 goldens show it). Byte
  identity against `c7113c9` cannot hold, and could not separate #394 from #507.
- **Encode speed:** #507 now writes the fixed stream before deciding on LPC. An encode comparison against
  `c7113c9` would mix #507's cost or gain into #394's.
- **Decode speed:** the decoder code of `c7113c9` and `9361aba` is the same. Against `9361aba`, both arms decode
  the same chunk bytes (H3), so decode compares code alone.

`9361aba` therefore isolates #394 for all three questions. **`c7113c9` is measured as a reported-only arm** on
the M5 Max (section 6.D). It shows the change of main since before the speed work, #507 included, without a
criterion.

**Building both arms identically:**
- Each arm is a `git archive` of its commit with the **same** B9 harness source copied in. The harness is
  `evaluation/speed_b9/b9codec`, committed before the build record, with grizzbit as its only (path) dependency.
- Both are built in one session with the pinned toolchain (`rust-toolchain.toml`, 1.99.0) and
  `cargo build --release --locked --offline`. The release profile is B8's (`lto = "thin"`, `panic = "unwind"`).
  `RUSTFLAGS` is unset, with no `target-cpu`, and the build environment is identical for both arms.
- **Builds:**
  - macOS/arm64: native;
  - Linux/arm64 (also used on the Pi): in `rust:1.99.0-bookworm` (glibc, bookworm, as the Pi's image);
  - Linux/amd64: in `rust:1.99.0-bookworm`, linux/amd64.
- **Recorded:** the image digests, `rustc -vV`, the environment and the SHA-256 of every binary.
- **The harness, `b9codec`, based on B8's `b8codec`:**
  - `b9codec speed 1 FILE` runs one pass, single thread. For each configuration in the fixed order G1, G1+6, G21,
    G21+6, it encodes every chunk and then decodes every chunk, timing each chunk.
  - Every decode is compared with the input by `to_bits`, outside the timed region. A mismatch aborts.
  - Per configuration it prints the encode and decode speed (total samples / total time over all chunks) and
    the SHA-256 of the concatenated chunk bytes.
  - `b9codec hash FILE` prints the four hashes only.
  - The arms run the same harness binary source. Only the grizzbit crate differs.

## 4. Inputs

**Benchmark inputs** (B6's 30 benchmark inputs, built exactly as B6 and B8 built them, 4,096-sample chunks,
quantum 1, every B3 acquisition starting a new chunk):
- **The 12 inputs (H1, H2, H3):**
  - waveforms: `cx`, `ims`, `sleep`, `ecg`, `pad-c-b6`, `pad-p-b6`;
  - B3 channels: `b3-vibration_1`, `b3-phase_current_1`, `b3-phase_current_2` (64 kHz) and `b3-force`,
    `b3-speed`, `b3-torque` (4 kHz), from B3's benchmark set minus the five development bearings, 104
    acquisitions.
- **The 18 Elf series (H3 only; speed reported on the M5 Max without a criterion):** Air-pressure, Air-sensor,
  Basel-temp, Basel-wind, Bird-migration, Bitcoin-price, City-lat, City-lon, City-temp, Dew-point-temp,
  Food-price, IR-bio-temp, PM10-dust, POI-lon, SSD-bench, Stocks-DE, Stocks-UK, Wind-Speed. Air-pressure is
  listed apart in the report, because #394 set out to profile it (0.43× Grizzbit 1 in B6).
- **Development rows (reported apart, in italics, judged by nothing):** B4's four development Elf series
  (Blockchain-tr, POI-lat, Stocks-USA, electric_vehicle_charging). B4's unfiltered Paderborn inputs are byte for
  byte `pad-c-b6` and `pad-p-b6` (B6 results), so they are not measured twice.

**What "held-out" means here.** These inputs were read by B6 (Grizzbit 1 and 2.1 at `50562e8`) and by B8, so
their sizes and their B6 and B8 speeds are published. The published figures were known during #394; they
motivated it. No build of the #394 work has read any of these inputs. According to the commit messages
`cd6a83d..bae89dc` and the development logs, development used only:
- `ka09`: KA09 phase_current_1 of B3's development set, a T1/B6 development input;
- three synthetic inputs: `syn_current`, `syn_resonance` and `apg_wide`.

The build record must state how each synthetic input was generated. If any of them was derived from a benchmark
input, that input is relabelled development: it is reported apart and leaves H1 and H2. For one of the 12 inputs,
that is recorded as a deviation before the run, with the reduced set named. IU4 data (B7, B8) is not used: it is
unpublished and not named by #394.

**How the benchmark inputs are opened, for this confirmation only, after the build record:**
- `prepare_b6.py benchmark WORK` builds them into a fresh directory `b9-work/`.
- Before any measurement, each chunk file's SHA-256 is checked against `chunk_file_sha256` in
  `evaluation/storage_b6/results/b6_inputs.json` (B8's `results/bench/b6_inputs.json` holds the same values).
  One mismatch stops B9 before anything is timed.
- The 12 chunk files are copied to the Pi, and their SHA-256 is checked there. They are deleted from the Pi after
  the run.
- Nothing else reads them.

## 5. Gates (all before any benchmark input is read) and the build record

1. **CI lists everything:** `verification.yml` lists all 20 Kani harnesses. The native jobs (`sdk-wheels.yml`)
   and `core` run the H3(b) tests, the kernel tests with output shown, so the `LPC kernels:` line is in the log.
2. **Tests on the candidate:**
   - `cargo test --locked -p grizzbit -p morlet-core -p morlet-ffi -p morlet-sqlite`;
   - `cargo clippy --locked` on the same crates, `--all-targets -- -D warnings`;
   - `cargo fmt --all -- --check`.

   This runs on macOS/arm64, with the grizzbit test binaries also run under linux/amd64 emulation.
3. **Fuzzing (H4).** On the candidate, the targets are built with cargo-fuzz 0.13.2 and `nightly-2026-10-11`,
   with `-O -a`, and run with the nightly workflow's limits:
   - `-timeout=20 -rss_limit_mb=2048`;
   - `-malloc_limit_mb` 64 (256 for `roundtrip`);
   - `-max_len` 65,536 (300,000 for `roundtrip`).

   Each target runs in its own directory, seeded as the nightly workflow seeds it (earlier corpora may be added).
   CPU time is user + system from `/usr/bin/time -l`, and wall time does not count. Every run, completed or
   interrupted, is listed, and only completed runs with measured CPU time count. Fuzzing never overlaps a timed
   step.
4. **Kani (H4):** all 20 harnesses on the candidate, Kani 0.68.0, with the CBMC version recorded. The time of
   each harness is listed.
5. **Corpus byte test (H3(b)):** a test in `crates/grizzbit/tests/` encodes a deterministic synthetic corpus in
   all four configurations and compares the SHA-256 of each configuration's concatenated bytes with the value
   that `9361aba` writes.
   - **The corpus, generated in the test from a fixed seed, with no file under `testdata/`:**
     - tones, chirps and noise on integer, decimal and offset grids;
     - chunks whose LPC order spans 1–32;
     - wide index spans that take the open-addressing table path, and dense ones;
     - per-sample, table and exception corrections;
     - float32-exact chunks of both version-6 kinds;
     - float chunks.
   - The expected values are computed by running the same test source against a `git archive` of `9361aba`.
   - It gives a native Linux/x86_64 byte comparison in CI beyond the goldens.
6. **Harness test, development data only:** `b9codec` and the runners are run end to end into `results/dev/`, on
   `ka09`, the synthetic inputs and B6's development inputs (`prepare_b6.py dev`). The dry run includes:
   - one synthetic input of 26,744,663 samples on the Pi. Its peak RSS and pass time are recorded, so that the
     B3 64 kHz channels are known to fit in the Pi's 1 GB and in the budget;
   - the Pi sampler (section 6.B), checked to record temperature and `get_throttled` once a second.

   These figures are labelled development.
7. **Byte identity on development data:** the four configurations' hashes on the development inputs are equal
   between the arms, on macOS/arm64 and Linux/arm64.
8. **Build record:** appended to this file in its own commit before the run. It contains:
   - the candidate commit and the baseline commit;
   - every binary's SHA-256 and every image digest;
   - the toolchain;
   - the gate results, fuzz CPU-hours and Kani times;
   - the provenance of the synthetic inputs;
   - the development figures;
   - every decision development made.

   It can fix implementation details. It never changes a criterion, an input list or a rule. If a gate fails,
   nothing is measured.

## 6. Measurements, machines and conditions

**A. Order of the run.**
1. Inputs: build them and verify them (section 4).
2. M5 Max speed (6.C).
3. The reported `c7113c9` arm (6.D).
4. Platform hashes in Docker (H3(a)).
5. The Pi: hashes, tests, then speed (6.B).

Steps 2 and 3 run with nothing else on the Mac. The Pi steps may run while the Mac does step 4 or is idle; they
load only the Pi. The inputs are copied to the Pi before step 2.

**B. Raspberry Pi 3B+ (H1, H2, H3).** This is X2's edge reference box (Raspberry Pi 3 Model B Plus Rev 1.3,
Cortex-A53, 1 GB).
- **Container:** the linux/arm64 (glibc) `b9codec` of each arm runs in `python:3.12.10-slim-bookworm`, pinned at
  `sha256:06001cf262e0684d505218be89ef045e23cc3270af43a127d4ab94a4a78e1344` (B6's Pi image, never pulled during
  the run), with `docker run --rm --network none --cpus 1`.
- **Start condition, checked on the host before every pass:**
  - 1-minute load average below 0.5;
  - SoC temperature below 60 °C (`vcgencmd measure_temp`);
  - `get_throttled` bits 0–3 clear (no under-voltage, frequency cap, throttling or soft temperature limit now);
  - no other container running and no process above 10% CPU.

  The harness waits for the condition, at most 30 minutes per pass.
- **During every pass**, a host-side sampler records temperature, ARM clock and `get_throttled` once a second.
  The sticky bits (16–19) are recorded before and after each pass. A reboot to clear them before the run is
  allowed but not required (in development they read `0x80000` throughout).
- **Snapshots** before and after each block: `uname`, `uptime`, `free -m`, `docker ps`, the CPU governor,
  temperature, clock and `get_throttled`.
- **Blocks:** one per input, in B6's order (`cx`, `ims`, `sleep`, `ecg`, `pad-c-b6`, `pad-p-b6`,
  `b3-vibration_1`, `b3-phase_current_1`, `b3-phase_current_2`, `b3-force`, `b3-speed`, `b3-torque`). Each block
  runs **A-B-B-A-A-B-B-A** (A = baseline, B = candidate), and each run is 3 passes, each its own process. So a
  block has 24 passes and 12 per commit.

**C. Apple M5 Max (H2, H3).** 18 cores, 128 GB, macOS 27, native macOS/arm64 binaries.
- **Start condition**, B6's section 4A (B3.16, amendment B5.S6r), checked before every pass:
  - 1-minute load average below 3;
  - no process other than Docker's using more than half a core;
  - AC power;
  - the lid open, or closed without causing sleep.

  The harness waits at most 30 minutes per pass.
- **No other builds, tests, fuzzing or benchmarks** run on the Mac during steps 2 and 3, by the operator or any
  agent. No containers run then. The processes are not run with `nice` or `taskpolicy`.
- **Snapshots** before and after each block: `uptime`, `pmset -g batt`, `pmset -g therm` and the top processes.
- **Blocks:** the 12 inputs in B6's order, then the 18 Elf series and the four development series (reported
  only). Each block is A-B-B-A-A-B-B-A with 3 passes per run, as on the Pi.

**D. Reported-only arm `c7113c9`, M5 Max only, after 6.C.** One A-B-B-A per input of 6.C, with A = `c7113c9` and
B = the candidate, the same harness and conditions. It reports speed ratios and how many chunks differ per input
and configuration (#507's selection). There is no criterion, and it can change no verdict.

**E. What invalidates a pass, and the redo rule:**
- **Invalid pass:**
  - on the Pi, a 1-second sample at or above 60.0 °C, any of `get_throttled` bits 0–3 set, or a sticky bit that
    appears between the readings before and after the pass;
  - on the Mac, sleep or battery power within the pass (`pmset -g log`), or a build, test, fuzz or benchmark
    process found running;
  - on either machine, a harness error or a pass that did not complete.
- **A block with any invalid pass is void.** It is redone in full, from its first run, at most twice more (three
  attempts). Every attempt is kept in the results with its reason.
- **A block is never redone for its figures.** Looking at a block's ratios is not a reason to redo it.
- **If the start condition is not met within 30 minutes,** the block is set aside and retried once after the
  other blocks. If it still cannot run, or three attempts are void, that input is "not measured". Every
  hypothesis that needs it is then **not demonstrated**.
- **A round-trip mismatch or a hash difference is not an invalid pass.** It stops B9 and is reported under H3.

**F. Recorded per pass:** machine, arm, commit, binary SHA-256, input, pass index, start and end time, the start
condition values and waiting time, and per configuration the encode and decode speed and the chunk-bytes hash.
On the Pi it also records the sampler's maximum temperature, minimum clock and every `get_throttled` value.

## 7. Analysis (fixed now)

For each machine, input, configuration and operation (encode, decode):
1. **Pass speed** = the input's samples / the sum of the per-chunk times (B6 4A), in M samples/s.
2. **Run speed** = the best of its 3 passes (B6 4A: best of 3).
3. **Commit speed** in a block = the best of that commit's 4 run speeds.
4. **Ratio** = candidate commit speed / baseline commit speed, unrounded. H1 and H2 are judged on this ratio
   alone.

**Reported as diagnostics, deciding nothing:**
- the four pair ratios (B1/A1, B2/A2, B3/A3, B4/A4 in the run order A1 B1 B2 A2 A3 B3 B4 A4);
- the ratio of the median run speeds;
- the spread of each commit's run speeds.

A pair ratio on the other side of a bound from the block ratio is listed.

**Aggregate** per machine and configuration over the 12 inputs: total samples / Σ (samples_i / speed_i), the
sample-weighted harmonic mean, as `codec_g21`. It is reported without a criterion.

**Reported against earlier figures, informational only:** for G21+6 and G1+6 on the Mac, against B6's floors
(decode 50, encode 10 M samples/s); on the Pi, against B6's published Pi speeds for the six waveforms (G21, an
older build). These are different sessions, so no ratio is formed with them.

**Tables in `RESULTS.md`:**
- H1: the 12 inputs with baseline, candidate, ratio and holds/fails;
- H2: 192 rows, the ratio against its bound, with every ratio below 1.00 marked;
- H3: hashes per platform, plus the CI runs and their kernel lines;
- H4: fuzz CPU-hours and executions per target, and the Kani list;
- the reported-only rows (Elf series, development series, `c7113c9`);
- the start conditions, every void block, and the deviations.

## 8. On failure, and deviations

- **A failing hypothesis is reported as it is,** with its figures, at the top of `RESULTS.md`. Nothing is dropped,
  and no subset is presented as a pass. H1 and H2 have no "nearly".
- **No tuning on these inputs, and no re-runs looking for a better figure.** The redo rule of 6.E applies only to
  invalid passes.
- **A fix or a new idea after the results** is a new commit judged by a new frozen amendment (B9.1, …), labelled
  "after B9's results were known". Its inputs are no longer held out for that code, and the amendment says so.
- **Deviations:** anything done differently from this protocol is listed in `RESULTS.md` under "Deviations",
  numbered, with when, why and its effect. A deviation that would change a criterion, an input or a statistic is
  not made. The hypothesis it would touch is reported as not demonstrated.
- **H3 and H4's CI parts** stay "pending" until the owner allows the candidate to be pushed and CI has run. The
  verdict is then "pending", not "pass".

## 9. Budget, results and what is not in B9

- **Budget:**
  - inputs and verification: 0.5 hours;
  - M5 Max speed: 2 hours;
  - `c7113c9` arm: 1 hour;
  - Docker platform hashes: 3 hours;
  - the Pi: 8 hours (about 2.5 hours of compute plus cooling waits, from the dry run);
  - fuzzing: 8 CPU-hours, about 2.5 hours of wall time (gate);
  - Kani: 1 hour (gate).

  A step that overruns its budget stops, and its unmeasured inputs are reported as not measured.
- **Results** go in `evaluation/speed_b9/results/`:

  | Path | Contents |
  |---|---|
  | `dev/` | development figures and the dry run |
  | `build.json` | candidate and baseline commits, binaries, images, toolchain |
  | `inputs.json` | input manifest and hash check |
  | `mac_speed.json`, `pi_speed.json`, `c7113c9_speed.json` | section 6, every pass |
  | `pi_sampler/` | the Pi's 1-second samples |
  | `platforms.json` | H3(a) hashes |
  | `fuzz/`, `kani.txt` | the gates |
  | `machine/` | snapshots |
  | `RESULTS.md` | written after the run, beside this file |

- **Not in B9:**
  - **Making Grizzbit 2.1 the default:** out of scope and deferred by the owner. B9 changes no setting and no
    default;
  - any format change, new coding, chunk size or quantum other than 4,096 and 1;
  - x86_64 speed (only its bytes are checked);
  - the B3 server session (ingestion and reads), the SDK and the embedded edition;
  - IU4 data;
  - encode speed floors on the Pi;
  - any website or paper change. Docs get B9's result as measured, after the owner approves.

## 10. Amendments before the run, and the build record

No amendment was made before the run.

### Build record (gate 8), written 2026-11-16 13:47 UTC, before any benchmark input is read

**Candidate: `8517ef1183cead4330bf5d5a7a4a56864eb018c2`.** Baseline: `9361aba718855f62dd24f81be1cf6834db93b693`. Reported arm: `c7113c9ee92cfcd288cffcfda048aa42b3e9ab18`.
- `git diff 345eb26 8517ef1 -- crates/grizzbit/src`: empty (tree `0ad2a000824c5026dbc9789865647018aa37bba5`).
  Commits after `345eb26` change only CI workflows, `crates/grizzbit/tests/corpus_bytes.rs` (gate 5) and
  `evaluation/speed_b9/`.
- `git diff 9361aba 8517ef1 -- testdata/`: empty (H3(c)).
- Harness: `evaluation/speed_b9/b9codec` at `8517ef1` (tree `8c86a5923e61096959b0afe949044b7e947ffa8f`), copied into every arm.

**Toolchain and images.** rustc 1.99.0 (b940084d7 2026-09-28), LLVM 23.1.1, cargo 1.99.0, on macOS 27.0.1 arm64
and in `rust@sha256:114c7a44…` (linux/arm64, linux/amd64). `cargo build --release --locked --offline`, B8's profile
(`lto = "thin"`, `panic = "unwind"`), `RUSTFLAGS` unset, no `target-cpu`, a fresh target directory per arm. The
repository's `.cargo/config.toml` adds one macOS link argument (`-Wl,-undefined,dynamic_lookup`), the same in every
arm. The whole build ran twice: all 12 binaries bit for bit identical. The Pi image is the protocol's
(`sha256:06001cf2…`), present on the Pi, not pulled. Details: `results/build.json`.

| platform | arm | SHA-256 |
|---|---|---|
| linux-amd64-musl | baseline | `53a711f6dd7bdb93a25cf424647659aa9d6a126d2599d9b399bda76729b6e084` |
| linux-amd64-musl | c7113c9 | `d531e671b12435b48233242f0471bcfc54750a8f518dba219836a1f77af5a3fe` |
| linux-amd64-musl | candidate | `307764add845bc99e14c168872223c56d678ced38842a4b9ad7f6a01647eec12` |
| linux-amd64 | baseline | `435d06e1e246d69e0314efe452a74e2e6a25ce52642f0010dca37d37c2890689` |
| linux-amd64 | c7113c9 | `637686899ee938bcf97e3be66e73ac60737a9d27e604d14b8cf8bf55a720d0c1` |
| linux-amd64 | candidate | `52c9a103fff0df6d5a06555dfdb2d44d280aa44d5bdff894695b648b2e873df1` |
| linux-arm64 | baseline | `4aa06ac8a11cb8d77cea289bdaf70138596e388454a23cae9a717f495a673a13` |
| linux-arm64 | c7113c9 | `1499a4842c0cefe135d140720588648dae7acd8aebc5c41aad7ff0e494eb52f5` |
| linux-arm64 | candidate | `6e6d9c889ae96b1b19798dfbd592eaf640c2a039f5e3f0cb13968d7a2bdf44ff` |
| macos-arm64 | baseline | `a2cd414f54e2891ae9396c102b7d0b5a357d6ac509ac149417b18e7cbccdbbad` |
| macos-arm64 | c7113c9 | `4a975b8a6f742812903636ac2a4983f8697320a7c278746e20faf1db8ef6452b` |
| macos-arm64 | candidate | `590474bff76186a457e45e1f548ee162d2099c564ee545e278242316ab1652b4` |

**Gate 1 (CI).** `verification.yml` lists all 20 Kani harnesses; the native jobs and `core` run the H3(b) tests with
output shown. On `8517ef1` (PR #508; GitHub ran the merge commit 74a7b1b, same tree) all 21 checks passed.
`LPC kernels: [Scalar, Sse2, Avx2], detected Avx2` on x86_64 (`core`, `native (ubuntu-24.04)`); `[Scalar, Neon],
detected Neon` on ubuntu-24.04-arm and macos-15. The corpus hashes equal `9361aba`'s on every native job
(`results/ci/ci_runs.txt`).

**Gate 2.** macOS/arm64: the four crates' tests, clippy `-D warnings` and fmt pass; the grizzbit test binaries
(x86_64 musl) pass under linux/amd64 emulation, AVX2 detected (`results/dev/gate2.txt`).

**Gate 3 (H4 fuzzing).** nightly-2026-10-11, cargo-fuzz 0.13.2, `-O -a`, the nightly workflow's limits, own
directories seeded from the golden chunks (plus #394's earlier corpora), on a snapshot whose `crates/grizzbit/src`
and `crates/grizzbit/fuzz` trees are the candidate's. CPU time = user + sys (`/usr/bin/time -l`). Every run listed:

| target | executions | CPU hours | findings |
|---|---:|---:|---:|
| `decode_sealed` | 92,365,785 | 2.074 | 0 |
| `decode_v5` | 161,302,043 | 2.074 | 0 |
| `decode_v6` | 269,599,012 | 2.074 | 0 |
| `roundtrip` | 3,077,645 | 2.074 | 0 |

Total 8.30 CPU hours; no crash, timeout, memory-limit violation or failed assertion.

**Gate 4 (H4 Kani).** Kani 0.68.0, CBMC 6.11.0: 20 of 20 harnesses verified locally (about 6 minutes; per-harness
times in `results/kani.txt`) and in CI.

**Gate 5.** `crates/grizzbit/tests/corpus_bytes.rs`: G1, G1+6, G21, G21+6 and Grizzbit 2.1 at each fixed LPC order
1..=32 on a deterministic synthetic corpus (basic IEEE operations only); the expected hashes are what a `git archive`
of `9361aba` writes; the candidate writes the same on macOS/arm64, under x86_64 emulation and on every native CI job.

**Gate 6 (development data only).** The runners ran end to end into `results/dev/`.
- Raspberry Pi: full blocks on `ka09`, `syn_current`, `syn_resonance`, `apg_wide` (96 passes, all valid, up to
  55.8 °C); the synthetic input of 26,744,663 samples: peak RSS 350 MiB (`b9codec hash`, in the container), pass
  time about 109 s, **peak 59.1 °C** (the 60.0 °C limit makes the B3 64 kHz blocks on the Pi a real risk of void
  passes). The sampler records temperature, ARM clock and `get_throttled` once a second.
- From the dry run, the 12 Pi blocks take about 7.2 hours (most of it waiting for a 1-minute load below 0.5; the
  Pi's own services run a cron job every 5 minutes), against the 8-hour budget.
- M5 Max: full blocks on B6's development inputs, `ka09` and the synthetic inputs (`results/dev/mac_dev_report.md`).

Development decode/encode ratios (candidate / baseline), DEVELOPMENT MEASUREMENTS, deciding nothing:

Pi:

| input | config | decode ratio | encode ratio |
|---|---|---:|---:|
| ka09 | G1 | 1.670 | 1.002 |
| ka09 | G21+6 | 1.800 | 1.086 |
| syn_current | G1 | 1.676 | 1.004 |
| syn_current | G21+6 | 1.482 | 1.035 |
| syn_resonance | G1 | 1.810 | 0.999 |
| syn_resonance | G21+6 | 1.733 | 1.089 |
| apg_wide | G1 | 1.774 | 0.997 |
| apg_wide | G21+6 | 2.630 | 1.226 |
| syn_big | G1 | 1.696 | 1.002 |
| syn_big | G21+6 | 1.738 | 1.090 |

M5 Max:

| input | config | decode ratio | encode ratio |
|---|---|---:|---:|
| pad-c-b6 | G1 | 1.427 | 1.000 |
| pad-c-b6 | G21+6 | 1.136 | 1.048 |
| pad-p-b6 | G1 | 1.261 | 0.997 |
| pad-p-b6 | G21+6 | 1.087 | 1.027 |
| femto-dev | G1 | 1.651 | 1.001 |
| femto-dev | G21+6 | 1.085 | 1.020 |
| xjtu-dev | G1 | 0.992 | 1.002 |
| xjtu-dev | G21+6 | 1.009 | 1.000 |
| Blockchain-tr | G1 | 1.470 | 0.998 |
| Blockchain-tr | G21+6 | 1.476 | 1.016 |
| POI-lat | G1 | 1.147 | 1.009 |
| POI-lat | G21+6 | 1.141 | 0.989 |
| Stocks-USA | G1 | 1.600 | 1.017 |
| Stocks-USA | G21+6 | 1.253 | 1.024 |
| electric_vehicle_charging | G1 | 1.547 | 0.976 |
| electric_vehicle_charging | G21+6 | 1.086 | 1.002 |
| b3-vibration_1 | G1 | 1.373 | 1.000 |
| b3-vibration_1 | G21+6 | 1.185 | 1.039 |
| b3-phase_current_1 | G1 | 1.393 | 1.001 |
| b3-phase_current_1 | G21+6 | 1.201 | 1.040 |
| b3-phase_current_2 | G1 | 1.506 | 1.000 |
| b3-phase_current_2 | G21+6 | 1.246 | 1.040 |
| b3-force | G1 | 1.388 | 1.004 |
| b3-force | G21+6 | 1.238 | 1.012 |
| b3-speed | G1 | 2.255 | 1.007 |
| b3-speed | G21+6 | 2.267 | 1.006 |
| b3-torque | G1 | 1.451 | 0.996 |
| b3-torque | G21+6 | 1.487 | 0.996 |
| ka09 | G1 | 1.412 | 0.998 |
| ka09 | G21+6 | 1.204 | 1.040 |
| syn_current | G1 | 1.404 | 1.002 |
| syn_current | G21+6 | 1.059 | 1.016 |
| syn_resonance | G1 | 1.636 | 1.000 |
| syn_resonance | G21+6 | 1.190 | 1.046 |
| apg_wide | G1 | 1.598 | 0.997 |
| apg_wide | G21+6 | 1.945 | 1.261 |
| syn_big | G1 | 1.460 | 0.999 |
| syn_big | G21+6 | 1.198 | 1.048 |

**Gate 7.** Development inputs (B6's `prepare_b6.py dev` and the synthetic inputs): the four configurations' hashes
are equal between the arms on macOS/arm64 and Linux/arm64 (`results/dev/gate7_hashes.jsonl`).

**Provenance of the synthetic inputs** (`dev_inputs.py`; regenerated bit for bit from the code below):
- `syn_current`, `syn_resonance`: formulas (sines and Gaussian noise, `random.seed(394)`), 2^20 samples on a 0.001
  grid; no data file read.
- `apg_wide`: #394's `gen_grid.py apg_wide.f64 98304 98.00005 0.0003 5 300 0.9 14`, generated synthetically from
  B6's published properties of an Elf-style decimal series (a non-decimal resolution printed with 5 decimals); the
  Air-pressure series was never read. No synthetic input is derived from a benchmark input, so no input leaves H1
  or H2.
- `syn_big` (gate 6 size check): formulas, `random.seed(9)`, 104 acquisitions.
- `ka09`: KA09 phase_current_1 of B3's development set.

**Decisions development made (implementation details, no criterion changed):**
- Every pass is `b9codec speed 1 FILE` in its own process; pass speed = samples / the sum of the per-chunk times; the
  `seconds` field also includes process (and on the Pi, container) start-up and decides nothing.
- M5 Max start condition: load from `vm.loadavg`; "more than half a core" from `top`'s second sample (above 50%);
  Docker's processes (Docker Desktop, its VM `com.apple.Virtualization.VirtualMachine`) are exempt; AC power from
  `pmset -g batt`; clamshell state recorded; sleep or battery within a pass from `pmset -g log`; a build, test, fuzz
  or benchmark process (cargo, rustc, fuzz targets, kani/cbmc, other codec harnesses, compilers) found at the end of
  a pass makes it invalid.
- Pi start condition: `/proc/loadavg`, `vcgencmd`, `docker ps`, and `top`'s second iteration for processes above
  10%; the sampler is a thread of the runner on the host. Pass records carry the sampler's maximum temperature,
  minimum clock and every `get_throttled` value; sticky bits are read before and after each pass.
- Restart (b9blocks.py): an attempt interrupted mid-block is recorded void and redone from its first run; finished
  blocks are not repeated. A chunk-bytes hash that differs between passes or arms of one input stops B9. A step that
  overruns its budget stops, and its unfinished blocks are "not measured".
- The Pi test binaries (H3(b)) are the candidate's grizzbit tests built in `rust:1.99.0-bookworm` (linux/arm64,
  glibc, release) with the repository-root `rust-toolchain.toml` left out (its rustfmt/clippy components cannot be
  installed offline; the compiler is the same 1.99.0).
- `results/*.jsonl` start with a header line naming the candidate and the baseline.

## 11. Amendment B9.1 (2026-11-17, after B9's results were known): the three void Pi inputs, cooler starts

**Written after B9's results were known** (section 8). It cannot change any B9 verdict: B9's H1 stays
"not demonstrated" and its H2 stays "fails". B9.1 is reported separately, under its own label.

- **Why:** on the Pi, `b3-vibration_1`, `b3-phase_current_1` and `b3-phase_current_2` (6,579 chunks each) were void
  in all three attempts: their 2-minute passes warm the SoC by about 8 °C, every void pass started at 52–54 °C and
  peaked at 60.1–60.7 °C. The one pass of these inputs that started at 50.5 °C peaked at 58.0 °C.
- **The only change:** the start condition's temperature bound (6.B) is **at most 50.0 °C** instead of below 60 °C
  (`B9_START_TEMP_MAX=50.0` in `b9pi.py`; each pass records the bound it used). Everything else is B9's: the same two
  binaries (SHA-256 `4aa06ac8…` baseline, `6e6d9c88…` candidate, the build record's), the pinned image, the three
  inputs with their SHA-256 from `inputs.sha256`, A-B-B-A-A-B-B-A with 3 passes per run, the load, throttling and
  process conditions, the 30-minute wait, the sampler, the 60.0 °C bound that makes a pass invalid, the redo rule
  (three attempts) and section 7's statistics.
- **Not held out:** these inputs were measured on the Mac in B9 and their Pi passes were seen up to the void, so for
  this code they are no longer held out.
- **What is reported:** for each of the three inputs, the Pi's G21+6 decode ratio against H1's bound of 1.30, and
  its 8 comparisons (4 configurations × encode and decode) against H2's 0.97; blocks that are void three times again
  are "not measured". Under the label `b91`, in `results/pi_speed_b91.jsonl`, `results/pi_sampler_b91/` and
  `RESULTS.md` (a separate section). The Pi budget is 10 hours from the first start.

## 12. Amendment B9.3 (frozen 2026-11-18, after B9.1's results were known): shorter passes for the two phase-current inputs

**Frozen on the owner's decision on 2026-11-18, before any of it ran.** It cannot change any B9 or B9.1 verdict.

- **Why:** in B9.1, `b3-phase_current_1` and `b3-phase_current_2` were void again in all attempts although every
  pass started at or below 50.0 °C: a 2-minute pass warms the Pi 3B+ by about 10 °C. The 60.0 °C bound is not
  arbitrary: in every void pass the Pi's own soft temperature limit engaged (`get_throttled` bit 3, `0x8`) and the
  ARM clock fell from 1.4 GHz to 600–800 MHz (`results/pi_sampler_b91/`), so a pass above it times a throttled CPU.
  The owner chose a different rule rather than cooling the Pi (2026-11-18).
- **The change:** the temperature rule stays (start at most 50.0 °C, void at 60.0 °C, throttling bits clear); the
  **pass** becomes shorter. Each of the two inputs is split by `split_input.py` into **3 parts of consecutive whole
  chunks** (2,193 chunks each; the parts concatenated are the input byte for byte, and their SHA-256 are recorded
  before any timed run). Each part is scheduled as its own block, with B9's order (A-B-B-A-A-B-B-A), 3 passes per
  run, the same two binaries, conditions, sampler, void and redo rules (three attempts per part). A part's pass is
  about 40 s, warming the Pi by about 3–4 °C.
- **The input's figure:** an input is measured only if all 3 of its parts are; its speed per arm and configuration
  is the parts' samples divided by the sum of their times at each part's best run (`aggregate` in `b9.py`), and
  the ratio candidate / baseline is compared with H1's 1.30 (G21+6 decode) and H2's bounds, as B9.1 reports.
- **What changes in what is measured:** each process decodes a third of the chunks, so the per-process fixed cost
  (start, reading the file) weighs three times as much; it is reported (part times next to B9's whole-input times
  on the Mac, which are unchanged). Not held out: these inputs are known since B9.
- **Budget, results:** Pi 10 hours from the first start; label `b93`, `results/pi_speed_b93.jsonl`,
  `results/pi_sampler_b93/`, a separate section in `RESULTS.md`.

## 13. Amendment B9.2 (frozen 2026-12-15, after B9's, B9.1's and B9.3's results were known): the window-8 decoder

**Frozen on the owner's decision on 2026-12-15, before any of it ran.** The owner also approved publishing B9,
B9.1 and B9.3 on that day, so the "local and unpublished" note at the top no longer applies to them. B9.2 cannot
change any B9, B9.1 or B9.3 verdict: B9's H2 stays "fails" and its H1 "not demonstrated". B9.2 is reported
separately, under its own label `b92`. Its draft is in `diag_b92/NOTES.md` (section 6); where they differ, this
section decides.

- **Why:** B9's one failing H2 comparison (M5 Max, `sleep`, G21 decode, 0.9378) was diagnosed after the run
  (`diag_b92/NOTES.md`): about 2% is real, because the decoder's NEON kernel for LPC orders 1–8 is slower than the
  scalar loop it replaced, and 92% of `sleep`'s G21 chunks use it; the rest of 0.9378 was one fast baseline run.
- **Candidate: `b73f1b8`**, `crates/grizzbit/src` tree `9bde6e37aad809a0ca3259a2b807e8cc6e46e502` (on this branch
  since merge `d91196d`). It differs from B9's candidate `8517ef1` only in `crates/grizzbit/src/lpc_kernel.rs`
  (the aarch64 decoder loop for the window of 8, docs, one test). **Baseline unchanged: `9361aba`.** Any later
  codec change needs a new amendment before the build record. The x86_64 window-8 loops are not changed.
- **Not held out:** `sleep` and the development inputs, for this code: they were used to diagnose the failure and
  to measure the fix during development (M5 Max). The other 11 inputs were read by the fix's build only to compare
  chunk hashes; no speed of the fix was measured on them. The Pi has not run the fix. `sleep`'s rows are
  labelled "not held out".
- **Build:** as section 3: both arms (`9361aba` and `b73f1b8`) built again in one session with B9's harness
  (`b9codec`, unchanged since `8517ef1`). A new build record (gate 8, appended below as section 14) before any
  benchmark input is read by a timed run, with every binary's SHA-256. The baseline binaries must reproduce B9's
  SHA-256 (`4aa06ac8…` on the Pi); if they do not, that is recorded and both arms use the new build.
- **Gates (section 5), on `b73f1b8`:** gate 1 and H3(b)/H4's CI parts on this branch after the push of this
  amendment; gate 2; gate 3, fuzzing `decode_v5`, `decode_v6`, `roundtrip` and `decode_sealed` at least 2
  CPU-hours each (the development fuzzing in `diag_b92/NOTES.md` does not count); gate 4, Kani 20/20; gates 5
  and 7 as in B9.
- **Hypotheses, as section 2, against `9361aba`:**
  - **H1:** Pi, G21+6 decode ratio ≥ 1.30 on each of the 12 inputs.
  - **H2:** M5 Max and Pi, the 12 inputs × 4 configurations × encode/decode: decode ratio ≥ 0.97, encode ratio
    ≥ 0.95. All 192 comparisons, not only `sleep`'s.
  - **H3:** byte identity as H3(a)–(c) on macOS/arm64, Linux/arm64, Linux/amd64 (emulated) and the Pi, and
    every hash equal to B9's recorded hash for the same input and configuration.
  - **H4:** gates 3 and 4 as above.
- **The owner's three open choices, decided as follows (the owner's "ok" of 2026-12-15 delegated them):**
  - **The Pi's temperature rule:** each input runs under the rule that measured it before. The nine inputs B9
    measured use B9's rule (6.B: start below 60 °C). `b3-vibration_1` uses B9.1's (start at most 50.0 °C, whole
    input). `b3-phase_current_1` and `b3-phase_current_2` use B9.3's (start at most 50.0 °C, three parts of
    consecutive whole chunks, the input's figure aggregated as section 12 prescribes). Void at 60.0 °C and the
    throttling bits stay as 6.E for all.
  - **`pad-p-b6`** (the smallest G21 decode gain after `sleep` in B9): reported beside H2 like every input; no
    separate criterion.
  - **x86_64:** not changed in B9.2 (above).
- **Measurements and analysis:** section 6 and section 7 unchanged: A-B-B-A-A-B-B-A, best of 3 per run, best run
  per commit, the block ratio alone decides; pair ratios, median-run ratios and spreads reported. M5 Max: the 12
  inputs only (6.C); the `c7113c9` arm (6.D), the Elf series and the development series are not repeated.
- **Order:** build record; gates 2–5 and 7 (fuzzing and Kani never overlap a timed step); M5 Max speed; then the
  Docker hashes and the Pi in parallel, as 6.A.
- **Redo rule, deviations:** as sections 6.E and 8.
- **Budget:** M5 Max 2 hours; Docker hashes 3 hours; fuzzing 8 CPU-hours; Kani 1 hour; **the Pi 48 hours from
  its first start** (B9.3 needed about 2 hours of wall time per part under the 50.0 °C rule). A step that
  overruns its budget stops, and its unmeasured inputs are reported as not measured.
- **Results:** `results/b92/` (`build.json`, `mac_speed.jsonl`, `pi_speed.jsonl`, `pi_sampler/`,
  `platforms.json`, `fuzz/`, `kani.txt`, `machine/`) and a separate B9.2 section in `RESULTS.md`.
- **What a pass means for #394:** if B9.2's H1–H4 all hold, #394's done criteria are met by `b73f1b8`, and the
  PR can be merged after its branch is updated from main, provided the merge leaves `crates/grizzbit/src`
  byte-identical to tree `9bde6e37…` apart from changes main made in the meantime that the build record lists.

## 14. Build record of amendment B9.2 (gate 8)

Written 2026-12-16T08:58:27Z by `run_b92.sh`, before any benchmark input was read by a timed run. Details: `results/b92/build.json`.

- **Candidate** `b73f1b8478876b7ebfe8a035eb84bbc730cc90e0` (grizzbit/src `9bde6e37aad809a0ca3259a2b807e8cc6e46e502`), **baseline** `9361aba718855f62dd24f81be1cf6834db93b693`, harness `b9codec` of `8517ef1183cead4330bf5d5a7a4a56864eb018c2`.
- **Binaries (SHA-256):**
  - linux-amd64 baseline: `435d06e1e246d69e0314efe452a74e2e6a25ce52642f0010dca37d37c2890689` (B9's build reproduced)
  - linux-amd64 candidate: `79a5f159a90e1f6581cf49b15d8c415a96d93ed31173d37fb2669939967a064c`
  - linux-amd64-musl baseline: `7436fcd779e2f406aedc62663aff9903c3f7ca5135fd850189baa2d8f3ccdc8a` (**differs from B9's** `53a711f6dd7b…`)
  - linux-amd64-musl candidate: `b53f9fd3bee2209cd298b180e2d45ef788b6488797f26cc2b604fa0fdc67a587`
  - linux-arm64 baseline: `4aa06ac8a11cb8d77cea289bdaf70138596e388454a23cae9a717f495a673a13` (B9's build reproduced)
  - linux-arm64 candidate: `b6630a57a1ec2ec5f59bcd165f4c7e2109e1ecdd9757a4b6b867ec64039fe6f1`
  - macos-arm64 baseline: `0368d275a32d6fb2b3c5efd796e72ecf38bdba5ff3a79d06d02369d6e5318c4d` (**differs from B9's** `a2cd414f54e2…`)
  - macos-arm64 candidate: `ff34f673d4facb50ef37b5e0d2c6884d58d2460157e37db20802d663d3393acb`
- **Gate 2:** passed (tests, clippy `-D warnings`, fmt on macOS/arm64; grizzbit's tests under linux/amd64 in `results/b92/gate2_x86.txt`).
- **Gate 3 (fuzzing):** `decode_sealed` 2.033 CPU-h over 2 completed rounds, `decode_v5` 2.034 CPU-h over 2 completed rounds, `decode_v6` 2.033 CPU-h over 2 completed rounds, `roundtrip` 2.033 CPU-h over 2 completed rounds; no crash, timeout, OOM or leak. libFuzzer wrote 45 slow-unit files while the Mac was heavily loaded (load average up to about 17 from other work); replayed alone each decodes in at most a few ms (`results/b92/fuzz/slow_units_replayed.txt`), so they are not findings. Round 1 got about 0.97 CPU-hours per target in 2.1 hours of wall time for the same reason, so rounds continued the corpora until each target had at least 2 CPU-hours (section 5 counts completed runs). Round 2 was interrupted: the Mac, on battery with its lid closed, slept (pmset log, 12:13-13:00 CET), every fuzzer froze at once and libFuzzer reported timeouts after about 1,015 s; replayed alone, each of those inputs decodes in at most 16 ms (`results/b92/fuzz/timeouts_replayed.txt`). Interrupted rounds are listed and do not count.
- **Gate 4 (Kani):** Complete - 20 successfully verified harnesses, 0 failures, 20 total..
- **Gate 7:** development hashes equal across both arms on macOS/arm64 and linux/arm64 (14 inputs).
- **Gate 1 (CI)** runs on the pushed amendment commit; its runs are listed in `results/b92/ci_runs.txt`.
- **Harness changes after the freeze (no criterion, input or rule changed):** `pi_steps.sh` takes the binary and test directories from `B9_BIN`/`B9_PITEST` (defaults unchanged); `b9.py report` aggregates an input split into three parts as section 12 prescribes (checked: it reproduces B9.3's 1.8061 for `b3-phase_current_1`); `run_b92.sh` and `pi_b92.sh` drive B9.2.
- **Implementation details fixed here:** the Pi's speed steps run in B6's order in four runner calls (the six B9 inputs, `b3-vibration_1` at ≤ 50.0 °C, the two phase-current inputs' six parts at ≤ 50.0 °C, `b3-force`/`b3-speed`/`b3-torque`); the candidate's Pi test binaries are debug builds of `cargo test -p grizzbit` in rust:1.99.0-bookworm (linux/arm64).
