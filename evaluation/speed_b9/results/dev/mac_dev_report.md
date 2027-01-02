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
| mac | pad-c-b6 | G1 | encode | 63.072 | 63.078 | 1.0001 | 0.95 |  |
| mac | pad-c-b6 | G1 | decode | 132.975 | 189.766 | 1.4271 | 0.97 |  |
| mac | pad-c-b6 | G1+6 | encode | 12.404 | 12.849 | 1.0359 | 0.95 |  |
| mac | pad-c-b6 | G1+6 | decode | 107.702 | 131.528 | 1.2212 | 0.97 |  |
| mac | pad-c-b6 | G21 | encode | 34.774 | 36.736 | 1.0564 | 0.95 |  |
| mac | pad-c-b6 | G21 | decode | 104.236 | 119.470 | 1.1462 | 0.97 |  |
| mac | pad-c-b6 | G21+6 | encode | 10.831 | 11.351 | 1.0480 | 0.95 |  |
| mac | pad-c-b6 | G21+6 | decode | 104.144 | 118.280 | 1.1357 | 0.97 |  |
| mac | pad-p-b6 | G1 | encode | 24.661 | 24.576 | 0.9966 | 0.95 | within tolerance |
| mac | pad-p-b6 | G1 | decode | 80.277 | 101.227 | 1.2610 | 0.97 |  |
| mac | pad-p-b6 | G1+6 | encode | 24.637 | 24.554 | 0.9966 | 0.95 | within tolerance |
| mac | pad-p-b6 | G1+6 | decode | 80.344 | 101.319 | 1.2611 | 0.97 |  |
| mac | pad-p-b6 | G21 | encode | 14.892 | 15.200 | 1.0207 | 0.95 |  |
| mac | pad-p-b6 | G21 | decode | 79.643 | 86.126 | 1.0814 | 0.97 |  |
| mac | pad-p-b6 | G21+6 | encode | 14.810 | 15.210 | 1.0270 | 0.95 |  |
| mac | pad-p-b6 | G21+6 | decode | 79.761 | 86.691 | 1.0869 | 0.97 |  |
| mac | b3-vibration_1 | G1 | encode | 23.988 | 23.980 | 0.9997 | 0.95 | within tolerance |
| mac | b3-vibration_1 | G1 | decode | 77.488 | 106.410 | 1.3732 | 0.97 |  |
| mac | b3-vibration_1 | G1+6 | encode | 23.806 | 23.860 | 1.0023 | 0.95 |  |
| mac | b3-vibration_1 | G1+6 | decode | 77.446 | 101.819 | 1.3147 | 0.97 |  |
| mac | b3-vibration_1 | G21 | encode | 14.201 | 14.741 | 1.0381 | 0.95 |  |
| mac | b3-vibration_1 | G21 | decode | 75.447 | 88.914 | 1.1785 | 0.97 |  |
| mac | b3-vibration_1 | G21+6 | encode | 14.181 | 14.733 | 1.0390 | 0.95 |  |
| mac | b3-vibration_1 | G21+6 | decode | 75.224 | 89.163 | 1.1853 | 0.97 |  |
| mac | b3-phase_current_1 | G1 | encode | 20.695 | 20.716 | 1.0010 | 0.95 |  |
| mac | b3-phase_current_1 | G1 | decode | 78.827 | 109.799 | 1.3929 | 0.97 |  |
| mac | b3-phase_current_1 | G1+6 | encode | 20.610 | 20.644 | 1.0017 | 0.95 |  |
| mac | b3-phase_current_1 | G1+6 | decode | 77.169 | 109.995 | 1.4254 | 0.97 |  |
| mac | b3-phase_current_1 | G21 | encode | 11.954 | 12.425 | 1.0394 | 0.95 |  |
| mac | b3-phase_current_1 | G21 | decode | 54.619 | 63.556 | 1.1636 | 0.97 |  |
| mac | b3-phase_current_1 | G21+6 | encode | 11.905 | 12.378 | 1.0397 | 0.95 |  |
| mac | b3-phase_current_1 | G21+6 | decode | 53.136 | 63.822 | 1.2011 | 0.97 |  |
| mac | b3-phase_current_2 | G1 | encode | 20.707 | 20.700 | 0.9997 | 0.95 | within tolerance |
| mac | b3-phase_current_2 | G1 | decode | 77.444 | 116.665 | 1.5064 | 0.97 |  |
| mac | b3-phase_current_2 | G1+6 | encode | 20.616 | 20.682 | 1.0032 | 0.95 |  |
| mac | b3-phase_current_2 | G1+6 | decode | 77.816 | 110.028 | 1.4140 | 0.97 |  |
| mac | b3-phase_current_2 | G21 | encode | 11.925 | 12.429 | 1.0423 | 0.95 |  |
| mac | b3-phase_current_2 | G21 | decode | 53.234 | 63.944 | 1.2012 | 0.97 |  |
| mac | b3-phase_current_2 | G21+6 | encode | 11.881 | 12.352 | 1.0397 | 0.95 |  |
| mac | b3-phase_current_2 | G21+6 | decode | 53.096 | 66.171 | 1.2463 | 0.97 |  |
| mac | b3-force | G1 | encode | 19.152 | 19.227 | 1.0039 | 0.95 |  |
| mac | b3-force | G1 | decode | 73.291 | 101.754 | 1.3884 | 0.97 |  |
| mac | b3-force | G1+6 | encode | 19.162 | 19.174 | 1.0006 | 0.95 |  |
| mac | b3-force | G1+6 | decode | 72.306 | 101.838 | 1.4084 | 0.97 |  |
| mac | b3-force | G21 | encode | 12.713 | 12.829 | 1.0091 | 0.95 |  |
| mac | b3-force | G21 | decode | 82.027 | 101.144 | 1.2331 | 0.97 |  |
| mac | b3-force | G21+6 | encode | 12.716 | 12.864 | 1.0116 | 0.95 |  |
| mac | b3-force | G21+6 | decode | 81.403 | 100.785 | 1.2381 | 0.97 |  |
| mac | b3-speed | G1 | encode | 36.576 | 36.824 | 1.0068 | 0.95 |  |
| mac | b3-speed | G1 | decode | 105.544 | 237.975 | 2.2547 | 0.97 |  |
| mac | b3-speed | G1+6 | encode | 36.686 | 36.903 | 1.0059 | 0.95 |  |
| mac | b3-speed | G1+6 | decode | 105.076 | 237.196 | 2.2574 | 0.97 |  |
| mac | b3-speed | G21 | encode | 37.335 | 37.522 | 1.0050 | 0.95 |  |
| mac | b3-speed | G21 | decode | 104.890 | 238.101 | 2.2700 | 0.97 |  |
| mac | b3-speed | G21+6 | encode | 36.769 | 36.973 | 1.0055 | 0.95 |  |
| mac | b3-speed | G21+6 | decode | 104.981 | 238.044 | 2.2675 | 0.97 |  |
| mac | b3-torque | G1 | encode | 26.886 | 26.779 | 0.9960 | 0.95 | within tolerance |
| mac | b3-torque | G1 | decode | 90.127 | 130.809 | 1.4514 | 0.97 |  |
| mac | b3-torque | G1+6 | encode | 26.970 | 26.948 | 0.9992 | 0.95 | within tolerance |
| mac | b3-torque | G1+6 | decode | 87.824 | 131.207 | 1.4940 | 0.97 |  |
| mac | b3-torque | G21 | encode | 27.442 | 27.370 | 0.9974 | 0.95 | within tolerance |
| mac | b3-torque | G21 | decode | 87.612 | 130.745 | 1.4923 | 0.97 |  |
| mac | b3-torque | G21+6 | encode | 27.176 | 27.062 | 0.9958 | 0.95 | within tolerance |
| mac | b3-torque | G21+6 | decode | 87.718 | 130.475 | 1.4874 | 0.97 |  |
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

