#!/bin/sh
# B9.2 diagnosis, development inputs (development diagnostic, decides nothing): A-B-B-A blocks of b9codec,
# baseline (B9's macOS binary) against the fix, and B9's candidate against the fix, on the development inputs.
#   run_dev.sh SCRATCH   (SCRATCH holds b9/ and b92/ as in NOTES.md)
set -eu
S=$1
D=$(dirname "$0")
B9=$S/b9/build/bin/macos-arm64
FIX=$S/b92/bin/fix1/b9codec
for i in pad-p-b6 pad-c-b6 femto-dev ka09 syn_resonance xjtu-dev; do
  python3 "$D/abba.py" "$S/b92/dev_base_fix1_$i.jsonl" 2 3 "$S/b9/dev-work/inputs/$i.bin" "$B9/baseline/b9codec" "$FIX" 3.0 20
done
python3 "$D/abba.py" "$S/b92/dev_cand_fix1_pad-p-b6.jsonl" 2 3 "$S/b9/dev-work/inputs/pad-p-b6.bin" "$B9/candidate/b9codec" "$FIX" 3.0 20
