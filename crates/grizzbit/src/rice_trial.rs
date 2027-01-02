//! #768 development experiment. The production writer and all fixtures stay on
//! the original estimate. See formal/lean/Morlet/RiceLength.lean for the bound.
use super::*;
use std::cell::Cell;
use std::time::Instant;

thread_local! {
    pub(super) static REFINE: Cell<bool> = const { Cell::new(false) };
}

fn cost(chunk: &[u64], k: u64, max: u64) -> u128 {
    let n = chunk.len() as u128;
    if k == ESCAPE {
        return 7 + n * u128::from(64 - max.leading_zeros());
    }
    n * u128::from(k + 1) + chunk.iter().map(|&v| u128::from(v >> k)).sum::<u128>()
}

pub(super) fn refine(chunk: &[u64], sum: u128, max: u64, old: u64) -> u64 {
    // The lemma needs the estimated optimum *before* escape is compared.
    let center = if old == ESCAPE {
        let n = chunk.len() as u128;
        (0..ESCAPE)
            .find(|&j| (sum >> j) <= 2 * n)
            .unwrap_or(ESCAPE - 1)
    } else {
        old
    };
    let mut best = (old, cost(chunk, old, max));
    for k in center.saturating_sub(1)..=(center + 1).min(ESCAPE - 1) {
        if k != old {
            let bits = cost(chunk, k, max);
            if bits < best.1 {
                best = (k, bits);
            }
        }
    }
    // When the estimate picked Rice it already beat escape, and the exact
    // cost is no greater than the estimate. Retain the old choice on ties.
    best.0
}

fn next(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
    *seed
}

#[test]
fn three_candidates_include_a_minimum() {
    fn check(r: &[u64]) -> u64 {
        let (sum, max) = sum_and_max(r);
        let old = best_param(sum, max, r.len()).0;
        let new = refine(r, sum, max, old);
        let bits = cost(r, new, max);
        assert_eq!(bits, (0..=ESCAPE).map(|k| cost(r, k, max)).min().unwrap());
        if bits == cost(r, old, max) {
            assert_eq!(new, old);
        }
        new
    }
    let mut example = [1; 32];
    example[31] = 33;
    assert_eq!(check(&example), 1);
    assert_eq!(check(&[0; 32]), ESCAPE);
    check(&[u64::MAX; 32]);
    check(&[u64::MAX, 0, 0, 0]);
    let mut seed = 17;
    for n in 1..=64 {
        for shift in 0..64 {
            let r: Vec<_> = (0..n).map(|_| next(&mut seed) >> shift).collect();
            check(&r);
        }
    }
}

#[test]
#[ignore = "development measurement, run in release mode"]
fn writer_trial() {
    for kind in ["grid", "spikes", "constant", "zeros", "noise"] {
        let mut seed = 17;
        let data: Vec<Vec<f64>> = (0..32)
            .map(|j| {
                (0..4096)
                    .map(|i| {
                        let x = (next(&mut seed) >> 11) as f64 / ((1_u64 << 53) as f64);
                        match kind {
                            "grid" => (1500. * (i as f64 * 0.04 + j as f64).sin() + x * 4.).round(),
                            "spikes" => {
                                if x < 0.01 {
                                    (1e6 * x).round()
                                } else {
                                    0.
                                }
                            }
                            "constant" => 17.,
                            "zeros" => {
                                if x < 0.2 {
                                    -0.
                                } else {
                                    0.
                                }
                            }
                            _ => x - 0.5,
                        }
                    })
                    .collect()
            })
            .collect();
        let run = |exact| {
            REFINE.set(exact);
            let start = Instant::now();
            let out: Vec<_> = data.iter().map(|s| encode(s, 1.).unwrap()).collect();
            let time = start.elapsed();
            REFINE.set(false);
            for (s, b) in data.iter().zip(&out) {
                let restored = decode(b).unwrap();
                assert!(s
                    .iter()
                    .map(|v| v.to_bits())
                    .eq(restored.iter().map(|v| v.to_bits())));
            }
            (time, out.iter().map(Vec::len).sum::<usize>())
        };
        let mut times = [Vec::new(), Vec::new()];
        for i in 0..7 {
            for j in [i % 2, 1 - i % 2] {
                times[j].push(run(j == 1));
            }
        }
        for t in &mut times {
            t.sort();
        }
        println!(
            "{kind} estimated {:?}, refined {:?}",
            times[0][3], times[1][3]
        );
    }
}
