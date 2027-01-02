### H1: Raspberry Pi 3B+, G21+6 decode, at least 1.30 on each of the 12 inputs

| input | samples | baseline M/s | candidate M/s | ratio | H1 |
|---|---:|---:|---:|---:|---|
| cx | 4,194,304 | 7.505 | 13.482 | 1.7965 | holds |
| ims | 4,194,304 | 6.848 | 12.941 | 1.8897 | holds |
| sleep | 4,194,304 | 8.405 | 11.091 | 1.3196 | holds |
| ecg | 4,194,000 | 12.591 | 19.343 | 1.5362 | holds |
| pad-c-b6 | 4,194,304 | 9.391 | 15.272 | 1.6262 | holds |
| pad-p-b6 | 4,194,304 | 7.701 | 11.406 | 1.4810 | holds |
| b3-vibration_1 | | | | not measured | not demonstrated |
| b3-phase_current_1 | | | | not measured | not demonstrated |
| b3-phase_current_2 | | | | not measured | not demonstrated |
| b3-force | 1,664,202 | 9.298 | 13.070 | 1.4057 | holds |
| b3-speed | 1,664,202 | 14.457 | 29.195 | 2.0194 | holds |
| b3-torque | 1,664,202 | 14.309 | 24.018 | 1.6785 | holds |

**H1: not demonstrated.**

### H2: no input slower (decode >= 0.97, encode >= 0.95), 192 comparisons

