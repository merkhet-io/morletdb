use pgrx::prelude::*;
use pgrx::{GucContext, GucFlags, GucRegistry, GucSetting, JsonB};
use std::ffi::{CStr, CString};
use std::sync::atomic::{AtomicBool, Ordering};

pgrx::pg_module_magic!(name, version);

/// `morlet.chunk_format`: the chunk coding every append path writes. `grizzbit1` (the default) writes chunk
/// format versions 2 and 3, as every release does; `grizzbit21` (Grizzbit 2.1, study B6) keeps a version-5
/// chunk where it is strictly smaller than the Grizzbit 1 chunk, which is stored otherwise, byte for byte. Reads
/// decode every version whatever the setting. Registered (unlike `morlet.verify_appends`) so that `SHOW` and
/// `current_setting` report the coding in use once the library is loaded; the SDK reads it to label the
/// server's encoder.
///
/// A string, not an enum, so that a misspelt value can never quietly become the default: PostgreSQL keeps a
/// value set before the library loads (`SET` early in a session, `ALTER DATABASE/ROLE ... SET`, `-c`,
/// `postgresql.conf`) as a placeholder, and when an enum is defined it only warns about an invalid placeholder
/// and falls back to the default. A string keeps the value as written. Values set after the library loaded are
/// refused by the check hook; a value carried over from before is refused by every encode (`chunk_format`), so
/// the append fails and nothing is written.
static CHUNK_FORMAT: GucSetting<Option<CString>> =
    GucSetting::<Option<CString>>::new(Some(c"grizzbit1"));

/// The values `morlet.chunk_format` accepts, for messages.
const CHUNK_FORMATS: &str = "grizzbit1, grizzbit21";

/// Set once `morlet.chunk_format` is defined; until then its check hook accepts every value, so placeholders
/// carried over from before the library loaded keep their text (and fail at the first encode if invalid).
static CHUNK_FORMAT_DEFINED: AtomicBool = AtomicBool::new(false);

fn parse_chunk_format(value: Option<&CStr>) -> Option<morlet_core::rawcodec::Format> {
    match value.map(CStr::to_bytes) {
        Some(b"grizzbit1") => Some(morlet_core::rawcodec::Format::Grizzbit1),
        Some(b"grizzbit21") => Some(morlet_core::rawcodec::Format::Grizzbit21),
        _ => None,
    }
}

/// Check hook of `morlet.chunk_format`: once the setting is defined, a value other than the two names is
/// refused where it is set (`SET`, `ALTER DATABASE/ROLE/SYSTEM ... SET`, a configuration reload).
#[pg_guard]
unsafe extern "C-unwind" fn check_chunk_format(
    newval: *mut *mut std::ffi::c_char,
    _extra: *mut *mut std::ffi::c_void,
    _source: pg_sys::GucSource::Type,
) -> bool {
    if !CHUNK_FORMAT_DEFINED.load(Ordering::Relaxed) {
        return true;
    }
    // SAFETY: PostgreSQL passes a valid pointer to the new value, which is NULL or a NUL-terminated string.
    let value = unsafe {
        if newval.is_null() || (*newval).is_null() {
            None
        } else {
            Some(CStr::from_ptr(*newval))
        }
    };
    if parse_chunk_format(value).is_some() {
        return true;
    }
    // SAFETY: called as a GUC check hook.
    unsafe {
        pgrx::guc::GucCheckError::default()
            .with_hint(format!("Available values: {CHUNK_FORMATS}."))
            .apply()
    };
    false
}

#[pg_guard]
pub extern "C-unwind" fn _PG_init() {
    // SAFETY: the check hook is guarded and only reads the value it is given.
    unsafe {
        GucRegistry::define_string_guc_with_hooks(
            c"morlet.chunk_format",
            c"Chunk coding of appends: grizzbit1 (the default) or grizzbit21 (keeps a version-5 chunk where strictly smaller).",
            c"Reads decode every chunk format version whatever this setting (study B6, Grizzbit 2.1). Any other value makes appends fail.",
            &CHUNK_FORMAT,
            GucContext::Userset,
            GucFlags::default(),
            Some(check_chunk_format),
            None,
            None,
        );
    }
    CHUNK_FORMAT_DEFINED.store(true, Ordering::Relaxed);
}

/// The chunk coding appends write now (`morlet.chunk_format`). Read in the backend's thread only. An invalid
/// value (one set before the library loaded) is an error, so a misspelt setting never writes Grizzbit 1 quietly.
fn chunk_format() -> morlet_core::rawcodec::Format {
    let value = CHUNK_FORMAT.get();
    parse_chunk_format(value.as_deref()).unwrap_or_else(|| {
        pgrx::error!(
            "invalid value for parameter \"morlet.chunk_format\": \"{}\"; available values: {CHUNK_FORMATS}",
            value.as_deref().map(|v| v.to_string_lossy()).unwrap_or_default()
        )
    })
}

fn checked_samples(input: Vec<Option<f64>>) -> Vec<f64> {
    input
        .into_iter()
        .map(|v| v.unwrap_or_else(|| pgrx::error!("NULL waveform elements are unsupported")))
        .collect()
}

/// The samples of a float8[] argument without copying them when it has no NULLs (the usual case);
/// otherwise the same error as `checked_samples`.
fn sample_slice<'a>(input: &'a pgrx::Array<'_, f64>) -> std::borrow::Cow<'a, [f64]> {
    match input.as_slice() {
        Ok(s) => std::borrow::Cow::Borrowed(s),
        Err(_) => std::borrow::Cow::Owned(
            input
                .iter()
                .map(|v| {
                    v.unwrap_or_else(|| pgrx::error!("NULL waveform elements are unsupported"))
                })
                .collect(),
        ),
    }
}

/// A float8[] result built by PostgreSQL in one call (`construct_array`) instead of element by
/// element; the SQL type is `double precision[]`, as for `Vec<f64>`.
struct F64Array(Vec<f64>);

impl pgrx::datum::IntoDatum for F64Array {
    fn into_datum(self) -> Option<pg_sys::Datum> {
        unsafe {
            if self.0.is_empty() {
                return Some(pg_sys::Datum::from(pg_sys::construct_empty_array(
                    pg_sys::FLOAT8OID,
                )));
            }
            // float8 is passed by value on 64-bit builds: the Datum holds the bit pattern.
            let mut datums: Vec<pg_sys::Datum> = self
                .0
                .iter()
                .map(|v| pg_sys::Datum::from(v.to_bits() as usize))
                .collect();
            // float8: 8 bytes, passed by value, double alignment ('d').
            let array = pg_sys::construct_array(
                datums.as_mut_ptr(),
                datums.len() as i32,
                pg_sys::FLOAT8OID,
                8,
                true,
                b'd' as std::ffi::c_char,
            );
            Some(pg_sys::Datum::from(array))
        }
    }
    fn type_oid() -> pg_sys::Oid {
        pg_sys::FLOAT8ARRAYOID
    }
}

unsafe impl pgrx::callconv::BoxRet for F64Array {
    unsafe fn box_into<'fcx>(
        self,
        fcinfo: &mut pgrx::callconv::FcInfo<'fcx>,
    ) -> pgrx::datum::Datum<'fcx> {
        use pgrx::datum::IntoDatum;
        match self.into_datum() {
            Some(datum) => unsafe { fcinfo.return_raw_datum(datum) },
            None => fcinfo.return_null(),
        }
    }
}

pgrx::impl_sql_translatable!(F64Array, "double precision[]");

#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_rms(samples: Vec<Option<f64>>) -> f64 {
    morlet_core::rms(&checked_samples(samples)).unwrap_or_else(|e| pgrx::error!("{}", e))
}

#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_normalize(samples: Vec<Option<f64>>, mode: &str) -> Vec<f64> {
    morlet_core::normalize(&checked_samples(samples), mode)
        .unwrap_or_else(|e| pgrx::error!("{}", e))
}

#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_distance(
    left_samples: Vec<Option<f64>>,
    right_samples: Vec<Option<f64>>,
    mode: &str,
) -> f64 {
    morlet_core::distance(
        &checked_samples(left_samples),
        &checked_samples(right_samples),
        mode,
    )
    .unwrap_or_else(|e| pgrx::error!("{}", e))
}

/// Version of the numerical representation, independent of extension version.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_extractor_version() -> &'static str {
    morlet_core::morlet::EXTRACTOR_VERSION
}

#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_signature(samples: Vec<Option<f64>>, sample_rate_hz: f64) -> JsonB {
    let signature = morlet_core::morlet::extract(&checked_samples(samples), sample_rate_hz)
        .unwrap_or_else(|e| pgrx::error!("{}", e));
    JsonB(serde_json::to_value(signature).unwrap_or_else(|e| pgrx::error!("{}", e)))
}

#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_features(samples: Vec<Option<f64>>, sample_rate_hz: f64) -> Vec<f64> {
    morlet_core::morlet::extract(&checked_samples(samples), sample_rate_hz)
        .unwrap_or_else(|e| pgrx::error!("{}", e))
        .features()
}

/// Version-selected features. Both generations have disjoint standard and low-rate domains.
#[pg_extern(name = "morlet_features", immutable, parallel_safe, strict)]
fn morlet_features_versioned(
    samples: Vec<Option<f64>>,
    sample_rate_hz: f64,
    extractor: &str,
) -> Vec<f64> {
    morlet_core::morlet::extract_versioned(&checked_samples(samples), sample_rate_hz, extractor)
        .unwrap_or_else(|e| pgrx::error!("{}", e))
        .features()
}

/// Distinct from morlet_distance: distance between spectral/statistical features.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_feature_distance(
    left_samples: Vec<Option<f64>>,
    right_samples: Vec<Option<f64>>,
    sample_rate_hz: f64,
) -> f64 {
    let left = checked_samples(left_samples);
    let right = checked_samples(right_samples);
    if left.len() != right.len() {
        pgrx::error!("waveforms must have equal lengths");
    }
    let left = morlet_core::morlet::extract(&left, sample_rate_hz)
        .unwrap_or_else(|e| pgrx::error!("{}", e));
    let right = morlet_core::morlet::extract(&right, sample_rate_hz)
        .unwrap_or_else(|e| pgrx::error!("{}", e));
    left.distance(&right)
}

/// Raises on invalid recordings; usable as a table CHECK constraint.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_valid_recording(samples: Vec<Option<f64>>, sample_rate_hz: f64) -> bool {
    let samples = checked_samples(samples);
    if samples.len() < 512 {
        pgrx::error!("recording must contain 512..32768 samples");
    }
    morlet_core::validate(&samples).unwrap_or_else(|e| pgrx::error!("{}", e));
    if !sample_rate_hz.is_finite() || !(128.0..=200000.0).contains(&sample_rate_hz) {
        pgrx::error!("sample_rate_hz must be finite and in [128,200000]");
    }
    true
}

#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_segment_grid(
    samples: Vec<Option<f64>>,
    sample_rate_hz: f64,
    window_size: i32,
    stride: i32,
    normalization: &str,
) -> JsonB {
    let grid = morlet_core::segments::grid(
        &checked_samples(samples),
        sample_rate_hz,
        window_size,
        stride,
        normalization,
    )
    .unwrap_or_else(|e| pgrx::error!("{}", e));
    JsonB(serde_json::to_value(grid).unwrap_or_else(|e| pgrx::error!("{}", e)))
}

#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_feature_vector_distance(
    left_features: Vec<Option<f64>>,
    right_features: Vec<Option<f64>>,
) -> f64 {
    if left_features.len() != 15 || right_features.len() != 15 {
        pgrx::error!("Morlet feature vectors must contain 15 values");
    }
    morlet_core::distance(
        &checked_samples(left_features),
        &checked_samples(right_features),
        "none",
    )
    .unwrap_or_else(|e| pgrx::error!("{}", e))
}

#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_chunk_checkpoint(
    sample_rate_hz: f64,
    window_size: i32,
    stride: i32,
    normalization: &str,
) -> JsonB {
    let state = morlet_core::chunks::ChunkExtractor::new(
        sample_rate_hz,
        window_size as usize,
        stride as usize,
        normalization,
    )
    .unwrap_or_else(|e| pgrx::error!("{}", e));
    JsonB(serde_json::to_value(state.checkpoint()).unwrap())
}

#[pg_extern(name = "morlet_chunk_checkpoint", immutable, parallel_safe, strict)]
fn morlet_chunk_checkpoint_versioned(
    sample_rate_hz: f64,
    window_size: i32,
    stride: i32,
    normalization: &str,
    extractor: &str,
) -> JsonB {
    let state = morlet_core::chunks::ChunkExtractor::with_extractor(
        sample_rate_hz,
        window_size as usize,
        stride as usize,
        normalization,
        extractor,
    )
    .unwrap_or_else(|e| pgrx::error!("{}", e));
    JsonB(serde_json::to_value(state.checkpoint()).unwrap())
}

#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_valid_chunk(samples: pgrx::Array<'_, f64>) -> bool {
    morlet_core::validate(&sample_slice(&samples)).unwrap_or_else(|e| pgrx::error!("{}", e));
    true
}

/// Lossless chunk encoding: integer grid + Rice coding, or raw float64 off the grid (Grizzbit 1), or, with
/// `morlet.chunk_format` = grizzbit21, a version-5 chunk where that is strictly smaller; and with
/// `morlet.float32_chunks` on (the default), a version-6 chunk for samples that are all float32 values, where
/// that is strictly smaller (study B8). With
/// `morlet.verify_appends` on (the default) the code is decoded again and compared bit for bit with the input,
/// as in the batch append, so every append path that encodes through this function (`morlet_append_chunk`)
/// proves at write time that what it stores decodes to its input.
#[pg_extern(stable, parallel_safe, strict)]
fn morlet_encode_chunk(samples: pgrx::Array<'_, f64>, sample_quantum: f64) -> Vec<u8> {
    let samples = sample_slice(&samples);
    let bytes = encode_checked(
        &samples,
        sample_quantum,
        verify_appends(),
        chunk_format(),
        float32_chunks(),
    )
    .unwrap_or_else(|e| pgrx::error!("{}", e));
    if let Ok(n) = i32::try_from(samples.len()) {
        ENCODED_LAST.with(|last| *last.borrow_mut() = Some((bytes.clone(), n)));
    }
    bytes
}

/// Test only: when set, the next encoding returns the code of a different chunk (its first sample one unit in
/// the last place away), so tests can show that the write-time check is what refuses it. Cleared when used.
#[cfg(feature = "pg_test")]
static WRONG_NEXT_CODE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Encodes one chunk in `format`; with `verify`, decodes the code again and compares it bit for bit with the
/// input (a mismatch is an error, whichever coding was kept; there is no fallback to the other coding). Shared
/// by `morlet_encode_chunk` and the batch append's `encode_chunks`.
fn encode_checked(
    c: &[f64],
    quantum: f64,
    verify: bool,
    format: morlet_core::rawcodec::Format,
    float32: bool,
) -> Result<Vec<u8>, String> {
    let bytes = if float32 {
        morlet_core::rawcodec::encode_with_float32(c, quantum, format)
    } else {
        morlet_core::rawcodec::encode_with(c, quantum, format)
    }
    .map_err(|e| e.to_string())?;
    #[cfg(feature = "pg_test")]
    let bytes = if WRONG_NEXT_CODE.swap(false, std::sync::atomic::Ordering::SeqCst) {
        let mut other = c.to_vec();
        other[0] = f64::from_bits(other[0].to_bits() ^ 1);
        if bytes[0] == morlet_core::rawcodec::FLOAT32_VERSION {
            // A version-6 chunk: the wrong code is a version-6 chunk too (first sample one float32 last place
            // away), so the test shows that the check covers it.
            other[0] = f32::from_bits((c[0] as f32).to_bits() ^ 1) as f64;
            return finish_check(
                morlet_core::rawcodec::encode_version6(&other)
                    .map_err(|e| e.to_string())?
                    .ok_or("no version-6 coding for the test's samples")?,
                c,
                verify,
            );
        }
        match format {
            // With Grizzbit 2.1 the wrong code is a version-5 chunk, so the test shows that the check covers it.
            morlet_core::rawcodec::Format::Grizzbit21 => {
                morlet_core::rawcodec::encode_version5(&other, quantum)
                    .map_err(|e| e.to_string())?
                    .ok_or("no version-5 coding for the test's samples")?
            }
            _ => morlet_core::rawcodec::encode_with(&other, quantum, format)
                .map_err(|e| e.to_string())?,
        }
    } else {
        bytes
    };
    finish_check(bytes, c, verify)
}

/// With `verify`, decodes `bytes` again and compares it bit for bit with `c`.
fn finish_check(bytes: Vec<u8>, c: &[f64], verify: bool) -> Result<Vec<u8>, String> {
    if verify {
        let back = morlet_core::rawcodec::decode(&bytes).map_err(|e| e.to_string())?;
        if back.len() != c.len() || back.iter().zip(c).any(|(a, b)| a.to_bits() != b.to_bits()) {
            return Err("encoded chunk does not decode to its input samples".into());
        }
    }
    Ok(bytes)
}

#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_decode_chunk(encoded: &[u8]) -> F64Array {
    F64Array(morlet_core::rawcodec::decode(encoded).unwrap_or_else(|e| pgrx::error!("{}", e)))
}

/// Calls `take` with the samples of [interval_start, interval_end) from each encoded chunk, given in
/// ascending start order. Parts of the interval not covered by a chunk are simply absent, so callers
/// compare the number of samples with the interval to detect gaps.
fn for_interval_slices(
    chunks: &pgrx::Array<'_, &[u8]>,
    starts: &[Option<i64>],
    interval_start: i64,
    interval_end: i64,
    mut take: impl FnMut(&[f64]),
) {
    if chunks.len() != starts.len() {
        pgrx::error!("chunks and starts differ in length");
    }
    let mut previous = i64::MIN;
    let mut items: Vec<(&[u8], i64)> = Vec::with_capacity(starts.len());
    for (chunk, start) in chunks.iter().zip(starts) {
        let (Some(chunk), Some(start)) = (chunk, *start) else {
            pgrx::error!("chunks and starts must not contain NULL");
        };
        if start <= previous {
            pgrx::error!("chunk starts must be strictly ascending");
        }
        previous = start;
        items.push((chunk, start));
    }
    // Long reads decode their chunks on worker threads; errors are raised in chunk order as before.
    let threads = if items.len() >= DECODE_PARALLEL_MIN {
        decode_threads()
    } else {
        1
    };
    let decoded = on_threads(&items, threads, "morlet-decode", |(chunk, _)| {
        morlet_core::rawcodec::decode(chunk).map_err(|e| e.to_string())
    });
    for ((_, start), samples) in items.iter().zip(decoded) {
        let start = *start;
        let samples = samples.unwrap_or_else(|e| pgrx::error!("{}", e));
        let lo = interval_start.max(start) - start;
        let hi = interval_end.min(start + samples.len() as i64) - start;
        if lo < hi {
            take(&samples[lo as usize..hi as usize]);
        }
    }
}

/// Samples of [interval_start, interval_end) from encoded chunks given in ascending
/// start order, concatenated. Parts of the interval not covered by a chunk are simply
/// absent, so callers compare the length with the interval to detect gaps.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_decode_interval(
    chunks: pgrx::Array<'_, &[u8]>,
    starts: Vec<Option<i64>>,
    interval_start: i64,
    interval_end: i64,
) -> F64Array {
    let mut out = Vec::with_capacity((interval_end - interval_start).clamp(0, 32768) as usize);
    for_interval_slices(&chunks, &starts, interval_start, interval_end, |s| {
        out.extend_from_slice(s)
    });
    F64Array(out)
}

/// As `morlet_decode_interval`, but the samples as raw IEEE 754 float64 values, little-endian,
/// 8 bytes each (a client can map the bytes to an array without per-element parsing).
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_decode_interval_raw(
    chunks: pgrx::Array<'_, &[u8]>,
    starts: Vec<Option<i64>>,
    interval_start: i64,
    interval_end: i64,
) -> Vec<u8> {
    let n = (interval_end - interval_start).clamp(0, 1 << 24) as usize;
    let mut out = Vec::with_capacity(8 * n);
    for_interval_slices(&chunks, &starts, interval_start, interval_end, |s| {
        for v in s {
            out.extend_from_slice(&v.to_le_bytes());
        }
    });
    out
}

/// The transfer frame of an interval's encoded chunks (docs/compressed-transfer.md), for
/// `morlet_read_interval_encoded`. `counts` are the chunks' stored sample counts; returns NULL unless the chunks,
/// clipped to the interval, cover it exactly, so the caller can raise the same error as a raw read. The chunks
/// are sent unchanged (the client verifies their checksums when it decodes them), unless one has a format
/// version above `max_chunk_version`: then the interval is decoded here and its samples are sent in a raw frame.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_frame_chunks(
    chunks: pgrx::Array<'_, &[u8]>,
    starts: Vec<Option<i64>>,
    counts: Vec<Option<i32>>,
    interval_start: i64,
    interval_end: i64,
    max_chunk_version: i32,
) -> Option<Vec<u8>> {
    if chunks.len() != starts.len() || chunks.len() != counts.len() {
        pgrx::error!("chunks, starts and counts differ in length");
    }
    let mut cursor = interval_start;
    let mut items: Vec<(i64, &[u8])> = Vec::with_capacity(starts.len());
    let mut newer = false;
    for ((chunk, start), count) in chunks.iter().zip(&starts).zip(&counts) {
        let (Some(chunk), Some(start), Some(count)) = (chunk, *start, *count) else {
            pgrx::error!("chunks, starts and counts must not contain NULL");
        };
        let lo = interval_start.max(start);
        let hi = interval_end.min(start + count as i64);
        if lo >= hi || lo != cursor {
            return None;
        }
        cursor = hi;
        newer |= chunk.first().is_none_or(|&v| v as i32 > max_chunk_version);
        items.push((start, chunk));
    }
    if cursor != interval_end {
        return None;
    }
    let frame = if newer {
        let mut samples =
            Vec::with_capacity((interval_end - interval_start).clamp(0, 1 << 24) as usize);
        for_interval_slices(&chunks, &starts, interval_start, interval_end, |s| {
            samples.extend_from_slice(s)
        });
        morlet_core::transfer::raw_frame(&samples, interval_start, interval_end)
    } else {
        morlet_core::transfer::chunk_frame(&items, interval_start, interval_end)
    };
    Some(frame.unwrap_or_else(|e| pgrx::error!("{}", e)))
}

/// Little-endian float64 bytes (8 per sample) as a float8[], without per-element parsing. Used by
/// `morlet_append_chunk_raw`; the appended samples are validated by `morlet_append_chunk` as usual.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_float8_from_le_bytes(raw: &[u8]) -> F64Array {
    if !raw.len().is_multiple_of(8) {
        pgrx::error!("raw samples must be a multiple of 8 bytes (little-endian float64)");
    }
    F64Array(
        raw.chunks_exact(8)
            .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
            .collect(),
    )
}

#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_encoded_chunk_kind(encoded: &[u8]) -> &'static str {
    morlet_core::rawcodec::kind(encoded)
        .unwrap_or_else(|e| pgrx::error!("{}", e))
        .name()
}

/// Materialized envelope representation (`xc-envelope-f16-v1`), see morlet_core::envelope.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_envelope_version() -> &'static str {
    morlet_core::envelope::ENVELOPE_VERSION
}

/// Full-precision envelope of one window (used for queries).
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_envelope(samples: Vec<Option<f64>>) -> Vec<f64> {
    morlet_core::envelope::envelope(&checked_samples(samples))
        .unwrap_or_else(|e| pgrx::error!("{}", e))
}

/// Stored form: version byte + binary16 values.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_envelope_encode(samples: Vec<Option<f64>>) -> Vec<u8> {
    morlet_core::envelope::encode(&checked_samples(samples))
        .unwrap_or_else(|e| pgrx::error!("{}", e))
}

/// Decoded and z-scored stored envelope, as matching sees it.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_envelope_decode(envelope: &[u8]) -> Vec<f64> {
    morlet_core::envelope::decode(envelope).unwrap_or_else(|e| pgrx::error!("{}", e))
}

/// Stored envelopes of windows `first_start, first_start + stride, ...` ending at or before
/// `range_end` (at most `max_windows`), from the contiguous encoded chunks that cover them,
/// each chunk decoded once. Element k is the envelope of the window at
/// `first_start + k * stride`; bytes equal `morlet_envelope_encode` of the read interval.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_envelopes_from_chunks(
    chunks: pgrx::Array<'_, &[u8]>,
    starts: Vec<Option<i64>>,
    first_start: i64,
    range_end: i64,
    window_size: i32,
    stride: i32,
    max_windows: i32,
) -> Vec<Vec<u8>> {
    if chunks.len() != starts.len() {
        pgrx::error!("chunks and starts differ in length");
    }
    if window_size <= 0 || stride <= 0 || max_windows < 0 {
        pgrx::error!("window_size and stride must be positive");
    }
    let mut pairs = Vec::with_capacity(starts.len());
    for (chunk, start) in chunks.iter().zip(&starts) {
        let (Some(chunk), Some(start)) = (chunk, *start) else {
            pgrx::error!("chunks and starts must not contain NULL");
        };
        pairs.push((start, chunk));
    }
    morlet_core::envelope::encode_windows(
        &pairs,
        first_start,
        range_end,
        window_size as usize,
        stride as usize,
        max_windows as usize,
    )
    .unwrap_or_else(|_| pgrx::error!("chunks are not contiguous or do not cover the windows"))
    .into_iter()
    .map(|(_, envelope)| envelope)
    .collect()
}

thread_local! {
    /// The last query prepared by this backend for `morlet_envelope_distance`: a scan calls
    /// it once per stored envelope with the same query, so the shifted-query matrix is built
    /// once per query and process (each parallel worker is its own process).
    static LAG_QUERY: std::cell::RefCell<Option<(Vec<f64>, usize, morlet_core::envelope::LagQuery)>> =
        const { std::cell::RefCell::new(None) };
    /// Decoded stored envelope, reused across calls.
    static STORED: std::cell::RefCell<Vec<f64>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Bytes a prepared query matrix (exact scoring or screening) may take on this machine: a quarter of the CPU's
/// last-level cache, read once per backend. When the size cannot be read (virtual machines such as Docker Desktop's
/// expose cache levels without sizes) it is 4 MiB, which keeps the prepared forms as before; small boards such as
/// the Raspberry Pi report their cache. MORLET_SCORE_CACHE_BYTES in the server's environment overrides it. Each stored envelope streams the whole matrix, so a matrix larger than the
/// cache made exact search on a Raspberry Pi 3B+ (512 KB L2) 15x slower than direct scoring; desktop and server
/// caches keep the prepared forms. Only speed depends on this: both forms give bitwise the same distances, and
/// screened and full exact search the same results.
fn prepared_budget() -> usize {
    static BUDGET: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *BUDGET.get_or_init(|| {
        std::env::var("MORLET_SCORE_CACHE_BYTES")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or_else(|| last_level_cache_bytes().map_or(4 << 20, |c| c / 4))
    })
}

/// The largest cache of CPU 0 (Linux sysfs) or the performance cluster's L2 (macOS sysctl), in bytes.
fn last_level_cache_bytes() -> Option<usize> {
    #[cfg(target_os = "linux")]
    {
        let dir = std::fs::read_dir("/sys/devices/system/cpu/cpu0/cache").ok()?;
        dir.filter_map(|e| {
            let size = std::fs::read_to_string(e.ok()?.path().join("size")).ok()?;
            let size = size.trim();
            let (digits, scale) = match size.chars().last()? {
                'K' => (&size[..size.len() - 1], 1usize << 10),
                'M' => (&size[..size.len() - 1], 1 << 20),
                'G' => (&size[..size.len() - 1], 1 << 30),
                _ => (size, 1),
            };
            digits.parse::<usize>().ok().map(|d| d * scale)
        })
        .max()
    }
    #[cfg(target_os = "macos")]
    {
        [
            "hw.perflevel0.l2cachesize",
            "hw.l3cachesize",
            "hw.l2cachesize",
        ]
        .iter()
        .filter_map(|name| {
            let name = std::ffi::CString::new(*name).ok()?;
            let mut value: u64 = 0;
            let mut len = std::mem::size_of::<u64>();
            // SAFETY: value and len describe a valid u64 buffer; sysctlbyname writes at most len bytes.
            let rc = unsafe {
                libc::sysctlbyname(
                    name.as_ptr(),
                    (&mut value as *mut u64).cast(),
                    &mut len,
                    std::ptr::null_mut(),
                    0,
                )
            };
            (rc == 0 && value > 0).then_some(value as usize)
        })
        .max()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

fn same_bits(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

/// 1 - max over |lag| <= max_lag of the biased cross-correlation of a query envelope
/// (morlet_envelope) and a stored envelope.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_envelope_distance(
    query_envelope: pgrx::Array<'_, f64>,
    stored: &[u8],
    max_lag: i32,
) -> f64 {
    if max_lag < 0 {
        pgrx::error!("max_lag must be nonnegative");
    }
    let query = query_envelope
        .as_slice()
        .unwrap_or_else(|_| pgrx::error!("NULL waveform elements are unsupported"));
    let lag = max_lag as usize;
    STORED
        .with(|buf| {
            let mut g = buf.borrow_mut();
            morlet_core::envelope::decode_into(stored, &mut g)
                .unwrap_or_else(|e| pgrx::error!("{}", e));
            LAG_QUERY.with(|cell| {
                let mut cell = cell.borrow_mut();
                if !matches!(&*cell, Some((q, l, _)) if *l == lag && same_bits(q, query)) {
                    // Prepared only while its matrix fits this machine's cache (prepared_budget).
                    let fits = morlet_core::envelope::LagQuery::matrix_bytes(query.len(), lag)
                        .is_some_and(|b| b <= prepared_budget());
                    *cell = fits
                        .then(|| morlet_core::envelope::LagQuery::new(query, lag))
                        .flatten()
                        .map(|p| (query.to_vec(), lag, p));
                }
                // Bitwise identical either way; the direct form covers queries too large to prepare or to cache.
                match cell.as_ref() {
                    Some((_, _, p)) => p.distance(&g),
                    None => morlet_core::envelope::distance(query, &g, lag),
                }
            })
        })
        .unwrap_or_else(|_| pgrx::error!("envelope lengths differ or max_lag is too large"))
}

fn spectral_samples(raw: &[u8]) -> Vec<f64> {
    if !raw.len().is_multiple_of(8) {
        pgrx::error!("samples must be little-endian float64 bytes");
    }
    if raw.len() / 8 > morlet_core::spectrum::MAX_SPECTRUM_SAMPLES {
        // refused before anything is allocated: these helpers can be called directly
        pgrx::error!(
            "{}",
            morlet_core::spectrum::SpectrumError::TooManySamples(raw.len() / 8)
        );
    }
    raw.chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect()
}

fn spectral_params(
    segment: i32,
    overlap: f64,
    window: &str,
    scaling: &str,
    detrend: &str,
) -> morlet_core::spectrum::Params {
    use morlet_core::spectrum::{Detrend, Params, Scaling, Window};
    let fail = |e: morlet_core::spectrum::SpectrumError| -> ! { pgrx::error!("{}", e) };
    Params {
        segment: usize::try_from(segment).unwrap_or(0),
        overlap,
        window: Window::parse(window).unwrap_or_else(|e| fail(e)),
        scaling: Scaling::parse(scaling).unwrap_or_else(|e| fail(e)),
        detrend: Detrend::parse(detrend).unwrap_or_else(|e| fail(e)),
    }
}

/// The segment a spectrum of `samples` samples uses (#661): `segment` if given, else the one for `resolution_hz`, else
/// the one for `lines` analysis lines (2.56 samples per line), else the default (the smallest power of two resolving
/// 1 Hz or finer, no longer than the interval). At most one of the three may be given.
#[pg_extern(immutable, parallel_safe)]
fn morlet_spectrum_segment(
    sample_rate_hz: f64,
    samples: i64,
    segment: Option<i32>,
    resolution_hz: Option<f64>,
    lines: Option<i32>,
) -> i32 {
    use morlet_core::spectrum as sp;
    let given = [segment.is_some(), resolution_hz.is_some(), lines.is_some()]
        .iter()
        .filter(|b| **b)
        .count();
    if given > 1 {
        pgrx::error!("give at most one of segment, resolution_hz and lines");
    }
    if !(sample_rate_hz.is_finite() && sample_rate_hz > 0.0) {
        pgrx::error!("{}", sp::SpectrumError::SampleRate);
    }
    let n = if let Some(s) = segment {
        s.max(0) as usize
    } else if let Some(r) = resolution_hz {
        sp::segment_for_resolution(sample_rate_hz, r).unwrap_or_else(|e| pgrx::error!("{}", e))
    } else if let Some(l) = lines {
        if l <= 0 {
            pgrx::error!("lines must be positive");
        }
        sp::segment_for_lines(l as usize).unwrap_or_else(|e| pgrx::error!("{}", e))
    } else {
        sp::default_segment(
            sample_rate_hz,
            usize::try_from(samples.max(0)).unwrap_or(usize::MAX),
        )
    };
    i32::try_from(n).unwrap_or(i32::MAX)
}

/// The distance in samples between the starts of consecutive segments (#661): `segment * (1 - overlap)`, rounded,
/// at least 1, as the spectrum itself places them.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_spectrum_step(segment: i32, overlap: f64) -> i32 {
    if !(overlap.is_finite() && (0.0..1.0).contains(&overlap)) {
        pgrx::error!("{}", morlet_core::spectrum::SpectrumError::Overlap);
    }
    let n = usize::try_from(segment).unwrap_or(0);
    if !(morlet_core::spectrum::MIN_SEGMENT..=morlet_core::spectrum::MAX_SEGMENT).contains(&n)
        || !n.is_power_of_two()
    {
        pgrx::error!("{}", morlet_core::spectrum::SpectrumError::Segment(n));
    }
    morlet_core::spectrum::segment_step(n, overlap) as i32
}

/// Welch spectrum of little-endian float64 samples (#661); `max_bins` > 0 combines adjacent bins until at most that many
/// remain (`bin_factor` bins each), keeping their power (#672). Used by `morlet_spectrum` and `morlet_spectrogram`.
#[pg_extern(immutable, parallel_safe, strict)]
#[allow(clippy::too_many_arguments)]
fn morlet_spectrum_raw(
    samples: &[u8],
    sample_rate_hz: f64,
    segment: i32,
    overlap: f64,
    window: &str,
    scaling: &str,
    detrend: &str,
    max_bins: i32,
) -> TableIterator<
    'static,
    (
        name!(segments, i32),
        name!(resolution_hz, f64),
        name!(enbw_hz, f64),
        name!(bin_factor, i32),
        name!(values, Vec<f64>),
    ),
> {
    let params = spectral_params(segment, overlap, window, scaling, detrend);
    let x = spectral_samples(samples);
    let s = morlet_core::spectrum::spectrum(&x, sample_rate_hz, params)
        .unwrap_or_else(|e| pgrx::error!("{}", e));
    let (values, factor) =
        morlet_core::spectrum::reduce_bins(&s.values, params.scaling, max_bins.max(0) as usize);
    TableIterator::once((
        s.segments as i32,
        s.resolution_hz,
        s.enbw_hz,
        factor as i32,
        values,
    ))
}

/// Envelope (demodulation) spectrum of little-endian float64 samples in the band [band_low_hz, band_high_hz) (#661).
/// Used by `morlet_envelope_spectrum`.
#[pg_extern(immutable, parallel_safe, strict)]
#[allow(clippy::too_many_arguments)]
fn morlet_envelope_spectrum_raw(
    samples: &[u8],
    sample_rate_hz: f64,
    segment: i32,
    overlap: f64,
    window: &str,
    scaling: &str,
    band_low_hz: f64,
    band_high_hz: f64,
) -> TableIterator<
    'static,
    (
        name!(segments, i32),
        name!(resolution_hz, f64),
        name!(enbw_hz, f64),
        name!(values, Vec<f64>),
    ),
> {
    let params = spectral_params(segment, overlap, window, scaling, "mean");
    let s = morlet_core::spectrum::envelope_spectrum(
        &spectral_samples(samples),
        sample_rate_hz,
        (band_low_hz, band_high_hz),
        params,
    )
    .unwrap_or_else(|e| pgrx::error!("{}", e));
    TableIterator::once((s.segments as i32, s.resolution_hz, s.enbw_hz, s.values))
}

/// Condition indicators of little-endian float64 samples (#661): sample count, mean, peak, peak-to-peak, RMS, crest
/// factor, skewness and kurtosis (Pearson); NULL where undefined (crest factor of a zero interval, shape of a constant
/// one).
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_indicators_raw(samples: &[u8]) -> Vec<Option<f64>> {
    let i = morlet_core::spectrum::indicators(&spectral_samples(samples))
        .unwrap_or_else(|e| pgrx::error!("{}", e));
    [
        i.sample_count as f64,
        i.mean,
        i.peak,
        i.peak_to_peak,
        i.rms,
        i.crest_factor,
        i.skewness,
        i.kurtosis,
    ]
    .into_iter()
    .map(|v| v.is_finite().then_some(v))
    .collect()
}

/// RMS per frequency band [low, high) from the Welch PSD of little-endian float64 samples (#661); `bands` holds the
/// pairs flattened. NULL for a band without a bin.
#[pg_extern(immutable, parallel_safe, strict)]
#[allow(clippy::too_many_arguments)]
fn morlet_band_rms_raw(
    samples: &[u8],
    sample_rate_hz: f64,
    segment: i32,
    overlap: f64,
    window: &str,
    detrend: &str,
    bands: Vec<Option<f64>>,
) -> Vec<Option<f64>> {
    let flat: Vec<f64> = bands
        .into_iter()
        .map(|v| v.unwrap_or_else(|| pgrx::error!("NULL band limits are unsupported")))
        .collect();
    if !flat.len().is_multiple_of(2) {
        pgrx::error!("bands must be pairs [low, high)");
    }
    let pairs: Vec<(f64, f64)> = flat.chunks_exact(2).map(|p| (p[0], p[1])).collect();
    let params = spectral_params(segment, overlap, window, "psd", detrend);
    morlet_core::spectrum::band_rms_from_samples(
        &spectral_samples(samples),
        sample_rate_hz,
        params,
        &pairs,
    )
    .unwrap_or_else(|e| pgrx::error!("{}", e))
    .into_iter()
    .map(|v| v.is_finite().then_some(v))
    .collect()
}

fn capture_value(v: &serde_json::Value) -> Result<morlet_core::capture::Value, String> {
    use morlet_core::capture::Value;
    Ok(match v {
        serde_json::Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, x)| Ok((k.clone(), capture_value(x)?)))
                .collect::<Result<_, String>>()?,
        ),
        serde_json::Value::Array(a) => Value::Array(a.iter().map(capture_value).collect::<Result<_, _>>()?),
        serde_json::Value::String(s) => Value::String(s.clone()),
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(i) if !n.is_f64() => Value::Integer(i),
            _ if n.is_u64() => return Err("setup integers must be below 2^53 in magnitude".into()),
            _ => {
                return Err(format!(
                    "setup numbers must be integers; write the non-integer quantity {n} as a normalized decimal string"
                ))
            }
        },
        serde_json::Value::Bool(_) | serde_json::Value::Null => {
            return Err("setup values must be objects, arrays, strings or integers (no booleans or null)".into())
        }
    })
}

/// The RFC 8785 canonical JSON of a triggered-capture setup as UTF-8 bytes (#688, docs/triggered-captures.md), after
/// validating it (morlet_core::capture::validate_setup). Its SHA-256 is the setup's fingerprint
/// (`morlet_capture_fingerprint`). The argument is jsonb, so duplicate member names are already resolved by
/// PostgreSQL (the last one wins) before this sees them.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_capture_setup_canonical(setup: JsonB) -> Vec<u8> {
    let v = capture_value(&setup.0).unwrap_or_else(|e| pgrx::error!("{}", e));
    morlet_core::capture::validate_setup(&v).unwrap_or_else(|e| pgrx::error!("{}", e));
    morlet_core::capture::canonical(&v).into_bytes()
}

/// Why `morlet_envelope_distance` gave its value for one pair (#573): the winning lag, the correlations and bounded
/// contribution bins. A diagnostic of the similarity score, not of a fault's cause; search ranking never calls it.
#[pg_extern(immutable, parallel_safe, strict)]
#[allow(clippy::type_complexity)]
fn morlet_envelope_explain(
    query_envelope: Vec<Option<f64>>,
    stored: &[u8],
    max_lag: i32,
    max_bins: i32,
) -> TableIterator<
    'static,
    (
        name!(distance, f64),
        name!(lag, i32),
        name!(zero_lag_correlation, f64),
        name!(best_correlation, f64),
        name!(overlap, i32),
        name!(bin_start, Vec<i32>),
        name!(bin_end, Vec<i32>),
        name!(contributions, Vec<f64>),
        name!(contribution_residual, f64),
        name!(stored_envelope, Vec<f64>),
        name!(step_samples, i32),
    ),
> {
    if max_lag < 0 || !(1..=1024).contains(&max_bins) {
        pgrx::error!("max_lag must be nonnegative and max_bins in 1..1024");
    }
    let query: Vec<f64> = query_envelope
        .into_iter()
        .map(|v| v.unwrap_or_else(|| pgrx::error!("NULL waveform elements are unsupported")))
        .collect();
    let g = morlet_core::envelope::decode(stored).unwrap_or_else(|e| pgrx::error!("{}", e));
    let e = morlet_core::envelope::explain(&query, &g, max_lag as usize, max_bins as usize)
        .unwrap_or_else(|e| pgrx::error!("{}", e));
    let starts = e.bins.iter().map(|b| b.start as i32).collect();
    let ends = e.bins.iter().map(|b| b.end as i32).collect();
    let parts = e.bins.iter().map(|b| b.contribution).collect();
    TableIterator::once((
        e.distance,
        e.lag as i32,
        e.zero_lag_correlation,
        e.best_correlation,
        e.overlap as i32,
        starts,
        ends,
        parts,
        e.residual,
        g,
        morlet_core::envelope::ENVELOPE_STEP as i32,
    ))
}

/// Zero-padded shift of a query envelope by `lag` values. Its inner product with a stored
/// envelope is the distance's lag term, so probe search can use an inner-product index.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_envelope_probe(query_envelope: Vec<Option<f64>>, lag: i32) -> Vec<f64> {
    morlet_core::envelope::shifted(&checked_samples(query_envelope), lag as isize)
        .unwrap_or_else(|_| pgrx::error!("lag must be smaller than the envelope length"))
}

/// `simple-v1` values of one segment, in the order of morlet_simple_value_names().
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_simple_values(samples: Vec<Option<f64>>, sample_rate_hz: f64) -> Vec<f64> {
    morlet_core::values::simple(&checked_samples(samples), sample_rate_hz)
        .unwrap_or_else(|e| pgrx::error!("{}", e))
}

/// `simple-v1` values of one segment from its samples as little-endian float64 bytes (`morlet_read_interval_raw`),
/// bit-identical to `morlet_simple_values` of the same samples. `morlet_build_context_values` reads a segment of an
/// encoded collection in one raw read and computes here, instead of joining float8[] pieces in PL/pgSQL (#414).
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_simple_values_raw(raw: &[u8], sample_rate_hz: f64) -> Vec<f64> {
    morlet_core::values::simple(&segment_samples(raw), sample_rate_hz)
        .unwrap_or_else(|e| pgrx::error!("{}", e))
}

#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_centered_values_raw(raw: &[u8], sample_rate_hz: f64) -> Vec<f64> {
    morlet_core::values::centered(&segment_samples(raw), sample_rate_hz)
        .unwrap_or_else(|e| pgrx::error!("{}", e))
}

#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_centered_values(samples: Vec<Option<f64>>, sample_rate_hz: f64) -> Vec<f64> {
    morlet_core::values::centered(&checked_samples(samples), sample_rate_hz)
        .unwrap_or_else(|e| pgrx::error!("{}", e))
}

fn segment_samples(raw: &[u8]) -> Vec<f64> {
    if !raw.len().is_multiple_of(8) {
        pgrx::error!("raw samples must be a multiple of 8 bytes (little-endian float64)");
    }
    let samples: Vec<f64> = raw
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect();
    samples
}

/// calibrated-v1 summary of one query against history rows (flattened, `width` values
/// each) with per-value spreads (NULL = undefined): {score, score_quantile, top value index
/// (1-based, 0 if none), history size}. Elements are NULL when undefined. Rows of simple-v1
/// width are simple-v1 values: a value whose history median is negligible against the
/// history's median rms is skipped (morlet_simple_value_floors).
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_calibrated_score(
    query: Vec<Option<f64>>,
    history: Vec<Option<f64>>,
    width: i32,
    spreads: Vec<Option<f64>>,
) -> Vec<Option<f64>> {
    calibrated_score(
        query,
        history,
        width,
        spreads,
        morlet_core::values::RULES_V1,
        true,
    )[..4]
        .to_vec()
}

/// morlet_calibrated_score under a value-rules version (simple-v1 or simple-v2, study V2, #387).
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_calibrated_score_rules(
    query: Vec<Option<f64>>,
    history: Vec<Option<f64>>,
    width: i32,
    spreads: Vec<Option<f64>>,
    rules: &str,
) -> Vec<Option<f64>> {
    calibrated_score(query, history, width, spreads, rules, true)[..4].to_vec()
}

/// First four fields retain the legacy order. The fifth reports the
/// denominator, NULL when ranking was skipped or over budget.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_score_details(
    query: Vec<Option<f64>>,
    history: Vec<Option<f64>>,
    width: i32,
    spreads: Vec<Option<f64>>,
    rules: &str,
    rank: bool,
) -> Vec<Option<f64>> {
    calibrated_score(query, history, width, spreads, rules, rank)
}

#[cfg(any(test, feature = "pg_test"))]
thread_local! {
    // Requested and skipped ranking passes in the current test backend.
    static RANK_PASSES: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

fn calibrated_score(
    query: Vec<Option<f64>>,
    history: Vec<Option<f64>>,
    width: i32,
    spreads: Vec<Option<f64>>,
    rules: &str,
    rank: bool,
) -> Vec<Option<f64>> {
    let q = checked_samples(query);
    let flat = checked_samples(history);
    let w = width as usize;
    if w == 0 || q.len() != w || spreads.len() != w || !flat.len().is_multiple_of(w) {
        pgrx::error!("query, spreads and history rows must all have width values");
    }
    let rows: Vec<&[f64]> = flat.chunks_exact(w).collect();
    let floors: Vec<f64> = if w == morlet_core::values::VALUE_NAMES.len() && !rows.is_empty() {
        let mut rms: Vec<f64> = rows.iter().map(|r| r[morlet_core::values::RMS]).collect();
        rms.sort_by(f64::total_cmp);
        let n = rms.len();
        let level = if n % 2 == 1 {
            rms[n / 2]
        } else {
            (rms[n / 2 - 1] + rms[n / 2]) / 2.0
        };
        let steps: Vec<Option<f64>> = (0..w)
            .map(|i| {
                let col: Vec<f64> = rows.iter().map(|r| r[i]).collect();
                morlet_core::values::quantised_step(&col)
            })
            .collect();
        morlet_core::values::rule_floors(level, &steps, rules)
            .unwrap_or_else(|e| pgrx::error!("{}", e))
            .to_vec()
    } else {
        Vec::new()
    };
    let rank = rank && rows.len() <= 2000;
    #[cfg(any(test, feature = "pg_test"))]
    {
        let (ranked, skipped) = RANK_PASSES.get();
        RANK_PASSES.set((ranked + usize::from(rank), skipped + usize::from(!rank)));
    }
    let summary = morlet_core::compare::summary(&q, &rows, &spreads, &floors, rank);
    let top = summary
        .deviations
        .iter()
        .enumerate()
        .filter_map(|(i, d)| d.map(|d| (i, d)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| (i + 1) as f64)
        .unwrap_or(0.0);
    vec![
        summary.score,
        summary.quantile,
        Some(top),
        Some(rows.len() as f64),
        summary.defined.map(|n| n as f64),
    ]
}

#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_simple_value_names() -> Vec<&'static str> {
    morlet_core::values::VALUE_NAMES.to_vec()
}

/// Per simple-v1 value, the largest history median treated as zero, given the history's
/// median rms: comparisons skip such a value, as they skip a median of exactly zero.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_simple_value_floors(level: f64) -> Vec<f64> {
    morlet_core::values::negligible_floors(level).to_vec()
}

/// The step of a quantised history of one value (study V2, #387): the smallest gap between distinct
/// values when every gap is an integer multiple of it, else NULL. NULL elements are ignored.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_quantised_step(values: Vec<Option<f64>>) -> Option<f64> {
    let v: Vec<f64> = values.into_iter().flatten().collect();
    morlet_core::values::quantised_step(&v)
}

/// Per simple-v1 value, the largest history median treated as zero under a value-rules version:
/// simple-v1 as morlet_simple_value_floors; simple-v2 also within two steps of a quantised history
/// (`steps`, one per value, from morlet_quantised_step; NULL where the history is not quantised).
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_value_floors(level: f64, steps: Vec<Option<f64>>, rules: &str) -> Vec<f64> {
    morlet_core::values::rule_floors(level, &steps, rules)
        .unwrap_or_else(|e| pgrx::error!("{}", e))
        .to_vec()
}

#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_simple_values_version() -> &'static str {
    morlet_core::values::VALUES_VERSION
}

thread_local! {
    /// Chunks this backend encoded in its latest `morlet_chunk_batch` call, with their sample counts (I1, #233).
    /// `morlet_valid_encoded_chunk` (the chunk tables' CHECK constraint) skips its decode for bytes identical to
    /// one of them: they are this backend's own encoder output, decodable to that many samples, and, with
    /// `morlet.verify_appends` on, already decoded and compared bit for bit with their input. Every other
    /// insert or update is decoded in full. Each entry is used once; the list is replaced by the next batch.
    static ENCODED_HERE: std::cell::RefCell<Vec<(Vec<u8>, i32)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The chunk this backend encoded in its latest `morlet_encode_chunk` call, with its sample count: the
    /// single-chunk append (`morlet_append_chunk`) inserts it in the same statement, so the CHECK constraint can
    /// skip its decode as for a batch's chunks (#366: with `morlet.verify_appends` on, the chunk was just decoded
    /// and compared bit for bit, and decoding it a second time cost the single-chunk path about 12% of a load).
    /// Used once; replaced by the next call.
    static ENCODED_LAST: std::cell::RefCell<Option<(Vec<u8>, i32)>> = const { std::cell::RefCell::new(None) };
}

#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_valid_encoded_chunk(encoded: &[u8], sample_count: i32) -> bool {
    let known = ENCODED_HERE.with(|list| {
        let mut list = list.borrow_mut();
        let found = list
            .iter()
            .position(|(bytes, n)| *n == sample_count && bytes.as_slice() == encoded);
        found.map(|i| list.swap_remove(i)).is_some()
    }) || ENCODED_LAST.with(|last| {
        let mut last = last.borrow_mut();
        let hit =
            matches!(&*last, Some((bytes, n)) if *n == sample_count && bytes.as_slice() == encoded);
        if hit {
            *last = None;
        }
        hit
    });
    if known {
        return true;
    }
    let samples = morlet_core::rawcodec::decode(encoded).unwrap_or_else(|e| pgrx::error!("{}", e));
    if samples.len() != sample_count as usize {
        pgrx::error!("encoded chunk length does not match sample_count");
    }
    true
}

#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_chunk_step(checkpoint: JsonB, start_sample: i64, samples: pgrx::Array<'_, f64>) -> JsonB {
    if start_sample < 0 {
        pgrx::error!("chunk start must be nonnegative");
    }
    let checkpoint = serde_json::from_value(checkpoint.0)
        .unwrap_or_else(|e| pgrx::error!("invalid checkpoint: {}", e));
    let mut state = morlet_core::chunks::ChunkExtractor::from_checkpoint(checkpoint)
        .unwrap_or_else(|e| pgrx::error!("{}", e));
    let segments = state
        .push(start_sample as u64, &sample_slice(&samples))
        .unwrap_or_else(|e| pgrx::error!("{}", e));
    if state.next_sample_offset() > i64::MAX as u64 {
        pgrx::error!("Postgres sample offset overflow");
    }
    JsonB(serde_json::json!({"checkpoint":state.checkpoint(),"segments":segments}))
}

/// Worker threads for encoding the chunks of one batch: `morlet.encode_threads` (1..64; 1 encodes in the
/// backend's own thread), by default up to 4 and at most the CPUs available (I1 step 3, issue #233).
fn encode_threads() -> usize {
    let default = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    // SAFETY: GetConfigOption returns NULL or a NUL-terminated string valid until the setting changes.
    let raw = unsafe { pg_sys::GetConfigOption(c"morlet.encode_threads".as_ptr(), true, false) };
    if raw.is_null() {
        return default;
    }
    let text = unsafe { std::ffi::CStr::from_ptr(raw) }.to_string_lossy();
    if text.is_empty() {
        return default;
    }
    match text.trim().parse::<usize>() {
        Ok(n) if (1..=64).contains(&n) => n,
        _ => pgrx::error!("morlet.encode_threads must be an integer 1..64"),
    }
}

/// `morlet.float32_chunks` (on/off, default on): a chunk whose every sample is a float32 value is stored as a
/// version-6 chunk where that is strictly smaller than the chunk `morlet.chunk_format` writes (study B8); off
/// writes exactly what `morlet.chunk_format` writes. Read like `morlet.verify_appends`: not registered, so an
/// invalid value never falls back to a default and every append fails, naming the value.
fn float32_chunks() -> bool {
    // SAFETY: GetConfigOption returns NULL or a NUL-terminated string valid until the setting changes.
    let raw = unsafe { pg_sys::GetConfigOption(c"morlet.float32_chunks".as_ptr(), true, false) };
    if raw.is_null() {
        return true;
    }
    let text = unsafe { std::ffi::CStr::from_ptr(raw) }.to_string_lossy();
    match text.trim().to_ascii_lowercase().as_str() {
        "" | "on" | "true" | "yes" | "1" => true,
        "off" | "false" | "no" | "0" => false,
        _ => pgrx::error!(
            "invalid value for parameter \"morlet.float32_chunks\": \"{text}\"; available values: on, off"
        ),
    }
}

/// `morlet.verify_appends` (on/off, default on): after encoding, decode each chunk of a batch again and
/// compare it bit for bit with its input samples (I1, #233). Off relies on the codec's tests instead.
///
/// Not registered: PostgreSQL keeps it as a placeholder string however it is set (`SET`, `ALTER DATABASE/ROLE ...
/// SET`, `postgresql.conf`, `-c`), before or after the library loads, and it is read here on every encode. So an
/// invalid value never falls back to a default: every append fails, naming the value.
fn verify_appends() -> bool {
    // SAFETY: GetConfigOption returns NULL or a NUL-terminated string valid until the setting changes.
    let raw = unsafe { pg_sys::GetConfigOption(c"morlet.verify_appends".as_ptr(), true, false) };
    if raw.is_null() {
        return true;
    }
    let text = unsafe { std::ffi::CStr::from_ptr(raw) }.to_string_lossy();
    match text.trim().to_ascii_lowercase().as_str() {
        "" | "on" | "true" | "yes" | "1" => true,
        "off" | "false" | "no" | "0" => false,
        _ => pgrx::error!(
            "invalid value for parameter \"morlet.verify_appends\": \"{text}\"; available values: on, off"
        ),
    }
}

type ChunkCode = Option<Result<Vec<u8>, String>>;

/// Encodes each chunk as `morlet_encode_chunk` does, on up to `encode_threads()` threads, and with `verify`
/// decodes it again and compares it bit for bit with the input (a mismatch is an error). A chunk that fails
/// validation is not encoded (`None`); the caller validates it again in order and raises the error. The
/// workers run only `morlet_core` code (no PostgreSQL calls, no PostgreSQL memory) and are started with every
/// signal blocked, so PostgreSQL's signal handlers keep running in the backend's own thread.
fn encode_chunks(chunks: &[&[f64]], quantum: f64, verify: bool) -> Vec<ChunkCode> {
    let format = chunk_format();
    let float32 = float32_chunks();
    let one = move |c: &[f64]| -> ChunkCode {
        morlet_core::validate(c).ok()?;
        Some(encode_checked(c, quantum, verify, format, float32))
    };
    on_threads(chunks, encode_threads(), "morlet-encode", |c| one(c))
}

/// Runs `f` on every item, in order of results, on up to `threads` scoped threads (one contiguous part each).
/// `f` must not call PostgreSQL or use PostgreSQL memory other than reading data borrowed for the call; the
/// threads are started with every signal blocked, so PostgreSQL's signal handlers keep running in the
/// backend's own thread. With one thread (or one item) everything runs in the backend's thread.
fn on_threads<T: Sync, R: Send>(
    items: &[T],
    threads: usize,
    name: &str,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let threads = threads.min(items.len());
    if threads <= 1 {
        return items.iter().map(&f).collect();
    }
    let per = items.len().div_ceil(threads);
    let f = &f;
    let parts: Vec<Vec<R>> = std::thread::scope(|scope| {
        // SAFETY: plain POSIX signal-mask calls on locally owned sets; the backend's mask is restored below
        // and the workers keep the fully blocked mask they inherit.
        let mut all: libc::sigset_t = unsafe { std::mem::zeroed() };
        let mut old: libc::sigset_t = unsafe { std::mem::zeroed() };
        unsafe {
            libc::sigfillset(&mut all);
            libc::pthread_sigmask(libc::SIG_BLOCK, &all, &mut old);
        }
        let handles: Vec<_> = items
            .chunks(per)
            .map(|part| {
                std::thread::Builder::new()
                    .name(name.into())
                    .spawn_scoped(scope, move || part.iter().map(f).collect::<Vec<_>>())
            })
            .collect();
        unsafe {
            libc::pthread_sigmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());
        }
        handles
            .into_iter()
            .map(|h| match h {
                Ok(h) => h.join().ok(),
                Err(_) => None,
            })
            .collect::<Option<Vec<_>>>()
            .unwrap_or_else(|| pgrx::error!("worker threads failed"))
    });
    parts.into_iter().flatten().collect()
}

/// Worker threads for decoding the chunks of one long interval read: `morlet.decode_threads` (1..64; 1 decodes
/// in the backend's own thread), by default up to 4 and at most the CPUs available. Reads of fewer than
/// `DECODE_PARALLEL_MIN` chunks always decode in the backend's thread (starting threads would cost more).
fn decode_threads() -> usize {
    let default = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    // SAFETY: GetConfigOption returns NULL or a NUL-terminated string valid until the setting changes.
    let raw = unsafe { pg_sys::GetConfigOption(c"morlet.decode_threads".as_ptr(), true, false) };
    if raw.is_null() {
        return default;
    }
    let text = unsafe { std::ffi::CStr::from_ptr(raw) }.to_string_lossy();
    if text.is_empty() {
        return default;
    }
    match text.trim().parse::<usize>() {
        Ok(n) if (1..=64).contains(&n) => n,
        _ => pgrx::error!("morlet.decode_threads must be an integer 1..64"),
    }
}

const DECODE_PARALLEL_MIN: usize = 8;

/// The per-chunk work of appending a run of consecutive chunks, in one call (I1, issue #233).
///
/// `samples` holds little-endian float64 values starting at `start_sample`; they are cut into chunks of
/// `chunk_size` samples (the last may be shorter). For each chunk, in order, this does what
/// `morlet_append_chunk` does per call: validates the samples, advances the checkpoint as
/// `morlet_chunk_step` does (so the result is identical to appending the chunks one by one), encodes the
/// chunk as `morlet_encode_chunk` does and, if `summarized`, computes `morlet_chunk_summary`. Returns the
/// chunk starts, counts, encoded chunks, summaries (NULL unless `summarized`), and the final checkpoint with
/// all emitted segments in `morlet_chunk_step`'s format. Writes nothing: `morlet_append_chunks_raw` stores it.
/// The chunks are encoded on up to `morlet.encode_threads` threads (`encode_chunks`); output and errors do
/// not depend on the thread count. With `morlet.verify_appends` on (the default) each chunk is decoded again
/// and compared bit for bit with its input. The encoded chunks are remembered for the chunk table's CHECK
/// constraint, which then skips its own decode for exactly these bytes (`ENCODED_HERE`).
#[allow(clippy::type_complexity)]
#[pg_extern(stable, parallel_safe, strict)]
fn morlet_chunk_batch(
    checkpoint: JsonB,
    start_sample: i64,
    samples: &[u8],
    chunk_size: i32,
    sample_quantum: f64,
    summarized: bool,
) -> TableIterator<
    'static,
    (
        name!(starts, Vec<i64>),
        name!(counts, Vec<i32>),
        name!(encoded, Vec<Vec<u8>>),
        name!(summaries, Option<Vec<Vec<u8>>>),
        name!(result, JsonB),
    ),
> {
    if start_sample < 0 {
        pgrx::error!("chunk start must be nonnegative");
    }
    if !(1..=32768).contains(&chunk_size) {
        pgrx::error!("chunk_size must be 1..32768");
    }
    if samples.is_empty() || !samples.len().is_multiple_of(8) {
        pgrx::error!("raw samples must be a nonempty multiple of 8 bytes (little-endian float64)");
    }
    if samples.len() / 8 > 262144 {
        pgrx::error!("batch exceeds 262144 samples");
    }
    let values: Vec<f64> = samples
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect();
    let checkpoint = serde_json::from_value(checkpoint.0)
        .unwrap_or_else(|e| pgrx::error!("invalid checkpoint: {}", e));
    let mut state = morlet_core::chunks::ChunkExtractor::from_checkpoint(checkpoint)
        .unwrap_or_else(|e| pgrx::error!("{}", e));
    let n = values.len().div_ceil(chunk_size as usize);
    let (mut starts, mut counts, mut encoded) = (
        Vec::with_capacity(n),
        Vec::with_capacity(n),
        Vec::with_capacity(n),
    );
    let mut summaries = summarized.then(|| Vec::with_capacity(n));
    let mut segments = Vec::new();
    let mut offset = start_sample;
    let chunks: Vec<&[f64]> = values.chunks(chunk_size as usize).collect();
    let mut codes = encode_chunks(&chunks, sample_quantum, verify_appends()).into_iter();
    for chunk in chunks {
        // Errors are raised in chunk order, validation before encoding, exactly as one call per chunk would.
        segments.extend(
            state
                .push(offset as u64, chunk)
                .unwrap_or_else(|e| pgrx::error!("{}", e)),
        );
        if state.next_sample_offset() > i64::MAX as u64 {
            pgrx::error!("Postgres sample offset overflow");
        }
        encoded.push(match codes.next().flatten() {
            Some(code) => code.unwrap_or_else(|e| pgrx::error!("{}", e)),
            None => pgrx::error!("chunk was not encoded"),
        });
        if let Some(s) = summaries.as_mut() {
            let mut stats = morlet_core::intervalstats::IntervalStats::default();
            stats.add(chunk);
            s.push(stats.to_summary().to_vec());
        }
        starts.push(offset);
        counts.push(chunk.len() as i32);
        offset += chunk.len() as i64;
    }
    let result = JsonB(serde_json::json!({"checkpoint": state.checkpoint(), "segments": segments}));
    ENCODED_HERE.with(|list| {
        let mut list = list.borrow_mut();
        list.clear();
        list.extend(encoded.iter().cloned().zip(counts.iter().copied()));
    });
    TableIterator::once((starts, counts, encoded, summaries, result))
}

// ---- Exact envelope search: a parallel aggregate that screens stored envelopes in float32 with a
// rigorous error bound and keeps every window that could be among the m nearest (morlet_core::envelope_screen).
// SQL: morlet_envelope_screen(envelope, recording_id, start_sample, query_envelope, max_lag, m, budget) -> jsonb
// of [recording_id, start_sample] candidates, re-scored exactly by morlet_envelope_distance afterwards. A state
// that sees more than `budget` (max_candidates) rows stops screening: the search then fails its count check.

struct ScreenAgg {
    query: Vec<f64>,
    query_bytes: Vec<u8>,
    /// Address of the query datum seen on the previous row: within one scan it is the same datum, so
    /// the byte comparison is skipped.
    last_query_ptr: usize,
    lag: usize,
    m: usize,
    /// Recording ids, interned: candidates refer to them by index. Rows arrive grouped by recording, so
    /// the last id is checked first.
    rids: Vec<String>,
    screener: Option<morlet_core::envelope_screen::Screener<(u32, i64)>>,
    /// Rows this state has screened, and the search's max_candidates. Once a state has seen more rows than
    /// the budget, the search will fail its budget check whatever the screening finds, so later rows are
    /// only counted (by the caller's count(*)), not screened. Not serialized: each worker counts its own.
    seen: i64,
    budget: i64,
}

impl ScreenAgg {
    fn rid_index(&mut self, rid: &str) -> u32 {
        if let Some(last) = self.rids.last() {
            if last == rid {
                return (self.rids.len() - 1) as u32;
            }
        }
        match self.rids.iter().position(|r| r == rid) {
            Some(i) => i as u32,
            None => {
                self.rids.push(rid.to_owned());
                (self.rids.len() - 1) as u32
            }
        }
    }
}

fn query_from_le_bytes(bytes: &[u8]) -> Vec<f64> {
    if bytes.is_empty() || !bytes.len().is_multiple_of(8) {
        pgrx::error!(
            "the query envelope must be little-endian float64 values (morlet_float8_le_bytes)"
        );
    }
    bytes
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect()
}

/// Whether screened exact search can prepare a query envelope of `envelope_len` values with `max_lag`
/// (morlet_core::envelope::LagQuery::supported) and its screening matrix fits this machine's cache
/// (prepared_budget); otherwise exact search scores every eligible window directly, with the same results. A
/// screen that streams a matrix from memory for every window costs more than scoring the window directly (on a
/// Raspberry Pi 3B+: 5.8 ms against 0.79 ms per 16,384-sample window). Constant for a server process.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_envelope_screen_supported(envelope_len: i32, max_lag: i32) -> bool {
    envelope_len > 0
        && max_lag >= 0
        && morlet_core::envelope::LagQuery::supported(envelope_len as usize, max_lag as usize)
        && morlet_core::envelope_screen::ScreenQuery::matrix_bytes(
            envelope_len as usize,
            max_lag as usize,
        )
        .is_some_and(|b| b <= prepared_budget())
}

/// A float8[] as little-endian float64 bytes (the screening aggregate's query argument).
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_float8_le_bytes(values: pgrx::Array<'_, f64>) -> Vec<u8> {
    let v = values
        .as_slice()
        .unwrap_or_else(|_| pgrx::error!("NULL waveform elements are unsupported"));
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

unsafe fn aggregate_context(fcinfo: pg_sys::FunctionCallInfo) -> pg_sys::MemoryContext {
    let mut ctx = std::ptr::null_mut();
    if unsafe { pg_sys::AggCheckCallContext(fcinfo, &mut ctx) } == 0 || ctx.is_null() {
        pgrx::error!("this function can only be called as part of its aggregate");
    }
    ctx
}

fn new_screen_agg(query: &[f64], lag: usize, m: usize, budget: i64) -> ScreenAgg {
    let screener =
        morlet_core::envelope_screen::Screener::new(query, lag, m).unwrap_or_else(|| {
            pgrx::error!("invalid query envelope, max_lag or candidate pool for screening")
        });
    ScreenAgg {
        query: query.to_vec(),
        query_bytes: query.iter().flat_map(|x| x.to_le_bytes()).collect(),
        last_query_ptr: 0,
        lag,
        m,
        rids: Vec::new(),
        screener: Some(screener),
        seen: 0,
        budget,
    }
}

#[pg_extern(parallel_safe)]
#[allow(clippy::too_many_arguments)]
fn morlet_envelope_screen_step(
    state: pgrx::Internal,
    envelope: &[u8],
    recording_id: &str,
    start_sample: i64,
    query_le: &[u8],
    max_lag: i32,
    m: i32,
    budget: i64,
    fcinfo: pg_sys::FunctionCallInfo,
) -> pgrx::Internal {
    if max_lag < 0 || m < 1 || budget < 1 {
        pgrx::error!("max_lag must be nonnegative, and the candidate pool and budget positive");
    }
    let mut state = state;
    unsafe {
        if !state.initialized() {
            let ctx = aggregate_context(fcinfo);
            let agg = new_screen_agg(
                &query_from_le_bytes(query_le),
                max_lag as usize,
                m as usize,
                budget,
            );
            state = pgrx::Internal::from(Some(pg_sys::Datum::from(
                pgrx::PgMemoryContexts::For(ctx).leak_and_drop_on_delete(agg),
            )));
        }
        let agg = state.get_mut::<ScreenAgg>().unwrap();
        agg.seen += 1;
        if agg.seen > agg.budget {
            return state; // over budget: the search fails its count check; skip the costly screening
        }
        if agg.lag != max_lag as usize || agg.m != m as usize {
            pgrx::error!("the query envelope, max_lag and pool must be the same for every row");
        }
        if agg.last_query_ptr != query_le.as_ptr() as usize {
            if agg.query_bytes != query_le {
                pgrx::error!("the query envelope, max_lag and pool must be the same for every row");
            }
            agg.last_query_ptr = query_le.as_ptr() as usize;
        }
        let ri = agg.rid_index(recording_id);
        agg.screener
            .as_mut()
            .unwrap()
            .push((ri, start_sample), envelope)
            .unwrap_or_else(|e| pgrx::error!("{}", e));
    }
    state
}

#[pg_extern(parallel_safe)]
fn morlet_envelope_screen_combine(a: pgrx::Internal, b: pgrx::Internal) -> pgrx::Internal {
    unsafe {
        if !b.initialized() {
            return a;
        }
        if !a.initialized() {
            return b;
        }
        let mut a = a;
        let mut b = b;
        let other_agg = b.get_mut::<ScreenAgg>().unwrap();
        let other = other_agg.screener.take();
        let other_rids = std::mem::take(&mut other_agg.rids);
        let mine = a.get_mut::<ScreenAgg>().unwrap();
        if let (Some(o), Some(_)) = (other, mine.screener.as_ref()) {
            // re-key the other screener's candidates to this state's recording ids
            let map: Vec<u32> = other_rids.iter().map(|r| mine.rid_index(r)).collect();
            let (kept, uppers) = o.into_parts();
            let kept = kept
                .into_iter()
                .map(|((ri, st), lo, hi)| ((map[ri as usize], st), lo, hi))
                .collect();
            let o = morlet_core::envelope_screen::Screener::from_parts(
                &mine.query,
                mine.lag,
                mine.m,
                kept,
                uppers,
            )
            .unwrap_or_else(|| pgrx::error!("invalid screen state"));
            mine.screener.as_mut().unwrap().merge(o);
        }
        a
    }
}

fn put_f64(out: &mut Vec<u8>, v: f64) {
    out.extend_from_slice(&v.to_le_bytes());
}

#[pg_extern(strict, parallel_safe)]
fn morlet_envelope_screen_serial(mut state: pgrx::Internal) -> Vec<u8> {
    let agg = unsafe { state.get_mut::<ScreenAgg>() }
        .unwrap_or_else(|| pgrx::error!("empty screen state"));
    let (kept, uppers) = agg.screener.take().unwrap().into_parts();
    let mut out = b"MS1".to_vec();
    for v in [
        agg.lag as u32,
        agg.m as u32,
        agg.query.len() as u32,
        kept.len() as u32,
        uppers.len() as u32,
    ] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    agg.query.iter().for_each(|&v| put_f64(&mut out, v));
    for ((ri, start), lo, hi) in &kept {
        let rid = &agg.rids[*ri as usize];
        out.extend_from_slice(&(rid.len() as u32).to_le_bytes());
        out.extend_from_slice(rid.as_bytes());
        out.extend_from_slice(&start.to_le_bytes());
        put_f64(&mut out, *lo);
        put_f64(&mut out, *hi);
    }
    uppers.iter().for_each(|&v| put_f64(&mut out, v));
    out
}

#[pg_extern(strict, parallel_safe)]
fn morlet_envelope_screen_deserial(
    bytes: &[u8],
    _unused: pgrx::Internal,
    fcinfo: pg_sys::FunctionCallInfo,
) -> pgrx::Internal {
    let bad = || -> ! { pgrx::error!("corrupt screen state") };
    let mut pos = 3usize;
    if bytes.get(..3) != Some(b"MS1") {
        bad();
    }
    let u32_at = |p: &mut usize| -> usize {
        let v = bytes.get(*p..*p + 4).unwrap_or_else(|| bad());
        *p += 4;
        u32::from_le_bytes(v.try_into().unwrap()) as usize
    };
    let (lag, m, qlen, nkept, nuppers) = (
        u32_at(&mut pos),
        u32_at(&mut pos),
        u32_at(&mut pos),
        u32_at(&mut pos),
        u32_at(&mut pos),
    );
    let f64_at = |p: &mut usize| -> f64 {
        let v = bytes.get(*p..*p + 8).unwrap_or_else(|| bad());
        *p += 8;
        f64::from_le_bytes(v.try_into().unwrap())
    };
    let query: Vec<f64> = (0..qlen).map(|_| f64_at(&mut pos)).collect();
    let mut kept = Vec::with_capacity(nkept);
    let mut rids: Vec<String> = Vec::new();
    for _ in 0..nkept {
        let len = u32::from_le_bytes(
            bytes
                .get(pos..pos + 4)
                .unwrap_or_else(|| bad())
                .try_into()
                .unwrap(),
        ) as usize;
        pos += 4;
        let rid = std::str::from_utf8(bytes.get(pos..pos + len).unwrap_or_else(|| bad()))
            .unwrap_or_else(|_| bad())
            .to_owned();
        pos += len;
        let start = i64::from_le_bytes(
            bytes
                .get(pos..pos + 8)
                .unwrap_or_else(|| bad())
                .try_into()
                .unwrap(),
        );
        pos += 8;
        let lo = f64_at(&mut pos);
        let hi = f64_at(&mut pos);
        let ri = match rids.iter().position(|r| *r == rid) {
            Some(i) => i as u32,
            None => {
                rids.push(rid);
                (rids.len() - 1) as u32
            }
        };
        kept.push(((ri, start), lo, hi));
    }
    let uppers: Vec<f64> = (0..nuppers).map(|_| f64_at(&mut pos)).collect();
    if pos != bytes.len() {
        bad();
    }
    let screener = morlet_core::envelope_screen::Screener::from_parts(&query, lag, m, kept, uppers)
        .unwrap_or_else(|| bad());
    let query_bytes = query.iter().flat_map(|x| x.to_le_bytes()).collect();
    let agg = ScreenAgg {
        query,
        query_bytes,
        last_query_ptr: 0,
        lag,
        m,
        rids,
        screener: Some(screener),
        // A deserialized state is only combined and finished, never stepped.
        seen: 0,
        budget: i64::MAX,
    };
    unsafe {
        let ctx = aggregate_context(fcinfo);
        pgrx::Internal::from(Some(pg_sys::Datum::from(
            pgrx::PgMemoryContexts::For(ctx).leak_and_drop_on_delete(agg),
        )))
    }
}

/// The candidates as a JSON array of [recording_id, start_sample], ordered by lower bound.
#[pg_extern(parallel_safe)]
fn morlet_envelope_screen_final(mut state: pgrx::Internal) -> JsonB {
    let Some(agg) = (unsafe { state.get_mut::<ScreenAgg>() }) else {
        return JsonB(serde_json::Value::Array(Vec::new()));
    };
    let mut kept = agg.screener.take().map(|s| s.finish()).unwrap_or_default();
    kept.sort_by(|a, b| a.1.total_cmp(&b.1));
    JsonB(serde_json::Value::Array(
        kept.into_iter()
            .map(|((ri, start), _, _)| serde_json::json!([agg.rids[ri as usize], start]))
            .collect(),
    ))
}

/// Per-chunk summary of samples (`morlet_core::intervalstats`, 66 bytes), stored when the chunk is
/// appended to a collection with summaries enabled.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_chunk_summary(samples: pgrx::Array<'_, f64>) -> Vec<u8> {
    let mut s = morlet_core::intervalstats::IntervalStats::default();
    s.add(&sample_slice(&samples));
    s.to_summary().to_vec()
}

/// Integrity check of one stored chunk for `morlet_verify` (#193): NULL when the chunk is sound, otherwise a
/// description of the problem. Never raises for a bad chunk, so a scrub reports every problem in a collection
/// instead of stopping at the first. Checks that the encoded chunk decodes (structure and CRC-32C) to
/// `sample_count` samples and, when `summarized`, that its stored summary is byte-identical to the summary of
/// the decoded samples.
#[pg_extern(immutable, parallel_safe)]
fn morlet_check_chunk(
    encoded: Option<&[u8]>,
    sample_count: Option<i32>,
    summary: Option<&[u8]>,
    summarized: bool,
) -> Option<String> {
    let encoded = match encoded {
        Some(e) => e,
        None => return Some("chunk has no encoded bytes".into()),
    };
    let samples = match morlet_core::rawcodec::decode(encoded) {
        Ok(s) => s,
        Err(e) => return Some(format!("chunk does not decode: {e}")),
    };
    if Some(samples.len() as i32) != sample_count {
        return Some(format!(
            "chunk holds {} samples, sample_count says {}",
            samples.len(),
            sample_count.map_or("NULL".into(), |n| n.to_string())
        ));
    }
    if summarized {
        let mut stats = morlet_core::intervalstats::IntervalStats::default();
        stats.add(&samples);
        match summary {
            None => return Some("summary missing".into()),
            Some(s) if s != stats.to_summary().as_slice() => {
                return Some("summary differs from the chunk's samples".into())
            }
            _ => {}
        }
    }
    None
}

/// The same summary computed from a stored encoded chunk (for building summaries of existing chunks).
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_encoded_chunk_summary(encoded: &[u8]) -> Vec<u8> {
    let samples = morlet_core::rawcodec::decode(encoded).unwrap_or_else(|e| pgrx::error!("{}", e));
    let mut s = morlet_core::intervalstats::IntervalStats::default();
    s.add(&samples);
    s.to_summary().to_vec()
}

/// `[count, min, max, mean, rms]` of a stored summary.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_chunk_summary_values(summary: &[u8]) -> Vec<f64> {
    morlet_core::intervalstats::IntervalStats::from_summary(summary)
        .unwrap_or_else(|| pgrx::error!("invalid chunk summary"))
        .finish()
        .to_vec()
}

/// State of `morlet_interval_stats_agg`: one exact accumulator per bucket of [lo, hi) (`morlet_core::exactstats`).
/// Each chunk's samples in the interval are accumulated on their own (or taken from its stored summary when the
/// chunk lies entirely inside) and merged into the bucket that holds the middle of its part. A roll-up row (a
/// version-2 summary of whole chunks, #219) is merged as a whole: it must lie inside the interval and inside one
/// bucket, so every chunk it holds would have gone to that bucket. Exact merging makes the result bitwise the
/// same with or without stored summaries and roll-ups, in any order.
struct StatsAgg {
    lo: i64,
    hi: i64,
    buckets: Vec<(i64, i64, morlet_core::exactstats::ExactStats)>,
    previous: i64,
}

/// The bucket of [lo, hi) split into `nb` parts that holds sample position `x` (the rule of
/// `morlet_interval_stats_agg`).
fn bucket_of(x: i64, lo: i64, hi: i64, nb: i32) -> usize {
    (((x as i128 - lo as i128) * nb as i128) / (hi as i128 - lo as i128)).clamp(0, nb as i128 - 1)
        as usize
}

/// Bucket index (0-based) of sample position `x` in [lo, hi) split into `buckets` parts, as
/// `morlet_interval_stats_agg` assigns chunk parts by their middle. Used to pick roll-ups that lie in one bucket.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_interval_bucket(x: i64, interval_start: i64, interval_end: i64, buckets: i32) -> i32 {
    if interval_end <= interval_start || buckets < 1 {
        pgrx::error!("the interval must be nonempty and buckets positive");
    }
    bucket_of(x, interval_start, interval_end, buckets) as i32
}

#[pg_extern(parallel_safe)]
#[allow(clippy::too_many_arguments)]
fn morlet_interval_stats_step(
    state: pgrx::Internal,
    encoded: Option<&[u8]>,
    summary: Option<&[u8]>,
    start_sample: Option<i64>,
    sample_count: Option<i32>,
    interval_start: Option<i64>,
    interval_end: Option<i64>,
    buckets: Option<i32>,
    fcinfo: pg_sys::FunctionCallInfo,
) -> pgrx::Internal {
    use morlet_core::exactstats::{ExactStats, ROLLUP_VERSION};
    use morlet_core::intervalstats::IntervalStats;
    let (Some(start), Some(count), Some(lo), Some(hi), Some(nb)) = (
        start_sample,
        sample_count,
        interval_start,
        interval_end,
        buckets,
    ) else {
        pgrx::error!("chunk start, sample count, interval and bucket count must not be NULL");
    };
    if hi <= lo || !(1..=100_000).contains(&nb) || count < 1 {
        pgrx::error!("the interval must be nonempty, buckets 1..100000 and sample counts positive");
    }
    let mut state = state;
    unsafe {
        if !state.initialized() {
            let ctx = aggregate_context(fcinfo);
            let agg = StatsAgg {
                lo,
                hi,
                buckets: (0..nb)
                    .map(|_| (i64::MAX, i64::MIN, ExactStats::default()))
                    .collect(),
                previous: i64::MIN,
            };
            state = pgrx::Internal::from(Some(pg_sys::Datum::from(
                pgrx::PgMemoryContexts::For(ctx).leak_and_drop_on_delete(agg),
            )));
        }
        let agg = state.get_mut::<StatsAgg>().unwrap();
        if agg.lo != lo || agg.hi != hi || agg.buckets.len() != nb as usize {
            pgrx::error!("the interval and bucket count must be the same for every row");
        }
        if start <= agg.previous {
            pgrx::error!("chunks must be aggregated in strictly ascending start order");
        }
        agg.previous = start;
        let end = start + count as i64;
        let (a, b) = (lo.max(start), hi.min(end));
        if a >= b {
            return state;
        }
        let (k, part) = match (summary, encoded) {
            (Some(sm), _) if sm.first() == Some(&ROLLUP_VERSION) => {
                let k = bucket_of(start, lo, hi, nb);
                if start < lo || end > hi || bucket_of(end - 1, lo, hi, nb) != k {
                    pgrx::error!("a roll-up must lie inside the interval and inside one bucket");
                }
                let s =
                    ExactStats::from_bytes(sm).unwrap_or_else(|| pgrx::error!("invalid roll-up"));
                if s.count() != count as u64 {
                    pgrx::error!("roll-up does not match its sample count");
                }
                (k, s)
            }
            (Some(sm), _) if start >= lo && end <= hi => {
                let s = IntervalStats::from_summary(sm)
                    .unwrap_or_else(|| pgrx::error!("invalid chunk summary"));
                if s.count() != count as u64 {
                    pgrx::error!("chunk summary does not match the chunk's sample count");
                }
                let mut e = ExactStats::default();
                e.add_piece(&s);
                (bucket_of(a + (b - a) / 2, lo, hi, nb), e)
            }
            (_, Some(enc)) => {
                let samples =
                    morlet_core::rawcodec::decode(enc).unwrap_or_else(|e| pgrx::error!("{}", e));
                if samples.len() != count as usize {
                    pgrx::error!("encoded chunk does not match its sample count");
                }
                let mut s = IntervalStats::default();
                s.add(&samples[(a - start) as usize..(b - start) as usize]);
                let mut e = ExactStats::default();
                e.add_piece(&s);
                (bucket_of(a + (b - a) / 2, lo, hi, nb), e)
            }
            _ => pgrx::error!("a chunk needs its encoded samples unless its summary covers it"),
        };
        let bucket = &mut agg.buckets[k];
        bucket.0 = bucket.0.min(a);
        bucket.1 = bucket.1.max(b);
        bucket.2.merge(&part);
    }
    state
}

/// Non-empty buckets as `[bucket_start, bucket_end, count, min, max, mean, rms]`, concatenated.
#[pg_extern(parallel_safe)]
fn morlet_interval_stats_final(mut state: pgrx::Internal) -> Vec<f64> {
    let Some(agg) = (unsafe { state.get_mut::<StatsAgg>() }) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (a, b, s) in &agg.buckets {
        if s.count() > 0 {
            out.extend_from_slice(&[*a as f64, *b as f64]);
            out.extend_from_slice(&s.finish());
        }
    }
    out
}

/// A prepared interval-statistics query per collection, kept for the backend's lifetime (#346).
struct StatsPlan {
    nsp: pg_sys::Oid,
    relname: String,
    chunks: pg_sys::Oid,
    summarized: bool,
    plan: pgrx::spi::OwnedPreparedStatement,
}

thread_local! {
    static STATS_PLANS: std::cell::RefCell<std::collections::HashMap<u32, StatsPlan>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Statistics `[count, min, max, mean, rms]` of an interval shorter than a level-1 roll-up block (2^20 samples) on a
/// collection without kept summaries, or NULL when that fast path does not apply (the caller then takes the general
/// path, which also raises every error). The chunk aggregate of `morlet_interval_buckets` over the same rows in the
/// same order, so the same result bit for bit; the collection's tables are resolved through the system caches and
/// the query is prepared once per backend and collection (PostgreSQL re-plans it when a table changes), so a call
/// costs no catalog query and no planning. Runs as the caller: privileges and row security apply.
#[pg_extern(stable)]
fn morlet_interval_stats_fast(
    collection: pg_sys::Oid,
    source_recording_id: &str,
    interval_start: i64,
    interval_end: i64,
) -> Option<Vec<f64>> {
    use std::ffi::{CStr, CString};
    if interval_start < 0
        || interval_end <= interval_start
        || interval_end - interval_start >= 1 << 20
    {
        return None;
    }
    let (nsp, relname) = unsafe {
        let name = pg_sys::get_rel_name(collection);
        if name.is_null() {
            return None;
        }
        (
            pg_sys::get_rel_namespace(collection),
            CStr::from_ptr(name).to_string_lossy().into_owned(),
        )
    };
    let relid = |suffix: &str| -> pg_sys::Oid {
        let n = CString::new(format!("{relname}{suffix}")).unwrap();
        unsafe { pg_sys::get_relname_relid(n.as_ptr(), nsp) }
    };
    let chunks = relid("_chunks");
    if chunks == pg_sys::InvalidOid || relid("_kept_summaries") != pg_sys::InvalidOid {
        return None;
    }
    let has = |att: &str| -> bool {
        let a = CString::new(att).unwrap();
        unsafe { pg_sys::SearchSysCacheExistsAttName(chunks, a.as_ptr()) }
    };
    if !has("encoded") {
        return None;
    }
    let summarized = has("summary");
    let key = collection.to_u32();
    let row = Spi::connect(|client| {
        STATS_PLANS.with(|plans| {
            let mut plans = plans.borrow_mut();
            // The plan names the tables, so a rename, a re-created chunks table or a new summary column rebuilds it.
            let stale = plans.get(&key).is_none_or(|p| {
                p.nsp != nsp || p.relname != relname || p.chunks != chunks || p.summarized != summarized
            });
            if stale {
                let quote = |s: &str| -> String {
                    let c = CString::new(s).unwrap();
                    unsafe { CStr::from_ptr(pg_sys::quote_identifier(c.as_ptr())).to_string_lossy().into_owned() }
                };
                let schema = unsafe { CStr::from_ptr(pg_sys::get_namespace_name(nsp)).to_string_lossy().into_owned() };
                let (s, r) = (quote(&schema), quote(&relname));
                let c = quote(&format!("{relname}_chunks"));
                let sm = if summarized { "c.summary" } else { "NULL::bytea" };
                let q = format!(
                    "SELECT (SELECT (r.checkpoint->>'end')::bigint FROM {s}.{r} r WHERE r.recording_id=$1),
                       (SELECT public.morlet_interval_stats_agg(
                          CASE WHEN {sm} IS NULL OR c.start_sample<$2 OR c.start_sample+c.sample_count>$3 THEN c.encoded END,
                          {sm},c.start_sample,c.sample_count,$2,$3,1 ORDER BY c.start_sample)
                        FROM {s}.{c} c WHERE c.recording_id=$1 AND c.start_sample<$3 AND c.start_sample>$2-32768
                          AND c.start_sample+c.sample_count>$2)"
                );
                let plan = client
                    .prepare(
                        q.as_str(),
                        &[
                            PgOid::BuiltIn(PgBuiltInOids::TEXTOID),
                            PgOid::BuiltIn(PgBuiltInOids::INT8OID),
                            PgOid::BuiltIn(PgBuiltInOids::INT8OID),
                        ],
                    )?
                    .keep();
                plans.insert(key, StatsPlan { nsp, relname: relname.clone(), chunks, summarized, plan });
            }
            let p = plans.get(&key).unwrap();
            client
                .select(
                    &p.plan,
                    Some(1),
                    &[source_recording_id.into(), interval_start.into(), interval_end.into()],
                )?
                .first()
                .get_two::<i64, Vec<f64>>()
        })
    })
    .unwrap_or_else(|e| pgrx::error!("{}", e));
    let (Some(end), Some(stats)) = row else {
        return None;
    };
    if interval_end > end || stats.len() != 7 || stats[2] != (interval_end - interval_start) as f64
    {
        return None;
    }
    Some(stats[2..7].to_vec())
}

/// Exact merge of chunk summaries (version 1) and roll-ups (version 2) into one roll-up (#219), in any order.
#[pg_extern(immutable, parallel_safe)]
fn morlet_rollup_step(state: Option<Vec<u8>>, summary: Option<&[u8]>) -> Option<Vec<u8>> {
    use morlet_core::exactstats::ExactStats;
    let Some(sm) = summary else {
        pgrx::error!("a roll-up needs the summary of every chunk it holds");
    };
    let add = ExactStats::from_summary(sm)
        .unwrap_or_else(|| pgrx::error!("invalid chunk summary or roll-up"));
    let mut acc = match state {
        Some(b) => ExactStats::from_bytes(&b).unwrap_or_else(|| pgrx::error!("invalid roll-up")),
        None => ExactStats::default(),
    };
    acc.merge(&add);
    Some(acc.to_bytes())
}

/// Adds the part of one pair of synchronous chunks inside [interval_start, interval_end) to exact cross statistics
/// (#292, morlet_core::exactstats::CrossStats). Both chunks start at `start_sample` and must hold the same number of
/// samples (synchronous members have the same chunk boundaries). Order-independent: any split gives the same result.
#[pg_extern(immutable, parallel_safe)]
fn morlet_cross_step(
    state: Option<Vec<u8>>,
    a: Option<&[u8]>,
    b: Option<&[u8]>,
    start_sample: Option<i64>,
    interval_start: Option<i64>,
    interval_end: Option<i64>,
) -> Option<Vec<u8>> {
    use morlet_core::exactstats::CrossStats;
    let (Some(a), Some(b), Some(start), Some(lo), Some(hi)) =
        (a, b, start_sample, interval_start, interval_end)
    else {
        pgrx::error!("cross statistics need both chunks, their start and the interval");
    };
    let x = morlet_core::rawcodec::decode(a).unwrap_or_else(|e| pgrx::error!("{}", e));
    let y = morlet_core::rawcodec::decode(b).unwrap_or_else(|e| pgrx::error!("{}", e));
    if x.len() != y.len() {
        pgrx::error!(
            "chunks at {} differ in length: members are not synchronous",
            start
        );
    }
    let from = (lo.max(start) - start).clamp(0, x.len() as i64) as usize;
    let to = (hi.min(start + x.len() as i64) - start).clamp(from as i64, x.len() as i64) as usize;
    let mut acc = match state {
        Some(s) => {
            CrossStats::from_bytes(&s).unwrap_or_else(|| pgrx::error!("invalid cross statistics"))
        }
        None => CrossStats::default(),
    };
    acc.add(&x[from..to], &y[from..to]).unwrap();
    Some(acc.to_bytes())
}

/// Merges two cross-statistics states (the aggregate's combine function; exact, so parallel plans agree).
#[pg_extern(immutable, parallel_safe)]
fn morlet_cross_combine(a: Option<Vec<u8>>, b: Option<Vec<u8>>) -> Option<Vec<u8>> {
    use morlet_core::exactstats::CrossStats;
    let read = |s: Vec<u8>| {
        CrossStats::from_bytes(&s).unwrap_or_else(|| pgrx::error!("invalid cross statistics"))
    };
    match (a, b) {
        (None, b) => b,
        (a, None) => a,
        (Some(a), Some(b)) => {
            let mut x = read(a);
            x.merge(&read(b));
            Some(x.to_bytes())
        }
    }
}

/// `[count, mean(a*b), mean(a), mean(b), rms(a), rms(b)]` of a cross-statistics state.
#[pg_extern(immutable, parallel_safe)]
fn morlet_cross_values(state: Option<Vec<u8>>) -> Vec<f64> {
    use morlet_core::exactstats::CrossStats;
    state
        .map(|s| {
            CrossStats::from_bytes(&s).unwrap_or_else(|| pgrx::error!("invalid cross statistics"))
        })
        .unwrap_or_default()
        .finish()
        .to_vec()
}

/// `[count, min, max, mean, rms]` of a stored roll-up or chunk summary.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_rollup_values(summary: &[u8]) -> Vec<f64> {
    morlet_core::exactstats::ExactStats::from_summary(summary)
        .unwrap_or_else(|| pgrx::error!("invalid chunk summary or roll-up"))
        .finish()
        .to_vec()
}

/// `[start, end, min, max, rms]` (offsets into `samples`) for `buckets` consecutive parts of equal size
/// (edges at floor(k * n / buckets)), each with `morlet_core::intervalstats` semantics; empty parts are
/// skipped. Used for the overview of a search match.
#[pg_extern(immutable, parallel_safe, strict)]
fn morlet_samples_overview(samples: pgrx::Array<'_, f64>, buckets: i32) -> Vec<f64> {
    let x = sample_slice(&samples);
    if buckets < 1 {
        pgrx::error!("buckets must be positive");
    }
    let (n, nb) = (x.len(), buckets as usize);
    let mut out = Vec::with_capacity(5 * nb);
    for k in 0..nb {
        let (a, b) = (k * n / nb, (k + 1) * n / nb);
        if a < b {
            let mut s = morlet_core::intervalstats::IntervalStats::default();
            s.add(&x[a..b]);
            let f = s.finish();
            out.extend_from_slice(&[a as f64, b as f64, f[1], f[2], f[4]]);
        }
    }
    out
}

pgrx::extension_sql_file!("../sql/collections.sql", name = "collections");
pgrx::extension_sql_file!("../sql/streams.sql", name = "streams", finalize);

#[cfg(any(test, feature = "pg_test"))]
#[pg_schema]
mod tests {
    use pgrx::prelude::*;
    use pgrx::JsonB;
    #[pg_test]
    fn explain_match_is_the_search_distance_and_respects_access() {
        Spi::run(
            r#"SELECT morlet_create_stream_collection('public','xm');
SELECT morlet_enable_envelopes('public.xm');
SELECT morlet_start_recording('public.xm','q',1000,'x','g','{"owner":"a"}'::jsonb);
SELECT morlet_start_recording('public.xm','m',1000,'x','g','{"owner":"b"}'::jsonb);
SELECT morlet_start_recording('public.xm','other',500,'x','g','{}'::jsonb);"#,
        )
        .unwrap();
        for (id, shift) in [("q", 0), ("m", 40), ("other", 0)] {
            Spi::run(&format!("SELECT morlet_append_chunk('public.xm','{id}',0,ARRAY(SELECT sin((i+{shift})/9.0)+0.2*cos((i+{shift})/2.7) FROM generate_series(0,8191) i)::float8[])")).unwrap();
            Spi::run(&format!(
                "SELECT morlet_build_envelopes('public.xm','{id}',2048,1024)"
            ))
            .unwrap();
        }
        assert_eq!(Spi::get_one::<bool>(r#"WITH hit AS (SELECT * FROM morlet_search_envelope_interval('public.xm','q',0,2048,top_k=>20) WHERE recording_id='m' ORDER BY distance LIMIT 1),
x AS (SELECT e.* FROM hit, morlet_explain_match('public.xm','q',0,2048,hit.recording_id,hit.start_sample,include_envelopes=>true) e)
SELECT float8send(x.distance)=float8send(hit.distance) AND x.lag_samples=x.lag_steps*10 AND x.representation=morlet_envelope_version()
  AND cardinality(x.stored_envelope)=x.envelope_steps AND abs(x.contribution_residual)<1e-12
  AND x.match_raw_status='available' AND cardinality(x.match_stats)=4 FROM hit,x"#).unwrap(), Some(true));
        Spi::run("CREATE FUNCTION pg_temp.xm_error(q text) RETURNS text LANGUAGE plpgsql AS $$ BEGIN EXECUTE q; RETURN ''; EXCEPTION WHEN OTHERS THEN RETURN SQLERRM; END $$").unwrap();
        for bad in [
            "SELECT * FROM morlet_explain_match('public.xm','q',0,2048,'other',0)",
            "SELECT * FROM morlet_explain_match('public.xm','q',0,2048,'m',7)",
            "SELECT * FROM morlet_explain_match('public.xm','q',0,2048,'none',0)",
            "SELECT * FROM morlet_explain_match('public.xm','q',0,2048,'m',0,contribution_bins=>0)",
        ] {
            assert_ne!(
                Spi::get_one_with_args::<String>("SELECT pg_temp.xm_error($1)", &[bad.into()])
                    .unwrap()
                    .unwrap(),
                "",
                "{bad}"
            );
        }
        Spi::run("DELETE FROM public.xm_chunks WHERE recording_id='m'").unwrap();
        assert_eq!(Spi::get_one::<bool>("SELECT match_raw_status='unavailable' AND match_stats IS NULL AND distance IS NOT NULL FROM morlet_explain_match('public.xm','q',0,2048,'m',0)").unwrap(), Some(true));
        Spi::run("CREATE ROLE xm_reader; GRANT SELECT ON public.xm TO xm_reader; GRANT EXECUTE ON FUNCTION pg_temp.xm_error(text) TO xm_reader; DO $$ BEGIN EXECUTE format('GRANT USAGE ON SCHEMA %I TO xm_reader', pg_my_temp_schema()::regnamespace); END $$; SET LOCAL ROLE xm_reader").unwrap();
        assert_ne!(Spi::get_one::<String>("SELECT pg_temp.xm_error($q$SELECT * FROM morlet_explain_match('public.xm','q',0,2048,'m',0)$q$)").unwrap().unwrap(), "", "no grant on the companion tables");
        Spi::run("RESET ROLE").unwrap();
        // with the grants but behind row security, the hidden recording is not explained
        Spi::run(
            r#"GRANT SELECT ON public.xm_chunks, public.xm_envelopes TO xm_reader;
SELECT morlet_enable_row_security('public.xm');
ALTER TABLE public.xm ENABLE ROW LEVEL SECURITY;
CREATE POLICY xm_a ON public.xm FOR SELECT TO xm_reader USING (metadata->>'owner'='a');
SET LOCAL ROLE xm_reader"#,
        )
        .unwrap();
        let hidden = Spi::get_one::<String>("SELECT pg_temp.xm_error($q$SELECT * FROM morlet_explain_match('public.xm','q',0,2048,'m',0)$q$)").unwrap().unwrap();
        assert!(
            hidden.contains("does not exist or is not visible"),
            "{hidden}"
        );
        Spi::run("RESET ROLE").unwrap();
    }

    #[pg_test]
    fn continuous_interval_workflow() {
        Spi::run(include_str!("../sql/interval_tests.sql")).unwrap();
    }
    #[pg_test]
    fn encoded_chunks_roundtrip_bitwise_and_report_storage() {
        Spi::run("SELECT morlet_create_stream_collection('public','encoded_streams'); SELECT morlet_start_recording('encoded_streams','counts',100,'HHZ','counts','{}',512,256,'none','morlet-energy-lowrate-v1'); SELECT morlet_start_recording('encoded_streams','milli',4096,'x','g','{}',512,256,'none','morlet-energy-v1',0.001); SELECT morlet_start_recording('encoded_streams','floats',4096,'x','g'); CREATE TEMP TABLE source AS SELECT i,round(1000*sin(i/7.)+((i*7919)%61))::float8 AS counts,(round(1000*sin(i/7.))/1000)::float8 AS milli,sin(i/7.)::float8 AS floats FROM generate_series(0,9999) i; SELECT morlet_append_chunk('encoded_streams','counts',0,ARRAY(SELECT counts FROM source WHERE i<4096 ORDER BY i)); SELECT morlet_append_chunk('encoded_streams','counts',4096,ARRAY(SELECT counts FROM source WHERE i>=4096 ORDER BY i)); SELECT morlet_append_chunk('encoded_streams','milli',0,ARRAY(SELECT milli FROM source ORDER BY i)); SELECT morlet_append_chunk('encoded_streams','floats',0,ARRAY(SELECT floats FROM source ORDER BY i))").unwrap();
        for (id, column) in [
            ("counts", "counts"),
            ("milli", "milli"),
            ("floats", "floats"),
        ] {
            // float8send compares bit patterns, so -0/+0 or rounding drift would fail here.
            let same = Spi::get_one::<bool>(&format!("SELECT (SELECT array_agg(float8send(v) ORDER BY o) FROM unnest((SELECT samples FROM morlet_read_interval('encoded_streams','{id}',4000,10000))) WITH ORDINALITY u(v,o)) = (SELECT array_agg(float8send({column}) ORDER BY i) FROM source WHERE i>=4000)")).unwrap().unwrap();
            assert!(same, "{id}");
        }
        let counts = Spi::get_three::<i64, i64, i64>("SELECT grid_chunks,raw_chunks,samples FROM morlet_recording_storage('encoded_streams','counts')").unwrap();
        assert_eq!(
            (counts.0.unwrap(), counts.1.unwrap(), counts.2.unwrap()),
            (2, 0, 10000)
        );
        let bits = Spi::get_one::<f64>(
            "SELECT stored_value_bits_per_sample FROM morlet_recording_storage('encoded_streams','counts')",
        )
        .unwrap()
        .unwrap();
        assert!(bits < 16.0, "{bits}");
        assert_eq!(
            Spi::get_one::<i64>(
                "SELECT grid_chunks FROM morlet_recording_storage('encoded_streams','milli')"
            )
            .unwrap()
            .unwrap(),
            1
        );
        assert_eq!(
            Spi::get_one::<i64>(
                "SELECT float_chunks FROM morlet_recording_storage('encoded_streams','floats')"
            )
            .unwrap()
            .unwrap(),
            1
        );
        // Identical replay is a no-op against the decoded chunk.
        assert_eq!(Spi::get_one::<i64>("SELECT morlet_append_chunk('encoded_streams','counts',0,ARRAY(SELECT counts FROM source WHERE i<4096 ORDER BY i))").unwrap().unwrap(), 10000);
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM encoded_streams_chunks")
                .unwrap()
                .unwrap(),
            4
        );
    }
    #[pg_test]
    fn storage_reports_separate_payload_and_physical_size() {
        Spi::run("SELECT morlet_create_stream_collection('public','sized_streams'); SELECT morlet_start_recording('sized_streams','A',4096,'x','g'); SELECT morlet_start_recording('sized_streams','B',4096,'x','g'); SELECT morlet_append_chunk('sized_streams','A',0,ARRAY(SELECT round(100*sin(i/9.))::float8 FROM generate_series(0,4095) i)); SELECT morlet_append_chunk('sized_streams','B',0,ARRAY(SELECT i::float8 FROM generate_series(0,999) i))").unwrap();
        let payload = Spi::get_two::<i64, i64>("SELECT encoded_bytes,(SELECT sum(octet_length(encoded))::bigint FROM sized_streams_chunks WHERE recording_id='A') FROM morlet_recording_storage('sized_streams','A')").unwrap();
        assert_eq!(payload.0, payload.1);
        assert_eq!(
            Spi::get_one::<i64>(
                "SELECT original_float64_bytes FROM morlet_recording_storage('sized_streams','A')"
            )
            .unwrap()
            .unwrap(),
            8 * 4096
        );
        let consistent = Spi::get_one::<bool>("SELECT recordings=2 AND samples=5096 AND original_float64_bytes=8*5096 AND total_bytes=recordings_table_bytes+chunk_table_bytes+segment_table_bytes AND chunk_table_bytes=pg_total_relation_size('sized_streams_chunks') AND segment_table_bytes>0 FROM morlet_collection_storage('sized_streams')").unwrap().unwrap();
        assert!(consistent);
    }
    #[pg_test(error = "corrupt encoded chunk: checksum mismatch")]
    fn reads_verify_chunk_integrity() {
        // Bypass the table CHECK, as storage corruption would, then read.
        Spi::run("SELECT morlet_create_stream_collection('public','rot_streams'); SELECT morlet_start_recording('rot_streams','A',4096,'x','g'); SELECT morlet_append_chunk('rot_streams','A',0,ARRAY(SELECT i::float8 FROM generate_series(0,999) i)); ALTER TABLE rot_streams_chunks DROP CONSTRAINT rot_streams_chunks_check; UPDATE rot_streams_chunks SET encoded=set_byte(encoded,20,get_byte(encoded,20) # 1); SELECT * FROM morlet_read_interval('rot_streams','A',0,10)").unwrap();
    }
    #[pg_test]
    fn decode_interval_slices_chunks_and_leaves_gaps_out() {
        let got = Spi::get_one::<Vec<f64>>("SELECT morlet_decode_interval(ARRAY[morlet_encode_chunk(ARRAY[1,2,3]::float8[],1),morlet_encode_chunk(ARRAY[6,7,8]::float8[],1)],ARRAY[0,5]::bigint[],1,7)").unwrap().unwrap();
        assert_eq!(got, vec![2.0, 3.0, 6.0, 7.0]);
        let empty = Spi::get_one::<Vec<f64>>(
            "SELECT morlet_decode_interval('{}'::bytea[],'{}'::bigint[],0,10)",
        )
        .unwrap()
        .unwrap();
        assert!(empty.is_empty());
    }
    #[pg_test(error = "chunk starts must be strictly ascending")]
    fn decode_interval_requires_ascending_starts() {
        Spi::run("SELECT morlet_decode_interval(ARRAY[morlet_encode_chunk(ARRAY[1]::float8[],1),morlet_encode_chunk(ARRAY[2]::float8[],1)],ARRAY[5,0]::bigint[],0,10)").unwrap();
    }
    #[pg_test(error = "chunks and starts differ in length")]
    fn decode_interval_requires_matching_arrays() {
        Spi::run("SELECT morlet_decode_interval(ARRAY[morlet_encode_chunk(ARRAY[1]::float8[],1)],ARRAY[0,5]::bigint[],0,10)").unwrap();
    }
    #[pg_test(error = "corrupt encoded chunk: checksum mismatch")]
    fn encoded_chunk_check_rejects_checksum_mismatch() {
        Spi::run("SELECT morlet_create_stream_collection('public','crc_streams'); SELECT morlet_start_recording('crc_streams','A',4096,'x','g'); SELECT morlet_append_chunk('crc_streams','A',0,ARRAY(SELECT i::float8 FROM generate_series(0,999) i)); UPDATE crc_streams_chunks SET encoded=set_byte(encoded,20,get_byte(encoded,20) # 1)").unwrap();
    }
    #[pg_test(error = "conflicting replay at chunk offset")]
    fn encoded_chunks_reject_conflicting_replay() {
        Spi::run("SELECT morlet_create_stream_collection('public','encoded_replay'); SELECT morlet_start_recording('encoded_replay','A',4096,'x','g'); SELECT morlet_append_chunk('encoded_replay','A',0,array_fill(3.::float8,ARRAY[137])); SELECT morlet_append_chunk('encoded_replay','A',0,array_cat(array_fill(3.::float8,ARRAY[136]),ARRAY[3.5::float8]))").unwrap();
    }
    #[pg_test(error = "corrupt encoded chunk: checksum mismatch")]
    fn encoded_chunk_check_rejects_direct_corruption() {
        Spi::run("SELECT morlet_create_stream_collection('public','encoded_corrupt'); SELECT morlet_start_recording('encoded_corrupt','A',4096,'x','g'); INSERT INTO encoded_corrupt_chunks VALUES ('A',0,3,morlet_encode_chunk(ARRAY[1,2,3]::float8[],1)||'\\x00'::bytea)").unwrap();
    }
    #[pg_test(error = "encoded chunk length does not match sample_count")]
    fn encoded_chunk_check_rejects_wrong_count() {
        Spi::run("SELECT morlet_create_stream_collection('public','encoded_count'); SELECT morlet_start_recording('encoded_count','A',4096,'x','g'); INSERT INTO encoded_count_chunks VALUES ('A',0,4,morlet_encode_chunk(ARRAY[1,2,3]::float8[],1))").unwrap();
    }
    #[pg_test(error = "recording metadata or extraction specification conflicts with import")]
    fn ensure_recording_rejects_changed_quantum() {
        Spi::run("SELECT morlet_create_stream_collection('public','quantum_import'); SELECT morlet_ensure_recording('quantum_import','A',4096,'x','g','{}',512,256,'zscore','morlet-energy-v1',0.001); SELECT morlet_ensure_recording('quantum_import','A',4096,'x','g','{}',512,256,'zscore','morlet-energy-v1',0.001); SELECT morlet_ensure_recording('quantum_import','A',4096,'x','g','{}',512,256,'zscore','morlet-energy-v1',1)").unwrap();
    }
    #[pg_test]
    fn legacy_float_chunk_collections_keep_working() {
        // The chunk table layout created before encoded storage.
        Spi::run("CREATE TABLE legacy_streams (recording_id text PRIMARY KEY, sample_rate_hz float8 NOT NULL, channel text NOT NULL, unit text NOT NULL, metadata jsonb NOT NULL, checkpoint jsonb NOT NULL); CREATE TABLE legacy_streams_chunks (recording_id text NOT NULL REFERENCES legacy_streams ON DELETE CASCADE, start_sample bigint NOT NULL, samples float8[] NOT NULL, PRIMARY KEY(recording_id,start_sample)); CREATE TABLE legacy_streams_segments (recording_id text NOT NULL REFERENCES legacy_streams ON DELETE CASCADE, start_sample bigint NOT NULL, features float8[] NOT NULL, PRIMARY KEY(recording_id,start_sample)); SELECT morlet_ensure_recording('legacy_streams','A',4096,'x','g'); SELECT morlet_append_chunk('legacy_streams','A',0,ARRAY(SELECT i::float8 FROM generate_series(0,599) i)); SELECT morlet_append_chunk('legacy_streams','A',600,ARRAY(SELECT i::float8 FROM generate_series(600,1199) i)); SELECT morlet_append_chunk('legacy_streams','A',0,ARRAY(SELECT i::float8 FROM generate_series(0,599) i))").unwrap();
        assert_eq!(
            Spi::get_one::<Vec<f64>>(
                "SELECT samples FROM morlet_read_interval('legacy_streams','A',598,602)"
            )
            .unwrap()
            .unwrap(),
            vec![598., 599., 600., 601.]
        );
        let storage = Spi::get_three::<i64, i64, i64>(
            "SELECT chunks,samples,grid_chunks FROM morlet_recording_storage('legacy_streams','A')",
        )
        .unwrap();
        assert_eq!(
            (storage.0.unwrap(), storage.1.unwrap(), storage.2),
            (2, 1200, None)
        );
        assert_eq!(
            Spi::get_one::<i64>(
                "SELECT indexed_segments FROM morlet_stream_status('legacy_streams','A')"
            )
            .unwrap()
            .unwrap(),
            3
        );
    }
    #[pg_test(error = "sample_quantum requires a collection with encoded chunk storage")]
    fn legacy_collections_reject_sample_quantum() {
        Spi::run("CREATE TABLE legacy_quantum (recording_id text PRIMARY KEY, sample_rate_hz float8 NOT NULL, channel text NOT NULL, unit text NOT NULL, metadata jsonb NOT NULL, checkpoint jsonb NOT NULL); CREATE TABLE legacy_quantum_chunks (recording_id text, start_sample bigint, samples float8[]); CREATE TABLE legacy_quantum_segments (recording_id text, start_sample bigint, features float8[]); SELECT morlet_start_recording('legacy_quantum','A',4096,'x','g','{}',512,256,'zscore','morlet-energy-v1',0.5)").unwrap();
    }
    #[pg_test]
    fn stream_search_keeps_parent_visibility_and_compatibility() {
        Spi::run("SELECT morlet_create_stream_collection('public','search_rls'); SELECT morlet_start_recording('search_rls','A',4096,'x','g','{}',512,256,'none'); SELECT morlet_start_recording('search_rls','B',4096,'x','g'); SELECT morlet_append_chunk('search_rls','A',0,array_fill(0.::float8,ARRAY[512])); SELECT morlet_append_chunk('search_rls','B',0,array_fill(0.::float8,ARRAY[512])); ALTER TABLE search_rls ENABLE ROW LEVEL SECURITY; CREATE POLICY parent_visibility ON search_rls USING(recording_id='B'); ALTER TABLE search_rls_segments ENABLE ROW LEVEL SECURITY; CREATE POLICY segment_visibility ON search_rls_segments USING(true); CREATE ROLE morlet_search_reader; GRANT SELECT ON search_rls,search_rls_segments TO morlet_search_reader; SET LOCAL ROLE morlet_search_reader").unwrap();
        assert_eq!(Spi::get_one::<Vec<String>>("SELECT array_agg(recording_id) FROM morlet_search_streams('search_rls',array_fill(0.::float8,ARRAY[512]),4096,'x','g')").unwrap().unwrap(),vec!["B".to_string()]);
    }
    #[pg_test]
    fn lowrate_recordings_are_explicit_and_isolated() {
        Spi::run("SELECT morlet_create_stream_collection('public','lowrate_streams'); SELECT morlet_start_recording('lowrate_streams','S1',100,'HHZ','counts','{\"station\":\"S\"}',2048,512,'zscore','morlet-energy-lowrate-v1'); SELECT morlet_start_recording('lowrate_streams','S2',100,'HHZ','counts','{\"station\":\"S\"}',2048,512,'zscore','morlet-energy-lowrate-v1'); SELECT morlet_append_chunk('lowrate_streams','S1',0,ARRAY(SELECT sin(i::float8/5)*exp(-power((i-1000)/150.,2)) FROM generate_series(0,4095) i)); SELECT morlet_append_chunk('lowrate_streams','S2',0,ARRAY(SELECT sin(i::float8/5)*exp(-power((i-1512)/150.,2)) FROM generate_series(0,4095) i))").unwrap();
        assert_eq!(
            Spi::get_one::<String>(
                "SELECT extractor_version FROM morlet_stream_status('lowrate_streams','S1')"
            )
            .unwrap()
            .unwrap(),
            "morlet-energy-lowrate-v1"
        );
        let hit = Spi::get_two::<String, i64>("SELECT recording_id,start_sample FROM morlet_search_interval('lowrate_streams','S1',0,2048,'{}',1)").unwrap();
        assert_eq!((hit.0.unwrap(), hit.1.unwrap()), ("S2".to_string(), 512));
        assert_eq!(Spi::get_one::<String>("SELECT extractor_version FROM morlet_search_interval('lowrate_streams','S1',0,2048,'{}',1)").unwrap().unwrap(),"morlet-energy-lowrate-v1");
        assert_eq!(Spi::get_one::<String>("SELECT extractor_version FROM morlet_read_interval('lowrate_streams','S2',512,2560)").unwrap().unwrap(),"morlet-energy-lowrate-v1");
        assert_eq!(Spi::get_one::<i64>("SELECT count(*) FROM morlet_search_streams('lowrate_streams',ARRAY(SELECT sin(i::float8/5) FROM generate_series(0,2047) i),100,'HHZ','counts','{}','zscore',10,4096,'morlet-energy-lowrate-v1')").unwrap().unwrap(),10);
    }
    #[pg_test]
    fn reads_span_maximal_chunks_with_bounded_lookup() {
        Spi::run("SELECT morlet_create_stream_collection('public','wide_chunks'); SELECT morlet_start_recording('wide_chunks','A',4096,'x','g','{}',512,32768,'none'); SELECT morlet_append_chunk('wide_chunks','A',0,ARRAY(SELECT i::float8 FROM generate_series(0,32767) i)); SELECT morlet_append_chunk('wide_chunks','A',32768,ARRAY(SELECT i::float8 FROM generate_series(32768,65535) i))").unwrap();
        // The last sample of a maximal chunk is exactly at the lookup bound.
        let tail = Spi::get_one::<Vec<f64>>(
            "SELECT samples FROM morlet_read_interval('wide_chunks','A',32767,32770)",
        )
        .unwrap()
        .unwrap();
        assert_eq!(tail, vec![32767., 32768., 32769.]);
        let whole = Spi::get_one::<Vec<f64>>(
            "SELECT samples FROM morlet_read_interval('wide_chunks','A',1,32769)",
        )
        .unwrap()
        .unwrap();
        assert_eq!(whole.len(), 32768);
        assert_eq!((whole[0], whole[32767]), (1., 32768.));
    }
    #[pg_test(
        error = "invalid chunk extractor: rate 128..200000, window 512..4096, stride 1..32768 required"
    )]
    fn default_v1_still_rejects_seismic_rates() {
        Spi::run("SELECT morlet_create_stream_collection('public','v1_streams'); SELECT morlet_start_recording('v1_streams','S1',100,'HHZ','counts')").unwrap();
    }
    #[pg_test(error = "low-rate Morlet extraction requires a finite sample_rate_hz in [1,128)")]
    fn lowrate_rejects_v1_rates() {
        Spi::run("SELECT morlet_create_stream_collection('public','lowrate_bad'); SELECT morlet_start_recording('lowrate_bad','S1',4096,'x','g','{}',512,256,'zscore','morlet-energy-lowrate-v1')").unwrap();
    }
    #[pg_test]
    fn raw_only_recordings_store_samples_without_segments() {
        Spi::run("SELECT morlet_create_stream_collection('public','raw_only'); SELECT morlet_start_recording('raw_only','slow',10,'T','C','{}',512,256,'zscore','none'); SELECT morlet_start_recording('raw_only','fast',4096,'x','g','{}',512,256,'zscore','none',0.001); SELECT morlet_start_recording('raw_only','indexed',4096,'x','g','{}',512,256,'zscore'); SELECT morlet_append_chunk('raw_only',r,0,ARRAY(SELECT (round(1000*sin(i/7.))/1000)::float8 FROM generate_series(0,4999) i)) FROM unnest(ARRAY['slow','fast','indexed']) r; SELECT morlet_append_chunk('raw_only','fast',5000,ARRAY(SELECT (round(1000*sin(i/7.))/1000)::float8 FROM generate_series(5000,5999) i))").unwrap();
        assert_eq!(
            Spi::get_one::<i64>(
                "SELECT count(*) FROM raw_only_segments WHERE recording_id<>'indexed'"
            )
            .unwrap(),
            Some(0)
        );
        assert_eq!(Spi::get_one::<String>("SELECT received_samples||' '||indexed_segments||' '||extractor_version FROM morlet_stream_status('raw_only','fast')").unwrap().unwrap(), "6000 0 none");
        assert_eq!(Spi::get_one::<bool>("SELECT samples=ARRAY(SELECT (round(1000*sin(i/7.))/1000)::float8 FROM generate_series(100,5899) i) FROM morlet_read_interval('raw_only','fast',100,5900)").unwrap(), Some(true));
        // Feature search sees only recordings that have segments.
        assert_eq!(Spi::get_one::<i64>("SELECT count(DISTINCT recording_id) FROM morlet_search_streams('raw_only',ARRAY(SELECT sin(i/7.) FROM generate_series(0,511) i),4096,'x','g','{}','zscore',100)").unwrap(), Some(1));
    }
    fn contract_fixture() {
        // A and its exact copy D (ties), B with a shifted burst, C noise; 16,384 samples each
        envelope_fixture();
        Spi::run("SELECT morlet_start_recording('env','D',100,'HHZ','counts','{\"g\":\"d\"}',512,256,'zscore','none');
                  SELECT morlet_append_chunk('env','D',0,(SELECT samples FROM morlet_read_interval('env','A',0,16384)))").unwrap();
    }

    #[pg_test]
    fn search_contract_ties_order_by_recording_then_start() {
        contract_fixture();
        Spi::run("SELECT morlet_build_envelopes('env',r,2048,1024) FROM unnest(ARRAY['A','B','C','D']) r").unwrap();
        // D is a bitwise copy of A, so D's windows tie with A's; ties order by recording_id, then start_sample
        let rows = Spi::get_one::<String>("SELECT string_agg(recording_id||':'||start_sample,',' ORDER BY ord) FROM (SELECT *, row_number() OVER () ord FROM morlet_search_envelopes('env',(SELECT samples FROM morlet_read_interval('env','B',8192,10240)),100,'HHZ','counts','{}',4,0.075,false)) x").unwrap().unwrap();
        let hits: Vec<&str> = rows.split(',').collect();
        let mut pairs = 0;
        for (k, h) in hits.iter().enumerate() {
            // the last hit may be an A whose tied D copy falls just beyond top_k
            if let (Some(start), true) = (h.strip_prefix("A:"), k + 1 < hits.len()) {
                assert_eq!(
                    hits.get(k + 1).copied(),
                    Some(format!("D:{start}").as_str()),
                    "tie order: {rows}"
                );
                pairs += 1;
            }
        }
        assert!(pairs > 0, "{rows}");
    }

    #[pg_test]
    fn search_contract_fewer_than_top_k_and_searchable_at_commit() {
        contract_fixture();
        // nothing built yet: no envelopes, so no results (not an error)
        assert_eq!(
            Spi::get_one::<i64>(
                "SELECT count(*) FROM morlet_search_envelope_interval('env','A',2048,4096,'{}',10)"
            )
            .unwrap(),
            Some(0)
        );
        // append and build in one transaction (this test's): searchable immediately
        Spi::run("SELECT morlet_build_envelopes('env','D',2048,1024)").unwrap();
        // only D is eligible (filter) and overlapping windows are suppressed: at most 16384/2048 = 8 hits,
        // fewer than top_k = 20, returned without error
        let n = Spi::get_one::<i64>(r#"SELECT count(*) FROM morlet_search_envelope_interval('env','A',2048,4096,'{"g":"d"}',20)"#).unwrap().unwrap();
        assert!(n > 0 && n <= 8, "{n}");
        assert_eq!(Spi::get_one::<i64>(r#"WITH h AS (SELECT * FROM morlet_search_envelope_interval('env','A',2048,4096,'{"g":"d"}',20))
            SELECT count(*) FROM h a JOIN h b ON a.start_sample<b.start_sample AND b.start_sample<a.end_sample"#).unwrap(), Some(0));
    }

    /// #342: recordings without feature extraction accept rates up to 100 MHz, and time conversion stays exact there.
    #[pg_test]
    fn raw_only_recordings_accept_mhz_rates() {
        Spi::run(
            "SELECT morlet_create_stream_collection('public','mhz');
             SELECT morlet_start_recording('mhz',r,f,'ae','V','{\"start_ns\": 1767225600000000000}',512,256,'zscore','none')
               FROM (VALUES ('a',1000000.0),('b',2500000.0),('c',3125000.0),('d',100000000.0)) v(r,f);
             SELECT morlet_append_chunks_raw('mhz',r,0,morlet_float8_le_bytes(ARRAY(SELECT i::float8 FROM generate_series(1,100000) i)),4096)
               FROM unnest(ARRAY['a','b','c','d']) r;",
        )
        .unwrap();
        // sample k of a recording at rate f starts at k * 1e9 / f ns after its start; at 100 MHz that is 10 ns per sample
        assert_eq!(
            Spi::get_one::<i64>(
                "SELECT sample_count FROM morlet_interval_stats('mhz','d',0,100000)"
            )
            .unwrap(),
            Some(100000)
        );
        assert_eq!(
            Spi::get_one::<i64>("SELECT public.morlet_samples_to_ns(99999, 100000000.0)::bigint")
                .unwrap(),
            Some(999990)
        );
        assert_eq!(
            Spi::get_one::<i64>("SELECT public.morlet_samples_to_ns(5, 3125000.0)::bigint")
                .unwrap(),
            Some(1600)
        );
    }
    #[pg_test(error = "sample_rate_hz must be finite and in (0,100000000]")]
    fn raw_only_recordings_refuse_rates_above_100_mhz() {
        Spi::run("SELECT morlet_create_stream_collection('public','raw_fast'); SELECT morlet_start_recording('raw_fast','A',100000001,'x','g','{}',512,256,'zscore','none')").unwrap();
    }
    #[pg_test(error = "sample_rate_hz must be finite and in (0,100000000]")]
    fn raw_only_recordings_validate_rate() {
        Spi::run("SELECT morlet_create_stream_collection('public','raw_only_bad'); SELECT morlet_start_recording('raw_only_bad','A',0,'x','g','{}',512,256,'zscore','none')").unwrap();
    }
    // Tests that create the shared "env" collection or the vector extension run their DDL one at a
    // time: pgrx runs tests in parallel, and concurrent transactions creating the same catalog
    // objects in different orders deadlocked now and then. Must be each such test's first statement.
    fn serialize_shared_ddl() {
        Spi::run("SELECT pg_advisory_xact_lock(4711)").unwrap();
    }
    fn envelope_fixture() {
        // A: noise with a burst centred at 3000; B: the same burst at 10100 (68 samples later
        // relative to its window) plus other noise; C: noise only.
        Spi::run("SELECT morlet_create_stream_collection('public','env'); SELECT morlet_enable_envelopes('env'); SELECT morlet_start_recording('env',r,100,'HHZ','counts','{}',512,256,'zscore','none') FROM unnest(ARRAY['A','B','C']) r; CREATE TEMP TABLE burst AS SELECT i,round(800*exp(-power((i-300)/40.,2))*sin(i/2.))::float8 AS v FROM generate_series(0,599) i; SELECT morlet_append_chunk('env',r,0,ARRAY(SELECT (round(20*sin(s.i*1.7+off)+((s.i*7919+off*13)%23))+coalesce(b.v,0))::float8 FROM generate_series(0,16383) s(i) LEFT JOIN burst b ON b.i=s.i-at ORDER BY s.i)) FROM (VALUES ('A',2700,1),('B',9800,2),('C',-100000,3)) x(r,at,off)").unwrap();
    }

    fn tenant_fixture() {
        Spi::run(r#"
            SELECT morlet_create_stream_collection('public','ten');
            SELECT morlet_enable_envelopes('ten');
            SELECT morlet_start_recording('ten',r,100,'HHZ','counts',jsonb_build_object('tenant',t),512,256,'zscore','none')
              FROM (VALUES ('a1','a'),('b1','b')) v(r,t);
            SELECT morlet_append_chunk('ten',r,0,ARRAY(SELECT round(100*sin(i/7.0+o))::float8 FROM generate_series(0,8191) i))
              FROM (VALUES ('a1',1),('b1',2)) v(r,o);
            SELECT morlet_build_envelopes('ten',r,2048,1024) FROM unnest(ARRAY['a1','b1']) r;
            CREATE ROLE morlet_tenant_a;
            GRANT USAGE ON SCHEMA public TO morlet_tenant_a;
            ALTER TABLE ten ENABLE ROW LEVEL SECURITY;
            CREATE POLICY own ON ten FOR SELECT TO morlet_tenant_a USING (metadata->>'tenant'='a');
        "#).unwrap();
    }

    #[pg_test]
    fn row_security_covers_companion_tables() {
        tenant_fixture();
        assert_eq!(
            Spi::get_one::<bool>("SELECT morlet_row_security_enabled('ten')").unwrap(),
            Some(false)
        );
        assert_eq!(
            Spi::get_one::<i32>("SELECT morlet_enable_row_security('ten')").unwrap(),
            Some(3)
        ); // chunks, segments, envelopes
        Spi::run("SELECT morlet_enable_context('ten')").unwrap(); // created later: covered automatically
        Spi::run("SELECT morlet_enable_chunk_summaries('ten'); SELECT morlet_build_chunk_summaries('ten',r) FROM unnest(ARRAY['a1','b1']) r").unwrap();
        Spi::run("GRANT SELECT ON ten, ten_chunks, ten_segments, ten_envelopes, ten_ctx, ten_ctx_segments, ten_ctx_values, ten_labels TO morlet_tenant_a").unwrap();
        Spi::run("SET LOCAL ROLE morlet_tenant_a").unwrap();
        for t in [
            "ten",
            "ten_chunks",
            "ten_segments",
            "ten_envelopes",
            "ten_ctx",
            "ten_ctx_segments",
            "ten_labels",
        ] {
            assert_eq!(
                Spi::get_one::<i64>(&format!("SELECT count(*) FROM {t} WHERE recording_id='b1'"))
                    .unwrap(),
                Some(0),
                "{t} leaks the hidden recording"
            );
        }
        // summaries live in the chunk table and follow its policy
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(summary) FROM ten_chunks").unwrap(),
            Some(1)
        );
        assert!(
            Spi::get_one::<i64>("SELECT count(*) FROM ten_envelopes WHERE recording_id='a1'")
                .unwrap()
                .unwrap()
                > 0
        );
        assert_eq!(Spi::get_one::<String>("SELECT string_agg(DISTINCT recording_id,',') FROM morlet_search_envelope_interval('ten','a1',0,2048,'{}',10)").unwrap(), Some("a1".into()));
    }

    /// #438: episodic memory under morlet_enable_row_security. Memory enabled first, then the helper: tenant A sees
    /// none of B's episodes, ledger rows, kept summaries or the administrator's runs, directly or through the API.
    #[pg_test]
    fn row_security_covers_episodic_memory() {
        tenant_fixture();
        Spi::run(r#"
            SELECT morlet_enable_chunk_summaries('ten');
            SELECT morlet_enable_memory('ten');
            SELECT morlet_add_episodes('ten','[{"recording_id":"a1","start_sample":0,"end_sample":8192},
                                               {"recording_id":"b1","start_sample":0,"end_sample":8192}]');
        "#).unwrap();
        let run = Spi::get_one::<i64>("SELECT morlet_start_memory_run('ten','test','1')")
            .unwrap()
            .unwrap();
        Spi::run(&format!("SELECT * FROM morlet_set_level('ten',{run},'[{{\"episode_id\":1,\"level\":3}},{{\"episode_id\":2,\"level\":3}}]')")).unwrap();
        assert!(
            Spi::get_one::<i32>("SELECT morlet_enable_row_security('ten')")
                .unwrap()
                .unwrap()
                >= 7
        );
        Spi::run("GRANT SELECT ON ten, ten_chunks, ten_episodes, ten_ledger, ten_kept_summaries, ten_memory_runs TO morlet_tenant_a; SET LOCAL ROLE morlet_tenant_a").unwrap();
        for t in ["ten_episodes", "ten_ledger", "ten_kept_summaries"] {
            assert_eq!(
                Spi::get_one::<i64>(&format!("SELECT count(*) FROM {t} WHERE recording_id='b1'"))
                    .unwrap(),
                Some(0),
                "{t} leaks the hidden recording"
            );
            assert!(
                Spi::get_one::<i64>(&format!("SELECT count(*) FROM {t} WHERE recording_id='a1'"))
                    .unwrap()
                    .unwrap()
                    > 0,
                "{t} hides the own recording"
            );
        }
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM ten_memory_runs").unwrap(),
            Some(0)
        ); // the administrator's run
        assert_eq!(
            Spi::get_one::<i64>("SELECT sum(episodes)::bigint FROM morlet_memory_status('ten')")
                .unwrap(),
            Some(1)
        );
    }
    /// #438: the helper first, memory later: the new tables follow at once; a tenant runs its own maintenance and sees
    /// its own run, and cannot start a run in another role's name.
    #[pg_test]
    fn row_security_applies_to_memory_enabled_later() {
        tenant_fixture();
        Spi::run(r#"
            CREATE POLICY own_write ON ten FOR UPDATE TO morlet_tenant_a USING (metadata->>'tenant'='a');
            SELECT morlet_enable_chunk_summaries('ten');
            SELECT morlet_enable_row_security('ten');
            SELECT morlet_enable_memory('ten');
            GRANT SELECT, INSERT, UPDATE, DELETE ON ten_episodes, ten_ledger, ten_kept_summaries, ten_memory_runs, ten_chunks, ten_envelopes, ten_segments TO morlet_tenant_a;
            GRANT SELECT, UPDATE ON ten TO morlet_tenant_a;
            SET LOCAL ROLE morlet_tenant_a;
        "#).unwrap();
        assert!(Spi::get_one::<bool>("SELECT bool_and(relrowsecurity) FROM pg_class WHERE relname IN ('ten_episodes','ten_ledger','ten_kept_summaries','ten_memory_runs')").unwrap().unwrap());
        Spi::run(r#"SELECT morlet_add_episodes('ten','[{"recording_id":"a1","start_sample":0,"end_sample":4096}]')"#).unwrap();
        let run = Spi::get_one::<i64>("SELECT morlet_start_memory_run('ten','tenant','1')")
            .unwrap()
            .unwrap();
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM ten_memory_runs").unwrap(),
            Some(1)
        );
        Spi::run(&format!(
            "SELECT * FROM morlet_set_level('ten',{run},'[{{\"episode_id\":1,\"level\":1}}]')"
        ))
        .unwrap();
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM ten_ledger WHERE recording_id='a1'").unwrap(),
            Some(1)
        );
    }
    #[pg_test(error = "new row violates row-level security policy for table \"ten_episodes\"")]
    fn row_security_refuses_episodes_on_hidden_recordings() {
        tenant_fixture();
        Spi::run(
            r#"
            SELECT morlet_enable_memory('ten');
            SELECT morlet_enable_row_security('ten');
            GRANT SELECT ON ten TO morlet_tenant_a;
            GRANT SELECT, INSERT ON ten_episodes TO morlet_tenant_a;
            SET LOCAL ROLE morlet_tenant_a;
            INSERT INTO ten_episodes(recording_id,start_sample,end_sample) VALUES ('b1',0,4096);
        "#,
        )
        .unwrap();
    }
    #[pg_test(error = "new row violates row-level security policy for table \"ten_envelopes\"")]
    fn row_security_rejects_writes_for_hidden_recordings() {
        tenant_fixture();
        Spi::run("SELECT morlet_enable_row_security('ten'); GRANT SELECT, INSERT ON ten, ten_envelopes TO morlet_tenant_a; SET LOCAL ROLE morlet_tenant_a").unwrap();
        Spi::run("INSERT INTO ten_envelopes SELECT 'b1',2048,99999,envelope FROM ten_envelopes WHERE recording_id='a1' LIMIT 1").unwrap();
    }

    #[pg_test]
    fn probe_search_applies_time_filters_in_the_index_scan() {
        serialize_shared_ddl();
        if !pgvector_available() {
            return; // pgvector is optional; CI's pgvector job runs this
        }
        Spi::run(r#"
            CREATE EXTENSION IF NOT EXISTS vector;
            SELECT morlet_create_stream_collection('public','tprobe');
            SELECT morlet_enable_envelopes('tprobe');
            SELECT morlet_start_recording('tprobe',r,100,'z','counts',jsonb_build_object('start',t),512,256,'none','none')
              FROM (VALUES ('d1','2026-03-01T00:00:00Z'),('d2','2026-03-02T00:00:00Z')) v(r,t);
            SELECT morlet_append_chunk('tprobe',r,k*4096,ARRAY(SELECT round(100*sin(i/9.0+o))::float8
              FROM generate_series(k*4096,k*4096+4095) i)) FROM (VALUES ('d1',0),('d2',1)) v(r,o), generate_series(0,3) k
              ORDER BY r,k;
            SELECT morlet_build_envelopes('tprobe',r,512,256) FROM unnest(ARRAY['d1','d2']) r;
            SELECT morlet_enable_envelope_probes('tprobe',512);
        "#).unwrap();
        // exact_threshold 0 forces the index path
        assert_eq!(Spi::get_one::<bool>("SELECT bool_and(recording_id='d1' OR end_sample<=2048) FROM
            morlet_search_envelope_probes('tprobe','d2',2048,2560,'{}',10,0.075,true,false,50,5,0,before_only=>true)").unwrap(), Some(true));
        assert_eq!(Spi::get_one::<i64>("SELECT count(*) FROM morlet_search_envelope_probes('tprobe','d2',2048,2560,'{}',10,
            0.075,true,false,50,5,0,before_only=>true)").unwrap(), Some(10));
        assert_eq!(Spi::get_one::<bool>("SELECT bool_and(recording_id='d1' AND start_sample>=5000 AND end_sample<=9000) FROM
            morlet_search_envelope_probes('tprobe','d2',2048,2560,'{}',10,0.075,true,false,50,5,0,
            '2026-03-01T00:00:50Z','2026-03-01T00:01:30Z')").unwrap(), Some(true));
    }

    #[pg_test]
    fn row_security_covers_probe_tables() {
        serialize_shared_ddl();
        if !pgvector_available() {
            return; // pgvector is optional; CI's pgvector job runs this
        }
        Spi::run(r#"
            CREATE EXTENSION IF NOT EXISTS vector;
            SELECT morlet_create_stream_collection('public','tenp');
            SELECT morlet_enable_envelopes('tenp');
            SELECT morlet_start_recording('tenp',r,100,'HHZ','counts',jsonb_build_object('tenant',t),512,256,'zscore','none')
              FROM (VALUES ('a1','a'),('b1','b')) v(r,t);
            SELECT morlet_append_chunk('tenp',r,0,ARRAY(SELECT round(100*sin(i/7.0+o))::float8 FROM generate_series(0,8191) i))
              FROM (VALUES ('a1',1),('b1',2)) v(r,o);
            SELECT morlet_build_envelopes('tenp',r,2048,1024) FROM unnest(ARRAY['a1','b1']) r;
            CREATE ROLE morlet_tenant_p;
            GRANT USAGE ON SCHEMA public TO morlet_tenant_p;
            ALTER TABLE tenp ENABLE ROW LEVEL SECURITY;
            CREATE POLICY own ON tenp FOR SELECT TO morlet_tenant_p USING (metadata->>'tenant'='a');
            SELECT morlet_enable_row_security('tenp');
            SELECT morlet_enable_envelope_probes('tenp',2048);
            GRANT SELECT ON tenp, tenp_chunks, tenp_envelopes, tenp_probes_2048 TO morlet_tenant_p;
            SET LOCAL ROLE morlet_tenant_p;
        "#).unwrap();
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM tenp_probes_2048 WHERE recording_id='b1'")
                .unwrap(),
            Some(0)
        );
        assert_eq!(Spi::get_one::<String>("SELECT string_agg(DISTINCT recording_id,',') FROM morlet_search_envelope_probes('tenp','a1',0,2048,'{}',10,0.075,true,true,50,5,0)").unwrap(), Some("a1".into()));
    }

    #[pg_test]
    fn row_security_matches_only_its_own_probe_tables() {
        // '_' in a collection name must not act as a pattern wildcard: enabling row security on
        // line_1 must leave line11's probe table alone.
        Spi::run(
            r#"
            SELECT morlet_create_stream_collection('public','line_1');
            SELECT morlet_create_stream_collection('public','line11');
            CREATE TABLE line11_probes_4096 (recording_id text);
            CREATE TABLE line_1_probes_notes (recording_id text);
            SELECT morlet_enable_row_security('line_1');
        "#,
        )
        .unwrap();
        assert_eq!(
            Spi::get_one::<bool>(
                "SELECT relrowsecurity FROM pg_class WHERE relname='line11_probes_4096'"
            )
            .unwrap(),
            Some(false)
        );
        assert_eq!(
            Spi::get_one::<bool>(
                "SELECT relrowsecurity FROM pg_class WHERE relname='line_1_probes_notes'"
            )
            .unwrap(),
            Some(false)
        );
        assert_eq!(
            Spi::get_one::<bool>(
                "SELECT relrowsecurity FROM pg_class WHERE relname='line_1_chunks'"
            )
            .unwrap(),
            Some(true)
        );
    }

    #[pg_test]
    fn collection_status_reports_progress_and_backlog() {
        serialize_shared_ddl();
        envelope_fixture(); // 3 recordings x 16,384 samples
        let row = |q: &str| {
            Spi::get_one::<String>(&format!(
                "SELECT {q}::text FROM morlet_collection_status('env') LIMIT 1"
            ))
            .unwrap()
        };
        // nothing built: one row, everything unbuilt
        assert_eq!(row("(window_size, recordings, raw_samples, envelopes, recordings_without_envelopes, unbuilt_samples)"), Some("(,3,49152,0,3,49152)".into()));
        // three windows of 2048 at stride 1024 per recording: last window ends at 4096
        Spi::run(
            "SELECT morlet_build_envelopes('env',r,2048,1024,3) FROM unnest(ARRAY['A','B','C']) r",
        )
        .unwrap();
        assert_eq!(
            row("(window_size, envelopes, recordings_without_envelopes, unbuilt_samples)"),
            Some("(2048,9,0,36864)".into())
        );
        Spi::run(
            "SELECT morlet_build_envelopes('env',r,2048,1024) FROM unnest(ARRAY['A','B','C']) r",
        )
        .unwrap();
        assert_eq!(
            row("(envelopes, unbuilt_samples, probe_rows, row_security)"),
            Some("(45,0,,f)".into())
        );
        assert!(Spi::get_one::<bool>(
            "SELECT chunk_bytes > 0 AND envelope_bytes > 0 FROM morlet_collection_status('env')"
        )
        .unwrap()
        .unwrap());
        if pgvector_available() {
            Spi::run("CREATE EXTENSION IF NOT EXISTS vector; SELECT morlet_enable_envelope_probes('env',2048)").unwrap();
            assert_eq!(
                row("(probe_rows, probe_backlog, probe_index_bytes > 0)"),
                Some("(45,0,t)".into())
            );
        }
    }

    #[pg_test]
    fn recording_end_column_follows_the_checkpoint() {
        // #698: end_sample is the checkpoint's end as a stored generated column; the functions that scan a
        // collection read it, and answer the same from the checkpoint when a collection lacks it.
        serialize_shared_ddl();
        envelope_fixture(); // 3 recordings x 16,384 samples
        Spi::run(
            "SELECT morlet_build_envelopes('env',r,2048,1024,3) FROM unnest(ARRAY['A','B','C']) r",
        )
        .unwrap();
        let same = || {
            Spi::get_one::<bool>(
                "SELECT bool_and(end_sample IS NOT DISTINCT FROM (checkpoint->>'end')::bigint) FROM env",
            )
            .unwrap()
            .unwrap()
        };
        assert!(same());
        let answers = || {
            Spi::get_one::<String>(
                "SELECT concat_ws(' | ',
                   (SELECT string_agg(row(x.window_size,x.recordings,x.raw_samples,x.envelopes,
                        x.recordings_without_envelopes,x.unbuilt_samples)::text,',' ORDER BY x.window_size)
                      FROM morlet_collection_status('env') x),
                   (SELECT string_agg(row(x.recordings,x.samples,x.original_float64_bytes)::text,',')
                      FROM morlet_collection_storage('env') x),
                   (SELECT string_agg(x::text,',' ORDER BY x::text) FROM morlet_coverage('env') x),
                   (SELECT string_agg(x::text,',' ORDER BY x::text)
                      FROM morlet_latest_per_stream('env',NULL,1) x))",
            )
            .unwrap()
            .unwrap()
        };
        let with_column = answers();
        assert!(with_column.contains("49152"), "{with_column}");
        // without the column (a collection restored from an older dump): the same answers, from the checkpoint
        Spi::run("ALTER TABLE env DROP COLUMN end_sample").unwrap();
        assert_eq!(
            Spi::get_one::<String>("SELECT morlet_recording_end_sql('env','r.')").unwrap(),
            Some("(r.checkpoint->>'end')::bigint".into())
        );
        assert_eq!(answers(), with_column);
        assert_eq!(
            Spi::get_one::<bool>("SELECT morlet_add_recording_end('env')").unwrap(),
            Some(true)
        );
        assert_eq!(
            Spi::get_one::<bool>("SELECT morlet_add_recording_end('env')").unwrap(),
            Some(false)
        );
        assert_eq!(
            Spi::get_one::<String>("SELECT morlet_recording_end_sql('env','r.')").unwrap(),
            Some("r.end_sample".into())
        );
        assert!(same());
        assert_eq!(answers(), with_column);
        // it follows every checkpoint write, including appends
        Spi::run("SELECT morlet_append_chunk('env','A',16384,array_fill(0.5::float8,ARRAY[512]))")
            .unwrap();
        assert!(same());
        assert_eq!(
            Spi::get_one::<i64>("SELECT end_sample FROM env WHERE recording_id='A'").unwrap(),
            Some(16896)
        );
        // the appended samples count from here on
        let with_column = answers();
        // a role that may read the checkpoint but not end_sample (column privileges) gets the checkpoint
        Spi::run(
            "CREATE ROLE morlet_698_reader; GRANT SELECT (recording_id,checkpoint) ON env TO morlet_698_reader;
             SET ROLE morlet_698_reader",
        )
        .unwrap();
        assert_eq!(
            Spi::get_one::<String>("SELECT morlet_recording_end_sql('env','')").unwrap(),
            Some("(checkpoint->>'end')::bigint".into())
        );
        Spi::run(
            "RESET ROLE; REVOKE ALL ON env FROM morlet_698_reader; DROP ROLE morlet_698_reader",
        )
        .unwrap();
        // a column of that name that is not exactly the generated end is refused, and never read: a plain column,
        // a generated one with another expression, and one of another type
        for other in [
            "bigint",
            "bigint GENERATED ALWAYS AS (0) STORED",
            "integer GENERATED ALWAYS AS ((checkpoint->>'end')::integer) STORED",
        ] {
            Spi::run(&format!(
                "ALTER TABLE env DROP COLUMN end_sample; ALTER TABLE env ADD COLUMN end_sample {other}"
            ))
            .unwrap();
            assert_eq!(
                Spi::get_one::<String>("SELECT morlet_recording_end_sql('env','')").unwrap(),
                Some("(checkpoint->>'end')::bigint".into()),
                "{other}"
            );
            assert_eq!(answers(), with_column, "{other}");
            Spi::run(
                "DO $$ BEGIN
                   PERFORM morlet_add_recording_end('env');
                   RAISE EXCEPTION 'a foreign end_sample column was accepted';
                 EXCEPTION WHEN raise_exception THEN
                   IF SQLERRM NOT LIKE '%not the generated recording end%' THEN RAISE; END IF;
                 END $$",
            )
            .unwrap();
        }
    }

    #[pg_test]
    fn envelope_functions_match_the_core_definition() {
        assert_eq!(
            Spi::get_one::<String>("SELECT morlet_envelope_version()")
                .unwrap()
                .unwrap(),
            "xc-envelope-f16-v1"
        );
        assert_eq!(Spi::get_one::<i32>("SELECT cardinality(morlet_envelope(ARRAY(SELECT sin(i/5.)*i FROM generate_series(0,4095) i)))").unwrap(), Some(410));
        assert_eq!(Spi::get_one::<i32>("SELECT octet_length(morlet_envelope_encode(ARRAY(SELECT sin(i/5.)*i FROM generate_series(0,4095) i)))").unwrap(), Some(821));
        assert_eq!(Spi::get_one::<bool>("WITH x AS (SELECT ARRAY(SELECT sin(i/5.)*i FROM generate_series(0,2047) i) s) SELECT morlet_envelope_distance(morlet_envelope(s),morlet_envelope_encode(s),20)<1e-3 FROM x").unwrap(), Some(true));
    }

    fn pgvector_available() -> bool {
        Spi::get_one::<bool>(
            "SELECT EXISTS(SELECT 1 FROM pg_available_extensions WHERE name='vector')",
        )
        .unwrap()
        .unwrap()
    }

    #[pg_test]
    fn envelope_probe_is_the_lag_term() {
        // inner product of the probe with a stored envelope = n * (1 - distance) at its best lag
        assert_eq!(Spi::get_one::<bool>("WITH x AS (SELECT morlet_envelope(ARRAY(SELECT sin(i/5.)*i FROM generate_series(0,4095) i)) q, morlet_envelope_encode(ARRAY(SELECT cos(i/7.)*(i%300) FROM generate_series(0,4095) i)) g), s AS (SELECT max((SELECT sum(a*b) FROM unnest(morlet_envelope_probe(q,l),morlet_envelope_decode(g)) t(a,b))) m FROM x, generate_series(-30,30) l) SELECT abs(1-(SELECT m FROM s)/410-(SELECT morlet_envelope_distance(q,g,30) FROM x))<1e-9").unwrap(), Some(true));
        assert_eq!(
            Spi::get_one::<String>(
                "SELECT morlet_envelope_probe(ARRAY[1,2,3,4]::float8[],-1)::text"
            )
            .unwrap()
            .unwrap(),
            "{0,1,2,3}"
        );
        assert_eq!(
            Spi::get_one::<String>(
                "SELECT morlet_envelope_probe(ARRAY[1,2,3,4]::float8[],2)::text"
            )
            .unwrap()
            .unwrap(),
            "{3,4,0,0}"
        );
    }

    #[pg_test]
    fn probe_search_routes_and_respects_filters() {
        serialize_shared_ddl();
        if !pgvector_available() {
            return; // pgvector is optional; CI's pgvector job runs this
        }
        Spi::run("CREATE EXTENSION IF NOT EXISTS vector").unwrap();
        envelope_fixture();
        Spi::run(
            "SELECT morlet_build_envelopes('env',r,2048,1024) FROM unnest(ARRAY['A','B','C']) r",
        )
        .unwrap();
        Spi::run("SELECT morlet_enable_envelope_probes('env',2048)").unwrap();
        Spi::run(r#"UPDATE env SET metadata='{"site":"north"}' WHERE recording_id='B'"#).unwrap();
        let routed = |filter: &str, threshold: i32| {
            format!("SELECT string_agg(recording_id||':'||start_sample||':'||distance,',' ORDER BY distance,recording_id,start_sample) FROM morlet_search_envelope_probes('env','A',2048,4096,'{filter}',10,0.075,true,true,100,5,{threshold})")
        };
        let exact = |filter: &str| {
            format!("SELECT string_agg(recording_id||':'||start_sample||':'||distance,',' ORDER BY distance,recording_id,start_sample) FROM morlet_search_envelope_interval('env','A',2048,4096,'{filter}',10)")
        };
        for filter in ["{}", r#"{"site":"north"}"#] {
            let reference = Spi::get_one::<String>(&exact(filter)).unwrap();
            // routed to exact search (default threshold) and forced onto filter-aware probes (threshold 0)
            assert_eq!(
                Spi::get_one::<String>(&routed(filter, 5000)).unwrap(),
                reference
            );
            assert_eq!(
                Spi::get_one::<String>(&routed(filter, 0)).unwrap(),
                reference
            );
        }
        // filtered probes never return windows outside the filter
        assert_eq!(Spi::get_one::<i64>(r#"SELECT count(*) FROM morlet_search_envelope_probes('env','A',2048,4096,'{"site":"north"}',10,0.075,true,true,100,5,0) WHERE recording_id<>'B'"#).unwrap(), Some(0));
        // session settings are restored
        assert_eq!(
            Spi::get_one::<String>("SELECT current_setting('hnsw.iterative_scan')")
                .unwrap()
                .unwrap(),
            "off"
        );
        assert_eq!(
            Spi::get_one::<String>("SELECT current_setting('hnsw.ef_search')")
                .unwrap()
                .unwrap(),
            "40"
        );
    }

    // #717: the index filters after its scan, so a selective filter makes each probe walk far; such
    // filters go to the exact search even above exact_threshold. With per_probe 1 the probe path (3 probes
    // at 512-sample windows) returns at most 3 windows, which tells the two paths apart. Covers the three
    // routing counts: metadata filter, time bounds and whole-recording exclusions.
    #[pg_test]
    fn probe_search_routes_selective_filters_to_exact_search() {
        serialize_shared_ddl();
        if !pgvector_available() {
            return; // pgvector is optional; CI's pgvector job runs this
        }
        Spi::run(r#"
            CREATE EXTENSION IF NOT EXISTS vector;
            SELECT morlet_create_stream_collection('public','rprobe');
            SELECT morlet_enable_envelopes('rprobe');
            SELECT morlet_start_recording('rprobe','p'||k,100,'z','counts',jsonb_build_object('pick',k=2,
              'start','2026-03-01T00:00:00Z'::timestamptz+make_interval(days=>k)),512,256,'none','none')
              FROM generate_series(1,20) k;
            SELECT morlet_append_chunk('rprobe','p'||k,c*8192,ARRAY(SELECT round(100*sin(i/(7.0+k))+20*sin(i/3.1))::float8
              FROM generate_series(c*8192,c*8192+8191) i)) FROM generate_series(1,20) k, generate_series(0,1) c ORDER BY k,c;
            SELECT morlet_build_envelopes('rprobe','p'||k,512,256) FROM generate_series(1,20) k;
            SELECT morlet_enable_envelope_probes('rprobe',512);
        "#).unwrap();
        // 1,260 windows, 63 per recording. The bound is sqrt(3*3*100*1260) = 1,064 (ef_search 100):
        // 63 or 126 eligible windows go to the exact search, all 1,260 stay on the probes.
        let count = |args: &str, threshold: i32| {
            Spi::get_one::<i64>(&format!(
                "SELECT count(*) FROM morlet_probe_search('rprobe','p1',512,1024,{}",
                args.replace("{t}", &threshold.to_string())
            ))
            .unwrap()
            .unwrap()
        };
        let all = "'{}',10,0.075,true,true,1,5,{t})";
        let pick = r#"'{"pick":true}',10,0.075,true,true,1,5,{t})"#;
        let day2 = "'{}',10,0.075,true,true,1,5,{t},'2026-03-03T00:00:00Z','2026-03-03T01:00:00Z') WHERE recording_id='p2'";
        let excl = "'{}',10,0.075,true,true,1,5,{t},NULL,NULL,false,1000000,ARRAY(SELECT 'p'||k FROM generate_series(3,20) k),
            array_fill(0::bigint,ARRAY[18]),array_fill(9223372036854775807::bigint,ARRAY[18])) WHERE recording_id IN ('p1','p2')";
        for args in [all, pick, day2, excl] {
            assert!(
                count(args, 0) <= 3,
                "exact_threshold 0 forces the probe path: {args}"
            );
        }
        assert!(count(all, 1) <= 3, "a broad filter stays on the probe path");
        for args in [pick, day2, excl] {
            assert_eq!(
                count(args, 1),
                10,
                "a selective filter goes to the exact search: {args}"
            );
        }
        let rows = |f: &str| {
            format!("SELECT string_agg(recording_id||':'||start_sample||':'||distance,',' ORDER BY distance,recording_id,start_sample) FROM {f}")
        };
        assert_eq!(
            Spi::get_one::<String>(&rows(r#"morlet_search_envelope_probes('rprobe','p1',512,1024,'{"pick":true}',10,0.075,true,true,1,5,1)"#)).unwrap(),
            Spi::get_one::<String>(&rows(r#"morlet_search_envelope_interval('rprobe','p1',512,1024,'{"pick":true}',10)"#)).unwrap()
        );
    }

    // Runs with and without pgvector installed: the vector extension is never created in this
    // database outside a test's own (rolled back) transaction.
    #[pg_test(error = "probe search needs the pgvector extension (CREATE EXTENSION vector)")]
    fn probe_search_requires_the_vector_extension() {
        serialize_shared_ddl();
        envelope_fixture();
        Spi::run(
            "SELECT morlet_build_envelopes('env',r,2048,1024) FROM unnest(ARRAY['A','B','C']) r",
        )
        .unwrap();
        Spi::run("SELECT morlet_enable_envelope_probes('env',2048)").unwrap();
    }

    #[pg_test(
        error = "probe search is not enabled for window_size 2048 (morlet_enable_envelope_probes)"
    )]
    fn probe_search_requires_enabling() {
        serialize_shared_ddl();
        envelope_fixture();
        Spi::run(
            "SELECT morlet_build_envelopes('env',r,2048,1024) FROM unnest(ARRAY['A','B','C']) r",
        )
        .unwrap();
        Spi::run("SELECT * FROM morlet_search_envelope_probes('env','A',2048,4096)").unwrap();
    }

    #[pg_test]
    fn search_similar_is_exact_search_without_probes() {
        serialize_shared_ddl();
        envelope_fixture();
        Spi::run(
            "SELECT morlet_build_envelopes('env',r,2048,1024) FROM unnest(ARRAY['A','B','C']) r",
        )
        .unwrap();
        let list = |f: &str| {
            format!("SELECT string_agg(recording_id||':'||start_sample||':'||distance,',' ORDER BY distance,recording_id,start_sample) FROM {f}('env','A',2048,4096,'{{}}',10)")
        };
        assert_eq!(
            Spi::get_one::<String>(&list("morlet_search_similar")).unwrap(),
            Spi::get_one::<String>(&list("morlet_search_envelope_interval")).unwrap()
        );
        // the exhaustive default allows a million eligible windows (was 4096)
        for f in [
            "morlet_search_envelope_interval",
            "morlet_search_envelopes",
            "morlet_search_similar",
        ] {
            assert!(Spi::get_one::<String>(&format!(
                "SELECT pg_get_function_arguments('{f}'::regproc)"
            ))
            .unwrap()
            .unwrap()
            .contains("max_candidates integer DEFAULT 1000000"));
        }
    }

    // Cyclic production (#384): R1 makes part P1 then P2, the same burst in each cycle; R2 is a second channel of
    // part P1; R3 makes part P3. The query is R1's first cycle.
    fn cyclic_fixture() {
        Spi::run("SELECT morlet_create_stream_collection('public','cyc'); SELECT morlet_enable_envelopes('cyc'); SELECT morlet_enable_context('cyc'); SELECT morlet_start_recording('cyc',r,100,'HHZ','counts','{}',512,256,'zscore','none') FROM unnest(ARRAY['R1','R2','R3']) r; CREATE TEMP TABLE cburst AS SELECT i,round(800*exp(-power((i-300)/40.,2))*sin(i/2.))::float8 AS v FROM generate_series(0,599) i; SELECT morlet_append_chunk('cyc',x.r,0,ARRAY(SELECT (round(20*sin(s.i*1.7+x.off)+((s.i*7919+x.off*13)%23))+coalesce(b.v,0)+coalesce(b2.v,0))::float8 FROM generate_series(0,16383) s(i) LEFT JOIN cburst b ON b.i=s.i-x.at LEFT JOIN cburst b2 ON b2.i=s.i-x.at2 ORDER BY s.i)) FROM (VALUES ('R1',1500,9700,1),('R2',5000,-100000,2),('R3',12000,-100000,3)) x(r,at,at2,off)").unwrap();
        for (rid, parts) in [
            ("R1", vec![("P1", 0, 8192), ("P2", 8192, 16384)]),
            ("R2", vec![("P1", 0, 16384)]),
            ("R3", vec![("P3", 0, 16384)]),
        ] {
            let rows: Vec<String> = parts
                .iter()
                .flat_map(|(p, a, b)| {
                    [
                        format!(r#"{{"recording_id":"{rid}","key":"phase","value":"cut","start_sample":{a},"end_sample":{b}}}"#),
                        format!(r#"{{"recording_id":"{rid}","key":"part","value":"{p}","start_sample":{a},"end_sample":{b}}}"#),
                    ]
                })
                .collect();
            Spi::run(&format!(
                "SELECT morlet_add_context('cyc','b-{rid}','[{}]')",
                rows.join(",")
            ))
            .unwrap();
            Spi::run(&format!(
                "SELECT morlet_build_context_segments('cyc','{rid}',ARRAY['phase'],ARRAY['part'])"
            ))
            .unwrap();
            Spi::run(&format!(
                "SELECT morlet_build_envelopes('cyc','{rid}',2048,1024)"
            ))
            .unwrap();
        }
    }

    #[pg_test]
    fn search_similar_excluding_recording_and_occurrence() {
        serialize_shared_ddl();
        cyclic_fixture();
        let hits = |exclude: &str| {
            Spi::get_one::<String>(&format!("SELECT string_agg(recording_id||':'||start_sample||':'||distance,',' ORDER BY rank) FROM morlet_search_similar_excluding('cyc','R1',1024,3072,'{exclude}',top_k=>20,suppress_overlaps=>false)")).unwrap().unwrap_or_default()
        };
        let starts = |exclude: &str| -> Vec<(String, i64)> {
            hits(exclude)
                .split(',')
                .filter(|h| !h.is_empty())
                .map(|h| {
                    let f: Vec<&str> = h.split(':').collect();
                    (f[0].to_string(), f[1].parse().unwrap())
                })
                .collect()
        };
        // 'window' is morlet_search_similar_evidence
        assert_eq!(
            hits("window"),
            Spi::get_one::<String>("SELECT string_agg(recording_id||':'||start_sample||':'||distance,',' ORDER BY rank) FROM morlet_search_similar_evidence('cyc','R1',1024,3072,top_k=>20,suppress_overlaps=>false)").unwrap().unwrap()
        );
        let window = starts("window");
        // with the source window only excluded, the best match is the same cut of R1's next cycle (P2)
        assert_eq!(window[0].0, "R1");
        assert!(window[0].1 >= 8192, "{window:?}");
        assert!(!window
            .iter()
            .any(|(r, s)| r == "R1" && *s < 3072 && *s + 2048 > 1024));
        // 'none' returns the query window itself first
        assert_eq!(starts("none")[0], ("R1".to_string(), 1024));
        // 'recording': nothing of R1
        let rec = starts("recording");
        assert_eq!(rec.len(), 20);
        assert!(rec.iter().all(|(r, _)| r != "R1"), "{rec:?}");
        // 'occurrence': nothing of part P1 (R1 before 8192, all of R2), but R1's P2 and R3
        let occ = starts("occurrence");
        assert!(
            occ.iter()
                .all(|(r, s)| r == "R3" || (r == "R1" && *s >= 8192)),
            "{occ:?}"
        );
        assert!(occ.iter().any(|(r, _)| r == "R1") && occ.iter().any(|(r, _)| r == "R3"));
        // each mode equals the window list without the excluded windows (exact search, same order)
        let all = starts("none");
        for (mode, keep) in [
            (
                "recording",
                Box::new(|r: &str, _s: i64| r != "R1") as Box<dyn Fn(&str, i64) -> bool>,
            ),
            (
                "occurrence",
                Box::new(|r: &str, s: i64| r == "R3" || (r == "R1" && s >= 8192)),
            ),
        ] {
            let want: Vec<(String, i64)> =
                all.iter().filter(|(r, s)| keep(r, *s)).cloned().collect();
            let got = starts(mode);
            assert_eq!(
                &got[..want.len().min(got.len())],
                &want[..want.len().min(got.len())],
                "{mode}"
            );
        }
    }

    #[pg_test]
    fn search_similar_excluding_leaves_excluded_windows_out_of_the_budget() {
        // review of #469: windows of an excluded recording were still counted against max_candidates on the exact
        // path, so a long source recording could make an excluding search fail. 15 windows per recording here.
        serialize_shared_ddl();
        cyclic_fixture();
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM morlet_search_similar_excluding('cyc','R1',1024,3072,'recording',max_candidates=>30,top_k=>5)").unwrap(),
            Some(5)
        );
        for screen in ["on", "off"] {
            Spi::run(&format!("SET LOCAL morlet.exact_screen = {screen}")).unwrap();
            assert_eq!(
                Spi::get_one::<i64>("SELECT count(*) FROM morlet_search_similar_excluding('cyc','R1',1024,3072,'occurrence',max_candidates=>30,top_k=>5)").unwrap(),
                Some(5),
                "screen {screen}"
            );
        }
    }

    #[pg_test(error = "exclude must be 'window', 'occurrence', 'recording' or 'none', not part")]
    fn search_similar_excluding_rejects_unknown_modes() {
        serialize_shared_ddl();
        cyclic_fixture();
        Spi::run("SELECT * FROM morlet_search_similar_excluding('cyc','R1',1024,3072,'part')")
            .unwrap();
    }

    #[pg_test(
        error = "no current context segment with an occurrence overlaps the query interval of recording A"
    )]
    fn search_similar_excluding_occurrence_needs_segments() {
        serialize_shared_ddl();
        envelope_fixture();
        Spi::run("SELECT morlet_enable_context('env'); SELECT morlet_build_envelopes('env',r,2048,1024) FROM unnest(ARRAY['A','B','C']) r").unwrap();
        Spi::run("SELECT * FROM morlet_search_similar_excluding('env','A',2048,4096,'occurrence')")
            .unwrap();
    }

    #[pg_test]
    fn probe_search_applies_excluded_ranges() {
        serialize_shared_ddl();
        if !pgvector_available() {
            return; // pgvector is optional; CI's pgvector job runs this
        }
        Spi::run("CREATE EXTENSION IF NOT EXISTS vector").unwrap();
        cyclic_fixture();
        Spi::run("SELECT morlet_enable_envelope_probes('cyc',2048)").unwrap();
        for mode in ["recording", "occurrence"] {
            let x = format!(
                "(SELECT x FROM morlet_search_exclusions('cyc','R1',1024,3072,'{mode}') x)"
            );
            // forced onto the probes (threshold 0) and routed to exact search: the same hits
            let probes = Spi::get_one::<String>(&format!("SELECT string_agg(h.recording_id||':'||h.start_sample,',' ORDER BY h.distance,h.recording_id,h.start_sample) FROM {x} e, morlet_probe_search('cyc','R1',1024,3072,'{{}}',5,0.075,(e.x).exclude_source,true,100,5,0,exclude_ids=>(e.x).ids,exclude_starts=>(e.x).starts,exclude_ends=>(e.x).ends) h")).unwrap();
            let exact = Spi::get_one::<String>(&format!("SELECT string_agg(h.recording_id||':'||h.start_sample,',' ORDER BY h.distance,h.recording_id,h.start_sample) FROM {x} e, morlet_probe_search('cyc','R1',1024,3072,'{{}}',5,0.075,(e.x).exclude_source,true,100,5,5000,exclude_ids=>(e.x).ids,exclude_starts=>(e.x).starts,exclude_ends=>(e.x).ends) h")).unwrap();
            assert_eq!(probes, exact, "{mode}");
            for h in probes.unwrap().split(',') {
                let f: Vec<&str> = h.split(':').collect();
                let start: i64 = f[1].parse().unwrap();
                let excluded = match mode {
                    "recording" => f[0] == "R1",
                    _ => f[0] == "R2" || (f[0] == "R1" && start < 8192),
                };
                assert!(!excluded, "{mode}: {h}");
            }
        }
    }

    #[pg_test]
    fn search_similar_uses_probes_when_enabled() {
        serialize_shared_ddl();
        if !pgvector_available() {
            return; // pgvector is optional; CI's pgvector job runs this
        }
        Spi::run("CREATE EXTENSION IF NOT EXISTS vector").unwrap();
        envelope_fixture();
        Spi::run(
            "SELECT morlet_build_envelopes('env',r,2048,1024) FROM unnest(ARRAY['A','B','C']) r",
        )
        .unwrap();
        Spi::run("SELECT morlet_enable_envelope_probes('env',2048)").unwrap();
        let list = |f: &str| {
            format!("SELECT string_agg(recording_id||':'||start_sample||':'||distance,',' ORDER BY distance,recording_id,start_sample) FROM {f}('env','A',2048,4096,'{{}}',10)")
        };
        assert_eq!(
            Spi::get_one::<String>(&list("morlet_search_similar")).unwrap(),
            Spi::get_one::<String>(&list("morlet_search_envelope_probes")).unwrap()
        );
    }

    #[pg_test]
    fn probe_search_is_maintained_and_exact_on_small_galleries() {
        serialize_shared_ddl();
        if !pgvector_available() {
            return; // pgvector is optional; CI's pgvector job runs this
        }
        Spi::run("CREATE EXTENSION IF NOT EXISTS vector").unwrap();
        envelope_fixture();
        Spi::run(
            "SELECT morlet_build_envelopes('env',r,2048,1024,3) FROM unnest(ARRAY['A','B','C']) r",
        )
        .unwrap();
        assert_eq!(
            Spi::get_one::<String>("SELECT morlet_enable_envelope_probes('env',2048)::text")
                .unwrap()
                .unwrap(),
            "env_probes_2048"
        );
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM env_probes_2048").unwrap(),
            Some(9)
        ); // backfilled
        Spi::run(
            "SELECT morlet_build_envelopes('env',r,2048,1024) FROM unnest(ARRAY['A','B','C']) r",
        )
        .unwrap();
        assert_eq!(Spi::get_one::<bool>("SELECT (SELECT count(*) FROM env_probes_2048)=(SELECT count(*) FROM env_envelopes WHERE window_size=2048)").unwrap(), Some(true));
        // per_probe covers the whole gallery here, so probe search must equal the exact search
        let exact = "SELECT string_agg(recording_id||':'||start_sample||':'||distance,',' ORDER BY distance,recording_id,start_sample) FROM morlet_search_envelope_interval('env','A',2048,4096,'{}',10)";
        let probe = "SELECT string_agg(recording_id||':'||start_sample||':'||distance,',' ORDER BY distance,recording_id,start_sample) FROM morlet_search_envelope_probes('env','A',2048,4096,'{}',10,0.075,true,true,100,5,0)";
        assert_eq!(
            Spi::get_one::<String>(exact).unwrap(),
            Spi::get_one::<String>(probe).unwrap()
        );
        assert_eq!(Spi::get_one::<String>("SELECT recording_id||':'||start_sample FROM morlet_search_envelope_probes('env','A',2048,4096,'{}',1,0.075,true,true,50,5,0)").unwrap().unwrap(), "B:9216");
        // the session's ef_search is restored
        assert_eq!(
            Spi::get_one::<String>("SELECT current_setting('hnsw.ef_search')")
                .unwrap()
                .unwrap(),
            "40"
        );
        // rows follow their envelopes
        Spi::run("DELETE FROM env_envelopes WHERE recording_id='C'").unwrap();
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM env_probes_2048 WHERE recording_id='C'")
                .unwrap(),
            Some(0)
        );
    }

    #[pg_test]
    fn envelope_search_refetches_after_suppression() {
        serialize_shared_ddl();
        envelope_fixture();
        // stride 64 at 2048-sample windows: each pick suppresses up to 63 neighbours, so the
        // first batch of 200 rows can run out before top_k survive
        Spi::run(
            "SELECT morlet_build_envelopes('env',r,2048,64) FROM unnest(ARRAY['A','B','C']) r",
        )
        .unwrap();
        // reference: the previous cursor-loop algorithm, scanning every row in order
        Spi::run(r#"CREATE FUNCTION pg_temp.ranked_ref(top_k integer,suppress boolean)
RETURNS TABLE(recording_id text,start_sample bigint,distance float8) LANGUAGE plpgsql AS $$
DECLARE q float8[]; hit record; ids text[]:='{}'; st bigint[]:='{}'; en bigint[]:='{}'; i integer; blocked boolean;
BEGIN
  q:=morlet_envelope((SELECT samples FROM morlet_read_interval('env','A',2048,4096)));
  FOR hit IN SELECT e.recording_id r,e.start_sample s,e.start_sample+2048 e_,morlet_envelope_distance(q,e.envelope,15) d
    FROM env_envelopes e WHERE e.window_size=2048 AND (e.recording_id<>'A' OR e.start_sample+2048<=2048 OR e.start_sample>=4096)
    ORDER BY d,e.recording_id,e.start_sample LOOP
    blocked:=false;
    IF suppress THEN
      FOR i IN 1..coalesce(cardinality(ids),0) LOOP
        IF ids[i]=hit.r AND st[i]<hit.e_ AND en[i]>hit.s THEN blocked:=true; EXIT; END IF;
      END LOOP;
    END IF;
    CONTINUE WHEN blocked;
    recording_id:=hit.r; start_sample:=hit.s; distance:=hit.d; RETURN NEXT;
    ids:=ids||hit.r; st:=st||hit.s; en:=en||hit.e_;
    EXIT WHEN cardinality(ids)=top_k;
  END LOOP;
END $$"#).unwrap();
        for (k, sup) in [(10, true), (30, true), (10, false)] {
            let new = format!("SELECT string_agg(recording_id||':'||start_sample||':'||distance,',' ORDER BY distance,recording_id,start_sample) FROM morlet_search_envelope_interval('env','A',2048,4096,'{{}}',{k},0.075,true,{sup},100000)");
            let reference = format!("SELECT string_agg(recording_id||':'||start_sample||':'||distance,',' ORDER BY distance,recording_id,start_sample) FROM pg_temp.ranked_ref({k},{sup})");
            assert_eq!(
                Spi::get_one::<String>(&new).unwrap(),
                Spi::get_one::<String>(&reference).unwrap(),
                "top_k {k}, suppress {sup}"
            );
        }
        // 3 recordings of 16384 samples hold at most 24 non-overlapping 2048-sample windows
        assert!(Spi::get_one::<i64>("SELECT count(*) FROM morlet_search_envelope_interval('env','A',2048,4096,'{}',30,0.075,true,true,100000)").unwrap().unwrap() < 30);
    }

    #[pg_test]
    fn batched_envelope_build_equals_the_per_window_encoding() {
        serialize_shared_ddl();
        envelope_fixture();
        // uneven calls so batches start mid-recording; then one large call
        Spi::run(
            "SELECT morlet_build_envelopes('env',r,2048,1024,5) FROM unnest(ARRAY['A','B','C']) r",
        )
        .unwrap();
        Spi::run("SELECT morlet_build_envelopes('env',r,2048,1024,300) FROM unnest(ARRAY['A','B','C']) r").unwrap();
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM env_envelopes").unwrap(),
            Some(45)
        );
        assert_eq!(Spi::get_one::<bool>("SELECT bool_and(e.envelope = (SELECT morlet_envelope_encode(i.samples) FROM morlet_read_interval('env',e.recording_id,e.start_sample,e.start_sample+2048) i)) FROM env_envelopes e").unwrap(), Some(true));
        assert_eq!(Spi::get_one::<i64>("SELECT cardinality(morlet_envelopes_from_chunks(ARRAY[]::bytea[],ARRAY[]::bigint[],0,4096,2048,1024,10))::bigint").unwrap(), Some(0));
    }

    #[pg_test]
    fn envelope_build_resumes_and_search_finds_matching_burst() {
        serialize_shared_ddl();
        envelope_fixture();
        assert_eq!(Spi::get_one::<i64>("SELECT sum(morlet_build_envelopes('env',r,2048,1024,3))::bigint FROM unnest(ARRAY['A','B','C']) r").unwrap(), Some(9));
        assert_eq!(Spi::get_one::<i64>("SELECT sum(morlet_build_envelopes('env',r,2048,1024))::bigint FROM unnest(ARRAY['A','B','C']) r").unwrap(), Some(36));
        assert_eq!(
            Spi::get_one::<i64>("SELECT morlet_build_envelopes('env','A',2048,1024)").unwrap(),
            Some(0)
        );
        Spi::run("SELECT morlet_append_chunk('env','A',16384,array_fill(1.::float8,ARRAY[2048]))")
            .unwrap();
        assert_eq!(
            Spi::get_one::<i64>("SELECT morlet_build_envelopes('env','A',2048,1024)").unwrap(),
            Some(2)
        );
        // Query: A's window around its burst; best match outside A is B's burst window.
        let top = Spi::get_one::<String>("SELECT recording_id||':'||start_sample FROM morlet_search_envelope_interval('env','A',2048,4096,'{}',3) LIMIT 1").unwrap().unwrap();
        assert_eq!(top, "B:9216");
        assert_eq!(Spi::get_one::<i64>("SELECT count(*) FROM morlet_search_envelope_interval('env','A',2048,4096,'{}',10) WHERE recording_id='A' AND start_sample<4096 AND start_sample+2048>2048").unwrap(), Some(0));
        // Results never overlap within one recording.
        assert_eq!(Spi::get_one::<i64>("WITH h AS (SELECT * FROM morlet_search_envelopes('env',(SELECT samples FROM morlet_read_interval('env','A',2048,4096)),100,'HHZ','counts','{}',20)) SELECT count(*) FROM h a JOIN h b ON a.recording_id=b.recording_id AND a.start_sample<b.start_sample AND b.start_sample<a.end_sample").unwrap(), Some(0));
        assert_eq!(Spi::get_one::<bool>("SELECT envelope_table_bytes>0 AND total_bytes=recordings_table_bytes+chunk_table_bytes+segment_table_bytes+envelope_table_bytes FROM morlet_collection_storage('env')").unwrap(), Some(true));
    }

    #[pg_test]
    fn envelope_search_at_its_budget_is_unchanged() {
        // #160: screening stops once a scan has seen more than max_candidates windows; at exactly the
        // budget nothing is skipped, so results equal the unbounded search.
        serialize_shared_ddl();
        envelope_fixture();
        Spi::run(
            "SELECT morlet_build_envelopes('env',r,2048,1024) FROM unnest(ARRAY['A','B','C']) r",
        )
        .unwrap();
        let q = |b: &str| {
            format!("SELECT string_agg(recording_id||':'||start_sample||':'||distance,',' ORDER BY distance,recording_id,start_sample) FROM morlet_search_envelope_interval('env','A',0,2048,'{{}}',10,0.075,true,true,{b})")
        };
        assert_eq!(
            Spi::get_one::<String>(&q("45")).unwrap(),
            Spi::get_one::<String>(&q("1000000")).unwrap()
        );
    }

    #[pg_test(error = "history exceeds 2 segments; narrow match_keys or the metadata filter")]
    fn compare_summary_refuses_oversized_history_first() {
        cal_fixture();
        Spi::run("SELECT * FROM morlet_compare_summary('cal',(SELECT segment_id FROM cal_ctx_segments WHERE recording_id='A3'),max_candidates=>2)").unwrap();
    }

    #[pg_test(error = "45 windows are eligible, more than max_candidates (5)")]
    fn envelope_search_enforces_its_budget() {
        serialize_shared_ddl();
        envelope_fixture();
        Spi::run("SELECT morlet_build_envelopes('env',r,2048,1024) FROM unnest(ARRAY['A','B','C']) r; SELECT * FROM morlet_search_envelope_interval('env','A',0,2048,'{}',10,0.075,true,true,5)").unwrap();
    }

    #[pg_test(error = "envelopes are not enabled for this collection (morlet_enable_envelopes)")]
    fn envelope_search_requires_enabled_envelopes() {
        Spi::run("SELECT morlet_create_stream_collection('public','no_env'); SELECT * FROM morlet_search_envelopes('no_env',array_fill(0.::float8,ARRAY[512]),100,'x','g')").unwrap();
    }

    #[pg_test(error = "envelope windows must be a power of two in 512..32768 samples")]
    fn envelope_rejects_other_window_lengths() {
        Spi::run("SELECT morlet_envelope(array_fill(0.::float8,ARRAY[1000]))").unwrap();
    }

    fn context_fixture() {
        // One 30000-sample recording at 1 kHz: block N1 twice (amplitude 100 for part A,
        // 150 for part B) and N2 between them; part A covers [0,15000), part B [15000,30000).
        Spi::run("SELECT morlet_create_stream_collection('public','mill'); SELECT morlet_enable_context('mill'); SELECT morlet_start_recording('mill','r1',1000,'spindle','A','{}',512,256,'zscore','none'); SELECT morlet_append_chunk('mill','r1',k*10000,ARRAY(SELECT (CASE k WHEN 0 THEN 100 WHEN 1 THEN 50 ELSE 150 END)*sin(i/3.) FROM generate_series(0,9999) i)) FROM generate_series(0,2) k; SELECT morlet_add_context('mill','b1','[{\"recording_id\":\"r1\",\"key\":\"program\",\"value\":\"P1\",\"start_sample\":0,\"end_sample\":30000},{\"recording_id\":\"r1\",\"key\":\"block\",\"value\":\"N1\",\"start_sample\":0,\"end_sample\":10000},{\"recording_id\":\"r1\",\"key\":\"block\",\"value\":\"N2\",\"start_sample\":10000,\"end_sample\":20000},{\"recording_id\":\"r1\",\"key\":\"block\",\"value\":\"N1\",\"start_sample\":20000,\"end_sample\":30000},{\"recording_id\":\"r1\",\"key\":\"part\",\"value\":\"A\",\"start_sample\":0,\"end_sample\":15000},{\"recording_id\":\"r1\",\"key\":\"part\",\"value\":\"B\",\"start_sample\":15000,\"end_sample\":30000},{\"recording_id\":\"r1\",\"key\":\"tool_change\",\"value\":7,\"start_sample\":15000}]')").unwrap();
    }

    #[pg_test]
    fn value_rules_v2_treat_a_quantised_near_zero_median_as_zero() {
        // Study V2 S1 (#387): p75 histories of 0, -q and -2q steps (median -q/2), a segment at 0.
        Spi::run("SELECT morlet_create_stream_collection('public','qz')").unwrap();
        Spi::run("SELECT morlet_enable_context('qz')").unwrap();
        assert_eq!(
            Spi::get_one::<String>("SELECT morlet_value_rules('qz')")
                .unwrap()
                .as_deref(),
            Some("simple-v2")
        );
        // kind 0: 30% zeros, rest -q (p75 0); kind 1: 20% 0, 30% -q, 50% -2q (p75 -q); kind 2: p75 -2q
        for (part, kind) in [(1, 0), (2, 1), (3, 2), (4, 0), (5, 1), (6, 0), (7, 0)] {
            let rid = format!("p{part}");
            Spi::run(&format!("SELECT morlet_start_recording('qz','{rid}',1000,'acc','g','{{}}',512,256,'zscore','none',1)")).unwrap();
            let expr = match kind {
                0 => "CASE WHEN i < 300 THEN 0 ELSE -0.0383 END",
                1 => "CASE WHEN i < 200 THEN 0 WHEN i < 500 THEN -0.0383 ELSE -2 * 0.0383 END",
                _ => "CASE WHEN i < 100 THEN 0 WHEN i < 200 THEN -0.0383 ELSE -2 * 0.0383 END",
            };
            Spi::run(&format!("SELECT morlet_append_chunk('qz','{rid}',0,ARRAY(SELECT ({expr})::float8 FROM generate_series(0,999) i))")).unwrap();
            Spi::run(&format!("SELECT morlet_add_context('qz','b-{rid}','[{{\"recording_id\":\"{rid}\",\"key\":\"machine\",\"value\":\"M\",\"start_sample\":0,\"end_sample\":1000}},{{\"recording_id\":\"{rid}\",\"key\":\"part\",\"value\":{part},\"start_sample\":0,\"end_sample\":1000}}]')")).unwrap();
            Spi::run(&format!(
                "SELECT morlet_build_context_segments('qz','{rid}',ARRAY['machine'],ARRAY['part'])"
            ))
            .unwrap();
            Spi::run(&format!("SELECT morlet_build_context_values('qz','{rid}')")).unwrap();
        }
        let q = "(SELECT segment_id FROM qz_ctx_segments WHERE recording_id='p7')";
        let p75 = |col: &str| {
            Spi::get_one::<String>(&format!("SELECT {col}::text FROM morlet_compare_to_history('qz',{q},min_history=>3) WHERE value_name='p75'")).unwrap()
        };
        let others = format!("SELECT string_agg(value_name||'='||coalesce(relative_deviation::text,'-'),',' ORDER BY value_name) FROM morlet_compare_to_history('qz',{q},min_history=>3) WHERE value_name IN ('std','rms','kurtosis','crest')");
        // simple-v2: the near-zero median is zero
        assert_eq!(p75("status").as_deref(), Some("zero_median"));
        assert_eq!(p75("relative_deviation"), None);
        let v2_others = Spi::get_one::<String>(&others).unwrap();
        // simple-v1: the same history gives a relative deviation of exactly 1 (the #387 artefact)
        assert_eq!(
            Spi::get_one::<String>("SELECT morlet_set_value_rules('qz','simple-v1')")
                .unwrap()
                .as_deref(),
            Some("simple-v1")
        );
        assert_eq!(p75("relative_deviation").as_deref(), Some("1"));
        // V2 S2: values that are not quantised compare exactly as before
        assert_eq!(Spi::get_one::<String>(&others).unwrap(), v2_others);
        assert_eq!(
            Spi::get_one::<String>("SELECT morlet_set_value_rules('qz','simple-v2')")
                .unwrap()
                .as_deref(),
            Some("simple-v2")
        );
        assert_eq!(
            Spi::get_one::<f64>(
                "SELECT morlet_quantised_step(ARRAY[0,-0.0383,-2*0.0383,0]::float8[])"
            )
            .unwrap(),
            Some(0.0383)
        );
        assert_eq!(
            Spi::get_one::<f64>("SELECT morlet_quantised_step(ARRAY[0.1,0.25,0.31]::float8[])")
                .unwrap(),
            None
        );
    }

    #[pg_test]
    fn context_batch_lookup_has_an_index() {
        // #414: morlet_add_context looks a batch up by its id; without an index every call scans the table.
        Spi::run("SELECT morlet_create_stream_collection('public','bix')").unwrap();
        Spi::run("SELECT morlet_enable_context('bix')").unwrap();
        let indexed = "SELECT count(*) FROM pg_index i JOIN pg_attribute a ON a.attrelid=i.indrelid AND a.attnum=i.indkey[0] WHERE i.indrelid='bix_ctx'::regclass AND i.indnatts=1 AND a.attname='batch_id'";
        assert_eq!(Spi::get_one::<i64>(indexed).unwrap(), Some(1));
        assert_eq!(
            Spi::get_one::<i32>("SELECT morlet_index_context('bix')").unwrap(),
            Some(0)
        );
        // a collection whose context predates the index: morlet_index_context adds it, once
        let name = Spi::get_one::<String>("SELECT c.relname::text FROM pg_index i JOIN pg_class c ON c.oid=i.indexrelid JOIN pg_attribute a ON a.attrelid=i.indrelid AND a.attnum=i.indkey[0] WHERE i.indrelid='bix_ctx'::regclass AND i.indnatts=1 AND a.attname='batch_id'").unwrap().unwrap();
        Spi::run(&format!("DROP INDEX public.{name}")).unwrap();
        assert_eq!(Spi::get_one::<i64>(indexed).unwrap(), Some(0));
        assert_eq!(
            Spi::get_one::<i32>("SELECT morlet_index_context('bix')").unwrap(),
            Some(1)
        );
        assert_eq!(
            Spi::get_one::<i32>("SELECT morlet_index_context('bix')").unwrap(),
            Some(0)
        );
        assert_eq!(Spi::get_one::<i64>(indexed).unwrap(), Some(1));
    }

    #[pg_test]
    fn label_glossary_defines_replaces_and_reads() {
        // #333: a label's meaning, unit and source, so an agent does not guess what "not_sharp" means.
        Spi::run("SELECT morlet_create_stream_collection('public','gl')").unwrap();
        Spi::run("SELECT morlet_enable_context('gl')").unwrap();
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM morlet_label_definitions('gl')").unwrap(),
            Some(0)
        );
        Spi::run("SELECT morlet_define_label('gl','not_sharp','flank wear above the C1 limit','mm','C1 protocol')").unwrap();
        Spi::run("SELECT morlet_define_label('gl','not_sharp','flank wear VB above 0.2','mm','C1 protocol, section 3')").unwrap();
        assert_eq!(
            Spi::get_one::<String>("SELECT label||'|'||definition||'|'||unit||'|'||source FROM morlet_label_definitions('gl')").unwrap().as_deref(),
            Some("not_sharp|flank wear VB above 0.2|mm|C1 protocol, section 3")
        );
        // a collection whose context predates the glossary gets the table with its first definition
        Spi::run("DROP TABLE public.gl_label_definitions").unwrap();
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM morlet_label_definitions('gl')").unwrap(),
            Some(0)
        );
        Spi::run("SELECT morlet_define_label('gl','worn','VB at least 100','um')").unwrap();
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM morlet_label_definitions('gl')").unwrap(),
            Some(1)
        );
    }

    #[pg_test]
    fn chunks_ship_byte_for_byte() {
        // #420: chunks encoded by one collection are appended to another unchanged.
        Spi::run("SELECT morlet_create_stream_collection('public','shsrc')").unwrap();
        Spi::run("SELECT morlet_create_stream_collection('public','shdst')").unwrap();
        Spi::run("SELECT morlet_enable_chunk_summaries('shdst')").unwrap();
        Spi::run("SELECT morlet_start_recording('shsrc','r',1000,'acc','g','{}',512,256,'zscore','none',0.001)").unwrap();
        Spi::run("SELECT morlet_start_recording('shdst','r',1000,'acc','g','{}',512,256,'zscore','none',0.001)").unwrap();
        Spi::run("SELECT morlet_append_chunks_raw('shsrc','r',0,morlet_float8_le_bytes(ARRAY(SELECT round(sin(i/7.0)*1000)/1000 FROM generate_series(0,9999) i)),4000)").unwrap();
        let ship = "SELECT max(morlet_append_encoded_chunk('shdst','r',c.start_sample,c.encoded) ORDER BY c.start_sample) FROM morlet_encoded_chunks('shsrc','r',0,100) c";
        assert_eq!(Spi::get_one::<i64>(ship).unwrap(), Some(10000));
        let bytes = |c: &str| {
            Spi::get_one::<String>(&format!("SELECT md5(string_agg(encode(encoded,'hex'),'' ORDER BY start_sample)) FROM {c}_chunks")).unwrap()
        };
        assert_eq!(bytes("shdst"), bytes("shsrc"));
        assert_eq!(
            Spi::get_one::<bool>("SELECT morlet_read_interval_raw('shdst','r',0,10000)=morlet_read_interval_raw('shsrc','r',0,10000)").unwrap(),
            Some(true)
        );
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM shdst_chunks WHERE summary IS NULL").unwrap(),
            Some(0)
        );
        // an identical resend is a no-op; the source's next chunks continue where the target ends
        assert_eq!(Spi::get_one::<i64>(ship).unwrap(), Some(10000));
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM shdst_chunks").unwrap(),
            Spi::get_one::<i64>("SELECT count(*) FROM shsrc_chunks").unwrap()
        );
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM morlet_encoded_chunks('shsrc','r',4000,100)")
                .unwrap(),
            Some(2)
        );
    }

    #[pg_test(error = "conflicting replay at chunk offset")]
    fn shipped_chunk_with_other_samples_is_refused() {
        Spi::run("SELECT morlet_create_stream_collection('public','shs')").unwrap();
        Spi::run("SELECT morlet_create_stream_collection('public','shd')").unwrap();
        Spi::run(
            "SELECT morlet_start_recording('shs','r',1000,'acc','g','{}',512,256,'zscore','none')",
        )
        .unwrap();
        Spi::run(
            "SELECT morlet_start_recording('shs','q',1000,'acc','g','{}',512,256,'zscore','none')",
        )
        .unwrap();
        Spi::run(
            "SELECT morlet_start_recording('shd','r',1000,'acc','g','{}',512,256,'zscore','none')",
        )
        .unwrap();
        Spi::run("SELECT morlet_append_chunk('shs','r',0,ARRAY[1,2,3]::float8[])").unwrap();
        Spi::run("SELECT morlet_append_chunk('shs','q',0,ARRAY[1,2,4]::float8[])").unwrap();
        Spi::run("SELECT morlet_append_encoded_chunk('shd','r',0,(SELECT encoded FROM shs_chunks WHERE recording_id='r'))").unwrap();
        Spi::run("SELECT morlet_append_encoded_chunk('shd','r',0,(SELECT encoded FROM shs_chunks WHERE recording_id='q'))").unwrap();
    }

    #[pg_test]
    fn context_values_from_one_raw_read_equal_the_float8_path() {
        // #414: segments longer than a 32,768-sample piece, not aligned to chunks, built from one raw read; their
        // values must equal morlet_simple_values over the samples read the old way, bit for bit.
        Spi::run("SELECT morlet_create_stream_collection('public','rawv'); SELECT morlet_enable_context('rawv'); SELECT morlet_start_recording('rawv','r',50000,'ch','V','{}',512,256,'zscore','none'); SELECT morlet_append_chunks_raw('rawv','r',0,morlet_float8_le_bytes(ARRAY(SELECT (round(1000*sin(i/7.0)+((i*7919)%97))/256 + CASE WHEN i%5000=0 THEN -0.0 ELSE 0 END)::float8 FROM generate_series(0,219999) i)),16384); SELECT morlet_add_context('rawv','b','[{\"recording_id\":\"r\",\"key\":\"phase\",\"value\":\"a\",\"start_sample\":0,\"end_sample\":70001},{\"recording_id\":\"r\",\"key\":\"phase\",\"value\":\"b\",\"start_sample\":70001,\"end_sample\":219999}]'); SELECT morlet_build_context_segments('rawv','r',ARRAY['phase'])").unwrap();
        assert_eq!(
            Spi::get_one::<i64>("SELECT morlet_build_context_values('rawv','r')").unwrap(),
            Some(2)
        );
        let pieces = "(SELECT array_agg(x ORDER BY p, o) FROM generate_series(s.start_sample, s.end_sample - 1, 32768) p, LATERAL (SELECT u.x, u.o FROM morlet_read_interval('rawv','r',p,least(p+32768,s.end_sample)) i, unnest(i.samples) WITH ORDINALITY u(x,o)) q)";
        assert_eq!(
            Spi::get_one::<i64>(&format!("SELECT count(*) FROM rawv_ctx_segments s JOIN rawv_ctx_values v USING (segment_id) WHERE v.vals::text = morlet_simple_values({pieces}, 50000)::text")).unwrap(),
            Some(2)
        );
    }

    #[pg_test(error = "raw samples must be a multiple of 8 bytes (little-endian float64)")]
    fn simple_values_raw_refuses_partial_values() {
        Spi::run("SELECT morlet_simple_values_raw('\\x0102'::bytea, 1)").unwrap();
    }

    #[pg_test]
    fn centered_context_is_opt_in_and_queryable() {
        Spi::run(r#"
            SELECT morlet_create_stream_collection('public','ctr');
            SELECT morlet_enable_context('ctr');
            SELECT morlet_enable_centered_values('ctr');
            SELECT morlet_enable_centered_values('ctr');
            SELECT morlet_start_recording('ctr','r',4096,'ch','V','{}',512,256,'none','morlet-energy-v2');
            SELECT morlet_append_chunk('ctr','r',0,array_fill(0.1::float8,ARRAY[512]));
            SELECT morlet_append_chunk('ctr','r',512,array_fill(0.1::float8,ARRAY[512]));
            SELECT morlet_add_context('ctr','b','[{"recording_id":"r","key":"phase","value":"a","start_sample":0,"end_sample":512},{"recording_id":"r","key":"phase","value":"a","start_sample":512,"end_sample":1024}]');
            SELECT morlet_build_context_segments('ctr','r',ARRAY['phase']);
            SELECT morlet_build_context_values('ctr','r');
        "#).unwrap();
        assert_eq!(Spi::get_one::<bool>("SELECT count(*)=2 AND bool_and(representation='simple-centered-v1' AND vals[3]=0 AND vals[8]=0 AND vals[4]>0 AND vals=morlet_centered_values(array_fill(0.1::float8,ARRAY[512]),4096)) FROM ctr_ctx_values").unwrap(),Some(true));
        assert_eq!(Spi::get_one::<bool>("SELECT hist_n=1 AND quantile_n=0 AND score_quantile IS NULL FROM morlet_compare_summary_detail('ctr',(SELECT min(segment_id) FROM ctr_ctx_segments),min_history=>1)").unwrap(),Some(true));
        assert_eq!(Spi::get_one::<bool>("SELECT extractor_version='morlet-energy-v2' AND indexed_segments=3 FROM morlet_stream_status('ctr','r')").unwrap(),Some(true));
        assert_eq!(Spi::get_one::<bool>("SELECT morlet_features(array_fill(0.1::float8,ARRAY[513]),100,'morlet-energy-lowrate-v2')=array_fill(0::float8,ARRAY[15])").unwrap(),Some(true));
        assert_eq!(Spi::get_one::<bool>("SELECT skewness IS NULL AND kurtosis IS NULL FROM morlet_interval_indicators('ctr','r',0,3)").unwrap(),Some(true));
        assert_eq!(
            Spi::get_one::<bool>(
                "SELECT spectrum[2]=0 FROM morlet_spectrum('ctr','r',0,1024,segment=>512)"
            )
            .unwrap(),
            Some(true)
        );
        assert_eq!(Spi::get_one::<bool>("SELECT bool_and(spectrum[2]=0) FROM morlet_spectrogram('ctr','r',0,1024,segment=>512)").unwrap(),Some(true));
    }

    #[pg_test(
        error = r#"check constraint "morlet_values_centered_v1" of relation "cal_ctx_values" is violated by some row"#
    )]
    fn legacy_rows_cannot_be_relabelled() {
        cal_fixture();
        Spi::run("SELECT morlet_enable_centered_values('cal')").unwrap();
    }

    #[pg_test(
        error = "the envelope band keeps 0 frequency bin(s) of 1 Hz, excluding 0 Hz and half the sample rate; it needs at least 2 to show any modulation: widen the band or use a longer segment"
    )]
    fn envelope_band_needs_fft_support() {
        Spi::run("SELECT * FROM morlet_envelope_spectrum_raw(morlet_float8_le_bytes(array_fill(0::float8,ARRAY[4096])),4096,4096,0,'hann','amplitude',700.1,700.2)").unwrap();
    }

    #[pg_test]
    fn spectral_resolution_and_scale_in_sql() {
        Spi::run(r#"
            SELECT morlet_create_stream_collection('public','precision_test');
            SELECT morlet_start_recording('precision_test','r',4096,'ch','V','{}',512,256,'none','none');
            SELECT morlet_append_chunk('precision_test','r',0,array_fill(0::float8,ARRAY[4096]));
            SELECT morlet_append_chunk('precision_test','r',4096,ARRAY(
              SELECT 1e-200::float8*cos(2*pi()*128*i/4096) FROM generate_series(0,4095) i ORDER BY i));
            SELECT morlet_append_chunk('precision_test','r',8192,ARRAY[100000000.,100000000.00000001]::float8[]);
        "#).unwrap();
        assert_eq!(Spi::get_one::<bool>("SELECT skewness=0 AND kurtosis=1 AND abs(rms-1e8)<1e-7 AND abs(crest_factor-1)<1e-14 FROM morlet_interval_indicators('precision_test','r',8192,8194)").unwrap(),Some(true));
        // A 1e-200 cosine has an unrepresentable PSD but a representable
        // RMS. Integrate the three Hann bins and keep empty bands distinct.
        assert_eq!(
            Spi::get_one::<bool>(
                r#"
            SELECT abs(band_rms[1] / 1e-200::float8 - 1/sqrt(2)) < 1e-11
               AND band_rms[2] IS NULL
            FROM morlet_interval_indicators('precision_test','r',4096,8192,
                 ARRAY[[127,130],[130.1,130.9]]::float8[],4096)
        "#
            )
            .unwrap(),
            Some(true)
        );
        // Minimum positive subnormal followed by zero (little endian).
        assert_eq!(Spi::get_one::<bool>(r#"
            SELECT abs((morlet_indicators_raw(decode('01000000000000000000000000000000','hex')))[6] - sqrt(2)) < 1e-14
        "#).unwrap(),Some(true));
        for f in ["morlet_spectrum", "morlet_spectrogram"] {
            let options = if f == "morlet_spectrogram" {
                ",max_bins=>2049"
            } else {
                ""
            };
            assert_eq!(Spi::get_one::<bool>(&format!("SELECT abs(spectrum[129]/1e-200::float8-1)<1e-11 FROM {f}('precision_test','r',4096,8192,segment=>4096{options})")).unwrap(),Some(true));
        }
        // Exactly two bins are kept, including the lower endpoint. Silence has measurable zero power.
        assert_eq!(Spi::get_one::<bool>("SELECT spectrum=array_fill(0::float8,ARRAY[2049]) FROM morlet_envelope_spectrum('precision_test','r',0,4096,700,702,segment=>4096)").unwrap(),Some(true));
        Spi::run(r#"
            DO $test$ DECLARE b float8[];
            BEGIN
              FOREACH b SLICE 1 IN ARRAY ARRAY[[0.,1.],[2047.1,2048.],[700.1,700.2]]::float8[][] LOOP
                BEGIN
                  PERFORM * FROM morlet_envelope_spectrum('precision_test','r',0,4096,b[1],b[2],segment=>4096);
                  RAISE EXCEPTION 'accepted an empty band %',b;
                EXCEPTION WHEN OTHERS THEN
                  IF SQLERRM NOT LIKE '%keeps 0 frequency bin(s)%' THEN RAISE; END IF;
                END;
              END LOOP;
            END $test$;
        "#).unwrap();
    }

    #[pg_test]
    fn score_denominator_and_budget() {
        assert_eq!(Spi::get_one::<bool>("SELECT morlet_score_details(ARRAY[2,1],ARRAY[0,1,0,2,0,3],2,ARRAY[1,NULL]::float8[],'simple-v1',true)=ARRAY[NULL,NULL,0,3,0]::float8[]").unwrap(),Some(true));
        assert_eq!(Spi::get_one::<bool>("SELECT morlet_score_details(ARRAY[2,1],ARRAY[1,1,1,2,1,3],2,ARRAY[0.5,NULL]::float8[],'simple-v1',true)=ARRAY[2,1,1,3,3]::float8[]").unwrap(),Some(true));
        assert_eq!(Spi::get_one::<bool>("SELECT morlet_score_details(ARRAY[1.5],ARRAY[0,0,1,1],1,ARRAY[1],'simple-v1',true)=ARRAY[2,1,1,4,2]::float8[]").unwrap(),Some(true));
        assert_eq!(Spi::get_one::<bool>("SELECT (morlet_score_details(ARRAY[1],ARRAY[0,0,1,1],1,ARRAY[1],'simple-v1',false))[5] IS NULL").unwrap(),Some(true));
        for n in [2000, 2001] {
            assert_eq!(Spi::get_one::<bool>(&format!("SELECT v[1]=0 AND v[3]=2 AND v[4]={n} AND v[2] IS NOT DISTINCT FROM CASE WHEN {n}=2000 THEN 0.5::float8 END AND v[5] IS NOT DISTINCT FROM CASE WHEN {n}=2000 THEN 2000::float8 END FROM (SELECT morlet_score_details(ARRAY[1,1],array_fill(1::float8,ARRAY[2*{n}]),2,ARRAY[1,1],'simple-v1',true) v) t")).unwrap(),Some(true));
        }
    }

    #[pg_test]
    fn context_segments_values_and_compare_to_history() {
        context_fixture();
        // Identical retry is a no-op.
        assert_eq!(Spi::get_one::<i64>("SELECT morlet_add_context('mill','b1',(SELECT jsonb_agg(jsonb_build_object('recording_id',recording_id,'key',key,'value',value,'start_sample',start_sample,'end_sample',end_sample) ORDER BY ctx_id DESC) FROM mill_ctx))").unwrap(), Some(0));
        assert_eq!(Spi::get_one::<i64>("SELECT morlet_build_context_segments('mill','r1',ARRAY['program','block'],ARRAY['part'])").unwrap(), Some(3));
        assert_eq!(Spi::get_one::<i64>("SELECT morlet_build_context_segments('mill','r1',ARRAY['program','block'],ARRAY['part'])").unwrap(), Some(0));
        assert_eq!(Spi::get_one::<String>("SELECT string_agg(start_sample||'-'||end_sample||':'||(context->>'block')||':'||coalesce(occurrence->>'part','?'),',' ORDER BY start_sample) FROM mill_ctx_segments").unwrap().unwrap(), "0-10000:N1:A,10000-20000:N2:?,20000-30000:N1:B");
        assert_eq!(
            Spi::get_one::<i64>("SELECT morlet_build_context_values('mill','r1')").unwrap(),
            Some(3)
        );
        assert_eq!(
            Spi::get_one::<i64>("SELECT morlet_build_context_values('mill','r1')").unwrap(),
            Some(0)
        );
        // Part B's N1 against history = part A's N1 (same context, other occurrence): amplitude 150 vs 100.
        let rel = Spi::get_one::<f64>("SELECT relative_deviation FROM morlet_compare_to_history('mill',(SELECT segment_id FROM mill_ctx_segments WHERE start_sample=20000),min_history=>1) WHERE value_name='std'").unwrap().unwrap();
        assert!((rel - 0.5).abs() < 1e-3, "{rel}");
        assert_eq!(Spi::get_one::<String>("SELECT string_agg(status,',') FROM morlet_compare_to_history('mill',(SELECT segment_id FROM mill_ctx_segments WHERE start_sample=20000)) WHERE value_name IN ('std','duration_s')").unwrap().unwrap(), "insufficient_history,insufficient_history");
        assert_eq!(Spi::get_one::<i32>("SELECT hist_n FROM morlet_compare_to_history('mill',(SELECT segment_id FROM mill_ctx_segments WHERE start_sample=20000),min_history=>1) LIMIT 1").unwrap(), Some(1));
        // Matching only on program widens history to N2 as well.
        assert_eq!(Spi::get_one::<i32>("SELECT hist_n FROM morlet_compare_to_history('mill',(SELECT segment_id FROM mill_ctx_segments WHERE start_sample=20000),ARRAY['program'],min_history=>1) LIMIT 1").unwrap(), Some(2));
        // A label excludes history.
        Spi::run("SELECT morlet_add_label('mill','r1',0,10000,'air_cut','test')").unwrap();
        assert_eq!(Spi::get_one::<i32>("SELECT hist_n FROM morlet_compare_to_history('mill',(SELECT segment_id FROM mill_ctx_segments WHERE start_sample=20000),exclude_labels=>ARRAY['air_cut'],min_history=>1) LIMIT 1").unwrap(), Some(0));
        Spi::run("SELECT morlet_retract_label('mill',(SELECT label_id FROM mill_labels))").unwrap();
        assert_eq!(Spi::get_one::<i32>("SELECT hist_n FROM morlet_compare_to_history('mill',(SELECT segment_id FROM mill_ctx_segments WHERE start_sample=20000),exclude_labels=>ARRAY['air_cut'],min_history=>1) LIMIT 1").unwrap(), Some(1));
        // A revision makes dependent segments stale; a rebuild replaces them.
        Spi::run("SELECT morlet_revise_context('mill',(SELECT ctx_id FROM mill_ctx WHERE key='block' AND value='\"N2\"'),'{\"end_sample\":19000}')").unwrap();
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM mill_ctx_segments WHERE stale").unwrap(),
            Some(1)
        );
        assert_eq!(Spi::get_one::<i64>("SELECT morlet_build_context_segments('mill','r1',ARRAY['program','block'],ARRAY['part'])").unwrap(), Some(1));
        assert_eq!(Spi::get_one::<String>("SELECT string_agg(start_sample||'-'||end_sample,',' ORDER BY start_sample) FROM mill_ctx_segments").unwrap().unwrap(), "0-10000,10000-19000,20000-30000");
    }

    #[pg_test]
    fn late_context_invalidates_the_segments_it_changes() {
        // #150: context added or revised after a build marks the segments it can change as stale; the next
        // build replaces them. Context on keys the spec does not use leaves segments alone.
        Spi::run(r#"
            SELECT morlet_create_stream_collection('public','late');
            SELECT morlet_enable_context('late');
            SELECT morlet_start_recording('late',r,1000,'x','g') FROM unnest(ARRAY['r','s']) r;
            SELECT morlet_append_chunk('late',r,0,ARRAY(SELECT sin(i/5.0) FROM generate_series(0,8191) i)) FROM unnest(ARRAY['r','s']) r;
            SELECT morlet_add_context('late','b1','[{"recording_id":"r","key":"state","value":"cut","start_sample":0,"end_sample":8192}]');
            SELECT morlet_build_context_segments('late','r',ARRAY['state'],ARRAY['part']);
            SELECT morlet_build_context_values('late','r');
            SELECT morlet_add_context('late','b2','[{"recording_id":"r","key":"part","value":"P1","start_sample":0,"end_sample":8192}]');
        "#).unwrap();
        assert_eq!(
            Spi::get_one::<bool>("SELECT stale FROM late_ctx_segments WHERE recording_id='r'")
                .unwrap(),
            Some(true)
        );
        assert_eq!(
            Spi::get_one::<i64>(
                "SELECT morlet_build_context_segments('late','r',ARRAY['state'],ARRAY['part'])"
            )
            .unwrap(),
            Some(1)
        );
        assert_eq!(Spi::get_one::<String>("SELECT occurrence::text||':'||stale||':'||cardinality(ctx_ids) FROM late_ctx_segments WHERE recording_id='r'").unwrap().unwrap(), r#"{"part": "P1"}:false:2"#);
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM late_ctx_values").unwrap(),
            Some(0)
        ); // deleted with the old segment
           // A revision that extends an occurrence reaches a segment the old row did not cover.
        Spi::run(r#"
            SELECT morlet_add_context('late','b3','[{"recording_id":"s","key":"state","value":"cut","start_sample":0,"end_sample":4096},
              {"recording_id":"s","key":"state","value":"air","start_sample":4096,"end_sample":8192},
              {"recording_id":"s","key":"part","value":"P1","start_sample":0,"end_sample":4096}]');
            SELECT morlet_build_context_segments('late','s',ARRAY['state'],ARRAY['part']);
            SELECT morlet_revise_context('late',(SELECT ctx_id FROM late_ctx WHERE batch_id='b3' AND key='part'),'{"end_sample":8192}');
        "#).unwrap();
        assert_eq!(Spi::get_one::<i64>("SELECT count(*) FILTER (WHERE stale) FROM late_ctx_segments WHERE recording_id='s'").unwrap(), Some(2));
        assert_eq!(
            Spi::get_one::<i64>(
                "SELECT morlet_build_context_segments('late','s',ARRAY['state'],ARRAY['part'])"
            )
            .unwrap(),
            Some(2)
        );
        assert_eq!(Spi::get_one::<String>("SELECT string_agg(occurrence::text,',' ORDER BY start_sample) FROM late_ctx_segments WHERE recording_id='s'").unwrap().unwrap(), r#"{"part": "P1"},{"part": "P1"}"#);
        // A key outside the spec changes nothing.
        Spi::run(r#"SELECT morlet_add_context('late','b4','[{"recording_id":"s","key":"tool","value":7,"start_sample":0,"end_sample":8192}]')"#).unwrap();
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FILTER (WHERE stale) FROM late_ctx_segments")
                .unwrap(),
            Some(0)
        );
    }

    fn cal_fixture() {
        // Blocks A (amplitude ~100) and B (~10), parts 1..6 each with small variation; part 6
        // of block A has amplitude 160.
        Spi::run("SELECT morlet_create_stream_collection('public','cal'); SELECT morlet_enable_context('cal'); SELECT morlet_start_recording('cal',b||p,1000,'x','g','{}',512,256,'zscore','none') FROM unnest(ARRAY['A','B']) b, generate_series(1,6) p; SELECT morlet_append_chunk('cal',b||p,0,ARRAY(SELECT (CASE WHEN b='A' AND p=6 THEN 160 WHEN b='A' THEN 100*(1+0.01*p) ELSE 10*(1+0.01*p) END)*sin(i/3.)+(i%7) FROM generate_series(0,1999) i)) FROM unnest(ARRAY['A','B']) b, generate_series(1,6) p; SELECT morlet_add_context('cal','c-'||b||p,jsonb_build_array(jsonb_build_object('recording_id',b||p,'key','block','value',b,'start_sample',0,'end_sample',2000),jsonb_build_object('recording_id',b||p,'key','part','value',p,'start_sample',0,'end_sample',2000))) FROM unnest(ARRAY['A','B']) b, generate_series(1,6) p; SELECT morlet_build_context_segments('cal',b||p,ARRAY['block'],ARRAY['part']) FROM unnest(ARRAY['A','B']) b, generate_series(1,6) p; SELECT morlet_build_context_values('cal',b||p) FROM unnest(ARRAY['A','B']) b, generate_series(1,6) p").unwrap();
    }

    #[pg_test]
    fn negligible_medians_are_skipped_like_zero() {
        // A frozen channel: parts 1..5 hold a constant level, so their std is rounding
        // residue (about 1e-14), not 0. Part 6 comes back to life with a small real std.
        Spi::run("SELECT morlet_create_stream_collection('public','frz'); SELECT morlet_enable_context('frz'); SELECT morlet_start_recording('frz','F'||p,1000,'x','bar','{}',512,256,'zscore','none') FROM generate_series(1,6) p; SELECT morlet_append_chunk('frz','F'||p,0,ARRAY(SELECT 0.1*(1+0.01*p)+CASE WHEN p=6 THEN 0.001*sin(i/3.) ELSE 0 END FROM generate_series(0,1999) i)) FROM generate_series(1,6) p; SELECT morlet_add_context('frz','c-'||p,jsonb_build_array(jsonb_build_object('recording_id','F'||p,'key','block','value','F','start_sample',0,'end_sample',2000),jsonb_build_object('recording_id','F'||p,'key','part','value',p,'start_sample',0,'end_sample',2000))) FROM generate_series(1,6) p; SELECT morlet_build_context_segments('frz','F'||p,ARRAY['block'],ARRAY['part']) FROM generate_series(1,6) p; SELECT morlet_build_context_values('frz','F'||p) FROM generate_series(1,6) p").unwrap();
        let f6 = "(SELECT segment_id FROM frz_ctx_segments WHERE recording_id='F6')";
        assert_eq!(Spi::get_one::<bool>("SELECT bool_and(v.vals[3]>0 AND v.vals[3]<1e-12) FROM frz_ctx_values v JOIN frz_ctx_segments s USING (segment_id) WHERE s.recording_id<>'F6' AND v.representation='simple-v1'").unwrap(), Some(true));
        assert_eq!(Spi::get_one::<String>(&format!("SELECT status||':'||coalesce(relative_deviation::text,'-') FROM morlet_compare_to_history('frz',{f6},min_history=>1) WHERE value_name='std'")).unwrap().unwrap(), "zero_median:-");
        // No context qualifies for std (every median is negligible): its pooled spread stays unknown
        // (NULL) instead of becoming the floor; duration has an estimate (0) and is floored to 0.01.
        assert_eq!(Spi::get_one::<String>(&format!("SELECT coalesce(sp[3]::text,'null')||':'||sp[1] FROM morlet_value_spreads('frz',{f6}) sp")).unwrap().unwrap(), "null:0.01");
        assert_eq!(Spi::get_one::<String>(&format!("SELECT status FROM morlet_compare_to_history('frz',{f6},min_history=>1) WHERE value_name='kurtosis'")).unwrap().unwrap(), "ok");
        // Without the floor, std's relative deviation would be about 1e11 and decide all three.
        assert_eq!(Spi::get_one::<bool>(&format!("SELECT score<10 AND top_value<>'std' AND calibrated_score<1000 FROM morlet_compare_summary('frz',{f6},min_history=>1)")).unwrap(), Some(true));
        assert_eq!(
            Spi::get_one::<bool>(&format!(
                "SELECT bool_and(distance<10) FROM morlet_history_neighbors('frz',{f6})"
            ))
            .unwrap(),
            Some(true)
        );
        assert_eq!(
            Spi::get_one::<Vec<f64>>("SELECT morlet_simple_value_floors(2)")
                .unwrap()
                .unwrap(),
            vec![0.0, 2e-9, 2e-9, 2e-9, 2e-9, 2e-9, 0.0, 0.0]
        );
    }

    #[pg_test]
    fn history_neighbors_rank_past_occurrences_with_labels() {
        cal_fixture();
        let a3 = "(SELECT segment_id FROM cal_ctx_segments WHERE recording_id='A3')";
        // Same context (block A), other parts; the anomalous A6 is the farthest.
        assert_eq!(Spi::get_one::<String>(&format!("SELECT string_agg(recording_id,',' ORDER BY distance) FROM morlet_history_neighbors('cal',{a3})")).unwrap().unwrap().split(',').next_back(), Some("A6"));
        assert_eq!(
            Spi::get_one::<i64>(&format!(
                "SELECT count(*) FROM morlet_history_neighbors('cal',{a3})"
            ))
            .unwrap(),
            Some(5)
        );
        assert_eq!(Spi::get_one::<bool>(&format!("SELECT bool_and(cardinality(vals)=8 AND labels='[]') FROM morlet_history_neighbors('cal',{a3})")).unwrap(), Some(true));
        Spi::run("SELECT morlet_add_label('cal','A6',0,2000,'chipped','test')").unwrap();
        assert_eq!(Spi::get_one::<String>(&format!("SELECT labels->0->>'label' FROM morlet_history_neighbors('cal',{a3}) WHERE recording_id='A6'")).unwrap().unwrap(), "chipped");
        assert_eq!(Spi::get_one::<i64>(&format!("SELECT count(*) FROM morlet_history_neighbors('cal',{a3},exclude_labels=>ARRAY['chipped'])")).unwrap(), Some(4));
        assert_eq!(
            Spi::get_one::<i64>(&format!(
                "SELECT count(*) FROM morlet_history_neighbors('cal',{a3},top_k=>2)"
            ))
            .unwrap(),
            Some(2)
        );
    }

    #[pg_test]
    fn history_comparison_without_spreads_matches_compare_to_history() {
        // #335: morlet_compare_to_history is morlet_history_comparison with the pooled spreads; without them every
        // column but spread, calibrated_deviation and an ok status is the same, and morlet_compare_summary's
        // duration deviation (now taken without the spreads) equals morlet_compare_to_history's.
        cal_fixture();
        Spi::run("SELECT morlet_add_label('cal','A5',0,2000,'chipped','test')").unwrap();
        for opts in [
            "",
            ",exclude_labels=>ARRAY['chipped']",
            ",match_keys=>ARRAY['block'],min_history=>3",
        ] {
            let q = format!(
                "WITH a AS (SELECT s.segment_id,c.* FROM cal_ctx_segments s, morlet_compare_to_history('cal',s.segment_id{opts}) c),
                      b AS (SELECT s.segment_id,c.* FROM cal_ctx_segments s, morlet_history_comparison('cal',s.segment_id,
                        {args}) c)
                 SELECT count(*)=96 AND bool_and(
                   (a.value,a.hist_n,a.hist_median,a.relative_deviation,a.robust_z,a.quantile,a.query_occurrence)
                     IS NOT DISTINCT FROM (b.value,b.hist_n,b.hist_median,b.relative_deviation,b.robust_z,b.quantile,b.query_occurrence)
                   AND b.spread IS NULL AND b.calibrated_deviation IS NULL
                   AND (a.status=b.status OR (a.status='ok' AND b.status='no_pooled_spread')))
                 FROM a JOIN b USING (segment_id,value_name)",
                args = match opts {
                    "" => "'{}','{}','{}',5,10000,false,false",
                    ",exclude_labels=>ARRAY['chipped']" => "'{}','{}',ARRAY['chipped'],5,10000,false,false",
                    _ => "ARRAY['block'],'{}','{}',3,10000,false,false",
                }
            );
            assert_eq!(Spi::get_one::<bool>(&q).unwrap(), Some(true), "{opts}");
            let d = format!(
                "SELECT bool_and(m.duration_relative_deviation IS NOT DISTINCT FROM c.relative_deviation) AND count(*)=12
                 FROM cal_ctx_segments s, morlet_compare_summary('cal',s.segment_id{opts}) m,
                      morlet_compare_to_history('cal',s.segment_id{opts}) c WHERE c.value_name='duration_s'"
            );
            assert_eq!(Spi::get_one::<bool>(&d).unwrap(), Some(true), "{opts}");
        }
        // With the spreads the wrapper and the body agree on every column.
        assert_eq!(Spi::get_one::<bool>("SELECT bool_and(a IS NOT DISTINCT FROM b) FROM cal_ctx_segments s,
            LATERAL (SELECT array_agg(c ORDER BY c.value_name) a FROM morlet_compare_to_history('cal',s.segment_id) c) x,
            LATERAL (SELECT array_agg(c ORDER BY c.value_name) b FROM morlet_history_comparison('cal',s.segment_id,'{}','{}','{}',5,10000,false,true) c) y").unwrap(), Some(true));
    }

    #[pg_test]
    fn calibrated_summary_ranks_an_anomalous_part_against_its_context() {
        // Blocks A (amplitude ~100) and B (~10), parts 1..6 each with small variation; part 6
        // of block A has amplitude 160.
        cal_fixture();
        assert_eq!(Spi::get_one::<i32>("SELECT cardinality(morlet_value_spreads('cal',(SELECT min(segment_id) FROM cal_ctx_segments)))").unwrap(), Some(8));
        assert_eq!(Spi::get_one::<bool>("SELECT (morlet_value_spreads('cal',(SELECT min(segment_id) FROM cal_ctx_segments)))[3]>0").unwrap(), Some(true));
        let anomalous = "(SELECT segment_id FROM cal_ctx_segments WHERE recording_id='A6')";
        let normal = "(SELECT segment_id FROM cal_ctx_segments WHERE recording_id='A3')";
        super::RANK_PASSES.set((0, 0));
        assert_eq!(Spi::get_one::<String>(&format!("SELECT status||':'||hist_n||':'||score_quantile||':'||(duration_relative_deviation=0) FROM morlet_compare_summary('cal',{anomalous})")).unwrap().unwrap(), "ok:5:1:true");
        assert_eq!(super::RANK_PASSES.get(), (1, 1));
        assert_eq!(Spi::get_one::<bool>(&format!("SELECT a.score>5*n.score AND n.score_quantile<1 FROM morlet_compare_summary('cal',{anomalous}) a, morlet_compare_summary('cal',{normal}) n")).unwrap(), Some(true));
        // The evaluated score is the plain maximum relative deviation; calibrated is reported alongside.
        assert_eq!(Spi::get_one::<bool>(&format!("SELECT abs(s.score-c.relative_deviation)<1e-12 AND s.calibrated_score>0 FROM morlet_compare_summary('cal',{anomalous}) s, morlet_compare_to_history('cal',{anomalous}) c WHERE c.value_name='std'")).unwrap(), Some(true));
        assert!(matches!(
            Spi::get_one::<String>(&format!(
                "SELECT top_value FROM morlet_compare_summary('cal',{anomalous})"
            ))
            .unwrap()
            .as_deref(),
            Some("std")
        ));
        // The near-constant mean (0.3% shift) no longer leads: spreads are floored at 1%.
        assert_eq!(Spi::get_one::<bool>(&format!("SELECT calibrated_deviation<1 FROM morlet_compare_to_history('cal',{anomalous}) WHERE value_name='mean'")).unwrap(), Some(true));
        assert_eq!(Spi::get_one::<String>(&format!("SELECT status||':'||calibrated_deviation FROM morlet_compare_to_history('cal',{anomalous}) WHERE value_name='duration_s'")).unwrap().unwrap(), "ok:0");
        assert_eq!(Spi::get_one::<bool>(&format!("SELECT bool_and(calibrated_deviation IS NOT NULL OR status<>'ok') FROM morlet_compare_to_history('cal',{anomalous})")).unwrap(), Some(true));
        assert_eq!(
            Spi::get_one::<String>(&format!(
                "SELECT status FROM morlet_compare_summary('cal',{anomalous},min_history=>6)"
            ))
            .unwrap()
            .unwrap(),
            "insufficient_history"
        );
    }

    #[pg_test]
    fn time_to_samples_uses_exact_boundaries() {
        // 25.6 kHz: sample 1 sits at 39062.5 ns.
        assert_eq!(Spi::get_one::<String>("SELECT start_sample||'-'||end_sample FROM morlet_time_to_samples(25600,0,39062,39063)").unwrap().unwrap(), "1-2");
        assert_eq!(
            Spi::get_one::<String>(
                "SELECT start_sample||'-'||end_sample FROM morlet_time_to_samples(25600,0,0,39062)"
            )
            .unwrap()
            .unwrap(),
            "0-1"
        );
        assert_eq!(Spi::get_one::<String>("SELECT start_sample||'-'||end_sample FROM morlet_time_to_samples(100,5000000,9990000000,10010000000)").unwrap().unwrap(), "999-1001");
        assert_eq!(
            Spi::get_one::<String>("SELECT (morlet_sample_time_ns(25600,1000,3)=118187.5)::text")
                .unwrap()
                .unwrap(),
            "true"
        );
    }

    #[pg_test]
    fn time_to_samples_handles_differences_beyond_bigint() {
        // #677: valid timestamps whose difference exceeds bigint. Expected values from Python's Fraction and ceil.
        let q = |sql: &str| {
            Spi::get_one::<String>(&format!("SELECT start_sample||'-'||end_sample FROM {sql}"))
                .unwrap()
                .unwrap()
        };
        assert_eq!(q("morlet_time_to_samples(1,-8000000000000000000,8000000000000000000,8000000001000000000)"), "16000000000-16000000001");
        // an interval long before the origin clamps to (0,0)
        assert_eq!(q("morlet_time_to_samples(25600,8000000000000000000,-8000000000000000000,-7999999999999999999)"), "0-0");
        // exact sample boundaries across the whole bigint range: 78125 ns is exactly 2 periods of 25.6 kHz
        assert_eq!(
            q("morlet_time_to_samples(25600,-9223372036854775808,-9223372036854697683,9223372036854775807)"),
            "2-472236648286965"
        );
        assert_eq!(q("morlet_time_to_samples(25600,-9223372036854775808,-9223372036854697684,-9223372036854697683)"), "2-2");
    }

    #[pg_test(error = "the end sample of this time interval does not fit bigint")]
    fn time_to_samples_refuses_a_sample_beyond_bigint() {
        Spi::run("SELECT * FROM morlet_time_to_samples(1e10,-9223372036854775808,-9223372036854775808,9223372036854775807)").unwrap();
    }

    #[pg_test]
    fn time_to_samples_is_exact_at_sample_instants_of_slow_rates() {
        // #343: float8::numeric rounded 1/60 to 0.0166666666666667 (above 1/60), so the time of sample k mapped to
        // k + 1. Rates whose period is a whole number of seconds: sample k sits exactly at k * period.
        assert_eq!(
            Spi::get_one::<i64>(
                "SELECT count(*) FROM (VALUES (60::bigint),(7),(6),(3),(1)) p(period_s), generate_series(0,2000) k,
                   morlet_time_to_samples(1.0::float8/p.period_s, 0, k*p.period_s*1000000000, k*p.period_s*1000000000+1) t
                 WHERE t.start_sample <> k OR t.end_sample <> k + 1"
            )
            .unwrap(),
            Some(0)
        );
        // a time just before a sample instant still maps to that sample
        assert_eq!(Spi::get_one::<String>("SELECT start_sample||'-'||end_sample FROM morlet_time_to_samples(1.0::float8/60,0,59999999999,60000000000)").unwrap().unwrap(), "1-1");
    }

    fn acquisition_fixture() {
        // Two acquisitions a day apart; each: vib 1 kHz (offset 0) and current 100 Hz (offset 5 ms),
        // 20 s, blocks N1 [0,10 s) and N2 [10 s,20 s), one part each. A2's N1 vibration is louder.
        Spi::run("SELECT morlet_create_stream_collection('public','cell'); SELECT morlet_enable_context('cell'); SELECT morlet_enable_acquisitions('cell'); SELECT morlet_create_acquisition('cell',a,'M7',o::timestamptz) FROM (VALUES ('A1','2026-01-01 00:00Z'),('A2','2026-01-02 00:00Z')) v(a,o); SELECT morlet_start_recording('cell',a||'-'||c,r,c,'u','{}',512,256,'zscore','none') FROM (VALUES ('A1'),('A2')) x(a), (VALUES ('vib',1000.0),('cur',100.0)) y(c,r); SELECT morlet_append_chunk('cell',a||'-vib',0,ARRAY(SELECT (CASE WHEN a='A2' AND i<10000 THEN 3 ELSE 1 END)*sin(i/3.)+0.01*(i%5) FROM generate_series(0,19999) i)) FROM unnest(ARRAY['A1','A2']) a; SELECT morlet_append_chunk('cell',a||'-cur',0,ARRAY(SELECT 5+0.1*sin(i/7.)+0.001*(i%3) FROM generate_series(0,1999) i)) FROM unnest(ARRAY['A1','A2']) a; SELECT morlet_add_acquisition_channel('cell',a,a||'-vib','vib',0) FROM unnest(ARRAY['A1','A2']) a; SELECT morlet_add_acquisition_channel('cell',a,a||'-cur','cur',5000000,'wallclock',200000) FROM unnest(ARRAY['A1','A2']) a; SELECT morlet_add_acquisition_context('cell',a,'ctl',jsonb_build_array(jsonb_build_object('key','block','value','N1','t_start_ns',0,'t_end_ns',10000000000),jsonb_build_object('key','block','value','N2','t_start_ns',10000000000,'t_end_ns',20000000000),jsonb_build_object('key','part','value',a,'t_start_ns',0,'t_end_ns',20000000000),jsonb_build_object('key','tool_change','value',7,'t_start_ns',0))) FROM unnest(ARRAY['A1','A2']) a; SELECT morlet_build_context_segments('cell',r.recording_id,ARRAY['block'],ARRAY['part']) FROM cell r; SELECT morlet_build_context_values('cell',r.recording_id) FROM cell r").unwrap();
    }

    #[pg_test]
    fn acquisitions_align_channels_and_compare_side_by_side() {
        acquisition_fixture();
        // Context mapped per channel in its own samples.
        assert_eq!(Spi::get_one::<String>("SELECT string_agg(recording_id||':'||start_sample||'-'||end_sample,',' ORDER BY recording_id) FROM cell_ctx WHERE key='block' AND value='\"N1\"' AND recording_id LIKE 'A1-%'").unwrap().unwrap(), "A1-cur:0-1000,A1-vib:0-10000");
        // Identical retries are no-ops; a conflicting channel is an error elsewhere.
        assert_eq!(
            Spi::get_one::<bool>(
                "SELECT morlet_create_acquisition('cell','A1','M7','2026-01-01 00:00Z')"
            )
            .unwrap(),
            Some(false)
        );
        assert_eq!(Spi::get_one::<bool>("SELECT morlet_add_acquisition_channel('cell','A1','A1-cur','cur',5000000,'wallclock',200000)").unwrap(), Some(false));
        assert_eq!(Spi::get_one::<i64>("SELECT morlet_add_acquisition_context('cell','A1','ctl',jsonb_build_array(jsonb_build_object('key','block','value','N1','t_start_ns',0,'t_end_ns',10000000000),jsonb_build_object('key','block','value','N2','t_start_ns',10000000000,'t_end_ns',20000000000),jsonb_build_object('key','part','value','A1','t_start_ns',0,'t_end_ns',20000000000),jsonb_build_object('key','tool_change','value',7,'t_start_ns',0)))").unwrap(), Some(0));
        // One acquisition-time interval read from both channels.
        assert_eq!(Spi::get_one::<String>("SELECT string_agg(role||':'||start_sample||'-'||end_sample||':'||cardinality(samples),',' ORDER BY role) FROM morlet_read_acquisition('cell','A1',9990000000,10010000000)").unwrap().unwrap(), "cur:999-1001:2,vib:9990-10010:20");
        // The raw variant returns the same rows with the same samples as little-endian float64 bytes,
        // including an interval clamped at the recording's end and one with no sample on the slower channel.
        assert_eq!(Spi::get_one::<bool>("SELECT bool_and(ok) FROM (SELECT (SELECT array_agg(row(role,recording_id,sample_rate_hz,start_sample,end_sample,start_time_ns,samples)::text ORDER BY role) FROM morlet_read_acquisition('cell','A1',t0,t1)) IS NOT DISTINCT FROM (SELECT array_agg(row(role,recording_id,sample_rate_hz,start_sample,end_sample,start_time_ns,morlet_float8_from_le_bytes(samples))::text ORDER BY role) FROM morlet_read_acquisition_raw('cell','A1',t0,t1)) AS ok FROM (VALUES (9990000000::bigint,10010000000::bigint),(0,30000000),(19995000000,25000000000),(10000000000,10002000000)) v(t0,t1)) x").unwrap(), Some(true));
        assert_eq!(Spi::get_one::<String>("SELECT string_agg(role||':'||start_sample||'-'||end_sample||':'||length(samples),',' ORDER BY role) FROM morlet_read_acquisition_raw('cell','A1',10000000000,10002000000)").unwrap().unwrap(), "vib:10000-10002:16");
        // A2's N1 against A1's: vibration louder (std), current unchanged.
        assert_eq!(Spi::get_one::<String>("SELECT string_agg(role||':'||CASE role WHEN 'vib' THEN top_value ELSE '' END||':'||hist_n,',' ORDER BY role) FROM morlet_compare_acquisition('cell','A2','{\"block\":\"N1\"}','{\"part\":\"A2\"}',min_history=>1)").unwrap().unwrap(), "cur::1,vib:std:1");
        assert_eq!(Spi::get_one::<bool>("SELECT bool_and(CASE role WHEN 'vib' THEN score>1 ELSE score<0.1 END) FROM morlet_compare_acquisition('cell','A2','{\"block\":\"N1\"}','{\"part\":\"A2\"}',min_history=>1)").unwrap(), Some(true));
        assert_eq!(Spi::get_one::<String>("SELECT status FROM morlet_compare_acquisition('cell','A2','{\"block\":\"N9\"}','{\"part\":\"A2\"}') LIMIT 1").unwrap().unwrap(), "no_segment");
        // History before this point only: A1 (earlier) has none, A2 sees A1.
        assert_eq!(Spi::get_one::<String>("SELECT string_agg(coalesce(hist_n::text,'-')||':'||status,',' ORDER BY role) FROM morlet_compare_acquisition('cell','A1','{\"block\":\"N1\"}','{\"part\":\"A1\"}',min_history=>1,before_only=>true)").unwrap().unwrap(), "0:insufficient_history,0:insufficient_history");
        assert_eq!(Spi::get_one::<String>("SELECT string_agg(hist_n::text,',' ORDER BY role) FROM morlet_compare_acquisition('cell','A2','{\"block\":\"N1\"}','{\"part\":\"A2\"}',min_history=>1,before_only=>true)").unwrap().unwrap(), "1,1");
    }

    #[pg_test]
    fn level_track_filters_one_value_over_earlier_episodes() {
        acquisition_fixture();
        let seg = "(SELECT segment_id FROM cell_ctx_segments WHERE recording_id='A2-vib' AND context->>'block'='N1')";
        // Same machine, channel and block, earlier part first; the current channel is left out.
        assert_eq!(Spi::get_one::<String>(&format!("SELECT string_agg(episode||':'||(occurrence->>'part')||':'||status||':'||coalesce(hours_since_previous::text,'-')||':'||model,',' ORDER BY episode) FROM morlet_level_track('cell',{seg},0.01,0.04)")).unwrap().unwrap(), "1:A1:initialized:-:local-level-v1,2:A2:ok:24:local-level-v1");
        // Second episode: predicted variance 0.04 + 0.01*24, gain 0.28/0.32, on ln(std).
        assert_eq!(Spi::get_one::<bool>(&format!("WITH t AS (SELECT * FROM morlet_level_track('cell',{seg},0.01,0.04)), a AS (SELECT * FROM t WHERE episode=1), b AS (SELECT * FROM t WHERE episode=2)
            SELECT abs(a.y-ln(a.observed))<1e-12 AND a.level=a.y AND a.level_var=0.04 AND b.predicted_level=a.level
              AND abs(b.predicted_level_var-0.28)<1e-12 AND abs(b.innovation_var-0.32)<1e-12 AND abs(b.innovation-(b.y-a.y))<1e-12
              AND abs(b.level-(a.y+0.875*(b.y-a.y)))<1e-12 AND abs(b.level_var-0.28*0.04/0.32)<1e-12
              AND abs(b.standardized_innovation-b.innovation/sqrt(0.32))<1e-12 AND b.observed>2*a.observed FROM a, b")).unwrap(), Some(true));
        // transform none keeps the value; since_utc drops the earlier episode.
        assert_eq!(Spi::get_one::<bool>(&format!("SELECT bool_and(y=observed) FROM morlet_level_track('cell',{seg},0.01,0.04,transform=>'none')")).unwrap(), Some(true));
        assert_eq!(Spi::get_one::<String>(&format!("SELECT string_agg(status,',') FROM morlet_level_track('cell',{seg},0.01,0.04,since_utc=>'2026-01-01 12:00Z')")).unwrap().unwrap(), "initialized");
        // Invalid configurations and a segment before since_utc are errors.
        Spi::run(r#"DO $$ DECLARE s bigint; a text; failed int:=0; BEGIN
            SELECT segment_id INTO s FROM cell_ctx_segments WHERE recording_id='A2-vib' AND context->>'block'='N1';
            FOREACH a IN ARRAY ARRAY['-1,0.04','0.01,0','''NaN'',0.04','0.01,0.04,value_name=>''nope''','0.01,0.04,transform=>''sqrt''',
                '0.01,0.04,max_candidates=>1','0.01,0.04,since_utc=>''2026-01-03 00:00Z'''] LOOP
              BEGIN EXECUTE 'SELECT * FROM morlet_level_track(''cell'','||s||','||a||')';
              EXCEPTION WHEN others THEN failed:=failed+1; END;
            END LOOP;
            IF failed<>7 THEN RAISE EXCEPTION 'only % of 7 invalid calls failed',failed; END IF; END $$"#).unwrap();
    }

    #[pg_test]
    fn acquisition_segments_trim_edges_and_select_score_values() {
        acquisition_fixture();
        // Current logger: 0.2 ms uncertainty at 100 Hz -> 1 sample trimmed at each end; vib exact.
        assert_eq!(Spi::get_one::<i64>("SELECT morlet_build_acquisition_segments('cell','A1',ARRAY['block'],ARRAY['part'])").unwrap(), Some(2));
        assert_eq!(Spi::get_one::<String>("SELECT string_agg(start_sample||'-'||end_sample,',' ORDER BY start_sample) FROM cell_ctx_segments WHERE recording_id='A1-cur' AND spec ? 'trim_samples'").unwrap().unwrap(), "1-999,1001-1999");
        assert_eq!(Spi::get_one::<i64>("SELECT count(*) FROM cell_ctx_values v JOIN cell_ctx_segments s USING (segment_id) WHERE s.recording_id='A1-cur' AND s.spec ? 'trim_samples'").unwrap(), Some(2));
        // score_values selects the values behind the score.
        assert_eq!(Spi::get_one::<String>("SELECT top_value FROM morlet_compare_summary('cell',(SELECT segment_id FROM cell_ctx_segments WHERE recording_id='A2-vib' AND context->>'block'='N1'),min_history=>1,score_values=>ARRAY['p75'])").unwrap().unwrap(), "p75");
    }

    #[pg_test(
        error = "score_values must be a non-empty subset of {duration_s,mean,std,rms,p75,peak_abs,crest,kurtosis}"
    )]
    fn score_values_are_validated() {
        acquisition_fixture();
        Spi::run("SELECT * FROM morlet_compare_summary('cell',(SELECT min(segment_id) FROM cell_ctx_segments),score_values=>ARRAY['level'])").unwrap();
    }

    #[pg_test(
        error = "recording A1-vib already belongs to an acquisition with different attributes"
    )]
    fn acquisition_channel_conflict_is_an_error() {
        acquisition_fixture();
        Spi::run("SELECT morlet_add_acquisition_channel('cell','A2','A1-vib','vib',0)").unwrap();
    }

    #[pg_test(
        error = "before_only needs the segment's recording in an acquisition with origin_utc"
    )]
    fn before_only_needs_an_acquisition() {
        acquisition_fixture();
        Spi::run("SELECT morlet_start_recording('cell','loose',1000,'vib','u','{}',512,256,'zscore','none'); SELECT morlet_append_chunk('cell','loose',0,array_fill(1.0::float8,ARRAY[100])); SELECT morlet_add_context('cell','l1','[{\"recording_id\":\"loose\",\"key\":\"block\",\"value\":\"N1\",\"start_sample\":0,\"end_sample\":100}]'); SELECT morlet_build_context_segments('cell','loose',ARRAY['block']); SELECT morlet_build_context_values('cell','loose'); SELECT * FROM morlet_compare_summary('cell',(SELECT segment_id FROM cell_ctx_segments WHERE recording_id='loose'),before_only=>true)").unwrap();
    }

    #[pg_test(error = "context batch b1 already exists with different rows")]
    fn context_batch_retry_must_be_identical() {
        context_fixture();
        Spi::run("SELECT morlet_add_context('mill','b1','[{\"recording_id\":\"r1\",\"key\":\"program\",\"value\":\"P2\",\"start_sample\":0,\"end_sample\":30000}]')").unwrap();
    }

    // Time anchors (#393, #383). Expected values come from integer arithmetic here (i128, brute force over samples),
    // not from the SQL under test.
    const ANCHOR_S: i128 = 1_700_000_000_000_000_000; // start_ns of the fixture recordings
    const MS: i128 = 1_000_000;

    fn anchor_fixture() {
        Spi::run("SELECT morlet_create_stream_collection('public','ta');
            SELECT morlet_start_recording('ta',r,1000,'x','g',jsonb_build_object('start_ns','1700000000000000000'))
              FROM unnest(ARRAY['drift','blocks','plain']) r;
            SELECT morlet_enable_time_anchors('ta');").unwrap();
    }

    fn anchor_rows(rows: &[(&str, i64, i128, i64, &str, bool)]) -> String {
        let items: Vec<String> = rows.iter().map(|(r, n, t, u, s, b)| format!(
            "{{\"recording_id\":\"{r}\",\"sample_offset\":{n},\"utc_ns\":\"{t}\",\"uncertainty_ns\":{u},\"source\":\"{s}\",\"break_before\":{b}}}")).collect();
        format!("[{}]", items.join(","))
    }

    fn yes(sql: &str) -> bool {
        Spi::get_one::<bool>(sql).unwrap().unwrap_or(false)
    }

    /// The samples n in 0..limit whose time t(n) lies in [a, b), as maximal contiguous ranges (brute force).
    fn ranges_by_brute_force(t: impl Fn(i128) -> i128, a: i128, b: i128, limit: i128) -> String {
        let mut out = vec![];
        let mut cur: Option<(i128, i128)> = None;
        for n in 0..limit {
            let inside = t(n) >= a && t(n) < b;
            match (inside, cur) {
                (true, Some((s, e))) if e == n => cur = Some((s, n + 1)),
                (true, Some(c)) => {
                    out.push(c);
                    cur = Some((n, n + 1));
                }
                (true, None) => cur = Some((n, n + 1)),
                (false, _) => {}
            }
        }
        out.extend(cur);
        out.iter()
            .map(|(s, e)| format!("{s}-{e}"))
            .collect::<Vec<_>>()
            .join(",")
    }

    fn sql_ranges(rid: &str, a: i128, b: i128) -> String {
        Spi::get_one::<String>(&format!("SELECT coalesce(string_agg(start_sample||'-'||end_sample,',' ORDER BY start_sample),'')
            FROM morlet_utc_to_samples('ta','{rid}',{a},{b})")).unwrap().unwrap()
    }

    #[pg_test]
    fn time_anchors_map_a_drifting_clock_exactly() {
        anchor_fixture();
        // the clock runs 1.6% slow: 10000 samples at a declared 1 kHz take 10.016 s
        let rows = anchor_rows(&[
            ("drift", 0, ANCHOR_S, 0, "pps", false),
            ("drift", 10000, ANCHOR_S + 10_016 * MS, 0, "pps", false),
        ]);
        assert_eq!(
            Spi::get_one::<i64>(&format!(
                "SELECT morlet_add_time_anchors('ta','d1','{rows}')"
            ))
            .unwrap(),
            Some(2)
        );
        assert_eq!(
            Spi::get_one::<i64>(&format!(
                "SELECT morlet_add_time_anchors('ta','d1','{rows}')"
            ))
            .unwrap(),
            Some(0)
        );
        let t = |n: i128| ANCHOR_S + n * 10_016 * MS / 10_000; // exact for every integer n
                                                               // sample to time, between the anchors and extrapolated after them
        assert!(yes(&format!("SELECT utc_ns={} AND basis='anchors' AND NOT extrapolated AND uncertainty_ns=1000000 AND NOT assumes_linear_clock
            FROM morlet_sample_utc('ta','drift',5000)", t(5000)))); // 2·1e-4·5000 samples·1 ms
        assert!(yes(&format!(
            "SELECT utc_ns={} AND extrapolated FROM morlet_sample_utc('ta','drift',12000)",
            t(12000)
        )));
        // time to sample: the first sample at or after t, exact at the anchors and one ns either side of a sample
        for off in [
            0,
            1,
            5_008 * MS,
            5_008 * MS + 1,
            5_008 * MS - 1,
            3_333_333_333,
            10_016 * MS,
            11_000 * MS + 7,
        ] {
            let tt = ANCHOR_S + off;
            let expected = (0..20_000).find(|&n| t(n) >= tt).unwrap();
            assert_eq!(
                Spi::get_one::<i64>(&format!(
                    "SELECT sample FROM morlet_utc_to_sample('ta','drift',{tt})"
                ))
                .unwrap(),
                Some(expected as i64),
                "offset {off}"
            );
        }
        for (a, b) in [
            (0, 100 * MS),
            (1_234_567, 9_876_543_210),
            (5_008 * MS, 5_008 * MS),
            (10_000 * MS, 11_000 * MS),
        ] {
            assert_eq!(
                sql_ranges("drift", ANCHOR_S + a, ANCHOR_S + b),
                ranges_by_brute_force(t, ANCHOR_S + a, ANCHOR_S + b, 20_000),
                "[{a}, {b})"
            );
        }
        // a recording without anchors keeps start + declared rate, with no claimed bound
        assert!(yes(&format!("SELECT utc_ns={} AND basis='start+rate' AND uncertainty_ns IS NULL FROM morlet_sample_utc('ta','plain',5000)",
            ANCHOR_S + 5_000 * MS)));
        assert_eq!(
            Spi::get_one::<String>("SELECT morlet_time_axis_version('ta','plain')")
                .unwrap()
                .as_deref(),
            Some("start+rate")
        );
        // retracting every anchor restores today's mapping exactly
        let v = Spi::get_one::<String>("SELECT morlet_time_axis_version('ta','drift')")
            .unwrap()
            .unwrap();
        assert!(v.starts_with("anchors:"));
        Spi::run("SELECT morlet_revise_time_anchor('ta',anchor_id,retract=>true) FROM ta_time_anchors WHERE recording_id='drift' ORDER BY anchor_id").unwrap();
        assert!(yes(&format!(
            "SELECT utc_ns={} AND basis='start+rate' FROM morlet_sample_utc('ta','drift',5000)",
            ANCHOR_S + 5_000 * MS
        )));
        assert_eq!(
            Spi::get_one::<String>("SELECT morlet_time_axis_version('ta','drift')")
                .unwrap()
                .as_deref(),
            Some("start+rate")
        );
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM ta_time_anchors WHERE recording_id='drift'")
                .unwrap(),
            Some(4)
        ); // kept
    }

    #[pg_test]
    fn time_anchors_with_breaks_map_block_stamped_time_exactly() {
        // #383: blocks of 100 samples at 1 kHz; block 1 starts 13 ms late, block 2 starts 5 ms before block 1 ends.
        anchor_fixture();
        let starts: [(i128, i128); 3] = [(0, 0), (100, 113 * MS), (200, 208 * MS)];
        let rows = anchor_rows(&[
            ("blocks", 0, ANCHOR_S, 0, "daq-timestamps", false),
            (
                "blocks",
                100,
                ANCHOR_S + 113 * MS,
                0,
                "daq-timestamps",
                true,
            ),
            (
                "blocks",
                200,
                ANCHOR_S + 208 * MS,
                0,
                "daq-timestamps",
                true,
            ),
        ]);
        Spi::run(&format!(
            "SELECT morlet_add_time_anchors('ta','b1','{rows}')"
        ))
        .unwrap();
        let t = |n: i128| {
            let &(nb, tb) = starts.iter().rev().find(|(nb, _)| *nb <= n).unwrap();
            ANCHOR_S + tb + (n - nb) * MS
        };
        // exact lookup at every block start (#383's done-when)
        for (nb, tb) in starts {
            assert!(
                yes(&format!(
                    "SELECT bool_or(sample={nb}) FROM morlet_utc_to_sample('ta','blocks',{})",
                    ANCHOR_S + tb
                )),
                "block at {nb}"
            );
        }
        // inside the forward jump: the first sample of the later block, marked as a gap
        assert!(yes(&format!("SELECT sample=100 AND gap AND NOT ambiguous FROM morlet_utc_to_sample('ta','blocks',{})", ANCHOR_S + 105 * MS)));
        assert!(yes(&format!(
            "SELECT sample=100 AND NOT gap FROM morlet_utc_to_sample('ta','blocks',{})",
            ANCHOR_S + 113 * MS
        )));
        // after the backward step a time has two samples; both are returned, marked ambiguous
        assert_eq!(Spi::get_one::<String>(&format!("SELECT string_agg(sample||':'||ambiguous,',' ORDER BY sample) FROM morlet_utc_to_sample('ta','blocks',{})",
            ANCHOR_S + 208 * MS)).unwrap().as_deref(), Some("195:true,200:true"));
        assert!(yes(&format!(
            "SELECT bool_and(ambiguous) FROM morlet_utc_to_samples('ta','blocks',{},{})",
            ANCHOR_S + 208 * MS,
            ANCHOR_S + 210 * MS
        )));
        // adjacent sample ranges from two blocks whose times overlap still mark the range ambiguous (review)
        assert_eq!(
            Spi::get_one::<String>(&format!(
                "SELECT string_agg(start_sample||'-'||end_sample||':'||ambiguous,',') FROM morlet_utc_to_samples('ta','blocks',{},{})",
                ANCHOR_S + 205 * MS,
                ANCHOR_S + 213 * MS
            ))
            .unwrap()
            .as_deref(),
            Some("192-205:true")
        );
        for (a, b) in [
            (208 * MS, 210 * MS),
            (0, 400 * MS),
            (99 * MS, 114 * MS),
            (100 * MS, 113 * MS),
            (150 * MS + 1, 290 * MS - 1),
        ] {
            assert_eq!(
                sql_ranges("blocks", ANCHOR_S + a, ANCHOR_S + b),
                ranges_by_brute_force(t, ANCHOR_S + a, ANCHOR_S + b, 400),
                "[{a}, {b})"
            );
        }
        // inside a one-anchor segment: the declared rate from its anchor, bound u + ρ·period·d = 1e-4 · 1 ms · 50
        assert!(yes(&format!("SELECT utc_ns={} AND segment=1 AND extrapolated AND uncertainty_ns=5000 FROM morlet_sample_utc('ta','blocks',150)", t(150))));
        // an estimate carries no default bound
        Spi::run(&format!(
            "SELECT morlet_add_time_anchors('ta','e1','{}')",
            anchor_rows(&[("plain", 0, ANCHOR_S, 0, "estimate:xcorr", false)])
        ))
        .unwrap();
        assert!(yes(
            "SELECT assumes_linear_clock FROM morlet_sample_utc('ta','plain',10)"
        ));
    }

    /// Randomized consistency of the time-anchor mapping (seeded, deterministic): drifting clocks with forward,
    /// zero and backward breaks. Properties checked without the model's internals: every anchor maps exactly both
    /// ways; the floor of every sample's time maps back to a candidate set containing that sample; and the ranges of
    /// morlet_utc_to_samples equal a brute-force filter of every sample's time (morlet_sample_utc).
    #[pg_test]
    fn time_anchor_mapping_is_consistent_on_random_clocks() {
        anchor_fixture();
        let mut state: u64 = 0x5eed_0393;
        let mut next = |m: u64| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) % m
        };
        for case in 0..4 {
            let rid = format!("rnd{case}");
            Spi::run(&format!("SELECT morlet_start_recording('ta','{rid}',1000,'x','g',jsonb_build_object('start_ns','1700000000000000000'))")).unwrap();
            let (mut n, mut t) = (next(40) as i64, ANCHOR_S + next(1000) as i128 * 1000);
            let mut rows = vec![];
            for k in 0..15 {
                // anchors 4 and 8 are always a zero and a backward step; others break at random
                let brk = k == 4 || k == 8 || (k > 0 && next(10) < 3);
                if k > 0 {
                    let step = 5 + next(60) as i64;
                    let nominal = step as i128 * MS;
                    if k == 4 {
                        // the stamp stands still: the block starts at the previous anchor's time
                    } else if k == 8 {
                        t -= 7 * MS; // the stamp steps back 7 ms below the previous anchor's time
                    } else if brk {
                        // a block start: anywhere from 20 ms early (backward) to 20 ms late, zero steps included
                        t = t + nominal - 20 * MS + next(41) as i128 * MS;
                    } else {
                        // the same clock running up to 2% fast or slow, never standing still
                        t += nominal + (nominal * (next(4001) as i128 - 2000)) / 100_000;
                    }
                    n += step;
                }
                rows.push((rid.clone(), n, t, next(2000) as i64, "pps", brk));
            }
            let last = n + 60;
            let refs: Vec<(&str, i64, i128, i64, &str, bool)> = rows
                .iter()
                .map(|r| (r.0.as_str(), r.1, r.2, r.3, r.4, r.5))
                .collect();
            Spi::run(&format!(
                "SELECT morlet_add_time_anchors('ta','r{case}','{}')",
                anchor_rows(&refs)
            ))
            .unwrap();
            Spi::run(&format!(
                "DROP TABLE IF EXISTS pg_temp.tn; CREATE TEMP TABLE tn AS SELECT n, s.utc_ns AS t
                FROM generate_series(0,{last}) n, LATERAL morlet_sample_utc('ta','{rid}',n) s"
            ))
            .unwrap();
            // 1. exact at every anchor, both ways
            for r in &rows {
                let (an, at) = (r.1, r.2);
                assert!(
                    yes(&format!("SELECT t={at} FROM tn WHERE n={an}")),
                    "case {case}: T({an})"
                );
                assert!(
                    yes(&format!(
                        "SELECT bool_or(sample={an}) FROM morlet_utc_to_sample('ta','{rid}',{at})"
                    )),
                    "case {case}: n({at})"
                );
            }
            // 2. the floor of a sample's time maps back to that sample (among the candidates); every third sample
            assert_eq!(Spi::get_one::<i64>(&format!("SELECT count(*) FROM tn WHERE n>0 AND n%3=0 AND NOT EXISTS(
                SELECT 1 FROM morlet_utc_to_sample('ta','{rid}',floor(tn.t)) c WHERE c.sample=tn.n)")).unwrap(), Some(0), "case {case}");
            // 3. time ranges equal the brute-force filter, for random intervals inside the anchored span
            let (t0, t1) = (rows[0].2, rows.iter().map(|r| r.2).max().unwrap());
            for _ in 0..40 {
                let a = t0 - 50 * MS + (next(((t1 - t0) / 1000) as u64 + 1) as i128) * 1000;
                let b = a + next(80) as i128 * MS + next(1000) as i128;
                let brute = Spi::get_one::<String>(&format!("WITH s AS (SELECT n FROM tn WHERE t>={a} AND t<{b}),
                    g AS (SELECT n, n-row_number() OVER (ORDER BY n) AS k FROM s)
                    SELECT coalesce(string_agg(lo||'-'||hi,',' ORDER BY lo),'') FROM (SELECT min(n) AS lo, max(n)+1 AS hi FROM g GROUP BY k) r")).unwrap().unwrap();
                assert_eq!(sql_ranges(&rid, a, b), brute, "case {case}: [{a}, {b})");
            }
        }
    }

    /// #546: morlet_sample_utc looks up the piece of a sample locally (the anchor at or before it and its neighbours).
    /// On random clocks with breaks, estimate sources, revisions, retractions and every ρ source, it returns exactly
    /// the row of the piece list (morlet_time_pieces) for every sample, compared as text so numeric scale counts too.
    #[pg_test]
    fn time_anchor_local_lookup_equals_the_piece_list() {
        anchor_fixture();
        let mut state: u64 = 0x5eed_0546;
        let mut next = |m: u64| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) % m
        };
        // the reference: the piece list, filtered as morlet_sample_utc was before #546
        let mismatches = |rid: &str, last: i64, rho: &str| {
            Spi::get_one::<i64>(&format!(
                "WITH o AS (SELECT n, (SELECT ROW(p.t_ref+(n-p.n_ref)*p.dt/p.dn,
                    morlet_piece_uncertainty(p.kind,n,p.n_ref,p.u_ref,p.na,p.nb,p.ua,p.ub,p.rho_used,p.period_ns),
                    CASE WHEN p.kind='start+rate' THEN 'start+rate' ELSE 'anchors' END,
                    p.kind<>'start+rate' AND p.rho_used IS NULL,p.kind IN ('before','after') AND n<>p.n_ref,p.segment)::text
                  FROM morlet_time_pieces('ta','{rid}',{rho}) p WHERE p.lo<=n AND (p.hi IS NULL OR n<p.hi)) AS v
                  FROM generate_series(0,{last}::bigint) n),
                s AS (SELECT n, (SELECT ROW(x.*)::text FROM morlet_sample_utc('ta','{rid}',n,{rho}) x) AS v
                  FROM generate_series(0,{last}::bigint) n)
                SELECT count(*) FROM o JOIN s USING (n) WHERE o.v IS DISTINCT FROM s.v OR o.v IS NULL"
            ))
            .unwrap()
            .unwrap()
        };
        for case in 0..6 {
            let rid = format!("loc{case}");
            let meta = if case == 5 {
                ",'time_axis',jsonb_build_object('rho',0.002)"
            } else {
                ""
            };
            Spi::run(&format!("SELECT morlet_start_recording('ta','{rid}',1000,'x','g',jsonb_build_object('start_ns','1700000000000000000'{meta}))")).unwrap();
            let count = if case == 4 { 1 } else { 12 + next(8) as usize };
            let (mut n, mut t) = (
                if case == 0 { 0 } else { next(40) as i64 },
                ANCHOR_S + next(1000) as i128 * 1000,
            );
            let mut rows = vec![];
            for k in 0..count {
                // the first anchor's break starts no segment; later ones break at random, some stepping back
                let brk = if k == 0 { next(2) == 0 } else { next(10) < 4 };
                if k > 0 {
                    let step = 5 + next(60) as i64;
                    let nominal = step as i128 * MS;
                    t = if brk {
                        t + nominal - 20 * MS + next(41) as i128 * MS
                    } else {
                        t + nominal + (nominal * (next(4001) as i128 - 2000)) / 100_000
                    };
                    n += step;
                }
                let source = if next(5) == 0 { "estimate:ntp" } else { "pps" };
                rows.push((rid.clone(), n, t, next(2000) as i64, source, brk));
            }
            let last = n + 80;
            let refs: Vec<(&str, i64, i128, i64, &str, bool)> = rows
                .iter()
                .map(|r| (r.0.as_str(), r.1, r.2, r.3, r.4, r.5))
                .collect();
            Spi::run(&format!(
                "SELECT morlet_add_time_anchors('ta','l{case}','{}')",
                anchor_rows(&refs)
            ))
            .unwrap();
            if count > 3 {
                // revisions stay in the table, superseded: a new uncertainty and source, and a retracted anchor that
                // starts no segment (so the order check still holds)
                let k = 1 + next(count as u64 - 2) as i64;
                Spi::run(&format!(
                    "SELECT morlet_revise_time_anchor('ta',(SELECT anchor_id FROM ta_time_anchors
                    WHERE recording_id='{rid}' AND sample_offset={} AND supersedes IS NULL),
                    '{{\"uncertainty_ns\":77,\"source\":\"estimate:gps\"}}')",
                    rows[k as usize].1
                ))
                .unwrap();
                if let Some(r) = rows[1..count - 1]
                    .iter()
                    .find(|r| !r.5 && r.1 != rows[k as usize].1)
                {
                    Spi::run(&format!("SELECT morlet_revise_time_anchor('ta',(SELECT anchor_id FROM ta_time_anchors
                        WHERE recording_id='{rid}' AND sample_offset={} AND supersedes IS NULL),retract=>true)", r.1)).unwrap();
                }
            }
            for rho in ["NULL", "0", "0.001"] {
                assert_eq!(mismatches(&rid, last, rho), 0, "case {case}, rho {rho}");
            }
        }
        // without anchors: start and rate; without a start time either: no row on both paths
        assert_eq!(mismatches("plain", 50, "NULL"), 0);
        Spi::run("SELECT morlet_start_recording('ta','nostart',1000,'x','g','{}')").unwrap();
        assert!(yes(
            "SELECT NOT EXISTS(SELECT 1 FROM generate_series(0,20::bigint) n,
            LATERAL morlet_sample_utc('ta','nostart',n) s)"
        ));
    }

    /// Review findings on the first version: a slope change inside a segment is not a gap; the anchor's own sample
    /// is not extrapolated; direct SQL keeps the rules (order checked, rows append-only, the cascade allowed); a
    /// malformed clock bound in the metadata is an error, not a silent default; revision batch ids are reserved.
    #[pg_test]
    fn time_anchors_hold_their_rules_beyond_the_happy_path() {
        anchor_fixture();
        let err = |q: &str| {
            Spi::get_one::<String>(&format!(
                "SELECT pg_temp.ta_err2({})",
                pgrx::spi::quote_literal(q)
            ))
            .unwrap()
            .unwrap()
        };
        Spi::run(
            "CREATE FUNCTION pg_temp.ta_err2(q text) RETURNS text LANGUAGE plpgsql AS $$
            BEGIN EXECUTE q; RETURN ''; EXCEPTION WHEN OTHERS THEN RETURN SQLERRM; END $$",
        )
        .unwrap();
        // the slope drops from 10 to 2 ns per sample at sample 10: time 95 ns is sample 10, inside the segment
        Spi::run(&format!(
            "SELECT morlet_add_time_anchors('ta','s1','{}')",
            anchor_rows(&[
                ("plain", 0, ANCHOR_S, 0, "pps", false),
                ("plain", 10, ANCHOR_S + 100, 0, "pps", false),
                ("plain", 20, ANCHOR_S + 120, 0, "pps", false)
            ])
        ))
        .unwrap();
        assert!(yes(&format!(
            "SELECT sample=10 AND NOT gap FROM morlet_utc_to_sample('ta','plain',{})",
            ANCHOR_S + 95
        )));
        assert!(yes(
            "SELECT NOT extrapolated FROM morlet_sample_utc('ta','plain',20)"
        )); // the last anchor itself
        assert!(yes(
            "SELECT extrapolated FROM morlet_sample_utc('ta','plain',21)"
        ));
        // direct SQL
        assert_eq!(err(&format!("INSERT INTO ta_time_anchors(recording_id,sample_offset,utc_ns,uncertainty_ns,source,batch_id) VALUES ('plain',30,{},0,'pps','x')", ANCHOR_S + 50)),
            format!("recording plain: time anchor at sample 30 ({} ns) does not follow the one at sample 20 ({} ns) in time; mark a clock step with break_before", ANCHOR_S + 50, ANCHOR_S + 120));
        assert_eq!(
            err("UPDATE ta_time_anchors SET utc_ns=utc_ns+1"),
            "time anchors are append-only: revise or retract with morlet_revise_time_anchor"
        );
        assert_eq!(
            err("DELETE FROM ta_time_anchors"),
            "time anchors are append-only: revise or retract with morlet_revise_time_anchor"
        );
        assert_eq!(
            err("TRUNCATE ta_time_anchors"),
            "time anchors are append-only: revise or retract with morlet_revise_time_anchor"
        );
        Spi::run("DELETE FROM ta WHERE recording_id='plain'").unwrap(); // the cascade is allowed
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM ta_time_anchors").unwrap(),
            Some(0)
        );
        // a malformed clock bound in the metadata
        Spi::run("SELECT morlet_start_recording('ta','badrho',1000,'x','g','{\"start_ns\":\"1700000000000000000\",\"time_axis\":{\"rho\":-0.5}}')").unwrap();
        Spi::run(&format!(
            "SELECT morlet_add_time_anchors('ta','s2','{}')",
            anchor_rows(&[("badrho", 0, ANCHOR_S, 0, "pps", false)])
        ))
        .unwrap();
        assert_eq!(
            err("SELECT * FROM morlet_sample_utc('ta','badrho',5)"),
            "recording badrho: metadata time_axis.rho must be a number in [0, 1)"
        );
        // reserved batch ids, and JSON types
        assert!(err(&format!(
            "SELECT morlet_add_time_anchors('ta','revision:1','{}')",
            anchor_rows(&[("drift", 0, ANCHOR_S, 0, "pps", false)])
        ))
        .contains("reserved for revisions"));
        assert!(err(r#"SELECT morlet_add_time_anchors('ta','n1','[{"recording_id":7,"sample_offset":0,"utc_ns":1,"uncertainty_ns":0,"source":"pps"}]')"#).starts_with("every time anchor needs"));
    }

    #[pg_test(
        error = "recording blocks: time anchor at sample 200 (1700000000208000000 ns) does not follow the one at sample 100 (1700000000213000000 ns) in time; mark a clock step with break_before"
    )]
    fn time_anchors_refuse_a_backward_step_without_a_break() {
        anchor_fixture();
        Spi::run(&format!(
            "SELECT morlet_add_time_anchors('ta','b1','{}')",
            anchor_rows(&[
                (
                    "blocks",
                    100,
                    ANCHOR_S + 213 * MS,
                    0,
                    "daq-timestamps",
                    false
                ),
                (
                    "blocks",
                    200,
                    ANCHOR_S + 208 * MS,
                    0,
                    "daq-timestamps",
                    false
                )
            ])
        ))
        .unwrap();
    }

    #[pg_test(error = "time anchor batch d1 already exists with different rows")]
    fn time_anchor_batch_retry_must_be_identical() {
        anchor_fixture();
        Spi::run(&format!(
            "SELECT morlet_add_time_anchors('ta','d1','{}')",
            anchor_rows(&[("drift", 0, ANCHOR_S, 0, "pps", false)])
        ))
        .unwrap();
        Spi::run(&format!(
            "SELECT morlet_add_time_anchors('ta','d1','{}')",
            anchor_rows(&[("drift", 0, ANCHOR_S + 1, 0, "pps", false)])
        ))
        .unwrap();
    }

    #[pg_test(error = "recording drift: two active time anchors at sample 0")]
    fn time_anchors_refuse_a_second_time_for_one_sample() {
        anchor_fixture();
        Spi::run(&format!(
            "SELECT morlet_add_time_anchors('ta','d1','{}')",
            anchor_rows(&[("drift", 0, ANCHOR_S, 0, "pps", false)])
        ))
        .unwrap();
        Spi::run(&format!(
            "SELECT morlet_add_time_anchors('ta','d2','{}')",
            anchor_rows(&[("drift", 0, ANCHOR_S + 5, 0, "pps", false)])
        ))
        .unwrap();
    }

    #[pg_test]
    fn time_mapping_falls_back_to_start_and_rate_without_an_anchor_table() {
        // #562: morlet_time_pieces read r.count from a record never assigned when the collection had no anchor
        // table, so every mapping function failed there instead of using start time and rate. Each state on its
        // own: no table, an empty table, anchors, every anchor retracted.
        Spi::run(
            "SELECT morlet_create_stream_collection('public','tp');
            SELECT morlet_start_recording('tp','r',1000,'x','u','{\"start_ns\":0}')",
        )
        .unwrap();
        let mapping = || {
            Spi::get_one::<String>(
                "SELECT (SELECT utc_ns::bigint||' '||basis FROM morlet_sample_utc('tp','r',10))
            ||' | '||(SELECT sample||' '||basis FROM morlet_utc_to_sample('tp','r',7000000))
            ||' | '||(SELECT string_agg(start_sample||'-'||end_sample||' '||basis,',')
                      FROM morlet_utc_to_samples('tp','r',5000000,7000000))",
            )
            .unwrap()
            .unwrap()
        };
        let plain = "10000000 start+rate | 7 start+rate | 5-7 start+rate";
        assert_eq!(mapping(), plain, "no anchor table");
        Spi::run("SELECT morlet_enable_time_anchors('tp')").unwrap();
        assert_eq!(mapping(), plain, "an empty anchor table");
        let rows = anchor_rows(&[("r", 0, MS, 0, "pps", false)]);
        Spi::run(&format!(
            "SELECT morlet_add_time_anchors('tp','b1','{rows}')"
        ))
        .unwrap();
        assert_eq!(
            mapping(),
            "11000000 anchors | 6 anchors | 4-6 anchors",
            "one anchor: sample 0 at 1 ms"
        );
        Spi::run(
            "SELECT morlet_revise_time_anchor('tp',anchor_id,retract=>true) FROM tp_time_anchors",
        )
        .unwrap();
        assert_eq!(mapping(), plain, "every anchor retracted");
    }

    fn time_anchor_tenant_check(anchors_first: bool) {
        tenant_fixture();
        if anchors_first {
            Spi::run("SELECT morlet_enable_time_anchors('ten'); SELECT morlet_enable_row_security('ten')").unwrap();
        } else {
            Spi::run("SELECT morlet_enable_row_security('ten'); SELECT morlet_enable_time_anchors('ten')").unwrap();
        }
        Spi::run(r#"CREATE FUNCTION pg_temp.ta_err(q text) RETURNS text LANGUAGE plpgsql AS $$
              BEGIN EXECUTE q; RETURN ''; EXCEPTION WHEN OTHERS THEN RETURN SQLERRM; END $$;
            SELECT morlet_add_time_anchors('ten','owner',
              '[{"recording_id":"a1","sample_offset":0,"utc_ns":1,"uncertainty_ns":0,"source":"pps"},
                {"recording_id":"b1","sample_offset":0,"utc_ns":1,"uncertainty_ns":0,"source":"pps"}]');
            GRANT SELECT ON ten TO morlet_tenant_a; GRANT SELECT, INSERT ON ten_time_anchors TO morlet_tenant_a;
            SET LOCAL ROLE morlet_tenant_a"#).unwrap();
        assert!(yes(
            "SELECT relrowsecurity FROM pg_class WHERE relname='ten_time_anchors'"
        ));
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM ten_time_anchors WHERE recording_id='b1'")
                .unwrap(),
            Some(0)
        );
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM ten_time_anchors WHERE recording_id='a1'")
                .unwrap(),
            Some(1)
        );
        let err = |q: &str| {
            Spi::get_one::<String>(&format!(
                "SELECT pg_temp.ta_err({})",
                pgrx::spi::quote_literal(q)
            ))
            .unwrap()
            .unwrap()
        };
        assert_eq!(
            err(
                r#"SELECT morlet_add_time_anchors('ten','t1','[{"recording_id":"b1","sample_offset":5,"utc_ns":9,"uncertainty_ns":0,"source":"pps"}]')"#
            ),
            "recording b1 does not exist or is not visible"
        );
        assert_eq!(err("INSERT INTO ten_time_anchors(recording_id,sample_offset,utc_ns,uncertainty_ns,source,batch_id) VALUES ('b1',5,9,0,'pps','x')"),
            "new row violates row-level security policy for table \"ten_time_anchors\"");
        assert_eq!(
            err("SELECT * FROM morlet_sample_utc('ten','b1',0)"),
            "recording b1 does not exist or is not visible"
        );
    }

    /// Row security, anchors enabled first: a tenant sees only its recordings' anchors and cannot write to a hidden one.
    #[pg_test]
    fn row_security_covers_time_anchors_enabled_first() {
        time_anchor_tenant_check(true);
    }

    /// Row security, anchors enabled later: the new table follows at once.
    #[pg_test]
    fn row_security_covers_time_anchors_enabled_later() {
        time_anchor_tenant_check(false);
    }

    #[pg_test(
        error = "overlapping context intervals for key block in recording r1 (ctx_id 3 and 8)"
    )]
    fn context_rejects_overlapping_intervals_of_one_key() {
        context_fixture();
        Spi::run("SELECT morlet_add_context('mill','b2','[{\"recording_id\":\"r1\",\"key\":\"block\",\"value\":\"N3\",\"start_sample\":15000,\"end_sample\":16000}]')").unwrap();
    }

    #[pg_test]
    fn history_counts_independent_observations_only() {
        // #224: segments of one interval built with several specs must not count as their own history.
        Spi::run(
            "SELECT morlet_create_stream_collection('public','s'); SELECT morlet_enable_context('s');
             SELECT morlet_start_recording('s','r',1000,'x','g');
             SELECT morlet_append_chunk('s','r',0,ARRAY(SELECT sin(i/7.0) FROM generate_series(0,2047) i));
             SELECT morlet_add_context('s','b1',jsonb_build_array(jsonb_build_object('recording_id','r','key','state',
               'value','cut','start_sample',0,'end_sample',2048)));
             SELECT morlet_build_context_segments('s','r',ARRAY['state'],min_samples=>k) FROM generate_series(1,6) k;
             SELECT morlet_build_context_values('s','r');",
        )
        .unwrap();
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM s_ctx_segments").unwrap(),
            Some(6)
        );
        let q = "SELECT hist_n||':'||status FROM morlet_compare_to_history('s',(SELECT min(segment_id) FROM s_ctx_segments)) WHERE value_name='mean'";
        assert_eq!(
            Spi::get_one::<String>(q).unwrap().unwrap(),
            "0:insufficient_history"
        );
        // Genuinely independent, compatible occurrences still count: five more cuts on other samples.
        Spi::run(
            "SELECT morlet_append_chunk('s','r',2048,ARRAY(SELECT sin(i/7.0)*(1+i/100000.0) FROM generate_series(2048,12287) i));
             SELECT morlet_add_context('s','b2',(SELECT jsonb_agg(jsonb_build_object('recording_id','r','key','state',
               'value',CASE WHEN k%2=0 THEN 'cut' ELSE 'air' END,'start_sample',k*1024+1024,'end_sample',k*1024+2048))
               FROM generate_series(1,10) k));
             SELECT morlet_build_context_segments('s','r',ARRAY['state'],min_samples=>1);
             SELECT morlet_build_context_values('s','r');",
        )
        .unwrap();
        let q1 = "SELECT hist_n FROM morlet_compare_to_history('s',(SELECT segment_id FROM s_ctx_segments WHERE start_sample=0 AND spec->>'min_samples'='1'),min_history=>1) WHERE value_name='mean'";
        assert_eq!(Spi::get_one::<i32>(q1).unwrap(), Some(5));
    }

    #[pg_test(error = "segment 2 is stale; rebuild context segments")]
    fn compare_rejects_stale_segments() {
        context_fixture();
        Spi::run("SELECT morlet_build_context_segments('mill','r1',ARRAY['block']); SELECT morlet_build_context_values('mill','r1'); SELECT morlet_revise_context('mill',3,'{}',true); SELECT * FROM morlet_compare_to_history('mill',2)").unwrap();
    }

    #[pg_test(error = "history exceeds 1 segments; narrow match_keys or the metadata filter")]
    fn compare_enforces_its_budget() {
        context_fixture();
        Spi::run("SELECT morlet_build_context_segments('mill','r1',ARRAY['program','block']); SELECT morlet_build_context_values('mill','r1'); SELECT * FROM morlet_compare_to_history('mill',3,ARRAY['program'],max_candidates=>1)").unwrap();
    }

    #[pg_test(error = "context is not enabled for this collection (morlet_enable_context)")]
    fn context_requires_enabling() {
        Spi::run("SELECT morlet_create_stream_collection('public','plain'); SELECT morlet_build_context_segments('plain','x',ARRAY['block'])").unwrap();
    }

    #[pg_test(
        error = "recording r stores raw samples only (extractor none); use morlet_search_envelope_interval or the context comparison"
    )]
    fn interval_search_explains_raw_only_recordings() {
        Spi::run("SELECT morlet_create_stream_collection('public','raw_search'); SELECT morlet_start_recording('raw_search','r',4096,'x','g','{}',512,256,'zscore','none'); SELECT morlet_append_chunk('raw_search','r',0,array_fill(1.0::float8,ARRAY[2048])); SELECT * FROM morlet_search_interval('raw_search','r',0,512)").unwrap();
    }

    #[pg_test(error = "incompatible stream representation")]
    fn legacy_query_cannot_score_centered_features() {
        Spi::run("SELECT morlet_create_stream_collection('public','centered_stream');
            SELECT morlet_start_recording('centered_stream','a',4096,'x','V','{}',512,256,'none','morlet-energy-v2');
            SELECT morlet_append_chunk('centered_stream','a',0,array_fill(0.1::float8,ARRAY[512]));
            SELECT * FROM morlet_search_streams('centered_stream',array_fill(0.::float8,ARRAY[512]),4096,'x','V','{}','none',10,4096,'morlet-energy-v1')").unwrap();
    }

    #[pg_test(error = "incompatible stream representation")]
    fn search_rejects_mixed_extractor_population() {
        Spi::run("SELECT morlet_create_stream_collection('public','mixed_streams'); SELECT morlet_start_recording('mixed_streams','A',100,'HHZ','counts','{}',512,256,'zscore','morlet-energy-lowrate-v1'); SELECT morlet_append_chunk('mixed_streams','A',0,array_fill(0.::float8,ARRAY[512])); UPDATE mixed_streams SET checkpoint=jsonb_set(checkpoint,'{extractor_version}','\"morlet-energy-v1\"'); SELECT * FROM morlet_search_streams('mixed_streams',array_fill(0.::float8,ARRAY[512]),100,'HHZ','counts','{}','zscore',10,4096,'morlet-energy-lowrate-v1')").unwrap();
    }
    #[pg_test(
        error = "invalid chunk extractor: rate 128..200000, window 512..4096, stride 1..32768 required"
    )]
    fn import_cannot_relabel_lowrate_recording_as_v1() {
        Spi::run("SELECT morlet_create_stream_collection('public','import_lowrate'); SELECT morlet_ensure_recording('import_lowrate','A',100,'HHZ','counts','{}',2048,512,'zscore','morlet-energy-lowrate-v1'); SELECT morlet_ensure_recording('import_lowrate','A',100,'HHZ','counts','{}',2048,512,'zscore','morlet-energy-lowrate-v1'); SELECT morlet_ensure_recording('import_lowrate','A',100,'HHZ','counts','{}',2048,512,'zscore')").unwrap();
    }
    #[pg_test]
    fn batch_append_is_atomic_and_replay_safe() {
        Spi::run("SELECT morlet_create_stream_collection('public','batch_streams'); SELECT morlet_start_recording('batch_streams','A',4096,'x','g'); DO $$ BEGIN PERFORM morlet_append_chunks('batch_streams','A',ARRAY[ROW(0,array_fill(0.::float8,ARRAY[512]))::morlet_input_chunk,ROW(513,array_fill(0.::float8,ARRAY[512]))::morlet_input_chunk]); EXCEPTION WHEN OTHERS THEN NULL; END $$").unwrap();
        assert_eq!(
            Spi::get_one::<i64>(
                "SELECT received_samples FROM morlet_stream_status('batch_streams','A')"
            )
            .unwrap()
            .unwrap(),
            0
        );
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM batch_streams_chunks")
                .unwrap()
                .unwrap(),
            0
        );
        for _ in 0..2 {
            assert_eq!(Spi::get_one::<i64>("SELECT morlet_append_chunks('batch_streams','A',ARRAY[ROW(0,array_fill(0.::float8,ARRAY[512]))::morlet_input_chunk,ROW(512,array_fill(0.::float8,ARRAY[512]))::morlet_input_chunk])").unwrap().unwrap(),1024);
        }
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM batch_streams_chunks")
                .unwrap()
                .unwrap(),
            2
        );
        assert_eq!(
            Spi::get_one::<i64>(
                "SELECT indexed_segments FROM morlet_stream_status('batch_streams','A')"
            )
            .unwrap()
            .unwrap(),
            3
        );
    }
    #[pg_test(error = "batch exceeds 262144 samples")]
    fn rejects_oversized_batch_before_appending() {
        Spi::run("SELECT morlet_create_stream_collection('public','large_batch'); SELECT morlet_append_chunks('large_batch','A',array_fill(ROW(0,array_fill(0.::float8,ARRAY[32768]))::morlet_input_chunk,ARRAY[9]))").unwrap();
    }
    #[pg_test(error = "batch must contain 1..64 input chunks in a one-dimensional array")]
    fn rejects_empty_batch() {
        Spi::run("SELECT morlet_create_stream_collection('public','empty_batch'); SELECT morlet_append_chunks('empty_batch','A',ARRAY[]::morlet_input_chunk[])").unwrap();
    }
    #[pg_test(error = "recording metadata or extraction specification conflicts with import")]
    fn import_rejects_changed_recording_spec() {
        Spi::run("SELECT morlet_create_stream_collection('public','import_streams'); SELECT morlet_ensure_recording('import_streams','A',4096,'x','g'); SELECT morlet_ensure_recording('import_streams','A',4096,'x','g'); SELECT morlet_ensure_recording('import_streams','A',8192,'x','g')").unwrap();
    }
    #[pg_test]
    fn durable_chunks_resume_and_rollback() {
        Spi::run("SELECT morlet_create_stream_collection('public','durable_streams'); SELECT morlet_start_recording('durable_streams','A',4096,'x','g'); SELECT morlet_append_chunk('durable_streams','A',0,ARRAY(SELECT sin(i::float8/8) FROM generate_series(0,136) i)); SELECT morlet_append_chunk('durable_streams','A',137,ARRAY(SELECT sin(i::float8/8) FROM generate_series(137,999) i))").unwrap();
        assert_eq!(
            Spi::get_one::<i64>(
                "SELECT received_samples FROM morlet_stream_status('durable_streams','A')"
            )
            .unwrap()
            .unwrap(),
            1000
        );
        Spi::run("DO $$ BEGIN PERFORM morlet_append_chunk('durable_streams','A',1000,ARRAY(SELECT sin(i::float8/8) FROM generate_series(1000,2047) i)); RAISE EXCEPTION 'rollback'; EXCEPTION WHEN raise_exception THEN NULL; END $$").unwrap();
        assert_eq!(
            Spi::get_one::<i64>(
                "SELECT received_samples FROM morlet_stream_status('durable_streams','A')"
            )
            .unwrap()
            .unwrap(),
            1000
        );
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM durable_streams_chunks")
                .unwrap()
                .unwrap(),
            2
        );
        Spi::run("SELECT morlet_append_chunk('durable_streams','A',1000,ARRAY(SELECT sin(i::float8/8) FROM generate_series(1000,2047) i)); SELECT morlet_append_chunk('durable_streams','A',0,ARRAY(SELECT sin(i::float8/8) FROM generate_series(0,136) i))").unwrap();
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM durable_streams_chunks")
                .unwrap()
                .unwrap(),
            3
        );
        assert_eq!(
            Spi::get_one::<i64>(
                "SELECT indexed_segments FROM morlet_stream_status('durable_streams','A')"
            )
            .unwrap()
            .unwrap(),
            7
        );
        let actual = Spi::get_one::<Vec<f64>>(
            "SELECT features FROM durable_streams_segments WHERE start_sample=256",
        )
        .unwrap()
        .unwrap();
        let expected=Spi::get_one::<Vec<f64>>("SELECT morlet_features(morlet_normalize(ARRAY(SELECT sin(i::float8/8) FROM generate_series(256,767) i),'zscore'),4096)").unwrap().unwrap();
        assert_eq!(actual, expected);
        assert_eq!(Spi::get_one::<f64>("SELECT distance FROM morlet_search_streams('durable_streams',ARRAY(SELECT sin(i::float8/8) FROM generate_series(0,511) i),4096,'x','g') LIMIT 1").unwrap().unwrap(),0.);
        Spi::run("DELETE FROM durable_streams WHERE recording_id='A'").unwrap();
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM durable_streams_segments")
                .unwrap()
                .unwrap(),
            0
        );
    }
    /// I1 (#233): a batch stores exactly what chunk-by-chunk appends store (chunks, summaries, segments,
    /// checkpoint), from one call or several, and replays and overlaps go through the per-chunk path.
    #[pg_test]
    fn batched_raw_append_equals_chunk_by_chunk() {
        Spi::run(
            "CREATE TEMP TABLE batch_src AS SELECT i,round(1000*sin(i/7.)+((i*7919)%61))::float8 AS v FROM generate_series(0,10499) i;
             CREATE FUNCTION pg_temp.raw(a int,b int) RETURNS bytea LANGUAGE sql AS
               $$ SELECT morlet_float8_le_bytes(ARRAY(SELECT v FROM batch_src WHERE i BETWEEN a AND b ORDER BY i)) $$;
             SELECT morlet_create_stream_collection('public',c) FROM unnest(ARRAY['batch_one','batch_many','batch_mixed']) c;
             SELECT morlet_enable_chunk_summaries(c::regclass) FROM unnest(ARRAY['batch_one','batch_many','batch_mixed']) c;
             SELECT morlet_start_recording(c::regclass,'A',4096,'x','g') FROM unnest(ARRAY['batch_one','batch_many','batch_mixed']) c;
             SELECT morlet_append_chunk_raw('batch_one','A',s,pg_temp.raw(s,least(s+999,10499))) FROM generate_series(0,10499,1000) s ORDER BY s;
             SELECT morlet_append_chunks_raw('batch_many','A',0,pg_temp.raw(0,4999),1000);
             SELECT morlet_append_chunks_raw('batch_many','A',5000,pg_temp.raw(5000,10499),1000);
             SELECT morlet_append_chunks_raw('batch_mixed','A',0,pg_temp.raw(0,5999),1000);
             SELECT morlet_append_chunks_raw('batch_mixed','A',5000,pg_temp.raw(5000,10499),1000);",
        )
        .unwrap();
        let same = |other: &str| {
            Spi::get_one::<bool>(&format!(
                "SELECT (SELECT array_agg(row(start_sample,sample_count,encoded,summary)::text ORDER BY start_sample) FROM batch_one_chunks)
                      = (SELECT array_agg(row(start_sample,sample_count,encoded,summary)::text ORDER BY start_sample) FROM {other}_chunks)
                    AND (SELECT array_agg(row(start_sample,features)::text ORDER BY start_sample) FROM batch_one_segments)
                      = (SELECT array_agg(row(start_sample,features)::text ORDER BY start_sample) FROM {other}_segments)
                    AND (SELECT checkpoint FROM batch_one) = (SELECT checkpoint FROM {other})"
            ))
            .unwrap()
            .unwrap()
        };
        assert!(same("batch_many"));
        assert!(same("batch_mixed"));
        assert!(
            Spi::get_one::<i64>("SELECT count(*) FROM batch_one_segments")
                .unwrap()
                .unwrap()
                > 0
        );
        // An identical retry of everything is acknowledged and stores nothing new.
        assert_eq!(
            Spi::get_one::<i64>(
                "SELECT morlet_append_chunks_raw('batch_many','A',0,pg_temp.raw(0,10499),1000)"
            )
            .unwrap()
            .unwrap(),
            10500
        );
        assert!(same("batch_many"));
    }
    #[pg_test(error = "conflicting replay at chunk offset")]
    fn batched_raw_append_rejects_conflicting_replay() {
        Spi::run("SELECT morlet_create_stream_collection('public','batch_conflict'); SELECT morlet_start_recording('batch_conflict','A',4096,'x','g'); SELECT morlet_append_chunks_raw('batch_conflict','A',0,morlet_float8_le_bytes(ARRAY[1,2,3,4]::float8[]),2); SELECT morlet_append_chunks_raw('batch_conflict','A',0,morlet_float8_le_bytes(ARRAY[1,2,3,5]::float8[]),2)").unwrap();
    }
    #[pg_test(
        error = "chunk offset must equal the next sample offset (no gaps, overlaps or replays)"
    )]
    fn batched_raw_append_rejects_gaps() {
        Spi::run("SELECT morlet_create_stream_collection('public','batch_gap'); SELECT morlet_start_recording('batch_gap','A',4096,'x','g'); SELECT morlet_append_chunks_raw('batch_gap','A',0,morlet_float8_le_bytes(ARRAY[1,2]::float8[]),2); SELECT morlet_append_chunks_raw('batch_gap','A',5,morlet_float8_le_bytes(ARRAY[1,2]::float8[]),2)").unwrap();
    }
    /// I1 step 3: chunks encoded on worker threads are identical to chunks encoded in the backend's thread,
    /// on and off the integer grid, and errors still come in chunk order.
    #[pg_test]
    fn batched_encoding_does_not_depend_on_threads() {
        Spi::run(
            "CREATE TEMP TABLE enc_src AS SELECT i,CASE WHEN i<40000 THEN round(1000*sin(i/7.))::float8 ELSE sin(i/7.)::float8 END AS v FROM generate_series(0,99999) i;
             SELECT morlet_create_stream_collection('public',c) FROM unnest(ARRAY['enc_one','enc_four','enc_auto']) c;
             SELECT morlet_start_recording(c::regclass,'A',4096,'x','g','{}',512,256,'zscore','none') FROM unnest(ARRAY['enc_one','enc_four','enc_auto']) c;
             SET morlet.encode_threads = 1;
             SELECT morlet_append_chunks_raw('enc_one','A',0,morlet_float8_le_bytes(ARRAY(SELECT v FROM enc_src ORDER BY i)),4096);
             SET morlet.encode_threads = 4;
             SELECT morlet_append_chunks_raw('enc_four','A',0,morlet_float8_le_bytes(ARRAY(SELECT v FROM enc_src ORDER BY i)),4096);
             RESET morlet.encode_threads;
             SELECT morlet_append_chunks_raw('enc_auto','A',0,morlet_float8_le_bytes(ARRAY(SELECT v FROM enc_src ORDER BY i)),4096);",
        )
        .unwrap();
        for other in ["enc_four", "enc_auto"] {
            assert!(Spi::get_one::<bool>(&format!(
                "SELECT (SELECT array_agg(row(start_sample,sample_count,encoded)::text ORDER BY start_sample) FROM enc_one_chunks)
                      = (SELECT array_agg(row(start_sample,sample_count,encoded)::text ORDER BY start_sample) FROM {other}_chunks)
                    AND (SELECT count(*) FROM {other}_chunks) = 25
                    AND (SELECT checkpoint FROM enc_one) = (SELECT checkpoint FROM {other})"
            ))
            .unwrap()
            .unwrap());
        }
    }
    #[pg_test(error = "samples must be finite and within +/-1e9")]
    fn batched_encoding_reports_the_first_invalid_chunk() {
        Spi::run("SELECT morlet_create_stream_collection('public','enc_bad'); SELECT morlet_start_recording('enc_bad','A',4096,'x','g','{}',512,256,'zscore','none'); SET morlet.encode_threads = 4; SELECT morlet_append_chunks_raw('enc_bad','A',0,morlet_float8_le_bytes(ARRAY[1,2,3,'NaN',5,6,7,8]::float8[]),2)").unwrap();
    }
    #[pg_test(error = "morlet.encode_threads must be an integer 1..64")]
    fn encode_threads_is_validated() {
        Spi::run("SELECT morlet_create_stream_collection('public','enc_guc'); SELECT morlet_start_recording('enc_guc','A',4096,'x','g'); SET morlet.encode_threads = 0; SELECT morlet_append_chunks_raw('enc_guc','A',0,morlet_float8_le_bytes(ARRAY[1,2,3,4]::float8[]),2)").unwrap();
    }
    /// I1: chunks are identical with and without the round trip, and the CHECK constraint still decodes every
    /// chunk written any other way: a corrupted copy of a just-encoded chunk is rejected.
    #[pg_test]
    fn verify_appends_does_not_change_chunks() {
        Spi::run(
            "CREATE TEMP TABLE ver_src AS SELECT i,CASE WHEN i<20000 THEN round(1000*sin(i/7.))::float8 ELSE sin(i/7.)::float8 END AS v FROM generate_series(0,49999) i;
             SELECT morlet_create_stream_collection('public',c) FROM unnest(ARRAY['ver_on','ver_off']) c;
             SELECT morlet_start_recording(c::regclass,'A',4096,'x','g','{}',512,256,'zscore','none') FROM unnest(ARRAY['ver_on','ver_off']) c;
             SET morlet.verify_appends = on;
             SELECT morlet_append_chunks_raw('ver_on','A',0,morlet_float8_le_bytes(ARRAY(SELECT v FROM ver_src ORDER BY i)),4096);
             SET morlet.verify_appends = off;
             SELECT morlet_append_chunks_raw('ver_off','A',0,morlet_float8_le_bytes(ARRAY(SELECT v FROM ver_src ORDER BY i)),4096);
             RESET morlet.verify_appends;",
        )
        .unwrap();
        assert!(Spi::get_one::<bool>(
            "SELECT (SELECT array_agg(encoded ORDER BY start_sample) FROM ver_on_chunks)
                  = (SELECT array_agg(encoded ORDER BY start_sample) FROM ver_off_chunks)
                AND (SELECT count(*) FROM ver_on_chunks) = 13
                AND (SELECT bool_and(morlet_decode_chunk(encoded) IS NOT NULL) FROM ver_on_chunks)"
        )
        .unwrap()
        .unwrap());
    }
    /// #366: the single-chunk append stores the same bytes with the write-time check on and off.
    #[pg_test]
    fn verify_appends_single_chunk_does_not_change_chunks() {
        Spi::run(
            "SELECT morlet_create_stream_collection('public',c) FROM unnest(ARRAY['ver1_on','ver1_off']) c;
             SELECT morlet_start_recording(c::regclass,'A',4096,'x','g') FROM unnest(ARRAY['ver1_on','ver1_off']) c;
             SET morlet.verify_appends = on;
             SELECT morlet_append_chunk('ver1_on','A',0,ARRAY(SELECT CASE WHEN i<500 THEN round(1000*sin(i/7.)) ELSE sin(i/7.) END FROM generate_series(0,999) i)::float8[]);
             SET morlet.verify_appends = off;
             SELECT morlet_append_chunk('ver1_off','A',0,ARRAY(SELECT CASE WHEN i<500 THEN round(1000*sin(i/7.)) ELSE sin(i/7.) END FROM generate_series(0,999) i)::float8[]);
             RESET morlet.verify_appends;",
        )
        .unwrap();
        assert!(Spi::get_one::<bool>(
            "SELECT (SELECT array_agg(encoded ORDER BY start_sample) FROM ver1_on_chunks)
                  = (SELECT array_agg(encoded ORDER BY start_sample) FROM ver1_off_chunks)
                AND (SELECT count(*) FROM ver1_on_chunks) >= 1"
        )
        .unwrap()
        .unwrap());
    }
    /// #366: with the check on, a code that does not decode to the input is refused on the single-chunk path.
    #[pg_test(error = "encoded chunk does not decode to its input samples")]
    fn verify_appends_single_chunk_refuses_a_wrong_code() {
        Spi::run("SELECT morlet_create_stream_collection('public','ver1_bad'); SELECT morlet_start_recording('ver1_bad','A',4096,'x','g'); SET morlet.verify_appends = on").unwrap();
        crate::WRONG_NEXT_CODE.store(true, std::sync::atomic::Ordering::SeqCst);
        Spi::run("SELECT morlet_append_chunk('ver1_bad','A',0,ARRAY[1.5,2.5,3.5,4.5]::float8[])")
            .unwrap();
    }
    /// #366: the same wrong code is stored when the check is off, so the check is what refuses it above.
    #[pg_test]
    fn verify_appends_off_lets_a_wrong_code_through() {
        // Grizzbit 1's wrong code: float32 codings off (these samples are float32 values).
        Spi::run("SELECT morlet_create_stream_collection('public','ver1_off2'); SELECT morlet_start_recording('ver1_off2','A',4096,'x','g'); SET morlet.verify_appends = off; SET morlet.float32_chunks = off").unwrap();
        crate::WRONG_NEXT_CODE.store(true, std::sync::atomic::Ordering::SeqCst);
        Spi::run("SELECT morlet_append_chunk('ver1_off2','A',0,ARRAY[1.5,2.5,3.5,4.5]::float8[]); RESET morlet.verify_appends; RESET morlet.float32_chunks").unwrap();
        assert_eq!(
            Spi::get_one::<f64>("SELECT (morlet_decode_chunk(encoded))[1] FROM ver1_off2_chunks")
                .unwrap(),
            Some(f64::from_bits(1.5f64.to_bits() ^ 1))
        );
    }
    /// #366: the batch path refuses the same wrong code.
    #[pg_test(error = "encoded chunk does not decode to its input samples")]
    fn verify_appends_batch_refuses_a_wrong_code() {
        Spi::run("SELECT morlet_create_stream_collection('public','ver_bad'); SELECT morlet_start_recording('ver_bad','A',4096,'x','g'); SET morlet.verify_appends = on; SET morlet.encode_threads = 1").unwrap();
        crate::WRONG_NEXT_CODE.store(true, std::sync::atomic::Ordering::SeqCst);
        Spi::run("SELECT morlet_append_chunks_raw('ver_bad','A',0,morlet_float8_le_bytes(ARRAY[1.5,2.5,3.5,4.5]::float8[]),4)").unwrap();
    }
    /// B6: with `morlet.chunk_format` = grizzbit21 a chunk is stored as version 5 exactly when that is strictly
    /// smaller than its Grizzbit 1 chunk, which is stored otherwise, byte for byte as with grizzbit1 (the
    /// default); both read back bit for bit, on the batch and the single-chunk append paths.
    #[pg_test]
    fn grizzbit21_keeps_version5_chunks_only_where_strictly_smaller() {
        assert_eq!(
            Spi::get_one::<String>("SELECT current_setting('morlet.chunk_format')").unwrap(),
            Some("grizzbit1".into())
        );
        // Grizzbit 2.1 against Grizzbit 1 alone: float32 codings (B8) off.
        Spi::run(
            "SET morlet.float32_chunks = off;
             CREATE TEMP TABLE g21_src AS SELECT i,CASE WHEN i<12288 THEN round(3000*sin(i/7.3)+((i*7919)%7))::float8 WHEN i<16384 THEN (sin(i/37.)*0.37+i*1e-3)::float8 ELSE (round(1000*sin(i/11.)) * 0.0006887817378 * 1.0000007)::float8 END AS v FROM generate_series(0,19999) i;
             SELECT morlet_create_stream_collection('public',c) FROM unnest(ARRAY['g21_two','g21_one','g21_two1','g21_one1']) c;
             SELECT morlet_start_recording(c::regclass,'A',4096,'x','g') FROM unnest(ARRAY['g21_two','g21_one','g21_two1','g21_one1']) c;
             SET morlet.chunk_format = grizzbit21;
             SELECT morlet_append_chunks_raw('g21_two','A',0,morlet_float8_le_bytes(ARRAY(SELECT v FROM g21_src ORDER BY i)),4096);
             SELECT morlet_append_chunk('g21_two1','A',0,ARRAY(SELECT v FROM g21_src WHERE i<3000 ORDER BY i));
             RESET morlet.chunk_format;
             SELECT morlet_append_chunks_raw('g21_one','A',0,morlet_float8_le_bytes(ARRAY(SELECT v FROM g21_src ORDER BY i)),4096);
             SELECT morlet_append_chunk('g21_one1','A',0,ARRAY(SELECT v FROM g21_src WHERE i<3000 ORDER BY i));",
        )
        .unwrap();
        for (two, one) in [("g21_two", "g21_one"), ("g21_two1", "g21_one1")] {
            assert!(Spi::get_one::<bool>(&format!(
                "SELECT bool_and(get_byte(o.encoded,0) IN (2,3))
                    AND bool_and(t.encoded=o.encoded OR (get_byte(t.encoded,0)=5 AND morlet_encoded_chunk_kind(t.encoded)='grid' AND length(t.encoded)<length(o.encoded)))
                    AND bool_or(get_byte(t.encoded,0)=5)
                    AND morlet_read_interval_raw('{two}','A',0,max(t.start_sample+t.sample_count))
                      = morlet_read_interval_raw('{one}','A',0,max(t.start_sample+t.sample_count))
                   FROM {two}_chunks t JOIN {one}_chunks o USING (start_sample,sample_count)"
            ))
            .unwrap()
            .unwrap(), "{two}");
        }
        // Where version 5 is not smaller (the float part, which has no grid), Grizzbit 1's chunk stays, byte
        // for byte.
        assert!(Spi::get_one::<bool>(
            "SELECT bool_or(t.encoded=o.encoded) FROM g21_two_chunks t JOIN g21_one_chunks o USING (start_sample)"
        )
        .unwrap()
        .unwrap());
        // morlet_recording_storage (SQL unchanged) counts version-5 chunks, which have the grid kind, as grid chunks.
        assert!(Spi::get_one::<bool>(
            "SELECT s.grid_chunks=(SELECT count(*) FROM g21_two_chunks WHERE morlet_encoded_chunk_kind(encoded)='grid')
               AND s.chunks=s.grid_chunks+s.float_chunks+s.raw_chunks
               AND s.encoded_bytes=(SELECT sum(length(encoded)) FROM g21_two_chunks)
               FROM morlet_recording_storage('g21_two','A') s"
        )
        .unwrap()
        .unwrap());
        assert!(Spi::get_one::<bool>(
            "SELECT morlet_read_interval_raw('g21_two','A',0,20000)=morlet_float8_le_bytes(ARRAY(SELECT v FROM g21_src ORDER BY i))"
        )
        .unwrap()
        .unwrap());
    }
    #[pg_test(error = "invalid value for parameter \"morlet.chunk_format\": \"grizzbit2\"")]
    fn chunk_format_is_validated() {
        // Grizzbit 2 (version 4) was never shipped: its name is not a value of the setting.
        Spi::run("SELECT morlet_version(); SET morlet.chunk_format = grizzbit2").unwrap();
    }
    /// A value set before the library loaded (`SET` early in a session, `ALTER DATABASE/ROLE ... SET`, `-c`) is not
    /// seen by the check hook. It must not quietly become `grizzbit1`: the first encode refuses it, on the
    /// single-chunk path. (tests/chunk_format_guard.sh checks the same with real sessions.)
    #[pg_test(
        error = "invalid value for parameter \"morlet.chunk_format\": \"grizbit21\"; available values: grizzbit1, grizzbit21"
    )]
    fn chunk_format_from_before_loading_fails_a_single_append() {
        Spi::run("SELECT morlet_create_stream_collection('public','cf_one'); SELECT morlet_start_recording('cf_one','A',4096,'x','g')").unwrap();
        set_as_if_before_loading("grizbit21");
        Spi::run("SELECT morlet_append_chunk('cf_one','A',0,ARRAY[1,2,3]::float8[])").unwrap();
    }
    /// The same on the batch path (`morlet_append_chunks_raw`, `morlet_chunk_batch`).
    #[pg_test(
        error = "invalid value for parameter \"morlet.chunk_format\": \"Grizzbit21\"; available values: grizzbit1, grizzbit21"
    )]
    fn chunk_format_from_before_loading_fails_a_batch_append() {
        Spi::run("SELECT morlet_create_stream_collection('public','cf_batch'); SELECT morlet_start_recording('cf_batch','A',4096,'x','g')").unwrap();
        set_as_if_before_loading("Grizzbit21");
        Spi::run("SELECT morlet_append_chunks_raw('cf_batch','A',0,morlet_float8_le_bytes(ARRAY[1,2,3,4]::float8[]),4)").unwrap();
    }
    /// Sets `morlet.chunk_format` as PostgreSQL does for a placeholder value carried over when the library loads:
    /// without the check hook refusing it.
    fn set_as_if_before_loading(value: &str) {
        crate::CHUNK_FORMAT_DEFINED.store(false, std::sync::atomic::Ordering::Relaxed);
        let set = Spi::run(&format!("SET morlet.chunk_format = '{value}'"));
        crate::CHUNK_FORMAT_DEFINED.store(true, std::sync::atomic::Ordering::Relaxed);
        set.unwrap();
        assert_eq!(
            Spi::get_one::<String>("SELECT current_setting('morlet.chunk_format')").unwrap(),
            Some(value.into())
        );
    }
    /// Unset means grizzbit1, and a valid value set with the check hook active is taken.
    #[pg_test]
    fn chunk_format_unset_is_grizzbit1_and_valid_values_work() {
        Spi::run("SELECT morlet_create_stream_collection('public','cf_ok'); SELECT morlet_start_recording('cf_ok','A',4096,'x','g'); RESET morlet.chunk_format").unwrap();
        let data = "ARRAY(SELECT round(3000*sin(i/7.3))::float8 FROM generate_series(0,4095) i)";
        Spi::run(&format!("SELECT morlet_append_chunk('cf_ok','A',0,{data}); SET morlet.chunk_format = grizzbit21; SELECT morlet_append_chunk('cf_ok','A',4096,{data}); SET morlet.chunk_format = grizzbit1; SELECT morlet_append_chunk('cf_ok','A',8192,{data}); RESET morlet.chunk_format")).unwrap();
        assert_eq!(
            Spi::get_one::<String>("SELECT string_agg(get_byte(encoded,0)::text,',' ORDER BY start_sample) FROM cf_ok_chunks").unwrap(),
            Some("2,5,2".into())
        );
    }
    /// The functions whose output depends on `morlet.chunk_format` are STABLE (SQL 0.3.9), so PostgreSQL never
    /// folds or caches their result across a change of the setting: a generic plan prepared under grizzbit1 encodes
    /// with grizzbit21 once that is set. (Declared IMMUTABLE, the call is folded into the plan and keeps returning
    /// a version-2 chunk.)
    #[pg_test]
    fn encoding_functions_are_stable_and_follow_the_setting() {
        assert_eq!(
            Spi::get_one::<String>(
                "SELECT string_agg(proname||'='||provolatile::text,',' ORDER BY proname) FROM pg_proc WHERE proname IN ('morlet_encode_chunk','morlet_chunk_batch')"
            )
            .unwrap(),
            Some("morlet_chunk_batch=s,morlet_encode_chunk=s".into())
        );
        let samples: Vec<String> = (0..4096)
            .map(|i| format!("{}", (3000.0 * (i as f64 / 7.3).sin()).round()))
            .collect();
        let literal = format!("'{{{}}}'::float8[]", samples.join(","));
        // force_generic_plan: the plan is made once, at the first EXECUTE, and reused; changing a custom setting
        // does not invalidate it. EXECUTE cannot be prepared through SPI; CREATE TABLE AS runs it.
        let versions = |volatility: &str| -> (i32, i32) {
            Spi::run(&format!(
                "ALTER FUNCTION morlet_encode_chunk(float8[], float8) {volatility};
                 SET plan_cache_mode = force_generic_plan; RESET morlet.chunk_format;
                 PREPARE cf_enc AS SELECT get_byte(morlet_encode_chunk({literal}, 1), 0) AS v;
                 CREATE TEMP TABLE cf_before AS EXECUTE cf_enc;
                 SET morlet.chunk_format = grizzbit21;
                 CREATE TEMP TABLE cf_after AS EXECUTE cf_enc"
            ))
            .unwrap();
            let before = Spi::get_one::<i32>("SELECT v FROM cf_before")
                .unwrap()
                .unwrap();
            let after = Spi::get_one::<i32>("SELECT v FROM cf_after")
                .unwrap()
                .unwrap();
            Spi::run("DROP TABLE cf_before, cf_after; DEALLOCATE cf_enc; RESET morlet.chunk_format; RESET plan_cache_mode")
                .unwrap();
            (before, after)
        };
        assert_eq!(versions("STABLE"), (2, 5));
        // The failure the change prevents (the test's transaction is rolled back, so this ALTER does not last).
        assert_eq!(versions("IMMUTABLE"), (2, 2));
    }
    /// B6 / #366: with Grizzbit 2.1 a wrong version-5 code is refused on the batch path; there is no fallback to
    /// Grizzbit 1.
    #[pg_test(error = "encoded chunk does not decode to its input samples")]
    fn verify_appends_batch_refuses_a_wrong_version5_code() {
        Spi::run("SELECT morlet_create_stream_collection('public','ver_v5'); SELECT morlet_start_recording('ver_v5','A',4096,'x','g'); SET morlet.verify_appends = on; SET morlet.encode_threads = 1; SET morlet.chunk_format = grizzbit21").unwrap();
        assert!(Spi::get_one::<bool>(
            "SELECT get_byte(morlet_encode_chunk(ARRAY(SELECT round(3000*sin(i/7.3))::float8 FROM generate_series(0,4095) i),1),0)=5"
        )
        .unwrap()
        .unwrap());
        crate::WRONG_NEXT_CODE.store(true, std::sync::atomic::Ordering::SeqCst);
        Spi::run("SELECT morlet_append_chunks_raw('ver_v5','A',0,morlet_float8_le_bytes(ARRAY(SELECT round(3000*sin(i/7.3))::float8 FROM generate_series(0,4095) i)),4096)").unwrap();
    }
    /// B6 / #366: the same on the single-chunk path.
    #[pg_test(error = "encoded chunk does not decode to its input samples")]
    fn verify_appends_single_chunk_refuses_a_wrong_version5_code() {
        Spi::run("SELECT morlet_create_stream_collection('public','ver1_v5'); SELECT morlet_start_recording('ver1_v5','A',4096,'x','g'); SET morlet.verify_appends = on; SET morlet.chunk_format = grizzbit21").unwrap();
        crate::WRONG_NEXT_CODE.store(true, std::sync::atomic::Ordering::SeqCst);
        Spi::run("SELECT morlet_append_chunk('ver1_v5','A',0,ARRAY(SELECT round(3000*sin(i/7.3))::float8 FROM generate_series(0,4095) i))").unwrap();
    }
    /// B6: the wrong version-5 code of the tests above is stored when the check is off, so the check is what
    /// refuses it; it is a version-5 chunk and decodes to other samples.
    #[pg_test]
    fn verify_appends_off_lets_a_wrong_version5_code_through() {
        Spi::run("SELECT morlet_create_stream_collection('public','ver_v5_off'); SELECT morlet_start_recording('ver_v5_off','A',4096,'x','g'); SET morlet.verify_appends = off; SET morlet.encode_threads = 1; SET morlet.chunk_format = grizzbit21").unwrap();
        crate::WRONG_NEXT_CODE.store(true, std::sync::atomic::Ordering::SeqCst);
        Spi::run("SELECT morlet_append_chunks_raw('ver_v5_off','A',0,morlet_float8_le_bytes(ARRAY(SELECT round(3000*sin(i/7.3))::float8 FROM generate_series(0,4095) i)),4096); RESET morlet.verify_appends; RESET morlet.chunk_format").unwrap();
        assert!(Spi::get_one::<bool>(
            "SELECT get_byte(encoded,0)=5 AND (morlet_decode_chunk(encoded))[1]<>round(3000*sin(0/7.3))::float8 FROM ver_v5_off_chunks"
        )
        .unwrap()
        .unwrap());
    }
    /// B8: with `morlet.float32_chunks` on (the default), chunks of float32 values are stored as version 6
    /// exactly where that is strictly smaller than the chunk written with it off, which is stored otherwise,
    /// byte for byte; every chunk reads back bit for bit, on the batch and the single-chunk paths, and chunks
    /// that are not all float32 values never become version 6.
    #[pg_test]
    fn float32_chunks_keep_version6_only_where_strictly_smaller() {
        Spi::run(
            "CREATE TEMP TABLE f32_src AS SELECT i,CASE WHEN i<8192 THEN (300*sin(i/7.3)+0.01*cos(i*1.7))::float4::float8 WHEN i<12288 THEN round(3000*sin(i/7.3))::float8 ELSE (sin(i/37.)*0.37+i*1e-3)::float8 END AS v FROM generate_series(0,15999) i;
             SELECT morlet_create_stream_collection('public',c) FROM unnest(ARRAY['f32_on','f32_off','f32_on1','f32_off1']) c;
             SELECT morlet_start_recording(c::regclass,'A',4096,'x','g') FROM unnest(ARRAY['f32_on','f32_off','f32_on1','f32_off1']) c;
             SELECT morlet_append_chunks_raw('f32_on','A',0,morlet_float8_le_bytes(ARRAY(SELECT v FROM f32_src ORDER BY i)),4096);
             SELECT morlet_append_chunk('f32_on1','A',0,ARRAY(SELECT v FROM f32_src WHERE i<3000 ORDER BY i));
             SET morlet.float32_chunks = off;
             SELECT morlet_append_chunks_raw('f32_off','A',0,morlet_float8_le_bytes(ARRAY(SELECT v FROM f32_src ORDER BY i)),4096);
             SELECT morlet_append_chunk('f32_off1','A',0,ARRAY(SELECT v FROM f32_src WHERE i<3000 ORDER BY i));
             RESET morlet.float32_chunks;",
        )
        .unwrap();
        for (on, off) in [("f32_on", "f32_off"), ("f32_on1", "f32_off1")] {
            assert!(Spi::get_one::<bool>(&format!(
                "SELECT bool_and(get_byte(o.encoded,0)<>6)
                    AND bool_and(t.encoded=o.encoded OR (get_byte(t.encoded,0)=6 AND length(t.encoded)<length(o.encoded)))
                    AND bool_or(get_byte(t.encoded,0)=6)
                   FROM {on}_chunks t JOIN {off}_chunks o USING (recording_id,start_sample)"
            ))
            .unwrap()
            .unwrap());
        }
        // The chunks that are not all float32 values (from sample 12288) are never version 6.
        assert!(Spi::get_one::<bool>(
            "SELECT bool_and(get_byte(encoded,0)<>6) FROM f32_on_chunks WHERE start_sample>=12288"
        )
        .unwrap()
        .unwrap());
        assert!(Spi::get_one::<bool>(
            "SELECT (SELECT array_agg(float8send(v) ORDER BY o) FROM unnest((SELECT samples FROM morlet_read_interval('f32_on','A',0,16000))) WITH ORDINALITY u(v,o))
                      = (SELECT array_agg(float8send(v) ORDER BY i) FROM f32_src)
                AND (SELECT array_agg(float8send(v) ORDER BY o) FROM unnest((SELECT samples FROM morlet_read_interval('f32_on1','A',0,3000))) WITH ORDINALITY u(v,o))
                      = (SELECT array_agg(float8send(v) ORDER BY i) FROM f32_src WHERE i<3000)"
        )
        .unwrap()
        .unwrap());
    }
    /// B8: `morlet.float32_chunks` accepts on/off only; any other value makes the append fail.
    #[pg_test(
        error = "invalid value for parameter \"morlet.float32_chunks\": \"of\"; available values: on, off"
    )]
    fn float32_chunks_refuses_an_invalid_value() {
        Spi::run("SELECT morlet_create_stream_collection('public','f32_bad'); SELECT morlet_start_recording('f32_bad','A',4096,'x','g'); SET morlet.float32_chunks = 'of'").unwrap();
        Spi::run("SELECT morlet_append_chunk('f32_bad','A',0,ARRAY[1.5,2.5]::float8[])").unwrap();
    }
    /// B8 / #366: a wrong version-6 code is refused on the batch path; there is no fallback.
    #[pg_test(error = "encoded chunk does not decode to its input samples")]
    fn verify_appends_batch_refuses_a_wrong_version6_code() {
        Spi::run("SELECT morlet_create_stream_collection('public','ver_v6'); SELECT morlet_start_recording('ver_v6','A',4096,'x','g'); SET morlet.verify_appends = on; SET morlet.encode_threads = 1").unwrap();
        assert!(Spi::get_one::<bool>(
            "SELECT get_byte(morlet_encode_chunk(ARRAY(SELECT (300*sin(i/7.3))::float4::float8 FROM generate_series(0,4095) i),1),0)=6"
        )
        .unwrap()
        .unwrap());
        crate::WRONG_NEXT_CODE.store(true, std::sync::atomic::Ordering::SeqCst);
        Spi::run("SELECT morlet_append_chunks_raw('ver_v6','A',0,morlet_float8_le_bytes(ARRAY(SELECT (300*sin(i/7.3))::float4::float8 FROM generate_series(0,4095) i)),4096)").unwrap();
    }
    /// B8 / #366: the same on the single-chunk path.
    #[pg_test(error = "encoded chunk does not decode to its input samples")]
    fn verify_appends_single_chunk_refuses_a_wrong_version6_code() {
        Spi::run("SELECT morlet_create_stream_collection('public','ver1_v6'); SELECT morlet_start_recording('ver1_v6','A',4096,'x','g'); SET morlet.verify_appends = on").unwrap();
        crate::WRONG_NEXT_CODE.store(true, std::sync::atomic::Ordering::SeqCst);
        Spi::run("SELECT morlet_append_chunk('ver1_v6','A',0,ARRAY(SELECT (300*sin(i/7.3))::float4::float8 FROM generate_series(0,4095) i))").unwrap();
    }
    /// B8: the wrong version-6 code above is stored when the check is off, so the check is what refuses it.
    #[pg_test]
    fn verify_appends_off_lets_a_wrong_version6_code_through() {
        Spi::run("SELECT morlet_create_stream_collection('public','ver_v6_off'); SELECT morlet_start_recording('ver_v6_off','A',4096,'x','g'); SET morlet.verify_appends = off; SET morlet.encode_threads = 1").unwrap();
        crate::WRONG_NEXT_CODE.store(true, std::sync::atomic::Ordering::SeqCst);
        Spi::run("SELECT morlet_append_chunks_raw('ver_v6_off','A',0,morlet_float8_le_bytes(ARRAY(SELECT (300*sin(i/7.3))::float4::float8 FROM generate_series(0,4095) i)),4096); RESET morlet.verify_appends").unwrap();
        assert!(Spi::get_one::<bool>(
            "SELECT get_byte(encoded,0)=6 AND (morlet_decode_chunk(encoded))[1]<>(300*sin(0/7.3))::float4::float8 FROM ver_v6_off_chunks"
        )
        .unwrap()
        .unwrap());
    }
    /// #366: the single-chunk path's remembered chunk is used once; an identical copy inserted afterwards is
    /// decoded in full, and a corrupted copy is refused.
    #[pg_test(error = "corrupt encoded chunk: checksum mismatch")]
    fn check_still_decodes_copies_of_single_appended_chunks() {
        Spi::run("SELECT morlet_create_stream_collection('public','ver1_copy'); SELECT morlet_start_recording('ver1_copy','A',4096,'x','g'); SELECT morlet_start_recording('ver1_copy','B',4096,'x','g'); SELECT morlet_start_recording('ver1_copy','C',4096,'x','g'); SELECT morlet_append_chunk('ver1_copy','A',0,ARRAY(SELECT i::float8 FROM generate_series(0,999) i)); INSERT INTO ver1_copy_chunks SELECT 'B',start_sample,sample_count,encoded FROM ver1_copy_chunks WHERE recording_id='A'; INSERT INTO ver1_copy_chunks SELECT 'C',start_sample,sample_count,set_byte(encoded,20,get_byte(encoded,20) # 1) FROM ver1_copy_chunks WHERE recording_id='A'").unwrap();
    }
    #[pg_test(error = "corrupt encoded chunk: checksum mismatch")]
    fn check_still_decodes_direct_copies_of_appended_chunks() {
        // The last batch's chunks are remembered; a corrupted copy of one is not identical and is decoded.
        Spi::run("SELECT morlet_create_stream_collection('public','ver_copy'); SELECT morlet_start_recording('ver_copy','A',4096,'x','g'); SELECT morlet_start_recording('ver_copy','B',4096,'x','g'); SELECT morlet_append_chunks_raw('ver_copy','A',0,morlet_float8_le_bytes(ARRAY(SELECT i::float8 FROM generate_series(0,999) i)),500); INSERT INTO ver_copy_chunks SELECT 'B',start_sample,sample_count,set_byte(encoded,20,get_byte(encoded,20) # 1) FROM ver_copy_chunks WHERE recording_id='A' AND start_sample=0").unwrap();
    }
    #[pg_test(error = "encoded chunk length does not match sample_count")]
    fn check_matches_remembered_chunks_by_sample_count() {
        // An identical copy under a different sample_count is not trusted and fails the full check.
        Spi::run("SELECT morlet_create_stream_collection('public','ver_count'); SELECT morlet_start_recording('ver_count','A',4096,'x','g'); SELECT morlet_start_recording('ver_count','B',4096,'x','g'); SET morlet.verify_appends = off; SELECT morlet_append_chunks_raw('ver_count','A',0,morlet_float8_le_bytes(ARRAY(SELECT i::float8 FROM generate_series(0,999) i)),500); INSERT INTO ver_count_chunks SELECT 'B',start_sample,sample_count+1,encoded FROM ver_count_chunks WHERE recording_id='A' AND start_sample=0").unwrap();
    }
    #[pg_test(
        error = "invalid value for parameter \"morlet.verify_appends\": \"maybe\"; available values: on, off"
    )]
    fn verify_appends_is_validated() {
        Spi::run("SELECT morlet_create_stream_collection('public','ver_guc'); SELECT morlet_start_recording('ver_guc','A',4096,'x','g'); SET morlet.verify_appends = 'maybe'; SELECT morlet_append_chunks_raw('ver_guc','A',0,morlet_float8_le_bytes(ARRAY[1,2,3,4]::float8[]),2)").unwrap();
    }
    /// The single-chunk path refuses an invalid `morlet.verify_appends` too, instead of verifying by default.
    #[pg_test(
        error = "invalid value for parameter \"morlet.verify_appends\": \"yes please\"; available values: on, off"
    )]
    fn verify_appends_is_validated_on_a_single_append() {
        Spi::run("SELECT morlet_create_stream_collection('public','ver_guc1'); SELECT morlet_start_recording('ver_guc1','A',4096,'x','g'); SET morlet.verify_appends = 'yes please'; SELECT morlet_append_chunk('ver_guc1','A',0,ARRAY[1,2,3]::float8[])").unwrap();
    }
    /// Long reads decode on worker threads; the samples are identical to decoding in the backend's thread.
    #[pg_test]
    fn long_reads_do_not_depend_on_decode_threads() {
        Spi::run(
            "CREATE TEMP TABLE dec_src AS SELECT i,CASE WHEN i<60000 THEN round(1000*sin(i/7.))::float8 ELSE sin(i/7.)::float8 END AS v FROM generate_series(0,99999) i;
             SELECT morlet_create_stream_collection('public','dec_threads'); SELECT morlet_start_recording('dec_threads','A',4096,'x','g','{}',512,256,'zscore','none');
             SELECT morlet_append_chunks_raw('dec_threads','A',0,morlet_float8_le_bytes(ARRAY(SELECT v FROM dec_src ORDER BY i)),2048);",
        )
        .unwrap();
        let read = |threads: &str| {
            Spi::run(&format!("SET morlet.decode_threads = {threads}")).unwrap();
            Spi::get_one::<Vec<u8>>("SELECT morlet_read_interval_raw('dec_threads','A',1234,98765)")
                .unwrap()
                .unwrap()
        };
        let one = read("1");
        assert_eq!(one, read("4"));
        assert_eq!(one, read("64"));
        let expected = Spi::get_one::<Vec<u8>>(
            "SELECT morlet_float8_le_bytes(ARRAY(SELECT v FROM dec_src WHERE i>=1234 AND i<98765 ORDER BY i))",
        )
        .unwrap()
        .unwrap();
        assert_eq!(one, expected);
    }
    #[pg_test(error = "corrupt encoded chunk: checksum mismatch")]
    fn long_reads_on_threads_still_verify_chunks() {
        Spi::run("SELECT morlet_create_stream_collection('public','dec_rot'); SELECT morlet_start_recording('dec_rot','A',4096,'x','g'); SELECT morlet_append_chunks_raw('dec_rot','A',0,morlet_float8_le_bytes(ARRAY(SELECT i::float8 FROM generate_series(0,19999) i)),1000); ALTER TABLE dec_rot_chunks DROP CONSTRAINT dec_rot_chunks_check; UPDATE dec_rot_chunks SET encoded=set_byte(encoded,20,get_byte(encoded,20) # 1) WHERE start_sample=13000; SET morlet.decode_threads = 4; SELECT morlet_read_interval_raw('dec_rot','A',0,20000)").unwrap();
    }
    #[pg_test(error = "morlet.decode_threads must be an integer 1..64")]
    fn decode_threads_is_validated() {
        Spi::run("SELECT morlet_create_stream_collection('public','dec_guc'); SELECT morlet_start_recording('dec_guc','A',4096,'x','g'); SELECT morlet_append_chunks_raw('dec_guc','A',0,morlet_float8_le_bytes(ARRAY(SELECT i::float8 FROM generate_series(0,19999) i)),1000); SET morlet.decode_threads = 0; SELECT morlet_read_interval_raw('dec_guc','A',0,20000)").unwrap();
    }
    /// Compressed transfer: the encoded read's frame decodes to exactly the raw read's bytes, for intervals inside
    /// one chunk, across chunk edges and over the whole recording; chunks of a newer version than the client
    /// decodes come as samples in a raw frame; a corrupt chunk is sent unchanged and fails in the client's decoder.
    #[pg_test]
    fn encoded_reads_decode_to_raw_reads() {
        // B6: written with Grizzbit 2.1, so the integer part is stored as version-5 chunks (LPC on the tone); B8:
        // float32 values from sample 80000 are stored as version-6 chunks (float32 codings are on by default).
        Spi::run(
            "SET LOCAL morlet.chunk_format = grizzbit21;
             CREATE TEMP TABLE enc_src AS SELECT i,CASE WHEN i<60000 THEN round(1000*sin(i/7.))::float8 WHEN i<80000 THEN sin(i/7.)::float8 ELSE (300*sin(i/7.3)+0.01*cos(i*1.7))::float4::float8 END AS v FROM generate_series(0,99999) i;
             SELECT morlet_create_stream_collection('public','enc_rd'); SELECT morlet_start_recording('enc_rd','A',4096,'x','g','{}',512,256,'zscore','none');
             SELECT morlet_append_chunks_raw('enc_rd','A',0,morlet_float8_le_bytes(ARRAY(SELECT v FROM enc_src ORDER BY i)),2048);",
        )
        .unwrap();
        let decode = |frame: &[u8], a: i64, b: i64| {
            let mut out = vec![0.0; (b - a) as usize];
            morlet_core::transfer::decode_frame(frame, a, b, &mut out, 4).map(|_| {
                out.iter()
                    .flat_map(|v| v.to_le_bytes())
                    .collect::<Vec<u8>>()
            })
        };
        for (a, b) in [
            (0i64, 100000i64),
            (1, 2),
            (2047, 2049),
            (1234, 98765),
            (59000, 61000),
            (99999, 100000),
        ] {
            let raw = Spi::get_one::<Vec<u8>>(&format!(
                "SELECT morlet_read_interval_raw('enc_rd','A',{a},{b})"
            ))
            .unwrap()
            .unwrap();
            for version in [6, 5, 4, 3, 2, 1] {
                let frame = Spi::get_one::<Vec<u8>>(&format!(
                    "SELECT morlet_read_interval_encoded('enc_rd','A',{a},{b},{version})"
                ))
                .unwrap()
                .unwrap();
                assert_eq!(decode(&frame, a, b).unwrap(), raw, "{a}..{b} v{version}");
                // A client that cannot decode one of the chunks' format versions gets samples instead.
                let newer = Spi::get_one::<bool>(&format!("SELECT bool_or(get_byte(encoded,0)>{version}) FROM enc_rd_chunks WHERE start_sample<{b} AND start_sample+sample_count>{a}"))
                    .unwrap()
                    .unwrap();
                assert_eq!(&frame[..4] == b"MTR1", newer, "{a}..{b} v{version}");
                // Every chunk is version 2 or above; this build decodes up to version 6 (float32 codings, B8).
                assert!(newer || version >= 2);
                assert!(!newer || version < 6);
            }
        }
        // B6: version-5 chunks where they are smaller (the integer part) and Grizzbit 1 chunks elsewhere; B8:
        // version-6 chunks for float32 values where smaller still. So the older clients above got samples for some
        // intervals and the version-6 client chunks.
        assert!(Spi::get_one::<bool>(
            "SELECT bool_or(get_byte(encoded,0)=5) AND bool_or(get_byte(encoded,0)=6) AND bool_or(get_byte(encoded,0)<4) FROM enc_rd_chunks"
        )
        .unwrap()
        .unwrap());
        // A client that decodes version 6 (the SQL default stays 3, so older callers get samples).
        let compressed = Spi::get_one::<i32>(
            "SELECT length(morlet_read_interval_encoded('enc_rd','A',0,60000,6))",
        )
        .unwrap()
        .unwrap();
        assert!(compressed < 8 * 60000 / 4, "{compressed} bytes");
        Spi::run("ALTER TABLE enc_rd_chunks DROP CONSTRAINT enc_rd_chunks_check; UPDATE enc_rd_chunks SET encoded=set_byte(encoded,20,get_byte(encoded,20) # 1) WHERE start_sample=4096").unwrap();
        // A version-5 client gets the corrupt chunk unchanged (it is a version-5 chunk here) and its decoder fails.
        let frame =
            Spi::get_one::<Vec<u8>>("SELECT morlet_read_interval_encoded('enc_rd','A',0,10000,5)")
                .unwrap()
                .unwrap();
        assert!(matches!(
            decode(&frame, 0, 10000),
            Err(morlet_core::transfer::FrameError::Chunk {
                start_sample: 4096,
                ..
            })
        ));
    }
    #[pg_test(error = "source interval is incomplete or not fully visible")]
    fn encoded_reads_fail_on_missing_chunks() {
        Spi::run("SELECT morlet_create_stream_collection('public','enc_gap'); SELECT morlet_start_recording('enc_gap','A',4096,'x','g'); SELECT morlet_append_chunks_raw('enc_gap','A',0,morlet_float8_le_bytes(ARRAY(SELECT i::float8 FROM generate_series(0,19999) i)),1000); DELETE FROM enc_gap_chunks WHERE start_sample=5000; SELECT morlet_read_interval_encoded('enc_gap','A',4500,6500)").unwrap();
    }
    #[pg_test(error = "source interval exceeds recording length")]
    fn encoded_reads_stop_at_the_checkpoint() {
        Spi::run("SELECT morlet_create_stream_collection('public','enc_end'); SELECT morlet_start_recording('enc_end','A',4096,'x','g'); SELECT morlet_append_chunks_raw('enc_end','A',0,morlet_float8_le_bytes(ARRAY(SELECT i::float8 FROM generate_series(0,999) i)),1000); SELECT morlet_read_interval_encoded('enc_end','A',0,1001)").unwrap();
    }
    /// SQL 0.3.5: new collections store chunk summaries; statistics are the same as decoding.
    #[pg_test]
    fn new_collections_store_chunk_summaries() {
        Spi::run("SELECT morlet_create_stream_collection('public','sum_dflt'); SELECT morlet_start_recording('sum_dflt','A',4096,'x','g'); SELECT morlet_append_chunks_raw('sum_dflt','A',0,morlet_float8_le_bytes(ARRAY(SELECT sin(i/3.)::float8 FROM generate_series(0,19999) i)),1000)").unwrap();
        let ok = Spi::get_one::<bool>("SELECT summarized FROM morlet_stream_relations('sum_dflt')")
            .unwrap()
            .unwrap();
        assert!(ok);
        let all =
            Spi::get_one::<bool>("SELECT count(*)=20 AND count(summary)=20 FROM sum_dflt_chunks")
                .unwrap()
                .unwrap();
        assert!(all);
        // Enabling them again is a no-op.
        Spi::run("SELECT morlet_enable_chunk_summaries('sum_dflt')").unwrap();
    }
    /// #661: the spectrum of a stored tone, through morlet_read_interval_raw: the right bin and amplitude, the
    /// parameters used, the unit, and the ways of choosing a segment.
    #[pg_test]
    fn spectrum_of_a_stored_tone() {
        Spi::run(
            "CREATE FUNCTION pg_temp.spectral_error(q text) RETURNS text LANGUAGE plpgsql AS $$ BEGIN EXECUTE q; RETURN ''; EXCEPTION WHEN OTHERS THEN RETURN SQLERRM; END $$;
             SELECT morlet_create_stream_collection('public','spec'); SELECT morlet_start_recording('spec','A',5120,'vib','g');
             SELECT morlet_append_chunks_raw('spec','A',0,morlet_float8_le_bytes(ARRAY(SELECT 0.7*sin(2*pi()*160*i/5120.0+0.3)
               FROM generate_series(0,16383) i)),1000)",
        )
        .unwrap();
        let row = Spi::get_one::<bool>(
            "SELECT segment_samples=1024 AND segments_averaged=31 AND bin_width_hz=5 AND unit='g' AND window_function='hann'
               AND value_scaling='amplitude' AND interpretation_revision IS NULL AND cardinality(spectrum)=513
               AND abs(spectrum[33]-0.7)<1e-9 AND spectrum[33]=(SELECT max(v) FROM unnest(spectrum) v)
             FROM morlet_spectrum('spec','A',0,16384,segment=>1024)",
        )
        .unwrap();
        assert_eq!(row, Some(true));
        // rms scaling and the derived segments: default (1 Hz or finer at 5120 Hz: 8192), by resolution, by lines
        let sel = Spi::get_one::<bool>(
            "SELECT (SELECT abs(spectrum[33]-0.7/sqrt(2))<1e-9 FROM morlet_spectrum('spec','A',0,16384,segment=>1024,scaling=>'rms'))
               AND (SELECT segment_samples FROM morlet_spectrum('spec','A',0,16384))=8192
               AND (SELECT segment_samples FROM morlet_spectrum('spec','A',0,4000))=2048
               AND (SELECT segment_samples FROM morlet_spectrum('spec','A',0,16384,resolution_hz=>2.5))=2048
               AND (SELECT segment_samples FROM morlet_spectrum('spec','A',0,16384,lines=>1600))=4096
               AND (SELECT abs(sum(v)*min(bin_width_hz)-0.245)<0.01 FROM morlet_spectrum('spec','A',0,16384,segment=>1024,
                      scaling=>'psd'), unnest(spectrum) v)",
        )
        .unwrap();
        assert_eq!(sel, Some(true));
        // a long zero recording for the spectrogram's per-column work limit
        Spi::run(
            "SELECT morlet_start_recording('spec','L',5120,'vib','g'); SELECT morlet_append_chunks_raw('spec','L',0,morlet_float8_le_bytes(array_fill(0::float8,ARRAY[120000])),1000)",
        )
        .unwrap();
        for (q, msg) in [
            (
                "SELECT * FROM morlet_spectrum('spec','A',0,16384,segment=>1024,lines=>100)",
                "at most one",
            ),
            (
                "SELECT * FROM morlet_spectrum('spec','A',0,16384,segment=>1000)",
                "power of two",
            ),
            (
                "SELECT * FROM morlet_spectrum('spec','A',0,16384,\"window\"=>'kaiser')",
                "unknown window",
            ),
            (
                "SELECT * FROM morlet_spectrum('spec','A',0,500,segment=>1024)",
                "fewer than one segment",
            ),
            (
                "SELECT * FROM morlet_spectrum('spec','A',0,20000)",
                "exceeds recording length",
            ),
            (
                "SELECT * FROM morlet_spectrum('spec','B',0,100)",
                "does not exist or is not visible",
            ),
            (
                "SELECT * FROM morlet_spectrum('spec','A',0,5000000)",
                "1..4194304",
            ),
            (
                "SELECT * FROM morlet_spectrum('spec','A',0,16384,overlap=>1)",
                "overlap",
            ),
            (
                "SELECT * FROM morlet_spectrogram('spec','A',0,16384,segment=>1000,overlap=>0.99999)",
                "power of two",
            ),
            ("SELECT morlet_spectrum_step(1000000000, 0.99999)", "power of two"),
            (
                // 118,977 segments of 1024 in one column: within the spectrogram's 2^28, over the column's 2^26
                "SELECT * FROM morlet_spectrogram('spec','L',0,120000,segment=>1024,overlap=>0.9995,max_columns=>1)",
                "a column of",
            ),
            (
                "SELECT * FROM morlet_spectrum('spec','A',0,16384,segment=>8192,overlap=>0.9999)",
                "work limit",
            ),
        ] {
            let err =
                Spi::get_one_with_args::<String>("SELECT pg_temp.spectral_error($1)", &[q.into()])
                    .unwrap()
                    .unwrap();
            assert!(err.contains(msg), "{q}: {err}");
        }
    }

    /// #661: the envelope spectrum of a stored amplitude-modulated carrier shows the modulation, not the carrier.
    #[pg_test]
    fn envelope_spectrum_of_a_modulated_carrier() {
        Spi::run(
            "CREATE FUNCTION pg_temp.spectral_error(q text) RETURNS text LANGUAGE plpgsql AS $$ BEGIN EXECUTE q; RETURN ''; EXCEPTION WHEN OTHERS THEN RETURN SQLERRM; END $$;
             SELECT morlet_create_stream_collection('public','envs'); SELECT morlet_start_recording('envs','A',16384,'vib','g');
             SELECT morlet_append_chunks_raw('envs','A',k*16384,morlet_float8_le_bytes(ARRAY(SELECT (1+0.4*sin(2*pi()*90*i/16384.0))
               *sin(2*pi()*3000*i/16384.0) FROM generate_series(k*16384,k*16384+16383) i)),16384) FROM generate_series(0,3) k",
        )
        .unwrap();
        let row = Spi::get_one::<bool>(
            "SELECT segment_samples=16384 AND bin_width_hz=1 AND band_from_hz=2000 AND band_to_hz=4000 AND unit='g'
               AND abs(spectrum[91]-0.4)<2e-3 AND spectrum[91]=(SELECT max(v) FROM unnest(spectrum[3:]) v)
             FROM morlet_envelope_spectrum('envs','A',0,65536,2000,4000,segment=>16384,\"window\"=>'flattop')",
        )
        .unwrap();
        assert_eq!(row, Some(true));
        let err = Spi::get_one::<String>(
            "SELECT pg_temp.spectral_error($$SELECT * FROM morlet_envelope_spectrum('envs','A',0,65536,4000,9000)$$)",
        )
        .unwrap()
        .unwrap();
        assert!(err.contains("envelope band"), "{err}");
        // #760: a band between two bins keeps none, and one bin shows no modulation: both are refused.
        for (band, kept) in [("3000.1,3000.2", 0), ("3000,3001", 1)] {
            let err = Spi::get_one::<String>(&format!(
                "SELECT pg_temp.spectral_error($$SELECT * FROM morlet_envelope_spectrum('envs','A',0,65536,{band},segment=>16384)$$)"
            ))
            .unwrap()
            .unwrap();
            assert!(
                err.contains(&format!("keeps {kept} frequency bin(s) of 1 Hz")),
                "{band}: {err}"
            );
        }
        // #761: a tiny stored carrier keeps its (scaled) modulation instead of zeros.
        Spi::run(
            "SELECT morlet_start_recording('envs','tiny',16384,'vib','g');
             SELECT morlet_append_chunks_raw('envs','tiny',0,morlet_float8_le_bytes(ARRAY(SELECT 1e-200*(1+0.4*sin(2*pi()*90*i/16384.0))
               *sin(2*pi()*3000*i/16384.0) FROM generate_series(0,16383) i)),16384)",
        )
        .unwrap();
        let tiny = Spi::get_one::<bool>(
            "SELECT abs(t.spectrum[91]/1e-200-u.spectrum[91])<1e-9*u.spectrum[91] AND t.spectrum[91]>0
             FROM morlet_envelope_spectrum('envs','tiny',0,16384,2000,4000,segment=>16384) t,
                  morlet_envelope_spectrum('envs','A',0,16384,2000,4000,segment=>16384) u",
        )
        .unwrap();
        assert_eq!(tiny, Some(true));
    }

    /// #661: spectrogram columns average consecutive segments, reduce bins in power and are read one by one.
    #[pg_test]
    fn spectrogram_columns_average_segments() {
        Spi::run(
            "SELECT morlet_create_stream_collection('public','sg'); SELECT morlet_start_recording('sg','A',4096,'vib','g');
             SELECT morlet_append_chunks_raw('sg','A',0,morlet_float8_le_bytes(ARRAY(SELECT CASE WHEN i<32768
               THEN sin(2*pi()*100*i/4096.0) ELSE sin(2*pi()*1000*i/4096.0) END FROM generate_series(0,65535) i)),1000)",
        )
        .unwrap();
        // 1024-sample segments at half overlap: 127 segments; 10 columns of 13 (the last 10); 513 bins kept whole
        // (the default max_bins, 512, would sum them in pairs)
        let shape = Spi::get_one::<bool>(
            "SELECT count(*)=10 AND sum(segments_averaged)=127 AND min(start_sample)=0 AND max(end_sample)<=65536
               AND bool_and(bin_factor=1 AND cardinality(spectrum)=513 AND bin_width_hz=4)
             FROM morlet_spectrogram('sg','A',0,65536,segment=>1024,max_columns=>10,max_bins=>513)",
        )
        .unwrap();
        assert_eq!(shape, Some(true));
        // the tone moves from 100 Hz (bin 25) to 1000 Hz (bin 250) halfway
        let moves = Spi::get_one::<bool>(
            "SELECT (SELECT spectrum[26] FROM morlet_spectrogram('sg','A',0,65536,segment=>1024,max_columns=>10,max_bins=>513) WHERE column_index=0)>0.99
               AND (SELECT spectrum[251] FROM morlet_spectrogram('sg','A',0,65536,segment=>1024,max_columns=>10,max_bins=>513) WHERE column_index=9)>0.99",
        )
        .unwrap();
        assert_eq!(moves, Some(true));
        // fewer bins: power summed over runs of 9 (513 -> 57), and the column equals the spectrum of its own samples
        let reduced = Spi::get_one::<bool>(
            "SELECT bool_and(bin_factor=9 AND cardinality(spectrum)=57 AND bin_width_hz=36)
             FROM morlet_spectrogram('sg','A',0,65536,segment=>1024,max_columns=>10,max_bins=>60)",
        )
        .unwrap();
        assert_eq!(reduced, Some(true));
        let same = Spi::get_one::<bool>(
            "SELECT g.spectrum=s.spectrum AND g.segments_averaged=s.segments_averaged
             FROM morlet_spectrogram('sg','A',0,65536,segment=>1024,max_columns=>10,max_bins=>513) g,
               LATERAL morlet_spectrum('sg','A',g.start_sample,g.end_sample,segment=>1024) s WHERE g.column_index=3",
        )
        .unwrap();
        assert_eq!(same, Some(true));
    }

    /// #672: reduced densities keep the integrated power; the expected 0.5 is the closed-form mean square of a
    /// unit sine, not this implementation's sum. Also a tone in the shorter last run of bins.
    #[pg_test]
    fn spectrogram_bin_reduction_keeps_integrated_power() {
        Spi::run(
            "SELECT morlet_create_stream_collection('public','sgp');
             SELECT morlet_start_recording('sgp','tone',1024,'vib','g','{}',extractor=>'none');
             SELECT morlet_append_chunk('sgp','tone',0,ARRAY(SELECT sin(2*pi()*64*n/1024) FROM generate_series(0,1023) n));
             SELECT morlet_start_recording('sgp','high',1024,'vib','g','{}',extractor=>'none');
             SELECT morlet_append_chunk('sgp','high',0,ARRAY(SELECT sin(2*pi()*511*n/1024) FROM generate_series(0,1023) n))",
        )
        .unwrap();
        for (rec, max_bins, factor) in [
            ("tone", 513, 1),
            ("tone", 100, 6),
            ("tone", 60, 9),
            ("high", 100, 6),
        ] {
            let ok = Spi::get_one_with_args::<bool>(
                "SELECT bin_factor=$3 AND abs((SELECT sum(v) FROM unnest(spectrum) v)*bin_width_hz-0.5)<1e-12
                 FROM morlet_spectrogram('sgp',$1,0,1024,segment=>1024,overlap=>0,\"window\"=>'rectangular',
                   scaling=>'psd',max_bins=>$2)",
                &[rec.into(), max_bins.into(), factor.into()],
            )
            .unwrap();
            assert_eq!(ok, Some(true), "{rec} max_bins {max_bins}");
        }
        // amplitudes are unchanged: a bin-centred unit tone keeps amplitude 1 in its run
        let amp = Spi::get_one::<bool>(
            "SELECT abs(spectrum[11]-1)<1e-12 FROM morlet_spectrogram('sgp','tone',0,1024,segment=>1024,overlap=>0,
               \"window\"=>'rectangular',max_bins=>100)",
        )
        .unwrap();
        assert_eq!(amp, Some(true));
    }

    /// #674: the spectrogram checks the requested interval like every read: past the end, also past the last whole
    /// segment, is refused; an exact end and a valid tail shorter than a segment are fine; for a non-owner role too.
    #[pg_test]
    fn spectrogram_checks_the_whole_requested_interval() {
        Spi::run(
            "CREATE FUNCTION pg_temp.spectral_error(q text) RETURNS text LANGUAGE plpgsql AS $$ BEGIN EXECUTE q; RETURN ''; EXCEPTION WHEN OTHERS THEN RETURN SQLERRM; END $$;
             SELECT morlet_create_stream_collection('public','sge');
             SELECT morlet_start_recording('sge','tone',1024,'vib','g','{}',extractor=>'none');
             SELECT morlet_append_chunk('sge','tone',0,ARRAY(SELECT sin(2*pi()*64*n/1024) FROM generate_series(0,1023) n));
             SELECT morlet_start_recording('sge','long',1024,'vib','g','{}',extractor=>'none');
             SELECT morlet_append_chunk('sge','long',0,ARRAY(SELECT sin(n/5.0) FROM generate_series(0,1499) n));
             SELECT morlet_start_recording('sge','hidden',1024,'vib','g','{}',extractor=>'none');
             SELECT morlet_append_chunk('sge','hidden',0,array_fill(0::float8,ARRAY[1024]));
             ALTER TABLE sge ENABLE ROW LEVEL SECURITY; CREATE POLICY sge_visible ON sge USING (recording_id<>'hidden');
             CREATE ROLE sge_reader; GRANT SELECT ON sge, sge_chunks, sge_segments TO sge_reader;
             GRANT EXECUTE ON FUNCTION pg_temp.spectral_error(text) TO sge_reader;
             DO $$ BEGIN EXECUTE format('GRANT USAGE ON SCHEMA %I TO sge_reader', pg_my_temp_schema()::regnamespace); END $$",
        )
        .unwrap();
        for role in ["", "sge_reader"] {
            if !role.is_empty() {
                Spi::run(&format!("SET LOCAL ROLE {role}")).unwrap();
            }
            for (q, msg) in [
                (
                    "SELECT count(*) FROM morlet_spectrogram('sge','tone',0,1025,segment=>1024)",
                    "exceeds recording length",
                ),
                (
                    "SELECT count(*) FROM morlet_spectrum('sge','tone',0,1025,segment=>1024)",
                    "exceeds recording length",
                ),
                (
                    "SELECT count(*) FROM morlet_spectrogram('sge','long',0,1501,segment=>1024)",
                    "exceeds recording length",
                ),
                (
                    "SELECT count(*) FROM morlet_spectrogram('sge','tone',0,1024,segment=>1024)",
                    "",
                ),
                // a valid tail shorter than a segment: no column of its own, and no error
                (
                    "SELECT count(*) FROM morlet_spectrogram('sge','long',0,1500,segment=>1024)",
                    "",
                ),
            ] {
                let err = Spi::get_one_with_args::<String>(
                    "SELECT pg_temp.spectral_error($1)",
                    &[q.into()],
                )
                .unwrap()
                .unwrap();
                assert!(
                    if msg.is_empty() {
                        err.is_empty()
                    } else {
                        err.contains(msg)
                    },
                    "{role} {q}: {err}"
                );
            }
            let tail = Spi::get_one::<bool>(
                "SELECT count(*)=1 AND max(end_sample)=1024 FROM morlet_spectrogram('sge','long',0,1500,segment=>1024)",
            )
            .unwrap();
            assert_eq!(tail, Some(true), "{role}");
        }
        let hidden = Spi::get_one::<String>(
            "SELECT pg_temp.spectral_error($$SELECT count(*) FROM morlet_spectrogram('sge','hidden',0,1025,segment=>1024)$$)",
        )
        .unwrap()
        .unwrap();
        assert!(
            hidden.contains("does not exist or is not visible"),
            "{hidden}"
        );
        Spi::run("RESET ROLE").unwrap();
    }

    /// #661: indicators against closed forms, band RMS of two tones, undefined values as NULL, and refusals.
    #[pg_test]
    fn interval_indicators_and_band_rms() {
        Spi::run(
            "CREATE FUNCTION pg_temp.spectral_error(q text) RETURNS text LANGUAGE plpgsql AS $$ BEGIN EXECUTE q; RETURN ''; EXCEPTION WHEN OTHERS THEN RETURN SQLERRM; END $$;
             SELECT morlet_create_stream_collection('public','ind'); SELECT morlet_start_recording('ind','A',4096,'vib','g');
             SELECT morlet_append_chunks_raw('ind','A',0,morlet_float8_le_bytes(ARRAY(SELECT sin(2*pi()*100*i/4096.0)
               +0.5*sin(2*pi()*1000*i/4096.0+0.2) FROM generate_series(0,65535) i)),1000);
             SELECT morlet_start_recording('ind','S',4096,'vib','g');
             SELECT morlet_append_chunks_raw('ind','S',0,morlet_float8_le_bytes(ARRAY(SELECT 2*sin(2*pi()*16*i/4096.0)
               FROM generate_series(0,4095) i)),1000);
             SELECT morlet_start_recording('ind','Z',4096,'vib','g');
             SELECT morlet_append_chunks_raw('ind','Z',0,morlet_float8_le_bytes(array_fill(0::float8,ARRAY[100])),100)",
        )
        .unwrap();
        let sine = Spi::get_one::<bool>(
            "SELECT sample_count=4096 AND abs(rms-sqrt(2))<1e-9 AND abs(crest_factor-sqrt(2))<1e-6 AND abs(kurtosis-1.5)<1e-9
               AND abs(skewness)<1e-9 AND abs(peak_to_peak-4)<1e-6 AND band_rms IS NULL AND band_segment IS NULL AND unit='g'
             FROM morlet_interval_indicators('ind','S',0,4096)",
        )
        .unwrap();
        assert_eq!(sine, Some(true));
        let bands = Spi::get_one::<bool>(
            "SELECT abs(band_rms[1]-1/sqrt(2))<1e-3 AND abs(band_rms[2]-0.5/sqrt(2))<1e-3 AND band_rms[3]<1e-6
               AND band_rms[4] IS NULL AND band_segment=4096
             FROM morlet_interval_indicators('ind','A',0,65536,ARRAY[[50,200],[900,1100],[1500,1600],[3000,3001]])",
        )
        .unwrap();
        assert_eq!(bands, Some(true));
        let zero = Spi::get_one::<bool>(
            "SELECT rms=0 AND crest_factor IS NULL AND kurtosis IS NULL AND skewness IS NULL FROM morlet_interval_indicators('ind','Z',0,100)",
        )
        .unwrap();
        assert_eq!(zero, Some(true));
        for (q, msg) in [
            (
                "SELECT * FROM morlet_interval_indicators('ind','A',0,65536,ARRAY[1,2,3])",
                "n x 2",
            ),
            (
                "SELECT * FROM morlet_interval_indicators('ind','A',0,65536,ARRAY[[200,50]])",
                "pairs [low, high)",
            ),
            (
                "SELECT * FROM morlet_interval_indicators('ind','A',0,70000)",
                "exceeds recording length",
            ),
        ] {
            let err =
                Spi::get_one_with_args::<String>("SELECT pg_temp.spectral_error($1)", &[q.into()])
                    .unwrap()
                    .unwrap();
            assert!(err.contains(msg), "{q}: {err}");
        }
    }

    /// #661: spectral functions read with the caller's privileges, like morlet_read_interval_raw.
    #[pg_test]
    fn spectral_functions_need_read_access() {
        Spi::run(
            "CREATE FUNCTION pg_temp.spectral_error(q text) RETURNS text LANGUAGE plpgsql AS $$ BEGIN EXECUTE q; RETURN ''; EXCEPTION WHEN OTHERS THEN RETURN SQLERRM; END $$;
             SELECT morlet_create_stream_collection('public','spriv'); SELECT morlet_start_recording('spriv','A',1024,'vib','g');
             SELECT morlet_append_chunks_raw('spriv','A',0,morlet_float8_le_bytes(ARRAY(SELECT sin(i/3.0) FROM generate_series(0,4095) i)),1000);
             CREATE ROLE spriv_nobody; GRANT EXECUTE ON FUNCTION pg_temp.spectral_error(text) TO spriv_nobody;
             DO $$ BEGIN EXECUTE format('GRANT USAGE ON SCHEMA %I TO spriv_nobody', pg_my_temp_schema()::regnamespace); END $$;
             SET LOCAL ROLE spriv_nobody",
        )
        .unwrap();
        for q in [
            "SELECT * FROM morlet_spectrum('spriv','A',0,4096)",
            "SELECT * FROM morlet_spectrogram('spriv','A',0,4096)",
            "SELECT * FROM morlet_interval_indicators('spriv','A',0,4096)",
        ] {
            let err =
                Spi::get_one_with_args::<String>("SELECT pg_temp.spectral_error($1)", &[q.into()])
                    .unwrap()
                    .unwrap();
            assert!(err.contains("permission denied"), "{q}: {err}");
        }
        Spi::run("RESET ROLE").unwrap();
    }

    /// #346: the fast path of morlet_interval_stats returns exactly what the general path returns, for intervals that
    /// cut chunks, lie inside one, span many, meet chunks without summaries, or end at the recording's end; and
    /// requests the fast path does not take still raise the general path's errors.
    #[pg_test]
    fn interval_stats_fast_path_equals_the_general_path() {
        Spi::run(
            "SELECT morlet_create_stream_collection('public','fp'); SELECT morlet_start_recording('fp','A',4096,'x','g');
             SELECT morlet_append_chunks_raw('fp','A',h*150000,morlet_float8_le_bytes(ARRAY(SELECT (round(1000*sin(i/7.)+37*sin(i/1.3))/64)::float8
               FROM generate_series(h*150000,h*150000+149999) i)),1000) FROM generate_series(0,1) h;
             UPDATE fp_chunks SET summary=NULL WHERE (start_sample/1000)%7=3;",
        )
        .unwrap();
        let differ = Spi::get_one::<i64>(
            "SELECT count(*) FROM (SELECT (k*7919)%299990 AS a, least(300000,(k*7919)%299990+1+(k*104729)%200000) AS b
               FROM generate_series(0,299) k) iv,
             LATERAL (SELECT ARRAY[s.sample_count::float8,s.min,s.max,s.mean,s.rms] AS fast FROM morlet_interval_stats('fp','A',iv.a,iv.b) s) f,
             LATERAL (SELECT (public.morlet_interval_buckets('fp','A',iv.a,iv.b,1,'statistics'))[3:7] AS general) g
             WHERE f.fast IS DISTINCT FROM g.general",
        )
        .unwrap();
        assert_eq!(differ, Some(0));
        // the fast path's own edge cases agree too: one sample, a whole chunk, the last sample
        let edges = Spi::get_one::<i64>(
            "SELECT count(*) FROM (VALUES (5,6),(1000,2000),(299999,300000),(2999,3001),(0,300000)) iv(a,b),
             LATERAL (SELECT ARRAY[s.sample_count::float8,s.min,s.max,s.mean,s.rms] AS fast FROM morlet_interval_stats('fp','A',iv.a,iv.b) s) f,
             LATERAL (SELECT (public.morlet_interval_buckets('fp','A',iv.a,iv.b,1,'statistics'))[3:7] AS general) g
             WHERE f.fast IS DISTINCT FROM g.general",
        )
        .unwrap();
        assert_eq!(edges, Some(0));
        // the native function takes these intervals (and none it must not), and its plan, cached per session and
        // collection, stays right after new samples and after the collection is dropped and created again
        let taken = "SELECT morlet_interval_stats_fast('fp'::regclass::oid,'A',5,6) IS NOT NULL
                       AND morlet_interval_stats_fast('fp'::regclass::oid,'A',0,300000) IS NOT NULL
                       AND morlet_interval_stats_fast('fp'::regclass::oid,'A',299999,300001) IS NULL
                       AND morlet_interval_stats_fast('fp'::regclass::oid,'B',0,10) IS NULL
                       AND morlet_interval_stats_fast('fp'::regclass::oid,'A',0,1048576) IS NULL";
        assert_eq!(Spi::get_one::<bool>(taken).unwrap(), Some(true));
        let same = |a: i64, b: i64| {
            Spi::get_one::<bool>(&format!(
                "SELECT (SELECT ARRAY[s.sample_count::float8,s.min,s.max,s.mean,s.rms] FROM morlet_interval_stats('fp','A',{a},{b}) s)
                   = (public.morlet_interval_buckets('fp','A',{a},{b},1,'statistics'))[3:7]"
            ))
            .unwrap()
        };
        Spi::run("SELECT morlet_append_chunks_raw('fp','A',300000,morlet_float8_le_bytes(ARRAY(SELECT (i%97)::float8 FROM generate_series(1,5000) i)),1000)").unwrap();
        assert_eq!(same(299500, 305000), Some(true));
        // a second collection: its plan is cached, then its chunk table changes (summaries enabled) and gains rows
        Spi::run(
            "SELECT morlet_create_stream_collection('public','fq'); SELECT morlet_start_recording('fq','A',4096,'x','g');
             SELECT morlet_append_chunks_raw('fq','A',0,morlet_float8_le_bytes(ARRAY(SELECT (-i)::float8 FROM generate_series(1,3000) i)),1000)",
        )
        .unwrap();
        let fq = |a: i64, b: i64| {
            Spi::get_one::<bool>(&format!(
                "SELECT (SELECT ARRAY[s.sample_count::float8,s.min,s.max,s.mean,s.rms] FROM morlet_interval_stats('fq','A',{a},{b}) s)
                   = (public.morlet_interval_buckets('fq','A',{a},{b},1,'statistics'))[3:7]
                   AND morlet_interval_stats_fast('fq'::regclass::oid,'A',{a},{b}) IS NOT NULL"
            ))
            .unwrap()
        };
        assert_eq!(fq(10, 2990), Some(true));
        Spi::run(
            "SELECT morlet_enable_chunk_summaries('fq');
             SELECT morlet_append_chunks_raw('fq','A',3000,morlet_float8_le_bytes(ARRAY(SELECT (i*i%1009)::float8 FROM generate_series(1,4000) i)),1000)",
        )
        .unwrap();
        assert_eq!(fq(10, 6990), Some(true));
        assert_eq!(
            Spi::get_one::<f64>("SELECT min FROM morlet_interval_stats('fq','A',0,7000)").unwrap(),
            Some(-3000.0)
        );
    }
    /// #340: the general statistics path never JIT-compiles its few-row index queries, whatever the session sets.
    #[pg_test]
    fn interval_buckets_runs_without_jit() {
        let config = Spi::get_one::<Vec<String>>(
            "SELECT proconfig FROM pg_proc WHERE oid='public.morlet_interval_buckets(regclass,text,bigint,bigint,integer,text)'::regprocedure",
        )
        .unwrap()
        .unwrap();
        assert!(config.iter().any(|c| c == "jit=off"), "{config:?}");
        assert!(
            config.iter().any(|c| c == "search_path=pg_catalog"),
            "{config:?}"
        );
    }
    #[pg_test(error = "source interval exceeds recording length")]
    fn interval_stats_fast_path_keeps_the_errors() {
        Spi::run("SELECT morlet_create_stream_collection('public','fpe'); SELECT morlet_start_recording('fpe','A',4096,'x','g');
                  SELECT morlet_append_chunks_raw('fpe','A',0,morlet_float8_le_bytes(ARRAY(SELECT i::float8 FROM generate_series(0,9999) i)),1000);
                  SELECT * FROM morlet_interval_stats('fpe','A',9000,10001)").unwrap();
    }
    /// #193: the integrity scrub finds every injected corruption, reports nothing on sound data, never
    /// changes data, and continues in batches.
    #[pg_test]
    fn verify_reports_every_injected_corruption() {
        Spi::run(
            "SELECT morlet_create_stream_collection('public','scrub'); SELECT morlet_enable_chunk_summaries('scrub');
             SELECT morlet_start_recording('scrub',r,4096,'x','g','{}',512,256,'zscore','none') FROM unnest(ARRAY['A','B','C','D','E','F']) r;
             SELECT morlet_append_chunks_raw('scrub',r,0,morlet_float8_le_bytes(ARRAY(SELECT round(100*sin(i/9.))::float8 FROM generate_series(0,9999) i)),1000)
               FROM unnest(ARRAY['A','B','C','D','E','F']) r;",
        )
        .unwrap();
        let problems = |id: &str| {
            Spi::get_one::<String>(&format!(
                "SELECT array_to_string(problems,' | ') FROM morlet_verify('scrub') WHERE recording_id='{id}'"
            ))
            .unwrap()
            .unwrap_or_default()
        };
        let clean = Spi::get_one::<bool>(
            "SELECT bool_and(cardinality(problems)=0 AND chunks=10 AND samples=10000) AND count(*)=6 FROM morlet_verify('scrub')",
        )
        .unwrap()
        .unwrap();
        assert!(clean);
        // Inject: B a flipped byte, C a deleted summary, D another chunk's summary, E a deleted chunk,
        // F a wrong sample_count (constraints dropped, as storage corruption or a manual edit would bypass them).
        Spi::run(
            "ALTER TABLE scrub_chunks DROP CONSTRAINT scrub_chunks_check;
             ALTER TABLE scrub_chunks DROP CONSTRAINT IF EXISTS scrub_chunks_sample_count_check;
             UPDATE scrub_chunks SET encoded=set_byte(encoded,20,get_byte(encoded,20) # 1) WHERE recording_id='B' AND start_sample=3000;
             UPDATE scrub_chunks SET summary=NULL WHERE recording_id='C' AND start_sample=5000;
             UPDATE scrub_chunks SET summary=(SELECT summary FROM scrub_chunks WHERE recording_id='D' AND start_sample=0) WHERE recording_id='D' AND start_sample=7000;
             DELETE FROM scrub_chunks WHERE recording_id='E' AND start_sample IN (4000,9000);
             UPDATE scrub_chunks SET sample_count=999 WHERE recording_id='F' AND start_sample=2000;",
        )
        .unwrap();
        let before = Spi::get_one::<String>("SELECT md5(string_agg(recording_id||start_sample||encoded::text||coalesce(summary::text,''),',' ORDER BY recording_id,start_sample)) FROM scrub_chunks").unwrap();
        assert_eq!(problems("A"), "");
        assert_eq!(
            problems("B"),
            "chunk at 3000: chunk does not decode: corrupt encoded chunk: checksum mismatch"
        );
        assert_eq!(problems("C"), "chunk at 5000: summary missing");
        assert_eq!(
            problems("D"),
            "chunk at 7000: summary differs from the chunk's samples"
        );
        assert_eq!(
            problems("E"),
            "gap: samples 4000..5000 have no chunk | chunks end at 9000, the checkpoint at 10000"
        );
        assert_eq!(
            problems("F"),
            "chunk at 2000: chunk holds 1000 samples, sample_count says 999 | gap: samples 2999..3000 have no chunk"
        );
        // Read-only, and resumable in batches.
        let after = Spi::get_one::<String>("SELECT md5(string_agg(recording_id||start_sample||encoded::text||coalesce(summary::text,''),',' ORDER BY recording_id,start_sample)) FROM scrub_chunks").unwrap();
        assert_eq!(before, after);
        let batched = Spi::get_one::<String>(
            "SELECT string_agg(recording_id,',' ORDER BY recording_id) FROM (SELECT * FROM morlet_verify('scrub',NULL,2) UNION ALL SELECT * FROM morlet_verify('scrub','B',2) UNION ALL SELECT * FROM morlet_verify('scrub','D',2)) v",
        )
        .unwrap()
        .unwrap();
        assert_eq!(batched, "A,B,C,D,E,F");
    }
    #[pg_test(error = "max_recordings must be 1..100000")]
    fn verify_rejects_bad_batch_size() {
        Spi::run("SELECT morlet_create_stream_collection('public','scrub_bad'); SELECT * FROM morlet_verify('scrub_bad',NULL,0)").unwrap();
    }
    /// Episodic memory (docs/memory-design.md): every level removes what it should and nothing else, reads fail
    /// closed with the level, statistics stay exact on chunk boundaries, the ledger records every move, and the
    /// scrub accepts compacted data.
    #[pg_test]
    fn memory_ladder_removes_exactly_what_each_level_says() {
        Spi::run(
            "SELECT morlet_create_stream_collection('public','mem'); SELECT morlet_enable_chunk_summaries('mem');
             SELECT morlet_start_recording('mem','A',4096,'x','g','{}',512,256,'zscore','none');
             SELECT morlet_append_chunks_raw('mem','A',s,morlet_float8_le_bytes(ARRAY(SELECT round(100*sin(i/9.))::float8 FROM generate_series(s,s+9999) i)),1000)
               FROM generate_series(0,30000,10000) s ORDER BY s;
             SELECT morlet_enable_envelopes('mem'); SELECT morlet_build_envelopes('mem','A',512,256,100000);
             SELECT morlet_enable_memory('mem');
             CREATE TEMP TABLE ep AS SELECT e AS id, o FROM morlet_add_episodes('mem','[
               {\"recording_id\":\"A\",\"start_sample\":5000,\"end_sample\":15000},
               {\"recording_id\":\"A\",\"start_sample\":20000,\"end_sample\":30000},
               {\"recording_id\":\"A\",\"start_sample\":0,\"end_sample\":5000,\"exempt\":true},
               {\"recording_id\":\"A\",\"start_sample\":30000,\"end_sample\":35000},
               {\"recording_id\":\"A\",\"start_sample\":35000,\"end_sample\":40000},
               {\"recording_id\":\"A\",\"start_sample\":12000,\"end_sample\":14000}]') WITH ORDINALITY x(e,o);
             CREATE TEMP TABLE before AS SELECT * FROM morlet_interval_stats('mem','A',0,40000);",
        )
        .unwrap();
        let id = |o: i64| {
            Spi::get_one::<i64>(&format!("SELECT id FROM ep WHERE o={o}"))
                .unwrap()
                .unwrap()
        };
        let one = |sql: &str| Spi::get_one::<i64>(sql).unwrap().unwrap();
        let run = one("SELECT morlet_start_memory_run('mem','test','1')");
        // Level 1: envelopes entirely inside 5000..15000 go, except those overlapping episode 6 (12000..14000), which
        // is still at level 0 and stays searchable; samples stay; a rebuild follows the same rule.
        let inside = "SELECT count(*) FROM mem_envelopes WHERE start_sample>=5000 AND start_sample+window_size<=15000 AND NOT (start_sample<14000 AND start_sample+window_size>12000)";
        let kept6 = "SELECT count(*) FROM mem_envelopes WHERE start_sample>=5000 AND start_sample+window_size<=15000 AND start_sample<14000 AND start_sample+window_size>12000";
        assert!(one(inside) > 0);
        let before6 = one(kept6);
        assert!(before6 > 0);
        Spi::run(&format!(
            "SELECT * FROM morlet_set_level('mem',{run},'[{{\"episode_id\":{},\"level\":1}}]')",
            id(1)
        ))
        .unwrap();
        assert_eq!(one(inside), 0);
        assert_eq!(one(kept6), before6);
        Spi::run(
            "DELETE FROM mem_envelopes; SELECT morlet_build_envelopes('mem','A',512,256,100000)",
        )
        .unwrap();
        assert_eq!(one(inside), 0);
        assert_eq!(one(kept6), before6);
        assert_eq!(
            one("SELECT cardinality(samples) FROM morlet_read_interval('mem','A',6000,7000)"),
            1000
        );
        // Overlap protection: episode 6 (12000..14000) lies inside episode 1, which is at level 1 and keeps its
        // samples, so moving episode 6 to level 3 removes no chunk; the windows it was keeping searchable inside
        // episode 1 go with it.
        let moved = one(&format!("SELECT chunks_removed FROM morlet_set_level('mem',{run},'[{{\"episode_id\":{},\"level\":3}}]')", id(6)));
        assert_eq!(moved, 0);
        assert_eq!(one(kept6), 0);
        assert_eq!(
            one("SELECT cardinality(samples) FROM morlet_read_interval('mem','A',12000,14000)"),
            2000
        );
        // Level 3: chunks 20000..30000 go, their summaries stay; statistics over whole chunks are unchanged.
        let moved = one(&format!("SELECT chunks_removed FROM morlet_set_level('mem',{run},'[{{\"episode_id\":{},\"level\":3,\"reason\":{{\"why\":\"test\"}}}}]')", id(2)));
        assert_eq!(moved, 10);
        assert_eq!(one("SELECT count(*) FROM mem_kept_summaries"), 10);
        assert!(Spi::get_one::<bool>("SELECT (SELECT row(s.*)::text FROM morlet_interval_stats('mem','A',0,40000) s)=(SELECT row(b.*)::text FROM before b)").unwrap().unwrap());
        // Level 2: episode 4 represented by episode 5.
        Spi::run(&format!("SELECT * FROM morlet_set_level('mem',{run},'[{{\"episode_id\":{},\"level\":2,\"representative\":{},\"distance\":0.25}}]')", id(4), id(5))).unwrap();
        assert_eq!(
            one(&format!(
                "SELECT representative FROM mem_episodes WHERE episode_id={}",
                id(4)
            )),
            id(5)
        );
        assert_eq!(one("SELECT count(*) FROM mem_kept_summaries"), 15);
        // The scrub accepts compacted chunks; the ledger has one row per move with the removed chunks' md5.
        assert_eq!(
            one("SELECT count(*) FROM morlet_verify('mem') WHERE cardinality(problems)>0"),
            0
        );
        assert_eq!(one("SELECT count(*) FROM mem_ledger"), 4);
        assert_eq!(one("SELECT count(*) FROM mem_ledger WHERE chunks_removed>0 AND removed_md5 IS NOT NULL"), 2);
        // Dry run: reports, changes nothing.
        Spi::run(&format!(
            "SELECT morlet_finish_memory_run('mem',{run},'finished')"
        ))
        .unwrap();
        let dry = one("SELECT morlet_start_memory_run('mem','test','1','{}',true)");
        assert_eq!(one(&format!("SELECT summaries_removed FROM morlet_set_level('mem',{dry},'[{{\"episode_id\":{},\"level\":4}}]',true)", id(2))), 10);
        assert_eq!(one("SELECT count(*) FROM mem_kept_summaries"), 15);
        assert_eq!(one("SELECT count(*) FROM mem_ledger"), 4);
        // Level 4: the kept summaries go too; the scrub accepts the gap the ledger explains.
        Spi::run(&format!(
            "SELECT morlet_finish_memory_run('mem',{dry},'finished')"
        ))
        .unwrap();
        let run2 = one("SELECT morlet_start_memory_run('mem','test','1')");
        Spi::run(&format!(
            "SELECT * FROM morlet_set_level('mem',{run2},'[{{\"episode_id\":{},\"level\":4}}]')",
            id(2)
        ))
        .unwrap();
        assert_eq!(one("SELECT count(*) FROM mem_kept_summaries"), 5);
        assert_eq!(
            one("SELECT count(*) FROM morlet_verify('mem') WHERE cardinality(problems)>0"),
            0
        );
        assert_eq!(
            one("SELECT sum(episodes)::bigint FROM morlet_memory_status('mem')"),
            6
        );
    }
    /// #440: a level-2 episode keeps a real example. Recordings A and B (episodes 1 and 2, one each), A at level 2
    /// represented by B; then moving B to level 3 or 4 must fail, whether in a later call, the same call or a dry run,
    /// unless A leaves level 2 in the same call.
    fn representative_setup(dry: bool) -> i64 {
        Spi::run(
            "SELECT morlet_create_stream_collection('public','rep'); SELECT morlet_enable_chunk_summaries('rep');
             SELECT morlet_start_recording('rep',r,1000,'x','g','{}',512,256,'zscore','none') FROM unnest(ARRAY['A','B']) r;
             SELECT morlet_append_chunk('rep',r,0,ARRAY[1,2,3,4]::float8[]) FROM unnest(ARRAY['A','B']) r;
             SELECT morlet_enable_memory('rep');
             SELECT morlet_add_episodes('rep','[{\"recording_id\":\"A\",\"start_sample\":0,\"end_sample\":4},
               {\"recording_id\":\"B\",\"start_sample\":0,\"end_sample\":4}]');",
        )
        .unwrap();
        Spi::get_one::<i64>(&format!(
            "SELECT morlet_start_memory_run('rep','test','1','{{}}',{dry})"
        ))
        .unwrap()
        .unwrap()
    }
    #[pg_test(
        error = "a level-2 episode would lose its representative: episode 1 is represented by episode 2, which would be at level 3"
    )]
    fn representative_cannot_be_compacted_in_a_later_call() {
        let run = representative_setup(false);
        Spi::run(&format!("SELECT * FROM morlet_set_level('rep',{run},'[{{\"episode_id\":1,\"level\":2,\"representative\":2}}]')")).unwrap();
        Spi::run(&format!(
            "SELECT * FROM morlet_set_level('rep',{run},'[{{\"episode_id\":2,\"level\":3}}]')"
        ))
        .unwrap();
    }
    #[pg_test(
        error = "a level-2 episode would lose its representative: episode 1 is represented by episode 2, which would be at level 4"
    )]
    fn representative_cannot_be_compacted_in_the_same_call() {
        let run = representative_setup(false);
        Spi::run(&format!("SELECT * FROM morlet_set_level('rep',{run},'[{{\"episode_id\":1,\"level\":2,\"representative\":2}},{{\"episode_id\":2,\"level\":4}}]')")).unwrap();
    }
    #[pg_test(
        error = "a level-2 episode would lose its representative: episode 1 is represented by episode 2, which would be at level 3"
    )]
    fn representative_check_holds_in_a_dry_run() {
        let run = representative_setup(true);
        Spi::run(&format!("SELECT * FROM morlet_set_level('rep',{run},'[{{\"episode_id\":1,\"level\":2,\"representative\":2}},{{\"episode_id\":2,\"level\":3}}]',true)")).unwrap();
    }
    #[pg_test]
    fn representative_may_go_with_its_dependents() {
        let run = representative_setup(false);
        Spi::run(&format!("SELECT * FROM morlet_set_level('rep',{run},'[{{\"episode_id\":1,\"level\":2,\"representative\":2}}]')")).unwrap();
        // A leaves level 2 in the same call as its representative: no level-2 episode is left without an example.
        Spi::run(&format!("SELECT * FROM morlet_set_level('rep',{run},'[{{\"episode_id\":1,\"level\":3}},{{\"episode_id\":2,\"level\":3}}]')")).unwrap();
        assert_eq!(
            Spi::get_one::<i64>(
                "SELECT count(*) FROM rep_episodes WHERE level=3 AND representative IS NULL"
            )
            .unwrap()
            .unwrap(),
            2
        );
    }
    /// #441: level-1 compaction removes the first windows; the builder must still recognise the grid and keep
    /// building on it, and still refuse another stride.
    fn compacted_grid() {
        Spi::run(
            "SELECT morlet_create_stream_collection('public','grid');
             SELECT morlet_start_recording('grid','r',1000,'x','g','{}',512,256,'zscore','none');
             SELECT morlet_append_chunks_raw('grid','r',0,morlet_float8_le_bytes(ARRAY(SELECT sin(i/9.)::float8 FROM generate_series(0,16383) i)),4096);
             SELECT morlet_enable_envelopes('grid'); SELECT morlet_build_envelopes('grid','r',4096,2048,100000);
             SELECT morlet_enable_memory('grid');
             SELECT morlet_add_episodes('grid','[{\"recording_id\":\"r\",\"start_sample\":0,\"end_sample\":8192}]');",
        )
        .unwrap();
        let run = Spi::get_one::<i64>("SELECT morlet_start_memory_run('grid','test','1')")
            .unwrap()
            .unwrap();
        Spi::run(&format!(
            "SELECT * FROM morlet_set_level('grid',{run},'[{{\"episode_id\":1,\"level\":1}}]')"
        ))
        .unwrap();
        assert_eq!(
            Spi::get_one::<String>("SELECT string_agg(start_sample::text,',' ORDER BY start_sample) FROM grid_envelopes").unwrap().unwrap(),
            "6144,8192,10240,12288"
        );
    }
    #[pg_test]
    fn envelope_grid_survives_compaction() {
        compacted_grid();
        // Rebuilding with the original stride builds nothing new and does not fail.
        assert_eq!(
            Spi::get_one::<i64>("SELECT morlet_build_envelopes('grid','r',4096,2048,100000)")
                .unwrap()
                .unwrap(),
            0
        );
        // New samples become searchable on the same grid.
        Spi::run("SELECT morlet_append_chunks_raw('grid','r',16384,morlet_float8_le_bytes(ARRAY(SELECT sin(i/9.)::float8 FROM generate_series(16384,20479) i)),4096)").unwrap();
        assert_eq!(
            Spi::get_one::<i64>("SELECT morlet_build_envelopes('grid','r',4096,2048,100000)")
                .unwrap()
                .unwrap(),
            2
        );
        assert_eq!(
            Spi::get_one::<String>("SELECT string_agg(start_sample::text,',' ORDER BY start_sample) FROM grid_envelopes").unwrap().unwrap(),
            "6144,8192,10240,12288,14336,16384"
        );
    }
    #[pg_test(
        error = "envelopes of window 4096 for recording r were built with stride 6144, not 4096"
    )]
    fn envelope_grid_after_compaction_still_refuses_another_stride() {
        compacted_grid();
        Spi::run("SELECT morlet_build_envelopes('grid','r',4096,4096,100000)").unwrap();
    }
    /// #488: windows the builder skips under episodic memory are not work. It returned the number of skipped windows
    /// on a recording compacted to level 4, on every call, so "until it returns 0" never ended; and the status
    /// counted the removed samples as unbuilt.
    #[pg_test]
    fn compacted_windows_are_neither_written_nor_backlog() {
        Spi::run(
            "SELECT morlet_create_stream_collection('public','gone');
             SELECT morlet_start_recording('gone',r,1000,'x','g','{}',512,256,'zscore','none') FROM unnest(ARRAY['p','t','m']) r;
             SELECT morlet_append_chunks_raw('gone',r,0,morlet_float8_le_bytes(ARRAY(SELECT sin(i/9.)::float8 FROM generate_series(0,65535) i)),4096)
               FROM unnest(ARRAY['p','t','m']) r;
             SELECT morlet_enable_envelopes('gone');
             SELECT morlet_build_envelopes('gone','p',4096,2048); SELECT morlet_build_envelopes('gone','t',4096,2048,15);
             SELECT morlet_enable_memory('gone');
             SELECT morlet_set_level('gone',morlet_start_memory_run('gone','test','1'),
               jsonb_build_array(jsonb_build_object('episode_id',e,'level',CASE WHEN o=3 THEN 1 ELSE 4 END)))
             FROM morlet_add_episodes('gone','[{\"recording_id\":\"p\",\"start_sample\":0,\"end_sample\":65536},
               {\"recording_id\":\"t\",\"start_sample\":32768,\"end_sample\":65536},
               {\"recording_id\":\"m\",\"start_sample\":0,\"end_sample\":32768}]') WITH ORDINALITY x(e,o);",
        )
        .unwrap();
        let one = |q: &str| Spi::get_one::<i64>(q).unwrap().unwrap();
        let build = |r: &str, n: i64| {
            one(&format!(
                "SELECT morlet_build_envelopes('gone','{r}',4096,2048,{n})"
            ))
        };
        // p: everything removed at level 4; t: removed after its last window (32768); both have nothing to build
        assert_eq!(build("p", 10000), 0);
        assert_eq!(build("p", 10000), 0);
        assert_eq!(build("t", 10000), 0);
        assert_eq!(one("SELECT count(*) FROM gone_envelopes"), 15);
        // m: the first windows are out of search (level 1); the call goes past them and writes at most max_windows
        assert_eq!(build("m", 5), 5);
        assert_eq!(
            one("SELECT min(start_sample) FROM gone_envelopes WHERE recording_id='m'"),
            30720
        );
        assert_eq!(build("m", 10000), 11);
        assert_eq!(build("m", 10000), 0);
        // no removed or out-of-search sample is backlog; coverage still says what is gone
        assert_eq!(
            Spi::get_one::<String>("SELECT (recordings_without_envelopes,unbuilt_samples,raw_samples)::text FROM morlet_collection_status('gone')").unwrap(),
            Some("(1,0,196608)".into())
        );
        assert_eq!(
            Spi::get_one::<String>("SELECT string_agg(recording_id||':'||start_sample||'..'||end_sample||' '||state,', ' ORDER BY recording_id,start_sample) FROM morlet_coverage('gone','{p,t}')").unwrap(),
            Some("p:0..65536 gone, t:0..32768 searchable, t:32768..65536 gone".into())
        );
        // new samples are backlog until built, and are built on the same grid
        Spi::run("SELECT morlet_append_chunks_raw('gone','p',65536,morlet_float8_le_bytes(ARRAY(SELECT sin(i/9.)::float8 FROM generate_series(0,8191) i)),4096)").unwrap();
        assert_eq!(
            one("SELECT unbuilt_samples FROM morlet_collection_status('gone')"),
            8192
        );
        assert_eq!(build("p", 10000), 3);
        assert_eq!(
            one("SELECT unbuilt_samples FROM morlet_collection_status('gone')"),
            0
        );
        // without any envelope (the row with NULL window_size), only level-0 samples are backlog:
        // p's new 8192, t's first half and m's second half
        Spi::run("DELETE FROM gone_envelopes").unwrap();
        assert_eq!(
            one("SELECT unbuilt_samples FROM morlet_collection_status('gone')"),
            8192 + 32768 + 32768
        );
    }
    /// morlet_coverage (#215): every sample of a recording is in exactly one state, and only stored windows count as
    /// searchable, so a search without a match can be reported with what it did not search.
    #[pg_test]
    fn coverage_reports_what_search_can_find() {
        Spi::run(
            "SELECT morlet_create_stream_collection('public','cov'); SELECT morlet_enable_chunk_summaries('cov');
             SELECT morlet_start_recording('cov','A',4096,'x','g','{}',512,256,'zscore','none');
             SELECT morlet_append_chunks_raw('cov','A',s,morlet_float8_le_bytes(ARRAY(SELECT round(100*sin(i/9.))::float8 FROM generate_series(s,s+9999) i)),1000)
               FROM generate_series(0,30000,10000) s ORDER BY s;
             SELECT morlet_start_recording('cov','B',4096,'x','g','{}',512,256,'zscore','none');",
        )
        .unwrap();
        let states = |sql: &str| {
            Spi::get_one::<String>(&format!(
                "SELECT string_agg(recording_id||':'||start_sample||'..'||end_sample||' '||state,', ' ORDER BY recording_id,start_sample) FROM ({sql}) c"
            ))
            .unwrap()
            .unwrap_or_default()
        };
        // Without envelopes and memory: stored but not indexed. B has no samples, so no rows.
        assert_eq!(
            states("SELECT * FROM morlet_coverage('cov')"),
            "A:0..40000 not_indexed"
        );
        Spi::run(
            "SELECT morlet_enable_envelopes('cov'); SELECT morlet_build_envelopes('cov','A',512,256,100000);
             DELETE FROM cov_envelopes WHERE start_sample>=30000;
             SELECT morlet_enable_memory('cov');
             CREATE TEMP TABLE cov_ep AS SELECT e AS id, o FROM morlet_add_episodes('cov','[
               {\"recording_id\":\"A\",\"start_sample\":5000,\"end_sample\":15000},
               {\"recording_id\":\"A\",\"start_sample\":20000,\"end_sample\":25000},
               {\"recording_id\":\"A\",\"start_sample\":12000,\"end_sample\":13000}]') WITH ORDINALITY x(e,o);",
        )
        .unwrap();
        let one = |sql: &str| Spi::get_one::<i64>(sql).unwrap().unwrap();
        let run = one("SELECT morlet_start_memory_run('cov','test','1')");
        Spi::run(&format!(
            "SELECT * FROM morlet_set_level('cov',{run},'[{{\"episode_id\":{},\"level\":1}},{{\"episode_id\":{},\"level\":3}}]')",
            one("SELECT id FROM cov_ep WHERE o=1"),
            one("SELECT id FROM cov_ep WHERE o=2")
        ))
        .unwrap();
        // A chunk that was never stored (deleted here) is missing, not compacted.
        Spi::run("DELETE FROM cov_chunks WHERE recording_id='A' AND start_sample=38000").unwrap();
        // Level 1 removes the windows inside 5000..15000 except those overlapping the level-0 episode 12000..13000;
        // level 3 removes the chunks 20000..25000 and their inner windows; windows end at 30464.
        assert_eq!(
            states("SELECT * FROM morlet_coverage('cov')"),
            "A:0..5376 searchable, A:5376..11520 not_searchable, A:11520..13312 searchable, \
             A:13312..14592 not_searchable, A:14592..20480 searchable, A:20480..24576 summarized, \
             A:24576..30464 searchable, A:30464..38000 not_indexed, A:38000..39000 missing, A:39000..40000 not_indexed"
        );
        assert_eq!(
            one("SELECT windows FROM morlet_coverage('cov','{A}',512) WHERE start_sample=0"),
            one("SELECT count(*) FROM cov_envelopes WHERE start_sample+window_size<=5376")
        );
        assert_eq!(
            one("SELECT count(*) FROM morlet_coverage('cov') WHERE (state='searchable')<>(windows IS NOT NULL)"),
            0
        );
        // No windows of another size: nothing is searchable with that window.
        assert_eq!(
            one("SELECT count(*) FROM morlet_coverage('cov',NULL,1024) WHERE state='searchable'"),
            0
        );
        assert_eq!(
            states("SELECT * FROM morlet_coverage('cov','{A}',1024) WHERE start_sample<15000"),
            "A:0..5000 not_indexed, A:5000..12000 not_searchable, A:12000..13000 not_indexed, A:13000..15000 not_searchable"
        );
        // Level 4: the kept summaries go too.
        Spi::run(&format!(
            "SELECT * FROM morlet_set_level('cov',{run},'[{{\"episode_id\":{},\"level\":4}}]')",
            one("SELECT id FROM cov_ep WHERE o=2")
        ))
        .unwrap();
        assert_eq!(
            states(
                "SELECT * FROM morlet_coverage('cov') WHERE start_sample BETWEEN 14592 AND 24576"
            ),
            "A:14592..20480 searchable, A:20480..24576 gone, A:24576..30464 searchable"
        );
    }
    /// morlet_latest (#206): the newest samples and statistics of every recording equal what morlet_read_interval
    /// and morlet_interval_stats return at the recording's end; unreadable newest samples are a note, not an error.
    #[pg_test]
    fn latest_matches_reads_at_each_recordings_end() {
        Spi::run(
            "SELECT morlet_create_stream_collection('public','lat'); SELECT morlet_enable_chunk_summaries('lat');
             SELECT morlet_start_recording('lat','A',4096,'x','g','{\"site\":\"s1\",\"start\":\"2026-01-01T00:00:00Z\"}',512,256,'zscore','none');
             SELECT morlet_append_chunks_raw('lat','A',0,morlet_float8_le_bytes(ARRAY(SELECT round(100*sin(i/9.))::float8 FROM generate_series(0,9999) i)),1000);
             SELECT morlet_start_recording('lat','B',250,'x','g','{\"site\":\"s2\"}',512,256,'zscore','none');
             SELECT morlet_append_chunks_raw('lat','B',0,morlet_float8_le_bytes(ARRAY(SELECT (i%17)::float8 FROM generate_series(0,2999) i)),1000);
             SELECT morlet_start_recording('lat','C',250,'x','g','{}',512,256,'zscore','none');
             SELECT morlet_start_recording('lat','D',250,'x','g','{}',512,256,'zscore','none');
             SELECT morlet_append_chunks_raw('lat','D',0,morlet_float8_le_bytes(ARRAY(SELECT (i%5)::float8 FROM generate_series(0,3999) i)),1000);",
        )
        .unwrap();
        let yes = |sql: &str| Spi::get_one::<bool>(sql).unwrap().unwrap();
        let text = |sql: &str| Spi::get_one::<String>(sql).unwrap().unwrap_or_default();
        // Last n samples equal the read at the end; statistics equal morlet_interval_stats; C has no samples, no row.
        assert_eq!(
            text("SELECT string_agg(recording_id||':'||start_sample||'..'||end_sample,',' ORDER BY recording_id) FROM morlet_latest('lat',5)"),
            "A:9995..10000,B:2995..3000,D:3995..4000"
        );
        assert!(yes("SELECT l.samples=(SELECT samples FROM morlet_read_interval('lat','A',9995,10000)) FROM morlet_latest('lat',5) l WHERE recording_id='A'"));
        assert!(yes("SELECT row(l.sample_count,l.min,l.max,l.mean,l.rms)::text=(SELECT row(s.*)::text FROM morlet_interval_stats('lat','A',9995,10000) s) FROM morlet_latest('lat',5) l WHERE recording_id='A'"));
        // More than the recording holds: all of it.
        assert!(yes("SELECT start_sample=0 AND cardinality(samples)=3000 AND samples=(SELECT samples FROM morlet_read_interval('lat','B',0,3000)) FROM morlet_latest('lat',32768,'{\"site\":\"s2\"}')"));
        // n = 0: statistics of the newest chunk, no samples.
        assert!(yes("SELECT l.start_sample=9000 AND l.samples IS NULL AND row(l.sample_count,l.min,l.max,l.mean,l.rms)::text=(SELECT row(s.*)::text FROM morlet_interval_stats('lat','A',9000,10000) s) FROM morlet_latest('lat',0) l WHERE recording_id='A'"));
        // End time from the start time; NULL without one.
        assert!(yes("SELECT end_time='2026-01-01T00:00:00Z'::timestamptz+interval '2.441406 s' FROM morlet_latest('lat',1) WHERE recording_id='A'"));
        assert!(yes(
            "SELECT end_time IS NULL FROM morlet_latest('lat',1) WHERE recording_id='B'"
        ));
        // Newest samples compacted to level 3: a note, NULL values, other recordings unaffected.
        Spi::run("SELECT morlet_enable_memory('lat'); SELECT morlet_add_episodes('lat','[{\"recording_id\":\"D\",\"start_sample\":2000,\"end_sample\":4000}]')").unwrap();
        let run = Spi::get_one::<i64>("SELECT morlet_start_memory_run('lat','test','1')")
            .unwrap()
            .unwrap();
        Spi::run(&format!(
            "SELECT * FROM morlet_set_level('lat',{run},'[{{\"episode_id\":1,\"level\":3}}]')"
        ))
        .unwrap();
        assert!(yes("SELECT samples IS NULL AND sample_count IS NULL AND note LIKE '%compacted to level 3%' FROM morlet_latest('lat',5) WHERE recording_id='D'"));
        assert!(yes("SELECT samples IS NULL AND note LIKE 'the newest samples are not stored%' FROM morlet_latest('lat',0) WHERE recording_id='D'"));
        assert!(yes("SELECT count(*)=2 FROM morlet_latest('lat',5) WHERE note IS NULL AND samples IS NOT NULL"));
    }
    #[pg_test(error = "3 recordings match, more than max_recordings (2)")]
    fn latest_refuses_more_recordings_than_its_budget() {
        Spi::run(
            "SELECT morlet_create_stream_collection('public','lat_b');
             SELECT morlet_start_recording('lat_b',r,250,'x','g','{}',512,256,'zscore','none') FROM unnest(ARRAY['A','B','C']) r;
             SELECT morlet_append_chunks_raw('lat_b',r,0,morlet_float8_le_bytes(ARRAY[1,2,3]::float8[]),1000) FROM unnest(ARRAY['A','B','C']) r;
             SELECT * FROM morlet_latest('lat_b',1,'{}',2)",
        )
        .unwrap();
    }
    /// morlet_latest_per_stream (#527): one row per stream, its newest recording, read exactly as the default
    /// reads it; the default's rows are unchanged; and the chunk rows it reads do not grow with the older recordings of
    /// the same stream (a collector that starts a new recording per stream every day).
    #[pg_test]
    fn latest_per_stream_reads_only_the_newest_recording_of_each_stream() {
        // stream X/Z: days 1 and 2 (day 2 newest by start time, though its id sorts first); stream X/N: day 1;
        // stream Y/Z: two recordings without a start time (the greater id wins)
        Spi::run(
            "SELECT morlet_create_stream_collection('public','lps'); SELECT morlet_enable_chunk_summaries('lps');
             SELECT morlet_start_recording('lps',r,100,'x','g',m::jsonb,512,256,'zscore','none') FROM (VALUES
               ('xz-b','{\"station\":\"X\",\"channel\":\"Z\",\"start\":\"2026-01-01T00:00:00Z\"}'),
               ('xz-a','{\"station\":\"X\",\"channel\":\"Z\",\"start\":\"2026-01-02T00:00:00Z\"}'),
               ('xn-1','{\"station\":\"X\",\"channel\":\"N\",\"start\":\"2026-01-01T00:00:00Z\"}'),
               ('yz-1','{\"station\":\"Y\",\"channel\":\"Z\"}'),
               ('yz-2','{\"station\":\"Y\",\"channel\":\"Z\"}')) v(r,m);
             SELECT morlet_append_chunks_raw('lps',r,0,morlet_float8_le_bytes(ARRAY(SELECT (i%7)::float8+length(r)
               FROM generate_series(0,2999) i)),1000) FROM unnest(ARRAY['xz-b','xz-a','xn-1','yz-1','yz-2']) r;",
        )
        .unwrap();
        let text = |sql: &str| Spi::get_one::<String>(sql).unwrap().unwrap_or_default();
        let yes = |sql: &str| Spi::get_one::<bool>(sql).unwrap().unwrap();
        let keys = "ARRAY['station','channel']";
        assert_eq!(
            text(&format!("SELECT string_agg(recording_id,',' ORDER BY recording_id) FROM morlet_latest_per_stream('lps',{keys},5)")),
            "xn-1,xz-a,yz-2"
        );
        // each row equals the default's row of that recording
        assert!(yes(&format!(
            "SELECT bool_and(row(s.*)::text=(SELECT row(d.*)::text FROM morlet_latest('lps',5) d WHERE d.recording_id=s.recording_id))
             FROM morlet_latest_per_stream('lps',{keys},5) s"
        )));
        // the filter applies first; a key a recording lacks is its own value
        assert_eq!(
            text("SELECT string_agg(recording_id,',') FROM morlet_latest_per_stream('lps',ARRAY['station'],1,'{\"channel\":\"Z\"}')"),
            "xz-a,yz-2"
        );
        assert_eq!(
            text("SELECT string_agg(recording_id,',') FROM morlet_latest_per_stream('lps',ARRAY['site'],1)"),
            "xz-a"
        );
        // the four-argument signature that earlier clients look up is still there
        assert!(yes(
            "SELECT to_regprocedure('morlet_latest(regclass,integer,jsonb,integer)') IS NOT NULL"
        ));
        // the default is unchanged: every recording, in recording_id order
        assert_eq!(
            text("SELECT string_agg(recording_id,',' ORDER BY recording_id) FROM morlet_latest('lps',5)"),
            "xn-1,xz-a,xz-b,yz-1,yz-2"
        );
        assert_eq!(
            text("SELECT string_agg(recording_id,',') FROM morlet_latest_per_stream('lps',NULL,5)"),
            "xn-1,xz-a,xz-b,yz-1,yz-2"
        );
        // Work: scans of the chunk index and the entries they returned in this transaction (chunks are read through
        // it; the table's own counters do not see these reads), by one call, before and after 20 older days of stream X/Z.
        let fetched = |sql: &str| {
            let before = Spi::get_one::<i64>(
                "SELECT pg_stat_get_xact_numscans('lps_chunks_pkey'::regclass)+pg_stat_get_xact_tuples_fetched('lps_chunks_pkey'::regclass)",
            )
            .unwrap()
            .unwrap();
            Spi::run(sql).unwrap();
            Spi::get_one::<i64>("SELECT pg_stat_get_xact_numscans('lps_chunks_pkey'::regclass)+pg_stat_get_xact_tuples_fetched('lps_chunks_pkey'::regclass)")
                .unwrap()
                .unwrap()
                - before
        };
        let per_stream =
            format!("SELECT count(*) FROM morlet_latest_per_stream('lps',{keys},1500)");
        let all = "SELECT count(*) FROM morlet_latest('lps',1500)";
        let (s1, d1) = (fetched(&per_stream), fetched(all));
        Spi::run(
            "SELECT morlet_start_recording('lps','old-'||d,100,'x','g',
               format('{\"station\":\"X\",\"channel\":\"Z\",\"start\":\"2025-12-%sT00:00:00Z\"}',lpad(d::text,2,'0'))::jsonb,
               512,256,'zscore','none') FROM generate_series(1,20) d;
             SELECT morlet_append_chunks_raw('lps','old-'||d,0,morlet_float8_le_bytes(ARRAY(SELECT i::float8
               FROM generate_series(0,2999) i)),1000) FROM generate_series(1,20) d;",
        )
        .unwrap();
        let (s2, d2) = (fetched(&per_stream), fetched(all));
        assert!(
            s1 > 0,
            "the per-stream call reads chunks ({s1}, default {d1})"
        );
        assert_eq!(
            s2, s1,
            "per stream: the same chunk rows with 20 more old recordings"
        );
        assert!(
            d2 > d1,
            "the default reads every recording, so it reads more ({d1} -> {d2})"
        );
        assert_eq!(
            text(&format!("SELECT string_agg(recording_id,',' ORDER BY recording_id) FROM morlet_latest_per_stream('lps',{keys},1)")),
            "xn-1,xz-a,yz-2"
        );
    }
    /// morlet_latest_per_stream: max_recordings bounds the streams, not the recordings; malformed keys are refused.
    #[pg_test]
    fn latest_per_stream_budget_counts_streams() {
        Spi::run(
            "SELECT morlet_create_stream_collection('public','lps_b');
             SELECT morlet_start_recording('lps_b',r,250,'x','g','{\"s\":\"one\"}',512,256,'zscore','none') FROM unnest(ARRAY['A','B','C']) r;
             SELECT morlet_append_chunks_raw('lps_b',r,0,morlet_float8_le_bytes(ARRAY[1,2,3]::float8[]),1000) FROM unnest(ARRAY['A','B','C']) r;",
        )
        .unwrap();
        assert_eq!(
            Spi::get_one::<i64>(
                "SELECT count(*) FROM morlet_latest_per_stream('lps_b',ARRAY['s'],1,'{}',1)"
            )
            .unwrap(),
            Some(1)
        );
        // each malformed stream_keys is refused with its message (an accepted one raises 'accepted' and fails)
        for keys in ["ARRAY[]::text[]", "ARRAY[NULL]::text[]", "ARRAY['']"] {
            Spi::run(&format!(
                "DO $$ BEGIN PERFORM * FROM morlet_latest_per_stream('lps_b',{keys},1,'{{}}',10); RAISE EXCEPTION 'accepted {keys}';
                 EXCEPTION WHEN raise_exception THEN
                   IF SQLERRM NOT LIKE 'stream_keys must be%' THEN RAISE; END IF; END $$"
            ))
            .unwrap();
        }
    }
    /// A window that spans two adjacent episodes leaves search only when both are out of search.
    #[pg_test]
    fn memory_windows_spanning_adjacent_episodes() {
        Spi::run("SELECT morlet_create_stream_collection('public','mem_span'); SELECT morlet_start_recording('mem_span','A',4096,'x','g','{}',512,256,'zscore','none');
          SELECT morlet_append_chunks_raw('mem_span','A',0,morlet_float8_le_bytes(ARRAY(SELECT round(100*sin(i/9.))::float8 FROM generate_series(0,3999) i)),1000);
          SELECT morlet_enable_envelopes('mem_span'); SELECT morlet_build_envelopes('mem_span','A',512,256,1000);
          SELECT morlet_enable_memory('mem_span');
          SELECT count(*) FROM morlet_add_episodes('mem_span','[{\"recording_id\":\"A\",\"start_sample\":0,\"end_sample\":1000},{\"recording_id\":\"A\",\"start_sample\":1000,\"end_sample\":2000}]')").unwrap();
        let spanning = "SELECT count(*) FROM mem_span_envelopes WHERE start_sample<1000 AND start_sample+window_size>1000";
        let one = |sql: &str| Spi::get_one::<i64>(sql).unwrap().unwrap();
        let before = one(spanning);
        assert!(before > 0);
        let run = one("SELECT morlet_start_memory_run('mem_span','test','1')");
        Spi::run(&format!(
            "SELECT * FROM morlet_set_level('mem_span',{run},'[{{\"episode_id\":1,\"level\":1}}]')"
        ))
        .unwrap();
        assert_eq!(one(spanning), before);
        Spi::run(&format!(
            "SELECT * FROM morlet_set_level('mem_span',{run},'[{{\"episode_id\":2,\"level\":1}}]')"
        ))
        .unwrap();
        assert_eq!(one(spanning), 0);
        Spi::run("DELETE FROM mem_span_envelopes; SELECT morlet_build_envelopes('mem_span','A',512,256,1000)").unwrap();
        assert_eq!(one(spanning), 0);
        assert!(one("SELECT count(*) FROM mem_span_envelopes WHERE start_sample>=2000") > 0);
    }
    #[pg_test(
        error = "samples of recording A in 0..2000 were compacted to level 3 (episode 1, ledger 1)"
    )]
    fn memory_reads_of_compacted_samples_name_the_level() {
        Spi::run("SELECT morlet_create_stream_collection('public','mem_read'); SELECT morlet_start_recording('mem_read','A',4096,'x','g','{}',512,256,'zscore','none');
          SELECT morlet_append_chunks_raw('mem_read','A',0,morlet_float8_le_bytes(ARRAY(SELECT i::float8 FROM generate_series(0,3999) i)),1000);
          SELECT morlet_enable_memory('mem_read'); SELECT morlet_add_episodes('mem_read','[{\"recording_id\":\"A\",\"start_sample\":0,\"end_sample\":2000}]');
          SELECT * FROM morlet_set_level('mem_read',morlet_start_memory_run('mem_read','test','1'),'[{\"episode_id\":1,\"level\":3}]');
          SELECT * FROM morlet_read_interval('mem_read','A',500,1500)").unwrap();
    }
    #[pg_test(
        error = "the statistics interval cuts the compacted chunk at sample 1000 of recording A"
    )]
    fn memory_statistics_refuse_cut_compacted_chunks() {
        Spi::run("SELECT morlet_create_stream_collection('public','mem_cut'); SELECT morlet_start_recording('mem_cut','A',4096,'x','g','{}',512,256,'zscore','none');
          SELECT morlet_append_chunks_raw('mem_cut','A',0,morlet_float8_le_bytes(ARRAY(SELECT i::float8 FROM generate_series(0,3999) i)),1000);
          SELECT morlet_enable_memory('mem_cut'); SELECT morlet_add_episodes('mem_cut','[{\"recording_id\":\"A\",\"start_sample\":1000,\"end_sample\":2000}]');
          SELECT * FROM morlet_set_level('mem_cut',morlet_start_memory_run('mem_cut','test','1'),'[{\"episode_id\":1,\"level\":3}]');
          SELECT * FROM morlet_interval_stats('mem_cut','A',1500,3000)").unwrap();
    }
    #[pg_test(error = "episode 1 is at level 3; levels only move down")]
    fn memory_levels_only_move_down() {
        Spi::run("SELECT morlet_create_stream_collection('public','mem_up'); SELECT morlet_start_recording('mem_up','A',4096,'x','g','{}',512,256,'zscore','none');
          SELECT morlet_append_chunks_raw('mem_up','A',0,morlet_float8_le_bytes(ARRAY(SELECT i::float8 FROM generate_series(0,3999) i)),1000);
          SELECT morlet_enable_memory('mem_up'); SELECT morlet_add_episodes('mem_up','[{\"recording_id\":\"A\",\"start_sample\":0,\"end_sample\":2000}]');
          SELECT * FROM morlet_set_level('mem_up',morlet_start_memory_run('mem_up','test','1'),'[{\"episode_id\":1,\"level\":3},{\"episode_id\":1,\"level\":2,\"representative\":1}]')").unwrap();
    }
    #[pg_test(error = "episode 1 is exempt (event library) and stays at level 0 or 1")]
    fn memory_exempt_episodes_stay_searchable_or_full() {
        Spi::run("SELECT morlet_create_stream_collection('public','mem_ex'); SELECT morlet_start_recording('mem_ex','A',4096,'x','g','{}',512,256,'zscore','none');
          SELECT morlet_append_chunks_raw('mem_ex','A',0,morlet_float8_le_bytes(ARRAY(SELECT i::float8 FROM generate_series(0,3999) i)),1000);
          SELECT morlet_enable_memory('mem_ex'); SELECT morlet_add_episodes('mem_ex','[{\"recording_id\":\"A\",\"start_sample\":0,\"end_sample\":2000,\"exempt\":true}]');
          SELECT * FROM morlet_set_level('mem_ex',morlet_start_memory_run('mem_ex','test','1'),'[{\"episode_id\":1,\"level\":3}]')").unwrap();
    }
    #[pg_test(error = "conflicting replay at chunk offset")]
    fn replay_compares_signed_zero_bits() {
        // Array equality treats -0 and +0 as equal; a replay must match bit for bit.
        Spi::run("SELECT morlet_create_stream_collection('public','zero_replay'); SELECT morlet_start_recording('zero_replay','A',4096,'x','g'); SELECT morlet_append_chunk('zero_replay','A',0,ARRAY[-0.0::float8,1]); SELECT morlet_append_chunk('zero_replay','A',0,ARRAY[0.0::float8,1])").unwrap();
    }
    #[pg_test(error = "conflicting replay at chunk offset")]
    fn raw_replay_compares_signed_zero_bits() {
        Spi::run("SELECT morlet_create_stream_collection('public','zero_raw'); SELECT morlet_start_recording('zero_raw','A',4096,'x','g'); SELECT morlet_append_chunk_raw('zero_raw','A',0,morlet_float8_le_bytes(ARRAY[0.0::float8,1])); SELECT morlet_append_chunk_raw('zero_raw','A',0,morlet_float8_le_bytes(ARRAY[-0.0::float8,1]))").unwrap();
    }
    #[pg_test]
    fn identical_signed_zero_replay_is_acknowledged() {
        Spi::run("SELECT morlet_create_stream_collection('public','zero_same'); SELECT morlet_start_recording('zero_same','A',4096,'x','g'); SELECT morlet_append_chunk('zero_same','A',0,ARRAY[-0.0::float8,1])").unwrap();
        assert_eq!(
            Spi::get_one::<i64>(
                "SELECT morlet_append_chunk('zero_same','A',0,ARRAY[-0.0::float8,1])"
            )
            .unwrap(),
            Some(2)
        );
        assert_eq!(Spi::get_one::<String>("SELECT encode(float8send(samples[1]),'hex') FROM morlet_read_interval('zero_same','A',0,1)").unwrap().unwrap(), "8000000000000000");
    }
    #[pg_test(
        error = "envelopes of window 4096 for recording A were built with stride 2048, not 512"
    )]
    fn envelope_stride_change_is_an_error() {
        Spi::run("SELECT morlet_create_stream_collection('public','stride_env'); SELECT morlet_enable_envelopes('stride_env'); SELECT morlet_start_recording('stride_env','A',4096,'x','g'); SELECT morlet_append_chunk('stride_env','A',0,ARRAY(SELECT sin(i/7.0) FROM generate_series(0,8191) i))").unwrap();
        assert_eq!(
            Spi::get_one::<i64>("SELECT morlet_build_envelopes('stride_env','A',4096,2048)")
                .unwrap(),
            Some(3)
        );
        assert_eq!(
            Spi::get_one::<i64>("SELECT morlet_build_envelopes('stride_env','A',4096,2048)")
                .unwrap(),
            Some(0)
        );
        Spi::run("SELECT morlet_build_envelopes('stride_env','A',4096,512)").unwrap();
    }
    #[pg_test]
    fn exact_search_falls_back_when_screening_cannot_prepare_the_query() {
        // Window 32768 at lag fraction 0.5 is too large to prepare for screening; exact search then scores
        // every eligible window directly, with the same results as morlet.exact_screen = off.
        Spi::run("SELECT morlet_create_stream_collection('public','big_win'); SELECT morlet_enable_envelopes('big_win'); SELECT morlet_start_recording('big_win',r,1000,'x','g') FROM unnest(ARRAY['A','B']) r; SELECT morlet_append_chunk('big_win',r,k*16384,ARRAY(SELECT sin(i/(5.0+o))*(1+(i%97)/97.0) FROM generate_series(k*16384,k*16384+16383) i)) FROM (VALUES ('A',0),('B',2)) v(r,o), generate_series(0,5) k ORDER BY r,k; SELECT morlet_build_envelopes('big_win',r,32768,16384) FROM unnest(ARRAY['A','B']) r").unwrap();
        assert_eq!(
            Spi::get_one::<bool>("SELECT morlet_envelope_screen_supported(3277,1638)").unwrap(),
            Some(false)
        );
        assert_eq!(
            Spi::get_one::<bool>("SELECT morlet_envelope_screen_supported(410,30)").unwrap(),
            Some(true)
        );
        let q = "SELECT string_agg(recording_id||':'||start_sample||':'||distance,',' ORDER BY distance,recording_id,start_sample) FROM morlet_search_envelopes('big_win',ARRAY(SELECT sin(i/6.0)*(1+(i%89)/89.0) FROM generate_series(0,32767) i),1000,'x','g','{}',5,0.5)";
        let screened = Spi::get_one::<String>(q).unwrap().unwrap();
        Spi::run("SET LOCAL morlet.exact_screen = off").unwrap();
        assert_eq!(Spi::get_one::<String>(q).unwrap().unwrap(), screened);
        assert!(screened.split(',').count() >= 2);
    }
    /// Every statistic and overview, as exact bits, for a fixed list of intervals and bucket counts.
    fn rollup_probe(coll: &str, rid: &str) -> String {
        let q = format!("WITH iv(a,b,k) AS (VALUES (0,(SELECT (checkpoint->>'end')::bigint FROM {coll} WHERE recording_id='{rid}'),1),
            (12345,35000000,1),(1048576,2097152,1),(1048575,2097153,1),(31,30000,1),(7,33554439,1),
            (0,35000000,7),(5000,34000000,100),(0,33554432,32),(2097152,3145728,3))
          SELECT string_agg(format('%s..%s/%s:%s',a,b,k,(SELECT string_agg(encode(float8send(v),'hex'),',')
            FROM unnest(public.morlet_interval_buckets('{coll}','{rid}',a,b,k,'overview')) v)),';' ORDER BY a,b,k) FROM iv");
        Spi::get_one::<String>(&q).unwrap().unwrap()
    }

    #[pg_test]
    fn rollups_give_bitwise_the_same_statistics() {
        // 34 appended chunks (some 30,001 samples, so blocks do not follow chunk edges), repeated 33 times by copying
        // their stored rows forward (encoded chunks do not depend on their position): 36.1 million samples, 34
        // complete level-1 blocks and one level-2 block, without encoding them all in a debug build.
        Spi::run("SELECT morlet_create_stream_collection('public','ru'); SELECT morlet_start_recording('ru','A',1000,'x','g','{}',512,256,'zscore','none');
          DO $$ DECLARE k integer; s bigint:=0; n integer; BEGIN
            FOR k IN 0..33 LOOP
              n:=CASE WHEN k%5=0 THEN 30001 ELSE 32768 END;
              IF k%2=0 THEN
                PERFORM morlet_append_chunk('ru','A',s,ARRAY(SELECT sin(i/(3.0+k))*(1e3+k)+1e-3*(i%17) FROM generate_series(1,n) i));
              ELSE
                PERFORM morlet_append_chunk('ru','A',s,array_fill(((k%17)*0.37-3)*1e5,ARRAY[n]));
              END IF;
              s:=s+n;
            END LOOP;
            INSERT INTO ru_chunks SELECT c.recording_id,c.start_sample+r*s,c.sample_count,c.encoded,c.summary
              FROM ru_chunks c, generate_series(1,32) r;
            UPDATE ru SET checkpoint=checkpoint||jsonb_build_object('end',33*s,'next_start',33*s,'buffer_start',33*s);
          END $$").unwrap();
        let before = rollup_probe("ru", "A");
        Spi::run("SELECT morlet_enable_rollups('ru')").unwrap();
        assert_eq!(
            rollup_probe("ru", "A"),
            before,
            "an empty roll-up table changes nothing"
        );
        assert_eq!(
            Spi::get_one::<i64>("SELECT morlet_build_rollups('ru','A',10)").unwrap(),
            Some(10)
        );
        assert_eq!(rollup_probe("ru", "A"), before, "level 1 in part");
        assert_eq!(
            Spi::get_one::<i64>("SELECT morlet_build_rollups('ru','A')").unwrap(),
            Some(25)
        );
        assert_eq!(
            Spi::get_one::<i64>("SELECT morlet_build_rollups('ru','A')").unwrap(),
            Some(0)
        );
        assert_eq!(
            Spi::get_one::<String>("SELECT string_agg(l,',') FROM (SELECT level||':'||count(*) l FROM ru_rollups GROUP BY level ORDER BY level) x").unwrap().unwrap(),
            "1:34,2:1"
        );
        assert_eq!(rollup_probe("ru", "A"), before, "levels 1 and 2");
        // The roll-ups are what is read: with the chunks under the level-2 block deleted, its statistics still
        // come out, bit for bit. (Only for this test: chunks are never deleted that way.)
        let block = "SELECT string_agg(encode(float8send(v),'hex'),',') FROM ru_rollups r,
            unnest(morlet_interval_buckets('ru','A',r.start_sample,r.end_sample,1,'statistics')) v WHERE r.level=2";
        let whole = Spi::get_one::<String>(block).unwrap().unwrap();
        Spi::run("DELETE FROM ru_chunks c USING ru_rollups r WHERE r.level=2 AND c.start_sample>=r.start_sample
            AND c.start_sample+c.sample_count<=r.end_sample").unwrap();
        assert_eq!(Spi::get_one::<String>(block).unwrap().unwrap(), whole);
    }

    #[pg_test]
    fn toast_compression_is_pinned_to_pglz() {
        // PostgreSQL 19 defaults to lz4 (#280); every bulk column must name pglz whatever the default is.
        // Builds without lz4 cannot set the default to lz4; the pins are checked all the same.
        let lz4 = Spi::get_one::<bool>(
            "SELECT 'lz4' = ANY(enumvals) FROM pg_settings WHERE name='default_toast_compression'",
        )
        .unwrap()
        .unwrap();
        if lz4 {
            Spi::run("SET LOCAL default_toast_compression = lz4").unwrap();
        }
        Spi::run("SELECT morlet_create_stream_collection('public','tc'); SELECT morlet_enable_envelopes('tc');
          SELECT morlet_enable_chunk_summaries('tc'); SELECT morlet_enable_rollups('tc'); SELECT morlet_enable_context('tc');
          SELECT morlet_enable_memory('tc'); SELECT morlet_create_collection('public','tcl')").unwrap();
        let bulk = "SELECT string_agg(a.attrelid::regclass||'.'||a.attname||'='||coalesce(nullif(a.attcompression::text,''),'default'),
            ' ' ORDER BY a.attrelid::regclass::text, a.attname) FROM pg_attribute a JOIN pg_class c ON c.oid=a.attrelid
            WHERE (c.relname LIKE 'tc\\_%' OR c.relname='tcl') AND a.attnum>0 AND NOT a.attisdropped
              AND a.atttypid IN ('bytea'::regtype,'float8[]'::regtype)";
        let pins = Spi::get_one::<String>(bulk).unwrap().unwrap();
        assert_eq!(
            pins,
            "tc_chunks.encoded=p tc_chunks.summary=p tc_ctx_values.vals=p tc_envelopes.envelope=p tc_kept_summaries.summary=p \
             tc_rollups.summary=p tc_segments.features=p tcl.samples=p"
        );
        // A collection from before the pin (the update pins existing ones with the same function).
        Spi::run(
            "ALTER TABLE tc_chunks ALTER COLUMN encoded SET COMPRESSION default;
          ALTER TABLE tc_envelopes ALTER COLUMN envelope SET COMPRESSION default;
          ALTER TABLE tcl ALTER COLUMN samples SET COMPRESSION default",
        )
        .unwrap();
        let one = |sql: &str| Spi::get_one::<i32>(sql).unwrap().unwrap();
        assert_eq!(one("SELECT morlet_pin_toast_compression('tc')"), 2);
        assert_eq!(one("SELECT morlet_pin_toast_compression('tcl')"), 1);
        assert_eq!(one("SELECT morlet_pin_toast_compression('tc')"), 0);
        assert_eq!(Spi::get_one::<String>(bulk).unwrap().unwrap(), pins);
        // Values written under an lz4 default are stored with pglz, and read back bitwise.
        Spi::run("SELECT morlet_start_recording('tc','r',1000,'x','g','{}',512,256,'zscore','none');
          SELECT morlet_append_chunk('tc','r',0,ARRAY(SELECT (i%17)::float8 FROM generate_series(0,32767) i))").unwrap();
        let method = Spi::get_one::<String>(
            "SELECT coalesce(pg_column_compression(encoded),'none') FROM tc_chunks",
        )
        .unwrap()
        .unwrap();
        assert!(method == "pglz" || method == "none", "{method}");
        assert!(Spi::get_one::<bool>(
            "SELECT samples = ARRAY(SELECT (i%17)::float8 FROM generate_series(0,32767) i)
             FROM morlet_read_interval('tc','r',0,32768)"
        )
        .unwrap()
        .unwrap());
    }

    #[pg_test]
    fn commit_notifications_collect_ranges_once_per_transaction() {
        // #205. Delivery needs a real commit and a listener (tests/notifications.sh); here: the switches, the refusals
        // and the per-transaction ranges, with the deferred commit trigger fired early by SET CONSTRAINTS.
        let text = |sql: &str| Spi::get_one::<String>(sql).unwrap().unwrap_or_default();
        Spi::run("SELECT morlet_create_stream_collection('public','nt');
          SELECT morlet_start_recording('nt',r,1000,'x','g','{}',512,256,'zscore','none') FROM unnest(ARRAY['a','b']) r").unwrap();
        assert_eq!(
            text("SELECT morlet_enable_notifications('nt')"),
            "morlet_nt"
        );
        assert_eq!(
            text("SELECT channel||' '||detail FROM morlet_notification_channel('nt')"),
            "morlet_nt true"
        );
        assert_eq!(
            text("SELECT morlet_enable_notifications('nt','plant 7 é')"),
            "plant 7 é"
        );
        assert_eq!(
            text("SELECT channel||' '||detail FROM morlet_notification_channel('nt')"),
            "plant 7 é true"
        );
        let pending = "SELECT coalesce(current_setting('morlet.notify_pending',true),'')";
        Spi::run(
            "SELECT morlet_append_chunk('nt','a',0,array_fill(1.5,ARRAY[4096]));
          SELECT morlet_append_chunk('nt','a',4096,array_fill(2.5,ARRAY[100]));
          SELECT morlet_append_chunk('nt','b',0,array_fill(0.5,ARRAY[300]));
          SELECT morlet_append_chunk('nt','a',0,array_fill(1.5,ARRAY[4096]))",
        )
        .unwrap(); // the last is a replay
        assert_eq!(
            text(&format!(
                "SELECT (({pending})::jsonb->('nt_chunks'::regclass::oid::text))::text"
            )),
            r#"{"a": [0, 4196], "b": [0, 300]}"#
        );
        Spi::run("SET CONSTRAINTS ALL IMMEDIATE").unwrap(); // sends the notification and clears the collection's entry
        assert_eq!(text(&format!("SELECT ({pending})::jsonb::text")), "{}");
        assert!(Spi::run("SELECT morlet_disable_notifications('nt')").is_ok());
        assert_eq!(
            Spi::get_one::<bool>("SELECT morlet_disable_notifications('nt')").unwrap(),
            Some(false)
        );
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM pg_trigger WHERE tgrelid='nt_chunks'::regclass AND NOT tgisinternal").unwrap(),
            Some(0)
        );
        // Refusals: an unencoded (float8[] chunk) collection, a bad channel, detailed payloads under row security.
        Spi::run(
            "CREATE FUNCTION pg_temp.nt_err(q text) RETURNS text LANGUAGE plpgsql AS $$
          BEGIN EXECUTE q; RETURN ''; EXCEPTION WHEN OTHERS THEN RETURN SQLERRM; END $$",
        )
        .unwrap();
        let err = |sql: &str| {
            text(&format!(
                "SELECT pg_temp.nt_err({})",
                pgrx::spi::quote_literal(sql)
            ))
        };
        assert_eq!(
            err("SELECT morlet_enable_notifications('nt','')"),
            "channel must be 1..63 bytes"
        );
        Spi::run("SELECT morlet_enable_row_security('nt')").unwrap();
        assert_eq!(
            err("SELECT morlet_enable_notifications('nt')"),
            "row security is enabled on this collection: use detail => false"
        );
        assert_eq!(
            text("SELECT morlet_enable_notifications('nt', detail => false)"),
            "morlet_nt"
        );
        Spi::run(
            "CREATE TABLE nt_old(recording_id text PRIMARY KEY, checkpoint jsonb);
          CREATE TABLE nt_old_chunks(recording_id text, start_sample bigint, samples float8[]);
          CREATE TABLE nt_old_segments(recording_id text, start_sample bigint, features float8[])",
        )
        .unwrap();
        assert_eq!(
            err("SELECT morlet_enable_notifications('nt_old')"),
            "notifications need a collection with encoded chunks"
        );
    }

    /// Raw little-endian float64 SQL for v = ((k % 7) - 3) / 8 or i = ((k % 5) - 2) / 4, k in lo..hi: every sum and
    /// product of these is exact in float64, so the reference statistics are exact.
    fn sync_series(kind: char, lo: i64, hi: i64) -> String {
        let e = if kind == 'v' {
            "((k%7)-3)/8.0"
        } else {
            "((k%5)-2)/4.0"
        };
        format!(
            "morlet_float8_le_bytes(ARRAY(SELECT ({e})::float8 FROM generate_series({lo},{}) k))",
            hi - 1
        )
    }

    fn sync_setup(acq: &str, chunk: i64) {
        Spi::run(&format!(
            "SELECT morlet_start_recording('sy',r,1000,c,u,'{{}}',512,256,'zscore','none')
               FROM (VALUES ('{acq}-v','V','V'),('{acq}-i','I','A')) x(r,c,u);
             SELECT morlet_create_acquisition('sy','{acq}','M1');
             SELECT morlet_add_acquisition_channel('sy','{acq}','{acq}-v','v');
             SELECT morlet_add_acquisition_channel('sy','{acq}','{acq}-i','i');
             SELECT morlet_declare_sync('sy','{acq}',1000);
             SELECT morlet_append_acquisition_raw('sy','{acq}',0,ARRAY['i','v'],ARRAY[{},{}],{chunk})",
            sync_series('i', 0, 1000),
            sync_series('v', 0, 1000)
        ))
        .unwrap();
    }

    fn sync_err_helper() {
        Spi::run(
            "CREATE OR REPLACE FUNCTION pg_temp.sy_err(q text) RETURNS text LANGUAGE plpgsql AS $$
          BEGIN EXECUTE q; RETURN ''; EXCEPTION WHEN OTHERS THEN RETURN SQLERRM; END $$",
        )
        .unwrap();
    }

    fn sy_err(sql: &str) -> String {
        Spi::get_one::<String>(&format!(
            "SELECT pg_temp.sy_err({})",
            pgrx::spi::quote_literal(sql)
        ))
        .unwrap()
        .unwrap()
    }

    #[pg_test]
    fn sync_groups_append_together_and_cross_stats_are_exact() {
        // #292. Three groups with the same samples and different chunk sizes (300, 7, 1000).
        Spi::run("SELECT morlet_create_stream_collection('public','sy'); SELECT morlet_enable_acquisitions('sy');
          SELECT morlet_enable_sync('sy'); SELECT morlet_enable_sync('sy')").unwrap();
        sync_err_helper();
        sync_setup("a1", 300);
        sync_setup("a2", 7);
        sync_setup("a3", 1000);
        let text = |q: &str| Spi::get_one::<String>(q).unwrap().unwrap();
        assert_eq!(
            text("SELECT morlet_declare_sync('sy','a1',1000)::text"),
            "false"
        );
        assert_eq!(
            sy_err("SELECT morlet_declare_sync('sy','a1',2000)"),
            "acquisition a1 is already synchronous at 1000 Hz"
        );
        // reads by sample index, role order, bit for bit
        assert_eq!(
            text(&format!(
                "SELECT string_agg(role||':'||(samples={})::text,' ' ORDER BY role) FROM morlet_read_sync_raw('sy','a2',100,700)",
                "CASE role WHEN 'v' THEN ".to_string() + &sync_series('v', 100, 700) + " ELSE " + &sync_series('i', 100, 700) + " END"
            )),
            "i:true v:true"
        );
        // cross statistics: the exact reference, and bitwise the same for every chunking and edge cut
        let stats = |acq: &str, lo: i64, hi: i64| {
            text(&format!(
                "SELECT sample_count||' '||encode(float8send(mean_ab),'hex')||' '||encode(float8send(mean_a),'hex')||' '||
                   encode(float8send(mean_b),'hex')||' '||encode(float8send(rms_a),'hex')||' '||encode(float8send(rms_b),'hex')
                 FROM morlet_acquisition_cross_stats('sy','{acq}','v','i',{lo},{hi})"
            ))
        };
        for (lo, hi) in [(0, 1000), (3, 997), (299, 301), (0, 1)] {
            let want = stats("a1", lo, hi);
            assert_eq!(stats("a2", lo, hi), want, "{lo}..{hi}");
            assert_eq!(stats("a3", lo, hi), want, "{lo}..{hi}");
        }
        let reference = text(
            "SELECT count(*)||' '||encode(float8send(sum(v*i)::float8/count(*)),'hex')||' '||
               encode(float8send(sum(v)::float8/count(*)),'hex')||' '||encode(float8send(sum(i)::float8/count(*)),'hex')
             FROM (SELECT ((k%7)-3)/8.0 AS v,((k%5)-2)/4.0 AS i FROM generate_series(0,999) k) x",
        );
        assert!(stats("a1", 0, 1000).starts_with(&reference), "{reference}");
        // an identical retry is a no-op
        assert_eq!(
            text(&format!(
                "SELECT morlet_append_acquisition_raw('sy','a1',0,ARRAY['v','i'],ARRAY[{},{}],300)::text",
                sync_series('v', 0, 1000),
                sync_series('i', 0, 1000)
            )),
            "1000"
        );
        assert_eq!(
            sy_err("SELECT * FROM morlet_acquisition_cross_stats('sy','a1','v','i',0,1001)"),
            "source interval exceeds recording length"
        );
    }

    #[pg_test]
    fn sync_append_refuses_arrays_not_subscripted_from_one() {
        // #682: roles and samples pair by subscript; with '[5:6]={i,v}' both lookups were NULL and the append
        // returned NULL with nothing stored, and a conflicting retry "succeeded" the same way.
        Spi::run("SELECT morlet_create_stream_collection('public','sy'); SELECT morlet_enable_acquisitions('sy');
          SELECT morlet_enable_sync('sy')").unwrap();
        sync_err_helper();
        Spi::run(
            "SELECT morlet_start_recording('sy',r,1000,c,u,'{}',512,256,'zscore','none')
               FROM (VALUES ('e-v','V','V'),('e-i','I','A')) x(r,c,u);
             SELECT morlet_create_acquisition('sy','e','M1');
             SELECT morlet_add_acquisition_channel('sy','e','e-v','v');
             SELECT morlet_add_acquisition_channel('sy','e','e-i','i');
             SELECT morlet_declare_sync('sy','e',1000)",
        )
        .unwrap();
        let ends = || {
            Spi::get_one::<String>(
                "SELECT string_agg(recording_id||'='||coalesce(checkpoint->>'end','-'),' ' ORDER BY recording_id) FROM sy",
            )
            .unwrap()
            .unwrap()
        };
        let msg = "roles and samples must be one-dimensional arrays of the same length, with subscripts from 1";
        let (a, b) = (
            "morlet_float8_le_bytes(ARRAY[1.,2.]::float8[])",
            "morlet_float8_le_bytes(ARRAY[3.,4.]::float8[])",
        );
        // disjoint, 0-based and negative roles bounds; shifted samples bounds; both shifted alike
        for (roles, samples) in [
            (
                "'[5:6]={i,v}'::text[]".to_string(),
                format!("ARRAY[{a},{b}]"),
            ),
            (
                "'[0:1]={v,i}'::text[]".to_string(),
                format!("ARRAY[{a},{b}]"),
            ),
            (
                "'[-1:0]={i,v}'::text[]".to_string(),
                format!("ARRAY[{a},{b}]"),
            ),
            (
                "ARRAY['i','v']".to_string(),
                "'[2:3]={abcdefgh,ijklmnop}'::bytea[]".to_string(),
            ),
            (
                "'[5:6]={i,v}'::text[]".to_string(),
                "'[5:6]={abcdefgh,ijklmnop}'::bytea[]".to_string(),
            ),
        ] {
            let q = format!("SELECT morlet_append_acquisition_raw('sy','e',0,{roles},{samples})");
            assert_eq!(sy_err(&q), msg, "{roles} / {samples}");
        }
        assert_eq!(ends(), "e-i=0 e-v=0");
        // an ordinary append, reordered roles, still works; a conflicting retry with shifted bounds is refused
        assert_eq!(
            Spi::get_one::<i64>(&format!(
                "SELECT morlet_append_acquisition_raw('sy','e',0,ARRAY['v','i'],ARRAY[{b},{a}])"
            ))
            .unwrap(),
            Some(2)
        );
        assert_eq!(
            sy_err(&format!("SELECT morlet_append_acquisition_raw('sy','e',0,'[5:6]={{i,v}}'::text[],ARRAY[{b},{a}])")),
            msg
        );
        assert_eq!(ends(), "e-i=2 e-v=2");
        assert_eq!(
            Spi::get_one::<String>("SELECT string_agg(role||':'||array_to_string(morlet_float8_from_le_bytes(samples),','),' ' ORDER BY role) FROM morlet_read_sync_raw('sy','e',0,2)")
                .unwrap()
                .unwrap(),
            "i:1,2 v:3,4"
        );
    }

    #[pg_test]
    fn sync_groups_refuse_partial_changes_and_fail_closed() {
        Spi::run("SELECT morlet_create_stream_collection('public','sy'); SELECT morlet_enable_acquisitions('sy');
          SELECT morlet_enable_sync('sy')").unwrap();
        sync_err_helper();
        sync_setup("g", 300);
        let one = |q: &str| Spi::get_one::<i64>(q).unwrap().unwrap();
        let ends = "SELECT string_agg(recording_id||'='||(checkpoint->>'end'),' ' ORDER BY recording_id) FROM sy";
        let before = Spi::get_one::<String>(ends).unwrap().unwrap();
        // a single-member append is refused
        assert_eq!(
            sy_err(&format!(
                "SELECT morlet_append_chunk_raw('sy','g-v',1000,{})",
                sync_series('v', 0, 10)
            )),
            "recording g-v belongs to synchronous acquisition g"
        );
        // a group append that fails on one member (a conflicting replay of i) leaves every member unchanged
        assert_eq!(
            sy_err(&format!(
                "SELECT morlet_append_acquisition_raw('sy','g',900,ARRAY['v','i'],ARRAY[{},{}],300)",
                sync_series('v', 900, 1100),
                sync_series('v', 900, 1100)
            )),
            "conflicting replay at chunk offset"
        );
        assert_eq!(Spi::get_one::<String>(ends).unwrap().unwrap(), before);
        assert_eq!(
            sy_err(&format!(
                "SELECT morlet_append_acquisition_raw('sy','g',1000,ARRAY['v'],ARRAY[{}])",
                sync_series('v', 0, 10)
            )),
            "a synchronous append needs every role of acquisition g exactly once: {i,v}"
        );
        assert_eq!(
            sy_err(&format!(
                "SELECT morlet_append_acquisition_raw('sy','g',1000,ARRAY['v','i'],ARRAY[{},{}])",
                sync_series('v', 0, 10),
                sync_series('i', 0, 11)
            )),
            "every role needs the same number of samples"
        );
        // declaring refuses mismatched members; a declared group takes no new channel
        Spi::run("SELECT morlet_start_recording('sy',r,rate,'x','g','{}',512,256,'zscore','none')
            FROM (VALUES ('h-a',1000),('h-b',500),('k-a',1000),('k-b',1000)) x(r,rate);
          SELECT morlet_create_acquisition('sy',a,'M1') FROM unnest(ARRAY['h','k']) a;
          SELECT morlet_add_acquisition_channel('sy','h','h-a','a'); SELECT morlet_add_acquisition_channel('sy','h','h-b','b');
          SELECT morlet_add_acquisition_channel('sy','k','k-a','a'); SELECT morlet_add_acquisition_channel('sy','k','k-b','b',5)").unwrap();
        assert_eq!(
            sy_err("SELECT morlet_declare_sync('sy','h',1000)"),
            "member b (h-b) is sampled at 500 Hz, not 1000 Hz"
        );
        assert_eq!(
            sy_err("SELECT morlet_declare_sync('sy','k',1000)"),
            "member b (k-b) needs offset 0, clock source daq and an exact offset"
        );
        Spi::run(&format!(
            "SELECT morlet_start_recording('sy',r,1000,'x','g','{{}}',512,256,'zscore','none') FROM unnest(ARRAY['m-a','m-b']) r;
             SELECT morlet_create_acquisition('sy','m','M1');
             SELECT morlet_add_acquisition_channel('sy','m','m-a','a'); SELECT morlet_add_acquisition_channel('sy','m','m-b','b');
             SELECT morlet_append_chunks_raw('sy','m-a',0,{},300); SELECT morlet_append_chunks_raw('sy','m-b',0,{},400)",
            sync_series('v', 0, 1000),
            sync_series('v', 0, 1000)
        ))
        .unwrap();
        assert_eq!(
            sy_err("SELECT morlet_declare_sync('sy','m',1000)"),
            "members of acquisition m have different chunk boundaries"
        );
        assert_eq!(
            sy_err("SELECT morlet_start_recording('sy','x-new',1000,'x','g'); SELECT morlet_add_acquisition_channel('sy','g','x-new','extra')"),
            "acquisition g is synchronous: its members are fixed"
        );
        // memory: moving samples of only one member is refused; moving both is not
        Spi::run("SELECT morlet_enable_memory('sy');
          CREATE TEMP TABLE sy_ep AS SELECT e AS id,o FROM morlet_add_episodes('sy','[
            {\"recording_id\":\"g-v\",\"start_sample\":0,\"end_sample\":300},
            {\"recording_id\":\"g-i\",\"start_sample\":0,\"end_sample\":300}]') WITH ORDINALITY x(e,o)").unwrap();
        let run = one("SELECT morlet_start_memory_run('sy','test','1')");
        let ep = |o: i64| one(&format!("SELECT id FROM sy_ep WHERE o={o}"));
        assert_eq!(
            sy_err(&format!(
                "SELECT * FROM morlet_set_level('sy',{run},'[{{\"episode_id\":{},\"level\":3}}]')",
                ep(1)
            )),
            "these moves would change only some members of synchronous acquisition g"
        );
        assert_eq!(
            sy_err(&format!(
                "SELECT * FROM morlet_set_level('sy',{run},'[{{\"episode_id\":{},\"level\":1}}]')",
                ep(1)
            )),
            ""
        ); // level 1 keeps every sample
        assert_eq!(
            sy_err(&format!(
                "SELECT * FROM morlet_set_level('sy',{run},'[{{\"episode_id\":{},\"level\":3}},{{\"episode_id\":{},\"level\":3}}]')",
                ep(1),
                ep(2)
            )),
            ""
        );
        // compacted samples: synchronous statistics and reads fail closed
        assert_eq!(
            sy_err("SELECT * FROM morlet_acquisition_cross_stats('sy','g','v','i',0,1000)"),
            "samples 0..1000 are not stored in both v and i"
        );
        // a member hidden by row security makes reads fail rather than return part of the group
        Spi::run("ALTER TABLE sy ENABLE ROW LEVEL SECURITY; SELECT morlet_enable_row_security('sy'); CREATE ROLE morlet_sync_reader;
          GRANT SELECT ON ALL TABLES IN SCHEMA public TO morlet_sync_reader;
          CREATE POLICY sy_some ON sy FOR SELECT TO morlet_sync_reader USING (recording_id<>'g-i');
          SET LOCAL ROLE morlet_sync_reader").unwrap();
        assert_eq!(
            sy_err("SELECT * FROM morlet_read_sync_raw('sy','g',300,600)"),
            "not every member of synchronous acquisition g is visible to this role"
        );
        Spi::run("RESET ROLE").unwrap();
        // verify flags a group whose members disagree (a chunk removed behind the extension's back)
        Spi::run("DELETE FROM sy_chunks WHERE recording_id='g-v' AND start_sample=900").unwrap();
        let problems = Spi::get_one::<String>(
            "SELECT array_to_string(problems,'; ') FROM morlet_verify('sy') WHERE recording_id='g-v'",
        )
        .unwrap()
        .unwrap();
        assert!(
            problems.contains("synchronous acquisition g: chunk boundaries differ from g-i"),
            "{problems}"
        );
    }

    #[pg_test]
    fn ingest_hold_refuses_new_samples_with_disk_full_and_allows_replays() {
        // #287: the steward sets the hold at the disk reserve; appends that would store samples fail with 53100.
        Spi::run("SELECT morlet_create_stream_collection('public','ih');
          SELECT morlet_start_recording('ih','r',1000,'x','g','{}',512,256,'zscore','none');
          SELECT morlet_append_chunk('ih','r',0,ARRAY(SELECT i::float8 FROM generate_series(0,99) i));
          CREATE FUNCTION pg_temp.ih_err(q text) RETURNS text LANGUAGE plpgsql AS $$
            BEGIN EXECUTE q; RETURN ''; EXCEPTION WHEN OTHERS THEN RETURN SQLSTATE||' '||SQLERRM; END $$").unwrap();
        let err = |q: &str| {
            Spi::get_one::<String>(&format!(
                "SELECT pg_temp.ih_err({})",
                pgrx::spi::quote_literal(q)
            ))
            .unwrap()
            .unwrap()
        };
        let one = |q: &str| Spi::get_one::<bool>(q).unwrap().unwrap();
        assert!(one(
            "SELECT morlet_set_ingest_hold('disk reserve reached (steward)')"
        ));
        assert!(!one(
            "SELECT morlet_set_ingest_hold('disk reserve reached (steward)')"
        ));
        let refused = err("SELECT morlet_append_chunk('ih','r',100,ARRAY[1,2,3]::float8[])");
        assert!(
            refused.starts_with("53100 new samples are refused since "),
            "{refused}"
        );
        assert!(
            refused.ends_with(": disk reserve reached (steward)"),
            "{refused}"
        );
        assert!(err("SELECT morlet_append_chunks_raw('ih','r',100,morlet_float8_le_bytes(ARRAY[1,2,3]::float8[]),2)")
            .starts_with("53100 "));
        // an identical replay stores nothing and is allowed
        assert_eq!(err("SELECT morlet_append_chunk('ih','r',0,ARRAY(SELECT i::float8 FROM generate_series(0,99) i))"), "");
        assert!(one("SELECT morlet_release_ingest_hold()"));
        assert!(!one("SELECT morlet_release_ingest_hold()"));
        assert_eq!(
            err("SELECT morlet_append_chunk('ih','r',100,ARRAY[1,2,3]::float8[])"),
            ""
        );
        assert_eq!(
            Spi::get_one::<i64>("SELECT (checkpoint->>'end')::bigint FROM ih").unwrap(),
            Some(103)
        );
    }

    #[pg_test]
    fn rollups_are_read_through_the_index() {
        // A year of chunks took 18 s with roll-ups when the planner scanned every chunk and roll-up for the gaps
        // (#219). Here: 6,800 chunks (34 appended, copied forward 199 times) and their level-1 and level-2 roll-ups.
        // A long interval must read no table sequentially and only the few chunks at its edges.
        Spi::run("SELECT morlet_create_stream_collection('public','ri'); SELECT morlet_start_recording('ri','A',1000,'x','g','{}',512,256,'zscore','none');
          DO $$ DECLARE k integer; s bigint:=0; BEGIN
            FOR k IN 0..33 LOOP
              PERFORM morlet_append_chunk('ri','A',s,array_fill((k%7)*1.5,ARRAY[CASE WHEN k%5=0 THEN 30001 ELSE 32768 END]));
              s:=s+CASE WHEN k%5=0 THEN 30001 ELSE 32768 END;
            END LOOP;
            INSERT INTO ri_chunks SELECT c.recording_id,c.start_sample+r*s,c.sample_count,c.encoded,c.summary
              FROM ri_chunks c, generate_series(1,199) r;
            UPDATE ri SET checkpoint=checkpoint||jsonb_build_object('end',200*s,'next_start',200*s,'buffer_start',200*s);
          END $$;
          SELECT morlet_enable_rollups('ri'); SELECT morlet_build_rollups('ri','A'); ANALYZE ri_chunks; ANALYZE ri_rollups;").unwrap();
        let one = |sql: &str| Spi::get_one::<i64>(sql).unwrap().unwrap();
        assert_eq!(one("SELECT count(*) FROM ri_chunks"), 6800);
        let read = || {
            one("SELECT sum(pg_stat_get_xact_tuples_returned(t))::bigint
                FROM unnest(ARRAY['ri_chunks'::regclass,'ri_rollups'::regclass]) t")
        };
        for (a, b, k) in [
            (12345, 218000000, 1),
            (0, 218000000, 37),
            (777, 150000000, 5),
        ] {
            let (seq0, fetched0) = (
                read(),
                one("SELECT pg_stat_get_xact_tuples_fetched('ri_chunks'::regclass)"),
            );
            Spi::run(&format!(
                "SELECT morlet_interval_buckets('ri','A',{a},{b},{k},'overview')"
            ))
            .unwrap();
            assert_eq!(
                read() - seq0,
                0,
                "{a}..{b}/{k}: no table is read sequentially"
            );
            let chunks =
                one("SELECT pg_stat_get_xact_tuples_fetched('ri_chunks'::regclass)") - fetched0;
            assert!(
                chunks < 100 * k,
                "{a}..{b}/{k}: {chunks} chunks read, only the edges are needed"
            );
        }
    }

    #[pg_test]
    fn rollups_survive_compaction_and_go_with_forgotten_samples() {
        Spi::run("SELECT morlet_create_stream_collection('public','rf'); SELECT morlet_start_recording('rf','A',1000,'x','g','{}',512,256,'zscore','none');
          SELECT morlet_append_chunk('rf','A',k*32768,CASE WHEN k BETWEEN 30 AND 40
              THEN ARRAY(SELECT sin(i/7.0)*(1+k%5) FROM generate_series(1,32768) i) ELSE array_fill(k*0.5,ARRAY[32768]) END)
            FROM generate_series(0,127) k ORDER BY k;
          SELECT morlet_enable_memory('rf'); SELECT morlet_enable_rollups('rf');
          CREATE TEMP TABLE ep AS SELECT e AS id FROM morlet_add_episodes('rf','[{\"recording_id\":\"A\",\"start_sample\":1100000,\"end_sample\":1200000}]') e;").unwrap();
        let one = |sql: &str| Spi::get_one::<i64>(sql).unwrap().unwrap();
        assert_eq!(one("SELECT morlet_build_rollups('rf','A')"), 4);
        let stats = |a: i64, b: i64| {
            Spi::get_one::<String>(&format!("SELECT string_agg(encode(float8send(v),'hex'),',') FROM morlet_interval_buckets('rf','A',{a},{b},1,'statistics') s, unnest(s) v"))
                .unwrap()
                .unwrap()
        };
        let (all, tail) = (stats(0, 4194304), stats(2097152, 4194304));
        let id = one("SELECT id FROM ep");
        let run = one("SELECT morlet_start_memory_run('rf','test','1')");
        Spi::run(&format!(
            "SELECT * FROM morlet_set_level('rf',{run},'[{{\"episode_id\":{id},\"level\":3}}]')"
        ))
        .unwrap();
        assert_eq!(one("SELECT count(*) FROM rf_kept_summaries"), 2);
        assert_eq!(
            one("SELECT count(*) FROM rf_rollups"),
            4,
            "level 3 keeps the summaries, so the roll-ups stay"
        );
        assert_eq!(stats(0, 4194304), all);
        let derived = one(&format!("SELECT derived_removed FROM morlet_set_level('rf',{run},'[{{\"episode_id\":{id},\"level\":4}}]')"));
        assert_eq!(
            derived, 1,
            "the level-1 roll-up holding the forgotten chunks"
        );
        assert_eq!(one("SELECT count(*) FROM rf_rollups"), 3);
        assert_eq!(stats(2097152, 4194304), tail);
        assert_eq!(one("SELECT morlet_build_rollups('rf','A')"), 0);
    }

    #[pg_test]
    fn rollups_are_skipped_for_readers_who_may_not_read_them() {
        Spi::run("SELECT morlet_create_stream_collection('public','rp'); SELECT morlet_start_recording('rp','A',1000,'x','g','{}',512,256,'zscore','none');
          SELECT morlet_append_chunk('rp','A',k*32768,array_fill((k%7)::float8,ARRAY[32768])) FROM generate_series(0,95) k ORDER BY k;
          SELECT morlet_enable_rollups('rp'); SELECT morlet_build_rollups('rp','A');
          CREATE ROLE rp_reader; GRANT SELECT ON rp, rp_chunks TO rp_reader;").unwrap();
        let q = "SELECT string_agg(encode(float8send(v),'hex'),',') FROM morlet_interval_buckets('rp','A',100,3000000,3,'overview') s, unnest(s) v";
        let all = Spi::get_one::<String>(q).unwrap().unwrap();
        Spi::run("SET LOCAL ROLE rp_reader").unwrap();
        assert_eq!(Spi::get_one::<String>(q).unwrap().unwrap(), all);
    }

    #[pg_test(
        error = "samples of recording A in 65536..131072 were compacted to level 4 (episode 1, ledger 1)"
    )]
    fn rollups_do_not_hide_forgotten_samples() {
        Spi::run("SELECT morlet_create_stream_collection('public','rg'); SELECT morlet_start_recording('rg','A',1000,'x','g','{}',512,256,'zscore','none');
          SELECT morlet_append_chunk('rg','A',k*32768,array_fill(k::float8,ARRAY[32768])) FROM generate_series(0,63) k ORDER BY k;
          SELECT morlet_enable_memory('rg'); SELECT morlet_enable_rollups('rg'); SELECT morlet_build_rollups('rg','A');
          SELECT morlet_set_level('rg',morlet_start_memory_run('rg','test','1'),
            jsonb_build_array(jsonb_build_object('episode_id',e,'level',4)))
          FROM morlet_add_episodes('rg','[{\"recording_id\":\"A\",\"start_sample\":65536,\"end_sample\":131072}]') e;
          SELECT * FROM morlet_interval_stats('rg','A',0,2097152);").unwrap();
    }

    #[pg_test]
    fn screened_search_with_idle_stretches_matches_the_full_path() {
        // Constant windows have distance 1 to every query; the screen now knows that instead of re-scoring
        // them (#284). A: a signal then a long idle stretch; B: idle throughout (the all-zero case of #279).
        Spi::run("SELECT morlet_create_stream_collection('public','idle'); SELECT morlet_enable_envelopes('idle'); SELECT morlet_start_recording('idle',r,1000,'x','g') FROM unnest(ARRAY['A','B']) r; SELECT morlet_append_chunk('idle',r,k*16384,ARRAY(SELECT CASE WHEN r = 'A' AND i < 32768 THEN sin(i/7.0)*(1+(i%97)/97.0) ELSE 0 END FROM generate_series(k*16384,k*16384+16383) i)) FROM unnest(ARRAY['A','B']) r, generate_series(0,2) k ORDER BY r,k; SELECT morlet_build_envelopes('idle',r,4096,512) FROM unnest(ARRAY['A','B']) r").unwrap();
        for k in [5, 100] {
            let q = format!("SELECT string_agg(recording_id||':'||start_sample||':'||distance,',' ORDER BY distance,recording_id,start_sample) FROM morlet_search_envelopes('idle',ARRAY(SELECT sin(i/6.5)*(1+(i%89)/89.0) FROM generate_series(0,4095) i),1000,'x','g','{{}}',{k},0.0075)");
            Spi::run("SET LOCAL morlet.exact_screen = on").unwrap();
            let screened = Spi::get_one::<String>(&q).unwrap().unwrap();
            Spi::run("SET LOCAL morlet.exact_screen = off").unwrap();
            assert_eq!(
                Spi::get_one::<String>(&q).unwrap().unwrap(),
                screened,
                "k = {k}"
            );
            let ones = screened.split(',').filter(|r| r.ends_with(":1")).count();
            assert_eq!(
                ones > 0,
                k == 100,
                "constant windows appear only when k exceeds the others: {screened}"
            );
        }
    }
    #[pg_test(error = "conflicting replay at chunk offset")]
    fn rejects_conflicting_chunk_replay() {
        Spi::run("SELECT morlet_create_stream_collection('public','replay_streams'); SELECT morlet_start_recording('replay_streams','A',4096,'x','g'); SELECT morlet_append_chunk('replay_streams','A',0,array_fill(0.::float8,ARRAY[137])); SELECT morlet_append_chunk('replay_streams','A',0,array_fill(1.::float8,ARRAY[137]))").unwrap();
    }
    #[pg_test]
    fn rejects_gapped_and_overlapping_chunk_offsets() {
        // After 0..1000: a gap (1001), an overlap of the stored chunk's tail (999) and an offset
        // inside it (500) are each rejected and leave the recording unchanged.
        Spi::run("SELECT morlet_create_stream_collection('public','offset_streams'); SELECT morlet_start_recording('offset_streams','A',4096,'x','g'); SELECT morlet_append_chunk('offset_streams','A',0,ARRAY(SELECT i::float8 FROM generate_series(0,999) i))").unwrap();
        Spi::run(r#"DO $$ DECLARE s bigint; msg text; BEGIN
          FOREACH s IN ARRAY ARRAY[1001,999,500] LOOP
            msg:=NULL;
            BEGIN
              PERFORM morlet_append_chunk('offset_streams','A',s,ARRAY(SELECT i::float8 FROM generate_series(s,s+99) i));
            EXCEPTION WHEN OTHERS THEN msg:=SQLERRM;
            END;
            IF msg IS DISTINCT FROM 'chunk offset must equal the next sample offset (no gaps, overlaps or replays)' THEN
              RAISE EXCEPTION 'offset %: %',s,coalesce(msg,'accepted');
            END IF;
          END LOOP;
        END $$"#).unwrap();
        assert_eq!(
            Spi::get_two::<i64, i64>("SELECT (SELECT received_samples FROM morlet_stream_status('offset_streams','A')),(SELECT count(*) FROM offset_streams_chunks)").unwrap(),
            (Some(1000), Some(1))
        );
        // the next contiguous offset is still accepted
        assert_eq!(Spi::get_one::<i64>("SELECT morlet_append_chunk('offset_streams','A',1000,ARRAY(SELECT i::float8 FROM generate_series(1000,1099) i))").unwrap(), Some(1100));
    }
    #[pg_test(error = "new row violates row-level security policy for table \"rls_streams\"")]
    fn blocked_checkpoint_update_rolls_back_append() {
        Spi::run("SELECT morlet_create_stream_collection('public','rls_streams'); SELECT morlet_start_recording('rls_streams','A',4096,'x','g'); ALTER TABLE rls_streams ENABLE ROW LEVEL SECURITY; CREATE POLICY read_streams ON rls_streams FOR SELECT USING(true); CREATE POLICY block_stream_updates ON rls_streams FOR UPDATE USING(true) WITH CHECK(false); CREATE ROLE morlet_stream_writer; GRANT SELECT,UPDATE ON rls_streams TO morlet_stream_writer; GRANT SELECT,INSERT ON rls_streams_chunks,rls_streams_segments TO morlet_stream_writer; SET LOCAL ROLE morlet_stream_writer; SELECT morlet_append_chunk('rls_streams','A',0,array_fill(0.::float8,ARRAY[512]))").unwrap();
    }
    #[pg_test]
    fn typed_segments_match_json_and_follow_writes() {
        Spi::run("SELECT morlet_create_collection('public','json_reference'); SELECT morlet_create_collection('public','typed_recordings'); INSERT INTO json_reference(sample_rate_hz,channel,unit,samples) VALUES (4096,'x','g',ARRAY(SELECT sin(i::float8/8) FROM generate_series(0,1535) i)); INSERT INTO typed_recordings(sample_rate_hz,channel,unit,samples) SELECT sample_rate_hz,channel,unit,samples FROM json_reference; SELECT morlet_enable_segments('json_reference'); SELECT morlet_enable_typed_segments('typed_recordings')").unwrap();
        let json = Spi::get_one::<JsonB>(
            "SELECT jsonb_agg(h) FROM morlet_search_recording('json_reference',1,0,512) h",
        )
        .unwrap()
        .unwrap();
        let typed = Spi::get_one::<JsonB>(
            "SELECT jsonb_agg(h) FROM morlet_search_recording('typed_recordings',1,0,512) h",
        )
        .unwrap()
        .unwrap();
        assert_eq!(json.0, typed.0);
        assert_eq!(
            Spi::get_one::<i32>("SELECT cardinality(morlet_segments) FROM typed_recordings")
                .unwrap()
                .unwrap(),
            5
        );
        Spi::run("DO $$ BEGIN UPDATE typed_recordings SET samples=array_fill(0.::float8,ARRAY[512]); RAISE EXCEPTION 'rollback'; EXCEPTION WHEN raise_exception THEN NULL; END $$").unwrap();
        assert_eq!(
            Spi::get_one::<i32>("SELECT cardinality(morlet_segments) FROM typed_recordings")
                .unwrap()
                .unwrap(),
            5
        );
        Spi::run("UPDATE typed_recordings SET samples=array_fill(0.::float8,ARRAY[512]),sample_rate_hz=8192").unwrap();
        assert_eq!(
            Spi::get_one::<i32>("SELECT cardinality(morlet_segments) FROM typed_recordings")
                .unwrap()
                .unwrap(),
            1
        );
        assert_eq!(Spi::get_one::<f64>("SELECT distance FROM morlet_search_features('typed_recordings',array_fill(0.::float8,ARRAY[512]),8192,'x','g')").unwrap().unwrap(),0.);
    }
    #[pg_test]
    fn typed_search_respects_row_security() {
        Spi::run("SELECT morlet_create_collection('public','rls_typed'); SELECT morlet_enable_typed_segments('rls_typed'); INSERT INTO rls_typed(sample_rate_hz,channel,unit,samples) VALUES (4096,'x','g',array_fill(0.::float8,ARRAY[512])),(4096,'x','g',array_fill(0.::float8,ARRAY[512])); ALTER TABLE rls_typed ENABLE ROW LEVEL SECURITY; CREATE POLICY visible_typed ON rls_typed USING (id=2); CREATE ROLE morlet_typed_reader; GRANT SELECT ON rls_typed TO morlet_typed_reader; SET LOCAL ROLE morlet_typed_reader").unwrap();
        assert_eq!(Spi::get_one::<i64>("SELECT recording_id FROM morlet_search_features('rls_typed',array_fill(0.::float8,ARRAY[512]),4096,'x','g')").unwrap().unwrap(),2);
    }
    #[pg_test]
    fn interval_search_and_overlap_policy() {
        Spi::run("SELECT morlet_create_collection('public','interval_recordings'); SELECT morlet_enable_segments('interval_recordings'); INSERT INTO interval_recordings(sample_rate_hz,channel,unit,samples) VALUES (4096,'x','g',array_fill(0.::float8,ARRAY[1536])),(4096,'x','g',array_fill(0.::float8,ARRAY[512]))").unwrap();
        assert_eq!(Spi::get_one::<Vec<i32>>("SELECT array_agg(start_sample ORDER BY distance,recording_id,start_sample) FROM morlet_search_features('interval_recordings',array_fill(0.::float8,ARRAY[512]),4096,'x','g','{}','zscore',10) WHERE recording_id=1").unwrap().unwrap(),vec![0,512,1024]);
        assert_eq!(Spi::get_one::<Vec<i32>>("SELECT array_agg(start_sample ORDER BY start_sample) FROM morlet_search_features('interval_recordings',array_fill(0.::float8,ARRAY[512]),4096,'x','g','{}','zscore',2)").unwrap().unwrap(),vec![0,512]);
        assert_eq!(Spi::get_one::<i64>("SELECT count(*) FROM morlet_search_features('interval_recordings',array_fill(0.::float8,ARRAY[512]),4096,'x','g','{}','zscore',10,NULL,NULL,NULL,false)").unwrap().unwrap(),6);
        assert_eq!(Spi::get_one::<Vec<i32>>("SELECT array_agg(start_sample ORDER BY start_sample) FROM morlet_search_recording('interval_recordings',1,0,512) WHERE recording_id=1").unwrap().unwrap(),vec![512,1024]);
        assert_eq!(Spi::get_one::<i64>("SELECT count(*) FROM morlet_search_recording('interval_recordings',1,0,512) WHERE recording_id=2").unwrap().unwrap(),1);
        assert_eq!(Spi::get_one::<i64>("SELECT count(*) FROM morlet_search_features('interval_recordings',NULL,4096,'x','g')").unwrap().unwrap(),0);
    }
    #[pg_test(
        error = "source exclusion requires recording ID and a valid half-open sample interval"
    )]
    fn rejects_partial_source_exclusion() {
        Spi::run("SELECT morlet_create_collection('public','partial_source'); SELECT * FROM morlet_search_features('partial_source',array_fill(0.::float8,ARRAY[512]),4096,'x','g','{}','zscore',10,1)").unwrap();
    }
    #[pg_test(error = "source interval exceeds recording length")]
    fn rejects_out_of_bounds_source() {
        Spi::run("SELECT morlet_create_collection('public','short_source'); INSERT INTO short_source(sample_rate_hz,channel,unit,samples) VALUES (4096,'x','g',array_fill(0.::float8,ARRAY[512])); SELECT * FROM morlet_search_recording('short_source',1,256,768)").unwrap();
    }
    #[pg_test(error = "source recording does not exist or is not visible")]
    fn source_query_respects_row_security() {
        Spi::run("SELECT morlet_create_collection('public','rls_source'); INSERT INTO rls_source(sample_rate_hz,channel,unit,samples) VALUES (4096,'x','g',array_fill(0.::float8,ARRAY[512])); ALTER TABLE rls_source ENABLE ROW LEVEL SECURITY; CREATE POLICY visible_rows ON rls_source USING (id=2); CREATE ROLE morlet_interval_reader; GRANT SELECT ON rls_source TO morlet_interval_reader; SET LOCAL ROLE morlet_interval_reader; SELECT * FROM morlet_search_recording('rls_source',1,0,512)").unwrap();
    }
    #[pg_test]
    fn persisted_segments_follow_source_transactions() {
        Spi::run("SELECT morlet_create_collection('public','feature_recordings'); INSERT INTO feature_recordings(sample_rate_hz,channel,unit,samples) VALUES (4096,'x','g',ARRAY(SELECT sin(i::float8/8) FROM generate_series(0,1023) i)); SELECT morlet_enable_segments('feature_recordings',512,256,'none')").unwrap();
        assert_eq!(
            Spi::get_one::<i32>(
                "SELECT jsonb_array_length(morlet_grid->'segments') FROM feature_recordings"
            )
            .unwrap()
            .unwrap(),
            3
        );
        assert_eq!(Spi::get_one::<f64>("SELECT distance FROM morlet_search_features('feature_recordings',ARRAY(SELECT sin(i::float8/8) FROM generate_series(0,511) i),4096,'x','g','{}','none',1)").unwrap().unwrap(),0.);
        Spi::run("DO $$ BEGIN UPDATE feature_recordings SET samples=array_fill(0.::float8,ARRAY[512]); RAISE EXCEPTION 'rollback'; EXCEPTION WHEN raise_exception THEN NULL; END $$").unwrap();
        assert_eq!(
            Spi::get_one::<i32>(
                "SELECT jsonb_array_length(morlet_grid->'segments') FROM feature_recordings"
            )
            .unwrap()
            .unwrap(),
            3
        );
        Spi::run("UPDATE feature_recordings SET samples=array_fill(0.::float8,ARRAY[512]),sample_rate_hz=8192").unwrap();
        assert_eq!(Spi::get_one::<f64>("SELECT distance FROM morlet_search_features('feature_recordings',array_fill(0.::float8,ARRAY[512]),8192,'x','g','{}','none',1)").unwrap().unwrap(),0.);
        assert_eq!(Spi::get_one::<i64>("SELECT count(*) FROM morlet_search_features('feature_recordings',array_fill(0.::float8,ARRAY[512]),4096,'x','g','{}','none')").unwrap().unwrap(),0);
        let stored_distance = Spi::get_one::<f64>("SELECT distance FROM morlet_search_features('feature_recordings',ARRAY(SELECT sin(i::float8/8) FROM generate_series(0,511) i),8192,'x','g','{}','none',1)").unwrap().unwrap();
        let direct_distance = Spi::get_one::<f64>("SELECT morlet_feature_distance(ARRAY(SELECT sin(i::float8/8) FROM generate_series(0,511) i),array_fill(0.::float8,ARRAY[512]),8192)").unwrap().unwrap();
        assert!(stored_distance > 0.);
        assert!((stored_distance - direct_distance).abs() < 1e-12);
        assert_eq!(Spi::get_one::<i64>("SELECT count(*) FROM morlet_search_features('feature_recordings',array_fill(0.::float8,ARRAY[512]),8192,'x','g','{\"asset\":\"missing\"}','none')").unwrap().unwrap(),0);
        Spi::run("DELETE FROM feature_recordings").unwrap();
        assert_eq!(Spi::get_one::<i64>("SELECT count(*) FROM morlet_search_features('feature_recordings',array_fill(0.::float8,ARRAY[512]),8192,'x','g','{}','none')").unwrap().unwrap(),0);
    }
    #[pg_test(
        error = "incompatible segment representation: match window and normalization, or rebuild for the current extractor"
    )]
    fn rejects_incompatible_grid_query() {
        Spi::run("SELECT morlet_create_collection('public','incompatible_recordings'); SELECT morlet_enable_segments('incompatible_recordings'); INSERT INTO incompatible_recordings(sample_rate_hz,channel,unit,samples) VALUES (4096,'x','g',array_fill(0.::float8,ARRAY[512])); SELECT * FROM morlet_search_features('incompatible_recordings',array_fill(0.::float8,ARRAY[1024]),4096,'x','g')").unwrap();
    }
    #[pg_test(error = "permission denied for table private_features")]
    fn feature_search_respects_table_permissions() {
        Spi::run("SELECT morlet_create_collection('public','private_features'); SELECT morlet_enable_segments('private_features'); CREATE ROLE morlet_feature_reader; SET LOCAL ROLE morlet_feature_reader; SELECT * FROM public.morlet_search_features('public.private_features',array_fill(0.::float8,ARRAY[512]),4096,'x','g')").unwrap();
    }
    #[pg_test]
    fn collections_search_and_rollback() {
        Spi::run("SELECT morlet_create_collection('public','test_recordings')").unwrap();
        Spi::run("INSERT INTO test_recordings(sample_rate_hz,channel,unit,metadata,samples) VALUES (4096,'vibration','g','{\"asset\":\"A\"}',ARRAY(SELECT sin(i::float8/8) FROM generate_series(0,1023) i)),(4096,'vibration','g','{\"asset\":\"B\"}',array_fill(0.::float8,ARRAY[1024]))").unwrap();
        assert_eq!(Spi::get_one::<f64>("SELECT distance FROM morlet_search('test_recordings',ARRAY(SELECT sin(i::float8/8) FROM generate_series(0,511) i),4096,'vibration','g','{\"asset\":\"A\"}','none',256,1)").unwrap().unwrap(),0.);
        assert_eq!(Spi::get_one::<i64>("SELECT count(*) FROM morlet_search('test_recordings',array_fill(0.::float8,ARRAY[512]),4096,'vibration','g','{\"asset\":\"B\"}')").unwrap().unwrap(),3);
        assert_eq!(Spi::get_one::<i64>("SELECT count(*) FROM morlet_search('test_recordings',array_fill(0.::float8,ARRAY[512]),4096,'other','g')").unwrap().unwrap(),0);
        Spi::run("DO $$ BEGIN DELETE FROM test_recordings; RAISE EXCEPTION 'rollback'; EXCEPTION WHEN raise_exception THEN NULL; END $$").unwrap();
        assert_eq!(
            Spi::get_one::<i64>("SELECT count(*) FROM test_recordings")
                .unwrap()
                .unwrap(),
            2
        );
    }
    #[pg_test(error = "permission denied for table private_recordings")]
    fn search_respects_table_permissions() {
        Spi::run("SELECT morlet_create_collection('public','private_recordings'); CREATE ROLE morlet_test_reader; SET LOCAL ROLE morlet_test_reader; SELECT * FROM public.morlet_search('public.private_recordings',array_fill(0.::float8,ARRAY[512]),4096,'x','g')").unwrap();
    }
    #[pg_test(error = "query must be a one-dimensional array starting at 1")]
    fn rejects_multidimensional_query() {
        Spi::run("SELECT morlet_create_collection('public','dim_recordings'); SELECT * FROM morlet_search('dim_recordings',array_fill(0.::float8,ARRAY[2,512]),4096,'x','g')").unwrap();
    }
    #[pg_test(error = "NULL waveform elements are unsupported")]
    fn collection_rejects_null_sample() {
        Spi::run("SELECT morlet_create_collection('public','bad_recordings'); INSERT INTO bad_recordings(sample_rate_hz,channel,unit,samples) VALUES (4096,'x','g',array_fill(NULL::float8,ARRAY[512]))").unwrap();
    }
    #[pg_test(
        error = "search exceeds 4096 candidate windows; narrow the metadata filter or increase stride"
    )]
    fn search_budget() {
        Spi::run("SELECT morlet_create_collection('public','budget_recordings'); INSERT INTO budget_recordings(sample_rate_hz,channel,unit,samples) VALUES (4096,'x','g',array_fill(0.::float8,ARRAY[8192])); SELECT * FROM morlet_search('budget_recordings',array_fill(0.::float8,ARRAY[512]),4096,'x','g','{}','none',1)").unwrap();
    }
    #[pg_test]
    fn go_fixture_through_sql() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../../testdata/morlet-energy-v1/tone.json"))
                .unwrap();
        let values = fixture["capture"]["samples"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap().to_string())
            .collect::<Vec<_>>()
            .join(",");
        let signature = Spi::get_one::<JsonB>(&format!(
            "SELECT morlet_signature(ARRAY[{values}]::float8[],4096.)"
        ))
        .unwrap()
        .unwrap();
        assert_eq!(signature.0["version"], fixture["signature"]["version"]);
        assert_eq!(
            signature.0["tokens"].as_array().unwrap().len(),
            fixture["signature"]["tokens"].as_array().unwrap().len()
        );
        let features = Spi::get_one::<Vec<f64>>(&format!(
            "SELECT morlet_features(ARRAY[{values}]::float8[],4096.)"
        ))
        .unwrap()
        .unwrap();
        assert_eq!(features.len(), 15);
        for (actual, expected) in features.iter().zip(fixture["features"].as_array().unwrap()) {
            let expected = expected.as_f64().unwrap();
            assert!((actual - expected).abs() <= 1e-10 + 1e-9 * expected.abs());
        }
        assert_eq!(Spi::get_one::<f64>(&format!("SELECT morlet_feature_distance(ARRAY[{values}]::float8[],ARRAY[{values}]::float8[],4096.)")).unwrap().unwrap(),0.);
        assert!(
            Spi::get_one::<JsonB>("SELECT morlet_signature(NULL::float8[],4096.)")
                .unwrap()
                .is_none()
        );
        assert!(Spi::get_one::<Vec<f64>>(
            "SELECT morlet_features(array_fill(0.::float8,ARRAY[512]),NULL::float8)"
        )
        .unwrap()
        .is_none());
        assert_eq!(
            Spi::get_one::<String>("SELECT morlet_extractor_version()")
                .unwrap()
                .unwrap(),
            "morlet-energy-v1"
        );
    }
    #[pg_test(error = "Morlet extraction requires 512..32768 samples")]
    fn rejects_short_morlet_input() {
        Spi::run("SELECT morlet_features(ARRAY[1.]::float8[],4096.)").unwrap();
    }
    #[pg_test(error = "sample_rate_hz must be finite and in [128,200000]")]
    fn rejects_invalid_morlet_rate() {
        Spi::run("SELECT morlet_signature(array_fill(0.::float8,ARRAY[512]),'NaN'::float8)")
            .unwrap();
    }
    #[pg_test]
    fn sql_functions() {
        // The crate version must follow the SQL extension version (it drifted twice).
        assert_eq!(
            Spi::get_one::<bool>("SELECT morlet_version() = (SELECT default_version FROM pg_available_extensions WHERE name = 'pg_morlet')")
                .unwrap(),
            Some(true)
        );
        assert_eq!(
            Spi::get_one::<f64>("SELECT morlet_rms(ARRAY[3.0,4.0]::float8[])")
                .unwrap()
                .unwrap(),
            (12.5_f64).sqrt()
        );
        assert!(Spi::get_one::<f64>("SELECT morlet_distance(ARRAY[1.,2.,3.]::float8[], ARRAY[12.,14.,16.]::float8[], 'zscore')").unwrap().unwrap() < 1e-12);
        assert_eq!(
            Spi::get_one::<Vec<f64>>("SELECT morlet_normalize(ARRAY[2.,2.]::float8[], 'zscore')")
                .unwrap()
                .unwrap(),
            vec![0., 0.]
        );
        assert!(Spi::get_one::<f64>("SELECT morlet_rms(NULL::float8[])")
            .unwrap()
            .is_none());
        assert!(
            Spi::get_one::<Vec<f64>>("SELECT morlet_normalize(NULL::float8[], 'zscore')")
                .unwrap()
                .is_none()
        );
        assert!(Spi::get_one::<f64>(
            "SELECT morlet_distance(NULL::float8[], ARRAY[1.]::float8[], 'none')"
        )
        .unwrap()
        .is_none());
        assert!(Spi::get_one::<f64>(
            "SELECT morlet_distance(ARRAY[1.]::float8[], ARRAY[1.]::float8[], NULL::text)"
        )
        .unwrap()
        .is_none());
    }
    #[pg_test(error = "samples must be finite and within +/-1e9")]
    fn rejects_nonfinite() {
        Spi::run("SELECT morlet_rms(ARRAY['NaN'::float8])").unwrap();
    }
    #[pg_test(error = "waveform must contain 1..32768 samples")]
    fn rejects_empty() {
        Spi::run("SELECT morlet_rms(ARRAY[]::float8[])").unwrap();
    }
    #[pg_test(error = "NULL waveform elements are unsupported")]
    fn rejects_null_elements() {
        Spi::run("SELECT morlet_rms(ARRAY[1.,NULL]::float8[])").unwrap();
    }
    #[pg_test(error = "waveforms must have equal lengths")]
    fn rejects_unequal_lengths() {
        Spi::run("SELECT morlet_distance(ARRAY[1.]::float8[],ARRAY[1.,2.]::float8[],'none')")
            .unwrap();
    }

    // Triggered captures (#688, docs/triggered-captures.md). Expected fingerprints are SHA-256 digests of hand-written
    // RFC 8785 strings, computed with Python's hashlib; expected IDs likewise (4-byte big-endian length, then the UTF-8
    // bytes of each part); offsets and statistics are computed by hand in the comments.
    const CAPTURE_SETUP: &str = r#"
        SELECT morlet_create_stream_collection('public','cap');
        SELECT morlet_enable_acquisitions('cap');
        SELECT morlet_enable_captures('cap');
        SELECT morlet_create_capture_series('cap','axis-3','M7','triggered','{"vendor":"v","firmware":"1.2"}');
        CREATE FUNCTION pg_temp.err(q text) RETURNS text LANGUAGE plpgsql AS $f$ BEGIN EXECUTE q; RETURN 'ok';
          EXCEPTION WHEN OTHERS THEN RETURN SQLERRM; END $f$;
        CREATE FUNCTION pg_temp.le(a float8[]) RETURNS bytea LANGUAGE sql AS $f$ SELECT morlet_float8_le_bytes(a) $f$;
        CREATE FUNCTION pg_temp.sq(a float8, n integer) RETURNS bytea LANGUAGE sql AS $f$
          SELECT morlet_float8_le_bytes(ARRAY(SELECT CASE WHEN i%2=0 THEN a ELSE -a END FROM generate_series(0,n-1) i)) $f$;
        CREATE FUNCTION pg_temp.b() RETURNS jsonb LANGUAGE sql AS $f$
          SELECT '{"roles":{"x":{"rate_hz":"1000","buffer_samples":8,"pretrigger_samples":2}}}'::jsonb $f$;
    "#;
    const SETUP_A_FINGERPRINT: &str =
        "51067c05b5781ec29358fc9becb8afe4f4df65ec90d397e5ee831ef56fb07cf6";

    fn capture_setup() {
        Spi::run(CAPTURE_SETUP).unwrap();
    }
    fn cap_text(q: &str) -> String {
        Spi::get_one::<String>(q)
            .unwrap()
            .unwrap_or_else(|| "<NULL>".into())
    }
    fn cap_err(q: &str) -> String {
        Spi::get_one_with_args::<String>("SELECT pg_temp.err($1)", &[q.into()])
            .unwrap()
            .unwrap()
    }
    fn cap_assert_err(q: &str, needle: &str) {
        let e = cap_err(q);
        assert!(
            e.contains(needle),
            "{q}\n  expected an error containing {needle:?}, got {e:?}"
        );
    }

    #[pg_test]
    fn capture_fingerprints_follow_rfc8785() {
        capture_setup();
        // Members in another order, with whitespace; escapes and a non-ASCII character in a string.
        let a = r#"'{"trigger": {"source": "ia", "level": "-1.5", "edge": "rising", "hysteresis": "0.05"},
            "roles": {"vib": {"unit": "g", "rate_hz": "25600", "pretrigger_samples": 8, "buffer_samples": 32},
                      "ia": {"rate_hz": "8000", "quantum": "0.001", "unit": "A", "channel": "I phase A",
                             "buffer_samples": 16, "pretrigger_samples": 4}},
            "buffer_note": "line1\nline2 \"q\" µ"}'::jsonb"#;
        assert_eq!(
            cap_text(&format!(
                "SELECT convert_from(morlet_capture_setup_canonical({a}),'UTF8')"
            )),
            r#"{"buffer_note":"line1\nline2 \"q\" µ","roles":{"ia":{"buffer_samples":16,"channel":"I phase A","pretrigger_samples":4,"quantum":"0.001","rate_hz":"8000","unit":"A"},"vib":{"buffer_samples":32,"pretrigger_samples":8,"rate_hz":"25600","unit":"g"}},"trigger":{"edge":"rising","hysteresis":"0.05","level":"-1.5","source":"ia"}}"#
        );
        assert_eq!(
            cap_text(&format!("SELECT morlet_capture_fingerprint({a})")),
            SETUP_A_FINGERPRINT
        );
        assert_eq!(
            cap_text("SELECT morlet_capture_fingerprint(pg_temp.b())"),
            "423b2e64ed4d3146070ce53bf5f5ac2e3557ac4e0aee449b7888e0073c982084"
        );
        assert_eq!(
            cap_text(
                r#"SELECT morlet_capture_fingerprint('{ "roles" : {"x":{"pretrigger_samples":2,"rate_hz":"1000","buffer_samples":8}}}')"#
            ),
            "423b2e64ed4d3146070ce53bf5f5ac2e3557ac4e0aee449b7888e0073c982084",
            "member order and whitespace do not change the fingerprint"
        );
        // Members sorted by UTF-16 code units: U+1F600 (D83D DE00) before U+FB01, unlike code point order.
        let c = r#"'{"ﬁ":1,"😀":2,"roles":{"x":{"rate_hz":"1000","buffer_samples":8,"pretrigger_samples":2}}}'::jsonb"#;
        assert_eq!(
            cap_text(&format!(
                "SELECT convert_from(morlet_capture_setup_canonical({c}),'UTF8')"
            )),
            r#"{"roles":{"x":{"buffer_samples":8,"pretrigger_samples":2,"rate_hz":"1000"}},"😀":2,"ﬁ":1}"#
        );
        assert_eq!(
            cap_text(&format!("SELECT morlet_capture_fingerprint({c})")),
            "925ddb20b42a02e719cd7bc7a3faab123423d466c2139dcc68f1f184524e1ac7"
        );
        let refuse = |role: &str, extra: &str, needle: &str| {
            cap_assert_err(
                &format!(
                    r#"SELECT morlet_capture_fingerprint('{{"roles":{{"x":{{{role}}}}}{extra}}}')"#
                ),
                needle,
            )
        };
        let ok_role = r#""rate_hz":"1000","buffer_samples":8,"pretrigger_samples":2"#;
        for bad in [
            "1000.0", "01000", "1e3", "1000.", ".5", "+1000", "-0", " 1000",
        ] {
            refuse(
                &format!(r#""rate_hz":"{bad}","buffer_samples":8,"pretrigger_samples":2"#),
                "",
                "must be a normalized decimal string",
            );
        }
        refuse(
            r#""rate_hz":1000,"buffer_samples":8,"pretrigger_samples":2"#,
            "",
            "must be a normalized decimal string",
        );
        refuse(
            r#""rate_hz":"-1000","buffer_samples":8,"pretrigger_samples":2"#,
            "",
            "must be positive",
        );
        refuse(
            &format!(r#"{ok_role},"quantum":"0""#),
            "",
            "must be positive",
        );
        refuse(
            ok_role,
            r#","trigger":{"level":0.5}"#,
            "setup numbers must be integers",
        );
        refuse(
            ok_role,
            r#","trigger":{"level":"5E-1"}"#,
            "trigger.level must be a normalized decimal string",
        );
        refuse(ok_role, r#","n":9007199254740992"#, "below 2^53");
        refuse(ok_role, r#","n":-9007199254740992"#, "below 2^53");
        refuse(
            ok_role,
            r#","n":18446744073709551616"#,
            "setup numbers must be integers",
        );
        refuse(ok_role, r#","flag":true"#, "no booleans or null");
        refuse(ok_role, r#","none":null"#, "no booleans or null");
        refuse(
            r#""rate_hz":"1000","buffer_samples":8,"pretrigger_samples":9"#,
            "",
            "pretrigger_samples must be",
        );
        // Buffers are capped at the whole-interval indicator limit, so every capture can be compared.
        refuse(
            r#""rate_hz":"1000","buffer_samples":4194305,"pretrigger_samples":2"#,
            "",
            "buffer_samples must be 1..4194304 (the indicator limit per capture recording)",
        );
        refuse(
            r#""rate_hz":"1000","buffer_samples":8.0,"pretrigger_samples":2"#,
            "",
            "setup numbers must be integers",
        );
        refuse(&format!(r#"{ok_role},"unit":3"#), "", "must be a string");
        assert_eq!(
            cap_text(
                r#"SELECT (morlet_capture_fingerprint('{"roles":{"x":{"rate_hz":"1000","buffer_samples":8,"pretrigger_samples":2}},"n":9007199254740991}') IS NOT NULL)::text"#
            ),
            "true"
        );
        cap_assert_err(
            "SELECT morlet_capture_fingerprint('[]')",
            "must be a JSON object",
        );
        cap_assert_err(
            r#"SELECT morlet_capture_fingerprint('{"roles":{}}')"#,
            "must not be empty",
        );
        // The setup table recomputes the fingerprint: a row cannot claim another setup's fingerprint.
        cap_assert_err(
            &format!("INSERT INTO cap_capture_setups VALUES ('{SETUP_A_FINGERPRINT}',pg_temp.b())"),
            "violates check constraint",
        );
    }

    #[pg_test]
    fn capture_series_choose_their_extractor() {
        // #697: a series with extractor 'none' stores raw samples only; the default series keeps segments.
        capture_setup();
        Spi::run(r#"
            SELECT morlet_create_capture_series('cap','raw-1','M7','triggered','{}','none');
            CREATE FUNCTION pg_temp.c() RETURNS jsonb LANGUAGE sql AS $f$
              SELECT '{"roles":{"x":{"rate_hz":"1000","buffer_samples":2048,"pretrigger_samples":2}}}'::jsonb $f$;
            CREATE FUNCTION pg_temp.x() RETURNS bytea LANGUAGE sql AS $f$
              SELECT pg_temp.le(ARRAY(SELECT round(1000*sin(i/7.))/1000 FROM generate_series(0,2047) i)) $f$;
            CREATE FUNCTION pg_temp.app(series text) RETURNS boolean LANGUAGE sql AS $f$
              SELECT morlet_append_capture('cap',series,'b',1,1767225600000000000,NULL,'daq',2,pg_temp.c(),
                ARRAY['x'],ARRAY[pg_temp.x()],true) $f$;
        "#).unwrap();
        assert_eq!(cap_text("SELECT pg_temp.app('raw-1')::text"), "true");
        assert_eq!(
            cap_text("SELECT pg_temp.app('raw-1')::text"),
            "false",
            "identical retry"
        );
        assert_eq!(cap_text("SELECT pg_temp.app('axis-3')::text"), "true");
        let per_series = cap_text(
            "SELECT string_agg(k.series_id||':'||st.extractor_version||':'||st.indexed_segments,' ' ORDER BY k.series_id)
               FROM cap_captures k JOIN cap_acq_channels c ON c.acquisition_id=k.acquisition_id,
                 morlet_stream_status('cap',c.recording_id) st",
        );
        assert!(
            per_series.starts_with("axis-3:morlet-energy-v1:")
                && per_series.ends_with(" raw-1:none:0"),
            "{per_series}"
        );
        assert!(
            !per_series.starts_with("axis-3:morlet-energy-v1:0 "),
            "{per_series}"
        );
        // the samples read back bit for bit, and comparison works without segments
        assert_eq!(
            cap_text(
                "SELECT (morlet_read_interval_raw('cap',c.recording_id,0,2048)=pg_temp.x())::text
                   FROM cap_captures k JOIN cap_acq_channels c ON c.acquisition_id=k.acquisition_id
                  WHERE k.series_id='raw-1'"
            ),
            "true"
        );
        assert_eq!(
            cap_text(
                "SELECT string_agg(DISTINCT status,',') FROM cap_captures k,
                   morlet_compare_capture('cap',k.acquisition_id) WHERE k.series_id='raw-1'"
            ),
            "insufficient_history"
        );
        // the extractor is part of the series: an identical call is a no-op, another extractor is refused
        assert_eq!(
            cap_text("SELECT morlet_create_capture_series('cap','raw-1','M7','triggered','{}','none')::text"),
            "false"
        );
        cap_assert_err(
            "SELECT morlet_create_capture_series('cap','raw-1','M7','triggered','{}')",
            "different attributes",
        );
        cap_assert_err(
            "SELECT morlet_create_capture_series('cap','raw-2','M7','triggered','{}','morlet-energy-lowrate-v1')",
            "extractor must be morlet-energy-v1 or none",
        );
        // the rate range holds for every series alike
        cap_assert_err(
            r#"SELECT morlet_append_capture('cap','raw-1','b',2,1767225601000000000,NULL,'daq',2,
                 '{"roles":{"x":{"rate_hz":"100","buffer_samples":8,"pretrigger_samples":2}}}',
                 ARRAY['x'],ARRAY[pg_temp.le(array_fill(0::float8,ARRAY[8]))],true)"#,
            "outside 128..200000",
        );
    }

    #[pg_test]
    fn capture_append_retry_and_trigger_aligned_reads() {
        capture_setup();
        Spi::run(r#"
            CREATE FUNCTION pg_temp.a() RETURNS jsonb LANGUAGE sql AS $f$ SELECT '{"buffer_note":"line1\nline2 \"q\" µ",
              "roles":{"ia":{"buffer_samples":16,"channel":"I phase A","pretrigger_samples":4,"quantum":"0.001",
                "rate_hz":"8000","unit":"A"},"vib":{"buffer_samples":32,"pretrigger_samples":8,"rate_hz":"25600","unit":"g"}},
              "trigger":{"edge":"rising","hysteresis":"0.05","level":"-1.5","source":"ia"}}'::jsonb $f$;
            CREATE FUNCTION pg_temp.ia() RETURNS bytea LANGUAGE sql AS $f$
              SELECT pg_temp.le(ARRAY(SELECT CASE WHEN i=0 THEN '-0'::float8 ELSE (i-4)*0.5 END FROM generate_series(0,15) i)) $f$;
            CREATE FUNCTION pg_temp.vib() RETURNS bytea LANGUAGE sql AS $f$
              SELECT pg_temp.le(ARRAY(SELECT sin(i) FROM generate_series(0,31) i)) $f$;
            CREATE FUNCTION pg_temp.app(roles text[],samples bytea[],t bigint DEFAULT 1767225600123456789,
              u bigint DEFAULT 1000,setup jsonb DEFAULT pg_temp.a(),ts bigint DEFAULT 4) RETURNS boolean LANGUAGE sql AS $f$
              SELECT morlet_append_capture('cap','axis-3','boot-1',7,t,u,'controller',ts,setup,roles,samples,true) $f$;
        "#).unwrap();
        assert_eq!(
            cap_text(
                "SELECT pg_temp.app(ARRAY['ia','vib'],ARRAY[pg_temp.ia(),pg_temp.vib()])::text"
            ),
            "true"
        );
        assert_eq!(
            cap_text(
                "SELECT pg_temp.app(ARRAY['ia','vib'],ARRAY[pg_temp.ia(),pg_temp.vib()])::text"
            ),
            "false",
            "identical retry"
        );
        let state = "SELECT (SELECT count(*) FROM cap_acq)||'/'||(SELECT count(*) FROM cap)||'/'||(SELECT count(*) FROM cap_chunks)
            ||'/'||(SELECT count(*) FROM cap_captures)||'/'||(SELECT count(*) FROM cap_capture_setups)";
        assert_eq!(cap_text(state), "1/2/2/1/1");
        // The opaque IDs (hashlib: sha256 of length-prefixed "capture","seq","axis-3","boot-1","7", then of
        // "capture-role", acquisition ID, role).
        assert_eq!(
            cap_text("SELECT acquisition_id FROM cap_captures"),
            "be6033768b9f01cd4edc2948c333212983ac78a98f0b9f78fc82c0954d57493d"
        );
        // Offsets: 4 samples at 8000 Hz = 500000 ns, 8 at 25600 Hz = 312500 ns, both exact.
        assert_eq!(
            cap_text("SELECT string_agg(role||'='||recording_id||':'||offset_ns||':'||offset_uncertainty_ns||':'||clock_source,',' ORDER BY role) FROM cap_acq_channels"),
            "ia=cfab0f53d2673e4f054c0fd7d5fec49e8bd735b03dadb97ca2dfc59acd90ff0e:-500000:0:controller,\
             vib=3bf252967f3fec1b13e1aedcadf5cbf8051a9aec9c59b18fea62696f96f60f9d:-312500:0:controller"
                .replace(' ', "")
        );
        assert_eq!(
            cap_text("SELECT string_agg(channel||'/'||unit||'/'||sample_rate_hz||'/'||sample_quantum||'/'||(checkpoint->>'end'),',' ORDER BY channel) FROM cap"),
            "I phase A/A/8000/0.001/16,vib/g/25600/1/32"
        );
        assert_eq!(
            cap_text(&format!(
                r#"SELECT bool_and(metadata='{{"capture":{{"series":"axis-3","fingerprint":"{SETUP_A_FINGERPRINT}"}}}}'::jsonb)::text FROM cap"#
            )),
            "true"
        );
        assert_eq!(
            cap_text("SELECT machine||' '||to_char(origin_utc AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI:SS.US') FROM cap_acq"),
            "M7 2026-01-01 00:00:00.123456"
        );
        assert_eq!(
            cap_text("SELECT epoch||'/'||seq||'/'||trigger_utc_ns||'/'||trigger_uncertainty_ns||'/'||trigger_sample||'/'||reference_role||'/'||complete||'/'||fingerprint FROM cap_captures"),
            format!("boot-1/7/1767225600123456789/1000/4/ia/true/{SETUP_A_FINGERPRINT}")
        );
        // Trigger-aligned reads: [-500 us, 0) is the pre-trigger part, [0, 1 ms) the first millisecond after it.
        let acq = "(SELECT acquisition_id FROM cap_captures)";
        assert_eq!(
            cap_text(&format!("SELECT string_agg(role||':'||start_sample||'-'||end_sample||'@'||trim_scale(start_time_ns),',' ORDER BY role) FROM morlet_read_acquisition_raw('cap',{acq},-500000,0)")),
            "ia:0-4@-500000,vib:0-8@-312500"
        );
        assert_eq!(
            cap_text(&format!("SELECT string_agg(role||':'||start_sample||'-'||end_sample,',' ORDER BY role) FROM morlet_read_acquisition_raw('cap',{acq},0,1000000)")),
            "ia:4-12,vib:8-32"
        );
        assert_eq!(
            cap_text(&format!("SELECT bool_and(samples=CASE role WHEN 'ia' THEN substring(pg_temp.ia() FROM 1 FOR 32) ELSE substring(pg_temp.vib() FROM 1 FOR 64) END)::text FROM morlet_read_acquisition_raw('cap',{acq},-500000,0)")),
            "true",
            "pre-trigger samples bit for bit, including -0"
        );
        assert_eq!(
            cap_text("SELECT bool_and(morlet_read_interval_raw('cap',recording_id,0,CASE role WHEN 'ia' THEN 16 ELSE 32 END)=CASE role WHEN 'ia' THEN pg_temp.ia() ELSE pg_temp.vib() END)::text FROM cap_acq_channels"),
            "true"
        );
        // Conflicting retries fail and change nothing: +0 for -0, one other sample, another trigger time or
        // uncertainty, another setup, another reference role, a missing role.
        for (q, needle) in [
            ("SELECT pg_temp.app(ARRAY['ia','vib'],ARRAY[pg_temp.le(ARRAY(SELECT CASE WHEN i=0 THEN 0 ELSE (i-4)*0.5 END FROM generate_series(0,15) i)),pg_temp.vib()])", "already exists with different"),
            ("SELECT pg_temp.app(ARRAY['ia','vib'],ARRAY[pg_temp.ia(),pg_temp.le(ARRAY(SELECT CASE WHEN i=31 THEN 7 ELSE sin(i) END FROM generate_series(0,31) i))])", "already exists with different"),
            ("SELECT pg_temp.app(ARRAY['ia','vib'],ARRAY[pg_temp.ia(),pg_temp.vib()],t=>1767225600123456790)", "already exists with different"),
            ("SELECT pg_temp.app(ARRAY['ia','vib'],ARRAY[pg_temp.ia(),pg_temp.vib()],u=>NULL)", "already exists with different"),
            ("SELECT pg_temp.app(ARRAY['ia','vib'],ARRAY[pg_temp.ia(),pg_temp.vib()],setup=>jsonb_set(pg_temp.a(),'{trigger,level}','\"-1.4\"'))", "already exists with different"),
            ("SELECT pg_temp.app(ARRAY['vib','ia'],ARRAY[pg_temp.vib(),pg_temp.ia()],ts=>8)", "already exists with different"),
            ("SELECT pg_temp.app(ARRAY['ia'],ARRAY[pg_temp.ia()])", "already exists with different"),
            ("SELECT morlet_append_capture('cap','axis-3','boot-1',7,1767225600123456789,1000,'controller',4,pg_temp.a(),ARRAY['ia','vib'],ARRAY[pg_temp.ia(),pg_temp.vib()],true,'{\"site\":\"x\"}')", "already exists with different"),
        ] {
            cap_assert_err(q, needle);
        }
        assert_eq!(cap_text(state), "1/2/2/1/1");
        assert_eq!(
            cap_text("SELECT count(*)::text FROM cap_capture_series"),
            "1"
        );
        // The search filter of the design: recording metadata restricts to a series or a setup.
        assert_eq!(
            cap_text(
                r#"SELECT count(*)::text FROM cap WHERE metadata @> '{"capture":{"series":"axis-3"}}'"#
            ),
            "2"
        );
    }

    #[pg_test]
    fn capture_members_reject_all_append_paths() {
        capture_setup();
        for (seq, complete, n) in [(1, true, 8), (2, false, 4)] {
            Spi::run(&format!("SELECT morlet_append_capture('cap','axis-3','boot',{seq},{seq}*1000000000,0,'daq',2,pg_temp.b(),ARRAY['x'],ARRAY[pg_temp.sq(1,{n})],{complete})")).unwrap();
            let rid = cap_text(&format!("SELECT c.recording_id FROM cap_acq_channels c JOIN cap_captures k USING(acquisition_id) WHERE k.seq={seq}"));
            for call in [
                format!("morlet_append_chunk('cap','{rid}',{n},ARRAY[99.]::float8[])"),
                format!("morlet_append_chunk_raw('cap','{rid}',{n},pg_temp.le(ARRAY[99.]::float8[]))"),
                format!("morlet_append_chunks_raw('cap','{rid}',{n},pg_temp.le(ARRAY[99.,100.]::float8[]),1)"),
                format!("morlet_append_encoded_chunk('cap','{rid}',{n},morlet_encode_chunk(ARRAY[99.]::float8[],1))"),
                format!("morlet_append_chunks('cap','{rid}',ARRAY[ROW({n},ARRAY[99.]::float8[])]::morlet_input_chunk[])"),
            ] {
                cap_assert_err(&format!("SELECT {call}"), "cannot be extended");
                assert_eq!(cap_text(&format!("SELECT end_sample::text FROM cap WHERE recording_id='{rid}'")), n.to_string());
                assert_eq!(cap_text(&format!("SELECT sum(sample_count)::text FROM cap_chunks WHERE recording_id='{rid}'")), n.to_string());
            }
            assert_eq!(
                cap_text(&format!(
                    "SELECT morlet_append_chunk_raw('cap','{rid}',0,pg_temp.sq(1,{n}))::text"
                )),
                n.to_string()
            );
            assert_eq!(cap_text(&format!("SELECT morlet_append_capture('cap','axis-3','boot',{seq},{seq}*1000000000,0,'daq',2,pg_temp.b(),ARRAY['x'],ARRAY[pg_temp.sq(1,{n})],{complete})::text")), "false");
        }
        Spi::run("SELECT morlet_start_recording('cap','ordinary',1000,'x','g','{}',extractor=>'none'); SELECT morlet_append_chunk('cap','ordinary',0,ARRAY[1.]::float8[]); SELECT morlet_append_chunk('cap','ordinary',1,ARRAY[2.]::float8[])").unwrap();
        assert_eq!(
            cap_text("SELECT end_sample::text FROM cap WHERE recording_id='ordinary'"),
            "2"
        );
        assert_eq!(
            cap_text(
                "SELECT sum(sample_count)::text FROM cap_chunks WHERE recording_id='ordinary'"
            ),
            "2"
        );
    }

    #[pg_test]
    fn capture_append_is_all_or_nothing() {
        capture_setup();
        Spi::run(r#"
            CREATE FUNCTION pg_temp.d(rate_b text DEFAULT '1000') RETURNS jsonb LANGUAGE sql AS $f$ SELECT jsonb_build_object('roles',
              jsonb_build_object('a',jsonb_build_object('rate_hz','1000','buffer_samples',4,'pretrigger_samples',1),
                                 'b',jsonb_build_object('rate_hz',rate_b,'buffer_samples',4,'pretrigger_samples',1))) $f$;
            CREATE FUNCTION pg_temp.app(b bytea,rate_b text DEFAULT '1000') RETURNS boolean LANGUAGE sql AS $f$
              SELECT morlet_append_capture('cap','axis-3','boot',1,1767225600000000000,NULL,'daq',1,pg_temp.d(rate_b),
                ARRAY['a','b'],ARRAY[pg_temp.le(ARRAY[1,2,3,4]::float8[]),b],true) $f$;
            CREATE FUNCTION public.capture_boom() RETURNS trigger LANGUAGE plpgsql AS $f$
              BEGIN RAISE EXCEPTION 'boom at the capture row'; END $f$;
        "#).unwrap();
        let state = "SELECT (SELECT count(*) FROM cap_acq)||'/'||(SELECT count(*) FROM cap)||'/'||(SELECT count(*) FROM cap_chunks)
            ||'/'||(SELECT count(*) FROM cap_acq_channels)||'/'||(SELECT count(*) FROM cap_captures)||'/'||(SELECT count(*) FROM cap_capture_setups)";
        // Role b's append fails after role a's samples are stored: a sample beyond the codec's range.
        cap_assert_err(
            "SELECT pg_temp.app(pg_temp.le(ARRAY[1,2,3,1e10]::float8[]))",
            "samples must be finite",
        );
        assert_eq!(cap_text(state), "0/0/0/0/0/0");
        // A rate outside 128..200000 Hz is refused before anything is written, whatever the series' extractor (#697);
        // the failures below come after every append.
        cap_assert_err(
            "SELECT pg_temp.app(pg_temp.le(ARRAY[1,2,3,4]::float8[]),'100')",
            "outside 128..200000",
        );
        cap_assert_err(
            "SELECT pg_temp.app(pg_temp.le(ARRAY[1,2,3,4]::float8[]),'250000')",
            "outside 128..200000",
        );
        assert_eq!(cap_text(state), "0/0/0/0/0/0");
        // The very last step fails, after every append.
        Spi::run("CREATE TRIGGER boom BEFORE INSERT ON cap_captures FOR EACH ROW EXECUTE FUNCTION public.capture_boom()").unwrap();
        cap_assert_err(
            "SELECT pg_temp.app(pg_temp.le(ARRAY[5,6,7,8]::float8[]))",
            "boom at the capture row",
        );
        assert_eq!(cap_text(state), "0/0/0/0/0/0");
        Spi::run("DROP TRIGGER boom ON cap_captures").unwrap();
        // After the failures, the same capture is stored once.
        assert_eq!(
            cap_text("SELECT pg_temp.app(pg_temp.le(ARRAY[5,6,7,8]::float8[]))::text"),
            "true"
        );
        assert_eq!(
            cap_text("SELECT pg_temp.app(pg_temp.le(ARRAY[5,6,7,8]::float8[]))::text"),
            "false"
        );
        assert_eq!(cap_text(state), "1/2/2/2/1/1");
    }

    #[pg_test]
    fn capture_incomplete_buffers_sequences_and_gaps() {
        capture_setup();
        Spi::run(r#"
            CREATE FUNCTION pg_temp.app(e text,s bigint,k integer,n integer,complete boolean DEFAULT true,
              series text DEFAULT 'axis-3',a float8 DEFAULT 1) RETURNS boolean LANGUAGE sql AS $f$
              SELECT morlet_append_capture('cap',series,e,s,1767225600000000000+k*1000000000::bigint,NULL,'daq',2,pg_temp.b(),
                ARRAY['x'],ARRAY[pg_temp.sq(a,n)],complete) $f$;
            SELECT morlet_create_capture_series('cap','bench','M7','trend');
        "#).unwrap();
        assert_eq!(cap_text("SELECT morlet_create_capture_series('cap','axis-3','M7','triggered','{\"firmware\":\"1.2\",\"vendor\":\"v\"}')::text"), "false");
        cap_assert_err("SELECT morlet_create_capture_series('cap','axis-3','M8','triggered','{\"vendor\":\"v\",\"firmware\":\"1.2\"}')", "already exists with different");
        cap_assert_err("SELECT morlet_create_capture_series('cap','axis-3','M7','triggered','{\"vendor\":\"v\",\"firmware\":\"1.3\"}')", "already exists with different");
        cap_assert_err(
            "SELECT morlet_create_capture_series('cap','z','M7','burst')",
            "kind must be triggered or trend",
        );
        // 1..2 complete, 5 incomplete (3 and 4 missed), epoch e2 from 0, a capture without seq, then 3.
        assert_eq!(
            cap_text("SELECT string_agg(pg_temp.app(e,s,k,n,c)::text,',' ORDER BY k) FROM (VALUES ('e1',1::bigint,0,8,true),('e1',2,1,8,true),
                ('e1',5,2,5,false),('e2',0,3,8,true),('e2',1,4,8,true),('e2',NULL,5,8,true),('e2',3,6,8,true)) v(e,s,k,n,c)"),
            "true,true,true,true,true,true,true"
        );
        assert_eq!(
            cap_text("SELECT pg_temp.app('e2',NULL,5,8)::text"),
            "false",
            "identical retry without seq"
        );
        cap_assert_err(
            "SELECT pg_temp.app('e3',NULL,5,8)",
            "already exists with different",
        );
        cap_assert_err(
            "SELECT pg_temp.app('e2',NULL,5,8,a=>2)",
            "already exists with different",
        );
        cap_assert_err(
            "SELECT pg_temp.app('e1',2,9,8)",
            "already exists with different",
        );
        cap_assert_err(
            "SELECT pg_temp.app('e1',9,9,5,true)",
            "a complete capture needs buffer_samples",
        );
        cap_assert_err(
            "SELECT pg_temp.app('e1',9,9,8,false)",
            "an incomplete capture misses samples",
        );
        cap_assert_err(
            "SELECT pg_temp.app('e1',9,9,9)",
            "more than the setup's buffer_samples",
        );
        cap_assert_err(
            "SELECT pg_temp.app('e1',9,9,8,series=>'bench')",
            "is a trend series",
        );
        cap_assert_err(
            "SELECT pg_temp.app('e1',9,9,8,series=>'nope')",
            "does not exist or is not visible",
        );
        cap_assert_err("SELECT morlet_append_capture('cap','axis-3','e1',9,0,NULL,'daq',2,pg_temp.b(),ARRAY['y'],ARRAY[pg_temp.sq(1,8)],true)", "roles must be exactly the roles of the setup");
        cap_assert_err("SELECT morlet_append_capture('cap','axis-3','e1',9,0,NULL,'daq',3,pg_temp.b(),ARRAY['x'],ARRAY[pg_temp.sq(1,8)],true)", "trigger_sample must equal pretrigger_samples");
        cap_assert_err("SELECT morlet_append_capture('cap','axis-3','e1',9,0,NULL,'gps',2,pg_temp.b(),ARRAY['x'],ARRAY[pg_temp.sq(1,8)],true)", "clock_source");
        cap_assert_err("SELECT morlet_append_capture('cap','axis-3','e1',9,0,NULL,'daq',2,pg_temp.b(),ARRAY['x'],ARRAY[substring(pg_temp.sq(1,8) FROM 2)],true)", "multiple of 8 bytes");
        assert_eq!(cap_text("SELECT count(*)::text FROM cap_captures"), "7");
        // The incomplete buffer is stored as given: 5 samples, not padded to 8.
        assert_eq!(
            cap_text("SELECT r.checkpoint->>'end' FROM cap r JOIN cap_acq_channels c USING (recording_id) JOIN cap_captures k USING (acquisition_id) WHERE k.seq=5"),
            "5"
        );
        let list = |args: &str| {
            cap_text(&format!("SELECT coalesce(string_agg(coalesce(seq::text,'-')||':'||coalesce(gap_before,'first')||':'||coalesce(missed_before::text,'?')||':'||complete,',' ORDER BY trigger_utc_ns),'') FROM morlet_list_captures('cap','axis-3',{args})"))
        };
        let t0 = 1767225600000000000_i64;
        let s = 1000000000_i64;
        assert_eq!(
            list(&format!("{},{}", t0, t0 + 7 * s)),
            "1:first:?:true,2:none:0:true,5:missed:2:false,0:unknown:?:true,1:none:0:true,-:unknown:?:true,3:unknown:?:true"
        );
        assert_eq!(
            list(&format!("{},{}", t0 + 2 * s, t0 + 4 * s)),
            "5:missed:2:false,0:unknown:?:true"
        );
        assert_eq!(
            list(&format!("{},{},only_complete=>true", t0, t0 + 7 * s)),
            "1:first:?:true,2:none:0:true,0:unknown:?:true,1:none:0:true,-:unknown:?:true,3:unknown:?:true"
        );
        assert_eq!(
            list(&format!("{},{},lim=>2", t0, t0 + 7 * s)),
            "1:first:?:true,2:none:0:true"
        );
        assert_eq!(
            list(&format!(
                "{},{},fingerprint=>'{}'",
                t0,
                t0 + 7 * s,
                SETUP_A_FINGERPRINT
            )),
            ""
        );
        assert_eq!(
            list(&format!(
                "{},{},fingerprint=>morlet_capture_fingerprint(pg_temp.b()),only_complete=>true",
                t0 + 5 * s,
                t0 + 7 * s
            )),
            "-:unknown:?:true,3:unknown:?:true"
        );
        let gaps = |a: i64, b: i64| {
            cap_text(&format!("SELECT coalesce(string_agg(kind||'/'||coalesce(reason,'')||'/'||coalesce(epoch_before,'')||'>'||epoch_after||'/'||coalesce(first_missed::text,'')||'-'||coalesce(last_missed::text,'')||'/'||coalesce(missed::text,''),',' ORDER BY trigger_after_ns),'') FROM morlet_capture_gaps('cap','axis-3',{a},{b})"))
        };
        assert_eq!(
            gaps(t0, t0 + 7 * s),
            "missed//e1>e1/3-4/2,unknown/epoch change/e1>e2/-/,unknown/no sequence number/e2>e2/-/,unknown/no sequence number/e2>e2/-/"
        );
        assert_eq!(
            gaps(t0 + 3 * s, t0 + 5 * s),
            "unknown/epoch change/e1>e2/-/"
        );
        assert_eq!(gaps(t0, t0 + 2 * s), "");
        assert_eq!(
            cap_text(&format!("SELECT acquisition_before||'>'||acquisition_after FROM morlet_capture_gaps('cap','axis-3',{},{}) WHERE kind='missed'", t0, t0 + 7 * s)),
            cap_text("SELECT string_agg(acquisition_id,'>' ORDER BY seq) FROM cap_captures WHERE epoch='e1' AND seq IN (2,5)")
        );
        cap_assert_err(
            &format!("SELECT * FROM morlet_list_captures('cap','axis-3',{t0},{t0})"),
            "t_to must be after t_from",
        );
        cap_assert_err(
            &format!(
                "SELECT * FROM morlet_list_captures('cap','axis-3',{t0},{},lim=>0)",
                t0 + 1
            ),
            "lim must be",
        );
    }

    #[pg_test]
    fn capture_mixed_rates_and_rounded_offsets() {
        capture_setup();
        Spi::run(r#"
            SELECT morlet_append_capture('cap','axis-3','b',1,1767225600000000000,5,'wallclock',1,jsonb_build_object('roles',jsonb_build_object(
                'r3000',jsonb_build_object('rate_hz','3000','buffer_samples',6,'pretrigger_samples',1),
                'r25600',jsonb_build_object('rate_hz','25600','buffer_samples',6,'pretrigger_samples',3),
                'r8333',jsonb_build_object('rate_hz','8333.3333','buffer_samples',6,'pretrigger_samples',1),
                'r200k',jsonb_build_object('rate_hz','200000','buffer_samples',10,'pretrigger_samples',7))),
              ARRAY['r3000','r25600','r8333','r200k'],
              ARRAY[pg_temp.le(ARRAY[1,2,3,4,5,6]::float8[]),pg_temp.le(ARRAY[1,2,3,4,5,6]::float8[]),
                    pg_temp.le(ARRAY[1,2,3,4,5,6]::float8[]),pg_temp.le(ARRAY[0,1,2,3,4,5,6,7,8,9]::float8[])],true);
        "#).unwrap();
        // 1/3000 s = 333333.33 ns; 3/25600 s = 117187.5 ns (half up: 117188); 1/8333.3333 s = 120000.00048 ns;
        // 7/200000 s = 35000 ns exactly.
        assert_eq!(
            cap_text(r#"SELECT string_agg(c.role||':'||c.offset_ns||':'||c.offset_uncertainty_ns||':'||r.sample_rate_hz||':'||(r.checkpoint->>'end'),',' ORDER BY c.role COLLATE "C") FROM cap_acq_channels c JOIN cap r USING (recording_id)"#),
            "r200k:-35000:0:200000:10,r25600:-117188:1:25600:6,r3000:-333333:1:3000:6,r8333:-120000:1:8333.3333:6"
        );
        assert_eq!(
            cap_text("SELECT reference_role||':'||trigger_sample FROM cap_captures"),
            "r3000:1"
        );
        // Around the trigger: [0, 1 ns) holds the first sample at or after it, where one lies inside.
        assert_eq!(
            cap_text(
                r#"SELECT string_agg(role||':'||start_sample||'-'||end_sample,',' ORDER BY role COLLATE "C") FROM morlet_read_acquisition_raw('cap',(SELECT acquisition_id FROM cap_captures),0,1)"#
            ),
            "r200k:7-8,r3000:1-2,r8333:1-2"
        );
        assert_eq!(
            cap_text(
                r#"SELECT string_agg(role||':'||start_sample||'-'||end_sample,',' ORDER BY role COLLATE "C") FROM morlet_read_acquisition_raw('cap',(SELECT acquisition_id FROM cap_captures),-1000000,0)"#
            ),
            "r200k:0-7,r25600:0-4,r3000:0-1,r8333:0-1"
        );
    }

    #[pg_test]
    fn capture_compare_with_previous_captures() {
        capture_setup();
        // Square waves +-a: rms = peak = a, crest factor 1, kurtosis 1. History a = 1..6 (seq 1..6), then a = 20
        // (seq 7), an incomplete capture (seq 8) and one with another setup (seq 9), then a = 4 (seq 10).
        Spi::run(r#"
            CREATE FUNCTION pg_temp.app(s bigint,a float8,n integer DEFAULT 8,setup jsonb DEFAULT pg_temp.b()) RETURNS boolean
              LANGUAGE sql AS $f$ SELECT morlet_append_capture('cap','axis-3','e',s,1767225600000000000+s*60000000000,NULL,'daq',2,
                setup,ARRAY['x'],ARRAY[pg_temp.sq(a,n)],n=8) $f$;
            SELECT pg_temp.app(s,s) FROM generate_series(1,6) s;
            SELECT pg_temp.app(7,20);
            SELECT pg_temp.app(8,50,5);
            SELECT pg_temp.app(9,100,8,pg_temp.b()||'{"trigger":{"level":"0.5"}}');
            SELECT pg_temp.app(10,4);
            CREATE FUNCTION pg_temp.cmp(s bigint,prev integer DEFAULT 20,bands float8[] DEFAULT NULL,series text DEFAULT 'axis-3') RETURNS text LANGUAGE sql AS $f$
              SELECT string_agg(indicator||'='||coalesce(round(value::numeric,9)::text,'-')||'/'||history||'/'||coalesce(rank::text,'-')||'/'||
                coalesce(round(median::numeric,9)::text,'-')||'/'||coalesce(round(mad::numeric,9)::text,'-')||'/'||
                coalesce(round(robust_deviation::numeric,6)::text,'-')||'/'||status,',')
              FROM morlet_compare_capture('cap',(SELECT acquisition_id FROM cap_captures WHERE seq=s AND series_id=series),prev,bands) $f$;
        "#).unwrap();
        // seq 7 against a = 1..6: median 3.5, MAD median(2.5,1.5,.5,.5,1.5,2.5) = 1.5, deviation 0.6745*16.5/1.5.
        assert_eq!(
            cap_text("SELECT pg_temp.cmp(7)"),
            "rms=20.000000000/6/7/3.500000000/1.500000000/7.419500/outside,peak=20.000000000/6/7/3.500000000/1.500000000/7.419500/outside,\
             crest_factor=1.000000000/6/1/1.000000000/0.000000000/0.000000/within,kurtosis=1.000000000/6/1/1.000000000/0.000000000/0.000000/within"
                .replace(' ', "")
        );
        // Three previous captures (a = 4..6): below the minimum history of 5, no deviation.
        assert_eq!(
            cap_text("SELECT pg_temp.cmp(7,3)"),
            "rms=20.000000000/3/4/5.000000000/1.000000000/-/insufficient_history,peak=20.000000000/3/4/5.000000000/1.000000000/-/insufficient_history,\
             crest_factor=1.000000000/3/1/1.000000000/0.000000000/-/insufficient_history,kurtosis=1.000000000/3/1/1.000000000/0.000000000/-/insufficient_history"
                .replace(' ', "")
        );
        // seq 10 (a = 4) against a = 1..6, 20 (not the incomplete seq 8, not seq 9 with another setup): median 4,
        // MAD median(3,2,1,0,1,2,16) = 2, deviation 0, rank 4.
        assert!(cap_text("SELECT pg_temp.cmp(10)")
            .starts_with("rms=4.000000000/7/4/4.000000000/2.000000000/0.000000/within,"));
        assert!(cap_text("SELECT pg_temp.cmp(1)")
            .starts_with("rms=1.000000000/0/1/-/-/-/insufficient_history,"));
        // A constant history (MAD 0): the same value deviates by 0; another value is 'outside' without a deviation.
        Spi::run("SELECT morlet_create_capture_series('cap','flat','M7','triggered'); SELECT morlet_append_capture('cap','flat','e',s,s,NULL,'daq',2,pg_temp.b(),ARRAY['x'],ARRAY[pg_temp.sq(CASE WHEN s=7 THEN 2 ELSE 1 END,8)],true) FROM generate_series(1,7) s").unwrap();
        assert!(cap_text("SELECT pg_temp.cmp(6,series=>'flat')")
            .contains("rms=1.000000000/5/1/1.000000000/0.000000000/0.000000/within"));
        assert!(cap_text("SELECT string_agg(indicator||'/'||coalesce(robust_deviation::text,'-')||'/'||status,',') FROM morlet_compare_capture('cap',(SELECT acquisition_id FROM cap_captures WHERE series_id='flat' AND seq=7))")
            .starts_with("rms/-/outside,"));
        // Band RMS rows follow the indicators (64-sample buffers: a Welch segment needs at least 16 samples). The
        // band RMS of +-a scales with a, so a = 20 ranks above a = 1..6 as the RMS does.
        Spi::run(r#"SELECT morlet_create_capture_series('cap','long','M7','triggered');
            SELECT morlet_append_capture('cap','long','e',s,s,NULL,'daq',0,
              '{"roles":{"x":{"rate_hz":"1000","buffer_samples":64,"pretrigger_samples":0}}}',ARRAY['x'],
              ARRAY[pg_temp.sq(CASE WHEN s=7 THEN 20 ELSE s END,64)],true) FROM generate_series(1,7) s"#).unwrap();
        assert_eq!(
            cap_text("SELECT string_agg(indicator||'/'||history||'/'||rank||'/'||status,',') FROM morlet_compare_capture('cap',(SELECT acquisition_id FROM cap_captures WHERE series_id='long' AND seq=7),20,ARRAY[[300,500]]::float8[]) WHERE indicator LIKE 'band%'"),
            "band_rms[300,500)/6/7/outside"
        );
        cap_assert_err(
            "SELECT * FROM morlet_compare_capture('cap',(SELECT acquisition_id FROM cap_captures WHERE series_id='axis-3' AND seq=7),20,ARRAY[[300,500]]::float8[])",
            "fewer than one segment",
        );
        cap_assert_err(
            "SELECT * FROM morlet_compare_capture('cap','nope')",
            "does not exist or is not visible",
        );
        cap_assert_err("SELECT * FROM morlet_compare_capture('cap',(SELECT acquisition_id FROM cap_captures LIMIT 1),0)", "previous must be");
    }

    #[pg_test]
    fn capture_comparison_caches_indicators() {
        // #699: indicators are computed once per recording, band set and end, then read from the cache; the result
        // is the same bit for bit. Stale, bypassed and unwritable caches fall back to computing.
        capture_setup();
        Spi::run(r#"
            SELECT morlet_append_capture('cap','axis-3','e',s,s*1000,NULL,'daq',2,pg_temp.b(),ARRAY['x'],
              ARRAY[morlet_float8_le_bytes(ARRAY(SELECT sin(s*i)+s FROM generate_series(1,8) i))],true)
            FROM generate_series(1,12) s;
            CREATE FUNCTION pg_temp.cmp(s bigint) RETURNS text LANGUAGE sql AS $f$
              SELECT string_agg(x::text,';' ORDER BY x.indicator) FROM morlet_compare_capture('cap',
                (SELECT acquisition_id FROM cap_captures WHERE seq=s),20) x $f$;
        "#)
        .unwrap();
        let rows = || cap_text("SELECT count(*)::text FROM cap_cap_indicators");
        assert_eq!(rows(), "0");
        let first = cap_text("SELECT pg_temp.cmp(12)");
        for old in ["v1", "v2"] {
            Spi::run(&format!(
                "UPDATE cap_cap_indicators SET version='{old}', indicators[1]=100"
            ))
            .unwrap();
            assert_eq!(
                cap_text("SELECT pg_temp.cmp(12)"),
                first,
                "ignore stale {old} for query and history"
            );
            Spi::run(&format!(
                "DELETE FROM cap_cap_indicators WHERE version='{old}'"
            ))
            .unwrap();
        }
        assert_eq!(rows(), "12", "the capture and its 11 predecessors");
        assert_eq!(
            cap_text("SELECT pg_temp.cmp(12)"),
            first,
            "read from the cache"
        );
        assert_eq!(rows(), "12");
        // the values come from the cache: a changed row changes the result; without rows they are computed again
        Spi::run("UPDATE cap_cap_indicators SET indicators[1]=indicators[1]+1 WHERE recording_id=(SELECT c.recording_id FROM cap_acq_channels c JOIN cap_captures k USING (acquisition_id) WHERE k.seq=12)").unwrap();
        assert_ne!(cap_text("SELECT pg_temp.cmp(12)"), first);
        Spi::run("DELETE FROM cap_cap_indicators").unwrap();
        assert_eq!(cap_text("SELECT pg_temp.cmp(12)"), first);
        // Published buffers cannot grow (#710). A stale cache row must still be ignored: seed one with
        // the wrong end and a visibly incorrect indicator, without changing authoritative capture samples.
        let rid = cap_text("SELECT c.recording_id FROM cap_acq_channels c JOIN cap_captures k USING (acquisition_id) WHERE k.seq=12");
        let before = rows();
        Spi::run(&format!(
            "UPDATE cap_cap_indicators SET end_sample=7, indicators[1]=100 WHERE recording_id='{rid}'"
        ))
        .unwrap();
        assert_eq!(cap_text("SELECT pg_temp.cmp(12)"), first);
        assert_eq!(rows(), (before.parse::<i64>().unwrap() + 1).to_string());
        Spi::run("DELETE FROM cap_cap_indicators").unwrap();
        assert_eq!(
            cap_text("SELECT pg_temp.cmp(12)"),
            first,
            "the same as computed without a cache"
        );
        // with memory levels (samples can be compacted), the cache is neither read nor written
        Spi::run("DELETE FROM cap_cap_indicators; CREATE TABLE cap_episodes(x int)").unwrap();
        assert_eq!(cap_text("SELECT pg_temp.cmp(12)"), first);
        assert_eq!(rows(), "0");
        Spi::run("DROP TABLE cap_episodes").unwrap();
        // a read-only transaction computes without writing
        Spi::run("SET LOCAL transaction_read_only = on").unwrap();
        assert_eq!(cap_text("SELECT pg_temp.cmp(12)"), first);
        assert_eq!(rows(), "0");
    }

    #[pg_test]
    fn captures_fit_the_longest_collection_names() {
        // Every capture table name stays within 63 bytes for a 46-byte collection name, so two such names that
        // differ only in their last byte both enable captures (#699 review).
        let a = format!("{}a", "c".repeat(45));
        let b = format!("{}b", "c".repeat(45));
        for c in [&a, &b] {
            Spi::run(&format!(
                "SELECT morlet_create_stream_collection('public','{c}'); SELECT morlet_enable_acquisitions('{c}');
                 SELECT morlet_enable_captures('{c}')"
            ))
            .unwrap();
        }
        assert_eq!(
            Spi::get_one::<i64>(&format!(
                "SELECT count(*) FROM pg_class WHERE relname IN ('{a}_cap_indicators','{b}_cap_indicators')"
            ))
            .unwrap(),
            Some(2)
        );
    }

    #[pg_test]
    fn capture_tables_need_acquisitions_and_encoded_chunks() {
        Spi::run("SELECT morlet_create_stream_collection('public','plain'); CREATE FUNCTION pg_temp.err(q text) RETURNS text LANGUAGE plpgsql AS $f$ BEGIN EXECUTE q; RETURN 'ok'; EXCEPTION WHEN OTHERS THEN RETURN SQLERRM; END $f$").unwrap();
        cap_assert_err(
            "SELECT morlet_enable_captures('plain')",
            "acquisitions are not enabled",
        );
        cap_assert_err(
            "SELECT * FROM morlet_list_captures('plain','s',0,1)",
            "captures are not enabled",
        );
        Spi::run(
            "SELECT morlet_enable_acquisitions('plain'); SELECT morlet_enable_captures('plain')",
        )
        .unwrap();
        assert_eq!(
            cap_text("SELECT string_agg(indexrelid::regclass::text,',' ORDER BY indexrelid::regclass::text) FROM pg_index WHERE indrelid='plain_captures'::regclass"),
            "plain_cap_setup,plain_cap_trigger,plain_cap_unsequenced,plain_captures_pkey,plain_captures_series_id_epoch_seq_key"
        );
    }
}

#[cfg(test)]
pub mod pg_test {
    pub fn setup(_options: Vec<&str>) {}
    pub fn postgresql_conf_options() -> Vec<&'static str> {
        vec![]
    }
}
