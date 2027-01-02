//! Synthetic exact-search control. See evaluation/grid_offsets/PROTOCOL.md.
#[path = "grid_offsets/refine.rs"]
mod refine;

use morlet_core::envelope::{decode, distance, encode, envelope};
use std::f64::consts::PI;
use std::hint::black_box;
use std::time::Instant;

const W: usize = 4096;
const PLACEMENTS: usize = 2048;
const STRIDES: [usize; 3] = [2048, 1024, 512];
const FRACTIONS: [f64; 3] = [0.0, 0.075, 0.15];
const TARGET: usize = 3;

fn signal(impact: bool, duration: usize, seed: u64) -> Vec<f64> {
    // Generate a long trace once and slide the read origin for each placement.
    let mut state = seed;
    let mut x: Vec<_> = (0..3 * W)
        .map(|_| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            0.12 * ((state >> 11) as f64 / (1_u64 << 53) as f64 - 0.5)
        })
        .collect();
    let start = 3 * W / 2 - duration / 2;
    for (i, sample) in x[start..start + duration].iter_mut().enumerate() {
        let u = i as f64 / duration as f64;
        *sample += if impact {
            (-5.0 * u).exp() * (2.0 * PI * 0.13 * i as f64).sin()
        } else {
            (PI * u).sin().powi(2) * (2.0 * PI * i as f64 * (0.04 + 0.10 * u)).sin()
        };
    }
    x
}

fn trace(x: &[f64], midpoint: usize) -> &[f64] {
    let origin = 3 * W / 2 - midpoint;
    &x[origin..origin + 2 * W]
}

struct Window {
    recording: usize,
    start: usize,
    bytes: Vec<u8>,
}

fn build(x: &[f64], recording: usize, stride: usize) -> Vec<Window> {
    (0..=x.len() - W)
        .step_by(stride)
        .map(|start| Window {
            recording,
            start,
            bytes: encode(&x[start..start + W]).unwrap(),
        })
        .collect()
}

type Match = (f64, usize, usize);

fn best<'a>(q: &[f64], windows: impl Iterator<Item = &'a Window>, lag: usize) -> Match {
    windows
        .map(|w| {
            let g = decode(&w.bytes).unwrap();
            (distance(q, &g, lag).unwrap(), w.recording, w.start)
        })
        .min_by(|a, b| a.partial_cmp(b).unwrap())
        .unwrap()
}

fn hit((_, recording, start): Match, midpoint: usize) -> bool {
    recording == TARGET && (start..start + W).contains(&midpoint)
}

fn outcome(winner: Match, aligned: Match, midpoint: usize) -> char {
    if hit(winner, midpoint) {
        'H'
    } else if aligned < winner {
        'G'
    } else {
        'M'
    }
}

fn lags(q: &[f64], fraction: f64) -> usize {
    (fraction * q.len() as f64).floor() as usize
}

fn sweep(impact: bool, duration: usize) {
    let query = signal(impact, duration, 1);
    let q = envelope(&query[W..2 * W]).unwrap();
    let negatives = [
        (signal(impact, duration / 2, 2), 4096),
        (signal(impact, 3 * duration / 2, 3), 4275),
        (signal(!impact, duration, 4), 3801),
    ];
    let target = signal(impact, duration, 5);
    let aligned = decode(&encode(&target[W..2 * W]).unwrap()).unwrap();
    let finest = *STRIDES.last().unwrap();
    let gallery: Vec<_> = negatives
        .iter()
        .enumerate()
        .flat_map(|(id, (x, mid))| build(trace(x, *mid), id, finest))
        .collect();
    // The negative gallery is identical for every trial. Cache its best
    // exact score per setting. The grids are nested, including their ends.
    let negative = STRIDES.map(|stride| {
        FRACTIONS.map(|fraction| {
            best(
                &q,
                gallery.iter().filter(|w| w.start % stride == 0),
                lags(&q, fraction),
            )
        })
    });
    let control = FRACTIONS.map(|f| distance(&q, &aligned, lags(&q, f)).unwrap());
    let mut outcomes = STRIDES.map(|_| FRACTIONS.map(|_| String::with_capacity(PLACEMENTS)));
    for p in 0..PLACEMENTS {
        let mid = W + p;
        let stored = build(trace(&target, mid), TARGET, finest);
        for (i, stride) in STRIDES.into_iter().enumerate() {
            for (j, f) in FRACTIONS.into_iter().enumerate() {
                let found = best(
                    &q,
                    stored.iter().filter(|w| w.start % stride == 0),
                    lags(&q, f),
                );
                let winner = if found < negative[i][j] {
                    found
                } else {
                    negative[i][j]
                };
                let aligned = (control[j], TARGET, mid - W / 2);
                let result = outcome(winner, aligned, mid);
                if p % stride == 0 {
                    assert_ne!(result, 'G');
                }
                outcomes[i][j].push(result);
            }
        }
    }
    let kind = if impact { "impact" } else { "chirp" };
    for (i, stride) in STRIDES.into_iter().enumerate() {
        for (j, f) in FRACTIONS.into_iter().enumerate() {
            let row = &outcomes[i][j];
            let count = |code| row.matches(code).count();
            println!(
                "{kind},{duration},{stride},{f},{},{},{},{row}",
                count('H'),
                count('G'),
                count('M')
            );
        }
    }
}