| machine | input | config | op | baseline M/s | candidate M/s | ratio | bound | |
|---|---|---|---|---:|---:|---:|---:|---|
| mac | cx | G1 | encode | 65.401 | 65.282 | 0.9982 | 0.95 | within tolerance |
| mac | cx | G1 | decode | 122.367 | 228.483 | 1.8672 | 0.97 |  |
| mac | cx | G1+6 | encode | 14.117 | 14.592 | 1.0337 | 0.95 |  |
| mac | cx | G1+6 | decode | 104.566 | 121.577 | 1.1627 | 0.97 |  |
| mac | cx | G21 | encode | 34.826 | 37.679 | 1.0819 | 0.95 |  |
| mac | cx | G21 | decode | 107.013 | 125.256 | 1.1705 | 0.97 |  |
| mac | cx | G21+6 | encode | 12.018 | 12.691 | 1.0560 | 0.95 |  |
| mac | cx | G21+6 | decode | 105.727 | 123.378 | 1.1669 | 0.97 |  |
| mac | ims | G1 | encode | 40.638 | 40.476 | 0.9960 | 0.95 | within tolerance |
| mac | ims | G1 | decode | 158.341 | 189.432 | 1.1964 | 0.97 |  |
| mac | ims | G1+6 | encode | 40.231 | 40.239 | 1.0002 | 0.95 |  |
| mac | ims | G1+6 | decode | 158.192 | 189.070 | 1.1952 | 0.97 |  |
| mac | ims | G21 | encode | 25.797 | 27.547 | 1.0679 | 0.95 |  |
| mac | ims | G21 | decode | 100.370 | 118.426 | 1.1799 | 0.97 |  |
| mac | ims | G21+6 | encode | 25.612 | 27.350 | 1.0679 | 0.95 |  |
| mac | ims | G21+6 | decode | 100.646 | 118.371 | 1.1761 | 0.97 |  |
| mac | sleep | G1 | encode | 18.096 | 18.178 | 1.0045 | 0.95 |  |
| mac | sleep | G1 | decode | 71.145 | 94.910 | 1.3340 | 0.97 |  |
| mac | sleep | G1+6 | encode | 18.089 | 18.115 | 1.0014 | 0.95 |  |
| mac | sleep | G1+6 | decode | 71.306 | 95.135 | 1.3342 | 0.97 |  |
| mac | sleep | G21 | encode | 11.114 | 11.146 | 1.0029 | 0.95 |  |
| mac | sleep | G21 | decode | 74.969 | 70.304 | 0.9378 | 0.97 | **SLOWER (fails)** |
| mac | sleep | G21+6 | encode | 11.099 | 11.094 | 0.9996 | 0.95 | within tolerance |
| mac | sleep | G21+6 | decode | 71.592 | 70.502 | 0.9848 | 0.97 | within tolerance |
| mac | ecg | G1 | encode | 20.789 | 20.925 | 1.0066 | 0.95 |  |
| mac | ecg | G1 | decode | 116.596 | 180.837 | 1.5510 | 0.97 |  |
| mac | ecg | G1+6 | encode | 20.861 | 20.883 | 1.0011 | 0.95 |  |
| mac | ecg | G1+6 | decode | 116.995 | 180.677 | 1.5443 | 0.97 |  |
| mac | ecg | G21 | encode | 15.605 | 15.898 | 1.0188 | 0.95 |  |
| mac | ecg | G21 | decode | 115.894 | 161.888 | 1.3969 | 0.97 |  |
| mac | ecg | G21+6 | encode | 15.549 | 15.825 | 1.0178 | 0.95 |  |
| mac | ecg | G21+6 | decode | 115.764 | 162.262 | 1.4017 | 0.97 |  |
| mac | pad-c-b6 | G1 | encode | 63.475 | 63.380 | 0.9985 | 0.95 | within tolerance |
| mac | pad-c-b6 | G1 | decode | 144.227 | 187.584 | 1.3006 | 0.97 |  |
| mac | pad-c-b6 | G1+6 | encode | 12.419 | 12.813 | 1.0317 | 0.95 |  |
| mac | pad-c-b6 | G1+6 | decode | 121.362 | 142.317 | 1.1727 | 0.97 |  |
| mac | pad-c-b6 | G21 | encode | 35.896 | 37.208 | 1.0366 | 0.95 |  |
| mac | pad-c-b6 | G21 | decode | 109.945 | 120.251 | 1.0937 | 0.97 |  |
| mac | pad-c-b6 | G21+6 | encode | 10.962 | 11.345 | 1.0349 | 0.95 |  |
| mac | pad-c-b6 | G21+6 | decode | 110.160 | 116.168 | 1.0545 | 0.97 |  |
| mac | pad-p-b6 | G1 | encode | 24.819 | 24.717 | 0.9959 | 0.95 | within tolerance |
| mac | pad-p-b6 | G1 | decode | 84.264 | 100.356 | 1.1910 | 0.97 |  |
| mac | pad-p-b6 | G1+6 | encode | 24.720 | 24.731 | 1.0004 | 0.95 |  |
| mac | pad-p-b6 | G1+6 | decode | 97.743 | 100.332 | 1.0265 | 0.97 |  |
| mac | pad-p-b6 | G21 | encode | 15.184 | 15.352 | 1.0111 | 0.95 |  |
| mac | pad-p-b6 | G21 | decode | 82.618 | 86.391 | 1.0457 | 0.97 |  |
| mac | pad-p-b6 | G21+6 | encode | 15.095 | 15.215 | 1.0079 | 0.95 |  |
| mac | pad-p-b6 | G21+6 | decode | 82.612 | 86.970 | 1.0527 | 0.97 |  |
| mac | b3-vibration_1 | G1 | encode | 24.024 | 24.037 | 1.0006 | 0.95 |  |
| mac | b3-vibration_1 | G1 | decode | 77.588 | 101.516 | 1.3084 | 0.97 |  |
| mac | b3-vibration_1 | G1+6 | encode | 23.950 | 23.901 | 0.9980 | 0.95 | within tolerance |
| mac | b3-vibration_1 | G1+6 | decode | 77.802 | 101.915 | 1.3099 | 0.97 |  |
| mac | b3-vibration_1 | G21 | encode | 14.226 | 14.761 | 1.0376 | 0.95 |  |
| mac | b3-vibration_1 | G21 | decode | 75.082 | 88.618 | 1.1803 | 0.97 |  |
| mac | b3-vibration_1 | G21+6 | encode | 14.163 | 14.702 | 1.0381 | 0.95 |  |
| mac | b3-vibration_1 | G21+6 | decode | 75.096 | 88.892 | 1.1837 | 0.97 |  |
| mac | b3-phase_current_1 | G1 | encode | 20.738 | 20.756 | 1.0009 | 0.95 |  |
| mac | b3-phase_current_1 | G1 | decode | 77.341 | 110.122 | 1.4239 | 0.97 |  |
| mac | b3-phase_current_1 | G1+6 | encode | 20.685 | 20.711 | 1.0012 | 0.95 |  |
| mac | b3-phase_current_1 | G1+6 | decode | 77.412 | 110.241 | 1.4241 | 0.97 |  |
| mac | b3-phase_current_1 | G21 | encode | 11.969 | 12.473 | 1.0421 | 0.95 |  |
| mac | b3-phase_current_1 | G21 | decode | 53.169 | 63.936 | 1.2025 | 0.97 |  |
| mac | b3-phase_current_1 | G21+6 | encode | 11.905 | 12.439 | 1.0448 | 0.95 |  |
| mac | b3-phase_current_1 | G21+6 | decode | 53.188 | 63.842 | 1.2003 | 0.97 |  |
| mac | b3-phase_current_2 | G1 | encode | 20.759 | 20.752 | 0.9996 | 0.95 | within tolerance |
| mac | b3-phase_current_2 | G1 | decode | 77.163 | 110.264 | 1.4290 | 0.97 |  |
| mac | b3-phase_current_2 | G1+6 | encode | 20.689 | 20.695 | 1.0003 | 0.95 |  |
| mac | b3-phase_current_2 | G1+6 | decode | 77.329 | 110.026 | 1.4228 | 0.97 |  |
| mac | b3-phase_current_2 | G21 | encode | 11.946 | 12.457 | 1.0428 | 0.95 |  |
| mac | b3-phase_current_2 | G21 | decode | 53.118 | 63.493 | 1.1953 | 0.97 |  |
| mac | b3-phase_current_2 | G21+6 | encode | 11.877 | 12.388 | 1.0430 | 0.95 |  |
| mac | b3-phase_current_2 | G21+6 | decode | 53.253 | 63.775 | 1.1976 | 0.97 |  |
| mac | b3-force | G1 | encode | 19.231 | 19.227 | 0.9998 | 0.95 | within tolerance |
| mac | b3-force | G1 | decode | 72.828 | 102.207 | 1.4034 | 0.97 |  |
| mac | b3-force | G1+6 | encode | 19.220 | 19.238 | 1.0009 | 0.95 |  |
| mac | b3-force | G1+6 | decode | 72.790 | 102.337 | 1.4059 | 0.97 |  |
| mac | b3-force | G21 | encode | 12.706 | 12.846 | 1.0110 | 0.95 |  |
| mac | b3-force | G21 | decode | 81.421 | 100.918 | 1.2395 | 0.97 |  |
| mac | b3-force | G21+6 | encode | 12.724 | 12.812 | 1.0069 | 0.95 |  |
| mac | b3-force | G21+6 | decode | 81.239 | 100.690 | 1.2394 | 0.97 |  |
| mac | b3-speed | G1 | encode | 36.792 | 37.044 | 1.0068 | 0.95 |  |
| mac | b3-speed | G1 | decode | 105.254 | 232.927 | 2.2130 | 0.97 |  |
| mac | b3-speed | G1+6 | encode | 36.946 | 37.179 | 1.0063 | 0.95 |  |
| mac | b3-speed | G1+6 | decode | 104.641 | 232.294 | 2.2199 | 0.97 |  |
| mac | b3-speed | G21 | encode | 37.528 | 37.886 | 1.0096 | 0.95 |  |
| mac | b3-speed | G21 | decode | 104.724 | 231.994 | 2.2153 | 0.97 |  |
| mac | b3-speed | G21+6 | encode | 36.979 | 37.180 | 1.0054 | 0.95 |  |
| mac | b3-speed | G21+6 | decode | 104.529 | 232.056 | 2.2200 | 0.97 |  |
| mac | b3-torque | G1 | encode | 27.052 | 26.848 | 0.9924 | 0.95 | within tolerance |
| mac | b3-torque | G1 | decode | 87.326 | 130.504 | 1.4944 | 0.97 |  |
| mac | b3-torque | G1+6 | encode | 27.000 | 26.843 | 0.9942 | 0.95 | within tolerance |
| mac | b3-torque | G1+6 | decode | 87.646 | 130.383 | 1.4876 | 0.97 |  |
| mac | b3-torque | G21 | encode | 27.522 | 27.531 | 1.0003 | 0.95 |  |
| mac | b3-torque | G21 | decode | 87.269 | 130.320 | 1.4933 | 0.97 |  |
| mac | b3-torque | G21+6 | encode | 27.249 | 27.175 | 0.9973 | 0.95 | within tolerance |
| mac | b3-torque | G21+6 | decode | 87.495 | 130.409 | 1.4905 | 0.97 |  |
| pi | cx | G1 | encode | 3.826 | 3.827 | 1.0002 | 0.95 |  |
| pi | cx | G1 | decode | 16.041 | 25.947 | 1.6175 | 0.97 |  |
| pi | cx | G1+6 | encode | 0.987 | 1.036 | 1.0490 | 0.95 |  |
| pi | cx | G1+6 | decode | 7.342 | 12.900 | 1.7569 | 0.97 |  |
| pi | cx | G21 | encode | 2.029 | 2.249 | 1.1085 | 0.95 |  |
| pi | cx | G21 | decode | 7.546 | 13.629 | 1.8060 | 0.97 |  |
| pi | cx | G21+6 | encode | 0.825 | 0.896 | 1.0859 | 0.95 |  |
| pi | cx | G21+6 | decode | 7.505 | 13.482 | 1.7965 | 0.97 |  |
| pi | ims | G1 | encode | 2.928 | 2.932 | 1.0016 | 0.95 |  |
| pi | ims | G1 | decode | 17.878 | 25.762 | 1.4410 | 0.97 |  |
| pi | ims | G1+6 | encode | 2.958 | 2.959 | 1.0002 | 0.95 |  |
| pi | ims | G1+6 | decode | 17.858 | 25.738 | 1.4412 | 0.97 |  |
| pi | ims | G21 | encode | 1.726 | 1.902 | 1.1026 | 0.95 |  |
| pi | ims | G21 | decode | 6.853 | 12.932 | 1.8872 | 0.97 |  |
| pi | ims | G21+6 | encode | 1.672 | 1.874 | 1.1207 | 0.95 |  |
| pi | ims | G21+6 | decode | 6.848 | 12.941 | 1.8897 | 0.97 |  |
| pi | sleep | G1 | encode | 1.610 | 1.606 | 0.9971 | 0.95 | within tolerance |
| pi | sleep | G1 | decode | 9.571 | 15.220 | 1.5903 | 0.97 |  |
| pi | sleep | G1+6 | encode | 1.631 | 1.625 | 0.9967 | 0.95 | within tolerance |
| pi | sleep | G1+6 | decode | 9.592 | 15.241 | 1.5890 | 0.97 |  |
| pi | sleep | G21 | encode | 1.003 | 1.004 | 1.0011 | 0.95 |  |
| pi | sleep | G21 | decode | 8.406 | 11.091 | 1.3195 | 0.97 |  |
| pi | sleep | G21+6 | encode | 0.995 | 0.995 | 1.0002 | 0.95 |  |
| pi | sleep | G21+6 | decode | 8.405 | 11.091 | 1.3196 | 0.97 |  |
| pi | ecg | G1 | encode | 1.963 | 1.960 | 0.9987 | 0.95 | within tolerance |
| pi | ecg | G1 | decode | 14.768 | 22.312 | 1.5109 | 0.97 |  |
| pi | ecg | G1+6 | encode | 1.960 | 1.959 | 0.9992 | 0.95 | within tolerance |
| pi | ecg | G1+6 | decode | 14.760 | 22.312 | 1.5116 | 0.97 |  |
| pi | ecg | G21 | encode | 1.306 | 1.361 | 1.0426 | 0.95 |  |
| pi | ecg | G21 | decode | 12.594 | 19.382 | 1.5389 | 0.97 |  |
| pi | ecg | G21+6 | encode | 1.293 | 1.347 | 1.0418 | 0.95 |  |
| pi | ecg | G21+6 | decode | 12.591 | 19.343 | 1.5362 | 0.97 |  |
| pi | pad-c-b6 | G1 | encode | 3.773 | 3.775 | 1.0007 | 0.95 |  |
| pi | pad-c-b6 | G1 | decode | 17.212 | 25.453 | 1.4787 | 0.97 |  |
| pi | pad-c-b6 | G1+6 | encode | 0.916 | 0.960 | 1.0477 | 0.95 |  |
| pi | pad-c-b6 | G1+6 | decode | 9.354 | 16.111 | 1.7224 | 0.97 |  |
| pi | pad-c-b6 | G21 | encode | 2.147 | 2.248 | 1.0471 | 0.95 |  |
| pi | pad-c-b6 | G21 | decode | 9.414 | 15.274 | 1.6225 | 0.97 |  |
| pi | pad-c-b6 | G21+6 | encode | 0.791 | 0.835 | 1.0569 | 0.95 |  |
| pi | pad-c-b6 | G21+6 | decode | 9.391 | 15.272 | 1.6262 | 0.97 |  |
| pi | pad-p-b6 | G1 | encode | 1.979 | 1.984 | 1.0029 | 0.95 |  |
| pi | pad-p-b6 | G1 | decode | 10.638 | 16.303 | 1.5324 | 0.97 |  |
| pi | pad-p-b6 | G1+6 | encode | 1.988 | 1.991 | 1.0017 | 0.95 |  |
| pi | pad-p-b6 | G1+6 | decode | 10.633 | 16.325 | 1.5354 | 0.97 |  |
| pi | pad-p-b6 | G21 | encode | 1.213 | 1.248 | 1.0295 | 0.95 |  |
| pi | pad-p-b6 | G21 | decode | 7.691 | 11.410 | 1.4836 | 0.97 |  |
| pi | pad-p-b6 | G21+6 | encode | 1.199 | 1.233 | 1.0283 | 0.95 |  |
| pi | pad-p-b6 | G21+6 | decode | 7.701 | 11.406 | 1.4810 | 0.97 |  |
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
| pi | b3-force | G1 | encode | 1.659 | 1.653 | 0.9965 | 0.95 | within tolerance |
| pi | b3-force | G1 | decode | 9.631 | 15.687 | 1.6287 | 0.97 |  |
| pi | b3-force | G1+6 | encode | 1.666 | 1.660 | 0.9963 | 0.95 | within tolerance |
| pi | b3-force | G1+6 | decode | 9.635 | 15.709 | 1.6303 | 0.97 |  |
| pi | b3-force | G21 | encode | 1.087 | 1.105 | 1.0165 | 0.95 |  |
| pi | b3-force | G21 | decode | 9.316 | 13.058 | 1.4017 | 0.97 |  |
| pi | b3-force | G21+6 | encode | 1.077 | 1.091 | 1.0135 | 0.95 |  |
| pi | b3-force | G21+6 | decode | 9.298 | 13.070 | 1.4057 | 0.97 |  |
| pi | b3-speed | G1 | encode | 3.442 | 3.444 | 1.0007 | 0.95 |  |
| pi | b3-speed | G1 | decode | 14.462 | 29.243 | 2.0221 | 0.97 |  |
| pi | b3-speed | G1+6 | encode | 3.467 | 3.477 | 1.0028 | 0.95 |  |
| pi | b3-speed | G1+6 | decode | 14.452 | 29.213 | 2.0214 | 0.97 |  |
| pi | b3-speed | G21 | encode | 3.568 | 3.552 | 0.9954 | 0.95 | within tolerance |
| pi | b3-speed | G21 | decode | 14.452 | 29.168 | 2.0182 | 0.97 |  |
| pi | b3-speed | G21+6 | encode | 3.477 | 3.478 | 1.0004 | 0.95 |  |
| pi | b3-speed | G21+6 | decode | 14.457 | 29.195 | 2.0194 | 0.97 |  |
| pi | b3-torque | G1 | encode | 2.786 | 2.784 | 0.9993 | 0.95 | within tolerance |
| pi | b3-torque | G1 | decode | 14.342 | 24.044 | 1.6765 | 0.97 |  |
| pi | b3-torque | G1+6 | encode | 2.967 | 2.965 | 0.9994 | 0.95 | within tolerance |
| pi | b3-torque | G1+6 | decode | 14.294 | 23.990 | 1.6783 | 0.97 |  |
| pi | b3-torque | G21 | encode | 3.036 | 3.037 | 1.0003 | 0.95 |  |
| pi | b3-torque | G21 | decode | 14.315 | 23.989 | 1.6758 | 0.97 |  |
| pi | b3-torque | G21+6 | encode | 2.830 | 2.833 | 1.0010 | 0.95 |  |
| pi | b3-torque | G21+6 | decode | 14.309 | 24.018 | 1.6785 | 0.97 |  |

