//! Spectra, spectrograms and condition indicators of stored sample intervals (#661).
//!
//! Everything is computed on request from the samples exactly as stored, in float64, so the same inputs give the same
//! output on one build. Floating-point summation can differ in the last bits between platforms; nothing here is a
//! persisted representation.
//!
//! Spectrum: Welch's method. The interval is cut into segments of `segment` samples (a power of two) that overlap by
//! `overlap` (a fraction in [0, 1)), each segment is detrended and multiplied by the window, and the power spectra of
//! the segments are averaged. The one-sided result has `segment / 2 + 1` bins at `k * rate / segment` Hz:
//! - `Scaling::Amplitude`: the peak amplitude of a sinusoid centred on a bin, in the recording's unit:
//!   `2 * sqrt(mean |X_k|^2) / sum(w)` (DC and Nyquist are not doubled);
//! - `Scaling::Rms`: the same divided by sqrt(2) (DC and Nyquist unchanged), the RMS of that sinusoid;
//! - `Scaling::Psd`: the one-sided power spectral density in unit^2/Hz: `2 * mean |X_k|^2 / (rate * sum(w^2))`
//!   (DC and Nyquist not doubled), so summing it times `rate / segment` gives the variance (Parseval).
//!
//! Windows are periodic (DFT-even), as used for spectral analysis: rectangular, Hann, Hamming, 4-term Blackman-Harris
//! and the 5-term flat top, whose amplitude error for a tone between bins is below 0.02 dB.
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

/// The power-of-two exponent to scale by, or 0 when `max` (the largest magnitude) is 0, not finite or already within
/// [SMALL, BIG]. A tiny `max` is brought near 1: scaling up loses nothing. A huge one is brought just below BIG,
/// the least scaling down that keeps squares finite. Squared components then underflow only below about 2^-760 times
/// the square of `max`'s order (instead of about 2^-510 when scaling `max` to 1); smaller ones are far below the
/// rounding error of the transform of `max` anyway (#770 review).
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
    let e = ((x.to_bits() >> 52) & 0x7ff) as i32 - 1023 - extra;
    if max > BIG {
        251 - e
    } else {
        -e
    }
}

/// Accumulates segment power spectra (|X_k|^2, k in 0..=n/2) for one window and detrend.
///
/// Segments whose largest magnitude lies outside [2^-252, 2^252] are scaled by a power of two before detrending, so
/// that the squared FFT components of a tiny (or huge) but representable signal neither underflow nor overflow (#761).
/// Scaling by a power of two is exact and commutes with every rounding step, so the power sums are kept at a common
/// exponent (`shift`: stored power = true power * 4^shift) and rescaled when a segment needs a different one; ordinary
/// segments are never scaled and give the same bits as before.
pub struct Accumulator {
    window: Vec<f64>,
    detrend: Detrend,
    power: Vec<f64>,
    shift: i32,
    /// Whether any segment so far had a nonzero power; until then `shift` is free to follow the next segment.
    nonzero: bool,
    segments: usize,
    seg: Vec<f64>,
    re: Vec<f64>,
    im: Vec<f64>,
}

