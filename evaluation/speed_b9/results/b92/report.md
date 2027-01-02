### H1: Raspberry Pi 3B+, G21+6 decode, at least 1.30 on each of the 12 inputs

| input | samples | baseline M/s | candidate M/s | ratio | H1 |
|---|---:|---:|---:|---:|---|
| cx | 4,194,304 | 7.507 | 13.462 | 1.7932 | holds |
| ims | 4,194,304 | 6.848 | 12.893 | 1.8828 | holds |
| sleep | 4,194,304 | 8.404 | 10.459 | 1.2444 | fails |
| ecg | 4,194,000 | 12.574 | 19.333 | 1.5376 | holds |
| pad-c-b6 | 4,194,304 | 9.385 | 14.444 | 1.5391 | holds |
| pad-p-b6 | 4,194,304 | 7.704 | 10.941 | 1.4202 | holds |
| b3-vibration_1 | 26,744,663 | 5.998 | 10.158 | 1.6937 | holds |
| b3-phase_current_1 | 26,744,663 | 4.602 | 8.305 | 1.8047 | holds |
| b3-phase_current_2 | 26,744,663 | 4.600 | 8.299 | 1.8043 | holds |
| b3-force | 1,664,202 | 9.298 | 12.932 | 1.3908 | holds |
| b3-speed | 1,664,202 | 14.445 | 29.146 | 2.0177 | holds |
| b3-torque | 1,664,202 | 14.292 | 23.949 | 1.6757 | holds |