**H2: not demonstrated** (168 comparisons measured, 24 not measured, 1 below their bound, 22 below 1.00).

### Aggregates over the 12 inputs (sample-weighted harmonic mean, no criterion)

| machine | config | op | baseline M/s | candidate M/s | ratio |
|---|---|---|---:|---:|---:|
| mac | G1 | encode | 23.386 | 23.397 | 1.0005 |
| mac | G1 | decode | 83.041 | 115.342 | 1.3890 |
| mac | G1+6 | encode | 21.078 | 21.160 | 1.0039 |
| mac | G1+6 | decode | 82.901 | 112.697 | 1.3594 |
| mac | G21 | encode | 13.953 | 14.475 | 1.0374 |
| mac | G21 | decode | 65.703 | 77.980 | 1.1868 |
| mac | G21+6 | encode | 13.073 | 13.568 | 1.0379 |
| mac | G21+6 | decode | 65.646 | 78.032 | 1.1887 |

### Diagnostics (decide nothing): pair ratios on the other side of a bound from the block ratio

| machine | label | input | config | op | ratio | pair ratios | median-run ratio | spread A | spread B |
|---|---|---|---|---|---:|---|---:|---:|---:|
| mac | b9 | sleep | G21 | decode | 0.9378 | 0.9870, 0.9819, 0.9311, 0.9793 | 0.9803 | 0.052 | 0.009 |
| mac | b9 | sleep | G21+6 | decode | 0.9848 | 0.9879, 0.9659, 0.9875, 0.9839 | 0.9842 | 0.006 | 0.019 |
| mac | b9 | Air-sensor | G1 | encode | 0.8528 | 0.8383, 0.9998, 1.0241, 1.0229 | 1.0111 | 0.173 | 0.024 |
| mac | b9 | Air-sensor | G1+6 | encode | 0.8736 | 0.8734, 0.9898, 1.0095, 1.0097 | 1.0011 | 0.137 | 0.006 |
| pi | b9 | b3-speed | G21 | encode | 0.9954 | 0.9944, 0.9393, 0.9960, 1.0004 | 0.9954 | 0.005 | 0.057 |

