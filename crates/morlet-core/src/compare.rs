//! Calibrated compare-to-history score (`calibrated-v1`).
//!
//! Each value's relative deviation from the history median is divided by that value's
//! typical relative spread (supplied by the caller, pooled across contexts so it is stable
//! with small histories and reflects how noisy the value is). The score is the maximum of
//! these calibrated deviations over values with a defined spread. A value whose history
//! median is at or below its floor (see `values::negligible_floors`) has no defined
//! deviation, like a median of exactly zero.
//!
//! The score quantile places the query among leave-one-out scores of the history itself:
//! each history segment is scored against the others with the same spreads. It is a
//! per-context calibration: 0.99 means the query deviates more than 99% of normal history
//! segments do from their own context.

/// Median of a non-empty slice (average of the two middle values for even lengths).
fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

/// Per value: |x - median| / |median| / spread, or None when undefined (no spread, no
/// history, or |median| at or below `floors[j]`; a missing floor counts as 0).
pub fn calibrated_deviations(
    query: &[f64],
    history: &[&[f64]],
    spreads: &[Option<f64>],
    floors: &[f64],
) -> Vec<Option<f64>> {
    (0..query.len())
        .map(|j| {
            let spread = spreads
                .get(j)
                .copied()
                .flatten()
                .filter(|s| *s > 0.0 && s.is_finite())?;
            if history.is_empty() {
                return None;
            }
            let mut col: Vec<f64> = history.iter().map(|h| h[j]).collect();
            let med = median(&mut col);
            let floor = floors.get(j).copied().unwrap_or(0.0);
            (med.abs() > floor).then(|| (query[j] - med).abs() / med.abs() / spread)
        })
        .collect()
}

pub fn score(
    query: &[f64],
    history: &[&[f64]],
    spreads: &[Option<f64>],
    floors: &[f64],
) -> Option<f64> {
    calibrated_deviations(query, history, spreads, floors)
        .into_iter()
        .flatten()
        .reduce(f64::max)
}

/// Fraction of leave-one-out history scores below the query score (ties count half).
/// None when the query score or fewer than two history scores are defined. The floors
/// stay those of the whole history.
pub fn score_quantile(
    query: &[f64],
    history: &[&[f64]],
    spreads: &[Option<f64>],
    floors: &[f64],
) -> Option<f64> {
    let q = score(query, history, spreads, floors)?;
    let loo = loo_scores(history, spreads, floors);
    if loo.len() < 2 {
        return None;
    }
    let below = loo.iter().filter(|s| **s < q).count() as f64;
    let equal = loo.iter().filter(|s| **s == q).count() as f64;
    Some((below + 0.5 * equal) / loo.len() as f64)
}