**H1: fails.**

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
| pi | cx | G1 | encode | 3.829 | 3.833 | 1.0010 | 0.95 |  |
| pi | cx | G1 | decode | 16.038 | 25.909 | 1.6155 | 0.97 |  |
| pi | cx | G1+6 | encode | 0.987 | 1.035 | 1.0479 | 0.95 |  |
| pi | cx | G1+6 | decode | 7.334 | 12.881 | 1.7563 | 0.97 |  |
| pi | cx | G21 | encode | 2.029 | 2.250 | 1.1089 | 0.95 |  |
| pi | cx | G21 | decode | 7.532 | 13.613 | 1.8073 | 0.97 |  |
| pi | cx | G21+6 | encode | 0.825 | 0.896 | 1.0862 | 0.95 |  |
| pi | cx | G21+6 | decode | 7.507 | 13.462 | 1.7932 | 0.97 |  |
| pi | ims | G1 | encode | 2.930 | 2.930 | 1.0000 | 0.95 | within tolerance |
| pi | ims | G1 | decode | 17.864 | 25.707 | 1.4391 | 0.97 |  |
| pi | ims | G1+6 | encode | 2.955 | 2.956 | 1.0001 | 0.95 |  |
| pi | ims | G1+6 | decode | 17.873 | 25.793 | 1.4432 | 0.97 |  |
| pi | ims | G21 | encode | 1.723 | 1.904 | 1.1047 | 0.95 |  |
| pi | ims | G21 | decode | 6.850 | 12.901 | 1.8833 | 0.97 |  |
| pi | ims | G21+6 | encode | 1.670 | 1.859 | 1.1131 | 0.95 |  |
| pi | ims | G21+6 | decode | 6.848 | 12.893 | 1.8828 | 0.97 |  |
| pi | sleep | G1 | encode | 1.612 | 1.606 | 0.9968 | 0.95 | within tolerance |
| pi | sleep | G1 | decode | 9.576 | 15.180 | 1.5853 | 0.97 |  |
| pi | sleep | G1+6 | encode | 1.631 | 1.633 | 1.0015 | 0.95 |  |
| pi | sleep | G1+6 | decode | 9.585 | 15.190 | 1.5847 | 0.97 |  |
| pi | sleep | G21 | encode | 1.002 | 1.005 | 1.0033 | 0.95 |  |
| pi | sleep | G21 | decode | 8.404 | 10.464 | 1.2451 | 0.97 |  |
| pi | sleep | G21+6 | encode | 0.994 | 0.997 | 1.0027 | 0.95 |  |
| pi | sleep | G21+6 | decode | 8.404 | 10.459 | 1.2444 | 0.97 |  |
| pi | ecg | G1 | encode | 1.961 | 1.961 | 1.0001 | 0.95 |  |
| pi | ecg | G1 | decode | 14.736 | 22.200 | 1.5065 | 0.97 |  |
| pi | ecg | G1+6 | encode | 1.959 | 1.958 | 0.9991 | 0.95 | within tolerance |
| pi | ecg | G1+6 | decode | 14.735 | 22.197 | 1.5064 | 0.97 |  |
| pi | ecg | G21 | encode | 1.306 | 1.360 | 1.0413 | 0.95 |  |
| pi | ecg | G21 | decode | 12.570 | 19.343 | 1.5388 | 0.97 |  |
| pi | ecg | G21+6 | encode | 1.294 | 1.348 | 1.0416 | 0.95 |  |
| pi | ecg | G21+6 | decode | 12.574 | 19.333 | 1.5376 | 0.97 |  |
| pi | pad-c-b6 | G1 | encode | 3.772 | 3.777 | 1.0015 | 0.95 |  |
| pi | pad-c-b6 | G1 | decode | 17.186 | 25.431 | 1.4797 | 0.97 |  |
| pi | pad-c-b6 | G1+6 | encode | 0.916 | 0.961 | 1.0486 | 0.95 |  |
| pi | pad-c-b6 | G1+6 | decode | 9.351 | 16.087 | 1.7203 | 0.97 |  |
| pi | pad-c-b6 | G21 | encode | 2.145 | 2.244 | 1.0465 | 0.95 |  |
| pi | pad-c-b6 | G21 | decode | 9.412 | 14.467 | 1.5371 | 0.97 |  |
| pi | pad-c-b6 | G21+6 | encode | 0.792 | 0.835 | 1.0536 | 0.95 |  |
| pi | pad-c-b6 | G21+6 | decode | 9.385 | 14.444 | 1.5391 | 0.97 |  |
| pi | pad-p-b6 | G1 | encode | 1.980 | 1.981 | 1.0005 | 0.95 |  |
| pi | pad-p-b6 | G1 | decode | 10.603 | 16.293 | 1.5366 | 0.97 |  |
| pi | pad-p-b6 | G1+6 | encode | 1.987 | 1.986 | 0.9994 | 0.95 | within tolerance |
| pi | pad-p-b6 | G1+6 | decode | 10.615 | 16.280 | 1.5337 | 0.97 |  |
| pi | pad-p-b6 | G21 | encode | 1.212 | 1.246 | 1.0279 | 0.95 |  |
| pi | pad-p-b6 | G21 | decode | 7.708 | 10.934 | 1.4186 | 0.97 |  |
| pi | pad-p-b6 | G21+6 | encode | 1.200 | 1.230 | 1.0253 | 0.95 |  |
| pi | pad-p-b6 | G21+6 | decode | 7.704 | 10.941 | 1.4202 | 0.97 |  |
| pi | b3-vibration_1 | G1 | encode | 1.939 | 1.940 | 1.0005 | 0.95 |  |
| pi | b3-vibration_1 | G1 | decode | 10.030 | 16.105 | 1.6057 | 0.97 |  |
| pi | b3-vibration_1 | G1+6 | encode | 1.952 | 1.951 | 0.9996 | 0.95 | within tolerance |
| pi | b3-vibration_1 | G1+6 | decode | 10.037 | 16.135 | 1.6075 | 0.97 |  |
| pi | b3-vibration_1 | G21 | encode | 1.134 | 1.213 | 1.0699 | 0.95 |  |
| pi | b3-vibration_1 | G21 | decode | 6.001 | 10.165 | 1.6939 | 0.97 |  |
| pi | b3-vibration_1 | G21+6 | encode | 1.116 | 1.200 | 1.0750 | 0.95 |  |
| pi | b3-vibration_1 | G21+6 | decode | 5.998 | 10.158 | 1.6937 | 0.97 |  |
| pi | b3-phase_current_1 | G1 | encode | 1.797 | 1.799 | 1.0009 | 0.95 |  |
| pi | b3-phase_current_1 | G1 | decode | 9.693 | 16.154 | 1.6666 | 0.97 |  |
| pi | b3-phase_current_1 | G1+6 | encode | 1.814 | 1.813 | 0.9997 | 0.95 | within tolerance |
| pi | b3-phase_current_1 | G1+6 | decode | 9.689 | 16.164 | 1.6682 | 0.97 |  |
| pi | b3-phase_current_1 | G21 | encode | 1.021 | 1.109 | 1.0859 | 0.95 |  |
| pi | b3-phase_current_1 | G21 | decode | 4.599 | 8.303 | 1.8052 | 0.97 |  |
| pi | b3-phase_current_1 | G21+6 | encode | 1.012 | 1.097 | 1.0848 | 0.95 |  |
| pi | b3-phase_current_1 | G21+6 | decode | 4.602 | 8.305 | 1.8047 | 0.97 |  |
| pi | b3-phase_current_2 | G1 | encode | 1.794 | 1.794 | 1.0003 | 0.95 |  |
| pi | b3-phase_current_2 | G1 | decode | 9.663 | 16.073 | 1.6633 | 0.97 |  |
| pi | b3-phase_current_2 | G1+6 | encode | 1.811 | 1.811 | 1.0000 | 0.95 | within tolerance |
| pi | b3-phase_current_2 | G1+6 | decode | 9.658 | 16.093 | 1.6664 | 0.97 |  |
| pi | b3-phase_current_2 | G21 | encode | 1.020 | 1.107 | 1.0862 | 0.95 |  |
| pi | b3-phase_current_2 | G21 | decode | 4.599 | 8.300 | 1.8049 | 0.97 |  |
| pi | b3-phase_current_2 | G21+6 | encode | 1.010 | 1.096 | 1.0856 | 0.95 |  |
| pi | b3-phase_current_2 | G21+6 | decode | 4.600 | 8.299 | 1.8043 | 0.97 |  |
| pi | b3-force | G1 | encode | 1.659 | 1.663 | 1.0020 | 0.95 |  |
| pi | b3-force | G1 | decode | 9.621 | 15.650 | 1.6266 | 0.97 |  |
| pi | b3-force | G1+6 | encode | 1.665 | 1.667 | 1.0008 | 0.95 |  |
| pi | b3-force | G1+6 | decode | 9.635 | 15.644 | 1.6237 | 0.97 |  |
| pi | b3-force | G21 | encode | 1.087 | 1.111 | 1.0215 | 0.95 |  |
| pi | b3-force | G21 | decode | 9.294 | 12.920 | 1.3901 | 0.97 |  |
| pi | b3-force | G21+6 | encode | 1.078 | 1.099 | 1.0197 | 0.95 |  |
| pi | b3-force | G21+6 | decode | 9.298 | 12.932 | 1.3908 | 0.97 |  |
| pi | b3-speed | G1 | encode | 3.440 | 3.444 | 1.0012 | 0.95 |  |
| pi | b3-speed | G1 | decode | 14.463 | 29.143 | 2.0150 | 0.97 |  |
| pi | b3-speed | G1+6 | encode | 3.472 | 3.472 | 0.9999 | 0.95 | within tolerance |
| pi | b3-speed | G1+6 | decode | 14.443 | 29.132 | 2.0170 | 0.97 |  |
| pi | b3-speed | G21 | encode | 3.557 | 3.565 | 1.0021 | 0.95 |  |
| pi | b3-speed | G21 | decode | 14.452 | 29.184 | 2.0194 | 0.97 |  |
| pi | b3-speed | G21+6 | encode | 3.475 | 3.475 | 1.0000 | 0.95 |  |
| pi | b3-speed | G21+6 | decode | 14.445 | 29.146 | 2.0177 | 0.97 |  |
| pi | b3-torque | G1 | encode | 2.789 | 2.774 | 0.9944 | 0.95 | within tolerance |
| pi | b3-torque | G1 | decode | 14.304 | 23.942 | 1.6738 | 0.97 |  |
| pi | b3-torque | G1+6 | encode | 2.966 | 2.965 | 0.9995 | 0.95 | within tolerance |
| pi | b3-torque | G1+6 | decode | 14.307 | 23.946 | 1.6737 | 0.97 |  |
| pi | b3-torque | G21 | encode | 3.033 | 3.029 | 0.9989 | 0.95 | within tolerance |
| pi | b3-torque | G21 | decode | 14.295 | 23.942 | 1.6748 | 0.97 |  |
| pi | b3-torque | G21+6 | encode | 2.830 | 2.829 | 0.9998 | 0.95 | within tolerance |
| pi | b3-torque | G21+6 | decode | 14.292 | 23.949 | 1.6757 | 0.97 |  |

