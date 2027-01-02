#!/bin/sh
# B9.2 diagnosis: byte identity of the fix against B9's macOS/arm64 baseline binary on the 12 inputs and every
# development input (B9's 18 Elf benchmark series are not read here).
#   run_hashes.sh SCRATCH OUT.jsonl
set -eu
S=$1
D=$(dirname "$0")
R=$D/../results
W=$S/b9/b9-work/inputs
V=$S/b9/dev-work/inputs
python3 "$D/hash_check.py" "$2" "$S/b9/build/bin/macos-arm64/baseline/b9codec" "$S/b92/bin/fix1/b9codec" \
  "$R/platforms_macos-arm64.jsonl,$R/dev/gate7_hashes.jsonl" \
  $W/cx.bin $W/ims.bin $W/sleep.bin $W/ecg.bin $W/pad-c-b6.bin $W/pad-p-b6.bin \
  $W/b3-vibration_1.bin $W/b3-phase_current_1.bin $W/b3-phase_current_2.bin $W/b3-force.bin $W/b3-speed.bin \
  $W/b3-torque.bin \
  $V/pad-c-b6.bin $V/pad-p-b6.bin $V/femto-dev.bin $V/xjtu-dev.bin $V/Blockchain-tr.bin $V/POI-lat.bin \
  $V/Stocks-USA.bin $V/electric_vehicle_charging.bin $V/b3-vibration_1.bin $V/b3-phase_current_1.bin \
  $V/b3-phase_current_2.bin $V/b3-force.bin $V/b3-speed.bin $V/b3-torque.bin $V/ka09.bin $V/syn_current.bin \
  $V/syn_resonance.bin $V/apg_wide.bin $V/syn_big.bin