/// The defined leave-one-out scores, in row order: each history row scored against all other rows.
///
/// Bitwise the same as scoring each row against a copy of the others ([`loo_scores_direct`]), in O(w·n)
/// for rows of equal width instead of O(w·n² log n) (#763): per active column one selection
/// (`select_nth_unstable_by`) and a linear scan of each side of it, no sort. Rows of unequal width take
/// the direct path, which keeps its O(w·n² log n). The caller's query score ([`score`]) still sorts each
/// column once, O(w·n log n), which is now the larger cost. Removing one value
/// from a sorted column of n values leaves a median that depends only on how the removed value
/// compares with the middle value `b = s[n/2]` of the sorted column `s` (by `f64::total_cmp`, the
/// order `median` sorts by):
/// - n even (n - 1 left, odd): `b` when the removed value is below `b`, else `a = s[n/2 - 1]`;
/// - n odd (n - 1 left, even): `(b + c) / 2`, `(a + c) / 2` or `(a + b) / 2` when it is below, equal to or
///   above `b`, with `c = s[n/2 + 1]`; the two values are added in the order `median` adds them.
///
/// Values equal under `total_cmp` have the same bits, so which copy is removed does not matter. Deviations,
/// floors and the maximum over columns are computed as in [`calibrated_deviations`] and [`score`]. Rows of
/// unequal length take the direct path, which keeps its behaviour for such input.
fn loo_scores(history: &[&[f64]], spreads: &[Option<f64>], floors: &[f64]) -> Vec<f64> {
    let n = history.len();
    let w = history.first().map_or(0, |h| h.len());
    if n < 2 || history.iter().any(|h| h.len() != w) {
        return loo_scores_direct(history, spreads, floors);
    }
    let half = n / 2;
    // Per column: the usable spread and the middle values (a, b, c) of the sorted column.
    let cols: Vec<Option<(f64, f64, f64, f64)>> = (0..w)
        .map(|j| {
            let spread = spreads
                .get(j)
                .copied()
                .flatten()
                .filter(|s| *s > 0.0 && s.is_finite())?;
            let mut col: Vec<f64> = history.iter().map(|h| h[j]).collect();
            // Selection puts the value of rank n/2 at `b`, smaller ones (by total_cmp) left of it and
            // larger ones right; its neighbours in sorted order are the largest left, the smallest right.
            let (left, b, right) = col.select_nth_unstable_by(half, f64::total_cmp);
            let pick = |keep: std::cmp::Ordering| {
                move |m: f64, v: &f64| if v.total_cmp(&m) == keep { *v } else { m }
            };
            let a = left[1..]
                .iter()
                .fold(left[0], pick(std::cmp::Ordering::Greater));
            // Only odd n uses c; then `right` is not empty.
            let c = right.split_first().map_or(f64::NAN, |(c0, rest)| {
                rest.iter().fold(*c0, pick(std::cmp::Ordering::Less))
            });
            Some((spread, a, *b, c))
        })
        .collect();
    history
        .iter()
        .filter_map(|row| {
            cols.iter()
                .enumerate()
                .filter_map(|(j, col)| {
                    let (spread, a, b, c) = (*col)?;
                    let v = row[j];
                    let below = v.total_cmp(&b);
                    let med = if n.is_multiple_of(2) {
                        if below.is_lt() {
                            b
                        } else {
                            a
                        }
                    } else {
                        match below {
                            std::cmp::Ordering::Less => (b + c) / 2.0,
                            std::cmp::Ordering::Equal => (a + c) / 2.0,
                            std::cmp::Ordering::Greater => (a + b) / 2.0,
                        }
                    };
                    let floor = floors.get(j).copied().unwrap_or(0.0);
                    (med.abs() > floor).then(|| (v - med).abs() / med.abs() / spread)
                })
                .reduce(f64::max)
        })
        .collect()
}

