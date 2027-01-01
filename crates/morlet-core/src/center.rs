//! Center relative to a nearby origin. Keeping the two parts separate is
//! essential when a mean falls between adjacent representable samples.

#[inline]
pub(crate) fn neumaier(sum: &mut f64, comp: &mut f64, v: f64) {
    let t = *sum + v;
    if sum.abs() >= v.abs() {
        *comp += (*sum - t) + v;
    } else {
        *comp += (v - t) + *sum;
    }
    *sum = t;
}

pub(crate) fn sum(values: impl Iterator<Item = f64>) -> f64 {
    let (mut s, mut c) = (0., 0.);
    for x in values {
        neumaier(&mut s, &mut c, x);
    }
    s + c
}

// Project zero onto the sample range. Differences cannot overflow even if
// the first sample is an outlier of the opposite sign.
pub(crate) fn origin(lo: f64, hi: f64) -> f64 {
    0.0_f64.clamp(lo, hi)
}

pub(crate) fn mean_parts(samples: &[f64]) -> (f64, f64) {
    let mut lo = samples[0];
    let mut hi = lo;
    for &v in samples {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    let base = origin(lo, hi);
    (
        base,
        sum(samples.iter().map(|&x| x - base)) / samples.len() as f64,
    )
}
