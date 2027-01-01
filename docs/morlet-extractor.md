# Morlet extractor numerical contract

The Rust core and Go reference implementation now share `morlet-energy-v1`. The PostgreSQL extension exposes the Rust port as immutable, parallel-safe, strict SQL functions. The Go implementation is retained only as the frozen numerical reference in tools/reference-go; its former HTTP/CLI application has been removed.

## Representation

- Uniformly sampled single-channel input, 512..32768 finite samples within +/-1e9.
- Finite sample rate in [128,200000] Hz (`morlet-energy-v1`); see the low-rate version below for [1,128) Hz.
- Remove the capture mean. Compute AC RMS, absolute centered peak, crest factor and population kurtosis.
- Twelve logarithmically spaced center frequencies from fs/64 through 0.4fs.
- Complex Morlet kernels with omega0=6 and scale=6fs/(2 pi f). Truncate at +/-ceil(3 scale), subtract discrete kernel DC and normalize complex L2 energy.
- Discard boundary coefficients that would need padding. Pool valid coefficient energies into consecutive blocks of at most 128 samples per band. Final blocks can be shorter.
- Apply log1p to each of the 15 fields in order, starting with 12 mean band energies and ending with AC RMS, crest factor and kurtosis.
- Feature distance: root mean squared Euclidean distance across those 15 features. The SQL wrapper requires equal capture lengths and a common sample rate; units and operating context remain the caller's responsibility.

## Centered extraction (SQL 0.3.23, opt-in)

Use `morlet-energy-v2` at 128–200,000 Hz or `morlet-energy-lowrate-v2` at 1 Hz up to but excluding 128 Hz.
The kernels, pooling and field order above still apply. V2 sums offsets from a nearby origin with compensation,
subtracts the mean offset separately and scales by the centered peak for shape statistics. A constant window,
including 0.1, gives fifteen zeros. No magnitude cutoff discards weak signals. Very small squared energies can
still round to zero in float64.

```sql
SELECT morlet_features(array_fill(0.1::float8, ARRAY[512]), 4096, 'morlet-energy-v2');
```

Choose the same extractor explicitly on recording creation, checkpointing and array searches.
Both `morlet_import.py` and `parquet_import.py` accept the v2 names with `--extractor`.
See [exchange settings](exchange-format.md) for how a stored extractor and an override interact.
Unversioned calls retain their v1 behavior. Keep versions in separate search populations. To rebuild, replay the original samples in
a new collection with the original rate, channel, unit, window, stride, normalization and provenance, selecting
the new extractor. Check coverage before switching readers. A v1 feature vector or checkpoint cannot reconstruct
missing raw samples after compaction. Never relabel a stored vector. The Go fixtures apply to v1.

## Low-rate representation (`morlet-energy-lowrate-v1`)

The kernel scale is `6 fs / (2 pi f)` with `f = c_b fs`, so every coefficient, cell and feature depends only on the sample sequence: the transform is rate-invariant in sample coordinates. The `[128,200000]` Hz bound of `morlet-energy-v1` is therefore a domain contract, not a numerical limit. Rather than widening v1, a second version covers native seismic rates:

- Identical kernels, band layout (fs/64..0.4fs), pooling and 15 features; tokens and band centres are labelled with the true rate.
- Sample-rate domain `[1,128)` Hz, disjoint from the standard-rate domain within each generation.
- Opt-in only: `morlet_start_recording`/`morlet_ensure_recording(..., extractor => 'morlet-energy-lowrate-v1')`, the version-selected `morlet_features(samples, rate, extractor)` and `morlet_chunk_checkpoint(..., extractor)`, and an `extractor` argument on `morlet_stream_candidates`/`morlet_search_streams`. Defaults remain v1 and the frozen fixtures are unchanged.
- The checkpoint records the version; restore rejects unknown versions and relabelled rates. Stored-interval search uses the source recording's version and returns it; a population mixing versions raises `incompatible stream representation`.
- Physical meaning changes with the rate: at 100 Hz the bands span 1.56-40 Hz, windows of 512-4096 samples last 5.12-40.96 s, and the lowest band's support is +/-1.84 s. Choose the window for the task and document it.

No resampling or timestamp relabelling is involved. Existing databases need a fresh extension installation; rebuilding the image does not update them (see [existing installations](../extensions/pg_morlet/README.md#existing-installations)).

Overlapping bands do not sum to physical signal power. Tokens contain local energies, not phase or invertible wavelet coefficients. A similar spectral signature does not guarantee the same waveform, condition or fault. DC is ignored, and there is no speed invariance or resampling. Per-window amplitude normalization can be requested explicitly by nesting `morlet_normalize(...,'zscore')` before feature extraction.

## API distinction

`morlet_rms` includes DC and accepts 1..32768 samples. Signature RMS removes DC and requires at least 512 samples. `morlet_distance` compares aligned normalized samples; `morlet_feature_distance` compares spectral/statistical features. These are different metrics and must not be interchanged.

In v1, numerical underflow can make kurtosis undefined for extremely tiny signals. Rust returns an explicit error when resulting features are non-finite rather than returning NaN/Infinity. This is a validation guard, not a changed transform definition. There is no bitwise cross-platform equivalence guarantee.

## Shared fixtures

`testdata/morlet-energy-v1` contains eight JSON fixtures with exact input samples, expected full Go signatures/tokens, and expected 15-element feature vectors. They cover silence, constant/DC, a tone, mixed frequencies plus seeded noise, an odd-length transient, edge impulses, a high-rate chirp and amplitude scaling with DC offset. Sample rates include both supported endpoints.

Go and Rust tests independently load the same committed files. Every numeric field is compared with tolerance `1e-10 + 1e-9 * abs(expected)`; versions, array sizes and structure must match. Additional analytical tests check tone localization, quadratic amplitude-energy scaling, DC invariance and token-weighted/global energy agreement. PostgreSQL tests send fixture samples through SQL and verify the feature vector and full-signature shape.

To deliberately regenerate fixtures from the Go reference:

```sh
make golden
```

Review fixture changes as numerical API changes. CI checks committed expectations and does not rewrite them. Changing band layout, kernel normalization, pooling or feature semantics requires a new extractor version and migration planning.

## Scope

The active Rust/PostgreSQL path provides continuous recording storage, durable synchronous appends/checkpoints, interval reads and exact feature retrieval. See [recording workflow](recording-workflow.md). Background extraction and indexed/approximate retrieval remain unimplemented. The [reference module](../tools/reference-go/README.md) and [fixture provenance](../testdata/morlet-energy-v1/README.md) preserve the independent numerical check.
