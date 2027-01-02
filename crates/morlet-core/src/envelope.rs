//! `xc-envelope-f16-v1`: a materialized envelope representation for search-by-example.
//!
//! The definition reproduces the envelope evaluated in R1/R1b
//! (`evaluation/decision/timing.py::envelope`, stored as float16):
//! 1. z-score the window (population standard deviation; a constant window gives zeros);
//! 2. Hilbert magnitude via the full-length FFT analytic signal (as `scipy.signal.hilbert`);
//! 3. moving average over 50 samples, aligned as `numpy.convolve(.., mode="same")`;
//! 4. keep every 10th sample, starting at 0 (`ceil(n / 10)` values);
//! 5. z-score again (a constant envelope is only centred).
//!
//! Parameters are in samples, so the representation is rate-invariant in sample
//! coordinates, like the Morlet extractor. Windows are powers of two in 512..=32768.
//! Stored values are IEEE binary16 (round to nearest even), decoded and z-scored again
//! before matching. Matching is `1 - max` over lags of the biased cross-correlation.
use crate::{validate, SignalError};

pub const ENVELOPE_VERSION: &str = "xc-envelope-f16-v1";
const SMOOTH: usize = 50;
const DECIMATE: usize = 10;
/// Raw samples per envelope position.
pub const ENVELOPE_STEP: usize = DECIMATE;
const HEADER: [u8; 1] = [1];

pub fn valid_window(n: usize) -> bool {
    (512..=32768).contains(&n) && n.is_power_of_two()
}

/// Envelope at full precision (used for queries).
pub fn envelope(samples: &[f64]) -> Result<Vec<f64>, SignalError> {
    validate(samples)?;
    if !valid_window(samples.len()) {
        return Err(SignalError::EnvelopeLength);
    }
    let n = samples.len();
    let magnitude = analytic_magnitude(samples);
    // numpy "same": out[i] = sum of input[i-25 ..= i+24] / 50, zeros outside.
    let mut env = Vec::with_capacity(n.div_ceil(DECIMATE));
    for i in (0..n).step_by(DECIMATE) {
        let lo = i.saturating_sub(SMOOTH / 2);
        let hi = (i + SMOOTH / 2 - 1).min(n - 1);
        // Each term is weighted by the kernel value 1/50 (= numpy's ones(50)/50).
        let w = 1.0 / SMOOTH as f64;
        let acc: f64 = (lo..=hi).rev().map(|j| magnitude[j] * w).sum();
        env.push(acc);
    }
    Ok(zscore(env))
}

fn analytic_magnitude(samples: &[f64]) -> Vec<f64> {
    let n = samples.len();
    // As evaluation/retrieval.py::normalize("zscore"): shift by the first sample, then centre.
    let shifted: Vec<f64> = samples.iter().map(|v| v - samples[0]).collect();
    let mean = shifted.iter().sum::<f64>() / n as f64;
    let centred: Vec<f64> = shifted.iter().map(|v| v - mean).collect();
    let scale = crate::root_mean_square(&centred);
    let x: Vec<f64> = if scale > 0.0 {
        centred.iter().map(|v| v / scale).collect()
    } else {
        vec![0.0; n]
    };
    let mut re = x;
    let mut im = vec![0.0; n];
    fft(&mut re, &mut im, false);
    for k in 1..n / 2 {
        re[k] *= 2.0;
        im[k] *= 2.0;
    }
    for k in n / 2 + 1..n {
        re[k] = 0.0;
        im[k] = 0.0;
    }
    fft(&mut re, &mut im, true);
    re.iter().zip(&im).map(|(a, b)| a.hypot(*b)).collect()
}

#[cfg(test)]
#[path = "envelope_trial.rs"]
mod trial;

fn zscore(mut v: Vec<f64>) -> Vec<f64> {
    zscore_in_place(&mut v);
    v
}

fn zscore_in_place(v: &mut [f64]) {
    let n = v.len() as f64;
    let mean = v.iter().sum::<f64>() / n;
    let sd = (v.iter().map(|x| (x - mean) * (x - mean)).sum::<f64>() / n).sqrt();
    let s = if sd > 0.0 { sd } else { 1.0 };
    for x in v.iter_mut() {
        *x = (*x - mean) / s;
    }
}

/// Stored form: one version byte, then binary16 little-endian values.
pub fn encode(samples: &[f64]) -> Result<Vec<u8>, SignalError> {
    let env = envelope(samples)?;
    let mut out = Vec::with_capacity(1 + 2 * env.len());
    out.extend_from_slice(&HEADER);
    for v in env {
        out.extend_from_slice(&f64_to_f16(v).to_le_bytes());
    }
    Ok(out)
}

pub fn decode(bytes: &[u8]) -> Result<Vec<f64>, SignalError> {
    let mut out = Vec::new();
    decode_into(bytes, &mut out)?;
    Ok(out)
}

/// [`decode`] into a reused buffer, with the same arithmetic.
pub fn decode_into(bytes: &[u8], out: &mut Vec<f64>) -> Result<(), SignalError> {
    if bytes.len() < 3 || bytes[0] != HEADER[0] || bytes.len() % 2 != 1 {
        return Err(SignalError::InvalidEnvelope);
    }
    out.clear();
    out.extend(
        bytes[1..]
            .chunks_exact(2)
            .map(|c| f16_to_f64(u16::from_le_bytes([c[0], c[1]]))),
    );
    if !valid_window_values(out.len()) || out.iter().any(|x| !x.is_finite()) {
        return Err(SignalError::InvalidEnvelope);
    }
    zscore_in_place(out);
    Ok(())
}

/// Stored envelopes of the windows `first, first + stride, ...` that end at or before `end`
/// (at most `max_windows`), from contiguous encoded raw chunks `(start_sample, encoded)` that
/// cover them. Each chunk is decoded once; every envelope is `encode` of the same samples
/// that reading the interval returns, so the bytes equal the per-window path.
pub fn encode_windows(
    chunks: &[(i64, &[u8])],
    first: i64,
    end: i64,
    window: usize,
    stride: usize,
    max_windows: usize,
) -> Result<Vec<(i64, Vec<u8>)>, SignalError> {
    let Some(&(base, _)) = chunks.first() else {
        return Ok(Vec::new());
    };
    let mut samples: Vec<f64> = Vec::new();
    for &(start, encoded) in chunks {
        if start != base + samples.len() as i64 {
            return Err(SignalError::LengthMismatch);
        }
        samples.extend(grizzbit::decode(encoded).map_err(|_| SignalError::LengthMismatch)?);
    }
    let mut out = Vec::new();
    let mut s = first;
    while s + window as i64 <= end && out.len() < max_windows {
        if s < base || (s - base) as usize + window > samples.len() {
            return Err(SignalError::LengthMismatch);
        }
        let a = (s - base) as usize;
        out.push((s, encode(&samples[a..a + window])?));
        s += stride as i64;
    }
    Ok(out)
}

fn valid_window_values(m: usize) -> bool {
    (9..=15).any(|p| (1usize << p).div_ceil(DECIMATE) == m)
}

/// `1 - max_{|lag| <= max_lag} (1/n) sum_t q[t + lag] g[t]`, over the overlap.
pub fn distance(q: &[f64], g: &[f64], max_lag: usize) -> Result<f64, SignalError> {
    if q.len() != g.len() || q.is_empty() || max_lag >= q.len() {
        return Err(SignalError::LengthMismatch);
    }
    let n = q.len();
    // Positive lags pair q[t + lag] with g[t]; negative lags pair g[t + lag] with q[t].
    let best = max_lagged_sum(q, g, 0, max_lag).max(max_lagged_sum(g, q, 1, max_lag));
    Ok(1.0 - best / n as f64)
}

/// Consecutive aligned positions of a match and their share of the correlation.
#[derive(Clone, Debug, PartialEq)]
pub struct ContributionBin {
    /// First stored-envelope position (inclusive). The paired query position is `start + lag`.
    pub start: usize,
    /// End stored-envelope position (exclusive).
    pub end: usize,
    /// The products of this bin, added in ascending position, divided by the full envelope length.
    pub contribution: f64,
}