### Every ratio (reported-only rows included)

| machine | label | input | config | decode A | decode B | decode ratio | encode A | encode B | encode ratio | bytes equal |
|---|---|---|---|---:|---:|---:|---:|---:|---:|---|
| mac | b9 | cx | G1 | 122.367 | 228.483 | 1.8672 | 65.401 | 65.282 | 0.9982 | True |
| mac | b9 | cx | G1+6 | 104.566 | 121.577 | 1.1627 | 14.117 | 14.592 | 1.0337 | True |
| mac | b9 | cx | G21 | 107.013 | 125.256 | 1.1705 | 34.826 | 37.679 | 1.0819 | True |
| mac | b9 | cx | G21+6 | 105.727 | 123.378 | 1.1669 | 12.018 | 12.691 | 1.0560 | True |
| mac | b9 | ims | G1 | 158.341 | 189.432 | 1.1964 | 40.638 | 40.476 | 0.9960 | True |
| mac | b9 | ims | G1+6 | 158.192 | 189.070 | 1.1952 | 40.231 | 40.239 | 1.0002 | True |
| mac | b9 | ims | G21 | 100.370 | 118.426 | 1.1799 | 25.797 | 27.547 | 1.0679 | True |
| mac | b9 | ims | G21+6 | 100.646 | 118.371 | 1.1761 | 25.612 | 27.350 | 1.0679 | True |
| mac | b9 | sleep | G1 | 71.145 | 94.910 | 1.3340 | 18.096 | 18.178 | 1.0045 | True |
| mac | b9 | sleep | G1+6 | 71.306 | 95.135 | 1.3342 | 18.089 | 18.115 | 1.0014 | True |
| mac | b9 | sleep | G21 | 74.969 | 70.304 | 0.9378 | 11.114 | 11.146 | 1.0029 | True |
| mac | b9 | sleep | G21+6 | 71.592 | 70.502 | 0.9848 | 11.099 | 11.094 | 0.9996 | True |
| mac | b9 | ecg | G1 | 116.596 | 180.837 | 1.5510 | 20.789 | 20.925 | 1.0066 | True |
| mac | b9 | ecg | G1+6 | 116.995 | 180.677 | 1.5443 | 20.861 | 20.883 | 1.0011 | True |
| mac | b9 | ecg | G21 | 115.894 | 161.888 | 1.3969 | 15.605 | 15.898 | 1.0188 | True |
| mac | b9 | ecg | G21+6 | 115.764 | 162.262 | 1.4017 | 15.549 | 15.825 | 1.0178 | True |
| mac | b9 | pad-c-b6 | G1 | 144.227 | 187.584 | 1.3006 | 63.475 | 63.380 | 0.9985 | True |
| mac | b9 | pad-c-b6 | G1+6 | 121.362 | 142.317 | 1.1727 | 12.419 | 12.813 | 1.0317 | True |
| mac | b9 | pad-c-b6 | G21 | 109.945 | 120.251 | 1.0937 | 35.896 | 37.208 | 1.0366 | True |
| mac | b9 | pad-c-b6 | G21+6 | 110.160 | 116.168 | 1.0545 | 10.962 | 11.345 | 1.0349 | True |
| mac | b9 | pad-p-b6 | G1 | 84.264 | 100.356 | 1.1910 | 24.819 | 24.717 | 0.9959 | True |
| mac | b9 | pad-p-b6 | G1+6 | 97.743 | 100.332 | 1.0265 | 24.720 | 24.731 | 1.0004 | True |
| mac | b9 | pad-p-b6 | G21 | 82.618 | 86.391 | 1.0457 | 15.184 | 15.352 | 1.0111 | True |
| mac | b9 | pad-p-b6 | G21+6 | 82.612 | 86.970 | 1.0527 | 15.095 | 15.215 | 1.0079 | True |
| mac | b9 | b3-vibration_1 | G1 | 77.588 | 101.516 | 1.3084 | 24.024 | 24.037 | 1.0006 | True |
| mac | b9 | b3-vibration_1 | G1+6 | 77.802 | 101.915 | 1.3099 | 23.950 | 23.901 | 0.9980 | True |
| mac | b9 | b3-vibration_1 | G21 | 75.082 | 88.618 | 1.1803 | 14.226 | 14.761 | 1.0376 | True |
| mac | b9 | b3-vibration_1 | G21+6 | 75.096 | 88.892 | 1.1837 | 14.163 | 14.702 | 1.0381 | True |
| mac | b9 | b3-phase_current_1 | G1 | 77.341 | 110.122 | 1.4239 | 20.738 | 20.756 | 1.0009 | True |
| mac | b9 | b3-phase_current_1 | G1+6 | 77.412 | 110.241 | 1.4241 | 20.685 | 20.711 | 1.0012 | True |
| mac | b9 | b3-phase_current_1 | G21 | 53.169 | 63.936 | 1.2025 | 11.969 | 12.473 | 1.0421 | True |
| mac | b9 | b3-phase_current_1 | G21+6 | 53.188 | 63.842 | 1.2003 | 11.905 | 12.439 | 1.0448 | True |
| mac | b9 | b3-phase_current_2 | G1 | 77.163 | 110.264 | 1.4290 | 20.759 | 20.752 | 0.9996 | True |
| mac | b9 | b3-phase_current_2 | G1+6 | 77.329 | 110.026 | 1.4228 | 20.689 | 20.695 | 1.0003 | True |
| mac | b9 | b3-phase_current_2 | G21 | 53.118 | 63.493 | 1.1953 | 11.946 | 12.457 | 1.0428 | True |
| mac | b9 | b3-phase_current_2 | G21+6 | 53.253 | 63.775 | 1.1976 | 11.877 | 12.388 | 1.0430 | True |
| mac | b9 | b3-force | G1 | 72.828 | 102.207 | 1.4034 | 19.231 | 19.227 | 0.9998 | True |
| mac | b9 | b3-force | G1+6 | 72.790 | 102.337 | 1.4059 | 19.220 | 19.238 | 1.0009 | True |
| mac | b9 | b3-force | G21 | 81.421 | 100.918 | 1.2395 | 12.706 | 12.846 | 1.0110 | True |
| mac | b9 | b3-force | G21+6 | 81.239 | 100.690 | 1.2394 | 12.724 | 12.812 | 1.0069 | True |
| mac | b9 | b3-speed | G1 | 105.254 | 232.927 | 2.2130 | 36.792 | 37.044 | 1.0068 | True |
| mac | b9 | b3-speed | G1+6 | 104.641 | 232.294 | 2.2199 | 36.946 | 37.179 | 1.0063 | True |
| mac | b9 | b3-speed | G21 | 104.724 | 231.994 | 2.2153 | 37.528 | 37.886 | 1.0096 | True |
| mac | b9 | b3-speed | G21+6 | 104.529 | 232.056 | 2.2200 | 36.979 | 37.180 | 1.0054 | True |
| mac | b9 | b3-torque | G1 | 87.326 | 130.504 | 1.4944 | 27.052 | 26.848 | 0.9924 | True |
| mac | b9 | b3-torque | G1+6 | 87.646 | 130.383 | 1.4876 | 27.000 | 26.843 | 0.9942 | True |
| mac | b9 | b3-torque | G21 | 87.269 | 130.320 | 1.4933 | 27.522 | 27.531 | 1.0003 | True |
| mac | b9 | b3-torque | G21+6 | 87.495 | 130.409 | 1.4905 | 27.249 | 27.175 | 0.9973 | True |
| mac | b9 | Air-pressure | G1 | 76.932 | 120.810 | 1.5703 | 17.192 | 17.160 | 0.9981 | True |
| mac | b9 | Air-pressure | G1+6 | 76.439 | 121.891 | 1.5946 | 17.469 | 17.418 | 0.9971 | True |
| mac | b9 | Air-pressure | G21 | 32.964 | 74.832 | 2.2701 | 8.878 | 10.967 | 1.2352 | True |
| mac | b9 | Air-pressure | G21+6 | 33.519 | 77.069 | 2.2992 | 9.022 | 11.179 | 1.2391 | True |
| mac | b9 | Air-sensor | G1 | 131.940 | 156.460 | 1.1858 | 27.428 | 23.390 | 0.8528 | True |
| mac | b9 | Air-sensor | G1+6 | 137.705 | 163.210 | 1.1852 | 30.947 | 27.036 | 0.8736 | True |
| mac | b9 | Air-sensor | G21 | 99.348 | 163.731 | 1.6481 | 30.258 | 29.357 | 0.9702 | True |
| mac | b9 | Air-sensor | G21+6 | 99.205 | 163.858 | 1.6517 | 29.499 | 29.357 | 0.9952 | True |
| mac | b9 | Basel-temp | G1 | 79.062 | 104.263 | 1.3187 | 23.379 | 23.288 | 0.9961 | True |
| mac | b9 | Basel-temp | G1+6 | 79.455 | 104.308 | 1.3128 | 24.040 | 23.899 | 0.9941 | True |
| mac | b9 | Basel-temp | G21 | 79.311 | 104.681 | 1.3199 | 24.594 | 24.425 | 0.9932 | True |
| mac | b9 | Basel-temp | G21+6 | 79.308 | 104.741 | 1.3207 | 24.598 | 24.513 | 0.9965 | True |
| mac | b9 | Basel-wind | G1 | 82.579 | 107.880 | 1.3064 | 25.352 | 25.437 | 1.0034 | True |
| mac | b9 | Basel-wind | G1+6 | 82.582 | 108.455 | 1.3133 | 26.183 | 26.242 | 1.0023 | True |
| mac | b9 | Basel-wind | G21 | 82.687 | 108.464 | 1.3117 | 26.866 | 26.824 | 0.9984 | True |
| mac | b9 | Basel-wind | G21+6 | 82.821 | 108.730 | 1.3128 | 26.974 | 26.788 | 0.9931 | True |
| mac | b9 | Bird-migration | G1 | 89.721 | 121.675 | 1.3561 | 27.247 | 27.226 | 0.9992 | True |
| mac | b9 | Bird-migration | G1+6 | 89.822 | 122.713 | 1.3662 | 27.983 | 27.861 | 0.9956 | True |
| mac | b9 | Bird-migration | G21 | 89.176 | 122.602 | 1.3748 | 28.783 | 28.490 | 0.9898 | True |
| mac | b9 | Bird-migration | G21+6 | 89.938 | 122.790 | 1.3653 | 28.769 | 28.639 | 0.9955 | True |
| mac | b9 | Bitcoin-price | G1 | 87.402 | 119.428 | 1.3664 | 22.366 | 22.687 | 1.0143 | True |
| mac | b9 | Bitcoin-price | G1+6 | 90.219 | 122.428 | 1.3570 | 26.832 | 26.866 | 1.0013 | True |
| mac | b9 | Bitcoin-price | G21 | 90.553 | 123.042 | 1.3588 | 29.420 | 29.214 | 0.9930 | True |
| mac | b9 | Bitcoin-price | G21+6 | 90.555 | 123.754 | 1.3666 | 29.764 | 29.609 | 0.9948 | True |
| mac | b9 | City-lat | G1 | 110.577 | 165.326 | 1.4951 | 27.945 | 28.174 | 1.0082 | True |
| mac | b9 | City-lat | G1+6 | 111.821 | 167.665 | 1.4994 | 30.155 | 29.969 | 0.9938 | True |
| mac | b9 | City-lat | G21 | 105.650 | 107.122 | 1.0139 | 21.583 | 22.108 | 1.0243 | True |
| mac | b9 | City-lat | G21+6 | 106.140 | 108.576 | 1.0229 | 22.024 | 22.622 | 1.0272 | True |
| mac | b9 | City-lon | G1 | 159.485 | 192.945 | 1.2098 | 28.240 | 28.285 | 1.0016 | True |
| mac | b9 | City-lon | G1+6 | 161.528 | 194.855 | 1.2063 | 30.041 | 30.231 | 1.0063 | True |
| mac | b9 | City-lon | G21 | 161.607 | 195.319 | 1.2086 | 23.797 | 24.096 | 1.0125 | True |
| mac | b9 | City-lon | G21+6 | 161.872 | 195.941 | 1.2105 | 24.241 | 24.511 | 1.0111 | True |
| mac | b9 | City-temp | G1 | 121.569 | 194.601 | 1.6007 | 37.724 | 37.352 | 0.9901 | True |
| mac | b9 | City-temp | G1+6 | 122.827 | 196.901 | 1.6031 | 38.812 | 38.822 | 1.0003 | True |
| mac | b9 | City-temp | G21 | 122.181 | 190.690 | 1.5607 | 28.272 | 28.976 | 1.0249 | True |
| mac | b9 | City-temp | G21+6 | 122.688 | 192.356 | 1.5678 | 28.645 | 29.240 | 1.0207 | True |
| mac | b9 | Dew-point-temp | G1 | 118.984 | 188.030 | 1.5803 | 28.838 | 28.511 | 0.9887 | True |
| mac | b9 | Dew-point-temp | G1+6 | 119.642 | 189.486 | 1.5838 | 29.576 | 29.561 | 0.9995 | True |
| mac | b9 | Dew-point-temp | G21 | 117.149 | 123.885 | 1.0575 | 22.209 | 22.470 | 1.0118 | True |
| mac | b9 | Dew-point-temp | G21+6 | 115.832 | 120.811 | 1.0430 | 22.482 | 22.550 | 1.0030 | True |
| mac | b9 | Food-price | G1 | 95.817 | 133.002 | 1.3881 | 28.026 | 28.194 | 1.0060 | True |
| mac | b9 | Food-price | G1+6 | 95.936 | 133.625 | 1.3929 | 29.023 | 29.052 | 1.0010 | True |
| mac | b9 | Food-price | G21 | 97.049 | 133.855 | 1.3793 | 26.157 | 26.118 | 0.9985 | True |
| mac | b9 | Food-price | G21+6 | 95.531 | 134.192 | 1.4047 | 26.289 | 26.384 | 1.0036 | True |
| mac | b9 | IR-bio-temp | G1 | 104.711 | 177.306 | 1.6933 | 27.804 | 27.596 | 0.9925 | True |
| mac | b9 | IR-bio-temp | G1+6 | 107.128 | 179.248 | 1.6732 | 28.668 | 28.795 | 1.0045 | True |
| mac | b9 | IR-bio-temp | G21 | 124.743 | 182.351 | 1.4618 | 18.292 | 18.287 | 0.9997 | True |
| mac | b9 | IR-bio-temp | G21+6 | 122.719 | 183.570 | 1.4959 | 18.456 | 18.543 | 1.0047 | True |
| mac | b9 | PM10-dust | G1 | 124.097 | 193.051 | 1.5556 | 41.560 | 41.718 | 1.0038 | True |
| mac | b9 | PM10-dust | G1+6 | 124.744 | 193.818 | 1.5537 | 43.766 | 43.802 | 1.0008 | True |
| mac | b9 | PM10-dust | G21 | 124.917 | 194.001 | 1.5530 | 31.428 | 31.645 | 1.0069 | True |
| mac | b9 | PM10-dust | G21+6 | 124.710 | 194.102 | 1.5564 | 31.941 | 32.245 | 1.0095 | True |
| mac | b9 | POI-lon | G1 | 192.990 | 192.141 | 0.9956 | 24.223 | 24.387 | 1.0067 | True |
| mac | b9 | POI-lon | G1+6 | 192.834 | 193.238 | 1.0021 | 25.015 | 25.020 | 1.0002 | True |
| mac | b9 | POI-lon | G21 | 192.959 | 193.006 | 1.0002 | 25.602 | 25.578 | 0.9991 | True |
| mac | b9 | POI-lon | G21+6 | 193.254 | 193.006 | 0.9987 | 25.612 | 25.570 | 0.9984 | True |
| mac | b9 | SSD-bench | G1 | 91.637 | 124.564 | 1.3593 | 28.582 | 28.677 | 1.0033 | True |
| mac | b9 | SSD-bench | G1+6 | 94.883 | 132.007 | 1.3913 | 34.882 | 34.877 | 0.9998 | True |
| mac | b9 | SSD-bench | G21 | 95.903 | 133.904 | 1.3963 | 29.923 | 29.341 | 0.9806 | True |
| mac | b9 | SSD-bench | G21+6 | 96.422 | 135.256 | 1.4028 | 30.201 | 30.646 | 1.0147 | True |
| mac | b9 | Stocks-DE | G1 | 120.123 | 191.636 | 1.5953 | 32.669 | 32.843 | 1.0053 | True |
| mac | b9 | Stocks-DE | G1+6 | 123.042 | 192.465 | 1.5642 | 34.201 | 34.075 | 0.9963 | True |
| mac | b9 | Stocks-DE | G21 | 123.733 | 193.116 | 1.5608 | 25.719 | 26.287 | 1.0221 | True |
| mac | b9 | Stocks-DE | G21+6 | 122.065 | 193.116 | 1.5821 | 25.953 | 26.568 | 1.0237 | True |
| mac | b9 | Stocks-UK | G1 | 120.201 | 190.935 | 1.5885 | 32.588 | 32.746 | 1.0049 | True |
| mac | b9 | Stocks-UK | G1+6 | 119.912 | 189.847 | 1.5832 | 26.977 | 26.971 | 0.9998 | True |
| mac | b9 | Stocks-UK | G21 | 120.454 | 192.513 | 1.5982 | 25.646 | 26.435 | 1.0308 | True |
| mac | b9 | Stocks-UK | G21+6 | 121.410 | 188.404 | 1.5518 | 20.611 | 21.061 | 1.0218 | True |
| mac | b9 | Wind-Speed | G1 | 124.200 | 192.426 | 1.5493 | 45.490 | 45.051 | 0.9903 | True |
| mac | b9 | Wind-Speed | G1+6 | 125.180 | 194.423 | 1.5531 | 47.279 | 46.930 | 0.9926 | True |
| mac | b9 | Wind-Speed | G21 | 123.522 | 121.287 | 0.9819 | 30.219 | 30.567 | 1.0115 | True |
| mac | b9 | Wind-Speed | G21+6 | 123.831 | 121.059 | 0.9776 | 30.474 | 30.878 | 1.0133 | True |
| mac | b9 | Blockchain-tr | G1 | 111.290 | 164.914 | 1.4818 | 28.680 | 29.023 | 1.0119 | True |
| mac | b9 | Blockchain-tr | G1+6 | 112.855 | 165.676 | 1.4680 | 30.082 | 29.880 | 0.9933 | True |
| mac | b9 | Blockchain-tr | G21 | 112.876 | 165.767 | 1.4686 | 23.673 | 23.848 | 1.0074 | True |
| mac | b9 | Blockchain-tr | G21+6 | 112.892 | 165.698 | 1.4678 | 23.898 | 24.087 | 1.0079 | True |
| mac | b9 | POI-lat | G1 | 59.348 | 67.841 | 1.1431 | 21.925 | 21.853 | 0.9967 | True |
| mac | b9 | POI-lat | G1+6 | 59.043 | 68.005 | 1.1518 | 22.608 | 22.628 | 1.0009 | True |
| mac | b9 | POI-lat | G21 | 59.332 | 68.011 | 1.1463 | 23.147 | 23.182 | 1.0015 | True |
| mac | b9 | POI-lat | G21+6 | 59.155 | 68.024 | 1.1499 | 23.299 | 23.360 | 1.0026 | True |
| mac | b9 | Stocks-USA | G1 | 120.351 | 192.420 | 1.5988 | 33.940 | 33.860 | 0.9976 | True |
| mac | b9 | Stocks-USA | G1+6 | 123.079 | 194.571 | 1.5809 | 35.277 | 35.313 | 1.0010 | True |
| mac | b9 | Stocks-USA | G21 | 124.303 | 195.047 | 1.5691 | 26.499 | 26.951 | 1.0171 | True |
| mac | b9 | Stocks-USA | G21+6 | 122.252 | 195.254 | 1.5971 | 26.839 | 27.453 | 1.0229 | True |
| mac | b9 | electric_vehicle_charging | G1 | 103.270 | 172.265 | 1.6681 | 22.409 | 22.323 | 0.9962 | True |
| mac | b9 | electric_vehicle_charging | G1+6 | 117.747 | 180.672 | 1.5344 | 30.735 | 30.969 | 1.0076 | True |
| mac | b9 | electric_vehicle_charging | G21 | 112.697 | 116.567 | 1.0343 | 22.153 | 21.844 | 0.9861 | True |
| mac | b9 | electric_vehicle_charging | G21+6 | 115.740 | 124.018 | 1.0715 | 24.164 | 24.250 | 1.0036 | True |
| pi | b9 | cx | G1 | 16.041 | 25.947 | 1.6175 | 3.826 | 3.827 | 1.0002 | True |
| pi | b9 | cx | G1+6 | 7.342 | 12.900 | 1.7569 | 0.987 | 1.036 | 1.0490 | True |
| pi | b9 | cx | G21 | 7.546 | 13.629 | 1.8060 | 2.029 | 2.249 | 1.1085 | True |
| pi | b9 | cx | G21+6 | 7.505 | 13.482 | 1.7965 | 0.825 | 0.896 | 1.0859 | True |
| pi | b9 | ims | G1 | 17.878 | 25.762 | 1.4410 | 2.928 | 2.932 | 1.0016 | True |
| pi | b9 | ims | G1+6 | 17.858 | 25.738 | 1.4412 | 2.958 | 2.959 | 1.0002 | True |
| pi | b9 | ims | G21 | 6.853 | 12.932 | 1.8872 | 1.726 | 1.902 | 1.1026 | True |
| pi | b9 | ims | G21+6 | 6.848 | 12.941 | 1.8897 | 1.672 | 1.874 | 1.1207 | True |
| pi | b9 | sleep | G1 | 9.571 | 15.220 | 1.5903 | 1.610 | 1.606 | 0.9971 | True |
| pi | b9 | sleep | G1+6 | 9.592 | 15.241 | 1.5890 | 1.631 | 1.625 | 0.9967 | True |
| pi | b9 | sleep | G21 | 8.406 | 11.091 | 1.3195 | 1.003 | 1.004 | 1.0011 | True |
| pi | b9 | sleep | G21+6 | 8.405 | 11.091 | 1.3196 | 0.995 | 0.995 | 1.0002 | True |
| pi | b9 | ecg | G1 | 14.768 | 22.312 | 1.5109 | 1.963 | 1.960 | 0.9987 | True |
| pi | b9 | ecg | G1+6 | 14.760 | 22.312 | 1.5116 | 1.960 | 1.959 | 0.9992 | True |
| pi | b9 | ecg | G21 | 12.594 | 19.382 | 1.5389 | 1.306 | 1.361 | 1.0426 | True |
| pi | b9 | ecg | G21+6 | 12.591 | 19.343 | 1.5362 | 1.293 | 1.347 | 1.0418 | True |
| pi | b9 | pad-c-b6 | G1 | 17.212 | 25.453 | 1.4787 | 3.773 | 3.775 | 1.0007 | True |
| pi | b9 | pad-c-b6 | G1+6 | 9.354 | 16.111 | 1.7224 | 0.916 | 0.960 | 1.0477 | True |
| pi | b9 | pad-c-b6 | G21 | 9.414 | 15.274 | 1.6225 | 2.147 | 2.248 | 1.0471 | True |
| pi | b9 | pad-c-b6 | G21+6 | 9.391 | 15.272 | 1.6262 | 0.791 | 0.835 | 1.0569 | True |
| pi | b9 | pad-p-b6 | G1 | 10.638 | 16.303 | 1.5324 | 1.979 | 1.984 | 1.0029 | True |
| pi | b9 | pad-p-b6 | G1+6 | 10.633 | 16.325 | 1.5354 | 1.988 | 1.991 | 1.0017 | True |
| pi | b9 | pad-p-b6 | G21 | 7.691 | 11.410 | 1.4836 | 1.213 | 1.248 | 1.0295 | True |
| pi | b9 | pad-p-b6 | G21+6 | 7.701 | 11.406 | 1.4810 | 1.199 | 1.233 | 1.0283 | True |
| pi | b9 | b3-force | G1 | 9.631 | 15.687 | 1.6287 | 1.659 | 1.653 | 0.9965 | True |
| pi | b9 | b3-force | G1+6 | 9.635 | 15.709 | 1.6303 | 1.666 | 1.660 | 0.9963 | True |
| pi | b9 | b3-force | G21 | 9.316 | 13.058 | 1.4017 | 1.087 | 1.105 | 1.0165 | True |
| pi | b9 | b3-force | G21+6 | 9.298 | 13.070 | 1.4057 | 1.077 | 1.091 | 1.0135 | True |
| pi | b9 | b3-speed | G1 | 14.462 | 29.243 | 2.0221 | 3.442 | 3.444 | 1.0007 | True |
| pi | b9 | b3-speed | G1+6 | 14.452 | 29.213 | 2.0214 | 3.467 | 3.477 | 1.0028 | True |
| pi | b9 | b3-speed | G21 | 14.452 | 29.168 | 2.0182 | 3.568 | 3.552 | 0.9954 | True |
| pi | b9 | b3-speed | G21+6 | 14.457 | 29.195 | 2.0194 | 3.477 | 3.478 | 1.0004 | True |
| pi | b9 | b3-torque | G1 | 14.342 | 24.044 | 1.6765 | 2.786 | 2.784 | 0.9993 | True |
| pi | b9 | b3-torque | G1+6 | 14.294 | 23.990 | 1.6783 | 2.967 | 2.965 | 0.9994 | True |
| pi | b9 | b3-torque | G21 | 14.315 | 23.989 | 1.6758 | 3.036 | 3.037 | 1.0003 | True |
| pi | b9 | b3-torque | G21+6 | 14.309 | 24.018 | 1.6785 | 2.830 | 2.833 | 1.0010 | True |