**H2: not demonstrated** (64 comparisons measured, 128 not measured, 0 below their bound, 8 below 1.00).

### Aggregates over the 12 inputs (sample-weighted harmonic mean, no criterion)

| machine | config | op | baseline M/s | candidate M/s | ratio |
|---|---|---|---:|---:|---:|

### Diagnostics (decide nothing): pair ratios on the other side of a bound from the block ratio

| machine | label | input | config | op | ratio | pair ratios | median-run ratio | spread A | spread B |
|---|---|---|---|---|---:|---|---:|---:|---:|
| mac | dev | electric_vehicle_charging | G1 | encode | 0.9760 | 1.0108, 0.9710, 0.9168, 0.9907 | 0.9738 | 0.048 | 0.061 |
| mac | dev | electric_vehicle_charging | G21 | encode | 0.9459 | 0.9733, 0.9633, 0.9014, 0.9370 | 0.9601 | 0.032 | 0.071 |

### Every ratio (reported-only rows included)

| machine | label | input | config | decode A | decode B | decode ratio | encode A | encode B | encode ratio | bytes equal |
|---|---|---|---|---:|---:|---:|---:|---:|---:|---|
| mac | dev | pad-c-b6 | G1 | 132.975 | 189.766 | 1.4271 | 63.072 | 63.078 | 1.0001 | True |
| mac | dev | pad-c-b6 | G1+6 | 107.702 | 131.528 | 1.2212 | 12.404 | 12.849 | 1.0359 | True |
| mac | dev | pad-c-b6 | G21 | 104.236 | 119.470 | 1.1462 | 34.774 | 36.736 | 1.0564 | True |
| mac | dev | pad-c-b6 | G21+6 | 104.144 | 118.280 | 1.1357 | 10.831 | 11.351 | 1.0480 | True |
| mac | dev | pad-p-b6 | G1 | 80.277 | 101.227 | 1.2610 | 24.661 | 24.576 | 0.9966 | True |
| mac | dev | pad-p-b6 | G1+6 | 80.344 | 101.319 | 1.2611 | 24.637 | 24.554 | 0.9966 | True |
| mac | dev | pad-p-b6 | G21 | 79.643 | 86.126 | 1.0814 | 14.892 | 15.200 | 1.0207 | True |
| mac | dev | pad-p-b6 | G21+6 | 79.761 | 86.691 | 1.0869 | 14.810 | 15.210 | 1.0270 | True |
| mac | dev | femto-dev | G1 | 94.994 | 156.872 | 1.6514 | 24.655 | 24.673 | 1.0007 | True |
| mac | dev | femto-dev | G1+6 | 94.957 | 157.241 | 1.6559 | 24.696 | 24.669 | 0.9989 | True |
| mac | dev | femto-dev | G21 | 108.486 | 117.468 | 1.0828 | 13.111 | 13.378 | 1.0204 | True |
| mac | dev | femto-dev | G21+6 | 108.556 | 117.828 | 1.0854 | 13.063 | 13.319 | 1.0195 | True |
| mac | dev | xjtu-dev | G1 | 78.890 | 78.279 | 0.9923 | 24.927 | 24.970 | 1.0017 | True |
| mac | dev | xjtu-dev | G1+6 | 79.078 | 78.045 | 0.9869 | 24.999 | 24.981 | 0.9993 | True |
| mac | dev | xjtu-dev | G21 | 79.283 | 77.862 | 0.9821 | 25.343 | 25.398 | 1.0022 | True |
| mac | dev | xjtu-dev | G21+6 | 78.560 | 79.230 | 1.0085 | 25.140 | 25.144 | 1.0001 | True |
| mac | dev | Blockchain-tr | G1 | 112.065 | 164.698 | 1.4697 | 28.674 | 28.608 | 0.9977 | True |
| mac | dev | Blockchain-tr | G1+6 | 112.702 | 165.642 | 1.4697 | 29.916 | 29.942 | 1.0009 | True |
| mac | dev | Blockchain-tr | G21 | 112.770 | 166.307 | 1.4747 | 23.686 | 23.750 | 1.0027 | True |
| mac | dev | Blockchain-tr | G21+6 | 112.718 | 166.377 | 1.4761 | 23.735 | 24.121 | 1.0162 | True |
| mac | dev | POI-lat | G1 | 59.161 | 67.860 | 1.1471 | 21.681 | 21.873 | 1.0089 | True |
| mac | dev | POI-lat | G1+6 | 59.357 | 67.795 | 1.1422 | 22.594 | 22.521 | 0.9967 | True |
| mac | dev | POI-lat | G21 | 58.963 | 67.864 | 1.1510 | 23.123 | 23.029 | 0.9959 | True |
| mac | dev | POI-lat | G21+6 | 59.427 | 67.826 | 1.1413 | 23.379 | 23.126 | 0.9892 | True |
| mac | dev | Stocks-USA | G1 | 120.509 | 192.852 | 1.6003 | 33.728 | 34.307 | 1.0172 | True |
| mac | dev | Stocks-USA | G1+6 | 122.302 | 193.896 | 1.5854 | 35.104 | 35.241 | 1.0039 | True |
| mac | dev | Stocks-USA | G21 | 170.846 | 194.225 | 1.1368 | 26.130 | 26.932 | 1.0307 | True |
| mac | dev | Stocks-USA | G21+6 | 155.051 | 194.257 | 1.2529 | 26.595 | 27.232 | 1.0240 | True |
| mac | dev | electric_vehicle_charging | G1 | 109.516 | 169.403 | 1.5468 | 22.817 | 22.268 | 0.9760 | True |
| mac | dev | electric_vehicle_charging | G1+6 | 118.087 | 181.067 | 1.5333 | 31.338 | 30.934 | 0.9871 | True |
| mac | dev | electric_vehicle_charging | G21 | 112.697 | 115.085 | 1.0212 | 22.741 | 21.510 | 0.9459 | True |
| mac | dev | electric_vehicle_charging | G21+6 | 115.085 | 124.968 | 1.0859 | 24.064 | 24.121 | 1.0024 | True |
| mac | dev | b3-vibration_1 | G1 | 77.488 | 106.410 | 1.3732 | 23.988 | 23.980 | 0.9997 | True |
| mac | dev | b3-vibration_1 | G1+6 | 77.446 | 101.819 | 1.3147 | 23.806 | 23.860 | 1.0023 | True |
| mac | dev | b3-vibration_1 | G21 | 75.447 | 88.914 | 1.1785 | 14.201 | 14.741 | 1.0381 | True |
| mac | dev | b3-vibration_1 | G21+6 | 75.224 | 89.163 | 1.1853 | 14.181 | 14.733 | 1.0390 | True |
| mac | dev | b3-phase_current_1 | G1 | 78.827 | 109.799 | 1.3929 | 20.695 | 20.716 | 1.0010 | True |
| mac | dev | b3-phase_current_1 | G1+6 | 77.169 | 109.995 | 1.4254 | 20.610 | 20.644 | 1.0017 | True |
| mac | dev | b3-phase_current_1 | G21 | 54.619 | 63.556 | 1.1636 | 11.954 | 12.425 | 1.0394 | True |
| mac | dev | b3-phase_current_1 | G21+6 | 53.136 | 63.822 | 1.2011 | 11.905 | 12.378 | 1.0397 | True |
| mac | dev | b3-phase_current_2 | G1 | 77.444 | 116.665 | 1.5064 | 20.707 | 20.700 | 0.9997 | True |
| mac | dev | b3-phase_current_2 | G1+6 | 77.816 | 110.028 | 1.4140 | 20.616 | 20.682 | 1.0032 | True |
| mac | dev | b3-phase_current_2 | G21 | 53.234 | 63.944 | 1.2012 | 11.925 | 12.429 | 1.0423 | True |
| mac | dev | b3-phase_current_2 | G21+6 | 53.096 | 66.171 | 1.2463 | 11.881 | 12.352 | 1.0397 | True |
| mac | dev | b3-force | G1 | 73.291 | 101.754 | 1.3884 | 19.152 | 19.227 | 1.0039 | True |
| mac | dev | b3-force | G1+6 | 72.306 | 101.838 | 1.4084 | 19.162 | 19.174 | 1.0006 | True |
| mac | dev | b3-force | G21 | 82.027 | 101.144 | 1.2331 | 12.713 | 12.829 | 1.0091 | True |
| mac | dev | b3-force | G21+6 | 81.403 | 100.785 | 1.2381 | 12.716 | 12.864 | 1.0116 | True |
| mac | dev | b3-speed | G1 | 105.544 | 237.975 | 2.2547 | 36.576 | 36.824 | 1.0068 | True |
| mac | dev | b3-speed | G1+6 | 105.076 | 237.196 | 2.2574 | 36.686 | 36.903 | 1.0059 | True |
| mac | dev | b3-speed | G21 | 104.890 | 238.101 | 2.2700 | 37.335 | 37.522 | 1.0050 | True |
| mac | dev | b3-speed | G21+6 | 104.981 | 238.044 | 2.2675 | 36.769 | 36.973 | 1.0055 | True |
| mac | dev | b3-torque | G1 | 90.127 | 130.809 | 1.4514 | 26.886 | 26.779 | 0.9960 | True |
| mac | dev | b3-torque | G1+6 | 87.824 | 131.207 | 1.4940 | 26.970 | 26.948 | 0.9992 | True |
| mac | dev | b3-torque | G21 | 87.612 | 130.745 | 1.4923 | 27.442 | 27.370 | 0.9974 | True |
| mac | dev | b3-torque | G21+6 | 87.718 | 130.475 | 1.4874 | 27.176 | 27.062 | 0.9958 | True |
| mac | dev | ka09 | G1 | 77.168 | 108.994 | 1.4124 | 20.567 | 20.523 | 0.9978 | True |
| mac | dev | ka09 | G1+6 | 77.666 | 109.813 | 1.4139 | 20.851 | 20.798 | 0.9974 | True |
| mac | dev | ka09 | G21 | 52.993 | 63.983 | 1.2074 | 12.011 | 12.512 | 1.0417 | True |
| mac | dev | ka09 | G21+6 | 53.273 | 64.161 | 1.2044 | 12.026 | 12.503 | 1.0396 | True |
| mac | dev | syn_current | G1 | 78.605 | 110.349 | 1.4038 | 23.098 | 23.142 | 1.0019 | True |
| mac | dev | syn_current | G1+6 | 78.676 | 110.495 | 1.4044 | 23.092 | 23.041 | 0.9978 | True |
| mac | dev | syn_current | G21 | 63.757 | 67.557 | 1.0596 | 13.629 | 13.865 | 1.0173 | True |
| mac | dev | syn_current | G21+6 | 63.792 | 67.579 | 1.0594 | 13.624 | 13.843 | 1.0161 | True |
| mac | dev | syn_resonance | G1 | 83.098 | 135.956 | 1.6361 | 22.795 | 22.795 | 1.0000 | True |
| mac | dev | syn_resonance | G1+6 | 83.110 | 136.088 | 1.6374 | 22.894 | 22.885 | 0.9996 | True |
| mac | dev | syn_resonance | G21 | 53.018 | 63.109 | 1.1903 | 12.934 | 13.486 | 1.0427 | True |
| mac | dev | syn_resonance | G21+6 | 52.947 | 63.014 | 1.1901 | 12.911 | 13.503 | 1.0458 | True |
| mac | dev | apg_wide | G1 | 74.600 | 119.187 | 1.5977 | 17.927 | 17.873 | 0.9970 | True |
| mac | dev | apg_wide | G1+6 | 75.044 | 120.335 | 1.6035 | 18.202 | 18.310 | 1.0059 | True |
| mac | dev | apg_wide | G21 | 36.078 | 70.494 | 1.9539 | 9.055 | 11.451 | 1.2646 | True |
| mac | dev | apg_wide | G21+6 | 36.730 | 71.431 | 1.9448 | 9.201 | 11.605 | 1.2612 | True |
| mac | dev | syn_big | G1 | 78.413 | 114.470 | 1.4598 | 23.064 | 23.043 | 0.9991 | True |
| mac | dev | syn_big | G1+6 | 80.789 | 120.822 | 1.4955 | 22.998 | 23.021 | 1.0010 | True |
| mac | dev | syn_big | G21 | 55.530 | 66.603 | 1.1994 | 13.173 | 13.808 | 1.0482 | True |
| mac | dev | syn_big | G21+6 | 55.568 | 66.545 | 1.1975 | 13.147 | 13.776 | 1.0479 | True |

### Blocks

| machine | label | input | attempts and outcome |
|---|---|---|---|
| mac | dev | pad-c-b6 | attempt 1: complete |
| mac | dev | pad-p-b6 | attempt 1: complete |
| mac | dev | femto-dev | attempt 1: complete |
| mac | dev | xjtu-dev | attempt 1: complete |
| mac | dev | Blockchain-tr | attempt 1: complete |
| mac | dev | POI-lat | attempt 1: complete |
| mac | dev | Stocks-USA | attempt 1: complete |
| mac | dev | electric_vehicle_charging | attempt 1: complete |
| mac | dev | b3-vibration_1 | attempt 1: complete |
| mac | dev | b3-phase_current_1 | attempt 1: complete |
| mac | dev | b3-phase_current_2 | attempt 1: complete |
| mac | dev | b3-force | attempt 1: complete |
| mac | dev | b3-speed | attempt 1: complete |
| mac | dev | b3-torque | attempt 1: complete |
| mac | dev | ka09 | attempt 1: complete |
| mac | dev | syn_current | attempt 1: complete |
| mac | dev | syn_resonance | attempt 1: complete |
| mac | dev | apg_wide | attempt 1: complete |
| mac | dev | syn_big | attempt 1: complete |
