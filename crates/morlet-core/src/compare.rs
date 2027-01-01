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
//! midrank among defined scores, with half credit for ties. It is an empirical rank.

/// Central order statistics before deleting a row. Equal elements are interchangeable.
/// For an even length only the two central values are needed.
struct Middle {
    lower: f64,
    pivot: f64,
    upper: f64,
    even: bool,
}

impl Middle {
    fn select(col: &mut [f64]) -> Self {
        let n = col.len();
        let (left, &mut pivot, right) = col.select_nth_unstable_by(n / 2, f64::total_cmp);
        let lower = left.iter().copied().max_by(f64::total_cmp).unwrap_or(pivot);
        let upper = right
            .iter()
            .copied()
            .min_by(f64::total_cmp)
            .unwrap_or(pivot);
        Self {
            lower,
            pivot,
            upper,
            even: n.is_multiple_of(2),
        }
    }

    fn median(&self) -> f64 {
        if self.even {
            (self.lower + self.pivot) / 2.0
        } else {
            self.pivot
        }
    }

    // Sorted ranks r-1, r, r+1 suffice (r = n/2). Removing a tie at the pivot
    // has the same effect as deleting rank r, even when the tie spans ranks.
    fn without(&self, x: f64) -> f64 {
        use std::cmp::Ordering::*;
        match (self.even, x.total_cmp(&self.pivot)) {
            (true, Less) => self.pivot,
            (true, _) => self.lower,
            (false, Less) => (self.pivot + self.upper) / 2.0,
            (false, Equal) => (self.lower + self.upper) / 2.0,
            (false, Greater) => (self.lower + self.pivot) / 2.0,
        }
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
    deviations(query, history, spreads, floors, &mut [])
}

// With ranking enabled, accumulate one maximum per omitted row while each
// column's middle ranks are available. An empty slice skips this work entirely.
fn deviations(
    query: &[f64],
    history: &[&[f64]],
    spreads: &[Option<f64>],
    floors: &[f64],
    omitted: &mut [Option<f64>],
) -> Vec<Option<f64>> {
    let mut col = Vec::with_capacity(history.len());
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
            col.clear();
            col.extend(history.iter().map(|h| h[j]));
            let middle = Middle::select(&mut col);
            let floor = floors.get(j).copied().unwrap_or(0.0);
            let deviation = |x: f64, med: f64| {
                (med.abs() > floor).then(|| (x - med).abs() / med.abs() / spread)
            };
            for (row, best) in history.iter().zip(omitted.iter_mut()) {
                if let Some(d) = deviation(row[j], middle.without(row[j])) {
                    *best = Some(best.map_or(d, |x| x.max(d)));
                }
            }
            deviation(query[j], middle.median())
        })
        .collect()
}

/// Query deviations and optional empirical rank. A missing count means the
/// caller skipped ranking. Zero means no leave-one-out score was defined.
pub struct Summary {
    pub deviations: Vec<Option<f64>>,
    pub score: Option<f64>,
    pub quantile: Option<f64>,
    pub defined: Option<usize>,
}

/// Linear work per active column, including leave-one-out ranking (#763).
pub fn summary(
    query: &[f64],
    history: &[&[f64]],
    spreads: &[Option<f64>],
    floors: &[f64],
    rank: bool,
) -> Summary {
    let mut omitted = vec![
        None;
        if rank && history.len() >= 2 {
            history.len()
        } else {
            0
        }
    ];
    let deviations = deviations(query, history, spreads, floors, &mut omitted);
    let score = deviations.iter().copied().flatten().reduce(f64::max);
    let mut count = 0;
    let mut weight = 0.0;
    for s in omitted.into_iter().flatten() {
        count += 1;
        if let Some(q) = score {
            if s < q {
                weight += 1.0;
            } else if s == q {
                weight += 0.5;
            }
        }
    }
    Summary {
        deviations,
        score,
        quantile: (score.is_some() && count >= 2).then(|| weight / count as f64),
        defined: rank.then_some(count),
    }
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
    summary(query, history, spreads, floors, true).quantile
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_ranks_match_sorting_each_reduced_history() {
        // Independent, sort-based reference including the old summation order.
        let mut seed = 17_u64;
        for n in 0..=64 {
            for trial in 0..16 {
                let data: Vec<[f64; 4]> = (0..n)
                    .map(|_| {
                        std::array::from_fn(|_| {
                            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                            match (seed >> 32) % 8 {
                                0 => -0.,
                                k => k as f64 - 4.,
                            }
                        })
                    })
                    .collect();
                let rows: Vec<&[f64]> = data.iter().map(|x| x.as_slice()).collect();
                let q = [2., -1., 3., 0.];
                let sp = [Some(0.3), Some(1.), None, Some(0.)];
                let floors = [(trial % 4) as f64; 4];
                let reference = |x: &[f64], skip: Option<usize>| {
                    (0..4)
                        .filter_map(|j| {
                            let spread = sp[j].filter(|s| *s > 0.)?;
                            let mut v: Vec<_> = rows
                                .iter()
                                .enumerate()
                                .filter(|(i, _)| Some(*i) != skip)
                                .map(|(_, r)| r[j])
                                .collect();
                            if v.is_empty() {
                                return None;
                            }
                            v.sort_by(f64::total_cmp);
                            let r = v.len() / 2;
                            let med = if v.len() % 2 == 1 {
                                v[r]
                            } else {
                                (v[r - 1] + v[r]) / 2.
                            };
                            (med.abs() > floors[j]).then(|| (x[j] - med).abs() / med.abs() / spread)
                        })
                        .reduce(f64::max)
                };
                let expected: Vec<_> = rows
                    .iter()
                    .enumerate()
                    .map(|(i, x)| reference(x, Some(i)))
                    .collect();
                let mut actual = vec![None; n];
                if n > 1 {
                    deviations(&q, &rows, &sp, &floors, &mut actual);
                }
                assert_eq!(actual, expected);
                let full = summary(&q, &rows, &sp, &floors, true);
                let scores: Vec<_> = expected.into_iter().flatten().collect();
                assert_eq!(full.defined, Some(scores.len()));
                assert_eq!(full.score, reference(&q, None));
                assert_eq!(
                    full.quantile,
                    full.score.filter(|_| scores.len() >= 2).map(|x| {
                        let below = scores.iter().filter(|s| **s < x).count();
                        let tied = scores.iter().filter(|s| **s == x).count();
                        (below as f64 + 0.5 * tied as f64) / scores.len() as f64
                    })
                );
                let quick = summary(&q, &rows, &sp, &floors, false);
                assert_eq!(quick.score, full.score);
                assert_eq!(quick.deviations, full.deviations);
                assert_eq!((quick.quantile, quick.defined), (None, None));
            }
        }
    }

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
}
