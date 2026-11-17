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
| mac | cx | G1 | encode | 65.057 | 65.671 | 1.0094 | 0.95 |  |
| mac | cx | G1 | decode | 122.438 | 197.173 | 1.6104 | 0.97 |  |
| mac | cx | G1+6 | encode | 14.534 | 14.698 | 1.0113 | 0.95 |  |
| mac | cx | G1+6 | decode | 105.119 | 122.112 | 1.1617 | 0.97 |  |
| mac | cx | G21 | encode | 34.554 | 37.831 | 1.0948 | 0.95 |  |
| mac | cx | G21 | decode | 107.608 | 125.162 | 1.1631 | 0.97 |  |
| mac | cx | G21+6 | encode | 12.318 | 12.763 | 1.0361 | 0.95 |  |
| mac | cx | G21+6 | decode | 107.166 | 123.546 | 1.1528 | 0.97 |  |
| mac | ims | G1 | encode | 40.143 | 40.308 | 1.0041 | 0.95 |  |
| mac | ims | G1 | decode | 158.719 | 189.134 | 1.1916 | 0.97 |  |
| mac | ims | G1+6 | encode | 40.052 | 40.254 | 1.0050 | 0.95 |  |
| mac | ims | G1+6 | decode | 159.124 | 189.456 | 1.1906 | 0.97 |  |
| mac | ims | G21 | encode | 25.736 | 27.580 | 1.0716 | 0.95 |  |
| mac | ims | G21 | decode | 100.513 | 118.377 | 1.1777 | 0.97 |  |
| mac | ims | G21+6 | encode | 25.629 | 27.472 | 1.0719 | 0.95 |  |
| mac | ims | G21+6 | decode | 100.465 | 118.735 | 1.1819 | 0.97 |  |
| mac | sleep | G1 | encode | 17.904 | 18.146 | 1.0135 | 0.95 |  |
| mac | sleep | G1 | decode | 71.571 | 94.931 | 1.3264 | 0.97 |  |
| mac | sleep | G1+6 | encode | 17.897 | 18.071 | 1.0097 | 0.95 |  |
| mac | sleep | G1+6 | decode | 71.559 | 94.925 | 1.3265 | 0.97 |  |
| mac | sleep | G21 | encode | 10.991 | 11.137 | 1.0132 | 0.95 |  |
| mac | sleep | G21 | decode | 71.593 | 70.450 | 0.9840 | 0.97 | within tolerance |
| mac | sleep | G21+6 | encode | 10.988 | 11.133 | 1.0132 | 0.95 |  |
| mac | sleep | G21+6 | decode | 71.685 | 70.326 | 0.9810 | 0.97 | within tolerance |
| mac | ecg | G1 | encode | 20.342 | 20.991 | 1.0319 | 0.95 |  |
| mac | ecg | G1 | decode | 117.490 | 180.721 | 1.5382 | 0.97 |  |
| mac | ecg | G1+6 | encode | 20.293 | 20.964 | 1.0331 | 0.95 |  |
| mac | ecg | G1+6 | decode | 116.895 | 180.587 | 1.5449 | 0.97 |  |
| mac | ecg | G21 | encode | 15.186 | 15.940 | 1.0496 | 0.95 |  |
| mac | ecg | G21 | decode | 115.844 | 162.621 | 1.4038 | 0.97 |  |
| mac | ecg | G21+6 | encode | 15.149 | 15.824 | 1.0445 | 0.95 |  |
| mac | ecg | G21+6 | decode | 115.801 | 162.429 | 1.4027 | 0.97 |  |
| mac | pad-c-b6 | G1 | encode | 62.471 | 63.644 | 1.0188 | 0.95 |  |
| mac | pad-c-b6 | G1 | decode | 144.447 | 188.054 | 1.3019 | 0.97 |  |
| mac | pad-c-b6 | G1+6 | encode | 12.806 | 12.792 | 0.9989 | 0.95 | within tolerance |
| mac | pad-c-b6 | G1+6 | decode | 121.696 | 142.760 | 1.1731 | 0.97 |  |
| mac | pad-c-b6 | G21 | encode | 35.708 | 37.390 | 1.0471 | 0.95 |  |
| mac | pad-c-b6 | G21 | decode | 110.143 | 117.431 | 1.0662 | 0.97 |  |
| mac | pad-c-b6 | G21+6 | encode | 11.167 | 11.387 | 1.0197 | 0.95 |  |
| mac | pad-c-b6 | G21+6 | decode | 110.037 | 117.580 | 1.0685 | 0.97 |  |
| mac | pad-p-b6 | G1 | encode | 24.671 | 24.958 | 1.0116 | 0.95 |  |
| mac | pad-p-b6 | G1 | decode | 84.146 | 100.498 | 1.1943 | 0.97 |  |
| mac | pad-p-b6 | G1+6 | encode | 24.525 | 24.852 | 1.0133 | 0.95 |  |
| mac | pad-p-b6 | G1+6 | decode | 84.219 | 100.527 | 1.1936 | 0.97 |  |
| mac | pad-p-b6 | G21 | encode | 15.052 | 15.420 | 1.0245 | 0.95 |  |
| mac | pad-p-b6 | G21 | decode | 82.210 | 85.429 | 1.0392 | 0.97 |  |
| mac | pad-p-b6 | G21+6 | encode | 15.011 | 15.360 | 1.0232 | 0.95 |  |
| mac | pad-p-b6 | G21+6 | decode | 82.243 | 85.299 | 1.0372 | 0.97 |  |
| mac | b3-vibration_1 | G1 | encode | 23.810 | 24.044 | 1.0098 | 0.95 |  |
| mac | b3-vibration_1 | G1 | decode | 77.691 | 101.787 | 1.3102 | 0.97 |  |
| mac | b3-vibration_1 | G1+6 | encode | 23.715 | 23.897 | 1.0077 | 0.95 |  |
| mac | b3-vibration_1 | G1+6 | decode | 77.571 | 101.949 | 1.3143 | 0.97 |  |
| mac | b3-vibration_1 | G21 | encode | 14.096 | 14.775 | 1.0482 | 0.95 |  |
| mac | b3-vibration_1 | G21 | decode | 74.939 | 88.041 | 1.1748 | 0.97 |  |
| mac | b3-vibration_1 | G21+6 | encode | 14.070 | 14.700 | 1.0447 | 0.95 |  |
| mac | b3-vibration_1 | G21+6 | decode | 75.094 | 88.403 | 1.1772 | 0.97 |  |
| mac | b3-phase_current_1 | G1 | encode | 20.482 | 20.746 | 1.0129 | 0.95 |  |
| mac | b3-phase_current_1 | G1 | decode | 77.194 | 109.146 | 1.4139 | 0.97 |  |
| mac | b3-phase_current_1 | G1+6 | encode | 20.504 | 20.675 | 1.0083 | 0.95 |  |
| mac | b3-phase_current_1 | G1+6 | decode | 77.391 | 110.614 | 1.4293 | 0.97 |  |
| mac | b3-phase_current_1 | G21 | encode | 11.820 | 12.495 | 1.0571 | 0.95 |  |
| mac | b3-phase_current_1 | G21 | decode | 53.155 | 63.661 | 1.1976 | 0.97 |  |
| mac | b3-phase_current_1 | G21+6 | encode | 11.717 | 12.384 | 1.0569 | 0.95 |  |
| mac | b3-phase_current_1 | G21+6 | decode | 53.326 | 63.802 | 1.1965 | 0.97 |  |
| mac | b3-phase_current_2 | G1 | encode | 20.494 | 20.658 | 1.0080 | 0.95 |  |
| mac | b3-phase_current_2 | G1 | decode | 77.058 | 109.427 | 1.4201 | 0.97 |  |
| mac | b3-phase_current_2 | G1+6 | encode | 20.457 | 20.708 | 1.0123 | 0.95 |  |
| mac | b3-phase_current_2 | G1+6 | decode | 77.296 | 110.173 | 1.4253 | 0.97 |  |
| mac | b3-phase_current_2 | G21 | encode | 11.772 | 12.462 | 1.0586 | 0.95 |  |
| mac | b3-phase_current_2 | G21 | decode | 53.201 | 63.490 | 1.1934 | 0.97 |  |
| mac | b3-phase_current_2 | G21+6 | encode | 11.705 | 12.413 | 1.0605 | 0.95 |  |
| mac | b3-phase_current_2 | G21+6 | decode | 53.267 | 63.662 | 1.1951 | 0.97 |  |
| mac | b3-force | G1 | encode | 19.008 | 19.227 | 1.0116 | 0.95 |  |
| mac | b3-force | G1 | decode | 72.210 | 102.169 | 1.4149 | 0.97 |  |
| mac | b3-force | G1+6 | encode | 19.028 | 19.196 | 1.0089 | 0.95 |  |
| mac | b3-force | G1+6 | decode | 72.213 | 102.221 | 1.4155 | 0.97 |  |
| mac | b3-force | G21 | encode | 12.588 | 12.840 | 1.0200 | 0.95 |  |
| mac | b3-force | G21 | decode | 81.592 | 100.312 | 1.2294 | 0.97 |  |
| mac | b3-force | G21+6 | encode | 12.579 | 12.828 | 1.0198 | 0.95 |  |
| mac | b3-force | G21+6 | decode | 81.750 | 100.621 | 1.2308 | 0.97 |  |
| mac | b3-speed | G1 | encode | 36.571 | 36.966 | 1.0108 | 0.95 |  |
| mac | b3-speed | G1 | decode | 104.546 | 231.856 | 2.2177 | 0.97 |  |
| mac | b3-speed | G1+6 | encode | 36.860 | 37.140 | 1.0076 | 0.95 |  |
| mac | b3-speed | G1+6 | decode | 104.795 | 231.828 | 2.2122 | 0.97 |  |
| mac | b3-speed | G21 | encode | 37.512 | 37.765 | 1.0067 | 0.95 |  |
| mac | b3-speed | G21 | decode | 105.154 | 231.922 | 2.2055 | 0.97 |  |
| mac | b3-speed | G21+6 | encode | 37.041 | 37.193 | 1.0041 | 0.95 |  |
| mac | b3-speed | G21+6 | decode | 104.760 | 232.853 | 2.2227 | 0.97 |  |
| mac | b3-torque | G1 | encode | 26.627 | 26.902 | 1.0103 | 0.95 |  |
| mac | b3-torque | G1 | decode | 87.274 | 130.911 | 1.5000 | 0.97 |  |
| mac | b3-torque | G1+6 | encode | 26.676 | 26.916 | 1.0090 | 0.95 |  |
| mac | b3-torque | G1+6 | decode | 87.465 | 130.347 | 1.4903 | 0.97 |  |
| mac | b3-torque | G21 | encode | 27.164 | 27.525 | 1.0133 | 0.95 |  |
| mac | b3-torque | G21 | decode | 87.311 | 130.480 | 1.4944 | 0.97 |  |
| mac | b3-torque | G21+6 | encode | 26.906 | 27.197 | 1.0108 | 0.95 |  |
| mac | b3-torque | G21+6 | decode | 87.204 | 130.476 | 1.4962 | 0.97 |  |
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