**H2: not demonstrated** (96 comparisons measured, 96 not measured, 0 below their bound, 12 below 1.00).

### Aggregates over the 12 inputs (sample-weighted harmonic mean, no criterion)

| machine | config | op | baseline M/s | candidate M/s | ratio |
|---|---|---|---:|---:|---:|

### Diagnostics (decide nothing): pair ratios on the other side of a bound from the block ratio

| machine | label | input | config | op | ratio | pair ratios | median-run ratio | spread A | spread B |
|---|---|---|---|---|---:|---|---:|---:|---:|

### Every ratio (reported-only rows included)

| machine | label | input | config | decode A | decode B | decode ratio | encode A | encode B | encode ratio | bytes equal |
|---|---|---|---|---:|---:|---:|---:|---:|---:|---|
| pi | b92 | cx | G1 | 16.038 | 25.909 | 1.6155 | 3.829 | 3.833 | 1.0010 | True |
| pi | b92 | cx | G1+6 | 7.334 | 12.881 | 1.7563 | 0.987 | 1.035 | 1.0479 | True |
| pi | b92 | cx | G21 | 7.532 | 13.613 | 1.8073 | 2.029 | 2.250 | 1.1089 | True |
| pi | b92 | cx | G21+6 | 7.507 | 13.462 | 1.7932 | 0.825 | 0.896 | 1.0862 | True |
| pi | b92 | ims | G1 | 17.864 | 25.707 | 1.4391 | 2.930 | 2.930 | 1.0000 | True |
| pi | b92 | ims | G1+6 | 17.873 | 25.793 | 1.4432 | 2.955 | 2.956 | 1.0001 | True |
| pi | b92 | ims | G21 | 6.850 | 12.901 | 1.8833 | 1.723 | 1.904 | 1.1047 | True |
| pi | b92 | ims | G21+6 | 6.848 | 12.893 | 1.8828 | 1.670 | 1.859 | 1.1131 | True |
| pi | b92 | sleep | G1 | 9.576 | 15.180 | 1.5853 | 1.612 | 1.606 | 0.9968 | True |
| pi | b92 | sleep | G1+6 | 9.585 | 15.190 | 1.5847 | 1.631 | 1.633 | 1.0015 | True |
| pi | b92 | sleep | G21 | 8.404 | 10.464 | 1.2451 | 1.002 | 1.005 | 1.0033 | True |
| pi | b92 | sleep | G21+6 | 8.404 | 10.459 | 1.2444 | 0.994 | 0.997 | 1.0027 | True |
| pi | b92 | ecg | G1 | 14.736 | 22.200 | 1.5065 | 1.961 | 1.961 | 1.0001 | True |
| pi | b92 | ecg | G1+6 | 14.735 | 22.197 | 1.5064 | 1.959 | 1.958 | 0.9991 | True |
| pi | b92 | ecg | G21 | 12.570 | 19.343 | 1.5388 | 1.306 | 1.360 | 1.0413 | True |
| pi | b92 | ecg | G21+6 | 12.574 | 19.333 | 1.5376 | 1.294 | 1.348 | 1.0416 | True |
| pi | b92 | pad-c-b6 | G1 | 17.186 | 25.431 | 1.4797 | 3.772 | 3.777 | 1.0015 | True |
| pi | b92 | pad-c-b6 | G1+6 | 9.351 | 16.087 | 1.7203 | 0.916 | 0.961 | 1.0486 | True |
| pi | b92 | pad-c-b6 | G21 | 9.412 | 14.467 | 1.5371 | 2.145 | 2.244 | 1.0465 | True |
| pi | b92 | pad-c-b6 | G21+6 | 9.385 | 14.444 | 1.5391 | 0.792 | 0.835 | 1.0536 | True |
| pi | b92 | pad-p-b6 | G1 | 10.603 | 16.293 | 1.5366 | 1.980 | 1.981 | 1.0005 | True |
| pi | b92 | pad-p-b6 | G1+6 | 10.615 | 16.280 | 1.5337 | 1.987 | 1.986 | 0.9994 | True |
| pi | b92 | pad-p-b6 | G21 | 7.708 | 10.934 | 1.4186 | 1.212 | 1.246 | 1.0279 | True |
| pi | b92 | pad-p-b6 | G21+6 | 7.704 | 10.941 | 1.4202 | 1.200 | 1.230 | 1.0253 | True |
| pi | b92 | b3-vibration_1 | G1 | 10.030 | 16.105 | 1.6057 | 1.939 | 1.940 | 1.0005 | True |
| pi | b92 | b3-vibration_1 | G1+6 | 10.037 | 16.135 | 1.6075 | 1.952 | 1.951 | 0.9996 | True |
| pi | b92 | b3-vibration_1 | G21 | 6.001 | 10.165 | 1.6939 | 1.134 | 1.213 | 1.0699 | True |
| pi | b92 | b3-vibration_1 | G21+6 | 5.998 | 10.158 | 1.6937 | 1.116 | 1.200 | 1.0750 | True |
| pi | b92 | b3-phase_current_1.part1 | G1 | 9.728 | 16.223 | 1.6676 | 1.798 | 1.800 | 1.0016 | True |
| pi | b92 | b3-phase_current_1.part1 | G1+6 | 9.714 | 16.198 | 1.6676 | 1.815 | 1.814 | 0.9995 | True |
| pi | b92 | b3-phase_current_1.part1 | G21 | 4.604 | 8.309 | 1.8046 | 1.022 | 1.110 | 1.0860 | True |
| pi | b92 | b3-phase_current_1.part1 | G21+6 | 4.607 | 8.310 | 1.8038 | 1.012 | 1.098 | 1.0854 | True |
| pi | b92 | b3-phase_current_1.part2 | G1 | 9.659 | 16.125 | 1.6695 | 1.795 | 1.795 | 1.0002 | True |
| pi | b92 | b3-phase_current_1.part2 | G1+6 | 9.662 | 16.134 | 1.6699 | 1.810 | 1.809 | 0.9996 | True |
| pi | b92 | b3-phase_current_1.part2 | G21 | 4.598 | 8.294 | 1.8040 | 1.020 | 1.108 | 1.0859 | True |
| pi | b92 | b3-phase_current_1.part2 | G21+6 | 4.600 | 8.304 | 1.8053 | 1.011 | 1.097 | 1.0845 | True |
| pi | b92 | b3-phase_current_1.part3 | G1 | 9.692 | 16.114 | 1.6627 | 1.799 | 1.801 | 1.0010 | True |
| pi | b92 | b3-phase_current_1.part3 | G1+6 | 9.693 | 16.160 | 1.6671 | 1.816 | 1.816 | 1.0001 | True |
| pi | b92 | b3-phase_current_1.part3 | G21 | 4.596 | 8.305 | 1.8069 | 1.021 | 1.109 | 1.0859 | True |
| pi | b92 | b3-phase_current_1.part3 | G21+6 | 4.598 | 8.301 | 1.8051 | 1.012 | 1.097 | 1.0845 | True |
| pi | b92 | b3-phase_current_2.part1 | G1 | 9.699 | 16.136 | 1.6636 | 1.796 | 1.796 | 0.9999 | True |
| pi | b92 | b3-phase_current_2.part1 | G1+6 | 9.671 | 16.131 | 1.6680 | 1.811 | 1.810 | 0.9999 | True |
| pi | b92 | b3-phase_current_2.part1 | G21 | 4.604 | 8.311 | 1.8052 | 1.020 | 1.108 | 1.0856 | True |
| pi | b92 | b3-phase_current_2.part1 | G21+6 | 4.605 | 8.306 | 1.8038 | 1.010 | 1.097 | 1.0854 | True |
| pi | b92 | b3-phase_current_2.part2 | G1 | 9.639 | 16.066 | 1.6667 | 1.791 | 1.793 | 1.0011 | True |
| pi | b92 | b3-phase_current_2.part2 | G1+6 | 9.652 | 16.099 | 1.6680 | 1.811 | 1.810 | 0.9998 | True |
| pi | b92 | b3-phase_current_2.part2 | G21 | 4.597 | 8.301 | 1.8058 | 1.019 | 1.107 | 1.0865 | True |
| pi | b92 | b3-phase_current_2.part2 | G21+6 | 4.597 | 8.300 | 1.8056 | 1.010 | 1.097 | 1.0860 | True |
| pi | b92 | b3-phase_current_2.part3 | G1 | 9.651 | 16.017 | 1.6595 | 1.794 | 1.793 | 0.9998 | True |
| pi | b92 | b3-phase_current_2.part3 | G1+6 | 9.651 | 16.050 | 1.6631 | 1.811 | 1.812 | 1.0002 | True |
| pi | b92 | b3-phase_current_2.part3 | G21 | 4.596 | 8.290 | 1.8038 | 1.020 | 1.108 | 1.0865 | True |
| pi | b92 | b3-phase_current_2.part3 | G21+6 | 4.597 | 8.291 | 1.8034 | 1.010 | 1.096 | 1.0854 | True |
| pi | b92 | b3-force | G1 | 9.621 | 15.650 | 1.6266 | 1.659 | 1.663 | 1.0020 | True |
| pi | b92 | b3-force | G1+6 | 9.635 | 15.644 | 1.6237 | 1.665 | 1.667 | 1.0008 | True |
| pi | b92 | b3-force | G21 | 9.294 | 12.920 | 1.3901 | 1.087 | 1.111 | 1.0215 | True |
| pi | b92 | b3-force | G21+6 | 9.298 | 12.932 | 1.3908 | 1.078 | 1.099 | 1.0197 | True |
| pi | b92 | b3-speed | G1 | 14.463 | 29.143 | 2.0150 | 3.440 | 3.444 | 1.0012 | True |
| pi | b92 | b3-speed | G1+6 | 14.443 | 29.132 | 2.0170 | 3.472 | 3.472 | 0.9999 | True |
| pi | b92 | b3-speed | G21 | 14.452 | 29.184 | 2.0194 | 3.557 | 3.565 | 1.0021 | True |
| pi | b92 | b3-speed | G21+6 | 14.445 | 29.146 | 2.0177 | 3.475 | 3.475 | 1.0000 | True |
| pi | b92 | b3-torque | G1 | 14.304 | 23.942 | 1.6738 | 2.789 | 2.774 | 0.9944 | True |
| pi | b92 | b3-torque | G1+6 | 14.307 | 23.946 | 1.6737 | 2.966 | 2.965 | 0.9995 | True |
| pi | b92 | b3-torque | G21 | 14.295 | 23.942 | 1.6748 | 3.033 | 3.029 | 0.9989 | True |
| pi | b92 | b3-torque | G21+6 | 14.292 | 23.949 | 1.6757 | 2.830 | 2.829 | 0.9998 | True |

