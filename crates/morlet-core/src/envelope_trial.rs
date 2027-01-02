//! Development probes for #766 and #767. No candidate can write an archive.
use super::*;
use std::f64::consts::{PI, TAU};
use std::time::Instant;

fn kernel(filtered: bool) -> Vec<f64> {
    let boxcar = vec![1. / SMOOTH as f64; SMOOTH];
    if !filtered {
        return boxcar;
    }
    // Windowed sinc, cutoff 0.04 cycles/sample. The symmetric FIR adds 80
    // taps of support per side. Evaluate only the retained output phase.
    let mut fir: Vec<_> = (-80..=80)
        .map(|i| {
            let x = PI * i as f64;
            if i == 0 {
                0.08
            } else {
                (0.08 * x).sin() / x * (0.5 + 0.5 * (x / 80.).cos())
            }
        })
        .collect();
    let gain: f64 = fir.iter().sum();
    let mut taps = vec![0.; fir.len() + SMOOTH - 1];
    for (j, h) in fir.drain(..).enumerate() {
        for (i, w) in boxcar.iter().enumerate() {
            taps[j + i] += w * h / gain;
        }
    }
    taps
}

fn smooth(mag: &[f64], taps: &[f64], valid: bool) -> Vec<f64> {
    let radius = taps.len() / 2;
    (0..mag.len())
        .step_by(DECIMATE)
        .map(|i| {
            let lo = i.saturating_sub(radius);
            let hi = (i + radius).min(mag.len());
            let w = &taps[(lo + radius - i)..(hi + radius - i)];
            let acc: f64 = mag[lo..hi].iter().zip(w).rev().map(|(v, t)| v * t).sum();
            if valid {
                acc / w.iter().sum::<f64>()
            } else {
                acc
            }
        })
        .collect()
}

// Interior variation is measured before z-scoring. Missing energy has
// no fraction. Use the same interior for every candidate at a given size.
fn variation(y: &[f64]) -> Option<f64> {
    let inner = &y[11..y.len() - 11];
    let mean = inner.iter().sum::<f64>() / inner.len() as f64;
    (mean > 0.).then(|| {
        (inner.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / inner.len() as f64).sqrt() / mean
    })
}

fn edge(z: &[f64]) -> Option<f64> {
    let sq = |x: &[f64]| x.iter().map(|v| v * v).sum::<f64>();
    let norm = sq(z);
    (norm > 0.).then(|| (sq(&z[..3]) + sq(&z[z.len() - 3..])) / norm)
}

fn wave(n: usize, f: f64, phase: f64) -> Vec<f64> {
    (0..n)
        .map(|i| {
            let t = TAU * i as f64 / 4096.;
            (800. * t).cos() * (1. + 0.5 * (f * t + phase).cos())
        })
        .collect()
}

fn projection(y: &[f64], hz: f64) -> f64 {
    let inner = &y[11..y.len() - 11];
    let mean = inner.iter().sum::<f64>() / inner.len() as f64;
    let (mut a, mut b) = (0., 0.);
    for (i, &v) in inner.iter().enumerate() {
        let (sin, cos) = (TAU * hz * i as f64 / 409.6).sin_cos();
        a += (v - mean) * cos;
        b += (v - mean) * sin;
    }
    2. * a.hypot(b) / inner.len() as f64
}

#[test]
fn baseline_and_boundary_controls() {
    assert_eq!(edge(&[0.; 52]), None);
    assert_eq!(variation(&[0.; 52]), None);
    for n in [512, 2048, 4096, 32768] {
        let x = wave(n, 0., 0.);
        let y = analytic_magnitude(&x);
        let z = zscore(smooth(&y, &kernel(false), false));
        assert_eq!(z, envelope(&x).unwrap());
        assert!(edge(&z).unwrap() > 0.90);
        for filter in [false, true] {
            let flat = smooth(&y, &kernel(filter), true);
            assert!(variation(&flat).unwrap() < 1e-10);
            assert!(flat.iter().all(|v| (v - 2f64.sqrt()).abs() < 1e-10));
        }
    }
}