**H2: not demonstrated** (96 comparisons measured, 96 not measured, 0 below their bound, 3 below 1.00).

### Aggregates over the 12 inputs (sample-weighted harmonic mean, no criterion)

| machine | config | op | baseline M/s | candidate M/s | ratio |
|---|---|---|---:|---:|---:|
| mac | G1 | encode | 23.113 | 23.376 | 1.0114 |
| mac | G1 | decode | 83.022 | 114.604 | 1.3804 |
| mac | G1+6 | encode | 20.958 | 21.164 | 1.0098 |
| mac | G1+6 | decode | 82.424 | 112.865 | 1.3693 |
| mac | G21 | encode | 13.785 | 14.491 | 1.0512 |
| mac | G21 | decode | 65.607 | 77.701 | 1.1843 |
| mac | G21+6 | encode | 12.949 | 13.572 | 1.0481 |
| mac | G21+6 | decode | 65.716 | 77.859 | 1.1848 |

### Diagnostics (decide nothing): pair ratios on the other side of a bound from the block ratio

| machine | label | input | config | op | ratio | pair ratios | median-run ratio | spread A | spread B |
|---|---|---|---|---|---:|---|---:|---:|---:|
| mac | c7113c9 | Bitcoin-price | G1 | encode | 0.9466 | 0.9769, 0.9466 | 0.9615 | 0.042 | 0.012 |
| mac | c7113c9 | Wind-Speed | G21+6 | decode | 0.9865 | 0.9693, 0.9927 | 0.9810 | 0.006 | 0.017 |

