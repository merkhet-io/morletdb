#!/bin/sh
# Study B9 driver: every remaining step in PROTOCOL.md order, restartable.
#
#   nohup caffeinate -ims evaluation/speed_b9/run_all.sh > /dev/null 2>&1 & disown
#
# Steps (each leaves $B/state/<step>.done and is skipped when it exists):
#   gate6mac   gate 6 on the M5 Max: the runner end to end on the development inputs (results/dev/)
#   gate8      build.json and the build record (PROTOCOL.md section 10), committed locally; results headers
#   inputs     prepare_b6.py benchmark into a fresh b9-work/, then b9.py verify (results/inputs.json)
#   copypi     the 12 chunk files, binaries and runners to the Pi, SHA-256 checked there
#   macspeed   6.C: 34 blocks A-B-B-A-A-B-B-A x 3 passes, budget 2 h
#   c7113c9    6.D: 34 blocks A-B-B-A x 3 passes (A = c7113c9, B = candidate), budget 1 h
#   pilaunch   step 5 started detached on the Pi (pi_all.sh: hashes, tests, speed; budget 8 h)
#   hashes_*   H3(a) in parallel with the Pi: macOS/arm64, Linux/arm64, Linux/amd64 (emulated), both arms, 34 inputs
#   chunkdiff  6.D's differing chunks, c7113c9 against the candidate (macOS)
#   piwait     until the Pi is done (relaunches pi_all.sh if it is no longer running)
#   pifetch    the Pi's records to results/, inputs deleted from the Pi
#   platforms  H3(a): every platform's and arm's hash equal per input and configuration
#   report     section 7's tables (results/report.md, results/c7113c9_report.md)
# Timed blocks resume by b9blocks.py's rules (a half-done block is void and redone from its first run). The first
# failed gate or a B9 stop writes "STOP: reason" to the log and $B/state/STOP; the driver then refuses to run until
# that file is removed by a person.
set -u
W=$(cd "$(dirname "$0")/../.." && pwd)
H=$W/evaluation/speed_b9
R=$H/results
B=/private/tmp/claude-502/-Users-zin-sophia-morletdb/b9124922-fe68-4e87-a54d-94a8303730c0/scratchpad/b9
PI=${B9_PI:-$(cat "$B/pi_host")}   # the Pi (user@host), kept out of the repository
LOG=$B/run_all.log
ST=$B/state
BIN=$B/build/bin
DATA=/Users/zin/sophia/morletdb/data
PY=/Users/zin/sophia/morletdb/.venv-b3/bin/python
mkdir -p "$ST"
export PATH="$HOME/.cargo/bin:$PATH"
log() { echo "$(date -u +%FT%TZ) $*" | tee -a "$LOG"; }
stop() { log "STOP: $*"; echo "$*" > "$ST/STOP"; exit 1; }
done_() { touch "$ST/$1.done"; log "step $1 done"; }
need() { [ ! -f "$ST/$1.done" ]; }
[ -f "$ST/STOP" ] && { log "refusing to run: $ST/STOP exists ($(cat "$ST/STOP"))"; exit 1; }
log "run_all start (pid $$)"

TWELVE="cx ims sleep ecg pad-c-b6 pad-p-b6 b3-vibration_1 b3-phase_current_1 b3-phase_current_2 b3-force b3-speed b3-torque"
ELF="Air-pressure Air-sensor Basel-temp Basel-wind Bird-migration Bitcoin-price City-lat City-lon City-temp Dew-point-temp Food-price IR-bio-temp PM10-dust POI-lon SSD-bench Stocks-DE Stocks-UK Wind-Speed"
ELFDEV="Blockchain-tr POI-lat Stocks-USA electric_vehicle_charging"
ALL34="$TWELVE $ELF $ELFDEV"
specs() { d=$1; shift; s=""; for n in "$@"; do s="$s $n=$d/$n.bin"; done; echo "$s"; }
deadline() { f="$ST/$1.start"; [ -f "$f" ] || date +%s > "$f"; echo $(( $(cat "$f") + $2 )); }

# ---- gate 6 on the M5 Max (development data)
if need gate6mac; then
  DEV="pad-c-b6 pad-p-b6 femto-dev xjtu-dev Blockchain-tr POI-lat Stocks-USA electric_vehicle_charging b3-vibration_1 b3-phase_current_1 b3-phase_current_2 b3-force b3-speed b3-torque ka09 syn_current syn_resonance apg_wide syn_big"
  log "gate 6: M5 Max runner on the development inputs"
  python3 -I "$H/b9.py" mac-speed "$R/dev/mac_speed_dev.jsonl" "$R/dev/mac_machine" \
    A=$BIN/macos-arm64/baseline/b9codec B=$BIN/macos-arm64/candidate/b9codec --label dev \
    $(specs "$B/dev-work/inputs" $DEV) >> "$LOG" 2>&1 || stop "gate 6: the M5 Max runner failed on development data"
  python3 -I "$H/b9.py" report "$R/dev/mac_dev_report.json" "$R/dev/mac_dev_report.md" dev "$R/dev/mac_speed_dev.jsonl" >> "$LOG" 2>&1 \
    || stop "gate 6: report on development data failed"
  done_ gate6mac
