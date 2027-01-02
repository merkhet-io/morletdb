### H1: Raspberry Pi 3B+, G21+6 decode, at least 1.30 on each of the 12 inputs

| input | samples | baseline M/s | candidate M/s | ratio | H1 |
|---|---:|---:|---:|---:|---|
| cx | | | | not measured | not demonstrated |
| ims | | | | not measured | not demonstrated |
| sleep | | | | not measured | not demonstrated |
| ecg | | | | not measured | not demonstrated |
| pad-c-b6 | | | | not measured | not demonstrated |
| pad-p-b6 | | | | not measured | not demonstrated |
| b3-vibration_1 | | | | not measured | not demonstrated |
| b3-phase_current_1 | | | | not measured | not demonstrated |
| b3-phase_current_2 | | | | not measured | not demonstrated |
| b3-force | | | | not measured | not demonstrated |
| b3-speed | | | | not measured | not demonstrated |
| b3-torque | | | | not measured | not demonstrated |

**H1: not demonstrated.**

### H2: no input slower (decode >= 0.97, encode >= 0.95), 192 comparisons

| machine | input | config | op | baseline M/s | candidate M/s | ratio | bound | |
|---|---|---|---|---:|---:|---:|---:|---|
| mac | cx | G1 | encode | | | not measured | 0.95 | |
| mac | cx | G1 | decode | | | not measured | 0.97 | |
| mac | cx | G1+6 | encode | | | not measured | 0.95 | |
| mac | cx | G1+6 | decode | | | not measured | 0.97 | |
| mac | cx | G21 | encode | | | not measured | 0.95 | |
| mac | cx | G21 | decode | | | not measured | 0.97 | |
| mac | cx | G21+6 | encode | | | not measured | 0.95 | |
| mac | cx | G21+6 | decode | | | not measured | 0.97 | |
| mac | ims | G1 | encode | | | not measured | 0.95 | |
| mac | ims | G1 | decode | | | not measured | 0.97 | |
| mac | ims | G1+6 | encode | | | not measured | 0.95 | |
| mac | ims | G1+6 | decode | | | not measured | 0.97 | |
| mac | ims | G21 | encode | | | not measured | 0.95 | |
| mac | ims | G21 | decode | | | not measured | 0.97 | |
| mac | ims | G21+6 | encode | | | not measured | 0.95 | |
| mac | ims | G21+6 | decode | | | not measured | 0.97 | |
| mac | sleep | G1 | encode | | | not measured | 0.95 | |
| mac | sleep | G1 | decode | | | not measured | 0.97 | |
| mac | sleep | G1+6 | encode | | | not measured | 0.95 | |
| mac | sleep | G1+6 | decode | | | not measured | 0.97 | |
| mac | sleep | G21 | encode | | | not measured | 0.95 | |
| mac | sleep | G21 | decode | | | not measured | 0.97 | |
| mac | sleep | G21+6 | encode | | | not measured | 0.95 | |
| mac | sleep | G21+6 | decode | | | not measured | 0.97 | |
| mac | ecg | G1 | encode | | | not measured | 0.95 | |
| mac | ecg | G1 | decode | | | not measured | 0.97 | |
| mac | ecg | G1+6 | encode | | | not measured | 0.95 | |
| mac | ecg | G1+6 | decode | | | not measured | 0.97 | |
| mac | ecg | G21 | encode | | | not measured | 0.95 | |
| mac | ecg | G21 | decode | | | not measured | 0.97 | |
| mac | ecg | G21+6 | encode | | | not measured | 0.95 | |
| mac | ecg | G21+6 | decode | | | not measured | 0.97 | |
| mac | pad-c-b6 | G1 | encode | | | not measured | 0.95 | |
| mac | pad-c-b6 | G1 | decode | | | not measured | 0.97 | |
| mac | pad-c-b6 | G1+6 | encode | | | not measured | 0.95 | |
| mac | pad-c-b6 | G1+6 | decode | | | not measured | 0.97 | |
| mac | pad-c-b6 | G21 | encode | | | not measured | 0.95 | |
| mac | pad-c-b6 | G21 | decode | | | not measured | 0.97 | |
| mac | pad-c-b6 | G21+6 | encode | | | not measured | 0.95 | |
| mac | pad-c-b6 | G21+6 | decode | | | not measured | 0.97 | |
| mac | pad-p-b6 | G1 | encode | | | not measured | 0.95 | |
| mac | pad-p-b6 | G1 | decode | | | not measured | 0.97 | |
| mac | pad-p-b6 | G1+6 | encode | | | not measured | 0.95 | |
| mac | pad-p-b6 | G1+6 | decode | | | not measured | 0.97 | |
| mac | pad-p-b6 | G21 | encode | | | not measured | 0.95 | |
| mac | pad-p-b6 | G21 | decode | | | not measured | 0.97 | |
| mac | pad-p-b6 | G21+6 | encode | | | not measured | 0.95 | |
| mac | pad-p-b6 | G21+6 | decode | | | not measured | 0.97 | |
| mac | b3-vibration_1 | G1 | encode | | | not measured | 0.95 | |
| mac | b3-vibration_1 | G1 | decode | | | not measured | 0.97 | |
| mac | b3-vibration_1 | G1+6 | encode | | | not measured | 0.95 | |
| mac | b3-vibration_1 | G1+6 | decode | | | not measured | 0.97 | |
| mac | b3-vibration_1 | G21 | encode | | | not measured | 0.95 | |
| mac | b3-vibration_1 | G21 | decode | | | not measured | 0.97 | |
| mac | b3-vibration_1 | G21+6 | encode | | | not measured | 0.95 | |
| mac | b3-vibration_1 | G21+6 | decode | | | not measured | 0.97 | |
| mac | b3-phase_current_1 | G1 | encode | | | not measured | 0.95 | |
| mac | b3-phase_current_1 | G1 | decode | | | not measured | 0.97 | |
| mac | b3-phase_current_1 | G1+6 | encode | | | not measured | 0.95 | |
| mac | b3-phase_current_1 | G1+6 | decode | | | not measured | 0.97 | |
| mac | b3-phase_current_1 | G21 | encode | | | not measured | 0.95 | |
| mac | b3-phase_current_1 | G21 | decode | | | not measured | 0.97 | |
| mac | b3-phase_current_1 | G21+6 | encode | | | not measured | 0.95 | |
| mac | b3-phase_current_1 | G21+6 | decode | | | not measured | 0.97 | |
| mac | b3-phase_current_2 | G1 | encode | | | not measured | 0.95 | |
| mac | b3-phase_current_2 | G1 | decode | | | not measured | 0.97 | |
| mac | b3-phase_current_2 | G1+6 | encode | | | not measured | 0.95 | |
| mac | b3-phase_current_2 | G1+6 | decode | | | not measured | 0.97 | |
| mac | b3-phase_current_2 | G21 | encode | | | not measured | 0.95 | |
| mac | b3-phase_current_2 | G21 | decode | | | not measured | 0.97 | |
| mac | b3-phase_current_2 | G21+6 | encode | | | not measured | 0.95 | |
| mac | b3-phase_current_2 | G21+6 | decode | | | not measured | 0.97 | |
| mac | b3-force | G1 | encode | | | not measured | 0.95 | |
| mac | b3-force | G1 | decode | | | not measured | 0.97 | |
| mac | b3-force | G1+6 | encode | | | not measured | 0.95 | |
| mac | b3-force | G1+6 | decode | | | not measured | 0.97 | |
| mac | b3-force | G21 | encode | | | not measured | 0.95 | |
| mac | b3-force | G21 | decode | | | not measured | 0.97 | |
| mac | b3-force | G21+6 | encode | | | not measured | 0.95 | |
| mac | b3-force | G21+6 | decode | | | not measured | 0.97 | |
| mac | b3-speed | G1 | encode | | | not measured | 0.95 | |
| mac | b3-speed | G1 | decode | | | not measured | 0.97 | |
| mac | b3-speed | G1+6 | encode | | | not measured | 0.95 | |
| mac | b3-speed | G1+6 | decode | | | not measured | 0.97 | |
| mac | b3-speed | G21 | encode | | | not measured | 0.95 | |
| mac | b3-speed | G21 | decode | | | not measured | 0.97 | |
| mac | b3-speed | G21+6 | encode | | | not measured | 0.95 | |
| mac | b3-speed | G21+6 | decode | | | not measured | 0.97 | |
| mac | b3-torque | G1 | encode | | | not measured | 0.95 | |
| mac | b3-torque | G1 | decode | | | not measured | 0.97 | |
| mac | b3-torque | G1+6 | encode | | | not measured | 0.95 | |
| mac | b3-torque | G1+6 | decode | | | not measured | 0.97 | |
| mac | b3-torque | G21 | encode | | | not measured | 0.95 | |
| mac | b3-torque | G21 | decode | | | not measured | 0.97 | |
| mac | b3-torque | G21+6 | encode | | | not measured | 0.95 | |
| mac | b3-torque | G21+6 | decode | | | not measured | 0.97 | |
| pi | cx | G1 | encode | | | not measured | 0.95 | |
| pi | cx | G1 | decode | | | not measured | 0.97 | |
| pi | cx | G1+6 | encode | | | not measured | 0.95 | |
| pi | cx | G1+6 | decode | | | not measured | 0.97 | |
| pi | cx | G21 | encode | | | not measured | 0.95 | |
| pi | cx | G21 | decode | | | not measured | 0.97 | |
| pi | cx | G21+6 | encode | | | not measured | 0.95 | |
| pi | cx | G21+6 | decode | | | not measured | 0.97 | |
| pi | ims | G1 | encode | | | not measured | 0.95 | |
| pi | ims | G1 | decode | | | not measured | 0.97 | |
| pi | ims | G1+6 | encode | | | not measured | 0.95 | |
| pi | ims | G1+6 | decode | | | not measured | 0.97 | |
| pi | ims | G21 | encode | | | not measured | 0.95 | |
| pi | ims | G21 | decode | | | not measured | 0.97 | |
| pi | ims | G21+6 | encode | | | not measured | 0.95 | |
| pi | ims | G21+6 | decode | | | not measured | 0.97 | |
| pi | sleep | G1 | encode | | | not measured | 0.95 | |
| pi | sleep | G1 | decode | | | not measured | 0.97 | |
| pi | sleep | G1+6 | encode | | | not measured | 0.95 | |
| pi | sleep | G1+6 | decode | | | not measured | 0.97 | |
| pi | sleep | G21 | encode | | | not measured | 0.95 | |
| pi | sleep | G21 | decode | | | not measured | 0.97 | |
| pi | sleep | G21+6 | encode | | | not measured | 0.95 | |
| pi | sleep | G21+6 | decode | | | not measured | 0.97 | |
| pi | ecg | G1 | encode | | | not measured | 0.95 | |
| pi | ecg | G1 | decode | | | not measured | 0.97 | |
| pi | ecg | G1+6 | encode | | | not measured | 0.95 | |
| pi | ecg | G1+6 | decode | | | not measured | 0.97 | |
| pi | ecg | G21 | encode | | | not measured | 0.95 | |
| pi | ecg | G21 | decode | | | not measured | 0.97 | |
| pi | ecg | G21+6 | encode | | | not measured | 0.95 | |
| pi | ecg | G21+6 | decode | | | not measured | 0.97 | |
| pi | pad-c-b6 | G1 | encode | | | not measured | 0.95 | |
| pi | pad-c-b6 | G1 | decode | | | not measured | 0.97 | |
| pi | pad-c-b6 | G1+6 | encode | | | not measured | 0.95 | |
| pi | pad-c-b6 | G1+6 | decode | | | not measured | 0.97 | |
| pi | pad-c-b6 | G21 | encode | | | not measured | 0.95 | |
| pi | pad-c-b6 | G21 | decode | | | not measured | 0.97 | |
| pi | pad-c-b6 | G21+6 | encode | | | not measured | 0.95 | |
| pi | pad-c-b6 | G21+6 | decode | | | not measured | 0.97 | |
| pi | pad-p-b6 | G1 | encode | | | not measured | 0.95 | |
| pi | pad-p-b6 | G1 | decode | | | not measured | 0.97 | |
| pi | pad-p-b6 | G1+6 | encode | | | not measured | 0.95 | |
| pi | pad-p-b6 | G1+6 | decode | | | not measured | 0.97 | |
| pi | pad-p-b6 | G21 | encode | | | not measured | 0.95 | |
| pi | pad-p-b6 | G21 | decode | | | not measured | 0.97 | |
| pi | pad-p-b6 | G21+6 | encode | | | not measured | 0.95 | |
| pi | pad-p-b6 | G21+6 | decode | | | not measured | 0.97 | |
| pi | b3-vibration_1 | G1 | encode | | | not measured | 0.95 | |
| pi | b3-vibration_1 | G1 | decode | | | not measured | 0.97 | |
| pi | b3-vibration_1 | G1+6 | encode | | | not measured | 0.95 | |
| pi | b3-vibration_1 | G1+6 | decode | | | not measured | 0.97 | |
| pi | b3-vibration_1 | G21 | encode | | | not measured | 0.95 | |
| pi | b3-vibration_1 | G21 | decode | | | not measured | 0.97 | |
| pi | b3-vibration_1 | G21+6 | encode | | | not measured | 0.95 | |
| pi | b3-vibration_1 | G21+6 | decode | | | not measured | 0.97 | |
| pi | b3-phase_current_1 | G1 | encode | | | not measured | 0.95 | |
| pi | b3-phase_current_1 | G1 | decode | | | not measured | 0.97 | |
| pi | b3-phase_current_1 | G1+6 | encode | | | not measured | 0.95 | |
| pi | b3-phase_current_1 | G1+6 | decode | | | not measured | 0.97 | |
| pi | b3-phase_current_1 | G21 | encode | | | not measured | 0.95 | |
| pi | b3-phase_current_1 | G21 | decode | | | not measured | 0.97 | |
| pi | b3-phase_current_1 | G21+6 | encode | | | not measured | 0.95 | |
| pi | b3-phase_current_1 | G21+6 | decode | | | not measured | 0.97 | |
| pi | b3-phase_current_2 | G1 | encode | | | not measured | 0.95 | |
| pi | b3-phase_current_2 | G1 | decode | | | not measured | 0.97 | |
| pi | b3-phase_current_2 | G1+6 | encode | | | not measured | 0.95 | |
| pi | b3-phase_current_2 | G1+6 | decode | | | not measured | 0.97 | |
| pi | b3-phase_current_2 | G21 | encode | | | not measured | 0.95 | |
| pi | b3-phase_current_2 | G21 | decode | | | not measured | 0.97 | |
| pi | b3-phase_current_2 | G21+6 | encode | | | not measured | 0.95 | |
| pi | b3-phase_current_2 | G21+6 | decode | | | not measured | 0.97 | |
| pi | b3-force | G1 | encode | | | not measured | 0.95 | |
| pi | b3-force | G1 | decode | | | not measured | 0.97 | |
| pi | b3-force | G1+6 | encode | | | not measured | 0.95 | |
| pi | b3-force | G1+6 | decode | | | not measured | 0.97 | |
| pi | b3-force | G21 | encode | | | not measured | 0.95 | |
| pi | b3-force | G21 | decode | | | not measured | 0.97 | |
| pi | b3-force | G21+6 | encode | | | not measured | 0.95 | |
| pi | b3-force | G21+6 | decode | | | not measured | 0.97 | |
| pi | b3-speed | G1 | encode | | | not measured | 0.95 | |
| pi | b3-speed | G1 | decode | | | not measured | 0.97 | |
| pi | b3-speed | G1+6 | encode | | | not measured | 0.95 | |
| pi | b3-speed | G1+6 | decode | | | not measured | 0.97 | |
| pi | b3-speed | G21 | encode | | | not measured | 0.95 | |
| pi | b3-speed | G21 | decode | | | not measured | 0.97 | |
| pi | b3-speed | G21+6 | encode | | | not measured | 0.95 | |
| pi | b3-speed | G21+6 | decode | | | not measured | 0.97 | |
| pi | b3-torque | G1 | encode | | | not measured | 0.95 | |
| pi | b3-torque | G1 | decode | | | not measured | 0.97 | |
| pi | b3-torque | G1+6 | encode | | | not measured | 0.95 | |
| pi | b3-torque | G1+6 | decode | | | not measured | 0.97 | |
| pi | b3-torque | G21 | encode | | | not measured | 0.95 | |
| pi | b3-torque | G21 | decode | | | not measured | 0.97 | |
| pi | b3-torque | G21+6 | encode | | | not measured | 0.95 | |
| pi | b3-torque | G21+6 | decode | | | not measured | 0.97 | |

