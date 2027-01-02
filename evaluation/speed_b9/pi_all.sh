#!/bin/sh
# Study B9 step 5 on the Raspberry Pi 3B+ (PROTOCOL.md section 6.A step 5, 6.B), run detached on the Pi host in
# ~/b9 by run_all.sh: the inputs' SHA-256, then the hashes, the tests, then the speed blocks. Restartable: each step
# leaves state/<step>.done; the speed blocks resume by b9blocks.py's rules. The 8-hour budget counts from the first
# start (state/start). A failure writes state/STOP with the reason and stops.
cd ~/b9 || exit 1
mkdir -p state
NAMES="cx ims sleep ecg pad-c-b6 pad-p-b6 b3-vibration_1 b3-phase_current_1 b3-phase_current_2 b3-force b3-speed b3-torque"
log() { echo "$(date -u +%FT%TZ) $*" >> pi_all.log; }
stop() { log "STOP: $*"; echo "$*" > state/STOP; exit 1; }
[ -f state/STOP ] && { log "refusing to run: state/STOP exists ($(cat state/STOP))"; exit 1; }
[ -f state/start ] || date +%s > state/start
DEADLINE=$(( $(cat state/start) + 8 * 3600 ))
log "pi_all start (deadline $(date -u -d @$DEADLINE +%FT%TZ))"

if [ ! -f state/inputs.done ]; then
  sha256sum -c inputs.sha256 >> pi_all.log 2>&1 || stop "input SHA-256 mismatch on the Pi"
  touch state/inputs.done; log "inputs verified"
fi
if [ ! -f state/hashes.done ]; then
  rm -f pi_hashes.jsonl
  sh pi_steps.sh hashes pi_hashes.jsonl $NAMES || stop "pi hashes failed"
  touch state/hashes.done; log "hashes done"
fi
if [ ! -f state/tests.done ]; then
  rm -f pi_tests.log
  sh pi_steps.sh tests pi_tests.log; grep -q "overall exit 0" pi_tests.log || stop "H3(b) tests failed on the Pi"
  touch state/tests.done; log "tests done"
fi
if [ ! -f state/speed.done ]; then
  SPECS=""; for n in $NAMES; do SPECS="$SPECS $n=inputs/$n.bin"; done
  python3 -I b9pi.py speed pi_speed.jsonl pi_sampler machine A=./bin/baseline/b9codec B=./bin/candidate/b9codec \
    --label b9 --deadline $DEADLINE $SPECS >> pi_all.log 2>&1 || stop "pi speed runner stopped (see pi_speed.jsonl)"
  touch state/speed.done; log "speed done"
fi
touch state/all.done; log "pi_all done"
