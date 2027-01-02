# B9.2 diagnosis: `sleep` G21 decode on the M5 Max (#394)

**Written 2026-11-17, after B9's results were known.** Local and unpublished, like B9. Nothing here changes
B9's protocol, results or verdicts: B9's H2 stays **fails**. Every speed figure below is a **development
diagnostic** on the M5 Max; none is a result. `sleep` is used here for diagnosis and for the fix's effect, so it
is **no longer held out** for any code derived from this work.

## Verdict

- **B9's failing figure (0.9378) is one fast baseline pass, but there is a real, smaller slowdown under it.**
  In 48 new interleaved passes, B9's two binaries again decode `sleep` G21 with the baseline tight at
  68.8–71.3 M samples/s and the candidate at 67.7–71.1 apart from two passes near 74.2 (both binaries show
  such a fast mode once in a while; in B9 the baseline had it, in this rerun the candidate). The block ratios this
  time were 0.979, 1.000, 1.041 and 1.044: the 0.97 bound is not reliably crossed. But the candidate's median pass
  is **0.977×** the baseline's (G21+6: 0.967×), while the same candidate decodes every other input of the 12
  1.05–2.2× faster in G21. On `sleep` #394 lost its gain and then about 2%.
- **Cause: the decoder's NEON LPC kernel for the window of 8 (LPC orders 1–8).** 92% of `sleep`'s G21 chunks
  use an LPC index stream of order ≤ 8 (945 of 1,024 chunks; the 12 inputs' other waveforms mostly use orders
  9–32). For the window of 8 the NEON restore loop has one 4-lane vector group of history, so its vector setup,
  horizontal sum and (narrow path) i32 copy cost more than the scalar loop it replaced. Swapping only that
  loop, with everything else the candidate's:
  - the baseline's scalar loop: 74.8 M samples/s (**1.05×** the baseline; the rest of #394, the Rice decoder,
    is then visible);
  - the NEON 64-bit kernel without the narrow path: 66.8 (**0.94×**, stable);
  - the candidate's NEON narrow path: 68–70, sometimes 74 (bimodal per process; the mechanism of the fast mode
    is not pinned down, most likely the placement of the per-chunk i32 copy relative to `x`);
  - **the fix**, a register loop: **78.5 (1.10×)**, stable.
- **Fix (prototype):** commit `b73f1b8` on `perf/394-b92-diagnosis`. On aarch64 the window of 8 is restored by
  a scalar loop that keeps all eight values in registers and sums the seven older products apart from the
  newest one. Decoder only; the encoder is untouched, so every chunk byte is unchanged (checked below).

## Branch and commits

- Branch `perf/394-b92-diagnosis`, from `perf/394-simd-lpc` at `53e5cf2` (B9.1). Worktree:
  `/Users/zin/sophia/morletdb/.claude/worktrees/agent-adf7cabe74821eef3`. Not pushed.
