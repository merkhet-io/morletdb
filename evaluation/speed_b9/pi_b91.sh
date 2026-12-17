#!/bin/sh
# Amendment B9.1 (PROTOCOL.md section 11) on the Raspberry Pi 3B+, run detached on the Pi host in ~/b9: the three
# inputs' SHA-256, then their speed blocks with a start condition of at most 50.0 C. Restartable like pi_all.sh.
cd ~/b9 || exit 1
mkdir -p state-b91
NAMES="b3-vibration_1 b3-phase_current_1 b3-phase_current_2"
log() { echo "$(date -u +%FT%TZ) $*" >> pi_b91.log; }
stop() { log "STOP: $*"; echo "$*" > state-b91/STOP; exit 1; }
[ -f state-b91/STOP ] && { log "refusing to run: state-b91/STOP exists ($(cat state-b91/STOP))"; exit 1; }
[ -f state-b91/start ] || date +%s > state-b91/start
DEADLINE=$(( $(cat state-b91/start) + 10 * 3600 ))
log "pi_b91 start (deadline $(date -u -d @$DEADLINE +%FT%TZ))"
if [ ! -f state-b91/inputs.done ]; then
  for n in $NAMES; do grep " inputs/$n.bin\$" inputs.sha256; done | sha256sum -c >> pi_b91.log 2>&1 \
    || stop "input SHA-256 mismatch on the Pi"
  touch state-b91/inputs.done; log "inputs verified"
fi
if [ ! -f state-b91/speed.done ]; then
  SPECS=""; for n in $NAMES; do SPECS="$SPECS $n=inputs/$n.bin"; done
  B9_START_TEMP_MAX=50.0 python3 -I b9pi.py speed pi_speed_b91.jsonl pi_sampler_b91 machine \
    A=./bin/baseline/b9codec B=./bin/candidate/b9codec --label b91 --deadline $DEADLINE $SPECS >> pi_b91.log 2>&1 \
    || stop "pi speed runner stopped (see pi_speed_b91.jsonl)"
  touch state-b91/speed.done; log "speed done"
fi
log "pi_b91 done"