fi

# ---- gate 8: the build record
if need gate8; then
  python3 -I "$H/build_record.py" "$B/build" >> "$LOG" 2>&1 || stop "gate 8: build record not written"
  CAND=$(git -C "$W" rev-parse 8517ef1); BASE=$(git -C "$W" rev-parse 9361aba)
  for f in mac_speed.jsonl c7113c9_speed.jsonl pi_speed.jsonl platforms_macos-arm64.jsonl platforms_linux-arm64.jsonl platforms_linux-amd64.jsonl; do
    [ -f "$R/$f" ] || printf '{"header":"B9 results","candidate":"%s","baseline":"%s","written":"%s"}\n' "$CAND" "$BASE" "$(date -u +%FT%TZ)" > "$R/$f"
  done
  git -C "$W" add evaluation/speed_b9 >> "$LOG" 2>&1
  git -C "$W" commit -q -m "speed_b9: build record (gate 8) (#394)

Gate 6 on the M5 Max (development data), results/build.json with the candidate
8517ef1 first, the build record appended to PROTOCOL.md section 10, and the results
files' header lines. Written before any benchmark input is read.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>" >> "$LOG" 2>&1 || stop "gate 8: commit failed"
  log "build record committed: $(git -C "$W" rev-parse --short HEAD)"
  done_ gate8
fi

# ---- section 4: the benchmark inputs (read for the first time here)
if need inputs; then
  rm -rf "$B/b9-work"
  log "prepare_b6.py benchmark into a fresh $B/b9-work"
  MORLET_DATA=$DATA "$PY" -I "$W/evaluation/storage_b6/prepare_b6.py" benchmark "$B/b9-work" >> "$LOG" 2>&1 \
    || stop "prepare_b6.py benchmark failed"
  python3 -I "$H/b9.py" verify "$B/b9-work" "$R/inputs.json" >> "$LOG" 2>&1 || stop "an input chunk file differs from B6's (section 4)"
  python3 -I - "$R/inputs.json" "$(git -C "$W" rev-parse 8517ef1)" <<'EOF'
import json, sys
p, c = sys.argv[1], sys.argv[2]
d = json.load(open(p))
json.dump({"candidate": c, **d}, open(p, "w"), indent=1)
open(p, "a").write("\n")
EOF
  done_ inputs
fi

# ---- the 12 inputs to the Pi (before step 2)
if need copypi; then
  ssh $PI 'mkdir -p ~/b9/inputs ~/b9/bin/baseline ~/b9/bin/candidate' || stop "Pi unreachable"
  scp -q $BIN/linux-arm64/baseline/b9codec $PI:b9/bin/baseline/ && scp -q $BIN/linux-arm64/candidate/b9codec $PI:b9/bin/candidate/ \
    && scp -q "$H/b9pi.py" "$H/b9blocks.py" "$H/pi_steps.sh" "$H/pi_all.sh" $PI:b9/ || stop "copy to the Pi failed"
  ssh $PI 'test -f ~/b9/pi_speed.jsonl' || scp -q "$R/pi_speed.jsonl" $PI:b9/pi_speed.jsonl
  : > "$B/inputs.sha256"
  for n in $TWELVE; do
    scp -q "$B/b9-work/inputs/$n.bin" $PI:b9/inputs/ || stop "copy of $n to the Pi failed"
    python3 -I -c "import json,sys; d={r['input']:r for r in json.load(open('$R/inputs.json'))['inputs']}; print(d['$n']['b6_chunk_file_sha256']+'  inputs/$n.bin')" >> "$B/inputs.sha256"
  done
  scp -q "$B/inputs.sha256" $PI:b9/inputs.sha256
  ssh $PI 'cd ~/b9 && sha256sum -c inputs.sha256' >> "$LOG" 2>&1 || stop "input SHA-256 mismatch on the Pi"
  done_ copypi
fi

# ---- step 2: M5 Max speed (6.C)
if need macspeed; then
  log "6.C M5 Max speed: 34 blocks"
  python3 -I "$H/b9.py" mac-speed "$R/mac_speed.jsonl" "$R/machine/mac" \
    A=$BIN/macos-arm64/baseline/b9codec B=$BIN/macos-arm64/candidate/b9codec --label b9 \
    --deadline "$(deadline macspeed 7200)" $(specs "$B/b9-work/inputs" $ALL34) >> "$LOG" 2>&1 \
    || stop "6.C stopped (round-trip mismatch or hash difference; see results/mac_speed.jsonl)"
  done_ macspeed
