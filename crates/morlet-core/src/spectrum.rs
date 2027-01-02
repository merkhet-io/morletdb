//! Spectra, spectrograms and condition indicators of stored sample intervals (#661).
//!
//! Everything is computed on request from the samples exactly as stored, in float64, so the same inputs give the same
//! output on one build. Floating-point summation can differ in the last bits between platforms. Consumers caching
//! indicators must version their results separately from the samples.
//!
//! Spectrum: Welch's method. The interval is cut into segments of `segment` samples (a power of two) that overlap by
//! `overlap` (a fraction in [0, 1)), each segment is detrended and multiplied by the window, and the power spectra of
//! the segments are averaged. The one-sided result has `segment / 2 + 1` bins at `k * rate / segment` Hz:
//! - `Scaling::Amplitude`: the peak amplitude of a sinusoid centred on a bin, in the recording's unit:
//!   `2 * sqrt(mean |X_k|^2) / sum(w)` (DC and Nyquist are not doubled);
//! - `Scaling::Rms`: the same divided by sqrt(2) (DC and Nyquist unchanged), the RMS of that sinusoid;
//! - `Scaling::Psd`: the one-sided power spectral density in unit^2/Hz: `2 * mean |X_k|^2 / (rate * sum(w^2))`
//!   (DC and Nyquist not doubled), so summing it times `rate / segment` gives window-weighted mean square (Parseval).
//!
//! Windows are periodic (DFT-even), as used for spectral analysis: rectangular, Hann, Hamming, 4-term Blackman-Harris
//! and the 5-term flat top, whose amplitude error for a tone between bins is below 0.02 dB.
use crate::center::{mean_parts, neumaier, origin, sum};
use crate::envelope::fft;
use std::f64::consts::PI;
use std::fmt;

/// The longest segment: 2^17 samples, so at most 65,537 bins.
pub const MAX_SEGMENT: usize = 1 << 17;
/// The shortest segment.
pub const MIN_SEGMENT: usize = 16;
/// The most samples one spectrum reads.
pub const MAX_SPECTRUM_SAMPLES: usize = 1 << 22;
/// The most samples one spectrum transforms: segments x segment length. With heavy overlap a legal interval could
/// otherwise mean millions of transforms in one call; this bounds the work to 16 times the largest interval.
pub const MAX_WORK_SAMPLES: usize = 1 << 26;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    Rectangular,
    Hann,
    Hamming,
    BlackmanHarris,
    FlatTop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scaling {
    Amplitude,
    Rms,
    Psd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detrend {
    None,
    Mean,
    Linear,
}

#[derive(Debug, PartialEq)]
pub enum SpectrumError {
    Segment(usize),
    Overlap,
    SampleRate,
    TooFewSamples {
        samples: usize,
        segment: usize,
    },
    TooManySamples(usize),
    TooMuchWork {
        segments: usize,
        segment: usize,
    },
    NonFinite,
    Name(&'static str, String),
    Band,
    EnvelopeBand,
    /// The envelope band keeps fewer than two FFT bins of the segment (#760): `bins` is how many it keeps.
    EnvelopeBandBins {
        bins: usize,
        resolution_hz: f64,
    },
}

impl fmt::Display for SpectrumError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Segment(n) => write!(
                f,
                "segment must be a power of two in {MIN_SEGMENT}..={MAX_SEGMENT}, not {n}"
            ),
            Self::Overlap => f.write_str("overlap must be a fraction in [0, 1)"),
            Self::SampleRate => f.write_str("sample rate must be finite and positive"),
            Self::TooFewSamples { samples, segment } => {
                write!(
                    f,
                    "the interval has {samples} samples, fewer than one segment of {segment}"
                )
            }
            Self::TooManySamples(n) => {
                write!(
                    f,
                    "the interval has {n} samples; at most {MAX_SPECTRUM_SAMPLES} per spectrum"
                )
            }
            Self::TooMuchWork { segments, segment } => write!(
                f,
                "{segments} segments of {segment} samples exceed the work limit of {MAX_WORK_SAMPLES} transformed \
                 samples: lower the overlap, or shorten the interval"
            ),
            Self::NonFinite => f.write_str("the interval contains a NaN or infinite sample"),
            Self::Name(what, v) => write!(f, "unknown {what} {v:?}"),
            Self::Band => f.write_str("bands must be pairs [low, high) with 0 <= low < high"),
            Self::EnvelopeBand => {
                f.write_str("the envelope band must be [low, high) with 0 <= low < high <= half the sample rate")
            }
            Self::EnvelopeBandBins { bins, resolution_hz } => write!(
                f,
                "the envelope band keeps {bins} frequency bin(s) of {resolution_hz} Hz, excluding 0 Hz and half the \
                 sample rate; it needs at least 2 to show any modulation: widen the band or use a longer segment"
            ),
        }
    }
}

impl std::error::Error for SpectrumError {}

