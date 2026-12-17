#!/usr/bin/env python3
"""Study B9 gate 8: writes results/build.json (the candidate commit first) and appends the build record to
PROTOCOL.md section 10, from the gate records under results/ and the build directory.

  python3 -I build_record.py BUILD_DIR
"""
import json
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
R = HERE / "results"
CANDIDATE, BASELINE, C7 = "8517ef1", "9361aba", "c7113c9"


def git(*a):
    return subprocess.run(["git", "-C", str(HERE), *a], capture_output=True, text=True).stdout.strip()


def main():
    build = Path(sys.argv[1])
    bins = {}
    for line in open(build / "binaries.sha256"):
        sha, p = line.split()
        _, plat, arm, _ = p.split("/")
        bins.setdefault(plat, {})[arm] = {"sha256": sha}
    fuzz = json.loads((R / "fuzz/summary.json").read_text())
    pi_dev = json.loads((R / "dev/pi_dev_report.json").read_text())
    mac_dev = json.loads((R / "dev/mac_dev_report.json").read_text())
    diff_src = git("diff", "--stat", "345eb26", CANDIDATE, "--", "crates/grizzbit/src") or "(empty)"
    diff_td = git("diff", "--stat", BASELINE, CANDIDATE, "--", "testdata/") or "(empty)"
    if diff_src != "(empty)" or diff_td != "(empty)":
        raise SystemExit("STOP: the candidate's codec tree or testdata differ (section 3 / H3(c))")
    out = {
        "candidate": git("rev-parse", CANDIDATE),
        "baseline": git("rev-parse", BASELINE),
        "reported_arm_c7113c9": git("rev-parse", C7),
        "protocol_commit": git("rev-parse", "e54541a"),
        "codec_trees": {f"{c} crates/grizzbit/src": git("rev-parse", f"{c}:crates/grizzbit/src")
                        for c in (CANDIDATE, "345eb26", BASELINE, C7)},
        "git diff 345eb26 candidate -- crates/grizzbit/src": diff_src,
        "git diff baseline candidate -- testdata/": diff_td,
        "harness": {"source": f"evaluation/speed_b9/b9codec at {CANDIDATE}",
                    "tree": git("rev-parse", f"{CANDIDATE}:evaluation/speed_b9/b9codec")},
        "binaries": bins,
        "images": {
            "rust:1.99.0-bookworm": "rust@sha256:114c7a4425406451c2866b6aafe69fe29b1b298832db1277d411ac73c82d04d6 "
                                    "(linux/arm64 and linux/amd64, local, not pulled during B9)",
            "pi python:3.12.10-slim-bookworm": "image id sha256:06001cf262e0684d505218be89ef045e23cc3270af43a127d4ab94"
                                               "a4a78e1344 (repo digest python@sha256:fd95fa221297a88e1cf49c55ec1828e"
                                               "dd7c5a428187e67b5d1805692d11588db), arm64, not pulled during B9"},
        "build_environment": (build / "build-env.txt").read_text(),
        "reproducibility": "build.sh run twice: all 12 binaries bit for bit identical",
        "fuzz": fuzz,
        "kani": (R / "kani.txt").read_text(),
        "development_figures": {"pi": pi_dev["rows"], "mac": mac_dev["rows"]},
    }
    (R / "build.json").write_text(json.dumps(out, indent=1) + "\n")

    def devtable(rows, machine):
        lines = ["| input | config | decode ratio | encode ratio |", "|---|---|---:|---:|"]
        for r in rows:
            if r["op"] == "decode" and r["config"] in ("G1", "G21+6"):
                e = next(x for x in rows if x["input"] == r["input"] and x["config"] == r["config"]
                         and x["op"] == "encode" and x["label"] == r["label"])
                lines.append(f"| {r['input']} | {r['config']} | {r['ratio']:.3f} | {e['ratio']:.3f} |")
        return "\n".join(lines)

    fz = "\n".join(f"| `{r['target']}` | {r['executions']:,} | {r['cpu_hours']:.3f} | {r['findings']} |"
                   for r in fuzz["runs"])
    bl = "\n".join(f"| {plat} | {arm} | `{v['sha256']}` |" for plat, d in bins.items() for arm, v in d.items())
    rec = f"""
### Build record (gate 8), written {subprocess.run(['date', '-u', '+%Y-%m-%d %H:%M UTC'], capture_output=True,
                                                   text=True).stdout.strip()}, before any benchmark input is read

**Candidate: `{out['candidate']}`.** Baseline: `{out['baseline']}`. Reported arm: `{out['reported_arm_c7113c9']}`.
- `git diff 345eb26 {CANDIDATE} -- crates/grizzbit/src`: empty (tree `{out['codec_trees'][CANDIDATE + ' crates/grizzbit/src']}`).
  Commits after `345eb26` change only CI workflows, `crates/grizzbit/tests/corpus_bytes.rs` (gate 5) and
  `evaluation/speed_b9/`.
- `git diff {BASELINE} {CANDIDATE} -- testdata/`: empty (H3(c)).
- Harness: `evaluation/speed_b9/b9codec` at `{CANDIDATE}` (tree `{out['harness']['tree']}`), copied into every arm.

**Toolchain and images.** rustc 1.99.0 (b940084d7 2026-09-28), LLVM 23.1.1, cargo 1.99.0, on macOS 27.0.1 arm64
and in `rust@sha256:114c7a44…` (linux/arm64, linux/amd64). `cargo build --release --locked --offline`, B8's profile
(`lto = "thin"`, `panic = "unwind"`), `RUSTFLAGS` unset, no `target-cpu`, a fresh target directory per arm. The
repository's `.cargo/config.toml` adds one macOS link argument (`-Wl,-undefined,dynamic_lookup`), the same in every
arm. The whole build ran twice: all 12 binaries bit for bit identical. The Pi image is the protocol's
(`sha256:06001cf2…`), present on the Pi, not pulled. Details: `results/build.json`.

| platform | arm | SHA-256 |
|---|---|---|
{bl}

**Gate 1 (CI).** `verification.yml` lists all 20 Kani harnesses; the native jobs and `core` run the H3(b) tests with
output shown. On `{CANDIDATE}` (PR #508; GitHub ran the merge commit 74a7b1b, same tree) all 21 checks passed.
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
{fz}

Total {fuzz['total_cpu_hours']:.2f} CPU hours; no crash, timeout, memory-limit violation or failed assertion.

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

{devtable(pi_dev['rows'], 'pi')}

M5 Max:

{devtable(mac_dev['rows'], 'mac')}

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
"""
    p = HERE / "PROTOCOL.md"
    text = p.read_text()
    marker = "(None yet. Amendments are dated, written before any benchmark input is read, and never change a criterion after\nthat point. The build record (gate 8) is appended here.)\n"
    if "### Build record (gate 8)" in text:
        raise SystemExit("STOP: a build record already exists in PROTOCOL.md")
    if marker not in text:
        raise SystemExit("STOP: PROTOCOL.md section 10 not as frozen")
    p.write_text(text.replace(marker, "No amendment was made before the run.\n" + rec))
    print("build record written")


if __name__ == "__main__":
    main()