**H2: not demonstrated** (0 comparisons measured, 192 not measured, 0 below their bound, 0 below 1.00).

### Aggregates over the 12 inputs (sample-weighted harmonic mean, no criterion)

| machine | config | op | baseline M/s | candidate M/s | ratio |
|---|---|---|---:|---:|---:|

### Diagnostics (decide nothing): pair ratios on the other side of a bound from the block ratio

| machine | label | input | config | op | ratio | pair ratios | median-run ratio | spread A | spread B |
|---|---|---|---|---|---:|---|---:|---:|---:|

### Every ratio (reported-only rows included)

| machine | label | input | config | decode A | decode B | decode ratio | encode A | encode B | encode ratio | bytes equal |
|---|---|---|---|---:|---:|---:|---:|---:|---:|---|
| pi | dev | ka09 | G1 | 9.720 | 16.233 | 1.6700 | 1.781 | 1.784 | 1.0016 | True |
| pi | dev | ka09 | G1+6 | 9.755 | 16.309 | 1.6718 | 1.817 | 1.821 | 1.0019 | True |
| pi | dev | ka09 | G21 | 4.585 | 8.249 | 1.7990 | 1.021 | 1.109 | 1.0869 | True |
| pi | dev | ka09 | G21+6 | 4.587 | 8.256 | 1.7999 | 1.010 | 1.097 | 1.0860 | True |
| pi | dev | syn_current | G1 | 9.925 | 16.633 | 1.6759 | 1.919 | 1.927 | 1.0043 | True |
| pi | dev | syn_current | G1+6 | 9.924 | 16.642 | 1.6770 | 1.934 | 1.933 | 0.9996 | True |
| pi | dev | syn_current | G21 | 5.720 | 8.480 | 1.4827 | 1.147 | 1.188 | 1.0363 | True |
| pi | dev | syn_current | G21+6 | 5.724 | 8.481 | 1.4815 | 1.129 | 1.168 | 1.0346 | True |
| pi | dev | syn_resonance | G1 | 9.439 | 17.079 | 1.8095 | 1.886 | 1.885 | 0.9994 | True |
| pi | dev | syn_resonance | G1+6 | 9.424 | 17.086 | 1.8129 | 1.909 | 1.908 | 0.9993 | True |
| pi | dev | syn_resonance | G21 | 4.390 | 7.581 | 1.7268 | 1.065 | 1.159 | 1.0882 | True |
| pi | dev | syn_resonance | G21+6 | 4.391 | 7.608 | 1.7328 | 1.053 | 1.147 | 1.0895 | True |
| pi | dev | apg_wide | G1 | 9.217 | 16.347 | 1.7736 | 1.496 | 1.491 | 0.9967 | True |
| pi | dev | apg_wide | G1+6 | 9.228 | 16.447 | 1.7823 | 1.551 | 1.547 | 0.9978 | True |
| pi | dev | apg_wide | G21 | 3.736 | 9.811 | 2.6258 | 0.801 | 0.978 | 1.2212 | True |
| pi | dev | apg_wide | G21+6 | 3.738 | 9.828 | 2.6296 | 0.796 | 0.976 | 1.2258 | True |
| pi | dev-big | syn_big | G1 | 9.794 | 16.611 | 1.6960 | 1.924 | 1.928 | 1.0022 | True |
| pi | dev-big | syn_big | G1+6 | 9.769 | 16.598 | 1.6991 | 1.892 | 1.898 | 1.0033 | True |
| pi | dev-big | syn_big | G21 | 4.511 | 7.779 | 1.7247 | 1.072 | 1.156 | 1.0786 | True |
| pi | dev-big | syn_big | G21+6 | 4.496 | 7.813 | 1.7378 | 1.066 | 1.162 | 1.0904 | True |

### Blocks

| machine | label | input | attempts and outcome |
|---|---|---|---|
| pi | dev | ka09 | attempt 1: complete |
| pi | dev | syn_current | attempt 1: complete |
| pi | dev | syn_resonance | attempt 1: complete |
| pi | dev | apg_wide | attempt 1: complete |
| pi | dev-big | syn_big | attempt 1: complete |