impl Accumulator {
    pub fn new(segment: usize, window: Window, detrend: Detrend) -> Self {
        Self {
            window: window.coefficients(segment),
            detrend,
            power: vec![0.0; segment / 2 + 1],
            shift: 0,
            nonzero: false,
            segments: 0,
            seg: vec![0.0; segment],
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
        let s = shift_for(seg.iter().fold(0.0, |m: f64, v| m.max(v.abs())));
        let seg = if s == 0 {
            seg
        } else {
            for (d, v) in self.seg.iter_mut().zip(seg) {
                *d = scale2(*v, s);
            }
            &self.seg[..]
        };
        let (a, b) = match self.detrend {
            Detrend::None => (0.0, 0.0),
            Detrend::Mean => (seg.iter().sum::<f64>() / n as f64, 0.0),
            Detrend::Linear => linear_fit(seg),
        };
        let mid = (n as f64 - 1.0) / 2.0;
        for (i, ((re, &v), &w)) in self.re.iter_mut().zip(seg).zip(&self.window).enumerate() {
            *re = (v - a - b * (i as f64 - mid)) * w;
        }
        self.im.fill(0.0);
        fft(&mut self.re, &mut self.im, false);
        // A segment with no power adds nothing; it must not fix the exponent for the segments after it (#770 review).
        let half = n / 2 + 1;
        if self.re[..half]
            .iter()
            .chain(&self.im[..half])
            .all(|v| *v == 0.0)
        {
            self.segments += 1;
            return;
        }
        // This segment's power is stored at 4^(pre + s); bring it and the sums to the smaller of the two exponents
        // (factors at most 1, exact unless the scaled-down part is negligible next to the other). Before the first
        // segment with power, the sums are all zero and take this segment's exponent.
        let seg_shift = pre + s;
        let common = if self.nonzero {
            self.shift.min(seg_shift)
        } else {
            seg_shift
        };
        if self.nonzero && common != self.shift {
            for p in &mut self.power {
                *p = scale2(*p, 2 * (common - self.shift));
            }
        }
        self.shift = common;
        self.nonzero = true;
        let down = 2 * (common - seg_shift);
        for k in 0..=n / 2 {
            let p = self.re[k] * self.re[k] + self.im[k] * self.im[k];
            self.power[k] += if down == 0 { p } else { scale2(p, down) };
        }
        self.segments += 1;
    }

    /// The averaged, scaled one-sided spectrum. Amplitude and RMS values of a representable signal stay
    /// representable; a PSD is a density and can itself underflow for a tiny signal.
    pub fn finish(&self, rate: f64, scaling: Scaling) -> Vec<f64> {
        let n = self.window.len();
        let s1: f64 = self.window.iter().sum();
        let s2: f64 = self.window.iter().map(|w| w * w).sum();
        let m = self.segments.max(1) as f64;
        let unscale = |v: f64, e: i32| if e == 0 { v } else { scale2(v, e) };
        (0..=n / 2)
            .map(|k| {
                let p = self.power[k] / m;
                let edge = k == 0 || k == n / 2;
                match scaling {
                    Scaling::Amplitude => {
                        unscale(p.sqrt() / s1 * if edge { 1.0 } else { 2.0 }, -self.shift)
                    }
                    Scaling::Rms => unscale(
                        p.sqrt() / s1 * if edge { 1.0 } else { std::f64::consts::SQRT_2 },
                        -self.shift,
                    ),
                    Scaling::Psd => unscale(
                        p / (rate * s2) * if edge { 1.0 } else { 2.0 },
                        -2 * self.shift,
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
        rate * s2 / (s1 * s1)
    }
}

/// Least-squares line around the segment's centre: (value at the centre, slope per sample).
fn linear_fit(seg: &[f64]) -> (f64, f64) {
    let n = seg.len() as f64;
    let mid = (n - 1.0) / 2.0;
    let mean = seg.iter().sum::<f64>() / n;
    let (mut sxy, mut sxx) = (0.0, 0.0);
    for (i, v) in seg.iter().enumerate() {
        let x = i as f64 - mid;
        sxy += x * (v - mean);
        sxx += x * x;
    }
    (mean, if sxx > 0.0 { sxy / sxx } else { 0.0 })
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
/// `1 + m sin(2 pi f t)` gives the value m at f with amplitude scaling, whatever the carrier.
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
        // A tiny or huge segment is scaled by a power of two first (#761); the envelope is then the true envelope
        // times the same power of two, which the accumulator is told.
        let pre = shift_for(seg.iter().fold(0.0, |m: f64, v| m.max(v.abs())));
        for (r, v) in re.iter_mut().zip(seg) {
            *r = if pre == 0 { *v } else { scale2(*v, pre) };
        }
        let mean = re.iter().sum::<f64>() / n as f64;
        for r in re.iter_mut() {
            *r -= mean;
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
/// summed squares (the amplitude carrying the run's power). Densities (PSD) are the run's power divided by the width of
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

fn neumaier(sum: &mut f64, comp: &mut f64, v: f64) {
    let t = *sum + v;
    if sum.abs() >= v.abs() {
        *comp += (*sum - t) + v;
    } else {
        *comp += (v - t) + *sum;
    }
    *sum = t;
}

/// Condition indicators of an interval. Two passes with compensated sums: the mean first, then the central moments.
pub fn indicators(samples: &[f64]) -> Result<Indicators, SpectrumError> {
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
    let (mut s, mut c, mut sq, mut csq) = (0.0, 0.0, 0.0, 0.0);
    for &v in samples {
        let y = up(v, -e);
        neumaier(&mut s, &mut c, y);
        neumaier(&mut sq, &mut csq, y * y);
    }
    let mean_y = (s + c) / n;
    let mean = up(mean_y, e);
    let rms = up(((sq + csq) / n).sqrt(), e);
    let (mut m2, mut c2, mut m3, mut c3, mut m4, mut c4) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for &v in samples {
        let d = up(v, -e) - mean_y;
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
    Ok(Indicators {
        sample_count: samples.len(),
        mean,
        peak,
        peak_to_peak: hi - lo,
        rms,
        crest_factor: if rms > 0.0 { peak / rms } else { f64::NAN },
        skewness,
        kurtosis,
    })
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

    /// The accumulator before #761, kept to check that ordinary segments give the same bits.
    fn plain_spectrum(x: &[f64], p: Params) -> Vec<f64> {
        let n = p.segment;
        let w = p.window.coefficients(n);
        let mut power = vec![0.0; n / 2 + 1];
        let starts = segment_starts(x.len(), n, p.overlap);
        for &s in &starts {
            let seg = &x[s..s + n];
            let (a, b) = match p.detrend {
                Detrend::None => (0.0, 0.0),
                Detrend::Mean => (seg.iter().sum::<f64>() / n as f64, 0.0),
                Detrend::Linear => linear_fit(seg),
            };
            let mid = (n as f64 - 1.0) / 2.0;
            let mut re: Vec<f64> = (0..n)
                .map(|i| (seg[i] - a - b * (i as f64 - mid)) * w[i])
                .collect();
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

    #[test]
    fn ordinary_segments_give_the_same_bits_as_before() {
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

    /// #770 review: a huge segment is scaled down no further than needed, so a small component far below its peak
    /// survives. Impulses at 0 and n/2 cancel exactly in the odd bins, which then hold only the tone; at 1e-200 of
    /// the peak, the tone's squared components would underflow if the peak were scaled to 1.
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
