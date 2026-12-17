#!/bin/sh
# Amendment B9.2 driver (PROTOCOL.md section 13): every step in the amendment's order, restartable like run_all.sh.
#
#   nohup caffeinate -ims evaluation/speed_b9/run_b92.sh > /dev/null 2>&1 & disown
#
# Steps (each leaves $B/state/<step>.done):
#   build      both arms (9361aba, b73f1b8) with B9's harness (b9codec of 8517ef1), build.sh; the candidate's
#              linux/arm64 test binaries for the Pi (pitest92)
#   gate2      tests, clippy, fmt on a git archive of b73f1b8 (macOS/arm64); grizzbit's tests under linux/amd64
#   gate3      fuzzing, 4 targets x at least 2 CPU-hours (results/b92/fuzz/)
#   gate4      Kani, the 20 harnesses of verification.yml
#   devinputs  prepare_b6.py dev; gate 7: development hashes of both arms, macOS/arm64 and linux/arm64
#   gate8      the build record (PROTOCOL.md section 14) committed before any benchmark input is read
#   inputs     prepare_b6.py benchmark into a fresh work directory, b9.py verify
#   copypi     binaries, test binaries, runners and the 12 inputs to the Pi, SHA-256 checked there
#   macspeed   6.C: the 12 inputs, A-B-B-A-A-B-B-A x 3 passes, budget 2 h (waits until no build/fuzz runs)
#   pilaunch   pi_b92.sh detached on the Pi (budget 48 h)
#   hashes_*   H3(a): macOS/arm64, linux/arm64, linux/amd64 (emulated), both arms, the 34 inputs
#   piwait, pifetch, platforms (with B9's recorded hashes), report
set -u
W=$(cd "$(dirname "$0")/../.." && pwd)
H=$W/evaluation/speed_b9
R=$H/results/b92
B=${B92_DIR:-/private/tmp/claude-502/-Users-zin-sophia-morletdb/b9124922-fe68-4e87-a54d-94a8303730c0/scratchpad/b92}
PI=${B9_PI:-$(cat "$B/pi_host")}   # the Pi (user@host), kept out of the repository
# Fail fast when the Pi is unreachable instead of hanging (a lost network hung pi_running for 12.5 h, 2026-12-17)
SSHO="-o ConnectTimeout=20 -o ServerAliveInterval=30 -o ServerAliveCountMax=4 -o BatchMode=yes"
LOG=$B/run_b92.log
ST=$B/state
BIN=$B/build/bin
MAIN=$(cd "$(git -C "$W" rev-parse --path-format=absolute --git-common-dir)/.." && pwd)   # the main checkout (data, venv)
DATA=${MORLET_DATA:-$MAIN/data}
PY=${B9_PY:-$MAIN/.venv-b3/bin/python}
CAND=b73f1b8; BASE=9361aba; HC=8517ef1
IMAGE=rust@sha256:114c7a4425406451c2866b6aafe69fe29b1b298832db1277d411ac73c82d04d6   # rust:1.99.0-bookworm
mkdir -p "$ST" "$R"
export PATH="$HOME/.cargo/bin:$PATH"
log() { echo "$(date -u +%FT%TZ) $*" | tee -a "$LOG"; }
stop() { log "STOP: $*"; echo "$*" > "$ST/STOP"; exit 1; }
done_() { touch "$ST/$1.done"; log "step $1 done"; }
need() { [ ! -f "$ST/$1.done" ]; }
[ -f "$ST/STOP" ] && { log "refusing to run: $ST/STOP exists ($(cat "$ST/STOP"))"; exit 1; }
log "run_b92 start (pid $$)"