### Blocks

| machine | label | input | attempts and outcome |
|---|---|---|---|
| mac | b9 | cx | attempt 1: complete |
| mac | b9 | ims | attempt 1: complete |
| mac | b9 | sleep | attempt 1: complete |
| mac | b9 | ecg | attempt 1: complete |
| mac | b9 | pad-c-b6 | attempt 1: complete |
| mac | b9 | pad-p-b6 | attempt 1: complete |
| mac | b9 | b3-vibration_1 | attempt 1: complete |
| mac | b9 | b3-phase_current_1 | attempt 1: complete |
| mac | b9 | b3-phase_current_2 | attempt 1: complete |
| mac | b9 | b3-force | attempt 1: complete |
| mac | b9 | b3-speed | attempt 1: complete |
| mac | b9 | b3-torque | attempt 1: complete |
| mac | b9 | Air-pressure | attempt 1: complete |
| mac | b9 | Air-sensor | attempt 1: complete |
| mac | b9 | Basel-temp | attempt 1: complete |
| mac | b9 | Basel-wind | attempt 1: complete |
| mac | b9 | Bird-migration | attempt 1: complete |
| mac | b9 | Bitcoin-price | attempt 1: complete |
| mac | b9 | City-lat | attempt 1: complete |
| mac | b9 | City-lon | attempt 1: complete |
| mac | b9 | City-temp | attempt 1: complete |
| mac | b9 | Dew-point-temp | attempt 1: complete |
| mac | b9 | Food-price | attempt 1: complete |
| mac | b9 | IR-bio-temp | attempt 1: complete |
| mac | b9 | PM10-dust | attempt 1: complete |
| mac | b9 | POI-lon | attempt 1: complete |
| mac | b9 | SSD-bench | attempt 1: complete |
| mac | b9 | Stocks-DE | attempt 1: complete |
| mac | b9 | Stocks-UK | attempt 1: complete |
| mac | b9 | Wind-Speed | attempt 1: complete |
| mac | b9 | Blockchain-tr | attempt 1: complete |
| mac | b9 | POI-lat | attempt 1: complete |
| mac | b9 | Stocks-USA | attempt 1: complete |
| mac | b9 | electric_vehicle_charging | attempt 1: complete |
| pi | b9 | cx | attempt 1: complete |
| pi | b9 | ims | attempt 1: complete |
| pi | b9 | sleep | attempt 1: complete |
| pi | b9 | ecg | attempt 1: complete |
| pi | b9 | pad-c-b6 | attempt 1: complete |
| pi | b9 | pad-p-b6 | attempt 1: complete |
| pi | b9 | b3-vibration_1 | attempt 1: void (temperature 60.1 C); attempt 2: void (temperature 60.7 C); attempt 3: void (temperature 60.1 C); attempt -: not measured (three void attempts) |
| pi | b9 | b3-phase_current_1 | attempt 1: void (temperature 60.1 C); attempt 2: void (temperature 60.1 C); attempt 3: void (temperature 60.1 C); attempt -: not measured (three void attempts) |
| pi | b9 | b3-phase_current_2 | attempt 1: void (temperature 60.1 C); attempt 2: void (temperature 60.1 C); attempt 3: void (temperature 60.1 C); attempt -: not measured (three void attempts) |
| pi | b9 | b3-force | attempt 1: complete |
| pi | b9 | b3-speed | attempt 1: complete |
| pi | b9 | b3-torque | attempt 1: complete |
