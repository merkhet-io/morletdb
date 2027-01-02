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
    let n = samples.len() as f64;
    let delta = if lo.abs().max(hi.abs()) > f64::MAX / (2. * n) {
        // Leave headroom for compensation. Scaling by a power of two preserves
        // the significand of a large delta, including for non-power-of-two n.
        let scale = 2. * samples.len().next_power_of_two() as f64;
        let scaled_sum = sum(samples.iter().map(|&x| (x - base) / scale));
        (scaled_sum / n * scale).clamp(lo - base, hi - base)
    } else {
        sum(samples.iter().map(|&x| x - base)) / n
    };
    (base, delta)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mean_stays_finite_when_the_sum_would_overflow() {
        let m = f64::MAX;
        for sign in [1., -1.] {
            let x = sign * m;
            assert_eq!(mean_parts(&[0., x, x, 0.]), (0., x / 2.));
            assert_eq!(mean_parts(&[x, x, x, -x]), (0., x / 2.));
            assert_eq!(mean_parts(&[x, x, x]), (x, 0.));
            let (base, delta) = mean_parts(&[0., x, x]);
            assert_eq!(base, 0.);
            assert_eq!(delta, x / 3. * 2.);
        }
    }
}