/// Why [`distance`] gave its value: a diagnostic of the similarity score, not of a fault's cause.
#[derive(Clone, Debug, PartialEq)]
pub struct MatchExplanation {
    /// Bitwise the value of [`distance`].
    pub distance: f64,
    /// The winning lag in envelope steps. Positive: `q[t + lag]` is paired with `g[t]`, so a feature of the query
    /// lies `lag` steps earlier in the stored window. Among equal scores, the smallest `|lag|`, then the positive one.
    pub lag: isize,
    pub zero_lag_correlation: f64,
    /// `1 - distance` up to rounding; the winning lag's sum divided by the full envelope length.
    pub best_correlation: f64,
    /// Paired positions at the winning lag, `n - |lag|`. The denominator stays `n`.
    pub overlap: usize,
    pub bins: Vec<ContributionBin>,
    /// `best_correlation` minus the bins added in order: only floating-point rounding of the grouping.
    pub residual: f64,
}

/// The sum of the scorer at one lag, in its order: ascending `t`, from the same neutral element.
fn lag_sum(q: &[f64], g: &[f64], lag: isize) -> f64 {
    let l = lag.unsigned_abs();
    if lag >= 0 {
        q[l..].iter().zip(g).map(|(a, b)| a * b).sum()
    } else {
        g[l..].iter().zip(q).map(|(a, b)| a * b).sum()
    }
}

/// Explains [`distance`] for one pair, at `O(n * max_lag)`, with at most `max_bins` contiguous contribution bins of
/// near-equal size over the overlap. Search ranking never calls this.
pub fn explain(
    q: &[f64],
    g: &[f64],
    max_lag: usize,
    max_bins: usize,
) -> Result<MatchExplanation, SignalError> {
    let distance = distance(q, g, max_lag)?;
    if max_bins == 0 {
        return Err(SignalError::InvalidLength);
    }
    if q.iter().chain(g).any(|v| !v.is_finite()) {
        return Err(SignalError::InvalidEnvelope);
    }
    let n = q.len();
    // finite inputs can still overflow a product; such a pair has no meaningful explanation
    let (mut lag, mut best) = (0isize, lag_sum(q, g, 0));
    if !best.is_finite() {
        return Err(SignalError::NumericalFailure);
    }
    let zero_lag_correlation = best / n as f64;
    for l in 1..=max_lag as isize {
        for candidate in [l, -l] {
            let s = lag_sum(q, g, candidate);
            if !s.is_finite() {
                return Err(SignalError::NumericalFailure);
            }
            if s > best {
                (lag, best) = (candidate, s);
            }
        }
    }
    let overlap = n - lag.unsigned_abs();
    let first = if lag < 0 { lag.unsigned_abs() } else { 0 };
    let count = max_bins.min(overlap);
    let mut bins = Vec::with_capacity(count);
    let mut grouped = 0.0;
    for i in 0..count {
        let (a, b) = (i * overlap / count, (i + 1) * overlap / count);
        let (start, end) = (first + a, first + b);
        let sum: f64 = (start..end)
            .map(|s| q[(s as isize + lag) as usize] * g[s])
            .sum();
        let contribution = sum / n as f64;
        grouped += contribution;
        bins.push(ContributionBin {
            start,
            end,
            contribution,
        });
    }
    let best_correlation = best / n as f64;
    Ok(MatchExplanation {
        distance,
        lag,
        zero_lag_correlation,
        best_correlation,
        overlap,
        bins,
        residual: best_correlation - grouped,
    })
}

/// A query prepared for scoring many stored envelopes: the zero-padded shifted copies of
/// the query for every lag, laid out row by row (`m[t * stride + j] = q[t + lag_j]`), so
/// each stored envelope is scored by one pass over its values with independent
/// accumulators across lags.
///
/// Distances are bitwise identical to [`distance`]: each lag's products are added in
/// ascending `t` from the same neutral element. Padded positions contribute products with
/// zero, which leave a nonzero sum unchanged and can only change the sign of a zero sum,
/// which does not change the distance.
pub struct LagQuery {
    n: usize,
    lags: usize,
    stride: usize,
    m: Vec<f64>,
}

/// Lags scored per pass in [`LagQuery`]; the accumulators of one block stay in registers.
const QUERY_BLOCK: usize = 16;
/// Largest shifted-query matrix [`LagQuery::new`] builds (values); larger queries use
/// [`distance`] directly.
const MAX_QUERY_MATRIX: usize = 1 << 21;

impl LagQuery {
    /// Whether [`LagQuery::new`] can prepare a query of `n` values with this `max_lag`, without
    /// allocating: false when the inputs are invalid or the matrix would be too large.
    pub fn supported(n: usize, max_lag: usize) -> bool {
        if n == 0 || max_lag >= n {
            return false;
        }
        let stride = (2 * max_lag + 1).div_ceil(QUERY_BLOCK) * QUERY_BLOCK;
        n.checked_mul(stride).is_some_and(|v| v <= MAX_QUERY_MATRIX)
    }

    /// Bytes of the shifted-query matrix for a query of `n` values with this `max_lag`, or None when it is not
    /// [`supported`](Self::supported). Every stored envelope streams through the whole matrix, so it pays off only
    /// while the matrix stays in cache: on a Raspberry Pi 3B+ (512 KB L2) a 16,384-sample window's 3.36 MB matrix
    /// made scoring 15x slower than [`distance`] (11.9 ms against 0.79 ms per window), while on a desktop with a
    /// 16 MB cache it is 15% faster. Callers choose the form by this size; the distances are bitwise the same.
    pub fn matrix_bytes(n: usize, max_lag: usize) -> Option<usize> {
        if !Self::supported(n, max_lag) {
            return None;
        }
        Some(n * (2 * max_lag + 1).div_ceil(QUERY_BLOCK) * QUERY_BLOCK * std::mem::size_of::<f64>())
    }

    /// None when the inputs are invalid for [`distance`] or the matrix would be too large.
    pub fn new(q: &[f64], max_lag: usize) -> Option<Self> {
        let n = q.len();
        if !Self::supported(n, max_lag) {
            return None;
        }
        let lags = 2 * max_lag + 1;
        let stride = lags.div_ceil(QUERY_BLOCK) * QUERY_BLOCK;
        let mut m = vec![0.0; n * stride];
        for t in 0..n {
            for j in 0..lags {
                let i = t as isize + j as isize - max_lag as isize;
                if (0..n as isize).contains(&i) {
                    m[t * stride + j] = q[i as usize];
                }
            }
        }
        Some(Self { n, lags, stride, m })
    }

    /// `distance(q, g, max_lag)` for the query this was built from.
    pub fn distance(&self, g: &[f64]) -> Result<f64, SignalError> {
        if g.len() != self.n {
            return Err(SignalError::LengthMismatch);
        }
        let zero: f64 = std::iter::empty::<f64>().sum();
        let mut best = f64::NEG_INFINITY;
        for b0 in (0..self.stride).step_by(QUERY_BLOCK) {
            let mut acc = [zero; QUERY_BLOCK];
            for (row, &gt) in self.m.chunks_exact(self.stride).zip(g) {
                let r: &[f64; QUERY_BLOCK] = row[b0..b0 + QUERY_BLOCK].try_into().unwrap();
                for j in 0..QUERY_BLOCK {
                    acc[j] += r[j] * gt;
                }
            }
            for &s in acc.iter().take(self.lags.saturating_sub(b0)) {
                best = best.max(s);
            }
        }
        Ok(1.0 - best / self.n as f64)
    }
}