### Every ratio (reported-only rows included)

| machine | label | input | config | decode A | decode B | decode ratio | encode A | encode B | encode ratio | bytes equal |
|---|---|---|---|---:|---:|---:|---:|---:|---:|---|
| mac | c7113c9 | cx | G1 | 122.438 | 197.173 | 1.6104 | 65.057 | 65.671 | 1.0094 | True |
| mac | c7113c9 | cx | G1+6 | 105.119 | 122.112 | 1.1617 | 14.534 | 14.698 | 1.0113 | False |
| mac | c7113c9 | cx | G21 | 107.608 | 125.162 | 1.1631 | 34.554 | 37.831 | 1.0948 | True |
| mac | c7113c9 | cx | G21+6 | 107.166 | 123.546 | 1.1528 | 12.318 | 12.763 | 1.0361 | False |
| mac | c7113c9 | ims | G1 | 158.719 | 189.134 | 1.1916 | 40.143 | 40.308 | 1.0041 | True |
| mac | c7113c9 | ims | G1+6 | 159.124 | 189.456 | 1.1906 | 40.052 | 40.254 | 1.0050 | True |
| mac | c7113c9 | ims | G21 | 100.513 | 118.377 | 1.1777 | 25.736 | 27.580 | 1.0716 | True |
| mac | c7113c9 | ims | G21+6 | 100.465 | 118.735 | 1.1819 | 25.629 | 27.472 | 1.0719 | True |
| mac | c7113c9 | sleep | G1 | 71.571 | 94.931 | 1.3264 | 17.904 | 18.146 | 1.0135 | True |
| mac | c7113c9 | sleep | G1+6 | 71.559 | 94.925 | 1.3265 | 17.897 | 18.071 | 1.0097 | True |
| mac | c7113c9 | sleep | G21 | 71.593 | 70.450 | 0.9840 | 10.991 | 11.137 | 1.0132 | False |
| mac | c7113c9 | sleep | G21+6 | 71.685 | 70.326 | 0.9810 | 10.988 | 11.133 | 1.0132 | False |
| mac | c7113c9 | ecg | G1 | 117.490 | 180.721 | 1.5382 | 20.342 | 20.991 | 1.0319 | True |
| mac | c7113c9 | ecg | G1+6 | 116.895 | 180.587 | 1.5449 | 20.293 | 20.964 | 1.0331 | True |
| mac | c7113c9 | ecg | G21 | 115.844 | 162.621 | 1.4038 | 15.186 | 15.940 | 1.0496 | True |
| mac | c7113c9 | ecg | G21+6 | 115.801 | 162.429 | 1.4027 | 15.149 | 15.824 | 1.0445 | True |
| mac | c7113c9 | pad-c-b6 | G1 | 144.447 | 188.054 | 1.3019 | 62.471 | 63.644 | 1.0188 | True |
| mac | c7113c9 | pad-c-b6 | G1+6 | 121.696 | 142.760 | 1.1731 | 12.806 | 12.792 | 0.9989 | True |
| mac | c7113c9 | pad-c-b6 | G21 | 110.143 | 117.431 | 1.0662 | 35.708 | 37.390 | 1.0471 | True |
| mac | c7113c9 | pad-c-b6 | G21+6 | 110.037 | 117.580 | 1.0685 | 11.167 | 11.387 | 1.0197 | True |
| mac | c7113c9 | pad-p-b6 | G1 | 84.146 | 100.498 | 1.1943 | 24.671 | 24.958 | 1.0116 | True |
| mac | c7113c9 | pad-p-b6 | G1+6 | 84.219 | 100.527 | 1.1936 | 24.525 | 24.852 | 1.0133 | True |
| mac | c7113c9 | pad-p-b6 | G21 | 82.210 | 85.429 | 1.0392 | 15.052 | 15.420 | 1.0245 | False |
| mac | c7113c9 | pad-p-b6 | G21+6 | 82.243 | 85.299 | 1.0372 | 15.011 | 15.360 | 1.0232 | False |
| mac | c7113c9 | b3-vibration_1 | G1 | 77.691 | 101.787 | 1.3102 | 23.810 | 24.044 | 1.0098 | True |
| mac | c7113c9 | b3-vibration_1 | G1+6 | 77.571 | 101.949 | 1.3143 | 23.715 | 23.897 | 1.0077 | True |
| mac | c7113c9 | b3-vibration_1 | G21 | 74.939 | 88.041 | 1.1748 | 14.096 | 14.775 | 1.0482 | False |
| mac | c7113c9 | b3-vibration_1 | G21+6 | 75.094 | 88.403 | 1.1772 | 14.070 | 14.700 | 1.0447 | False |
| mac | c7113c9 | b3-phase_current_1 | G1 | 77.194 | 109.146 | 1.4139 | 20.482 | 20.746 | 1.0129 | True |
| mac | c7113c9 | b3-phase_current_1 | G1+6 | 77.391 | 110.614 | 1.4293 | 20.504 | 20.675 | 1.0083 | True |
| mac | c7113c9 | b3-phase_current_1 | G21 | 53.155 | 63.661 | 1.1976 | 11.820 | 12.495 | 1.0571 | True |
| mac | c7113c9 | b3-phase_current_1 | G21+6 | 53.326 | 63.802 | 1.1965 | 11.717 | 12.384 | 1.0569 | True |
| mac | c7113c9 | b3-phase_current_2 | G1 | 77.058 | 109.427 | 1.4201 | 20.494 | 20.658 | 1.0080 | True |
| mac | c7113c9 | b3-phase_current_2 | G1+6 | 77.296 | 110.173 | 1.4253 | 20.457 | 20.708 | 1.0123 | True |
| mac | c7113c9 | b3-phase_current_2 | G21 | 53.201 | 63.490 | 1.1934 | 11.772 | 12.462 | 1.0586 | True |
| mac | c7113c9 | b3-phase_current_2 | G21+6 | 53.267 | 63.662 | 1.1951 | 11.705 | 12.413 | 1.0605 | True |
| mac | c7113c9 | b3-force | G1 | 72.210 | 102.169 | 1.4149 | 19.008 | 19.227 | 1.0116 | True |
| mac | c7113c9 | b3-force | G1+6 | 72.213 | 102.221 | 1.4155 | 19.028 | 19.196 | 1.0089 | True |
| mac | c7113c9 | b3-force | G21 | 81.592 | 100.312 | 1.2294 | 12.588 | 12.840 | 1.0200 | False |
| mac | c7113c9 | b3-force | G21+6 | 81.750 | 100.621 | 1.2308 | 12.579 | 12.828 | 1.0198 | False |
| mac | c7113c9 | b3-speed | G1 | 104.546 | 231.856 | 2.2177 | 36.571 | 36.966 | 1.0108 | True |
| mac | c7113c9 | b3-speed | G1+6 | 104.795 | 231.828 | 2.2122 | 36.860 | 37.140 | 1.0076 | True |
| mac | c7113c9 | b3-speed | G21 | 105.154 | 231.922 | 2.2055 | 37.512 | 37.765 | 1.0067 | True |
| mac | c7113c9 | b3-speed | G21+6 | 104.760 | 232.853 | 2.2227 | 37.041 | 37.193 | 1.0041 | True |
| mac | c7113c9 | b3-torque | G1 | 87.274 | 130.911 | 1.5000 | 26.627 | 26.902 | 1.0103 | True |
| mac | c7113c9 | b3-torque | G1+6 | 87.465 | 130.347 | 1.4903 | 26.676 | 26.916 | 1.0090 | True |
| mac | c7113c9 | b3-torque | G21 | 87.311 | 130.480 | 1.4944 | 27.164 | 27.525 | 1.0133 | True |
| mac | c7113c9 | b3-torque | G21+6 | 87.204 | 130.476 | 1.4962 | 26.906 | 27.197 | 1.0108 | True |
| mac | c7113c9 | Air-pressure | G1 | 76.345 | 120.210 | 1.5746 | 16.825 | 17.026 | 1.0119 | True |
| mac | c7113c9 | Air-pressure | G1+6 | 76.363 | 121.256 | 1.5879 | 17.194 | 17.402 | 1.0120 | True |
| mac | c7113c9 | Air-pressure | G21 | 32.858 | 75.063 | 2.2845 | 9.086 | 11.008 | 1.2116 | True |
| mac | c7113c9 | Air-pressure | G21+6 | 33.401 | 76.505 | 2.2905 | 9.231 | 11.110 | 1.2035 | True |
| mac | c7113c9 | Air-sensor | G1 | 95.034 | 156.345 | 1.6451 | 23.076 | 23.012 | 0.9972 | True |
| mac | c7113c9 | Air-sensor | G1+6 | 97.944 | 162.196 | 1.6560 | 26.834 | 27.124 | 1.0108 | True |
| mac | c7113c9 | Air-sensor | G21 | 97.990 | 163.728 | 1.6709 | 29.143 | 29.398 | 1.0088 | True |
| mac | c7113c9 | Air-sensor | G21+6 | 98.130 | 163.858 | 1.6698 | 29.058 | 29.094 | 1.0013 | True |
| mac | c7113c9 | Basel-temp | G1 | 78.689 | 102.886 | 1.3075 | 22.923 | 23.226 | 1.0132 | True |
| mac | c7113c9 | Basel-temp | G1+6 | 79.419 | 104.304 | 1.3133 | 23.902 | 23.928 | 1.0011 | True |
| mac | c7113c9 | Basel-temp | G21 | 79.251 | 104.594 | 1.3198 | 24.336 | 24.358 | 1.0009 | True |
| mac | c7113c9 | Basel-temp | G21+6 | 78.741 | 104.813 | 1.3311 | 24.296 | 24.491 | 1.0080 | True |
| mac | c7113c9 | Basel-wind | G1 | 81.945 | 107.392 | 1.3105 | 25.049 | 25.408 | 1.0143 | True |
| mac | c7113c9 | Basel-wind | G1+6 | 82.001 | 108.489 | 1.3230 | 25.946 | 26.169 | 1.0086 | True |
| mac | c7113c9 | Basel-wind | G21 | 82.200 | 108.215 | 1.3165 | 26.660 | 26.801 | 1.0053 | True |
| mac | c7113c9 | Basel-wind | G21+6 | 82.020 | 108.750 | 1.3259 | 26.947 | 26.904 | 0.9984 | True |
| mac | c7113c9 | Bird-migration | G1 | 88.893 | 122.060 | 1.3731 | 27.151 | 27.000 | 0.9945 | True |
| mac | c7113c9 | Bird-migration | G1+6 | 89.565 | 122.469 | 1.3674 | 27.544 | 27.752 | 1.0076 | True |
| mac | c7113c9 | Bird-migration | G21 | 89.669 | 122.755 | 1.3690 | 28.348 | 28.595 | 1.0087 | True |
| mac | c7113c9 | Bird-migration | G21+6 | 89.136 | 122.588 | 1.3753 | 28.224 | 28.384 | 1.0057 | True |
| mac | c7113c9 | Bitcoin-price | G1 | 87.493 | 118.271 | 1.3518 | 22.504 | 21.303 | 0.9466 | True |
| mac | c7113c9 | Bitcoin-price | G1+6 | 90.315 | 123.044 | 1.3624 | 26.523 | 26.972 | 1.0169 | True |
| mac | c7113c9 | Bitcoin-price | G21 | 90.938 | 123.578 | 1.3589 | 28.761 | 29.259 | 1.0173 | True |
| mac | c7113c9 | Bitcoin-price | G21+6 | 90.794 | 123.754 | 1.3630 | 29.214 | 29.712 | 1.0171 | True |
| mac | c7113c9 | City-lat | G1 | 110.676 | 165.243 | 1.4930 | 28.339 | 28.132 | 0.9927 | True |
| mac | c7113c9 | City-lat | G1+6 | 111.466 | 166.642 | 1.4950 | 30.087 | 30.025 | 0.9979 | True |
| mac | c7113c9 | City-lat | G21 | 105.176 | 106.565 | 1.0132 | 21.573 | 22.017 | 1.0206 | True |
| mac | c7113c9 | City-lat | G21+6 | 105.277 | 108.420 | 1.0299 | 21.886 | 22.628 | 1.0339 | True |
| mac | c7113c9 | City-lon | G1 | 159.073 | 191.779 | 1.2056 | 27.756 | 28.150 | 1.0142 | True |
| mac | c7113c9 | City-lon | G1+6 | 162.034 | 194.395 | 1.1997 | 29.534 | 29.848 | 1.0106 | True |
| mac | c7113c9 | City-lon | G21 | 161.846 | 194.970 | 1.2047 | 23.605 | 23.774 | 1.0072 | True |
| mac | c7113c9 | City-lon | G21+6 | 161.447 | 194.739 | 1.2062 | 24.032 | 24.272 | 1.0100 | True |
| mac | c7113c9 | City-temp | G1 | 121.471 | 193.988 | 1.5970 | 36.038 | 36.914 | 1.0243 | True |
| mac | c7113c9 | City-temp | G1+6 | 122.663 | 196.033 | 1.5981 | 37.954 | 38.739 | 1.0207 | True |
| mac | c7113c9 | City-temp | G21 | 122.232 | 190.871 | 1.5615 | 28.000 | 28.807 | 1.0288 | True |
| mac | c7113c9 | City-temp | G21+6 | 122.425 | 191.757 | 1.5663 | 28.501 | 29.201 | 1.0246 | True |
| mac | c7113c9 | Dew-point-temp | G1 | 120.556 | 188.222 | 1.5613 | 28.187 | 28.417 | 1.0082 | True |
| mac | c7113c9 | Dew-point-temp | G1+6 | 121.625 | 188.637 | 1.5510 | 29.145 | 29.500 | 1.0122 | True |
| mac | c7113c9 | Dew-point-temp | G21 | 115.837 | 118.409 | 1.0222 | 21.972 | 22.286 | 1.0143 | True |
| mac | c7113c9 | Dew-point-temp | G21+6 | 116.932 | 117.637 | 1.0060 | 22.244 | 22.596 | 1.0158 | True |
| mac | c7113c9 | Food-price | G1 | 95.205 | 132.928 | 1.3962 | 27.697 | 28.040 | 1.0124 | True |
| mac | c7113c9 | Food-price | G1+6 | 95.767 | 133.833 | 1.3975 | 28.705 | 28.957 | 1.0088 | True |
| mac | c7113c9 | Food-price | G21 | 95.254 | 133.825 | 1.4049 | 25.891 | 26.110 | 1.0085 | True |
| mac | c7113c9 | Food-price | G21+6 | 96.189 | 134.095 | 1.3941 | 26.135 | 26.300 | 1.0063 | True |
| mac | c7113c9 | IR-bio-temp | G1 | 103.797 | 177.914 | 1.7141 | 27.338 | 27.667 | 1.0120 | True |
| mac | c7113c9 | IR-bio-temp | G1+6 | 105.001 | 178.498 | 1.7000 | 28.531 | 28.889 | 1.0125 | True |
| mac | c7113c9 | IR-bio-temp | G21 | 122.298 | 183.022 | 1.4965 | 21.227 | 18.300 | 0.8621 | False |
| mac | c7113c9 | IR-bio-temp | G21+6 | 124.147 | 183.402 | 1.4773 | 21.516 | 18.665 | 0.8675 | False |
| mac | c7113c9 | PM10-dust | G1 | 123.837 | 191.881 | 1.5495 | 40.824 | 41.746 | 1.0226 | True |
| mac | c7113c9 | PM10-dust | G1+6 | 125.119 | 193.584 | 1.5472 | 43.362 | 43.829 | 1.0108 | True |
| mac | c7113c9 | PM10-dust | G21 | 124.758 | 194.639 | 1.5601 | 30.997 | 31.909 | 1.0294 | True |
| mac | c7113c9 | PM10-dust | G21+6 | 123.646 | 194.286 | 1.5713 | 31.328 | 32.403 | 1.0343 | True |
| mac | c7113c9 | POI-lon | G1 | 191.664 | 192.018 | 1.0018 | 24.011 | 24.410 | 1.0166 | True |
| mac | c7113c9 | POI-lon | G1+6 | 192.976 | 192.850 | 0.9993 | 24.918 | 25.115 | 1.0079 | True |
| mac | c7113c9 | POI-lon | G21 | 192.820 | 192.943 | 1.0006 | 25.512 | 25.530 | 1.0007 | True |
| mac | c7113c9 | POI-lon | G21+6 | 193.440 | 193.333 | 0.9994 | 25.587 | 25.595 | 1.0003 | True |
| mac | c7113c9 | SSD-bench | G1 | 88.937 | 123.134 | 1.3845 | 28.291 | 28.362 | 1.0025 | True |
| mac | c7113c9 | SSD-bench | G1+6 | 93.557 | 131.200 | 1.4024 | 33.804 | 34.837 | 1.0306 | True |
| mac | c7113c9 | SSD-bench | G21 | 95.946 | 133.654 | 1.3930 | 29.197 | 29.027 | 0.9942 | True |
| mac | c7113c9 | SSD-bench | G21+6 | 96.552 | 134.243 | 1.3904 | 29.848 | 29.940 | 1.0031 | True |
| mac | c7113c9 | Stocks-DE | G1 | 119.846 | 191.148 | 1.5949 | 31.828 | 32.524 | 1.0219 | True |
| mac | c7113c9 | Stocks-DE | G1+6 | 120.117 | 193.708 | 1.6127 | 33.499 | 34.075 | 1.0172 | True |
| mac | c7113c9 | Stocks-DE | G21 | 121.331 | 192.775 | 1.5888 | 25.409 | 26.281 | 1.0343 | True |
| mac | c7113c9 | Stocks-DE | G21+6 | 121.774 | 193.818 | 1.5916 | 25.616 | 26.666 | 1.0410 | True |
| mac | c7113c9 | Stocks-UK | G1 | 122.420 | 190.830 | 1.5588 | 31.788 | 32.178 | 1.0123 | True |
| mac | c7113c9 | Stocks-UK | G1+6 | 120.207 | 186.600 | 1.5523 | 26.611 | 26.850 | 1.0090 | True |
| mac | c7113c9 | Stocks-UK | G21 | 123.104 | 192.280 | 1.5619 | 25.511 | 26.190 | 1.0266 | True |
| mac | c7113c9 | Stocks-UK | G21+6 | 123.313 | 187.724 | 1.5223 | 20.551 | 21.017 | 1.0227 | True |
| mac | c7113c9 | Wind-Speed | G1 | 123.088 | 192.381 | 1.5630 | 44.343 | 45.401 | 1.0239 | True |
| mac | c7113c9 | Wind-Speed | G1+6 | 124.701 | 193.727 | 1.5535 | 46.598 | 46.988 | 1.0084 | True |
| mac | c7113c9 | Wind-Speed | G21 | 123.580 | 121.547 | 0.9836 | 29.984 | 30.555 | 1.0190 | True |
| mac | c7113c9 | Wind-Speed | G21+6 | 123.152 | 121.485 | 0.9865 | 30.230 | 30.957 | 1.0240 | True |
| mac | c7113c9 | Blockchain-tr | G1 | 111.538 | 164.913 | 1.4785 | 28.131 | 28.756 | 1.0222 | True |
| mac | c7113c9 | Blockchain-tr | G1+6 | 112.956 | 166.354 | 1.4727 | 29.507 | 29.686 | 1.0060 | True |
| mac | c7113c9 | Blockchain-tr | G21 | 112.924 | 166.526 | 1.4747 | 23.457 | 23.767 | 1.0132 | True |
| mac | c7113c9 | Blockchain-tr | G21+6 | 112.871 | 166.308 | 1.4734 | 23.665 | 24.090 | 1.0180 | True |
| mac | c7113c9 | POI-lat | G1 | 58.826 | 67.772 | 1.1521 | 21.808 | 21.713 | 0.9956 | True |
| mac | c7113c9 | POI-lat | G1+6 | 59.406 | 67.953 | 1.1439 | 22.404 | 22.624 | 1.0098 | True |
| mac | c7113c9 | POI-lat | G21 | 59.360 | 67.679 | 1.1401 | 22.911 | 23.314 | 1.0176 | True |
| mac | c7113c9 | POI-lat | G21+6 | 59.031 | 67.492 | 1.1433 | 22.952 | 23.434 | 1.0210 | True |
| mac | c7113c9 | Stocks-USA | G1 | 122.389 | 192.822 | 1.5755 | 33.476 | 33.709 | 1.0070 | True |
| mac | c7113c9 | Stocks-USA | G1+6 | 121.269 | 193.506 | 1.5957 | 34.272 | 35.294 | 1.0298 | True |
| mac | c7113c9 | Stocks-USA | G21 | 121.552 | 193.724 | 1.5937 | 25.895 | 26.805 | 1.0351 | True |
| mac | c7113c9 | Stocks-USA | G21+6 | 121.633 | 193.646 | 1.5921 | 26.203 | 27.221 | 1.0389 | True |
| mac | c7113c9 | electric_vehicle_charging | G1 | 108.063 | 165.610 | 1.5325 | 21.850 | 22.403 | 1.0253 | True |
| mac | c7113c9 | electric_vehicle_charging | G1+6 | 118.260 | 181.473 | 1.5345 | 29.426 | 30.483 | 1.0359 | True |
| mac | c7113c9 | electric_vehicle_charging | G21 | 111.924 | 116.399 | 1.0400 | 21.493 | 21.757 | 1.0123 | True |
| mac | c7113c9 | electric_vehicle_charging | G21+6 | 115.249 | 123.643 | 1.0728 | 23.797 | 23.972 | 1.0074 | True |