/// Leave-one-out scores by scoring each row against a copy of the other rows: the definition
/// [`loo_scores`] follows, used for rows of unequal length and as the reference in tests.
fn loo_scores_direct(history: &[&[f64]], spreads: &[Option<f64>], floors: &[f64]) -> Vec<f64> {
    (0..history.len())
        .filter_map(|i| {
            let others: Vec<&[f64]> = history
                .iter()
                .enumerate()
                .filter(|(k, _)| *k != i)
                .map(|(_, h)| *h)
                .collect();
            score(history[i], &others, spreads, floors)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calibration_down_weights_noisy_values() {
        // Value 0 is stable (spread 0.01), value 1 is noisy (spread 0.5).
        let hist: Vec<Vec<f64>> = (0..10).map(|i| vec![10.0, 3.0 + 0.1 * i as f64]).collect();
        let h: Vec<&[f64]> = hist.iter().map(|v| v.as_slice()).collect();
        let spreads = [Some(0.01), Some(0.5)];
        // A 70% jump in the noisy value scores below a 5% change in the stable one.
        let noisy = score(&[10.0, 5.95], &h, &spreads, &[]).unwrap();
        let stable = score(&[10.5, 3.45], &h, &spreads, &[]).unwrap();
        assert!(noisy < stable, "{noisy} {stable}");
        assert!((stable - 0.05 / 0.01).abs() < 1e-9);
    }

    #[test]
    fn undefined_values_are_skipped() {
        let hist = [vec![0.0, 2.0], vec![0.0, 2.0]];
        let h: Vec<&[f64]> = hist.iter().map(|v| v.as_slice()).collect();
        let d = calibrated_deviations(&[1.0, 3.0], &h, &[Some(0.1), None], &[]);
        assert_eq!(d, vec![None, None]);
        assert_eq!(
            score(&[1.0, 3.0], &h, &[Some(0.1), Some(0.1)], &[]),
            Some(5.0)
        );
        assert_eq!(score(&[1.0, 3.0], &[], &[Some(0.1), Some(0.1)], &[]), None);
    }

    #[test]
    fn negligible_medians_are_skipped() {
        // Value 0 is rounding residue around 0 (a frozen channel's std), value 1 is real.
        let hist = [vec![3e-15, 2.0], vec![4e-15, 2.0], vec![5e-15, 2.0]];
        let h: Vec<&[f64]> = hist.iter().map(|v| v.as_slice()).collect();
        let s = [Some(1.0), Some(1.0)];
        assert!(score(&[0.01, 2.2], &h, &s, &[]).unwrap() > 1e12);
        let d = calibrated_deviations(&[0.01, 2.2], &h, &s, &[1e-9, 0.0]);
        assert_eq!(d[0], None);
        assert!((d[1].unwrap() - 0.1).abs() < 1e-12);
    }

    #[test]
    fn quantile_ranks_against_leave_one_out_history() {
        let hist: Vec<Vec<f64>> = (0..20).map(|i| vec![100.0 + (i % 5) as f64]).collect();
        let h: Vec<&[f64]> = hist.iter().map(|v| v.as_slice()).collect();
        let s = [Some(0.02)];
        assert_eq!(score_quantile(&[150.0], &h, &s, &[]), Some(1.0));
        let typical = score_quantile(&[102.0], &h, &s, &[]).unwrap();
        assert!(typical < 0.5, "{typical}");
        assert_eq!(score_quantile(&[150.0], &h[..1], &s, &[]), None);
    }

    fn lcg(seed: &mut u64) -> u64 {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        *seed >> 11
    }

    /// The sorted-column leave-one-out scores are bit for bit the direct ones (#763), on random histories
    /// with ties, signed zeros, NaN, negative and tiny values, floors and missing spreads, for every
    /// history size up to 41 and both parities.
    #[test]
    fn leave_one_out_scores_match_the_direct_definition() {
        let pool = [
            0.0,
            -0.0,
            1.0,
            -1.0,
            2.5,
            1e-300,
            -3.75,
            100.0,
            f64::NAN,
            7.0,
            7.0,
            0.1,
        ];
        let mut seed = 763u64;
        let mut cases = 0;
        for n in 0..42usize {
            for trial in 0..25 {
                let w = 1 + (lcg(&mut seed) % 6) as usize;
                let hist: Vec<Vec<f64>> = (0..n)
                    .map(|_| {
                        (0..w)
                            .map(|_| match lcg(&mut seed) % 3 {
                                0 => pool[(lcg(&mut seed) % pool.len() as u64) as usize],
                                1 => (lcg(&mut seed) % 7) as f64 - 2.0,
                                _ => (lcg(&mut seed) % 1000) as f64 / 37.0 - 5.0,
                            })
                            .collect()
                    })
                    .collect();
                let h: Vec<&[f64]> = hist.iter().map(|v| v.as_slice()).collect();
                let spreads: Vec<Option<f64>> = (0..w)
                    .map(|_| match lcg(&mut seed) % 5 {
                        0 => None,
                        1 => Some(0.0),
                        _ => Some(0.01 + (lcg(&mut seed) % 100) as f64 / 50.0),
                    })
                    .collect();
                let floors: Vec<f64> = if trial % 3 == 0 {
                    vec![]
                } else {
                    (0..w).map(|_| (lcg(&mut seed) % 3) as f64 * 0.5).collect()
                };
                let fast = loo_scores(&h, &spreads, &floors);
                let direct = loo_scores_direct(&h, &spreads, &floors);
                let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
                assert_eq!(bits(&fast), bits(&direct), "n={n} trial={trial}");
                cases += 1;
            }
        }
        assert_eq!(cases, 42 * 25);
    }

    /// Rows of unequal length keep the direct path's behaviour.
    #[test]
    fn ragged_histories_use_the_direct_path() {
        let hist = [vec![1.0, 2.0, 3.0], vec![1.5, 2.5, 3.5], vec![2.0, 3.0]];
        let h: Vec<&[f64]> = hist.iter().map(|v| v.as_slice()).collect();
        let s = [Some(1.0), Some(1.0)];
        assert_eq!(loo_scores(&h, &s, &[]), loo_scores_direct(&h, &s, &[]));
    }
}