fn median_us<T>(n: usize, run: impl Fn() -> T) -> f64 {
    black_box(run());
    let mut batches = [0.0; 11];
    for batch in &mut batches {
        let start = Instant::now();
        for _ in 0..n {
            black_box(run());
        }
        *batch = start.elapsed().as_secs_f64() * 1e6 / n as f64;
    }
    batches.sort_by(f64::total_cmp);
    batches[5]
}

fn costs() {
    let q = envelope(&signal(true, 512, 1)[W..2 * W]).unwrap();
    let recordings = [
        (signal(true, 256, 2), 4096),
        (signal(true, 768, 3), 4275),
        (signal(false, 512, 4), 3801),
        (signal(true, 512, 5), 5120),
    ];
    println!("stride,fraction,lag_steps,windows,payload_bytes,products,build_us,scan_us");
    for stride in STRIDES {
        let construct = || {
            recordings
                .iter()
                .enumerate()
                .flat_map(|(id, (x, mid))| build(trace(x, *mid), id, stride))
                .collect::<Vec<_>>()
        };
        let stored = construct();
        let n = stored.len();
        let bytes: usize = stored.iter().map(|w| w.bytes.len()).sum();
        let build_us = median_us(3, construct);
        for f in FRACTIONS {
            let lag = lags(&q, f);
            let products = n * ((2 * lag + 1) * q.len() - lag * (lag + 1));
            let scan_us = median_us(100, || best(black_box(&q), stored.iter(), lag));
            println!("{stride},{f},{lag},{n},{bytes},{products},{build_us:.2},{scan_us:.2}");
        }
    }
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--cost") => costs(),
        Some("--refine") => refine::run(),
        Some("--sweep") => {
            println!("family,duration,stride,fraction,hits,grid_losses,other_misses,placements");
            for impact in [true, false] {
                for duration in [128, 512, 1536] {
                    sweep(impact, duration);
                }
            }
        }
        _ => panic!("choose --sweep, --refine or --cost"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_offset_has_the_same_aligned_samples() {
        let x = signal(true, 512, 5);
        for p in 0..PLACEMENTS {
            let at = W / 2 + p;
            assert_eq!(trace(&x, W + p)[at..at + W], x[W..2 * W]);
        }
    }

    #[test]
    fn grids_include_the_last_complete_window() {
        let x = signal(false, 128, 5);
        let y = trace(&x, 5120);
        let fine = build(y, TARGET, 512);
        for stride in STRIDES {
            let direct = build(y, TARGET, stride);
            let selected: Vec<_> = fine.iter().filter(|w| w.start % stride == 0).collect();
            assert_eq!(direct.len(), 1 + W / stride);
            assert_eq!(selected.len(), direct.len());
            for (a, b) in direct.iter().zip(selected) {
                assert_eq!(a.start, b.start);
                assert_eq!(a.bytes, b.bytes);
            }
        }
    }

    #[test]
    fn ties_and_exclusive_end() {
        let control = (0.25, TARGET, 2048);
        assert_eq!(outcome((0.25, 0, 0), control, W), 'M');
        assert_eq!(outcome((0.26, 0, 0), control, W), 'G');
        assert_eq!(outcome((0.2, TARGET, 0), control, W), 'M');
        assert_eq!(outcome((0.2, TARGET, W), control, W), 'H');
    }
}