/// Zero-padded shift of a query envelope for probe search: `p[t] = q[t + lag]` where
/// `0 <= t + lag < n`, else 0. The inner product of the probe with a stored envelope `g`
/// is exactly the lag term of `distance`, `sum_t q[t + lag] g[t]` over the overlap, so the
/// best score over all |lag| <= max_lag equals `n * (1 - distance)`.
pub fn shifted(q: &[f64], lag: isize) -> Result<Vec<f64>, SignalError> {
    let n = q.len();
    if n == 0 || lag.unsigned_abs() >= n {
        return Err(SignalError::LengthMismatch);
    }
    let mut p = vec![0.0; n];
    if lag >= 0 {
        let l = lag as usize;
        p[..n - l].copy_from_slice(&q[l..]);
    } else {
        let l = lag.unsigned_abs();
        p[l..].copy_from_slice(&q[..n - l]);
    }
    Ok(p)
}

const LAG_BLOCK: usize = 8;

/// max over lag in first..=last of sum_{t < n - lag} a[t + lag] * b[t].
///
/// Lags are scored LAG_BLOCK at a time with one accumulator each, so the loop
/// vectorizes across lags. Every accumulator still adds its products in ascending t,
/// starting from the same neutral element as `Iterator::sum`, so each lagged sum is
/// bitwise identical to summing it on its own.
fn max_lagged_sum(a: &[f64], b: &[f64], first: usize, last: usize) -> f64 {
    let n = a.len();
    let zero: f64 = std::iter::empty::<f64>().sum();
    let mut best = f64::NEG_INFINITY;
    let mut l0 = first;
    while l0 <= last {
        let k = LAG_BLOCK.min(last + 1 - l0);
        let mut acc = [zero; LAG_BLOCK];
        // Products valid for every lag in the block, then each lag's own tail.
        let common = n - (l0 + k - 1);
        if k == LAG_BLOCK {
            for t in 0..common {
                let bt = b[t];
                let w = &a[t + l0..t + l0 + LAG_BLOCK];
                for j in 0..LAG_BLOCK {
                    acc[j] += w[j] * bt;
                }
            }
        } else {
            for t in 0..common {
                for j in 0..k {
                    acc[j] += a[t + l0 + j] * b[t];
                }
            }
        }
        for (j, s) in acc.iter_mut().enumerate().take(k) {
            for t in common..n - l0 - j {
                *s += a[t + l0 + j] * b[t];
            }
            best = best.max(*s);
        }
        l0 += k;
    }
    best
}

/// In-place iterative radix-2 FFT; `inverse` includes the 1/n scaling. Also used by `spectrum`.
///
/// Bitwise the same as the plain form kept in the tests (`fft_reference`), only faster (#737): the butterflies of
/// one block run together, so each stage reads the arrays once in order, and the twiddles come from a table per
/// size and direction. A twiddle at stage `len`, index `k`, is table entry `j = k * (n / len)`, computed as
/// `sign * 2π * j / n`; `j / n` and `k / len` differ only by a power of two, so the angle, its `sin_cos`, and
/// every butterfly are the same values in the same order.
pub(crate) fn fft(re: &mut [f64], im: &mut [f64], inverse: bool) {
    bit_reverse(re, im);
    let table = twiddles(re.len(), inverse);
    fft_stages(re, im, inverse, &table.0, &table.1);
}

/// Bit-reversal permutation of both arrays, in place.
fn bit_reverse(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
}

/// The butterfly stages and the inverse's division by `n`, after bit reversal, with the table `cos`/`sin` of
/// `sign * 2π * j / n` for `j < n/2`. Separate from `fft` so a test can supply a recorded table: these stages use
/// only IEEE `+ - * /`, so their bits do not depend on the platform's `sin_cos`.
fn fft_stages(re: &mut [f64], im: &mut [f64], inverse: bool, cos: &[f64], sin: &[f64]) {
    let n = re.len();
    let mut len = 2;
    while len <= n {
        let half = len / 2;
        let step = n / len;
        for start in (0..n).step_by(len) {
            let (lo, hi) = re[start..start + len].split_at_mut(half);
            let (lo_im, hi_im) = im[start..start + len].split_at_mut(half);
            for k in 0..half {
                let (c, s) = (cos[k * step], sin[k * step]);
                let tr = hi[k] * c - hi_im[k] * s;
                let ti = hi[k] * s + hi_im[k] * c;
                hi[k] = lo[k] - tr;
                hi_im[k] = lo_im[k] - ti;
                lo[k] += tr;
                lo_im[k] += ti;
            }
        }
        len <<= 1;
    }
    if inverse {
        for i in 0..n {
            re[i] /= n as f64;
            im[i] /= n as f64;
        }
    }
}

type Twiddles = std::rc::Rc<(Vec<f64>, Vec<f64>)>;

thread_local! {
    /// Twiddle tables by (size, inverse): builders and spectra transform many windows of one size.
    static TWIDDLES: std::cell::RefCell<Vec<(usize, bool, Twiddles)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// cos and sin of `sign * 2π * j / n` for j < n/2, with the same expression as the plain form's angles.
fn twiddles(n: usize, inverse: bool) -> Twiddles {
    TWIDDLES.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((_, _, t)) = cache.iter().find(|(m, inv, _)| *m == n && *inv == inverse) {
            return t.clone();
        }
        let sign = if inverse { 1.0 } else { -1.0 };
        let (sin, cos): (Vec<f64>, Vec<f64>) = (0..n / 2)
            .map(|j| (sign * 2.0 * std::f64::consts::PI * j as f64 / n as f64).sin_cos())
            .unzip();
        let t = std::rc::Rc::new((cos, sin));
        if cache.len() >= 8 {
            cache.remove(0);
        }
        cache.push((n, inverse, t.clone()));
        t
    })
}

/// IEEE 754 binary16, round to nearest even, directly from f64 (as numpy's astype).
pub fn f64_to_f16(v: f64) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 48) & 0x8000) as u16;
    let exp = ((bits >> 52) & 0x7ff) as i32;
    let mant = bits & 0x000f_ffff_ffff_ffff;
    if exp == 0x7ff {
        return sign | 0x7c00 | if mant != 0 { 0x200 } else { 0 };
    }
    let e = exp - 1023 + 15;
    if e >= 31 {
        return sign | 0x7c00;
    }
    // Significand with the implicit bit, as a 53-bit integer.
    let full = if exp == 0 { mant } else { mant | (1u64 << 52) };
    // Number of low bits to drop: 42 for normal halves, more for subnormals.
    let shift = if e <= 0 { 42 + (1 - e) } else { 42 } as u32;
    if shift > 53 + 10 {
        return sign;
    }
    let kept = if shift >= 64 { 0 } else { full >> shift };
    let rem = if shift >= 64 {
        full
    } else {
        full & ((1u64 << shift) - 1)
    };
    let halfway = 1u64 << (shift - 1);
    let mut r = kept;
    if rem > halfway || (rem == halfway && kept & 1 == 1) {
        r += 1;
    }
    if e <= 0 {
        // Subnormal (r may carry into the smallest normal, which encodes correctly).
        sign | r as u16
    } else {
        // r includes the implicit bit at position 10; a carry may bump the exponent.
        let value = ((e as u64) << 10) + (r - (1 << 10));
        if value >= 0x7c00 {
            sign | 0x7c00
        } else {
            sign | value as u16
        }
    }
}

pub fn f16_to_f64(h: u16) -> f64 {
    // Bit-level widening, exact for every finite binary16 value: normals map exponent and
    // mantissa directly, subnormals are mant * 2^-24 (exact), and the sign is applied last.
    let mant = (h & 0x3ff) as u64;
    let v = match (h >> 10) & 0x1f {
        0 => mant as f64 * (1.0 / 16_777_216.0),
        31 if mant == 0 => f64::INFINITY,
        31 => f64::NAN,
        e => f64::from_bits(((e as u64 + 1008) << 52) | (mant << 42)),
    };
    if h & 0x8000 != 0 {
        -v
    } else {
        v
    }
}

#[cfg(test)]
mod tests {
    fn wave(n: usize, phase: f64) -> Vec<f64> {
        (0..n)
            .map(|i| ((i as f64 + phase) / 7.0).sin() + 0.3 * ((i as f64 + phase) / 2.3).cos())
            .collect()
    }

