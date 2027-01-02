// Frozen benchmark reference from crates/morlet-core/src/compare.rs at
// dcf2f57c020de2b3eb1d9912cf845788fea70dee (unit tests omitted).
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
    let loo: Vec<f64> = (0..history.len())
        .filter_map(|i| {
            let others: Vec<&[f64]> = history
                .iter()
                .enumerate()
                .filter(|(k, _)| *k != i)
                .map(|(_, h)| *h)
                .collect();
            score(history[i], &others, spreads, floors)
        })
        .collect();
    if loo.len() < 2 {
        return None;
    }
    let below = loo.iter().filter(|s| **s < q).count() as f64;
    let equal = loo.iter().filter(|s| **s == q).count() as f64;
    Some((below + 0.5 * equal) / loo.len() as f64)
}