fi

# ---- step 3: the reported c7113c9 arm (6.D)
if need c7113c9; then
  log "6.D c7113c9 arm: 34 blocks A-B-B-A"
  python3 -I "$H/b9.py" mac-speed "$R/c7113c9_speed.jsonl" "$R/machine/mac" \
    A=$BIN/macos-arm64/c7113c9/b9codec B=$BIN/macos-arm64/candidate/b9codec --label c7113c9 --order ABBA \
    --per-arm-hashes --deadline "$(deadline c7113c9 3600)" $(specs "$B/b9-work/inputs" $ALL34) >> "$LOG" 2>&1 \
    || stop "6.D stopped (round-trip mismatch; see results/c7113c9_speed.jsonl)"
  done_ c7113c9
fi

# ---- step 5 on the Pi, detached there; step 4 here meanwhile
pi_running() { ssh $PI 'pgrep -f "[s]h pi_all.sh|[b]9pi.py speed" > /dev/null'; }
pi_launch() { ssh $PI 'cd ~/b9 && nohup sh pi_all.sh > /dev/null 2>&1 &' && log "pi_all.sh launched on the Pi"; }
if need pilaunch; then
  pi_running || pi_launch || stop "could not start the Pi steps"
  done_ pilaunch
fi
for plat in macos-arm64 linux-arm64 linux-amd64; do
  if need "hashes_$plat"; then
    log "H3(a) hashes on $plat"
    CAND=$(git -C "$W" rev-parse 8517ef1)
    head -1 "$R/platforms_$plat.jsonl" > "$R/platforms_$plat.jsonl.tmp" && mv "$R/platforms_$plat.jsonl.tmp" "$R/platforms_$plat.jsonl"
    sh "$H/hashes.sh" "$R/platforms_$plat.jsonl" $plat "$B/bin2/$plat" "$B/b9-work/inputs" $ALL34 >> "$LOG" 2>&1 \
      || stop "hashes on $plat failed (a round-trip mismatch aborts the harness)"
    done_ "hashes_$plat"
  fi
done
if need chunkdiff; then
  python3 -I "$H/b9.py" chunkdiff "$R/c7113c9_chunks.json" $BIN/macos-arm64/c7113c9/b9codec $BIN/macos-arm64/candidate/b9codec \
    $(specs "$B/b9-work/inputs" $ALL34) >> "$LOG" 2>&1 || stop "chunk comparison c7113c9/candidate failed"
  done_ chunkdiff
fi
if need piwait; then
  log "waiting for the Pi"
  while :; do
    if ssh $PI 'test -f ~/b9/state/STOP' 2>/dev/null; then
      scp -q $PI:b9/pi_all.log "$R/pi_all.log"; stop "Pi: $(ssh $PI 'cat ~/b9/state/STOP')"
    fi
    ssh $PI 'test -f ~/b9/state/all.done' 2>/dev/null && break
    if ! pi_running 2>/dev/null; then
      sleep 20
      ssh $PI 'test -f ~/b9/state/all.done || test -f ~/b9/state/STOP' 2>/dev/null || { log "Pi steps not running: relaunching"; pi_launch; }
    fi
    sleep 300
  done
  done_ piwait
fi
if need pifetch; then
  mkdir -p "$R/pi_sampler" "$R/machine/pi"
  scp -q $PI:b9/pi_speed.jsonl "$R/pi_speed.jsonl" && scp -q $PI:b9/pi_hashes.jsonl "$R/pi_hashes.jsonl" \
    && scp -q $PI:b9/pi_tests.log "$R/pi_tests.log" && scp -q $PI:b9/pi_all.log "$R/pi_all.log" \
    && scp -q -r "$PI:b9/pi_sampler/." "$R/pi_sampler/" && scp -q -r "$PI:b9/machine/." "$R/machine/pi/" \
    || stop "fetching the Pi's records failed"
  ssh $PI 'rm -rf ~/b9/inputs' && log "inputs deleted from the Pi"
  done_ pifetch
fi
if need platforms; then
  python3 -I "$H/b9.py" platforms "$R/platforms.json" "$R"/platforms_*.jsonl "$R/pi_hashes.jsonl" >> "$LOG" 2>&1 \
    || stop "H3(a): a hash differs between platforms or arms"
  done_ platforms
fi
if need report; then
  python3 -I "$H/b9.py" report "$R/report.json" "$R/report.md" b9 "$R/mac_speed.jsonl" "$R/pi_speed.jsonl" >> "$LOG" 2>&1 \
    || stop "report failed"
  python3 -I "$H/b9.py" report "$R/c7113c9_report.json" "$R/c7113c9_report.md" c7113c9 "$R/c7113c9_speed.jsonl" >> "$LOG" 2>&1 \
    || stop "c7113c9 report failed"
  done_ report
fi
log "ALL DONE"