### Blocks

| machine | label | input | attempts and outcome |
|---|---|---|---|
| mac | c7113c9 | cx | attempt 1: complete |
| mac | c7113c9 | ims | attempt 1: complete |
| mac | c7113c9 | sleep | attempt 1: complete |
| mac | c7113c9 | ecg | attempt 1: complete |
| mac | c7113c9 | pad-c-b6 | attempt 1: complete |
| mac | c7113c9 | pad-p-b6 | attempt 1: complete |
| mac | c7113c9 | b3-vibration_1 | attempt 1: complete |
| mac | c7113c9 | b3-phase_current_1 | attempt 1: complete |
| mac | c7113c9 | b3-phase_current_2 | attempt 1: complete |
| mac | c7113c9 | b3-force | attempt 1: complete |
| mac | c7113c9 | b3-speed | attempt 1: complete |
| mac | c7113c9 | b3-torque | attempt 1: complete |
| mac | c7113c9 | Air-pressure | attempt 1: complete |
| mac | c7113c9 | Air-sensor | attempt 1: complete |
| mac | c7113c9 | Basel-temp | attempt 1: complete |
| mac | c7113c9 | Basel-wind | attempt 1: complete |
| mac | c7113c9 | Bird-migration | attempt 1: complete |
| mac | c7113c9 | Bitcoin-price | attempt 1: complete |
| mac | c7113c9 | City-lat | attempt 1: complete |
| mac | c7113c9 | City-lon | attempt 1: complete |
| mac | c7113c9 | City-temp | attempt 1: complete |
| mac | c7113c9 | Dew-point-temp | attempt 1: complete |
| mac | c7113c9 | Food-price | attempt 1: complete |
| mac | c7113c9 | IR-bio-temp | attempt 1: complete |
| mac | c7113c9 | PM10-dust | attempt 1: complete |
| mac | c7113c9 | POI-lon | attempt 1: complete |
| mac | c7113c9 | SSD-bench | attempt 1: complete |
| mac | c7113c9 | Stocks-DE | attempt 1: complete |
| mac | c7113c9 | Stocks-UK | attempt 1: complete |
| mac | c7113c9 | Wind-Speed | attempt 1: complete |
| mac | c7113c9 | Blockchain-tr | attempt 1: complete |
| mac | c7113c9 | POI-lat | attempt 1: complete |
| mac | c7113c9 | Stocks-USA | attempt 1: complete |
| mac | c7113c9 | electric_vehicle_charging | attempt 1: complete |