TWELVE="cx ims sleep ecg pad-c-b6 pad-p-b6 b3-vibration_1 b3-phase_current_1 b3-phase_current_2 b3-force b3-speed b3-torque"
ELF="Air-pressure Air-sensor Basel-temp Basel-wind Bird-migration Bitcoin-price City-lat City-lon City-temp Dew-point-temp Food-price IR-bio-temp PM10-dust POI-lon SSD-bench Stocks-DE Stocks-UK Wind-Speed"
ELFDEV="Blockchain-tr POI-lat Stocks-USA electric_vehicle_charging"
ALL34="$TWELVE $ELF $ELFDEV"
DEV="pad-c-b6 pad-p-b6 femto-dev xjtu-dev Blockchain-tr POI-lat Stocks-USA electric_vehicle_charging b3-vibration_1 b3-phase_current_1 b3-phase_current_2 b3-force b3-speed b3-torque"
specs() { d=$1; shift; s=""; for n in "$@"; do s="$s $n=$d/$n.bin"; done; echo "$s"; }
deadline() { f="$ST/$1.start"; [ -f "$f" ] || date +%s > "$f"; echo $(( $(cat "$f") + $2 )); }
src_of() { rm -rf "$2"; mkdir -p "$2"; git -C "$W" archive "$1" | tar xf - -C "$2"; }

# ---- build
if need build; then
  log "build: baseline $BASE, candidate $CAND, harness $HC"
  rm -rf "$B/build"
  sh "$H/build.sh" "$B/build" $HC baseline=$BASE candidate=$CAND >> "$LOG" 2>&1 || stop "build failed"
  log "candidate's linux/arm64 test binaries for the Pi"
  src_of $CAND "$B/pitest92/full"
  rm -rf "$B/pitest92/bins" "$B/pitest92/src"; mkdir -p "$B/pitest92/bins" "$B/pitest92/src/crates"
  docker run --rm --platform linux/arm64 --pull never -v "$B/pitest92/full:/src:ro" -v "$B/pitest92/bins:/out" $IMAGE sh -c '
    cd /src && cargo test --locked -p grizzbit --no-run --target-dir /tmp/t 2>&1 | tail -3 &&
    find /tmp/t/debug/deps -maxdepth 1 -type f -perm -u+x ! -name "*.d" ! -name "*.so" -exec cp {} /out/ \;' >> "$LOG" 2>&1 \
    || stop "Pi test binaries failed to build"
  cp -R "$B/pitest92/full/crates/grizzbit" "$B/pitest92/src/crates/" && cp -R "$B/pitest92/full/testdata" "$B/pitest92/src/"
  rm -rf "$B/pitest92/full"
  done_ build
fi

# ---- gate 2: tests, clippy, fmt on the candidate (macOS/arm64), grizzbit under linux/amd64
if need gate2; then
  log "gate 2 on $CAND"
  src_of $CAND "$B/src-cand"
  G="$R/gate2.txt"
  { echo "B9.2 gate 2 on the candidate $(git -C "$W" rev-parse $CAND), $(sw_vers -productVersion) $(uname -m), $(date -u +%FT%TZ)"
    (cd "$B/src-cand" && cargo test --locked -p grizzbit -p morlet-core -p morlet-ffi -p morlet-sqlite 2>&1; echo "test exit $?") \
      | grep -E "^(test result|     Running|test exit)"
    (cd "$B/src-cand" && cargo clippy --locked -p grizzbit -p morlet-core -p morlet-ffi -p morlet-sqlite --all-targets -- -D warnings 2>&1 | tail -2; echo "clippy exit $?")
    (cd "$B/src-cand" && cargo fmt --all -- --check > /dev/null 2>&1; echo "fmt exit $?")
  } > "$G" 2>&1
  grep -q "test exit 0" "$G" && grep -q "fmt exit 0" "$G" && ! grep -q "test result: FAILED" "$G" || stop "gate 2 failed (see $G)"
  cargo clippy --version > /dev/null
  (cd "$B/src-cand" && cargo clippy --locked -p grizzbit -p morlet-core -p morlet-ffi -p morlet-sqlite --all-targets -- -D warnings > /dev/null 2>&1) \
    || stop "gate 2: clippy failed"
  log "gate 2: grizzbit tests under linux/amd64 (emulated)"
  docker run --rm --platform linux/amd64 --pull never -v "$B/src-cand:/src:ro" $IMAGE sh -c \
    'cd /src && cargo test --locked -p grizzbit --target-dir /tmp/t 2>&1 | grep -E "^(test result|     Running|LPC kernels)"; echo "x86 test exit $?"' \
    > "$R/gate2_x86.txt" 2>&1
  grep -q "test result: FAILED" "$R/gate2_x86.txt" && stop "gate 2: linux/amd64 tests failed"
  grep -q "test result: ok" "$R/gate2_x86.txt" || stop "gate 2: linux/amd64 tests did not run"
  done_ gate2