#[test]
#[ignore = "development measurement, run in release mode"]
fn filter_trial() {
    for filter in [false, true] {
        let taps = kernel(filter);
        for valid in [false, true] {
            let build = |x: &[f64]| smooth(&analytic_magnitude(x), &taps, valid);
            let flat = build(&wave(4096, 0., 0.));
            // Variation here is a diagnostic only. Very low variance can make
            // the z-scored result almost entirely numerical noise.
            println!(
                "filter={filter}, valid={valid}, flat CV={:.3e}, edge={:?}",
                variation(&flat).unwrap(),
                edge(&zscore(flat))
            );
            for f in [32., 160., 200., 208., 240., 384.] {
                let mut raw = 0.;
                let mut z = 0.;
                for phase in [0., PI / 4., PI / 2., PI] {
                    let y = build(&wave(4096, f, phase));
                    let alias = f64::min(f, 409.6 - f);
                    raw += projection(&y, alias) / 4.;
                    z += projection(&zscore(y), alias) / 4.;
                }
                println!("{f} Hz: raw={raw:.6e} normalized={z:.6e}");
            }
            // Compare a localized carrier burst to itself shifted 40 samples.
            let burst = |at: f64| -> Vec<f64> {
                let x: Vec<_> = (0..4096)
                    .map(|i| {
                        let t = i as f64;
                        (-0.5 * ((t - at) / 40.).powi(2)).exp() * (TAU * t * 800. / 4096.).cos()
                    })
                    .collect();
                zscore(build(&x))
            };
            for at in [8., 2048., 4047.] {
                let q = burst(at + 40.);
                let g = zscore(
                    burst(at)
                        .into_iter()
                        .map(|x| f16_to_f64(f64_to_f16(x)))
                        .collect(),
                );
                let e = explain(&q, &g, 30, 1).unwrap();
                println!("at {at}, lag {}, distance {:.6}", e.lag, e.distance);
            }
            let x = wave(4096, 32., 0.);
            let mut times = Vec::new();
            for _ in 0..7 {
                let start = Instant::now();
                for _ in 0..64 {
                    std::hint::black_box(zscore(build(std::hint::black_box(&x))));
                }
                times.push(start.elapsed() / 64);
            }
            times.sort();
            println!("median per build {:?}", times[3]);
        }
    }
}

#[test]
#[ignore = "supplemental synthetic controls, run in release mode"]
fn offset_controls() {
    for filter in [false, true] {
        let taps = kernel(filter);
        for valid in [false, true] {
            for n in [512usize, 2048, 4096, 32768] {
                let mut flags = [0; 5];
                let mut closer = 0;
                let mut alias_distance = 0.;
                for shift in 0..10 {
                    let build = |carrier: f64, modulation: f64, pulse: bool| {
                        let x: Vec<_> = (0..n)
                            .map(|i| {
                                let t = (i + shift) as f64;
                                let angle = TAU * t / 4096.;
                                let gain = if pulse {
                                    (-0.5 * ((t - n as f64 / 2.) / 12.).powi(2)).exp()
                                } else {
                                    1. + 0.5 * (angle * modulation).cos()
                                };
                                gain * (angle * carrier).cos()
                            })
                            .collect();
                        smooth(&analytic_magnitude(&x), &taps, valid)
                    };
                    let flat = build(800., 0., false);
                    let off = build(800. + 2048. / n as f64, 0., false);
                    let burst = build(800., 0., true);
                    let high = build(800., 384., false);
                    let low = build(800., 25.6, false);
                    for (flag, y) in flags.iter_mut().zip([&flat, &off, &burst, &high, &low]) {
                        *flag += usize::from(variation(y).is_some_and(|cv| cv < 1e-10));
                    }
                    let q = zscore(high);
                    let score = |y| {
                        let g = zscore(
                            zscore(y)
                                .into_iter()
                                .map(|x| f16_to_f64(f64_to_f16(x)))
                                .collect(),
                        );
                        distance(&q, &g, (0.075 * q.len() as f64) as usize).unwrap()
                    };
                    let d = score(low);
                    alias_distance += d / 10.;
                    closer += usize::from(d < score(build(800., 32., false)));
                }
                println!("FIR={filter} valid={valid} n={n} flags={flags:?} alias={alias_distance:.5} closer={closer}/10");
            }
        }
    }
}
