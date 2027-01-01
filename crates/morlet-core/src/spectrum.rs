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
    TooFewSamples { samples: usize, segment: usize },
    TooManySamples(usize),
    TooMuchWork { segments: usize, segment: usize },
    NonFinite,
    Name(&'static str, String),
    Band,
    EnvelopeBand,
    EmptyEnvelopeBand,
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
            Self::EmptyEnvelopeBand => f.write_str("envelope band contains no usable positive FFT bins at this resolution"),
            Self::EnvelopeBand => {
                f.write_str("the envelope band must be [low, high) with 0 <= low < high <= half the sample rate")
            }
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

// Keep the ordinary accumulation order. Values whose squares would be
// subnormal or could overflow the sum contribute separately in norm units.
#[derive(Clone, Copy, Default)]
struct Squares {
    ordinary: f64,
    exceptional: f64,
}

impl Squares {
    fn add(&mut self, a: f64, b: f64) {
        let peak = a.abs().max(b.abs());
        // Even MAX_WORK_SAMPLES pairs below 1e145 fit in the ordinary sum.
        if peak == 0. || (1e-150..1e145).contains(&peak) {
            self.ordinary += a * a + b * b;
        } else {
            self.exceptional = self.exceptional.hypot(a.hypot(b));
        }
    }

    fn rms(self, count: f64) -> f64 {
        if self.exceptional == 0.
            && (self.ordinary == 0. || self.ordinary / count >= f64::MIN_POSITIVE)
        {
            (self.ordinary / count).sqrt()
        } else {
            self.ordinary.sqrt().hypot(self.exceptional) / count.sqrt()
        }
    }
}

/// Accumulates segment power spectra (|X_k|^2, k in 0..=n/2) for one window and detrend.
pub struct Accumulator {
    window: Vec<f64>,
    detrend: Detrend,
    power: Vec<Squares>,
    segments: usize,
    re: Vec<f64>,
    im: Vec<f64>,
}

impl Accumulator {
    pub fn new(segment: usize, window: Window, detrend: Detrend) -> Self {
        Self {
            window: window.coefficients(segment),
            detrend,
            power: vec![Squares::default(); segment / 2 + 1],
            segments: 0,
            re: vec![0.0; segment],
            im: vec![0.0; segment],
        }
    }

    pub fn add(&mut self, seg: &[f64]) {
        let n = self.window.len();
        debug_assert_eq!(seg.len(), n);
        let (base, mean) = match self.detrend {
            Detrend::None => (0., 0.),
            _ => mean_parts(seg),
        };
        let mid = (n as f64 - 1.0) / 2.0;
        let slope = if self.detrend == Detrend::Linear {
            let xy = sum(seg
                .iter()
                .enumerate()
                .map(|(i, &v)| (i as f64 - mid) * ((v - base) - mean)));
            let n = n as f64;
            // Sum of squared, centered sample coordinates.
            if n > 1. {
                xy / (n * (n * n - 1.) / 12.)
            } else {
                0.
            }
        } else {
            0.
        };
        for (i, ((re, &v), &w)) in self.re.iter_mut().zip(seg).zip(&self.window).enumerate() {
            *re = ((v - base) - mean - slope * (i as f64 - mid)) * w;
        }
        self.im.fill(0.0);
        fft(&mut self.re, &mut self.im, false);
        for k in 0..=n / 2 {
            self.power[k].add(self.re[k], self.im[k]);
        }
        self.segments += 1;
    }

    /// The averaged, scaled one-sided spectrum.
    pub fn finish(&self, rate: f64, scaling: Scaling) -> Vec<f64> {
        let n = self.window.len();
        let s1: f64 = self.window.iter().sum();
        let s2: f64 = self.window.iter().map(|w| w * w).sum();
        let m = self.segments.max(1) as f64;
        (0..=n / 2)
            .map(|k| {
                let power = self.power[k];
                let edge = k == 0 || k == n / 2;
                match scaling {
                    Scaling::Amplitude => power.rms(m) / s1 * if edge { 1.0 } else { 2.0 },
                    Scaling::Rms => {
                        power.rms(m) / s1 * if edge { 1.0 } else { std::f64::consts::SQRT_2 }
                    }
                    Scaling::Psd => {
                        let factor = if edge { 1. } else { 2. };
                        if power.exceptional == 0. {
                            (power.ordinary / m) / (rate * s2) * factor
                        } else {
                            let density = power.rms(m) / rate.sqrt() * (factor / s2).sqrt();
                            density * density
                        }
                    }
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
        rate * s2 / (s1 * s1)
    }
}

/// Welch spectrum of an interval.
pub fn spectrum(samples: &[f64], rate: f64, params: Params) -> Result<Spectrum, SpectrumError> {
    check(rate, &params, samples.len())?;
    if samples.iter().any(|v| !v.is_finite()) {
        return Err(SpectrumError::NonFinite);
    }
    let n = params.segment;
    let mut acc = Accumulator::new(n, params.window, params.detrend);
    for s in segment_starts(samples.len(), n, params.overlap) {
        acc.add(&samples[s..s + n]);
    }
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
/// both sidebands inside the band. One retained bin has constant magnitude, so it cannot resolve modulation.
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
    let keep = |k: usize| {
        let f = k as f64 * df;
        k > 0 && k < n / 2 && f >= lo && f < hi
    };
    if !(1..n / 2).any(keep) {
        return Err(SpectrumError::EmptyEnvelopeBand);
    }
    let mut acc = Accumulator::new(n, params.window, Detrend::Mean);
    let (mut re, mut im) = (vec![0.0; n], vec![0.0; n]);
    let mut env = vec![0.0; n];
    for s in segment_starts(samples.len(), n, params.overlap) {
        let seg = &samples[s..s + n];
        let (base, mean) = mean_parts(seg);
        for (r, v) in re.iter_mut().zip(seg) {
            *r = (v - base) - mean;
        }
        im.fill(0.0);
        fft(&mut re, &mut im, false);
        for k in 0..n {
            let g = if keep(k) { 2.0 } else { 0.0 };
            re[k] *= g;
            im[k] *= g;
        }
        fft(&mut re, &mut im, true);
        for (e, (a, b)) in env.iter_mut().zip(re.iter().zip(&im)) {
            *e = a.hypot(*b);
        }
        acc.add(&env);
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
/// summed squares of displayed values. Use integrated PSD for physical power. Densities (PSD) are the run's power divided by the width of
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
            Scaling::Psd => c.iter().sum::<f64>() / factor as f64,
            _ => {
                let mut squares = Squares::default();
                for &v in c {
                    squares.add(v, 0.);
                }
                squares.rms(1.)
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
    let rms = up(((sq + csq) / n).sqrt(), e);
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
            crest_factor: if rms > 0.0 { peak / rms } else { f64::NAN },
            skewness,
            kurtosis,
        },
        up(m2.sqrt(), e),
    ))
}

/// RMS in frequency bands from a PSD spectrum: sqrt(sum of PSD * resolution) over the bins whose centre lies in
/// [low, high). A band with no bin gives NaN.
pub fn band_rms(psd: &Spectrum, bands: &[(f64, f64)]) -> Result<Vec<f64>, SpectrumError> {
    if psd.params.scaling != Scaling::Psd {
        return Err(SpectrumError::Name(
            "scaling for band RMS",
            psd.params.scaling.name().to_owned(),
        ));
    }
    let df = psd.resolution_hz;
    bands
        .iter()
        .map(|&(lo, hi)| {
            if !(lo.is_finite() && hi.is_finite() && lo >= 0.0 && lo < hi) {
                return Err(SpectrumError::Band);
            }
            let mut any = false;
            let mut sum = 0.0;
            for (k, v) in psd.values.iter().enumerate() {
                let f = k as f64 * df;
                if f >= lo && f < hi {
                    any = true;
                    sum += v * df;
                }
            }
            Ok(if any { sum.sqrt() } else { f64::NAN })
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
        let zero = [0.; 4096];
        for band in [(0., 1.), (700.1, 700.2), (2047.1, 2048.)] {
            assert_eq!(
                envelope_spectrum(&zero, 4096., band, p).unwrap_err(),
                SpectrumError::EmptyEnvelopeBand
            );
        }
        assert!(envelope_spectrum(&zero, 4096., (700., 701.), p)
            .unwrap()
            .values
            .iter()
            .all(|&x| x == 0.));
        for a in [1e-200, 1., 3.] {
            let mut x = tone(4096, 4096., 800., a, 0.);
            for (v, c) in x.iter_mut().zip(tone(4096, 4096., 32., 0.2, 0.)) {
                *v *= 1. + c;
            }
            let e = envelope_spectrum(&x, 4096., (700., 900.), p).unwrap();
            assert!(close(e.values[32], a * 0.2, 1e-11));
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
}