fi

# ---- gate 4: Kani
if need gate4; then
  log "gate 4: Kani"
  HARN=$(git -C "$W" show $CAND:.github/workflows/verification.yml | grep -o -- "--harness [A-Za-z0-9_:]*" | tr '\n' ' ')
  { echo "B9.2 gate 4 (H4): Kani on $(git -C "$W" rev-parse $CAND) (crates/grizzbit/src $(git -C "$W" rev-parse $CAND:crates/grizzbit/src)), $(date -u +%FT%TZ)"
    cargo kani --version; cbmc --version 2>/dev/null
    echo "Command: cargo kani $HARN"
    (cd "$B/src-cand/crates/grizzbit" && /usr/bin/time -l cargo kani $HARN 2>&1) | grep -E "^(Checking harness|VERIFICATION|Verification Time|Complete|Summary|.*successfully verified|.*real.*user)"
  } > "$R/kani.txt" 2>&1
  grep -q "Complete - 20 successfully verified harnesses, 0 failures, 20 total" "$R/kani.txt" || stop "gate 4: Kani did not verify 20/20"
  done_ gate4
fi

# ---- gate 3: fuzzing (never overlaps a timed step). Rounds continue the same corpora until every target has at
# least 2 CPU-hours over completed rounds (section 5: every run listed, completed runs count). libFuzzer's
# slow-unit-* files are replayed and reported, not findings; crash-, timeout-, oom- and leak- files are findings.
if need gate3; then
  F=$B/fuzz; mkdir -p "$F" "$R/fuzz"
  if [ ! -d "$F/src" ]; then
    src_of $CAND "$F/src"
    for t in decode_sealed decode_v5 decode_v6 roundtrip; do
      C=$F/corpus-$t; mkdir -p $C
      for f in "$F"/src/testdata/rawcodec/*.chunk; do
        b=$(basename "$f"); n=$(( $(wc -c < "$f") - 4 ))
        case "$t" in
          decode_sealed) head -c $n "$f" > "$C/$b" ;;
          decode_v5) case "$b" in v5-*) head -c $n "$f" > "$C/$b" ;; esac ;;
          decode_v6) case "$b" in v6-*) head -c $n "$f" > "$C/$b" ;; esac ;;
        esac
      done
    done
  fi
  cd "$F/src/crates/grizzbit" || stop "gate 3: no source"
  cargo +nightly-2026-10-11 fuzz build -O -a > "$F/build.log" 2>&1 || stop "gate 3: fuzz build failed"
  fuzz_summary() {
    python3 -I - "$F" "$R/fuzz/summary.json" <<'PYEOF'
import json, re, subprocess, sys
from pathlib import Path
F, out = Path(sys.argv[1]), Path(sys.argv[2])
res, short = {}, []
for t in ("decode_sealed", "decode_v5", "decode_v6", "roundtrip"):
    rounds = []
    for err in sorted(F.glob(f"{t}.r*.err")) + ([F / f"{t}.err"] if (F / f"{t}.err").exists() else []):
        tag = err.name[len(t) + 1:-4] or "r1"
        tag = "r1" if err.name == f"{t}.err" else tag
        base = err.with_suffix("")
        txt = err.read_text(errors="replace")
        u = re.search(r"([\d.]+) user", txt); sy = re.search(r"([\d.]+) sys", txt)
        ex = Path(str(base) + ".exit"); done = ex.exists() and ex.read_text().strip() == "exit 0"
        execs = re.findall(r"#(\d+)\s", txt)
        rounds.append({"round": tag, "completed": done, "exit": ex.read_text().strip() if ex.exists() else None,
                       "start": Path(str(base) + ".start").read_text().strip() if Path(str(base) + ".start").exists() else None,
                       "end": Path(str(base) + ".end").read_text().strip() if Path(str(base) + ".end").exists() else None,
                       "user_s": float(u.group(1)) if u else None, "sys_s": float(sy.group(1)) if sy else None,
                       "executions": int(execs[-1]) if execs else None})
    cpu = sum((r["user_s"] or 0) + (r["sys_s"] or 0) for r in rounds if r["completed"]) / 3600
    arts = sorted(q.name for q in (F / f"artifacts-{t}").iterdir()) if (F / f"artifacts-{t}").exists() else []
    findings = [a for a in arts if not a.startswith("slow-unit-")]
    slow = [a for a in arts if a.startswith("slow-unit-")]
    res[t] = {"rounds": rounds, "cpu_hours_completed": round(cpu, 3), "findings": findings, "slow_units": slow}
    if cpu < 2.0: short.append(t)
    if findings: res[t]["STOP"] = True
out.write_text(json.dumps(res, indent=1) + "\n")
print(json.dumps({t: (r["cpu_hours_completed"], len(r["findings"]), len(r["slow_units"])) for t, r in res.items()}))
sys.exit(2 if any(r["findings"] for r in res.values()) else (1 if short else 0))
PYEOF
  }
  # a timeout-* file is replayed alone with the same 20 s limit: if it does not reproduce (the Mac slept or stalled
  # during the run: every process froze together), it is moved aside and recorded; if it reproduces, it stays a finding
  replay_timeouts() {
    for t in decode_sealed decode_v5 decode_v6 roundtrip; do
      bin=$(ls -t fuzz/target/*/release/$t | head -1)
      for f in "$F/artifacts-$t"/timeout-*; do
        [ -f "$f" ] || continue
        if out=$("$bin" -timeout=20 -runs=1 "$f" 2>&1); then
          mkdir -p "$F/not_reproduced-$t"; mv "$f" "$F/not_reproduced-$t/"
          echo "$t $(basename "$f") not reproduced: $(echo "$out" | grep -o 'Executed .* in [0-9]* ms' | sed "s|$F/||")" >> "$R/fuzz/timeouts_replayed.txt"
        else
          echo "$t $(basename "$f") REPRODUCED" >> "$R/fuzz/timeouts_replayed.txt"
        fi
      done
    done
  }
  # round 1 was written as <target>.err/.exit/.start/.end; later rounds as <target>.rN.*
  while :; do
    replay_timeouts
    fuzz_summary >> "$LOG" 2>&1; rc=$?
    [ $rc -eq 2 ] && stop "gate 3: a fuzz target found a crash, timeout, OOM or leak (see results/b92/fuzz)"
    [ $rc -eq 0 ] && break
    n=2; while [ -f "$F/decode_sealed.r$n.err" ]; do n=$((n+1)); done
    [ $n -gt 6 ] && stop "gate 3: under 2 CPU-hours after 5 rounds"
    log "gate 3: round $n (continuing the corpora)"
    for t in decode_sealed decode_v5 decode_v6 roundtrip; do
      ml=64; mx=65536; [ $t = roundtrip ] && ml=256 && mx=300000
      mkdir -p "$F/artifacts-$t"
      ( date -u +%FT%TZ > "$F/$t.r$n.start"
        /usr/bin/time -l cargo +nightly-2026-10-11 fuzz run -O -a $t "$F/corpus-$t" -- -max_total_time=7600 -timeout=20 \
          -rss_limit_mb=2048 -malloc_limit_mb=$ml -max_len=$mx -artifact_prefix="$F/artifacts-$t/" > "$F/$t.r$n.log" 2> "$F/$t.r$n.err"
        echo "exit $?" > "$F/$t.r$n.exit"; date -u +%FT%TZ > "$F/$t.r$n.end" ) &
    done
    wait
  done
  # slow units: replayed alone, each decode time recorded (a diagnostic, not a finding)
  for t in decode_sealed decode_v5 decode_v6 roundtrip; do
    bin=$(ls -t fuzz/target/*/release/$t | head -1)
    ls "$F/artifacts-$t"/slow-unit-* > /dev/null 2>&1 && "$bin" "$F/artifacts-$t"/slow-unit-* 2>&1 | grep "^Executed" | sed "s|$F/||" >> "$R/fuzz/slow_units_replayed.txt"
  done
  for t in decode_sealed decode_v5 decode_v6 roundtrip; do tail -25 "$F/$t.err" > "$R/fuzz/$t.tail.txt"; done
  cd "$W"
  done_ gate3
fi

# ---- development inputs and gate 7 (development hashes, both arms, macOS/arm64 and linux/arm64)
if need devinputs; then
  log "development inputs and gate 7"
  rm -rf "$B/dev-work"
  MORLET_DATA=$DATA "$PY" -I "$W/evaluation/storage_b6/prepare_b6.py" dev "$B/dev-work" >> "$LOG" 2>&1 || stop "prepare_b6.py dev failed"
  : > "$R/gate7_hashes.jsonl"
  for plat in macos-arm64 linux-arm64; do
    sh "$H/hashes.sh" "$R/gate7_hashes.jsonl" $plat "$BIN/$plat" "$B/dev-work/inputs" $DEV >> "$LOG" 2>&1 || stop "gate 7: hashing failed on $plat"
  done
  python3 -I "$H/b9.py" platforms "$R/gate7.json" "$R/gate7_hashes.jsonl" >> "$LOG" 2>&1 || stop "gate 7: development hashes differ"
  done_ devinputs
fi

# ---- gate 8: the build record (PROTOCOL.md section 14), before any benchmark input is read
if need gate8; then
  python3 -I - "$W" "$B/build" "$R" <<'EOF' >> "$LOG" 2>&1 || stop "gate 8: build record not written"
import json, subprocess, sys
from pathlib import Path
W, build, R = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
git = lambda *a: subprocess.run(["git", "-C", str(W), *a], capture_output=True, text=True).stdout.strip()
bins = {}
for line in open(build / "binaries.sha256"):
    sha, p = line.split(); _, plat, arm, _ = p.split("/"); bins.setdefault(plat, {})[arm] = sha
b9 = json.loads((W / "evaluation/speed_b9/results/build.json").read_text())
def old(plat, arm):
    try: return b9["binaries"][plat][arm]["sha256"]
    except Exception: return None
fuzz = json.loads((R / "fuzz/summary.json").read_text())
gate7 = json.loads((R / "gate7.json").read_text())
assert git("rev-parse", "b73f1b8:crates/grizzbit/src") == "9bde6e37aad809a0ca3259a2b807e8cc6e46e502"
assert git("diff", "--stat", "8517ef1", "b73f1b8", "--", "crates/grizzbit/src") .count("|") == 1, "candidate differs beyond lpc_kernel.rs"
assert not git("diff", "--stat", "8517ef1", "HEAD", "--", "evaluation/speed_b9/b9codec"), "harness changed"
out = {"label": "b92", "candidate": git("rev-parse", "b73f1b8"), "baseline": git("rev-parse", "9361aba"),
       "harness": git("rev-parse", "8517ef1"), "amendment_commit": git("rev-parse", "b710662"),
       "codec_trees": {c: git("rev-parse", f"{c}:crates/grizzbit/src") for c in ("9361aba", "8517ef1", "b73f1b8")},
       "binaries": bins, "baseline_reproduces_b9": {p: (bins[p]["baseline"] == old(p, "baseline")) for p in bins},
       "build_env": (build / "build-env.txt").read_text(), "fuzz": fuzz,
       "gate7": {"inputs": gate7["inputs"], "all_equal": gate7["all_equal"]}}
(R / "build.json").write_text(json.dumps(out, indent=1) + "\n")
kani = (R / "kani.txt").read_text()
g2 = (R / "gate2.txt").read_text()
lines = ["", "## 14. Build record of amendment B9.2 (gate 8)", "",
         f"Written {subprocess.run(['date','-u','+%FT%TZ'],capture_output=True,text=True).stdout.strip()} by `run_b92.sh`, before any "
         "benchmark input was read by a timed run. Details: `results/b92/build.json`.", "",
         f"- **Candidate** `{out['candidate']}` (grizzbit/src `{out['codec_trees']['b73f1b8']}`), **baseline** `{out['baseline']}`, "
         f"harness `b9codec` of `{out['harness']}`.",
         "- **Binaries (SHA-256):**"]
for plat in sorted(bins):
    for arm in ("baseline", "candidate"):
        same = "" if arm == "candidate" else (" (B9's build reproduced)" if out["baseline_reproduces_b9"][plat] else
                                             f" (**differs from B9's** `{(old(plat, arm) or 'none')[:12]}…`)")
        lines.append(f"  - {plat} {arm}: `{bins[plat][arm]}`{same}")
lines += ["- **Gate 2:** " + ("passed" if "test exit 0" in g2 else "see results/b92/gate2.txt") +
          " (tests, clippy `-D warnings`, fmt on macOS/arm64; grizzbit's tests under linux/amd64 in `results/b92/gate2_x86.txt`).",
          "- **Gate 3 (fuzzing):** " + ", ".join(f"`{t}` {r['cpu_hours_completed']} CPU-h over {sum(1 for x in r['rounds'] if x['completed'])} completed rounds" for t, r in fuzz.items()) +
          "; no crash, timeout, OOM or leak. libFuzzer wrote " + str(sum(len(r['slow_units']) for r in fuzz.values())) +
          " slow-unit files while the Mac was heavily loaded (load average up to about 17 from other work); replayed alone each "
          "decodes in at most a few ms (`results/b92/fuzz/slow_units_replayed.txt`), so they are not findings. Round 1 got "
          "about 0.97 CPU-hours per target in 2.1 hours of wall time for the same reason, so rounds continued the corpora "
          "until each target had at least 2 CPU-hours (section 5 counts completed runs). Round 2 was interrupted: the Mac, on "
          "battery with its lid closed, slept (pmset log, 12:13-13:00 CET), every fuzzer froze at once and libFuzzer reported "
          "timeouts after about 1,015 s; replayed alone, each of those inputs decodes in at most 16 ms "
          "(`results/b92/fuzz/timeouts_replayed.txt`). Interrupted rounds are listed and do not count.",
          "- **Gate 4 (Kani):** " + next((l for l in kani.splitlines() if l.startswith("Complete")), "see kani.txt") + ".",
          f"- **Gate 7:** development hashes equal across both arms on macOS/arm64 and linux/arm64 ({gate7['inputs']} inputs).",
          "- **Gate 1 (CI)** runs on the pushed amendment commit; its runs are listed in `results/b92/ci_runs.txt`.",
          "- **Harness changes after the freeze (no criterion, input or rule changed):** `pi_steps.sh` takes the "
          "binary and test directories from `B9_BIN`/`B9_PITEST` (defaults unchanged); `b9.py report` aggregates an "
          "input split into three parts as section 12 prescribes (checked: it reproduces B9.3's 1.8061 for "
          "`b3-phase_current_1`); `run_b92.sh` and `pi_b92.sh` drive B9.2.",
          "- **Implementation details fixed here:** the Pi's speed steps run in B6's order in four runner calls "
          "(the six B9 inputs, `b3-vibration_1` at ≤ 50.0 °C, the two phase-current inputs' six parts at ≤ 50.0 °C, "
          "`b3-force`/`b3-speed`/`b3-torque`); the candidate's Pi test binaries are debug builds of `cargo test -p grizzbit` "
          "in rust:1.99.0-bookworm (linux/arm64)."]
p = W / "evaluation/speed_b9/PROTOCOL.md"
p.write_text(p.read_text().rstrip("\n") + "\n" + "\n".join(lines) + "\n")
print("build record written")
EOF
  for f in mac_speed.jsonl; do
    [ -f "$R/$f" ] || printf '{"header":"B9.2 results","candidate":"%s","baseline":"%s","written":"%s"}\n' \
      "$(git -C "$W" rev-parse $CAND)" "$(git -C "$W" rev-parse $BASE)" "$(date -u +%FT%TZ)" > "$R/$f"
  done
  gh run list -R merkhet-io/morletdb --branch perf/394-simd-lpc --commit "$(git -C "$W" rev-parse b710662)" --limit 30 \
    --json workflowName,conclusion,databaseId --jq '.[]|"\(.databaseId) \(.workflowName) \(.conclusion)"' > "$R/ci_runs.txt" 2>&1 || true
  git -C "$W" add evaluation/speed_b9 >> "$LOG" 2>&1
  git -C "$W" commit -q -m "speed_b9: B9.2 build record (gate 8) before any benchmark input is read (#394)

Both arms rebuilt (baseline 9361aba, candidate b73f1b8), gates 2, 3, 4 and 7 on the
candidate; PROTOCOL.md section 14 and results/b92/build.json.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>" >> "$LOG" 2>&1 || stop "gate 8: commit failed"
  log "build record committed: $(git -C "$W" rev-parse --short HEAD)"
  done_ gate8
fi

# ---- section 4: the benchmark inputs
if need inputs; then
  rm -rf "$B/b9-work"
  log "prepare_b6.py benchmark into a fresh $B/b9-work"
  MORLET_DATA=$DATA "$PY" -I "$W/evaluation/storage_b6/prepare_b6.py" benchmark "$B/b9-work" >> "$LOG" 2>&1 || stop "prepare_b6.py benchmark failed"
  python3 -I "$H/b9.py" verify "$B/b9-work" "$R/inputs.json" >> "$LOG" 2>&1 || stop "an input chunk file differs from B6's (section 4)"
  done_ inputs
fi

# ---- 6.C on the M5 Max: nothing else may build, test or fuzz meanwhile
if need macspeed; then
  while pgrep -x cargo > /dev/null || pgrep -x rustc > /dev/null || pgrep -f "cargo-fuzz|cargo-kani" > /dev/null; do
    log "waiting: a build, test or fuzz process is running"; sleep 300; done
  # the 2-hour budget starts with the step: start it only on AC power with the 5-minute load below 3
  until pmset -g batt | grep -q "AC Power" && [ "$(sysctl -n vm.loadavg | awk '{print ($3 < 3)}')" = 1 ]; do
    [ -f "$ST/macwait.logged" ] || { log "waiting for AC power and a 5-minute load below 3 before 6.C"; touch "$ST/macwait.logged"; }
    sleep 120; done
  log "6.C M5 Max speed: 12 blocks"
  python3 -I "$H/b9.py" mac-speed "$R/mac_speed.jsonl" "$R/machine/mac" \
    A=$BIN/macos-arm64/baseline/b9codec B=$BIN/macos-arm64/candidate/b9codec --label b92 \
    --deadline "$(deadline macspeed 7200)" $(specs "$B/b9-work/inputs" $TWELVE) >> "$LOG" 2>&1 \
    || stop "6.C stopped (round-trip mismatch or hash difference; see results/b92/mac_speed.jsonl)"
  done_ macspeed
fi

# ---- to the Pi
if need copypi; then
  ssh $SSHO $PI 'mkdir -p ~/b9/inputs ~/b9/bin92/baseline ~/b9/bin92/candidate ~/b9/pitest92' || stop "Pi unreachable"
  scp -q $SSHO $BIN/linux-arm64/baseline/b9codec $PI:b9/bin92/baseline/ && scp -q $SSHO $BIN/linux-arm64/candidate/b9codec $PI:b9/bin92/candidate/ \
    && scp -q $SSHO "$H/b9pi.py" "$H/b9blocks.py" "$H/pi_steps.sh" "$H/pi_b92.sh" "$H/split_input.py" $PI:b9/ \
    && scp -q $SSHO -r "$B/pitest92/bins" "$B/pitest92/src" $PI:b9/pitest92/ || stop "copy to the Pi failed"
  : > "$B/inputs.sha256"
  for n in $TWELVE; do
    ssh $SSHO $PI "test -f ~/b9/inputs/$n.bin" || scp -q $SSHO "$B/b9-work/inputs/$n.bin" $PI:b9/inputs/ || stop "copy of $n to the Pi failed"
    python3 -I -c "import json; d={r['input']:r for r in json.load(open('$R/inputs.json'))['inputs']}; print(d['$n']['b6_chunk_file_sha256']+'  inputs/$n.bin')" >> "$B/inputs.sha256"
  done
  scp -q $SSHO "$B/inputs.sha256" $PI:b9/inputs.sha256
  ssh $SSHO $PI 'cd ~/b9 && sha256sum -c inputs.sha256' >> "$LOG" 2>&1 || stop "input SHA-256 mismatch on the Pi"
  done_ copypi
fi

# ---- the Pi detached; Docker hashes here meanwhile
pi_running() { ssh $SSHO $PI 'pgrep -f "[s]h pi_b92.sh|[b]9pi.py speed" > /dev/null'; }
# Only the job is backgrounded, with all three streams redirected: `cd ... && nohup ... &` backgrounds the whole
# list as a subshell whose output still goes to ssh, so ssh never returns (2026-12-16: hung until the network
# dropped 12.5 h later, while the Pi job itself ran and finished; reproduced and checked 2026-12-17)
pi_launch() { ssh -n $SSHO $PI 'cd ~/b9 || exit 1; nohup sh pi_b92.sh > /dev/null 2>&1 < /dev/null &' && log "pi_b92.sh launched on the Pi"; }
if need pilaunch; then
  pi_running || pi_launch || stop "could not start the Pi steps"
  done_ pilaunch
fi
for plat in macos-arm64 linux-arm64 linux-amd64; do
  if need "hashes_$plat"; then
    log "H3(a) hashes on $plat"
    rm -f "$R/platforms_$plat.jsonl"
    sh "$H/hashes.sh" "$R/platforms_$plat.jsonl" $plat "$BIN/$plat" "$B/b9-work/inputs" $ALL34 >> "$LOG" 2>&1 \
      || stop "hashes on $plat failed (a round-trip mismatch aborts the harness)"
    done_ "hashes_$plat"
  fi
done
if need piwait; then
  log "waiting for the Pi"
  while :; do
    if ssh $SSHO $PI 'test -f ~/b9/state-b92/STOP' 2>/dev/null; then
      scp -q $SSHO $PI:b9/pi_b92.log "$R/pi_b92.log"; stop "Pi: $(ssh $SSHO $PI 'cat ~/b9/state-b92/STOP')"
    fi
    ssh $SSHO $PI 'test -f ~/b9/state-b92/all.done' 2>/dev/null && break
    if ! pi_running 2>/dev/null; then
      sleep 20
      ssh $SSHO $PI 'test -f ~/b9/state-b92/all.done || test -f ~/b9/state-b92/STOP' 2>/dev/null || { log "Pi steps not running: relaunching"; pi_launch; }
    fi
    sleep 300
  done
  done_ piwait
fi
if need pifetch; then
  mkdir -p "$R/pi_sampler" "$R/machine/pi"
  scp -q $SSHO $PI:b9/pi_speed_b92.jsonl "$R/pi_speed.jsonl" && scp -q $SSHO $PI:b9/pi_hashes_b92.jsonl "$R/pi_hashes.jsonl" \
    && scp -q $SSHO $PI:b9/pi_tests_b92.log "$R/pi_tests.log" && scp -q $SSHO $PI:b9/pi_b92.log "$R/pi_b92.log" \
    && scp -q $SSHO $PI:b9/b92_parts.txt "$R/b92_parts.txt" \
    && scp -q $SSHO -r "$PI:b9/pi_sampler_b92/." "$R/pi_sampler/" && scp -q $SSHO -r "$PI:b9/machine/." "$R/machine/pi/" \
    || stop "fetching the Pi's records failed"
  ssh $SSHO $PI 'rm -rf ~/b9/inputs/b92' && log "B9.2 parts deleted from the Pi"
  done_ pifetch
fi
if need platforms; then
  # H3: every platform and arm of B9.2 and every hash B9 recorded must agree; B9.2's rows get a "-b92" suffix
  T=$B/platforms-tmp; rm -rf "$T"; mkdir -p "$T"
  for f in "$R"/platforms_*.jsonl "$R/pi_hashes.jsonl"; do
    sed 's/"platform":"\([^"]*\)"/"platform":"\1-b92"/' "$f" > "$T/$(basename "$f")"
  done
  python3 -I "$H/b9.py" platforms "$R/platforms.json" "$T"/*.jsonl "$H"/results/platforms_*.jsonl "$H/results/pi_hashes.jsonl" >> "$LOG" 2>&1 \
    || stop "H3(a): a hash differs between platforms, arms, or from B9's"
  done_ platforms
fi
if need report; then
  python3 -I "$H/b9.py" report "$R/report.json" "$R/report.md" b92 "$R/mac_speed.jsonl" "$R/pi_speed.jsonl" >> "$LOG" 2>&1 \
    || stop "report failed"
  done_ report
fi
log "ALL DONE"
