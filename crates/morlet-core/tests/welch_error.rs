//! Numerical checks for Morlet.WelchError (#749). Exact expected powers come from
//! impulse spacing, without a second FFT or a trigonometric reference table.
use morlet_core::spectrum::{spectrum, Detrend, Params, Scaling, Window, MAX_SEGMENT, MIN_SEGMENT};

const U: f64 = f64::EPSILON / 2.0;
// Round the absolute allowance 2^-1075 up to the smallest representable subnormal.
const ETA: f64 = f64::from_bits(1);

fn rounded(magnitude: f64, error: f64) -> f64 {
    error + (magnitude + error) * U + ETA
}

// All prepared samples here have magnitude at most one. Bound the exact
// reference bin by the sharper analytic B for each signal, instead of n.
fn mean_error(n: usize, segments: usize, b: f64) -> f64 {
    let l = f64::from_bits(0x3CC8_D413_CCD0_0053);
    let h = f64::from_bits(2);
    let d = n as f64 * n.ilog2() as f64 * (l + h); // FftError.fft_error_closed
    let e = d * (2.0 * b + d);
    let power = rounded(b * b, e + ((b * b + e) * U + 2.0 * ETA));
    let allowance = 2.0 * (power + segments as f64 * b * b * U + ETA);
    rounded(b * b, allowance)
}

// The exact sample rate is 1. The window sums below have known closed
// forms, so measure their errors directly for the denominator premise.
fn check(samples: &[f64], params: Params, exact_power: [f64; 2], b: f64, worst: &mut f64) {
    let n = params.segment;
    let segments = samples.len() / n;
    let p_error = mean_error(n, segments, b);
    let w = params.window.coefficients(n);
    let (gain, energy) = match params.window {
        Window::Rectangular => (n as f64, n as f64),
        Window::Hann => (0.5 * n as f64, 0.375 * n as f64),
        _ => unreachable!(),
    };
    let (den, actual): (f64, f64) = match params.scaling {
        Scaling::Psd => (energy, w.iter().map(|x| x * x).sum()),
        _ => (gain, w.iter().sum()),
    };
    let out = spectrum(samples, 1.0, params).unwrap();
    assert_eq!(out.segments, segments);
    assert_eq!(out.values.len(), n / 2 + 1);
    for (k, &got) in out.values.iter().enumerate() {
        let p = exact_power[k % 2];
        let edge = k == 0 || k == n / 2;
        let (factor, factor_error) = match (edge, params.scaling) {
            (true, _) => (1.0, 0.0),
            (false, Scaling::Rms) => (std::f64::consts::SQRT_2, f64::EPSILON),
            _ => (2.0, 0.0),
        };
        let (numerator, e) = if params.scaling == Scaling::Psd {
            (p, p_error)
        } else {
            // Every nonzero reference root here is an exact power of two.
            let r = p.sqrt();
            assert_eq!(r * r, p);
            let root_error = if r == 0.0 {
                p_error.sqrt()
            } else {
                p_error / r
            };
            (r, rounded(r, root_error))
        };
        let q = numerator / den;
        let v = rounded(q, (e + q * (actual - den).abs()) / actual);
        let limit = rounded(q * 2.0, v * (2.0 + factor_error) + q * factor_error);
        let reference = numerator * factor / den;
        // Allow for evaluating the bound and the final reference in binary64.
        let bound = limit * (1.0 + 1e-12) + 4.0 * f64::EPSILON * reference;
        let error = (got - reference).abs();
        assert!(
            got >= 0.0 && error <= bound,
            "{params:?} k={k}: got {got}, expected {reference}, error {error:e} > {bound:e}"
        );
        *worst = worst.max(error / bound);
    }
}

#[test]
fn welch_bins_stay_within_the_propagated_error() {
    let mut worst = 0.0_f64;
    for m in MIN_SEGMENT.ilog2()..=MAX_SEGMENT.ilog2() {
        let n = 1 << m;
        // An arbitrary shift contributes only a phase. Two impulses half
        // a period apart have power (a+b)^2 or (a-b)^2 according to parity.
        // Silent segments at both ends still count in the mean.
        let mut pairs = vec![0.0; 5 * n];
        for (i, (a, b)) in [(1.0, 1.0), (1.0, 0.0), (0.25, -0.25)]
            .into_iter()
            .enumerate()
        {
            let j = (i + 1) * n + 2 * i + 1;
            pairs[j] = a;
            pairs[j + n / 2] = b;
        }

        // [1, -1, -1, 1] a quarter period apart has zero mean and first
        // moment. The exact squared modulus is 8 at odd bins and 0 at even
        // bins. Two active segments in four give mean powers [0, 4].
        let mut centered = vec![0.0; 4 * n];
        for i in [1, 2] {
            for (j, sign) in [1.0, -1.0, -1.0, 1.0].into_iter().enumerate() {
                centered[i * n + i + j * n / 4] = sign;
            }
        }
        let offset: Vec<_> = centered.iter().map(|v| v + 1048576.0).collect();
        let ramp: Vec<_> = offset
            .iter()
            .enumerate()
            .map(|(i, v)| v + (i % n) as f64 / 16.0)
            .collect();

        // The periodic Hann is zero at 0 and one at n/2. Only a single
        // unit impulse survives the window across these four segments.
        let mut hann = vec![0.0; 4 * n];
        hann[n] = -1.0;
        hann[n + n / 2] = 1.0;
        let window = Window::Hann.coefficients(n);
        assert_eq!((window[0], window[n / 2]), (0.0, 1.0));

        for scaling in [Scaling::Amplitude, Scaling::Rms, Scaling::Psd] {
            let p = Params {
                segment: n,
                overlap: 0.0,
                window: Window::Rectangular,
                scaling,
                detrend: Detrend::None,
            };
            check(&pairs, p, [1.0, 0.25], 2.0, &mut worst);
            check(
                &offset,
                Params {
                    detrend: Detrend::Mean,
                    ..p
                },
                [0.0, 4.0],
                3.0,
                &mut worst,
            );
            check(
                &ramp,
                Params {
                    detrend: Detrend::Linear,
                    ..p
                },
                [0.0, 4.0],
                3.0,
                &mut worst,
            );
            check(
                &hann,
                Params {
                    window: Window::Hann,
                    ..p
                },
                [0.25, 0.25],
                1.0,
                &mut worst,
            );
        }
    }
    eprintln!("Largest observed Welch error / bound: {worst:e}");
}