### Blocks

| machine | label | input | attempts and outcome |
|---|---|---|---|
| mac | b92 | cx | attempt 1: set aside (start condition not met within the wait limit); attempt -: not measured (the step overran its budget) |
| mac | b92 | ims | attempt 1: set aside (start condition not met within the wait limit); attempt -: not measured (the step overran its budget) |
| mac | b92 | sleep | attempt 1: set aside (start condition not met within the wait limit); attempt -: not measured (the step overran its budget) |
| mac | b92 | ecg | attempt 1: set aside (start condition not met within the wait limit); attempt -: not measured (the step overran its budget) |
| mac | b92 | pad-c-b6 | attempt -: not measured (the step overran its budget) |
| mac | b92 | pad-p-b6 | attempt -: not measured (the step overran its budget) |
| mac | b92 | b3-vibration_1 | attempt -: not measured (the step overran its budget) |
| mac | b92 | b3-phase_current_1 | attempt -: not measured (the step overran its budget) |
| mac | b92 | b3-phase_current_2 | attempt -: not measured (the step overran its budget) |
| mac | b92 | b3-force | attempt -: not measured (the step overran its budget) |
| mac | b92 | b3-speed | attempt -: not measured (the step overran its budget) |
| mac | b92 | b3-torque | attempt -: not measured (the step overran its budget) |
| pi | b92 | cx | attempt 1: complete |
| pi | b92 | ims | attempt 1: complete |
| pi | b92 | sleep | attempt 1: complete |
| pi | b92 | ecg | attempt 1: complete |
| pi | b92 | pad-c-b6 | attempt 1: complete |
| pi | b92 | pad-p-b6 | attempt 1: complete |
| pi | b92 | b3-vibration_1 | attempt 1: complete |
| pi | b92 | b3-phase_current_1.part1 | attempt 1: complete |
| pi | b92 | b3-phase_current_1.part2 | attempt 1: complete |
| pi | b92 | b3-phase_current_1.part3 | attempt 1: complete |
| pi | b92 | b3-phase_current_2.part1 | attempt 1: complete |
| pi | b92 | b3-phase_current_2.part2 | attempt 1: complete |
| pi | b92 | b3-phase_current_2.part3 | attempt 1: complete |
| pi | b92 | b3-force | attempt 1: complete |
| pi | b92 | b3-speed | attempt 1: complete |
| pi | b92 | b3-torque | attempt 1: complete |