impl Window {
    pub fn parse(s: &str) -> Result<Self, SpectrumError> {
        Ok(match s {
            "rectangular" | "boxcar" => Self::Rectangular,
            "hann" => Self::Hann,
            "hamming" => Self::Hamming,
            "blackman-harris" => Self::BlackmanHarris,
            "flattop" | "flat-top" => Self::FlatTop,
            _ => return Err(SpectrumError::Name("window", s.to_owned())),
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Rectangular => "rectangular",
            Self::Hann => "hann",
            Self::Hamming => "hamming",
            Self::BlackmanHarris => "blackman-harris",
            Self::FlatTop => "flattop",
        }
    }

    /// The periodic window of length n.
    pub fn coefficients(self, n: usize) -> Vec<f64> {
        let cosine = |a: &[f64]| -> Vec<f64> {
            (0..n)
                .map(|i| {
                    let x = 2.0 * PI * i as f64 / n as f64;
                    a.iter()
                        .enumerate()
                        .map(|(k, c)| {
                            if k % 2 == 0 {
                                c * (k as f64 * x).cos()
                            } else {
                                -c * (k as f64 * x).cos()
                            }
                        })
                        .sum()
                })
                .collect()
        };
        match self {
            Self::Rectangular => vec![1.0; n],
            Self::Hann => cosine(&[0.5, 0.5]),
            Self::Hamming => cosine(&[0.54, 0.46]),
            Self::BlackmanHarris => cosine(&[0.35875, 0.48829, 0.14128, 0.01168]),
            // the flat top of scipy.signal.windows.flattop (D'Antona and Ferrero)
            Self::FlatTop => cosine(&[
                0.21557895,
                0.41663158,
                0.277263158,
                0.083578947,
                0.006947368,
            ]),
        }
    }
}

impl Scaling {
    pub fn parse(s: &str) -> Result<Self, SpectrumError> {
        Ok(match s {
            "amplitude" => Self::Amplitude,
            "rms" => Self::Rms,
            "psd" => Self::Psd,
            _ => return Err(SpectrumError::Name("scaling", s.to_owned())),
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Amplitude => "amplitude",
            Self::Rms => "rms",
            Self::Psd => "psd",
        }
    }
}

impl Detrend {
    pub fn parse(s: &str) -> Result<Self, SpectrumError> {
        Ok(match s {
            "none" => Self::None,
            "mean" | "constant" => Self::Mean,
            "linear" => Self::Linear,
            _ => return Err(SpectrumError::Name("detrend", s.to_owned())),
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Mean => "mean",
            Self::Linear => "linear",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    pub segment: usize,
    pub overlap: f64,
    pub window: Window,
    pub scaling: Scaling,
    pub detrend: Detrend,
}

/// The default segment (#661): the smallest power of two that resolves 1 Hz or finer at this sample rate, at least
/// `MIN_SEGMENT`, at most `MAX_SEGMENT`, and no longer than the interval (the largest power of two that fits).
pub fn default_segment(rate: f64, samples: usize) -> usize {
    let want = if rate.is_finite() && rate > 0.0 {
        rate.ceil() as u64
    } else {
        MIN_SEGMENT as u64
    };
    let mut n = (want.max(MIN_SEGMENT as u64))
        .next_power_of_two()
        .min(MAX_SEGMENT as u64) as usize;
    while n > MIN_SEGMENT && n > samples {
        n /= 2;
    }
    n
}

/// The segment for a requested resolution: the smallest power of two giving `rate / segment <= resolution_hz`.
pub fn segment_for_resolution(rate: f64, resolution_hz: f64) -> Result<usize, SpectrumError> {
    if !(rate.is_finite() && rate > 0.0) {
        return Err(SpectrumError::SampleRate);
    }
    if !(resolution_hz.is_finite() && resolution_hz > 0.0) {
        return Err(SpectrumError::Segment(0));
    }
    let want = (rate / resolution_hz).ceil();
    if want > MAX_SEGMENT as f64 {
        return Err(SpectrumError::Segment(want as usize));
    }
    Ok((want as usize).max(MIN_SEGMENT).next_power_of_two())
}

/// The segment for a number of analysis lines, the convention of 2.56 samples per line: the smallest power of two
/// with at least `2.56 * lines` samples.
pub fn segment_for_lines(lines: usize) -> Result<usize, SpectrumError> {
    let want = (lines as f64 * 2.56).ceil() as usize;
    let n = want.max(MIN_SEGMENT).next_power_of_two();
    if n > MAX_SEGMENT {
        return Err(SpectrumError::Segment(n));
    }
    Ok(n)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Spectrum {
    pub sample_rate_hz: f64,
    pub segment: usize,
    pub segments: usize,
    pub resolution_hz: f64,
    /// Equivalent noise bandwidth of the window in Hz: rate * sum(w^2) / sum(w)^2.
    pub enbw_hz: f64,
    pub params: Params,
    /// `segment / 2 + 1` values, bin k at `k * resolution_hz`.
    pub values: Vec<f64>,
}

fn check(rate: f64, params: &Params, samples: usize) -> Result<(), SpectrumError> {
    if !(rate.is_finite() && rate > 0.0) {
        return Err(SpectrumError::SampleRate);
    }
    let n = params.segment;
    if !(MIN_SEGMENT..=MAX_SEGMENT).contains(&n) || !n.is_power_of_two() {
        return Err(SpectrumError::Segment(n));
    }
    if !(params.overlap.is_finite() && (0.0..1.0).contains(&params.overlap)) {
        return Err(SpectrumError::Overlap);
    }
    if samples > MAX_SPECTRUM_SAMPLES {
        return Err(SpectrumError::TooManySamples(samples));
    }
    if samples < n {
        return Err(SpectrumError::TooFewSamples {
            samples,
            segment: n,
        });
    }
    let segments = (samples - n) / segment_step(n, params.overlap) + 1;
    if segments.saturating_mul(n) > MAX_WORK_SAMPLES {
        return Err(SpectrumError::TooMuchWork {
            segments,
            segment: n,
        });
    }
    Ok(())
}

/// The distance between the starts of consecutive segments: `segment * (1 - overlap)`, rounded, at least 1.
pub fn segment_step(segment: usize, overlap: f64) -> usize {
    ((segment as f64) * (1.0 - overlap)).round().max(1.0) as usize
}

/// The start offsets of the segments of an interval: every `step` samples, as many whole segments as fit.
pub fn segment_starts(samples: usize, segment: usize, overlap: f64) -> Vec<usize> {
    let step = segment_step(segment, overlap);
    let mut out = Vec::new();
    let mut s = 0;
    while s + segment <= samples {
        out.push(s);
        s += step;
    }
    out
}

/// Below this magnitude (or above [`BIG`]) a segment is scaled by a power of two before its FFT, and the squares of a
/// reduced run before summing, so that squaring neither underflows nor overflows (#761). In between, nothing is scaled
/// and the results are those of the plain computation, bit for bit.
const SMALL: f64 = f64::from_bits((1023 - 252) << 52); // 2^-252
const BIG: f64 = f64::from_bits((1023 + 252) << 52); // 2^252

/// x * 2^e, in steps that stay within the exponent range of the factors.
fn scale2(mut x: f64, mut e: i32) -> f64 {
    while e != 0 {
        let step = e.clamp(-1000, 1000);
        x *= f64::from_bits(((1023 + step) as u64) << 52);
        e -= step;
    }
    x
}

/// The power-of-two exponent that brings the largest magnitude `max` near 1, or 0 when `max` is 0, not finite or
/// already within [SMALL, BIG].
fn shift_for(max: f64) -> i32 {
    if !(max > 0.0 && max.is_finite()) || (SMALL..=BIG).contains(&max) {
        return 0;
    }
    // max = m * 2^e with 1 <= m < 2; subnormals are first brought into the normal range.
    let (x, extra) = if max < f64::MIN_POSITIVE {
        (max * (1u64 << 60) as f64, 60)
    } else {
        (max, 0)
    };
    let e = ((x.to_bits() >> 52) & 0x7ff) as i32 - 1023;
    -(e - extra)
}

// Keep each bin at its own power-of-two scale. A zero contributes to the
// segment count but must never choose a scale for a later nonzero bin.
#[derive(Clone, Copy, Default)]
struct Power {
    sum: f64,
    shift: i32,
}

impl Power {
    fn add(&mut self, re: f64, im: f64, shift: i32) {
        let peak = re.abs().max(im.abs());
        if peak == 0. {
            return;
        }
        let extra = shift_for(peak);
        let (a, b) = if extra == 0 {
            (re, im)
        } else {
            (scale2(re, extra), scale2(im, extra))
        };
        self.add_power(a * a + b * b, shift + extra);
    }

    // Add p × 2^(-2 shift) without materializing either unscaled square.
    fn add_power(&mut self, p: f64, shift: i32) {
        if p == 0. {
            return;
        }
        if self.sum == 0. || shift == self.shift {
            self.shift = shift;
            self.sum += p;
        } else if shift < self.shift {
            self.sum = scale2(self.sum, 2 * (shift - self.shift)) + p;
            self.shift = shift;
        } else {
            self.sum += scale2(p, 2 * (self.shift - shift));
        }
    }
}

// Leave the largest downward step for last. A nonzero binary64 result
// then has a normal intermediate (at least 2^-75 before the final 2^-1000
// factor), so restoring units cannot round twice in the subnormal range.
fn restore_rate_scale(x: f64, shift: i32) -> f64 {
    if shift < -1000 {
        scale2(scale2(x, shift + 1000), -1000)
    } else {
        scale2(x, shift)
    }
}

// Rounding in the FFT and window gain can carry a full-scale peak just
// over MAX. Only handle the roundoff neighborhood of the top finite value.
// Genuinely out-of-range values and densities keep their normal IEEE result.
fn restore_magnitude(v: f64, shift: i32) -> f64 {
    let result = scale2(v, -shift);
    if result.is_infinite()
        && v.is_finite()
        && v <= scale2(f64::MAX, shift) * (1. + 64. * f64::EPSILON)
    {
        f64::MAX
    } else {
        result
    }
}

// For unusually wide dynamic ranges a single scale can erase the small
// component before a pair of large terms cancels in the FFT. Split off
// samples more than 900 binary exponents below the large component and
// transform them separately. Both transforms remain linear up to the point
// where the complex components are recombined (before power or magnitude).
struct Residual {
    re: Vec<f64>,
    im: Vec<f64>,
    shift: i32,
}

fn transform(
    seg: &[f64],
    re: &mut [f64],
    im: &mut [f64],
    apply: impl Fn(&mut [f64], &mut [f64]),
) -> (i32, Option<Residual>) {
    let shift = shift_for(seg.iter().fold(0.0, |m: f64, v| m.max(v.abs())));
    let mut residual = None;
    if shift == 0 {
        re.copy_from_slice(seg);
    } else {
        let cutoff = if shift < 0 {
            scale2(1., -shift - 900)
        } else {
            0.
        };
        for (i, &v) in seg.iter().enumerate() {
            if v != 0. && v.abs() < cutoff {
                // cutoff <= 2^123. A fixed lift keeps even subnormals
                // normal while leaving ample headroom for the transform.
                let low = residual.get_or_insert_with(|| Residual {
                    re: vec![0.; seg.len()],
                    im: vec![0.; seg.len()],
                    shift: 256,
                });
                low.re[i] = scale2(v, low.shift);
                re[i] = 0.;
            } else {
                re[i] = scale2(v, shift);
            }
        }
        if let Some(low) = &mut residual {
            apply(&mut low.re, &mut low.im);
        }
    }
    im.fill(0.);
    apply(re, im);
    (shift, residual)
}

impl Residual {
    fn combine(&self, k: usize, a: f64, b: f64, shift: i32) -> (f64, f64, i32) {
        if a == 0. && b == 0. {
            return (self.re[k], self.im[k], self.shift);
        }
        let align = shift - self.shift;
        (
            a + scale2(self.re[k], align),
            b + scale2(self.im[k], align),
            shift,
        )
    }
}

/// Accumulate one-sided Welch powers. Scaling before each FFT protects
/// detrending and butterflies. Scaling per bin protects the squared norm.
pub struct Accumulator {
    window: Vec<f64>,
    detrend: Detrend,
    power: Vec<Power>,
    segments: usize,
    re: Vec<f64>,
    im: Vec<f64>,
}

impl Accumulator {
    pub fn new(segment: usize, window: Window, detrend: Detrend) -> Self {
        Self {
            window: window.coefficients(segment),
            detrend,
            power: vec![Power::default(); segment / 2 + 1],
            segments: 0,
            re: vec![0.0; segment],
            im: vec![0.0; segment],
        }
    }

    pub fn add(&mut self, seg: &[f64]) {
        self.add_scaled(seg, 0);
    }

    /// Add a segment given as its true values times 2^`pre`.
    fn add_scaled(&mut self, seg: &[f64], pre: i32) {
        let n = self.window.len();
        debug_assert_eq!(seg.len(), n);
        let (shift, residual) = transform(seg, &mut self.re, &mut self.im, |re, im| {
            detrend_window(re, &self.window, self.detrend);
            fft(re, im, false);
        });
        for (k, power) in self.power.iter_mut().enumerate() {
            let (a, b, s) = match &residual {
                Some(low) => low.combine(k, self.re[k], self.im[k], shift),
                None => (self.re[k], self.im[k], shift),
            };
            power.add(a, b, pre + s);
        }
        self.segments += 1;
    }

    /// The averaged one-sided spectrum. A tiny signal's PSD can underflow even
    /// when its amplitude is representable.
    pub fn finish(&self, rate: f64, scaling: Scaling) -> Vec<f64> {
        let n = self.window.len();
        let s1: f64 = self.window.iter().sum();
        let s2: f64 = self.window.iter().map(|w| w * w).sum();
        let m = self.segments.max(1) as f64;
        // The shifted rate is rate * 2^rate_shift. Undo its exponent together
        // with each bin's power shift so neither the denominator nor the
        // quotient can overflow before they cancel (#800).
        let rate_shift = shift_for(rate);
        let rate = scale2(rate, rate_shift);
        (0..=n / 2)
            .map(|k| {
                let Power { sum, shift } = self.power[k];
                let p = sum / m;
                let edge = k == 0 || k == n / 2;
                match scaling {
                    Scaling::Amplitude => {
                        restore_magnitude(p.sqrt() / s1 * if edge { 1.0 } else { 2.0 }, shift)
                    }
                    Scaling::Rms => restore_magnitude(
                        p.sqrt() / s1 * if edge { 1.0 } else { std::f64::consts::SQRT_2 },
                        shift,
                    ),
                    Scaling::Psd => restore_rate_scale(
                        p / (rate * s2) * if edge { 1.0 } else { 2.0 },
                        rate_shift - 2 * shift,
                    ),
                }
            })
            .collect()
    }

    pub fn segments(&self) -> usize {
        self.segments
    }

    pub fn enbw_hz(&self, rate: f64) -> f64 {
        let s1: f64 = self.window.iter().sum();
        let s2: f64 = self.window.iter().map(|w| w * w).sum();
        let shift = shift_for(rate);
        restore_rate_scale(scale2(rate, shift) * s2 / (s1 * s1), -shift)
    }
}

// Fit the line about the segment midpoint. Keep the mean in two parts
// through subtraction, even when it lies between adjacent floats.
fn detrend_window(re: &mut [f64], window: &[f64], detrend: Detrend) {
    let n = re.len() as f64;
    let (base, mean) = match detrend {
        Detrend::None => (0., 0.),
        _ => mean_parts(re),
    };
    let mid = (n - 1.) / 2.;
    let slope = if detrend == Detrend::Linear && n > 1. {
        let xy = sum(re
            .iter()
            .enumerate()
            .map(|(i, &v)| (i as f64 - mid) * ((v - base) - mean)));
        xy / (n * (n * n - 1.) / 12.)
    } else {
        0.
    };
    for (i, (v, &w)) in re.iter_mut().zip(window).enumerate() {
        *v = ((*v - base) - mean - slope * (i as f64 - mid)) * w;
    }
}

fn welch(samples: &[f64], rate: f64, params: Params) -> Result<Accumulator, SpectrumError> {
    check(rate, &params, samples.len())?;
    if samples.iter().any(|v| !v.is_finite()) {
        return Err(SpectrumError::NonFinite);
    }
    let n = params.segment;
    let mut acc = Accumulator::new(n, params.window, params.detrend);
    for s in segment_starts(samples.len(), n, params.overlap) {
        acc.add(&samples[s..s + n]);
    }
    Ok(acc)
}

/// Welch spectrum of an interval.
pub fn spectrum(samples: &[f64], rate: f64, params: Params) -> Result<Spectrum, SpectrumError> {
    let acc = welch(samples, rate, params)?;
    let n = params.segment;
    Ok(Spectrum {
        sample_rate_hz: rate,
        segment: n,
        segments: acc.segments(),
        resolution_hz: rate / n as f64,
        enbw_hz: acc.enbw_hz(rate),
        params,
        values: acc.finish(rate, params.scaling),
    })
}

/// Envelope (demodulation) spectrum (#661): per Welch segment, the samples' mean is removed, the band [low, high) is
/// kept as an analytic signal (bins outside it are zeroed, the negative frequencies dropped, the positive ones doubled:
/// a rectangular filter in the frequency domain of the segment), its magnitude is the envelope, and the envelope's
/// spectrum (mean removed, windowed, power averaged) is scaled as `spectrum` does. A carrier amplitude-modulated by
/// `1 + m sin(2 pi f t)` gives |A|m at f for a resolved sinusoidal carrier of amplitude A, 0 ≤ m ≤ 1 and
/// both sidebands inside the band. With amplitude scaling and resolved, bin-centered tones, divide
/// the envelope peak by the nonzero carrier peak from the original signal to recover the modulation index.
///
/// The band must keep at least two bins k with 0 < k < segment/2 and k * resolution in [low, high): with none the
/// envelope is empty, and with one it has constant magnitude, so either would show no modulation whatever the signal
/// (#760). Such a band is an error ([`SpectrumError::EnvelopeBandBins`]), not a spectrum of zeros.
pub fn envelope_spectrum(
    samples: &[f64],
    rate: f64,
    band: (f64, f64),
    params: Params,
) -> Result<Spectrum, SpectrumError> {
    check(rate, &params, samples.len())?;
    if samples.iter().any(|v| !v.is_finite()) {
        return Err(SpectrumError::NonFinite);
    }
    let (lo, hi) = band;
    if !(lo.is_finite() && hi.is_finite() && lo >= 0.0 && lo < hi && hi <= rate / 2.0) {
        return Err(SpectrumError::EnvelopeBand);
    }
    let params = Params {
        detrend: Detrend::Mean,
        ..params
    }; // the envelope always has its mean removed
    let n = params.segment;
    let df = rate / n as f64;
    // The bins the band keeps: the same predicate as the filter below. Fewer than two leave an envelope of constant
    // magnitude (or none), whose spectrum would be all zeros whatever the signal (#760).
    let keep = |k: usize| {
        let f = k as f64 * df;
        k > 0 && k < n / 2 && f >= lo && f < hi
    };
    let bins = (0..n).filter(|&k| keep(k)).count();
    if bins < 2 {
        return Err(SpectrumError::EnvelopeBandBins {
            bins,
            resolution_hz: df,
        });
    }
    let mut acc = Accumulator::new(n, params.window, Detrend::Mean);
    let (mut re, mut im) = (vec![0.0; n], vec![0.0; n]);
    let mut env = vec![0.0; n];
    for s in segment_starts(samples.len(), n, params.overlap) {
        let seg = &samples[s..s + n];
        let (mut pre, residual) = transform(seg, &mut re, &mut im, |re, im| {
            let (base, mean) = mean_parts(re);
            for r in re.iter_mut() {
                *r = (*r - base) - mean;
            }
            fft(re, im, false);
            for k in 0..n {
                let g = if keep(k) { 2.0 } else { 0.0 };
                re[k] *= g;
                im[k] *= g;
            }
        });
        if let Some(low) = residual {
            // The filter may have removed the entire high-amplitude component.
            if re.iter().chain(&im).all(|&x| x == 0.) {
                re = low.re;
                im = low.im;
                pre = low.shift;
            } else {
                // Leave headroom for the inverse FFT while recovering small
                // retained components that would underflow at the input scale.
                let common = pre + 800;
                for k in 0..n {
                    re[k] = scale2(re[k], 800) + scale2(low.re[k], common - low.shift);
                    im[k] = scale2(im[k], 800) + scale2(low.im[k], common - low.shift);
                }
                pre = common;
            }
        }
        fft(&mut re, &mut im, true);
        for (e, (a, b)) in env.iter_mut().zip(re.iter().zip(&im)) {
            *e = a.hypot(*b);
        }
        acc.add_scaled(&env, pre);
    }
    Ok(Spectrum {
        sample_rate_hz: rate,
        segment: n,
        segments: acc.segments(),
        resolution_hz: df,
        enbw_hz: acc.enbw_hz(rate),
        params,
        values: acc.finish(rate, params.scaling),
    })
}

/// Reduce `values` to at most `max_bins` runs of adjacent bins. Amplitude-like values are combined as the root of the
/// summed squares of displayed values. For physical power integrate PSD, or sum the unreduced squared
/// RMS bins and multiply by the original bin spacing divided by the equivalent noise bandwidth.
/// Densities (PSD) are the run's power divided by the width of
/// `factor` bins, so the reduced values times `factor` times the bin width integrate to the same power as before (#672).
/// Returns the reduced values and the factor (bins per output value); value j covers input bins
/// [j * factor, min((j + 1) * factor, n)): the last value may cover fewer than `factor`, and its density is still
/// divided by the full width, so that the sum stays exact.
pub fn reduce_bins(values: &[f64], scaling: Scaling, max_bins: usize) -> (Vec<f64>, usize) {
    if max_bins == 0 || values.len() <= max_bins {
        return (values.to_vec(), 1);
    }
    let factor = values.len().div_ceil(max_bins);
    let out = values
        .chunks(factor)
        .map(|c| match scaling {
            Scaling::Psd => {
                let sum = c.iter().sum::<f64>();
                if sum.is_infinite() && c.iter().all(|v| v.is_finite()) {
                    // A finite average can have an overflowing numerator.
                    let peak = c.iter().copied().fold(0., f64::max);
                    peak * (c.iter().map(|v| v / peak).sum::<f64>() / factor as f64)
                } else {
                    sum / factor as f64
                }
            }
            _ => {
                // A run of tiny (or huge) amplitudes is scaled by a power of two before squaring (#761).
                let e = shift_for(c.iter().fold(0.0, |m: f64, v| m.max(v.abs())));
                if e == 0 {
                    c.iter().map(|v| v * v).sum::<f64>().sqrt()
                } else {
                    let sq = c.iter().map(|v| scale2(*v, e)).map(|v| v * v).sum::<f64>();
                    scale2(sq.sqrt(), -e)
                }
            }
        })
        .collect();
    (out, factor)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Indicators {
    pub sample_count: usize,
    pub mean: f64,
    pub peak: f64,
    pub peak_to_peak: f64,
    pub rms: f64,
    /// peak / rms; NaN when rms is 0.
    pub crest_factor: f64,
    /// Population skewness m3 / m2^1.5 of the centred samples; NaN for a constant interval.
    pub skewness: f64,
    /// Pearson kurtosis m4 / m2^2 (3 for a normal distribution); NaN for a constant interval.
    pub kurtosis: f64,
}

/// Condition indicators and the common scaled moment implementation for centered segment values.
pub fn indicators(samples: &[f64]) -> Result<Indicators, SpectrumError> {
    moments(samples).map(|(i, _)| i)
}

pub(crate) fn moments(samples: &[f64]) -> Result<(Indicators, f64), SpectrumError> {
    if samples.is_empty() || samples.len() > MAX_SPECTRUM_SAMPLES {
        return Err(SpectrumError::TooManySamples(samples.len()));
    }
    if samples.iter().any(|v| !v.is_finite()) {
        return Err(SpectrumError::NonFinite);
    }
    let n = samples.len() as f64;
    let (mut lo, mut hi, mut peak) = (f64::INFINITY, f64::NEG_INFINITY, 0.0f64);
    for &v in samples {
        lo = lo.min(v);
        hi = hi.max(v);
        peak = peak.max(v.abs());
    }
    // Sums run on the samples scaled by a power of two that brings the peak near 1: exact (no rounding), and squares
    // of very small or very large recordings neither underflow nor overflow. Shape measures are scale-invariant;
    // mean and RMS are scaled back.
    let e = if peak > 0.0 {
        peak.log2().floor() as i32
    } else {
        0
    };
    let up = |v: f64, k: i32| v * 2f64.powi(k / 2) * 2f64.powi(k - k / 2);
    let base = up(origin(lo, hi), -e);
    let (mut s, mut c, mut sq, mut csq) = (0.0, 0.0, 0.0, 0.0);
    for &v in samples {
        let y = up(v, -e);
        neumaier(&mut s, &mut c, y - base);
        neumaier(&mut sq, &mut csq, y * y);
    }
    let mean_y = (s + c) / n;
    let mean = up(base + mean_y, e);
    let scaled_rms = ((sq + csq) / n).sqrt();
    let rms = up(scaled_rms, e);
    let (mut m2, mut c2, mut m3, mut c3, mut m4, mut c4) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for &v in samples {
        let d = (up(v, -e) - base) - mean_y;
        let d2 = d * d;
        neumaier(&mut m2, &mut c2, d2);
        neumaier(&mut m3, &mut c3, d2 * d);
        neumaier(&mut m4, &mut c4, d2 * d2);
    }
    let (m2, m3, m4) = ((m2 + c2) / n, (m3 + c3) / n, (m4 + c4) / n);
    let (skewness, kurtosis) = if m2 > 0.0 {
        (m3 / m2.powf(1.5), m4 / (m2 * m2))
    } else {
        (f64::NAN, f64::NAN)
    };
    Ok((
        Indicators {
            sample_count: samples.len(),
            mean,
            peak,
            peak_to_peak: hi - lo,
            rms,
            // Both sides must be at the same scale before the final
            // conversion to channel units rounds subnormal RMS values.
            crest_factor: if scaled_rms > 0.0 {
                up(peak, -e) / scaled_rms
            } else {
                f64::NAN
            },
            skewness,
            kurtosis,
        },
        up(m2.sqrt(), e),
    ))
}

/// Integrate an existing PSD over each half-open band. A band with no
/// bins gives NaN. For samples whose density would round to zero or
/// infinity, use [`band_rms_from_samples`] before that information is lost.
pub fn band_rms(psd: &Spectrum, bands: &[(f64, f64)]) -> Result<Vec<f64>, SpectrumError> {
    if psd.params.scaling != Scaling::Psd {
        return Err(SpectrumError::Name(
            "scaling for band RMS",
            psd.params.scaling.name().to_owned(),
        ));
    }
    let df = psd.resolution_hz;
    integrate_bands(bands, df, psd.values.len(), df, |k| {
        let v = psd.values[k];
        let shift = shift_for(v) / 2;
        Power {
            sum: scale2(v, 2 * shift),
            shift,
        }
    })
}

/// Welch RMS in each half-open band, using the same parameters as a PSD
/// spectrum. Integrate the scaled powers directly. In PSD × bin width the
/// sample rate cancels, leaving 1 / (segments × segment length × Σ w²).
pub fn band_rms_from_samples(
    samples: &[f64],
    rate: f64,
    params: Params,
    bands: &[(f64, f64)],
) -> Result<Vec<f64>, SpectrumError> {
    if params.scaling != Scaling::Psd {
        return Err(SpectrumError::Name(
            "scaling for band RMS",
            params.scaling.name().to_owned(),
        ));
    }
    let acc = welch(samples, rate, params)?;
    let n = params.segment;
    let s2: f64 = acc.window.iter().map(|w| w * w).sum();
    let weight = 1. / (acc.segments as f64 * n as f64 * s2);
    integrate_bands(bands, rate / n as f64, acc.power.len(), weight, |k| {
        let mut p = acc.power[k];
        if k != 0 && k != n / 2 {
            p.sum *= 2.;
        }
        p
    })
}

fn integrate_bands(
    bands: &[(f64, f64)],
    df: f64,
    bins: usize,
    weight: f64,
    power: impl Fn(usize) -> Power,
) -> Result<Vec<f64>, SpectrumError> {
    // Search on the actual bin centers. Dividing the endpoints by df and
    // rounding can move a boundary across a bin.
    let first = |hz: f64| {
        let (mut lo, mut hi) = (0, bins);
        while lo < hi {
            let k = lo + (hi - lo) / 2;
            if k as f64 * df < hz {
                lo = k + 1;
            } else {
                hi = k;
            }
        }
        lo
    };
    let shift = shift_for(weight) / 2;
    let scaled_weight = scale2(weight, 2 * shift);
    bands
        .iter()
        .map(|&(lo, hi)| {
            if !(lo.is_finite() && hi.is_finite() && lo >= 0. && lo < hi) {
                return Err(SpectrumError::Band);
            }
            let range = first(lo)..first(hi);
            if range.is_empty() {
                return Ok(f64::NAN);
            }
            let mut total = Power::default();
            for k in range {
                let p = power(k);
                total.add_power(p.sum, p.shift);
            }
            Ok(restore_magnitude(
                (total.sum * scaled_weight).sqrt(),
                total.shift + shift,
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(n: usize, rate: f64, f: f64, a: f64, phase: f64) -> Vec<f64> {
        (0..n)
            .map(|i| a * (2.0 * PI * f * i as f64 / rate + phase).sin())
            .collect()
    }

    fn params(segment: usize, window: Window, scaling: Scaling) -> Params {
        Params {
            segment,
            overlap: 0.5,
            window,
            scaling,
            detrend: Detrend::Mean,
        }
    }

    fn close(a: f64, b: f64, rel: f64) -> bool {
        (a - b).abs() <= rel * b.abs().max(1e-300)
    }

    #[test]
    fn extreme_crest_factor_uses_unrounded_rms() {
        let tiny = f64::from_bits(1);
        for n in [2, 9] {
            let mut x = vec![0.; n];
            x[0] = tiny;
            let i = indicators(&x).unwrap();
            assert!(close(i.crest_factor, (n as f64).sqrt(), 1e-14), "{i:?}");
        }
        assert!(indicators(&[0., -0.]).unwrap().crest_factor.is_nan());
    }

    #[test]
    fn extreme_band_rms_survives_unrepresentable_psd() {
        let mut p = params(4096, Window::Hann, Scaling::Psd);
        p.overlap = 0.;
        let bands = [(127., 130.), (130.1, 130.9), (200., 100.)];
        for a in [1e-200, 1., 1e200] {
            let mut samples = tone(4096, 4096., 128., a, 0.);
            samples.resize(8192, 0.);
            let rms = band_rms_from_samples(&samples, 4096., p, &bands[..2]).unwrap();
            // The Hann main lobe holds the whole tone. Averaging power
            // with one silent segment gives (A² / 2) / 2.
            assert!(close(rms[0] / a, 0.5, 1e-12), "{a:e}: {rms:?}");
            assert!(rms[1].is_nan());
        }
    }

    #[test]
    fn integrated_power_counts_dc_and_nyquist_once() {
        let mut p = params(1024, Window::Rectangular, Scaling::Psd);
        p.detrend = Detrend::None;
        let bands = [(0., 1.), (1., 512.), (512., 513.), (0., 513.)];
        for a in [1e-200, 1., 1e200] {
            let x = [3. * a, a].repeat(512);
            let b = band_rms_from_samples(&x, 1024., p, &bands).unwrap();
            for (r, expected) in b.iter().zip([2., 0., 1., 5f64.sqrt()]) {
                assert!(close(r / a, expected, 1e-13));
            }
        }
        assert_eq!(
            band_rms_from_samples(&[0.; 1024], 1024., p, &[(10., 10.)]),
            Err(SpectrumError::Band)
        );
    }

    #[test]
    fn extreme_band_rms_of_representable_densities() {
        let p = params(1024, Window::Rectangular, Scaling::Psd);
        let mut s = spectrum(&[0.; 1024], 2048., p).unwrap();
        s.values[2] = f64::MAX;
        s.values[3] = f64::MAX;
        let rms = band_rms(&s, &[(4., 8.)]).unwrap();
        assert!(close(rms[0] / f64::MAX.sqrt(), 2., 1e-14));
        s.resolution_hz = 0.25;
        s.values[2] = f64::from_bits(1);
        let rms = band_rms(&s, &[(0.5, 0.75)]).unwrap();
        assert_eq!(rms[0], f64::from_bits(1).sqrt() / 2.);
    }

    #[test]
    fn shape_uses_relative_residuals() {
        let flat = indicators(&[0.1; 3]).unwrap();
        assert_eq!(flat.mean, 0.1);
        assert!(flat.skewness.is_nan() && flat.kurtosis.is_nan());
        for v in [1e8_f64, -1e8, 1e-200, 1e300] {
            let i = indicators(&[v, v.next_up()]).unwrap();
            assert_eq!(i.skewness, 0.);
            assert_eq!(i.kurtosis, 1.);
        }
        let i = indicators(&[1e9, 1., 1., 1.]).unwrap();
        assert!(close(i.kurtosis, 7. / 3., 1e-14));
    }

    #[test]
    fn detrend_constant_ramp_and_dc_power() {
        for window in [Window::Rectangular, Window::Hann] {
            let mut p = params(4096, window, Scaling::Amplitude);
            for mode in [Detrend::Mean, Detrend::Linear] {
                p.detrend = mode;
                let s = spectrum(&[100_000_000.1; 8192], 4096., p).unwrap();
                assert!(s.values.iter().all(|&x| x == 0.));
            }
            let ramp: Vec<_> = (0..4096).map(|i| 1e8 + i as f64 / 1024.).collect();
            assert!(spectrum(&ramp, 4096., p)
                .unwrap()
                .values
                .iter()
                .all(|&x| x == 0.));
            // Exact bin 1024 cosine one representable step above and below a large baseline.
            let a = 1e8_f64;
            let x = [a.next_up(), a, a.next_down(), a].repeat(2048);
            p.detrend = Detrend::Mean;
            let s = spectrum(&x, 4096., p).unwrap();
            assert!(close(s.values[1024], a.next_up() - a, 1e-12));
            p.detrend = Detrend::None;
            p.scaling = Scaling::Psd;
            let dc = spectrum(&[2.; 4096], 4096., p).unwrap();
            assert!(close(dc.values.iter().sum(), 4., 1e-12));
        }
    }

    #[test]
    fn extreme_finite_samples_can_be_detrended() {
        // Symmetry about the midpoint gives a zero slope. After centering,
        // each four-sample period is a pure cosine with a quarter-cycle bin.
        let x = [0., f64::MAX, f64::MAX, 0.].repeat(256);
        let mut p = params(1024, Window::Rectangular, Scaling::Amplitude);
        for detrend in [Detrend::Mean, Detrend::Linear] {
            p.detrend = detrend;
            let bins = spectrum(&x, 4096., p).unwrap().values;
            assert!(bins.iter().all(|v| v.is_finite()));
            assert!(close(
                bins[256] / f64::MAX,
                std::f64::consts::FRAC_1_SQRT_2,
                1e-14
            ));
        }
    }

    #[test]
    fn tiny_amplitude_and_window_gain() {
        let mut p = params(4096, Window::Hann, Scaling::Amplitude);
        p.overlap = 0.;
        for a in [1., 1e-200] {
            let mut x = tone(4096, 4096., 128., a, 0.);
            let s = spectrum(&x, 4096., p).unwrap();
            assert!(close(s.values[128], a, 1e-12));
            assert!(close(
                reduce_bins(&s.values, p.scaling, 1).0[0],
                a * 1.5_f64.sqrt(),
                1e-12
            ));
            let rms = spectrum(
                &x,
                4096.,
                Params {
                    scaling: Scaling::Rms,
                    ..p
                },
            )
            .unwrap();
            assert!(close(rms.values[128], a / 2f64.sqrt(), 1e-12));
            let psd = spectrum(
                &x,
                4096.,
                Params {
                    scaling: Scaling::Psd,
                    ..p
                },
            )
            .unwrap();
            assert!(close(psd.values.iter().sum(), a * a / 2., 1e-12));
            x.extend(tone(4096, 4096., 128., 1., 0.));
            assert!(close(
                spectrum(&x, 4096., p).unwrap().values[128],
                ((1. + a * a) / 2.).sqrt(),
                1e-12
            ));
        }
    }

    #[test]
    fn envelope_band_support_and_carrier_amplitude() {
        let p = params(4096, Window::Hann, Scaling::Amplitude);
        for a in [1e-200, 1., 3., -3.] {
            let mut x = tone(4096, 4096., 800., a, 0.);
            for (v, c) in x.iter_mut().zip(tone(4096, 4096., 32., 0.2, 0.)) {
                *v *= 1. + c;
            }
            let e = envelope_spectrum(&x, 4096., (700., 900.), p).unwrap();
            let carrier = spectrum(&x, 4096., p).unwrap().values[800];
            assert!(close(carrier, a.abs(), 1e-11));
            assert!(close(e.values[32], a.abs() * 0.2, 1e-11));
            assert!(close(e.values[32] / carrier, 0.2, 1e-11));
        }
    }

    #[test]
    fn bin_centred_tone_gives_its_amplitude_in_every_window() {
        // 160 Hz at 5120 Hz with 1024-sample segments: bin 32 exactly
        let x = tone(16384, 5120.0, 160.0, 0.7, 0.3);
        for w in [
            Window::Rectangular,
            Window::Hann,
            Window::Hamming,
            Window::BlackmanHarris,
            Window::FlatTop,
        ] {
            let s = spectrum(&x, 5120.0, params(1024, w, Scaling::Amplitude)).unwrap();
            let k = s
                .values
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .unwrap()
                .0;
            assert_eq!(k, 32, "{w:?}");
            assert!(close(s.values[32], 0.7, 1e-9), "{w:?}: {}", s.values[32]);
            assert!(close(s.resolution_hz, 5.0, 0.0));
            let r = spectrum(&x, 5120.0, params(1024, w, Scaling::Rms)).unwrap();
            assert!(close(r.values[32], 0.7 / 2f64.sqrt(), 1e-9));
        }
    }

    #[test]
    fn flat_top_keeps_the_amplitude_of_a_tone_between_bins() {
        let x = tone(16384, 5120.0, 162.5, 1.0, 0.0); // half a bin off
        let s = spectrum(
            &x,
            5120.0,
            params(1024, Window::FlatTop, Scaling::Amplitude),
        )
        .unwrap();
        let peak = s.values.iter().cloned().fold(0.0, f64::max);
        assert!((20.0 * peak.log10()).abs() < 0.02, "{peak}"); // < 0.02 dB
        let h = spectrum(&x, 5120.0, params(1024, Window::Hann, Scaling::Amplitude)).unwrap();
        let hp = h.values.iter().cloned().fold(0.0, f64::max);
        assert!(20.0 * hp.log10() < -1.0); // Hann loses about 1.4 dB there
    }

    #[test]
    fn psd_satisfies_parseval_for_every_window() {
        // pseudo-random noise (a fixed linear congruential sequence), mean removed
        let mut state = 12345u64;
        let x: Vec<f64> = (0..65536)
            .map(|_| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (state >> 11) as f64 / (1u64 << 53) as f64 - 0.5
            })
            .collect();
        let mean = x.iter().sum::<f64>() / x.len() as f64;
        let var = x.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / x.len() as f64;
        for w in [
            Window::Rectangular,
            Window::Hann,
            Window::Hamming,
            Window::BlackmanHarris,
            Window::FlatTop,
        ] {
            let s = spectrum(&x, 1000.0, params(1024, w, Scaling::Psd)).unwrap();
            let total: f64 = s.values.iter().sum::<f64>() * s.resolution_hz;
            assert!(close(total, var, 0.02), "{w:?}: {total} vs {var}");
            // white noise: flat at variance / (rate / 2)
            let mid: f64 = s.values[100..400].iter().sum::<f64>() / 300.0;
            assert!(close(mid, var / 500.0, 0.05), "{w:?}: {mid}");
        }
        // rectangular window, no overlap, one segment: exact Parseval
        let s = spectrum(
            &x[..1024],
            1000.0,
            Params {
                overlap: 0.0,
                ..params(1024, Window::Rectangular, Scaling::Psd)
            },
        )
        .unwrap();
        let m = x[..1024].iter().sum::<f64>() / 1024.0;
        let v = x[..1024].iter().map(|a| (a - m) * (a - m)).sum::<f64>() / 1024.0;
        assert!(close(
            s.values.iter().sum::<f64>() * s.resolution_hz,
            v,
            1e-12
        ));
    }

    #[test]
    fn enbw_matches_the_known_window_values() {
        for (w, bins) in [
            (Window::Rectangular, 1.0),
            (Window::Hann, 1.5),
            (Window::Hamming, 1.3628),
            (Window::BlackmanHarris, 2.0044),
            (Window::FlatTop, 3.7702),
        ] {
            let acc = Accumulator::new(4096, w, Detrend::None);
            assert!(
                close(acc.enbw_hz(4096.0), bins, 1e-3),
                "{w:?}: {}",
                acc.enbw_hz(4096.0)
            );
        }
    }

    #[test]
    fn detrending_removes_offsets_and_ramps() {
        let n = 4096;
        let ramp: Vec<f64> = (0..n).map(|i| 5.0 + 0.01 * i as f64).collect();
        let lin = spectrum(
            &ramp,
            1000.0,
            Params {
                detrend: Detrend::Linear,
                ..params(1024, Window::Hann, Scaling::Amplitude)
            },
        )
        .unwrap();
        assert!(lin.values.iter().all(|v| v.abs() < 1e-9));
        let mean = spectrum(
            &vec![3.0; n],
            1000.0,
            params(1024, Window::Hann, Scaling::Amplitude),
        )
        .unwrap();
        assert!(mean.values.iter().all(|v| v.abs() < 1e-12));
        let none = spectrum(
            &vec![3.0; n],
            1000.0,
            Params {
                detrend: Detrend::None,
                ..params(1024, Window::Rectangular, Scaling::Amplitude)
            },
        )
        .unwrap();
        assert!(close(none.values[0], 3.0, 1e-12)); // DC is not doubled
    }

    #[test]
    fn heavy_overlap_is_refused_before_any_work() {
        let x = vec![0.0; 1 << 22];
        let p = Params {
            segment: 1 << 17,
            overlap: 0.99999,
            window: Window::Hann,
            scaling: Scaling::Amplitude,
            detrend: Detrend::Mean,
        };
        assert!(matches!(
            spectrum(&x, 1000.0, p),
            Err(SpectrumError::TooMuchWork { .. })
        ));
        assert!(matches!(
            envelope_spectrum(&x, 1000.0, (10.0, 100.0), p),
            Err(SpectrumError::TooMuchWork { .. })
        ));
        assert_eq!(segment_step(1 << 17, 0.99999), 1);
        assert_eq!(segment_step(1024, 0.5), 512);
        // the largest interval at half overlap with the largest segment stays within the budget
        assert!(spectrum(&x, 1000.0, Params { overlap: 0.5, ..p }).is_ok());
    }

    #[test]
    fn segments_and_refusals() {
        assert_eq!(
            segment_starts(4096, 1024, 0.5),
            vec![0, 512, 1024, 1536, 2048, 2560, 3072]
        );
        assert_eq!(segment_starts(4096, 1024, 0.0), vec![0, 1024, 2048, 3072]);
        assert_eq!(segment_starts(1000, 1024, 0.5), Vec::<usize>::new());
        let x = vec![0.0; 2048];
        let p = params(1024, Window::Hann, Scaling::Amplitude);
        assert_eq!(
            spectrum(&x, 1000.0, Params { segment: 1000, ..p }),
            Err(SpectrumError::Segment(1000))
        );
        assert_eq!(
            spectrum(
                &x,
                1000.0,
                Params {
                    segment: 1 << 18,
                    ..p
                }
            ),
            Err(SpectrumError::Segment(1 << 18))
        );
        assert_eq!(
            spectrum(&x, 1000.0, Params { overlap: 1.0, ..p }),
            Err(SpectrumError::Overlap)
        );
        assert_eq!(spectrum(&x, 0.0, p), Err(SpectrumError::SampleRate));
        assert_eq!(
            spectrum(&x[..512], 1000.0, p),
            Err(SpectrumError::TooFewSamples {
                samples: 512,
                segment: 1024
            })
        );
        let mut bad = x.clone();
        bad[7] = f64::NAN;
        assert_eq!(spectrum(&bad, 1000.0, p), Err(SpectrumError::NonFinite));
        assert!(
            Window::parse("kaiser").is_err()
                && Scaling::parse("db").is_err()
                && Detrend::parse("x").is_err()
        );
        assert_eq!(spectrum(&x, 1000.0, p).unwrap().values.len(), 513);
    }

    #[test]
    fn default_and_requested_segments() {
        assert_eq!(default_segment(1000.0, 1 << 20), 1024);
        assert_eq!(default_segment(5120.0, 1 << 20), 8192);
        assert_eq!(default_segment(64000.0, 1 << 20), 65536);
        assert_eq!(default_segment(1_000_000.0, 1 << 22), MAX_SEGMENT);
        assert_eq!(default_segment(5120.0, 3000), 2048); // capped by the interval
        assert_eq!(default_segment(5120.0, 10), MIN_SEGMENT);
        assert_eq!(segment_for_resolution(5120.0, 1.25).unwrap(), 4096);
        assert_eq!(segment_for_resolution(5120.0, 5.0).unwrap(), 1024);
        assert!(segment_for_resolution(5120.0, 0.001).is_err());
        assert_eq!(segment_for_lines(3200).unwrap(), 8192);
        assert_eq!(segment_for_lines(400).unwrap(), 1024);
        assert_eq!(
            segment_for_lines(100_000).unwrap_err(),
            SpectrumError::Segment(262144)
        );
    }

    #[test]
    fn indicators_match_closed_forms() {
        // a sine over whole periods: crest factor sqrt(2), skewness 0, kurtosis 1.5
        let x = tone(10000, 10000.0, 50.0, 2.0, 0.1);
        let i = indicators(&x).unwrap();
        assert!(close(i.rms, 2.0 / 2f64.sqrt(), 1e-9));
        assert!(close(i.crest_factor, 2f64.sqrt(), 1e-4));
        assert!(i.skewness.abs() < 1e-9);
        assert!(close(i.kurtosis, 1.5, 1e-9));
        assert!(close(i.peak_to_peak, 4.0, 1e-4));
        // a square wave: crest factor 1, kurtosis 1
        let sq: Vec<f64> = (0..1000)
            .map(|k| if k % 2 == 0 { 1.0 } else { -1.0 })
            .collect();
        let j = indicators(&sq).unwrap();
        assert!(close(j.crest_factor, 1.0, 1e-12) && close(j.kurtosis, 1.0, 1e-12));
        // one impulse in zeros: high kurtosis, known value (n - 3 + 3 / n ... exact: computed from moments)
        let mut imp = vec![0.0; 1000];
        imp[500] = 1.0;
        let k = indicators(&imp).unwrap();
        let (n, p) = (1000.0f64, 0.001f64);
        let m2 = p * (1.0 - p);
        let m4 = p * (1.0 - p).powi(4) + (1.0 - p) * p.powi(4);
        assert!(
            close(k.kurtosis, m4 / (m2 * m2), 1e-9) && k.kurtosis > 900.0,
            "{} {}",
            k.kurtosis,
            n
        );
        // constant: no shape
        let c = indicators(&[2.0; 10]).unwrap();
        assert!(c.skewness.is_nan() && c.kurtosis.is_nan() && close(c.crest_factor, 1.0, 0.0));
        assert!(indicators(&[0.0; 4]).unwrap().crest_factor.is_nan());
        // subnormal and huge scales: the same shape as at unit scale, RMS and mean scaled exactly
        let unit = indicators(&x).unwrap();
        for scale in [1e-310, 5e-324 * 2f64.powi(20), 1e300] {
            let y: Vec<f64> = x.iter().map(|v| v * scale).collect();
            let i = indicators(&y).unwrap();
            assert!(
                close(i.rms, unit.rms * scale, 1e-6),
                "{scale}: {} vs {}",
                i.rms,
                unit.rms * scale
            );
            assert!(
                close(i.crest_factor, unit.crest_factor, 1e-6)
                    && close(i.kurtosis, unit.kurtosis, 1e-6),
                "{scale}"
            );
        }
        assert_eq!(indicators(&[f64::INFINITY]), Err(SpectrumError::NonFinite));
        // signed zero counts as zero, bit-exact input is not altered
        assert_eq!(indicators(&[-0.0, 0.0]).unwrap().peak, 0.0);
    }

    #[test]
    fn band_rms_of_two_tones() {
        let mut x = tone(65536, 4096.0, 100.0, 1.0, 0.0);
        for (i, v) in tone(65536, 4096.0, 1000.0, 0.5, 0.2).iter().enumerate() {
            x[i] += v;
        }
        let s = spectrum(&x, 4096.0, params(4096, Window::Hann, Scaling::Psd)).unwrap();
        let b = band_rms(
            &s,
            &[
                (50.0, 200.0),
                (900.0, 1100.0),
                (2000.0, 2001.0),
                (3000.0, 3000.5),
            ],
        )
        .unwrap();
        assert!(close(b[0], 1.0 / 2f64.sqrt(), 1e-3), "{}", b[0]);
        assert!(close(b[1], 0.5 / 2f64.sqrt(), 1e-3), "{}", b[1]);
        assert!(b[2] < 1e-6);
        assert!(b[3].is_nan()); // above the Nyquist frequency (2048 Hz): no bin
        assert!(band_rms(&s, &[(10.0, 5.0)]).is_err());
        let a = spectrum(&x, 4096.0, params(4096, Window::Hann, Scaling::Amplitude)).unwrap();
        assert!(band_rms(&a, &[(0.0, 1.0)]).is_err());
    }

    #[test]
    fn envelope_spectrum_recovers_the_modulation() {
        // a 3000 Hz carrier, amplitude-modulated at 90 Hz with depth 0.4, plus a strong low-frequency tone outside the
        // band that the plain spectrum would show and the envelope must not
        let (rate, n) = (16384.0, 65536);
        let x: Vec<f64> = (0..n)
            .map(|i| {
                let t = i as f64 / rate;
                (1.0 + 0.4 * (2.0 * PI * 90.0 * t).sin()) * (2.0 * PI * 3000.0 * t).sin()
                    + 5.0 * (2.0 * PI * 25.0 * t).sin()
            })
            .collect();
        let p = Params {
            segment: 16384,
            overlap: 0.5,
            window: Window::FlatTop,
            scaling: Scaling::Amplitude,
            detrend: Detrend::Mean,
        };
        let e = envelope_spectrum(&x, rate, (2000.0, 4000.0), p).unwrap();
        let k90 = (90.0 / e.resolution_hz).round() as usize;
        assert!(close(e.values[k90], 0.4, 2e-3), "{}", e.values[k90]);
        let k25 = (25.0 / e.resolution_hz).round() as usize;
        assert!(e.values[k25] < 1e-3, "{}", e.values[k25]);
        let top = e
            .values
            .iter()
            .enumerate()
            .skip(2)
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap()
            .0;
        assert_eq!(top, k90);
        // without modulation, nothing but leakage
        let c: Vec<f64> = (0..n)
            .map(|i| (2.0 * PI * 3000.0 * i as f64 / rate).sin())
            .collect();
        let flat = envelope_spectrum(&c, rate, (2000.0, 4000.0), p).unwrap();
        assert!(flat.values.iter().skip(2).all(|v| *v < 1e-3));
        for band in [
            (4000.0, 2000.0),
            (-1.0, 100.0),
            (100.0, 9000.0),
            (f64::NAN, 1.0),
        ] {
            assert_eq!(
                envelope_spectrum(&x, rate, band, p).unwrap_err(),
                SpectrumError::EnvelopeBand
            );
        }
    }

    #[test]
    fn unreduced_magnitudes_and_integrated_psd_agree_at_both_edges() {
        // DC 2, Nyquist 3, cosine of peak amplitude 1 at rate / 4.
        // Each period has mean square (36 + 1 + 16 + 1) / 4 = 13.5.
        let x = [6., -1., 4., -1.].repeat(16);
        for (window, enbw) in [(Window::Rectangular, 4.), (Window::Hann, 6.)] {
            let measure = |scaling| {
                spectrum(
                    &x,
                    256.,
                    Params {
                        segment: 64,
                        overlap: 0.,
                        window,
                        scaling,
                        detrend: Detrend::None,
                    },
                )
                .unwrap()
            };
            let psd = measure(Scaling::Psd);
            assert_eq!(psd.resolution_hz, 4.);
            assert!(close(psd.enbw_hz, enbw, 1e-12));
            assert!(close(psd.values.iter().sum::<f64>() * 4., 13.5, 1e-12));
            for scaling in [Scaling::Rms, Scaling::Amplitude] {
                let s = measure(scaling);
                let sum: f64 = s
                    .values
                    .iter()
                    .enumerate()
                    .map(|(k, a)| {
                        if scaling == Scaling::Amplitude && k != 0 && k != s.segment / 2 {
                            a * a / 2.
                        } else {
                            a * a
                        }
                    })
                    .sum();
                assert!(close(sum * s.resolution_hz / s.enbw_hz, 13.5, 1e-12));
            }
            // The final group includes Nyquist and has only three of five bins.
            let (reduced, factor) = reduce_bins(&psd.values, Scaling::Psd, 8);
            assert_eq!(factor, 5);
            assert!(close(
                reduced.iter().sum::<f64>() * (factor as f64 * 4.),
                13.5,
                1e-12
            ));
        }
    }

    #[test]
    fn bin_reduction_keeps_total_power() {
        let v: Vec<f64> = (0..1025).map(|k| k as f64).collect();
        let (r, f) = reduce_bins(&v, Scaling::Psd, 100);
        assert_eq!(f, 11);
        assert_eq!(r.len(), 94);
        // integrated power: reduced densities times the reduced width (11 bins) equal the original sum (#672)
        assert!(close(
            r.iter().sum::<f64>() * 11.0,
            v.iter().sum::<f64>(),
            1e-12
        ));
        assert!(close(r[0], (0..11).sum::<i32>() as f64 / 11.0, 1e-15)); // a full run: the mean density
        assert!(close(r[93], (1023..1025).sum::<i32>() as f64 / 11.0, 1e-15)); // the short last run: 2 bins
        let (a, _) = reduce_bins(&v, Scaling::Amplitude, 100);
        assert!(close(
            a.iter().map(|x| x * x).sum::<f64>(),
            v.iter().map(|x| x * x).sum::<f64>(),
            1e-12
        ));
        assert_eq!(reduce_bins(&v, Scaling::Psd, 2000).1, 1);
    }

    fn hann(segment: usize, scaling: Scaling) -> Params {
        Params {
            segment,
            overlap: 0.0,
            window: Window::Hann,
            scaling,
            detrend: Detrend::Mean,
        }
    }

    fn cosine(n: usize, bin: f64, a: f64) -> Vec<f64> {
        (0..n)
            .map(|i| a * (2.0 * PI * bin * i as f64 / n as f64).cos())
            .collect()
    }

    /// Unscaled accumulation with the same detrending, to isolate the effect of scaling.
    fn plain_spectrum(x: &[f64], p: Params) -> Vec<f64> {
        let n = p.segment;
        let w = p.window.coefficients(n);
        let mut power = vec![0.0; n / 2 + 1];
        let starts = segment_starts(x.len(), n, p.overlap);
        for &s in &starts {
            let seg = &x[s..s + n];
            let mut re = seg.to_vec();
            detrend_window(&mut re, &w, p.detrend);
            let mut im = vec![0.0; n];
            fft(&mut re, &mut im, false);
            for k in 0..=n / 2 {
                power[k] += re[k] * re[k] + im[k] * im[k];
            }
        }
        let s1: f64 = w.iter().sum();
        let s2: f64 = w.iter().map(|v| v * v).sum();
        let m = starts.len().max(1) as f64;
        (0..=n / 2)
            .map(|k| {
                let q = power[k] / m;
                let edge = k == 0 || k == n / 2;
                match p.scaling {
                    Scaling::Amplitude => q.sqrt() / s1 * if edge { 1.0 } else { 2.0 },
                    Scaling::Rms => {
                        q.sqrt() / s1 * if edge { 1.0 } else { std::f64::consts::SQRT_2 }
                    }
                    Scaling::Psd => q / (4096.0 * s2) * if edge { 1.0 } else { 2.0 },
                }
            })
            .collect()
    }

    // Rectangular window, n=16. DC and Nyquist have power density 16 A² / rate,
    // a cosine at n/4 has 8 A² / rate, and the bandwidth is rate / 16.
    fn rectangular_psd(x: &[f64], rate: f64) -> Spectrum {
        spectrum(
            x,
            rate,
            Params {
                segment: 16,
                overlap: 0.0,
                window: Window::Rectangular,
                scaling: Scaling::Psd,
                detrend: Detrend::None,
            },
        )
        .unwrap()
    }

    #[test]
    fn psd_combines_rate_and_signal_exponents_before_restoring_units() {
        let huge = 2f64.powi(1020);
        let tiny = f64::from_bits(1);
        for (rate, a, edge, middle) in [
            (huge, 1., 2f64.powi(-1016), 2f64.powi(-1017)),
            (huge, 2f64.powi(500), 2f64.powi(-16), 2f64.powi(-17)),
            (f64::MIN_POSITIVE, 2f64.powi(-512), 4., 2.),
            (tiny, 2f64.powi(-539), 1., 0.5),
            (huge, 2f64.powi(-29), tiny, 0.),
            (tiny, 1., f64::INFINITY, f64::INFINITY),
        ] {
            for (pattern, bin, expected) in [
                ([a; 4], 0, edge),
                ([a, -a, a, -a], 8, edge),
                ([a, 0., -a, 0.], 4, middle),
                ([0.; 4], 0, 0.),
            ] {
                let out = rectangular_psd(&pattern.repeat(4), rate);
                for (k, got) in out.values.iter().enumerate() {
                    let want: f64 = if k == bin { expected } else { 0. };
                    assert_eq!(
                        got.to_bits(),
                        want.to_bits(),
                        "rate={rate:e} signal={pattern:?} k={k}"
                    );
                }
            }
        }
    }

    #[test]
    fn enbw_keeps_representable_extreme_rates() {
        for rate in [
            2f64.powi(1020),
            f64::MAX,
            f64::MIN_POSITIVE,
            f64::from_bits(1),
        ] {
            let out = rectangular_psd(&[1.; 16], rate);
            assert_eq!(out.enbw_hz.to_bits(), (rate / 16.).to_bits());
        }
    }

    #[test]
    fn psd_rounds_into_the_subnormal_range_once() {
        // DC in units of 2^-1074 is 20547809² / 2^48, just below 1.5.
        // Rounding 20 binary places early would make this a tie and return 2 units.
        let a = 20_547_809.0 * 2f64.powi(-53);
        let out = rectangular_psd(&[a; 16], 2f64.powi(1020));
        assert_eq!(out.values[0].to_bits(), 1);
    }

    #[test]
    fn ordinary_scaling_matches_plain_accumulation_bitwise() {
        let mut seed = 761u64;
        let mut r = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64 - 0.5
        };
        let x: Vec<f64> = (0..3 * 1024)
            .map(|i| 1e3 + (i as f64 * 0.37).sin() + r())
            .collect();
        for scaling in [Scaling::Amplitude, Scaling::Rms, Scaling::Psd] {
            for detrend in [Detrend::None, Detrend::Mean, Detrend::Linear] {
                for window in [Window::Hann, Window::FlatTop, Window::Rectangular] {
                    let p = Params {
                        segment: 1024,
                        overlap: 0.5,
                        window,
                        scaling,
                        detrend,
                    };
                    let got = spectrum(&x, 4096.0, p).unwrap().values;
                    let want = plain_spectrum(&x, p);
                    let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
                    assert_eq!(
                        bits(&got),
                        bits(&want),
                        "{scaling:?} {detrend:?} {window:?}"
                    );
                }
            }
        }
    }

    /// #761: a representable tone keeps a representable amplitude, tiny or huge, in amplitude, RMS and reduced bins.
    #[test]
    fn tiny_and_huge_tones_keep_their_amplitude() {
        for scaling in [Scaling::Amplitude, Scaling::Rms] {
            let unit = spectrum(&cosine(4096, 128.0, 1.0), 4096.0, hann(4096, scaling))
                .unwrap()
                .values;
            for a in [1e-200, 1e-300, 1e-250, 1e200, 1e300] {
                let v = spectrum(&cosine(4096, 128.0, a), 4096.0, hann(4096, scaling))
                    .unwrap()
                    .values;
                assert!(
                    close(v[128] / a, unit[128], 1e-12),
                    "{scaling:?} {a}: {}",
                    v[128]
                );
                let (red, factor) = reduce_bins(&v, scaling, 64);
                let (unit_red, _) = reduce_bins(&unit, scaling, 64);
                let j = 128 / factor;
                assert!(
                    close(red[j] / a, unit_red[j], 1e-12),
                    "reduced {scaling:?} {a}"
                );
            }
        }
    }

    /// #761: power is averaged across segments of very different size; tiny segments at different scales still
    /// average correctly, and a negligible segment next to an ordinary one changes nothing.
    #[test]
    fn segments_of_mixed_scale_average_their_power() {
        let p = hann(1024, Scaling::Amplitude);
        let mut x = cosine(1024, 64.0, 1e-200);
        x.extend(cosine(1024, 64.0, 1e-250));
        let v = spectrum(&x, 4096.0, p).unwrap().values;
        let unit = spectrum(&cosine(1024, 64.0, 1.0), 4096.0, p)
            .unwrap()
            .values;
        // mean power (1e-400 + 1e-500) / 2: amplitude 1e-200 / sqrt(2).
        assert!(
            close(v[64] * 2f64.sqrt() / 1e-200, unit[64], 1e-12),
            "{}",
            v[64]
        );

        let mut y = cosine(1024, 64.0, 1.0);
        y.extend(cosine(1024, 64.0, 1e-200));
        let mut z = cosine(1024, 64.0, 1e-200);
        z.extend(cosine(1024, 64.0, 1.0));
        let mut ordinary = cosine(1024, 64.0, 1.0);
        ordinary.extend(vec![0.0; 1024]);
        let want = spectrum(&ordinary, 4096.0, p).unwrap().values;
        for w in [&y, &z] {
            assert_eq!(spectrum(w, 4096.0, p).unwrap().values, want);
        }
    }

    /// #761: the PSD of a small tone is right where the density is representable; a density below the smallest
    /// double underflows, as it must.
    #[test]
    fn psd_of_small_tones() {
        let p = hann(4096, Scaling::Psd);
        let unit = spectrum(&cosine(4096, 128.0, 1.0), 4096.0, p)
            .unwrap()
            .values;
        let a = 1e-150;
        let v = spectrum(&cosine(4096, 128.0, a), 4096.0, p).unwrap().values;
        assert!(close(v[128] / (a * a), unit[128], 1e-12), "{}", v[128]);
        let tiny = spectrum(&cosine(4096, 128.0, 1e-200), 4096.0, p)
            .unwrap()
            .values;
        assert_eq!(tiny[128], 0.0);
    }

    fn modulated(a: f64) -> Vec<f64> {
        (0..4096)
            .map(|i| {
                let t = 2.0 * PI * i as f64 / 4096.0;
                a * (1.0 + 0.2 * (32.0 * t).cos()) * (800.0 * t).cos()
            })
            .collect()
    }

    /// #761: the envelope spectrum of a tiny modulated carrier scales with it.
    #[test]
    fn envelope_of_a_tiny_carrier() {
        let p = hann(4096, Scaling::Amplitude);
        let unit = envelope_spectrum(&modulated(1.0), 4096.0, (700.0, 900.0), p)
            .unwrap()
            .values;
        for a in [1e-200, 1e-300, 1e300] {
            let v = envelope_spectrum(&modulated(a), 4096.0, (700.0, 900.0), p)
                .unwrap()
                .values;
            assert!(close(v[32] / a, unit[32], 1e-9), "{a}: {}", v[32]);
        }
        assert!(close(unit[32], 0.2, 1e-9));
    }

    /// #760: a band that keeps fewer than two bins is an error, with the same predicate as the filter.
    #[test]
    fn envelope_bands_need_two_bins() {
        let p = hann(4096, Scaling::Amplitude);
        let x = modulated(1.0);
        let bins = |band| match envelope_spectrum(&x, 4096.0, band, p) {
            Err(SpectrumError::EnvelopeBandBins {
                bins,
                resolution_hz,
            }) => {
                assert_eq!(resolution_hz, 1.0);
                Some(bins)
            }
            Err(e) => panic!("{band:?}: {e}"),
            Ok(_) => None,
        };
        assert_eq!(bins((700.1, 700.2)), Some(0), "between bins");
        assert_eq!(bins((0.0, 1.0)), Some(0), "DC only");
        assert_eq!(bins((0.0, 2.0)), Some(1), "DC and one bin");
        assert_eq!(bins((700.0, 701.0)), Some(1), "one bin, end exclusive");
        assert_eq!(
            bins((2047.0, 2048.0)),
            Some(1),
            "next to Nyquist, Nyquist excluded"
        );
        assert_eq!(bins((700.0, 702.0)), None, "two bins");
        assert_eq!(bins((2046.0, 2048.0)), None, "two bins below Nyquist");
        // A valid band on silence still reports zero modulation.
        let silent = envelope_spectrum(&vec![0.0; 4096], 4096.0, (700.0, 900.0), p).unwrap();
        assert!(silent.values.iter().all(|v| *v == 0.0));
        let msg = envelope_spectrum(&x, 4096.0, (700.1, 700.2), p)
            .unwrap_err()
            .to_string();
        assert!(msg.contains("keeps 0 frequency bin(s) of 1 Hz"), "{msg}");
    }
    #[test]
    fn zero_segments_and_empty_bins_do_not_set_the_scale() {
        let n = 1024;
        let p = hann(n, Scaling::Amplitude);
        let tiny = cosine(n, 64., 1e-200);
        for silent in [vec![0.; n], vec![1.; n], vec![1e300; n]] {
            for x in [
                [silent.clone(), tiny.clone()].concat(),
                [tiny.clone(), silent.clone()].concat(),
            ] {
                let v = spectrum(&x, 4096., p).unwrap().values;
                assert!(close(v[64] / 1e-200, 1. / 2f64.sqrt(), 1e-12), "{}", v[64]);
            }
        }
        let p = Params {
            window: Window::Rectangular,
            detrend: Detrend::None,
            ..p
        };
        let mut x = vec![1e300; n];
        x.extend(tiny);
        let v = spectrum(&x, 4096., p).unwrap().values;
        assert!(close(v[64] / 1e-200, 1. / 2f64.sqrt(), 1e-12));
        assert!(close(v[0] / 1e300, 1. / 2f64.sqrt(), 1e-12));
    }

    #[test]
    fn cancelling_impulses_leave_a_small_odd_bin() {
        let n = 1024;
        let p = Params {
            window: Window::Rectangular,
            detrend: Detrend::None,
            ..hann(n, Scaling::Amplitude)
        };
        for amp in [1e-30, 1e-275] {
            let mut x: Vec<_> = (0..n)
                .map(|i| amp * (2. * PI * 3. * i as f64 / n as f64).sin())
                .collect();
            // The sine is exactly zero at these mathematical sample positions.
            // Equal half-period impulses cancel in every odd bin.
            x[0] = 1e300;
            x[n / 2] = 1e300;
            let v = spectrum(&x, 4096., p).unwrap().values;
            assert!(close(v[3] / amp, 1., 1e-12), "{}", v[3]);
        }
    }

    #[test]
    fn filtering_out_a_large_impulse_train_keeps_weak_modulation() {
        let n = 4096;
        let p = hann(n, Scaling::Amplitude);
        let mut weak: Vec<_> = (0..n)
            .map(|i| {
                let t = 2. * PI * i as f64 / n as f64;
                1e-200 * (1. + 0.25 * (32. * t).cos()) * (384. * t).sin()
            })
            .collect();
        let mut mixed = weak.clone();
        // Impulses every 16 samples have energy only at multiples of 256 Hz.
        for i in (0..n).step_by(16) {
            mixed[i] = 2f64.powi(990);
            weak[i] = 0.;
        }
        let amplitude =
            |x: &[f64]| envelope_spectrum(x, 4096., (320., 448.), p).unwrap().values[32];
        assert!(close(amplitude(&weak) / 1e-200, 0.25, 1e-11));
        assert!(close(amplitude(&mixed) / 1e-200, 0.25, 1e-11));
    }

    #[test]
    fn full_scale_tone_and_finite_psd_averages() {
        for window in [
            Window::Rectangular,
            Window::Hann,
            Window::Hamming,
            Window::FlatTop,
        ] {
            let p = Params {
                window,
                detrend: Detrend::None,
                ..hann(4096, Scaling::Amplitude)
            };
            let tone = cosine(4096, 128., f64::MAX);
            let peak = spectrum(&tone, 4096., p).unwrap().values[128];
            assert!(close(peak / f64::MAX, 1., 1e-12), "{window:?} {peak}");
        }
        let (bins, factor) = reduce_bins(&[f64::MAX; 5], Scaling::Psd, 2);
        assert_eq!(factor, 3);
        assert_eq!(bins[0], f64::MAX);
        assert!(close(bins[1] / f64::MAX, 2. / 3., 1e-15));
    }
    /// #770 review: a silent segment before a tiny one must not fix the exponent and flush the tiny one to zero.
    #[test]
    fn a_silent_segment_does_not_fix_the_exponent() {
        let p = hann(1024, Scaling::Amplitude);
        let mut x = vec![0.0; 1024];
        x.extend(cosine(1024, 64.0, 1e-200));
        let v = spectrum(&x, 4096.0, p).unwrap().values;
        let unit = spectrum(&cosine(1024, 64.0, 1.0), 4096.0, p)
            .unwrap()
            .values;
        // Mean power over two segments: amplitude 1e-200 / sqrt(2).
        assert!(
            close(v[64] * 2f64.sqrt() / 1e-200, unit[64], 1e-12),
            "{}",
            v[64]
        );
    }

    // The impulses cancel in the odd bins. Squaring the remaining tone
    // directly at the segment's scale would underflow.
    #[test]
    fn huge_peaks_do_not_flush_small_components() {
        let n = 1024;
        let p = Params {
            segment: n,
            overlap: 0.0,
            window: Window::Rectangular,
            scaling: Scaling::Amplitude,
            detrend: Detrend::None,
        };
        let mut x: Vec<f64> = (0..n)
            .map(|i| 1e-100 * (2.0 * PI * 33.0 * i as f64 / n as f64).sin())
            .collect();
        x[0] = 1e100;
        x[n / 2] = 1e100;
        let v = spectrum(&x, 4096.0, p).unwrap().values;
        assert!(close(v[33], 1e-100, 1e-9), "{}", v[33]);
        assert!(close(v[2], 2.0 * 2.0 * 1e100 / n as f64, 1e-12), "{}", v[2]);
    }
}