- `b73f1b8` grizzbit: register loop for the LPC window of 8 on aarch64. `crates/grizzbit/src` tree
  `9bde6e37aad809a0ca3259a2b807e8cc6e46e502` (B9's candidate: `0ad2a000…`). Changes `lpc_kernel.rs` only:
  `restore` dispatches `Isa::Neon` with `P == 8` to `restore_window8`; module docs; a new test
  `window8_restore_matches_the_scalar_kernel`. x86_64 (SSE2/AVX2) and the scalar/Kani kernel are unchanged.
- The commit after it adds this directory (tools, records, these notes).

## Machine, load and method

- Apple M5 Max, 18 cores, 128 GB, macOS 27.0.1, AC power, lid open; rustc 1.99.0 (the pinned toolchain).
- Other sessions kept the 1-minute load around 3–4 at the start of the evening and about 1.3–2.5 later. Every
  timed pass records its load (`load1`) in `data/*.jsonl`; `abba.py` waits up to 20 s for a
  load below 3 and no build/test/benchmark process, then runs anyway and records that. Ranges per run are listed
  below. In `r2_*` a few passes started at load 8–11 (another session); they are kept, and the median and
  block figures there agree with `r4_*`, which had none. No `nice` or `taskpolicy`. No build or test ran during a
  timed run.
- Every comparison is A-B-B-A interleaved (blocks of A B B A, 3 passes per run, each pass its own process of
  `b9codec speed 1 FILE`), with B9's harness and B9's macOS/arm64 binaries (baseline `a2cd414f…`, candidate
  `590474bf…`, checked against the build record). The fix and the variants are `b9codec` built from this
  branch's `evaluation/speed_b9/b9codec` with `cargo build --release --locked --offline` (B9's profile).
  Fix binary: `f75e986e1367ea96ee64a59229752d0ca6bd786575d3c4888a868a8339b76603` (`r4_*`, `dev_*`; `r2_*` used an
  earlier build of the same code before formatting, `67292891…`).
  The variants of section 2 were temporary builds of `b73f1b8` with its window-8 arm in `restore` replaced
  (S: `restore(Isa::Scalar, x, c, shift, from)`; N: the NEON 64-bit loop, `restore_with` with `neon::dot`, without
  `narrow_start`); they were not committed.
- `summarize.py` applies B9's section 7 per block (run = best of 3, commit = best of its runs) and also gives
  the median of all pass speeds per arm. `b92tool` (this directory) times decode per chunk category with only
  grizzbit's public API; `layouts.py` lists the G21 codings per input.