    #[test]
    fn explain_is_the_scorer_bit_for_bit() {
        for (shift, max_lag) in [(0.0, 5), (3.0, 5), (-3.0, 5), (5.0, 5), (-5.0, 5), (2.5, 8)] {
            let (q, g) = (wave(410, shift), wave(410, 0.0));
            let e = explain(&q, &g, max_lag, 16).unwrap();
            assert_eq!(
                e.distance.to_bits(),
                distance(&q, &g, max_lag).unwrap().to_bits()
            );
            assert_eq!(
                (1.0 - e.best_correlation).to_bits(),
                e.distance.to_bits(),
                "the winning lag is the scorer's maximum"
            );
            assert!(e.residual.abs() < 1e-12);
        }
    }

    #[test]
    fn explain_lag_sign_and_boundaries_from_a_known_pair() {
        // an impulse at 20 in the query and at 17 in the stored window: q[t + 3] pairs with g[t]
        let (mut q, mut g) = (vec![0.0; 51], vec![0.0; 51]);
        q[20] = 1.0;
        g[17] = 1.0;
        let e = explain(&q, &g, 3, 4).unwrap();
        assert_eq!((e.lag, e.overlap, e.best_correlation), (3, 48, 1.0 / 51.0));
        assert_eq!(e.zero_lag_correlation, 0.0);
        let e = explain(&g, &q, 3, 4).unwrap();
        assert_eq!((e.lag, e.overlap), (-3, 48));
        assert_eq!((e.bins[0].start, e.bins.last().unwrap().end), (3, 51));
        assert_eq!(
            e.bins.iter().map(|b| b.contribution).sum::<f64>(),
            1.0 / 51.0
        );
        // outside the allowed lag the pair does not align
        assert_eq!(explain(&q, &g, 2, 4).unwrap().best_correlation, 0.0);
    }

    #[test]
    fn explain_ties_and_constant_envelopes_are_deterministic() {
        let e = explain(&[0.0; 40], &[0.0; 40], 4, 8).unwrap();
        assert_eq!((e.lag, e.distance, e.overlap), (0, 1.0, 40));
        // equal peaks at both signs: the smaller |lag| wins, then the positive one
        let (mut q, mut g) = (vec![0.0; 21], vec![0.0; 21]);
        q[10] = 1.0;
        g[8] = 1.0;
        g[12] = 1.0;
        assert_eq!(explain(&q, &g, 3, 2).unwrap().lag, 2);
    }

    #[test]
    fn explain_reconstructs_from_stored_float16() {
        let samples = wave(4096, 0.0);
        let q = envelope(&samples).unwrap();
        let g = decode(&encode(&wave(4096, 20.0)).unwrap()).unwrap();
        let e = explain(&q, &g, 30, 32).unwrap();
        assert_eq!(
            e.distance.to_bits(),
            distance(&q, &g, 30).unwrap().to_bits()
        );
        assert_eq!(e.bins.len(), 32);
        assert_eq!(e.bins.last().unwrap().end - e.bins[0].start, e.overlap);
    }

    #[test]
    fn explain_rejects_invalid_input() {
        assert!(explain(&[1.0; 8], &[1.0; 8], 2, 0).is_err());
        assert!(explain(&[1.0; 8], &[1.0; 7], 2, 1).is_err());
        assert!(explain(&[f64::NAN; 8], &[1.0; 8], 2, 1).is_err());
        // finite values whose products overflow to +inf and -inf: refused, not explained with NaN correlations
        let q = [1e308, -1e308, 1e308, -1e308];
        assert!(explain(&q, &[1e308, 1e308, 1e308, 1e308], 1, 1).is_err());
    }

    use super::*;

    #[test]
    fn matrix_bytes_is_the_prepared_size() {
        for (n, lag) in [(52, 3), (410, 30), (1639, 122), (3277, 245)] {
            let q: Vec<f64> = (0..n).map(|i| (i as f64 / 7.0).sin()).collect();
            let p = LagQuery::new(&q, lag).unwrap();
            assert_eq!(LagQuery::matrix_bytes(n, lag), Some(p.m.len() * 8));
        }
        assert_eq!(LagQuery::matrix_bytes(1639, 122), Some(1639 * 256 * 8));
        assert_eq!(LagQuery::matrix_bytes(10, 10), None);
    }

    #[test]
    fn envelope_is_scale_invariant_for_tiny_signals() {
        // #228: the envelope of a scaled signal equals the envelope of the signal.
        let x: Vec<f64> = (0..512).map(|i| (i as f64 * 0.13).sin()).collect();
        let base = envelope(&x).unwrap();
        assert!(base.iter().map(|v| v * v).sum::<f64>() > 1.0);
        for scale in [1e-300, 1e-200, 1e-30, 1e8] {
            let xs: Vec<f64> = x.iter().map(|v| v * scale).collect();
            let e = envelope(&xs).unwrap();
            assert!(
                e.iter().zip(&base).all(|(p, q)| (p - q).abs() < 1e-9),
                "scale {scale}"
            );
        }
    }

    /// The previous arithmetic form, kept as the reference for the bit-level one.
    fn f16_to_f64_reference(h: u16) -> f64 {
        let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
        let exp = ((h >> 10) & 0x1f) as i32;
        let mant = (h & 0x3ff) as f64;
        sign * match exp {
            0 => mant * 2f64.powi(-24),
            31 if mant == 0.0 => f64::INFINITY,
            31 => f64::NAN,
            _ => (1.0 + mant / 1024.0) * 2f64.powi(exp - 15),
        }
    }

    #[test]
    fn lag_query_distances_are_bitwise_identical() {
        let mut seed = 99u64;
        let mut rnd = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        for &w in &[512usize, 1024, 4096, 8192] {
            for _ in 0..60 {
                let (f1, f2, ph) = (5.0 + 80.0 * rnd(), 5.0 + 80.0 * rnd(), 100.0 * rnd());
                let x: Vec<f64> = (0..w)
                    .map(|i| ((i as f64 + ph) / f1).sin() * 1e3 + 300.0 * rnd())
                    .collect();
                let y: Vec<f64> = (0..w)
                    .map(|i| (i as f64 / f2).cos() * 900.0 + 300.0 * rnd())
                    .collect();
                let q = decode(&encode(&x).unwrap()).unwrap();
                let g = decode(&encode(&y).unwrap()).unwrap();
                let n = q.len();
                for max_lag in [0, 1, 7, 15, 16, (0.075 * n as f64) as usize, n / 2, n - 1] {
                    let a = distance(&q, &g, max_lag).unwrap();
                    let b = LagQuery::new(&q, max_lag).unwrap().distance(&g).unwrap();
                    assert_eq!(a.to_bits(), b.to_bits(), "w {w} lag {max_lag}");
                }
            }
        }
        // Constant envelopes decode to zeros: every sum is zero, distance 1 either way.
        let z = vec![0.0; 410];
        assert_eq!(LagQuery::new(&z, 30).unwrap().distance(&z).unwrap(), 1.0);
        assert!(LagQuery::new(&z, 410).is_none());
        assert!(LagQuery::new(&z, 30).unwrap().distance(&z[1..]).is_err());
    }

