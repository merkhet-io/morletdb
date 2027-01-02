# Spectral analysis (experimental, SQL 0.3.19)

Spectra, spectrograms and condition indicators of stored recordings, computed on request (#661). They read the samples
through `morlet_read_interval_raw`, so a caller sees exactly what that read allows: the same visibility (row security,
table privileges), the same coverage checks and the same errors. Nothing is stored, resampled or interpolated, and the
samples are used exactly as stored, signed zero included. [MorletDB Studio](../tools/viewer/README.md) builds on
these functions.

The functions need a collection with encoded chunks, as every collection created since SQL 0.2 has. On a legacy
collection without them they refuse, with the raw read's message, rather than read it another way.

```sql
-- the spectrum of the first 30 s of a 25.6 kHz recording, 12,800 lines, peak amplitude in the recording's unit
SELECT segment_samples, segments_averaged, bin_width_hz, unit, spectrum[1:10]
FROM morlet_spectrum('public.demo_bearing', 'pump-7-de-2026-10-15', 0, 768000, lines => 12800);

-- a spectrogram: at most 600 columns of averaged segments, 256 values per column
SELECT column_index, start_sample, end_sample, spectrum
FROM morlet_spectrogram('public.demo_bearing', 'pump-7-de-2026-10-15', 0, 768000, lines => 800,
                        max_columns => 600, max_bins => 256);

-- condition indicators and band RMS (bands as an n x 2 array of [low, high) in Hz)
SELECT rms, peak, crest_factor, kurtosis, band_rms
FROM morlet_interval_indicators('public.demo_bearing', 'pump-7-de-2026-10-15', 0, 768000,
                                ARRAY[[10, 1000], [2000, 5000]]);
```

## Spectrum

`morlet_spectrum(collection, recording, start, end, segment, resolution_hz, lines, overlap, window, scaling, detrend)`

Welch's method over the half-open sample interval `[start, end)`:
1. The interval is cut into segments of `segment` samples (a power of two, 16 to 131,072). They start every
   `round(segment × (1 − overlap))` samples (overlap in [0, 1), default 0.5), as many whole segments as fit.
2. Each segment is detrended: `mean` (default), `linear` (least-squares line) or `none`.
3. Each segment is multiplied by the window. Windows are periodic: `hann` (default), `hamming`, `blackman-harris`
   (4 terms), `flattop` (5 terms) or `rectangular`.
4. The power spectra |X_k|² of the segments are averaged, giving `segment / 2 + 1` one-sided bins at
   `k × sample_rate / segment` Hz.

`scaling` selects the values:

| scaling | value of bin k | unit |
|---|---|---|
| `amplitude` (default) | `2 · sqrt(mean |X_k|²) / Σw`: the peak amplitude of a sinusoid centred on the bin | the recording's unit |
| `rms` | the amplitude divided by √2: that sinusoid's RMS | the recording's unit |
| `psd` | `2 · mean |X_k|² / (rate · Σw²)`: one-sided power spectral density | unit²/Hz |

DC and the Nyquist bin are never doubled, and their RMS and amplitude scalings coincide.
By Parseval, summing PSD times `bin_width_hz` gives the average over segments of `Σ(w² x²) / Σw²`,
where x is the detrended signal. With a rectangular window and no overlap this is the mean square of
the samples in complete segments. It equals the variance when their mean is zero. For constant 2 and
`detrend => 'none'`, the integral is 4 and the variance is zero. Overlap changes the weighting.

A tone between two bins loses amplitude in every window except `flattop` (less than
0.02 dB there; Hann loses about 1.4 dB). Use `flattop` to read amplitudes, `hann` to separate close frequencies.

**Very small and very large signals.** The transform uses power-of-two scaling outside the
range 2⁻²⁵² to 2²⁵². For a very large peak, samples at risk of disappearing in the scaling
step take a separate transform. Each frequency bin chooses its own power scale from nonzero
contributions. Silent segments still count in the average. To allow for FFT and window rounding,
an amplitude or RMS up to 64 machine epsilons above the largest finite value is capped at
that value. Larger overflows remain infinite.
Finite precision can still mask a weak component through leakage or cancellation.

A 1e−200 tone can have representable amplitude and RMS while its PSD rounds to zero. The
smallest positive binary64 subnormal is about 4.94e−324. Amplitude and RMS reductions scale
before squaring. PSD reductions use a scaled average when summing finite densities would overflow.

`window` is a reserved word in PostgreSQL: pass it by name with quotes, `"window" => 'flattop'`.

**Segment.** Give at most one of:
- `segment`: in samples;
- `resolution_hz`: the smallest power of two with `rate / segment ≤ resolution_hz`;
- `lines`: the usual 2.56 samples per analysis line, so 3,200 lines are 8,192 samples.

Without any, the segment is the smallest power of two that resolves 1 Hz or finer at the recording's sample rate,
shortened to the largest power of two that fits the interval. That is 1,024 samples at 1 kHz, 8,192 at 5.12 kHz and
65,536 at 64 kHz. The result depends only on the arguments: there is no server setting.

**Result.** One row: `sample_rate_hz`, `segment_samples`, `segments_averaged`, `overlap_fraction`, `bin_width_hz`,
`enbw_hz` (the window's equivalent noise bandwidth in Hz), `window_function`, `value_scaling`, `trend_removal`,
`unit`, `interpretation_revision` (NULL without interpretation history) and `spectrum` (the values, bin 0 first).

**Limits.** At most 4,194,304 samples per interval, and at most 67,108,864 transformed samples per call (segments ×
segment length), so heavy overlap cannot turn one call into millions of transforms. An interval shorter than one
segment, a segment that is not a power of two, an unknown window, scaling or detrend, two segment choices at once, or
too much work are refused, never adjusted. The automatic segment resolves 1 Hz or finer only up to 131,072 Hz (the
largest segment, 131,072 samples) and only when the interval holds a whole segment of that length; otherwise it is
coarser, and `bin_width_hz` says how coarse.

## Envelope spectrum

`morlet_envelope_spectrum(collection, recording, start, end, band_low_hz, band_high_hz, segment, resolution_hz, lines,
overlap, window, scaling)`

Bearing and gear defects produce short impacts that ring a structural resonance. Their repetition rate (the outer-race
frequency, for example) hardly shows in the plain spectrum, but it does show in the spectrum of the resonance's
envelope. The steps for each segment, placed as for the spectrum:
1. Remove the mean and transform.
2. Keep only the bins in `[band_low_hz, band_high_hz)` as an analytic signal (the negative frequencies dropped, the
   positive ones doubled). This is a rectangular filter in the segment's frequency domain.
3. Transform back; the magnitude is the envelope.
4. Remove the envelope's mean, apply the window, and average its power spectrum. Scaling is as for `morlet_spectrum`.

For a sinusoidal carrier of peak amplitude A multiplied by `1 + m·sin(2π f t)` with `0 ≤ m ≤ 1`,
the unreduced envelope amplitude at f is `abs(A)·m` in channel units. With a unit carrier this
gives m directly. To recover the dimensionless modulation index in general, divide the peak
by the nonzero carrier peak amplitude measured in the original signal with the same amplitude scaling.
For example, a 0.6 V envelope peak and a 3 V carrier give `m = 0.6 / 3 = 0.2`. The envelope spectrum
has its mean removed, so its DC bin cannot supply the carrier reference.

Use amplitude scaling, the same interval and the same window for both spectra. The formula assumes
a steady carrier and modulation depth, resolved bin-centered carrier and modulation tones, and both
sidebands strictly between DC and Nyquist and inside the selected band.
Bins outside the band, energy leaking across its edges and sidebands that fall outside it change the recovered depth.
Choose the band around the resonance the impacts excite, for example from the spectrogram. The band must lie within
`0 <= low < high <= half the sample rate`. Count usable bins by counting integers k with
`1 ≤ k < segment_samples / 2` and `low ≤ k × bin_width_hz < high`. At 4096 Hz with 4096 samples,
[700.1, 700.2) Hz retains zero bins, [700, 701) retains one and [700, 900) retains 200.
Since SQL 0.3.23 a band with fewer than two usable bins raises an error before the FFT.
One Fourier component has constant analytic magnitude and cannot resolve modulation.
Widen the band or choose a longer segment for finer resolution. Silence in a supported
band can legitimately yield a zero spectrum.

The result row is that of `morlet_spectrum` without `trend_removal` (the envelope always has its mean removed), with
`band_from_hz` and `band_to_hz` added.

## Spectrogram

`morlet_spectrogram(…same arguments…, max_columns => 800, max_bins => 512)`

The interval's segments are placed as for the spectrum and grouped into at most `max_columns` (1 to 4,096) columns of
consecutive segments. Each column is the averaged spectrum of its group: columns are never subsampled, so a short event
still contributes to the column that holds it. A column with more than `max_bins` values (1 to 65,537) has adjacent
bins combined. For `amplitude` and `rms`, reduction takes the root of the sum of squared displayed magnitudes.
A unit cosine at bin 128 in a 4096-point periodic Hann window peaks at 1 but gives √1.5 ≈ 1.224745
when its amplitude spectrum is reduced to one value. The adjacent bins each contribute 0.5².

For physical power, sum the PSD bins and multiply by the returned `bin_width_hz`. This works after
reduction too, since each reduced density is the sum divided by `bin_factor` (#672).

For **unreduced** RMS bins, the same power is the sum of their squares times
`(sample_rate_hz / segment_samples) / enbw_hz`. For peak amplitudes, halve each squared interior
term first, leaving DC and Nyquist unchanged. Obtain `enbw_hz` from `morlet_spectrum` with the same
segment length, rate and window. A spectrogram column reports the width of a displayed bin, which
includes the reduction factor. For example, a 64-point periodic Hann window at 256 Hz has 4 Hz
spacing and 6 Hz equivalent noise bandwidth, so the RMS sum of squares is multiplied by 4/6.

`bin_factor` says how many bins each value covers, and `bin_width_hz` is the width of one value. The last value covers
the bins that remain, which can be fewer than `bin_factor`; it ends at half the sample rate. Its density is still
divided by the full `bin_factor`, so the sum stays exact, but it understates the density of those few bins. The work limits are 268,435,456 transformed samples per
spectrogram and, as for one spectrum, 67,108,864 per column; with heavy overlap raise `max_columns` so that each column
holds fewer segments.

Each column reads only its own samples, so an interval may hold up to 67,108,864 samples, while one column spans at most
4,194,304 (otherwise raise `max_columns`). The whole requested interval is still checked like a read: samples after
the last whole segment belong to no column, but an end past the recording, unavailable samples or an invisible
recording raise the same errors as `morlet_spectrum` (#674). Before bin reduction, a column equals `morlet_spectrum` of its own
`[start_sample, end_sample)` with the same arguments: with `max_bins` at or above `segment / 2 + 1` it is equal as
returned, otherwise it is that spectrum reduced as above.

## Condition indicators

`morlet_interval_indicators(collection, recording, start, end, bands => NULL, segment => NULL)`

| column | definition |
|---|---|
| `sample_count`, `mean` | |
| `peak` | the largest absolute value |
| `peak_to_peak` | maximum minus minimum |
| `rms` | root mean square of the samples (not detrended) |
| `crest_factor` | peak / RMS evaluated before rounding the RMS to channel units. NULL for all-zero samples |
| `skewness` | third central moment / second^1.5; NULL for a constant interval |
| `kurtosis` | fourth central moment / second² (Pearson: 3 for Gaussian noise, 1.5 for a sine); NULL for a constant interval |
| `band_rms` | per band `[low, high)`: `sqrt(sum(PSD × bin width))` over bin centres in the band. NULL for a band without a bin |

Since SQL 0.3.23, moments and detrending sum offsets with compensation so a rounded mean need
not erase small variations. The capture indicator cache uses version `v3` and ignores older entries.
Amplitude and RMS calculations avoid squaring away tiny signals such as a 1e−200 tone. The physical PSD
can still fall below the float64 range. Band RMS integrates scaled power directly, before rounding
the PSD bins. For example, a resolved 1e−200 cosine has an RMS of about 7.07e−201 in a band
covering the Hann main lobe even when the displayed PSD bins round to zero. A crest factor
can likewise be finite when the reported RMS rounds to zero. Stored context values keep
their versioned rounding rules.

Bands come from the Welch PSD with a Hann window, half overlap and the
mean removed, over the default segment unless `segment` is given (`band_segment` reports it). `morlet_interval_stats`
and the metric bridge's `interval-stats-v1` calculation are unchanged.

## What is and is not claimed

- Values are computed in float64 from the stored samples. The same inputs give the same output on one build. Summation
  order may differ in the last bits between platforms, so these are not persisted representations.
- Interpretation: the unit is the recording's current unit. `interpretation_revision` is the recording's revision when
  the collection keeps interpretation history and the caller can read all of it (SELECT on the history table, and no row
  policies other than the one MorletDB installs; see `morlet_interpretation_revisions`). Then a calibration correction
  shows up as a new revision. NULL means no revision could be established: no history, or history the caller cannot
  read completely. It is not revision 0, and it does not mean unchanged.
- Not included yet: order tracking (it needs a tachometer channel), spectral masks against a baseline, and alarms. The
  MorletDB Studio exports a spectrum as CSV.
- The MCP server's `describe_interval` and `envelope_spectrum` compute their own, unaveraged spectra on other scales and
  do not call these functions yet; Studio's assistant does ([MCP: spectra](mcp.md#spectra-here-in-sql-and-in-morletdb-studio)).
- Tests compare against independent values: tones centred on a bin in every window, a tone between bins in the flat-top
  window, Parseval and white-noise levels, the known equivalent noise bandwidths, closed-form indicators (a sine's crest
  factor √2 and kurtosis 1.5), the band RMS of two tones, and the modulation depth recovered by the envelope spectrum.
