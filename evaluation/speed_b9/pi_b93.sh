#!/bin/sh
# Amendment B9.3 (PROTOCOL.md section 12) on the Raspberry Pi 3B+, run detached on the Pi host in ~/b9: waits until
# no other speed run is active, checks the two inputs' SHA-256, splits each into 3 parts of whole chunks (the parts
# add up to the input byte for byte; their SHA-256 are logged before any timed run), then the parts' speed blocks with
# B9.1's start condition (at most 50.0 C). Restartable like pi_b91.sh.
cd ~/b9 || exit 1
mkdir -p state-b93
NAMES="b3-phase_current_1 b3-phase_current_2"
log() { echo "$(date -u +%FT%TZ) $*" >> pi_b93.log; }
stop() { log "STOP: $*"; echo "$*" > state-b93/STOP; exit 1; }
[ -f state-b93/STOP ] && { log "refusing to run: state-b93/STOP exists ($(cat state-b93/STOP))"; exit 1; }
while pgrep -f "b9pi.py speed" >/dev/null; do sleep 60; done
if [ ! -f state-b93/inputs.done ]; then
  for n in $NAMES; do grep " inputs/$n.bin\$" inputs.sha256; done | sha256sum -c >> pi_b93.log 2>&1 \
    || stop "input SHA-256 mismatch on the Pi"
  for n in $NAMES; do
    python3 -I split_input.py inputs/$n.bin 3 inputs/b93 >> b93_parts.txt || stop "split of $n failed"
  done
  cat b93_parts.txt >> pi_b93.log
  touch state-b93/inputs.done; log "inputs verified and split"
fi
[ -f state-b93/start ] || date +%s > state-b93/start
DEADLINE=$(( $(cat state-b93/start) + 10 * 3600 ))
log "pi_b93 start (deadline $(date -u -d @$DEADLINE +%FT%TZ))"
if [ ! -f state-b93/speed.done ]; then
  SPECS=""
  for n in $NAMES; do for i in 1 2 3; do SPECS="$SPECS $n.part$i=inputs/b93/$n.part${i}of3.bin"; done; done
  B9_START_TEMP_MAX=50.0 python3 -I b9pi.py speed pi_speed_b93.jsonl pi_sampler_b93 machine \
    A=./bin/baseline/b9codec B=./bin/candidate/b9codec --label b93 --deadline $DEADLINE $SPECS >> pi_b93.log 2>&1 \
    || stop "pi speed runner stopped (see pi_speed_b93.jsonl)"
  touch state-b93/speed.done; log "speed done"
fi
log "pi_b93 done"
