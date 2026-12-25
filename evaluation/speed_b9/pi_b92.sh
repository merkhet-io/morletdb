#!/bin/sh
# Amendment B9.2 (PROTOCOL.md section 13) on the Raspberry Pi 3B+, run detached on the Pi host in ~/b9 by
# run_b92.sh: the 12 inputs' SHA-256, the phase-current inputs split as B9.3, then the hashes, the tests and the
# speed blocks of both arms (bin92/), label b92. Each input runs under the start rule that measured it before:
# B9's (below 60 C) for the nine B9 inputs, B9.1's (at most 50.0 C) for b3-vibration_1, B9.3's (at most 50.0 C,
# three parts) for the two phase-current inputs, in B6's order. Restartable; budget 48 h from the first start.
cd ~/b9 || exit 1
S=state-b92
mkdir -p $S
NAMES="cx ims sleep ecg pad-c-b6 pad-p-b6 b3-vibration_1 b3-phase_current_1 b3-phase_current_2 b3-force b3-speed b3-torque"
SPLIT="b3-phase_current_1 b3-phase_current_2"
log() { echo "$(date -u +%FT%TZ) $*" >> pi_b92.log; }
stop() { log "STOP: $*"; echo "$*" > $S/STOP; exit 1; }
[ -f $S/STOP ] && { log "refusing to run: $S/STOP exists ($(cat $S/STOP))"; exit 1; }
[ -f $S/start ] || date +%s > $S/start
DEADLINE=$(( $(cat $S/start) + 48 * 3600 ))
log "pi_b92 start (deadline $(date -u -d @$DEADLINE +%FT%TZ))"

if [ ! -f $S/inputs.done ]; then
  sha256sum -c inputs.sha256 >> pi_b92.log 2>&1 || stop "input SHA-256 mismatch on the Pi"
  rm -rf inputs/b92; : > b92_parts.txt
  for n in $SPLIT; do
    python3 -I split_input.py inputs/$n.bin 3 inputs/b92 >> b92_parts.txt || stop "split of $n failed"
  done
  cat b92_parts.txt >> pi_b92.log
  touch $S/inputs.done; log "inputs verified and split"
fi
if [ ! -f $S/hashes.done ]; then
  rm -f pi_hashes_b92.jsonl
  B9_BIN=bin92 sh pi_steps.sh hashes pi_hashes_b92.jsonl $NAMES || stop "pi hashes failed"
  touch $S/hashes.done; log "hashes done"
fi
if [ ! -f $S/tests.done ]; then
  rm -f pi_tests_b92.log
  B9_PITEST=pitest92 sh pi_steps.sh tests pi_tests_b92.log
  grep -q "overall exit 0" pi_tests_b92.log || stop "H3(b) tests failed on the Pi"
  touch $S/tests.done; log "tests done"
fi
# speed, in B6's order, one runner call per group of inputs that share a start rule
run() {   # run STEP TEMP_MAX(empty = B9's rule) SPEC...
  step=$1; t=$2; shift 2
  [ -f $S/speed-$step.done ] && return 0
  log "speed $step (start bound: ${t:-B9 rule, below 60 C})"
  if [ -n "$t" ]; then
    B9_START_TEMP_MAX=$t python3 -I b9pi.py speed pi_speed_b92.jsonl pi_sampler_b92 machine \
      A=./bin92/baseline/b9codec B=./bin92/candidate/b9codec --label b92 --deadline $DEADLINE "$@" >> pi_b92.log 2>&1
  else
    python3 -I b9pi.py speed pi_speed_b92.jsonl pi_sampler_b92 machine \
      A=./bin92/baseline/b9codec B=./bin92/candidate/b9codec --label b92 --deadline $DEADLINE "$@" >> pi_b92.log 2>&1
  fi || stop "pi speed runner stopped in step $step (see pi_speed_b92.jsonl)"
  touch $S/speed-$step.done; log "speed $step done"
}
spec() { for n in "$@"; do printf ' %s=inputs/%s.bin' $n $n; done; }
parts() { for n in "$@"; do for i in 1 2 3; do printf ' %s.part%s=inputs/b92/%s.part%sof3.bin' $n $i $n $i; done; done; }
run 1 "" $(spec cx ims sleep ecg pad-c-b6 pad-p-b6)
run 2 50.0 $(spec b3-vibration_1)
run 3 50.0 $(parts $SPLIT)
run 4 "" $(spec b3-force b3-speed b3-torque)
touch $S/all.done; log "pi_b92 done"