- Commands, from this directory, with `S` the scratchpad holding `b9/` (B9's inputs and binaries) and `b92/`:
  `python3 abba.py OUT BLOCKS 3 FILE A_BIN B_BIN 3.0 20`, `python3 summarize.py OUT decode`,
  `python3 layouts.py b92tool FILE...`, `sh run_dev.sh S`, `sh run_hashes.sh S hashes_fix.jsonl`.

## 1. Reproduction (B9's binaries, `sleep`, `data/r1_sleep.jsonl`, 4 blocks, load 2.57–3.03)

| config | block ratios (section 7) | median-run ratios | baseline passes | candidate passes | median pass ratio |
|---|---|---|---|---|---:|
| G1 decode | 1.340, 1.328, 1.331, 1.330 | 1.33–1.34 | 69.1–71.2 | 93.3–95.1 | 1.335 |
| G21 decode | 0.979, 1.000, 1.041, 1.044 | 0.982, 0.991, 1.012, 1.011 | 68.8–71.3 | 67.7–74.3 | **0.977** |
| G21+6 decode | 0.978, 1.040, 1.040, 0.973 | 0.979, 1.010, 1.031, 0.967 | 69.4–71.4 | 51.7–74.1 | **0.967** |

B9's own passes look the same: baseline G21 70.0–71.4 except one pass at 74.97 (the failing block's A3), the
candidate 68.0–70.3 (B9's `c7113c9` arm: candidate 68.2–70.5). G21 and G21+6 write identical bytes on `sleep`
(no version-6 chunk), so their difference in B9 (0.9378 against 0.9848) is noise of single passes.

## 2. Where the time goes

G21 codings (`layouts.py`, chunks):

| input | chunks | G21 codings |
|---|---:|---|
| `sleep` | 1,024 | v5 table corrections with LPC window 8: 945; window 16: 41; fixed order 1: 38 |
| `ecg` | 4,194 | v2: 3,329; v5 LPC windows 16/24/32/8: 514/320/18/13 |
| `ims` | 1,024 | v5 LPC windows 24/32/8/16: 597/377/30/20 |
| `cx` | 1,024 | v5 LPC windows 24/16/32: 562/227/206; v2: 29 |
| dev `pad-p-b6` | 1,024 | v5 LPC window 8: 521; 32: 425; 16: 37; 24: 31; fixed: 10 |
| dev `ka09`, `syn_resonance` | 63, 256 | v5 LPC window 32 (one 24) |
| dev `femto-dev` | 1,024 | v5 LPC windows 24/16/32 |
| dev `xjtu-dev` | 984 | v2 only |

Of the inputs listed, `sleep` is the one whose LPC chunks are almost all order ≤ 8 (the layouts of the other
benchmark inputs were not examined). In B9, benchmark `pad-p-b6`, whose development counterpart is half
window-8, had the smallest G21 decode gain after `sleep` (1.046). Swapping only the window-8 restore loop (`data/r3_*`, 2 blocks each, load 1.90–2.36):

| variant (window 8 only; everything else the candidate's) | `sleep` G21 decode, median pass | against baseline |
|---|---:|---:|
| B9 baseline (`9361aba`) | 71.1 | 1 |
| baseline's scalar loop (variant S, `8f861791…`) | 74.8 | 1.052 |
| NEON 64-bit kernel, no narrow path (variant N, `72eec937…`) | 66.8 | 0.938 |
| B9 candidate (NEON narrow path) | 68.5–69.2 (r1, r4) | 0.97–0.98 |
| fix: register loop | 78.5 | 1.104 |

With `b92tool`, which runs only G21 in its process, the candidate happened to sit in its fast mode
(`data/cat_sleep_*`): window-8 chunks 13.50 ns/sample against the baseline's 14.05; the fix 12.76. The fixed
order-1 chunks are 1.28× faster in the candidate (the Rice decoder), window 16 unchanged.

## 3. The fix's effect (`data/r4_*`, `data/dev_*`)

Development inputs first (`dev_base_fix1_*`, fix against the B9 baseline, 2 blocks each, load 1.22–1.81;
medians of all passes; G21 and G21+6):

| dev input | G21 decode | G21+6 decode | G1 decode |
|---|---:|---:|---:|
| `pad-p-b6` | 1.168 | 1.170 | 1.267 |
| `pad-c-b6` | 1.230 | 1.233 | 1.446 |
| `femto-dev` | 1.089 | 1.088 | 1.672 |
| `ka09` | 1.198 | 1.196 | 1.416 |
| `syn_resonance` | 1.188 | 1.188 | 1.640 |
| `xjtu-dev` | 0.972 | 0.976 | 0.986 |

Against B9's candidate on dev `pad-p-b6` (`dev_cand_fix1_pad-p-b6`): G21 decode 1.101, G21+6 1.103, G1 1.000,
encode 0.99–1.00. On `xjtu-dev` (`dev_cand_fix1_xjtu-dev`) the fix equals the candidate (0.99–1.01): its
chunks are all version 2 and do not reach the changed loop.

Then `sleep` (**not held out**; `r4_sleep_base_fixfinal`, 4 blocks, load 1.41–2.54):

| config | block ratios (section 7) | median pass ratio |
|---|---|---:|
| G21 decode | 1.107, 1.102, 1.108, 1.102 | 1.104 |
| G21+6 decode | 1.103, 1.100, 1.103, 1.103 | 1.105 |
| G1, G1+6 decode | 1.330–1.344 | 1.336, 1.337 |
| encode (all four) | | 0.998–1.001 |

Against B9's candidate on `sleep` (`r4_sleep_cand_fixfinal`, 2 blocks): G21 decode median ratio 1.145, G21+6
1.133, G1 1.000.

## 4. Byte identity and tests

- `hashes_fix.jsonl` (`run_hashes.sh`): `b9codec hash` with B9's baseline binary and with the fix binary on the
  12 inputs and all 19 development inputs (`dev-work`: B6's development waveforms and Elf series, the B3
  development channels, `ka09` and the synthetic inputs). All 31 × 4 configurations (G1, G1+6, G21, G21+6) are
  equal between the two binaries **and** equal to B9's recorded macOS/arm64 baseline hashes
  (`results/platforms_macos-arm64.jsonl`, `results/dev/gate7_hashes.jsonl`). `hash` also decodes every chunk
  with the same binary and compares it by `to_bits`, so the fix decoded all of them bit-exactly. 0 differences.
- B9's 18 Elf benchmark series (Air-pressure among them) were **not** read in this diagnosis.
- `cargo fmt --all -- --check`, `cargo test --locked -p grizzbit` (all pass, including `codec_golden`,
  `encoder_equivalence`, `float32_equivalence`, `corpus_bytes`, the kernel tests and the new
  `window8_restore_matches_the_scalar_kernel`), `cargo clippy --locked -p grizzbit --all-targets -- -D warnings`
  on aarch64-apple-darwin and with `--target x86_64-unknown-linux-musl`: all pass. No golden or format change
  (`git diff 9361aba b73f1b8 -- testdata/` is empty).
- Not done: Linux/arm64 and x86_64 hashes in Docker, the Pi, CI, fuzzing and Kani on the new commit (B9.2's
  gates, below).

## 5. Open points and limitations

- **The Pi is not measured.** The change also replaces the Pi's window-8 decoder (the in-order Cortex-A53 runs
  the same aarch64 code). Its effect there is unknown and could go either way; `sleep` passed H1 on the Pi with
  little margin (1.3196 against 1.30). B9.2 must measure the Pi.
- **The fast mode** (both of B9's binaries occasionally decoding `sleep` G21 at about 74) is not explained. It
  appears per process, more often in the candidate, and not in the fix's 72 passes on `sleep` (70 at
  77.5–79.6; the other two, 57.7 and 67.2, fell in `r2`'s minutes of load 8–11, when the baseline's passes dropped
  to 58 as well). Under
  section 7's best-of statistic one such pass in a baseline run fails a block, as it did in B9; the fix's margin
  (about 1.10) is well above that effect (about 5%).
- **x86_64 is unchanged.** The AVX2/SSE2 window-8 loops may have the same cost; there is no native x86_64 speed
  measurement in B9 or here.
- **A second, smaller observation:** on dev `xjtu-dev` (version-2 chunks only), B9's candidate decodes 0.98×
  the baseline (`dev_base_cand_xjtu-dev`, G21 median pass 0.978, G1 0.985), within tolerance but not faster; B9's
  build record had 0.992/1.009 there. The fix does not touch it. Not investigated further.
- Speed of the fix on the other 11 of the 12 inputs was **not** measured; they were read only to check hashes.

## 6. Draft amendment B9.2 (not appended to `PROTOCOL.md`, not run; the owner decides)

> ## 12. Amendment B9.2 (DRAFT, 2026-11-17, after B9's results were known): the window-8 decoder
>
> **Written after B9's results were known** (section 8). It cannot change any B9 or B9.1 verdict: B9's H2 stays
> "fails". B9.2 is reported separately, under its own label `b92`.
>
> - **Why:** B9's one failing H2 comparison (M5 Max, `sleep`, G21 decode, 0.9378) was diagnosed after the run
>   (`diag_b92/NOTES.md`): the decoder's NEON kernel for LPC orders 1–8 is slower than the scalar loop it
>   replaced, and 92% of `sleep`'s G21 chunks use it.
> - **Candidate: `b73f1b8`** (branch `perf/394-b92-diagnosis`), `crates/grizzbit/src` tree `9bde6e37…`. It
>   differs from B9's candidate `8517ef1` only in `crates/grizzbit/src/lpc_kernel.rs` (the aarch64 decoder loop
>   for the window of 8, docs, one test). Any later codec change needs a new amendment before the build record.
>   **Baseline unchanged: `9361aba`.**
> - **Not held out:** `sleep`, for this code: it was used to diagnose the failure and to measure the fix during
>   development (M5 Max). The fix's development figures on `sleep` and on the development inputs are in
>   `diag_b92/NOTES.md`. The other 11 inputs were read by the fix's build only to compare chunk hashes; no speed
>   of the fix was measured on them. The Pi has not run the fix.
> - **Build:** as section 3, both arms (the baseline `9361aba` and `b73f1b8`) built again in one session with the
>   harness of `8517ef1`; a new build record (gate 8) before any benchmark input is read by a timed run, with
>   every binary's SHA-256. The baseline binaries must reproduce B9's SHA-256 (the build is reproducible).
> - **Gates (section 5), on `b73f1b8`:** gate 1 and H3(b)/H4's CI parts after an approved push; gate 2 (tests,
>   clippy, fmt; x86_64 tests under emulation); gate 3 fuzzing, each of `decode_v5`, `decode_v6`, `roundtrip`
>   and `decode_sealed` at least 2 CPU-hours (the decoder changed); gate 4 Kani 20/20 (the scalar kernel is
>   unchanged, so the proofs are expected to be unaffected, but they are run); gates 5 and 7 as in B9.
> - **Hypotheses, as section 2, against `9361aba`:**
>   - **H1:** Pi, G21+6 decode ratio ≥ 1.30 on each of the 12 inputs (the change replaces the Pi's window-8
>     decoder too; `sleep` had 1.3196 in B9). The three B3 64 kHz inputs use B9.1's start condition (at most
>     50.0 °C); everything else as B9.
>   - **H2:** M5 Max and Pi, the 12 inputs × 4 configurations × encode/decode, decode ratio ≥ 0.97 and encode
>     ratio ≥ 0.95. All 192 comparisons, not only `sleep`'s.
>   - **H3:** byte identity as H3(a)–(c) on all four platforms, against B9's recorded hashes as well.
>   - **H4:** as above.
> - **Measurements and analysis:** section 6 (M5 Max 6.C, Pi 6.B with B9.1's temperature bound for all
>   inputs or only the three B3 64 kHz ones — the owner chooses before freezing) and section 7 unchanged:
>   best of 3 per run, best run per commit, the block ratio alone decides; pair ratios, median-run ratios and
>   spreads reported. `sleep`'s rows are labelled "not held out". The reported-only `c7113c9` arm and the Elf
>   series are not repeated.
> - **Redo rule, deviations, budget:** as sections 6.E, 8 and 9 (M5 Max 2 h, Pi 10 h from the first start,
>   fuzzing 8 CPU-hours, Kani 1 h, Docker hashes 3 h).
> - **Results:** `results/*_b92.jsonl`, `results/pi_sampler_b92/`, a separate B9.2 section in `RESULTS.md`.
>
> Before freezing, the owner decides whether B9.2 also reports `pad-p-b6` (the smallest G21 decode gain after
> `sleep` in B9) apart from H2, and whether the x86_64 window-8 loops should get the same change first (that
> would be another codec change and needs its own development measurement on a native x86_64 host).

## Development fuzzing of the fix (2026-11-18, pre-freeze, not gate 3)

On the M5 Max (aarch64, the NEON path active), commit `97778be` (code identical to `b73f1b8`), toolchain
`nightly-2026-10-11`, `cargo fuzz run -O -a` with CI's flags (`-timeout=20 -rss_limit_mb=2048`, malloc and length
limits per target), corpora seeded from `testdata/rawcodec/*.chunk` as CI does, 7,200 s each, one job per target:

| Target | Runs | Crashes |
|---|---|---|
| `decode_sealed` | 306,162,752 | 0 |
| `decode_v5` | 703,468,829 | 0 |
| `decode_v6` | 219,289,446 | 0 |
| `roundtrip` | 4,130,420 | 0 |

Whether the fuzzers reached the new window-8 loop was not measured (no coverage report). This is a development
check; B9.2's gate 3 still runs on the frozen commit after the owner's OK.