    #[test]
    fn f16_widening_is_bitwise_identical_to_the_reference() {
        for h in 0..=u16::MAX {
            let (a, b) = (f16_to_f64(h), f16_to_f64_reference(h));
            assert!(
                a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()),
                "{h:#06x}"
            );
        }
    }

    #[test]
    fn f16_matches_ieee_examples() {
        for (v, h) in [
            (0.0, 0x0000u16),
            (-0.0, 0x8000),
            (1.0, 0x3c00),
            (-2.0, 0xc000),
            (65504.0, 0x7bff),
            (65520.0, 0x7c00),
            (1e9, 0x7c00),
            (0.333_333_333_333, 0x3555),
            (6.103_515_625e-5, 0x0400),
            (5.960_464_477_539_063e-8, 0x0001),
            (2.0f64.powi(-25), 0x0000),
            (1.0 + 2.0f64.powi(-11), 0x3c00),
            (1.0 + 3.0 * 2.0f64.powi(-11), 0x3c02),
        ] {
            assert_eq!(f64_to_f16(v), h, "{v}");
        }
        for h in (0..0x7c00u16).step_by(7) {
            assert_eq!(f64_to_f16(f16_to_f64(h)), h);
        }
    }

    /// The FFT before #737 (twiddle loop outside, `sin_cos` per stage); kept as the bitwise reference.
    fn fft_reference(re: &mut [f64], im: &mut [f64], inverse: bool) {
        let n = re.len();
        let mut j = 0;
        for i in 1..n {
            let mut bit = n >> 1;
            while j & bit != 0 {
                j ^= bit;
                bit >>= 1;
            }
            j |= bit;
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let sign = if inverse { 1.0 } else { -1.0 };
        let mut len = 2;
        while len <= n {
            let half = len / 2;
            for k in 0..half {
                let (s, c) = (sign * 2.0 * std::f64::consts::PI * k as f64 / len as f64).sin_cos();
                for start in (0..n).step_by(len) {
                    let (a, b) = (start + k, start + k + half);
                    let tr = re[b] * c - im[b] * s;
                    let ti = re[b] * s + im[b] * c;
                    re[b] = re[a] - tr;
                    im[b] = im[a] - ti;
                    re[a] += tr;
                    im[a] += ti;
                }
            }
            len <<= 1;
        }
        if inverse {
            for i in 0..n {
                re[i] /= n as f64;
                im[i] /= n as f64;
            }
        }
    }

    #[test]
    fn fft_is_bitwise_identical_to_the_reference() {
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            // Mixed magnitudes and signs, including exact and signed zeros.
            match state % 11 {
                0 => 0.0,
                1 => -0.0,
                r => ((state >> 11) as f64 / (1u64 << 53) as f64 - 0.5) * 10f64.powi(r as i32 - 5),
            }
        };
        // Up to spectrum::MAX_SEGMENT (2^17), the largest transform any caller requests.
        for bits in 1..=17 {
            let n = 1usize << bits;
            for inverse in [false, true] {
                for real_input in [false, true] {
                    let x: Vec<f64> = (0..n).map(|_| next()).collect();
                    let y: Vec<f64> = (0..n)
                        .map(|_| if real_input { 0.0 } else { next() })
                        .collect();
                    let (mut re, mut im) = (x.clone(), y.clone());
                    let (mut re_ref, mut im_ref) = (x, y);
                    fft(&mut re, &mut im, inverse);
                    fft_reference(&mut re_ref, &mut im_ref, inverse);
                    for k in 0..n {
                        assert_eq!(
                            re[k].to_bits(),
                            re_ref[k].to_bits(),
                            "re n={n} inverse={inverse} k={k}"
                        );
                        assert_eq!(
                            im[k].to_bits(),
                            im_ref[k].to_bits(),
                            "im n={n} inverse={inverse} k={k}"
                        );
                    }
                }
            }
        }
        // Cached tables serve later calls of either direction unchanged.
        let x: Vec<f64> = (0..4096).map(|i| (i as f64 * 0.37).sin()).collect();
        for _ in 0..3 {
            for inverse in [true, false] {
                let (mut re, mut im) = (x.clone(), vec![0.0; 4096]);
                let (mut re_ref, mut im_ref) = (x.clone(), vec![0.0; 4096]);
                fft(&mut re, &mut im, inverse);
                fft_reference(&mut re_ref, &mut im_ref, inverse);
                assert!(re
                    .iter()
                    .zip(&re_ref)
                    .all(|(a, b)| a.to_bits() == b.to_bits()));
                assert!(im
                    .iter()
                    .zip(&im_ref)
                    .all(|(a, b)| a.to_bits() == b.to_bits()));
            }
        }
    }

    /// The floating-point step of the Lean proof (`formal/lean/Morlet/Fft.lean`, `table_angle_eq`): the table
    /// angle of entry `k * 2^e` over `n` equals the old angle of `k` over `len = n / 2^e`, bit for bit, for every
    /// size up to `spectrum::MAX_SEGMENT`, every stage and both directions.
    #[test]
    fn twiddle_angles_match_for_every_size() {
        assert_eq!(crate::spectrum::MAX_SEGMENT, 1 << 17);
        for m in 1..=17u32 {
            let n = 1usize << m;
            for p in 0..m {
                let (len, e) = (1usize << (p + 1), m - p - 1);
                for k in 0..len / 2 {
                    let j = k << e;
                    for sign in [-1.0f64, 1.0] {
                        let old = sign * 2.0 * std::f64::consts::PI * k as f64 / len as f64;
                        let new = sign * 2.0 * std::f64::consts::PI * j as f64 / n as f64;
                        assert_eq!(
                            old.to_bits(),
                            new.to_bits(),
                            "n={n} len={len} k={k} sign={sign}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn fft_roundtrip_and_tone() {
        let n = 1024;
        let x: Vec<f64> = (0..n)
            .map(|i| (i as f64 * 0.37).sin() + 0.1 * i as f64 / n as f64)
            .collect();
        let (mut re, mut im) = (x.clone(), vec![0.0; n]);
        fft(&mut re, &mut im, false);
        fft(&mut re, &mut im, true);
        for (a, b) in re.iter().zip(&x) {
            assert!((a - b).abs() < 1e-12);
        }
        assert!(im.iter().all(|v| v.abs() < 1e-12));
    }

    #[test]
    fn envelope_shape_and_validation() {
        let x: Vec<f64> = (0..4096)
            .map(|i| ((i as f64) / 7.0).sin() * (1.0 + (i / 1000) as f64))
            .collect();
        let env = envelope(&x).unwrap();
        assert_eq!(env.len(), 410);
        let mean = env.iter().sum::<f64>() / 410.0;
        let var = env.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / 410.0;
        assert!(mean.abs() < 1e-12 && (var - 1.0).abs() < 1e-12);
        assert!(envelope(&x[..4000]).is_err());
        assert!(envelope(&[1.0; 256]).is_err());
        assert_eq!(envelope(&[3.0; 512]).unwrap(), vec![0.0; 52]);
    }

    #[test]
    fn stored_form_roundtrips_and_rejects_corruption() {
        let x: Vec<f64> = (0..2048)
            .map(|i| ((i * 7919) % 101) as f64 - 50.0)
            .collect();
        let b = encode(&x).unwrap();
        assert_eq!(b.len(), 1 + 2 * 205);
        let d = decode(&b).unwrap();
        let full = envelope(&x).unwrap();
        assert!(d.iter().zip(&full).all(|(a, b)| (a - b).abs() < 5e-3));
        assert!(decode(&b[..b.len() - 2]).is_err());
        let mut bad = b.clone();
        bad[0] = 2;
        assert!(decode(&bad).is_err());
        let mut inf = b.clone();
        inf[1] = 0x00;
        inf[2] = 0x7c;
        assert!(decode(&inf).is_err());
    }

    #[test]
    fn matches_the_evaluated_python_definition() {
        let fixtures: serde_json::Value = serde_json::from_str(include_str!(
            "../../../testdata/xc-envelope-f16-v1/fixtures.json"
        ))
        .unwrap();
        for (name, case) in fixtures["cases"].as_object().unwrap() {
            let x: Vec<f64> = case["samples"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap())
                .collect();
            let expected: Vec<f64> = case["envelope"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap())
                .collect();
            let env = envelope(&x).unwrap();
            assert_eq!(env.len(), expected.len(), "{name}");
            let worst = env
                .iter()
                .zip(&expected)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f64::max);
            assert!(worst < 1e-9, "{name}: {worst}");
            let hex: String = encode(&x).unwrap()[1..]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            assert_eq!(hex, case["f16_hex"].as_str().unwrap(), "{name}");
        }
    }

    #[test]
    fn distance_is_shift_tolerant() {
        let x: Vec<f64> = (0..4096)
            .map(|i| (-((i as f64 - 2000.0) / 150.0).powi(2)).exp() * ((i as f64) / 3.0).sin())
            .collect();
        let mut shifted = vec![0.0; 4096];
        shifted[100..].copy_from_slice(&x[..3996]);
        let (a, b) = (envelope(&x).unwrap(), envelope(&shifted).unwrap());
        assert!(distance(&a, &a, 30).unwrap().abs() < 1e-12);
        let aligned = distance(&a, &b, 30).unwrap();
        let unaligned = distance(&a, &b, 0).unwrap();
        assert!(
            aligned < 0.05 && unaligned > aligned + 0.1,
            "{aligned} {unaligned}"
        );
        assert!(distance(&a, &b[..400], 30).is_err());
    }

    #[test]
    fn shifted_probes_reproduce_every_lag_term_and_the_distance() {
        let mut seed = 7u64;
        let mut next = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64 - 0.5
        };
        let q: Vec<f64> = (0..410).map(|_| next()).collect();
        let g: Vec<f64> = (0..410).map(|_| next()).collect();
        let n = q.len();
        let mut best = f64::NEG_INFINITY;
        for lag in -30isize..=30 {
            let p = shifted(&q, lag).unwrap();
            let dot: f64 = p.iter().zip(&g).map(|(a, b)| a * b).sum();
            let term: f64 = if lag >= 0 {
                (0..n - lag as usize)
                    .map(|t| q[t + lag as usize] * g[t])
                    .sum()
            } else {
                let l = lag.unsigned_abs();
                (0..n - l).map(|t| g[t + l] * q[t]).sum()
            };
            assert!((dot - term).abs() < 1e-12, "lag {lag}");
            best = best.max(dot);
        }
        assert!((1.0 - best / n as f64 - distance(&q, &g, 30).unwrap()).abs() < 1e-12);
        assert_eq!(shifted(&q, 0).unwrap(), q);
        assert!(
            shifted(&q, 410).is_err() && shifted(&q, -410).is_err() && shifted(&[], 0).is_err()
        );
    }

    #[test]
    fn batched_windows_equal_per_window_encoding() {
        let x: Vec<f64> = (0..20_000)
            .map(|i| ((i * 7919 % 211) as f64 - 105.0) + ((i as f64) / 40.0).sin() * 300.0)
            .collect();
        let sizes = [4096usize, 3000, 4096, 5000, 3808];
        let mut chunks = vec![];
        let mut at = 0usize;
        for n in sizes {
            chunks.push((at as i64, grizzbit::encode(&x[at..at + n], 1.0).unwrap()));
            at += n;
        }
        let refs: Vec<(i64, &[u8])> = chunks.iter().map(|(s, e)| (*s, e.as_slice())).collect();
        let got = encode_windows(&refs, 2048, 20_000, 4096, 2048, 100).unwrap();
        let expected: Vec<i64> = (1..)
            .map(|k| k * 2048)
            .take_while(|s| s + 4096 <= 20_000)
            .collect();
        assert_eq!(got.iter().map(|(s, _)| *s).collect::<Vec<_>>(), expected);
        for (s, env) in &got {
            let a = *s as usize;
            assert_eq!(env, &encode(&x[a..a + 4096]).unwrap());
        }
        assert_eq!(
            encode_windows(&refs, 0, 20_000, 4096, 2048, 3)
                .unwrap()
                .len(),
            3
        );
        assert!(encode_windows(&refs[1..], 0, 20_000, 4096, 2048, 3).is_err()); // window before the chunks
        let gap = [refs[0], refs[2]];
        assert!(encode_windows(&gap, 0, 20_000, 4096, 2048, 10).is_err()); // not contiguous
    }

    /// The scoring loop before lags were blocked; kept as the bitwise reference.
    fn distance_one_lag_at_a_time(q: &[f64], g: &[f64], max_lag: usize) -> f64 {
        let n = q.len();
        let mut best = f64::NEG_INFINITY;
        for lag in 0..=max_lag {
            let pos: f64 = (0..n - lag).map(|t| q[t + lag] * g[t]).sum();
            best = best.max(pos);
            if lag > 0 {
                let neg: f64 = (0..n - lag).map(|t| q[t] * g[t + lag]).sum();
                best = best.max(neg);
            }
        }
        1.0 - best / n as f64
    }

    #[test]
    fn blocked_lags_are_bitwise_identical() {
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1u64 << 53) as f64 * 6.0 - 3.0
        };
        for n in [52, 103, 410, 820, 3277] {
            for _ in 0..20 {
                let q: Vec<f64> = (0..n).map(|_| next()).collect();
                let g: Vec<f64> = (0..n).map(|_| next()).collect();
                for max_lag in [0, 1, 7, 8, 9, 15, 16, 17, 30, 61, n / 2, n - 1]
                    .into_iter()
                    .filter(|&l| l < n)
                {
                    let got = distance(&q, &g, max_lag).unwrap();
                    let want = distance_one_lag_at_a_time(&q, &g, max_lag);
                    assert_eq!(got.to_bits(), want.to_bits(), "n {n} max_lag {max_lag}");
                }
            }
        }
        let zeros = vec![0.0; 410];
        assert_eq!(
            distance(&zeros, &zeros, 30).unwrap(),
            distance_one_lag_at_a_time(&zeros, &zeros, 30)
        );
    }

    #[test]
    fn distance_semantics_for_agents() {
        // What the distance does and does not mean (docs/mcp.md, issue #157).
        let n = 4096;
        let lag = 30;
        let burst = |t: usize| 1.0 + 4.0 * (-(((t as f64) - 2000.0) / 300.0).powi(2)).exp();
        let a: Vec<f64> = (0..n).map(|t| burst(t) * (t as f64 * 0.9).sin()).collect();
        let ea = envelope(&a).unwrap();
        // A constant window has an all-zero envelope: distance 1 to everything, itself included.
        let flat = envelope(&vec![2.5; n]).unwrap();
        assert!(flat.iter().all(|v| *v == 0.0));
        assert_eq!(distance(&flat, &flat, lag).unwrap(), 1.0);
        assert_eq!(distance(&flat, &ea, lag).unwrap(), 1.0);
        // Level is normalised away: a scaled and offset copy has distance ~0 (same samples are not needed).
        let scaled: Vec<f64> = a.iter().map(|v| 1000.0 * v + 7.0).collect();
        assert!(distance(&ea, &envelope(&scaled).unwrap(), lag).unwrap() < 1e-9);
        // The same modulation on another carrier is close too: the distance compares envelopes,
        // not frequency content.
        let other: Vec<f64> = (0..n).map(|t| burst(t) * (t as f64 * 0.37).sin()).collect();
        let d_other = distance(&ea, &envelope(&other).unwrap(), lag).unwrap();
        assert!(d_other < 0.1, "{d_other}");
        // A different modulation is far.
        let late: Vec<f64> = (0..n)
            .map(|t| burst((t + 1500) % n) * (t as f64 * 0.9).sin())
            .collect();
        assert!(distance(&ea, &envelope(&late).unwrap(), lag).unwrap() > 0.5);
    }

    // Shared with the Lean model check `formal/lean/Morlet/FftModelCheck.lean` (#740): inputs, the twiddle
    // table and the outputs of this `fft`, as hex f64 bits. The Lean check evaluates `Fft.fftNew` with
    // `Fft.rustButterfly` over IEEE doubles and bit reversal `FftDft.rev` on the same inputs and table, and
    // fails unless every output bit matches. This test fails unless Rust's bit reversal and stages, given the
    // recorded table, still produce the recorded outputs (platform independent: IEEE `+ - * /` only). The
    // recorded table comes from `twiddles` on the platform that wrote the file; neither side validates it.
    const MODEL_FIXTURE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../testdata/fft-model/v1.txt"
    );
    const MODEL_SIZES: [usize; 8] = [1, 2, 4, 8, 16, 32, 64, 128];

    fn model_inputs(n: usize, inverse: bool) -> (Vec<f64>, Vec<f64>) {
        let mut state = 0x7374_3740 ^ (n as u64) << 1 ^ inverse as u64;
        let mut next = || {
            // splitmix64
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        };
        let mut sample = |i: usize| match i % 17 {
            0 => 0.0,
            5 => -0.0,
            _ => {
                let u = (next() >> 11) as f64 / (1u64 << 53) as f64 - 0.5;
                u * 10f64.powi((next() % 9) as i32 - 4)
            }
        };
        let re = (0..n).map(&mut sample).collect();
        let im = (0..n).map(|i| sample(i + 3)).collect();
        (re, im)
    }

    fn hex(v: &[f64]) -> String {
        v.iter().map(|x| format!("{:016x}", x.to_bits())).collect()
    }

    fn model_fixture_text() -> String {
        let mut out = String::from(
            "# fft model fixture v1 (#740): n inverse, then in_re in_im cos sin out_re out_im\n",
        );
        for &n in &MODEL_SIZES {
            for inverse in [false, true] {
                let (mut re, mut im) = model_inputs(n, inverse);
                let (in_re, in_im) = (re.clone(), im.clone());
                let table = twiddles(n, inverse);
                fft(&mut re, &mut im, inverse);
                out.push_str(&format!("case {n} {}\n", inverse as u8));
                for (name, v) in [
                    ("in_re", &in_re),
                    ("in_im", &in_im),
                    ("cos", &table.0),
                    ("sin", &table.1),
                    ("out_re", &re),
                    ("out_im", &im),
                ] {
                    if v.is_empty() {
                        out.push_str(&format!("{name}\n"));
                    } else {
                        out.push_str(&format!("{name} {}\n", hex(v)));
                    }
                }
            }
        }
        out
    }

    /// Parses the fixture into (n, inverse, [in_re, in_im, cos, sin, out_re, out_im]).
    fn parse_model_fixture(text: &str) -> Vec<(usize, bool, Vec<Vec<f64>>)> {
        let mut lines = text.lines().skip(1);
        let mut cases = Vec::new();
        while let Some(head) = lines.next() {
            let mut head = head.split(' ');
            assert_eq!(head.next(), Some("case"));
            let n: usize = head.next().unwrap().parse().unwrap();
            let inverse = match head.next() {
                Some("0") => false,
                Some("1") => true,
                other => panic!("fixture case n={n}: inverse must be 0 or 1, not {other:?}"),
            };
            let fields = (0..6)
                .map(|_| {
                    let words = lines.next().unwrap().split(' ').nth(1).unwrap_or("");
                    (0..words.len() / 16)
                        .map(|i| {
                            f64::from_bits(
                                u64::from_str_radix(&words[16 * i..16 * i + 16], 16).unwrap(),
                            )
                        })
                        .collect()
                })
                .collect();
            cases.push((n, inverse, fields));
        }
        cases
    }

    #[test]
    fn fft_matches_the_lean_model_fixture() {
        let text = std::fs::read_to_string(MODEL_FIXTURE).expect("testdata/fft-model/v1.txt");
        let cases = parse_model_fixture(&text);
        let keys: Vec<(usize, bool)> = cases.iter().map(|(n, inverse, _)| (*n, *inverse)).collect();
        let expected: Vec<(usize, bool)> = MODEL_SIZES
            .iter()
            .flat_map(|&n| [(n, false), (n, true)])
            .collect();
        assert_eq!(
            keys, expected,
            "fixture cases must be every size in MODEL_SIZES, both directions, in order"
        );
        for (n, inverse, f) in cases {
            let (mut re, mut im) = model_inputs(n, inverse);
            assert_eq!(
                (hex(&re), hex(&im)),
                (hex(&f[0]), hex(&f[1])),
                "inputs, n={n}"
            );
            // Bit reversal and stages as in `fft`, with the recorded table: independent of the platform's
            // `sin_cos`, which only the Lean-side comparison's inputs come from.
            bit_reverse(&mut re, &mut im);
            fft_stages(&mut re, &mut im, inverse, &f[2], &f[3]);
            assert_eq!(
                (hex(&re), hex(&im)),
                (hex(&f[4]), hex(&f[5])),
                "fft no longer reproduces the Lean model fixture, n={n} inverse={inverse}"
            );
        }
        // Where the platform's sin_cos gives the recorded table, the full `fft` reproduces the file too.
        if model_fixture_text() == text {
            eprintln!("fft model fixture: this platform also reproduces the recorded twiddles");
        }
    }

    /// Writes the fixture, only with `MORLET_WRITE_FFT_FIXTURE=1`: run once when it is created, never to hide a
    /// failure. Selecting ignored tests alone does not touch the checked-in file.
    #[test]
    #[ignore]
    fn write_the_lean_model_fixture() {
        if std::env::var("MORLET_WRITE_FFT_FIXTURE").as_deref() != Ok("1") {
            eprintln!("set MORLET_WRITE_FFT_FIXTURE=1 to rewrite testdata/fft-model/v1.txt");
            return;
        }
        std::fs::create_dir_all(std::path::Path::new(MODEL_FIXTURE).parent().unwrap()).unwrap();
        std::fs::write(MODEL_FIXTURE, model_fixture_text()).unwrap();
    }

    /// A double-double number `hi + lo` (about 106 significant bits), for the reference transform of
    /// `fft_error_is_within_the_proved_bound`.
    #[derive(Clone, Copy)]
    struct Dd(f64, f64);

    fn dd_quick(a: f64, b: f64) -> Dd {
        let s = a + b;
        Dd(s, b - (s - a))
    }

    fn dd_two_sum(a: f64, b: f64) -> Dd {
        let s = a + b;
        let bb = s - a;
        Dd(s, (a - (s - bb)) + (b - bb))
    }

    impl Dd {
        fn add(self, o: Dd) -> Dd {
            let s = dd_two_sum(self.0, o.0);
            let t = dd_two_sum(self.1, o.1);
            let v = dd_quick(s.0, s.1 + t.0);
            dd_quick(v.0, v.1 + t.1)
        }
        fn neg(self) -> Dd {
            Dd(-self.0, -self.1)
        }
        fn sub(self, o: Dd) -> Dd {
            self.add(o.neg())
        }
        fn mul(self, o: Dd) -> Dd {
            let p = self.0 * o.0;
            let e = self.0.mul_add(o.0, -p);
            dd_quick(p, e + (self.0 * o.1 + self.1 * o.0))
        }
        fn div_f(self, b: f64) -> Dd {
            let q1 = self.0 / b;
            let p = Dd(q1 * b, q1.mul_add(b, -(q1 * b)));
            let r = self.sub(p);
            dd_quick(q1, r.0 / b)
        }
        /// `self - x` for a double `x`, rounded to a double.
        fn diff(self, x: f64) -> f64 {
            (x - self.0) - self.1
        }
    }

    /// `(cos θ, sin θ)` by their Taylor series in double-double, for `0 ≤ θ ≤ π`.
    fn dd_cos_sin(x: Dd) -> (Dd, Dd) {
        let x2 = x.mul(x);
        let (mut c, mut s, mut tc, mut ts) = (Dd(1.0, 0.0), x, Dd(1.0, 0.0), x);
        for k in 1..40 {
            let k = k as f64;
            tc = tc.mul(x2).div_f((2.0 * k - 1.0) * (2.0 * k)).neg();
            ts = ts.mul(x2).div_f((2.0 * k) * (2.0 * k + 1.0)).neg();
            c = c.add(tc);
            s = s.add(ts);
        }
        (c, s)
    }

    /// The forward radix-2 transform in double-double, with double-double twiddles `(cos, sin)` of length `n / 2`.
    fn dd_fft(re: &mut [Dd], im: &mut [Dd], cos: &[Dd], sin: &[Dd]) {
        let n = re.len();
        let mut j = 0;
        for i in 1..n {
            let mut bit = n >> 1;
            while j & bit != 0 {
                j ^= bit;
                bit >>= 1;
            }
            j |= bit;
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut len = 2;
        while len <= n {
            let step = n / len;
            for start in (0..n).step_by(len) {
                for k in 0..len / 2 {
                    let (c, s) = (cos[k * step], sin[k * step]);
                    let (a, b) = (start + k, start + k + len / 2);
                    let tr = re[b].mul(c).sub(im[b].mul(s));
                    let ti = re[b].mul(s).add(im[b].mul(c));
                    re[b] = re[a].sub(tr);
                    im[b] = im[a].sub(ti);
                    re[a] = re[a].add(tr);
                    im[a] = im[a].add(ti);
                }
            }
            len <<= 1;
        }
    }

    #[test]
    fn inverse_rounds_each_subnormal_quotient_once() {
        // A two-point impulse gives exact quotients of 0.5 and 1.5
        // subnormal units. Both ties round to the even significand.
        let mut re = [f64::from_bits(1), 0.];
        let mut im = [f64::from_bits(3), 0.];
        fft(&mut re, &mut im, true);
        assert_eq!(re, [0.; 2]);
        assert_eq!(im, [f64::from_bits(2); 2]);
        let mut re = [0.25];
        let mut im = [-0.5];
        fft(&mut re, &mut im, true);
        assert_eq!((re, im), ([0.25], [-0.5]));
    }

    // Start from the actual rounded forward bins, including the forward transform's error.
    fn check_round_trip(input: &[(f64, f64)], re: &mut [f64], im: &mut [f64], bound: f64) -> f64 {
        fft(re, im, true);
        let mut worst = 0.0_f64;
        for (k, &(a, b)) in input.iter().enumerate() {
            let error = (re[k] - a).hypot(im[k] - b);
            assert!(
                error <= bound,
                "n={} round trip bin={k}: {error:e} > {bound:e}",
                input.len()
            );
            worst = worst.max(error);
        }
        worst
    }

    /// The numerical side of the Lean bounds (`fft_error_closed`, `ifft_error_dft`, #749):
    /// - its twiddle premise: every table entry is within `τ = 2^-50` of the exact twiddle. An entry carries the
    ///   error of `(2π)_f64` (up to 1.2e-16 at angle π), the rounding of `2π·j` (half an ulp of the angle, up to
    ///   2.2e-16) and that of `sin_cos`; entries measured up to 4e-16, so 2^-51 = 4.4e-16 would leave no margin;
    /// - for inputs of modulus at most 1, set E = log2(n) · (L + H) with the constants from
    ///   `formal/lean/scripts/fft_error_constants.py`. The bound per bin is n · E for the forward transform
    ///   and (1 + u) · E + u + r · eta for the normalized inverse, including rounding both final divisions.
    ///
    /// The reference is an independent double-double transform (about 106 bits), so its own error is negligible
    /// here. The test reports how far below the bound the measured error is; the bound is for the worst case.
    #[test]
    fn fft_error_is_within_the_proved_bound() {
        const M_MAX: u32 = 17;
        let tau = 2f64.powi(-50);
        let l = f64::from_bits(0x3CC8_D413_CCD0_0053); // 0x1.8d413ccd00053p-51, an upper bound of L
        let mut worst_twiddle = 0.0f64;
        let mut worst_ratio = [0.0f64; 2];
        let mut worst_round_trip = 0.0_f64;
        let h = f64::from_bits(2); // 2^-1073, an upper bound of H
        let u = f64::EPSILON / 2.;
        let r_eta = f64::from_bits(1); // upper bound since r < 2 and eta = 2^-1075
        let pi = Dd(std::f64::consts::PI, 1.224_646_799_147_353_2e-16);
        // exact twiddles of the largest size; entry `j` of size `n` is entry `j * (N / n)` here
        let big = 1usize << M_MAX;
        let (cos_big, sin_big): (Vec<Dd>, Vec<Dd>) = (0..big / 2)
            .map(|j| {
                let (c, s) = dd_cos_sin(pi.mul(Dd(2.0 * j as f64, 0.0)).div_f(big as f64));
                (c, s.neg()) // forward: e^(-2πij/n)
            })
            .unzip();
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 11) as f64 / (1u64 << 53) as f64 - 0.5) * 1.4 // in [-0.7, 0.7]: modulus below 1
        };
        for m in 1..=M_MAX {
            let n = 1usize << m;
            let stride = big / n;
            let cos: Vec<Dd> = (0..n / 2).map(|j| cos_big[j * stride]).collect();
            let random: Vec<(f64, f64)> = (0..n).map(|_| (next(), next())).collect();
            let constant = vec![(0.7, 0.7); n];
            for inverse in [false, true] {
                let sin: Vec<Dd> = (0..n / 2)
                    .map(|j| {
                        let s = sin_big[j * stride];
                        if inverse {
                            s.neg()
                        } else {
                            s
                        }
                    })
                    .collect();
                let t = twiddles(n, inverse);
                for j in 0..n / 2 {
                    let d = cos[j].diff(t.0[j]).hypot(sin[j].diff(t.1[j]));
                    assert!(
                        d <= tau,
                        "n={n} inverse={inverse} j={j}: twiddle off by {d:e}"
                    );
                    worst_twiddle = worst_twiddle.max(d);
                }
                // Round 1+u up, then allow for rounding in the evaluation of the bound.
                let e = m as f64 * (l + h);
                let bound = if inverse {
                    (1. + f64::EPSILON) * e + u + r_eta
                } else {
                    n as f64 * e
                } * (1. + 1e-12);
                for input in [&random, &constant] {
                    let mut re: Vec<f64> = input.iter().map(|v| v.0).collect();
                    let mut im: Vec<f64> = input.iter().map(|v| v.1).collect();
                    let mut rre: Vec<Dd> = re.iter().map(|&v| Dd(v, 0.0)).collect();
                    let mut rim: Vec<Dd> = im.iter().map(|&v| Dd(v, 0.0)).collect();
                    fft(&mut re, &mut im, inverse);
                    dd_fft(&mut rre, &mut rim, &cos, &sin);
                    if inverse {
                        for v in rre.iter_mut().chain(&mut rim) {
                            *v = v.div_f(n as f64);
                        }
                    }
                    let mut worst = 0.0_f64;
                    for k in 0..n {
                        let error = rre[k].diff(re[k]).hypot(rim[k].diff(im[k]));
                        assert!(
                            error <= bound,
                            "n={n} inverse={inverse} bin={k}: {error:e} > {bound:e}"
                        );
                        worst = worst.max(error);
                    }
                    let ratio = &mut worst_ratio[usize::from(inverse)];
                    *ratio = ratio.max(worst / bound);
                    if m == M_MAX {
                        eprintln!("n={n} inverse={inverse}: largest bin error {worst:.3e}, bound {bound:.3e}");
                    }
                    if !inverse {
                        // FftError.round_trip_error with M = 1. D bounds the forward
                        // error and P bounds the magnitude entering the inverse.
                        let d = n as f64 * e;
                        let p = n as f64 + d;
                        let total = m as f64 * (l * p + h) + d;
                        let limit = ((1. + f64::EPSILON) * total + u + r_eta) * (1. + 1e-12);
                        let err = check_round_trip(input, &mut re, &mut im, limit);
                        worst_round_trip = worst_round_trip.max(err / limit);
                        if m == M_MAX {
                            eprintln!(
                                "n={n} round trip: largest error {err:.3e}, bound {limit:.3e}"
                            );
                        }
                    }
                }
            }
        }
        eprintln!("largest twiddle error {worst_twiddle:.3e} (premise: {tau:.3e})");
        eprintln!("largest error / bound over all sizes (forward, inverse): {worst_ratio:?}");
        eprintln!("largest round-trip error / bound: {worst_round_trip:.3e}");
    }
}
