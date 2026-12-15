//! B10 harness shim (evaluation only): morlet-core's envelope encoding and lag-tolerant distance, exposed to
//! the Python harness through a C ABI so that the TileDB arms score windows with the same code as
//! `morlet_envelope_distance` (PROTOCOL.md, "What is held equal"). Not part of any MorletDB release.
//!
//! # Safety
//!
//! Every function takes raw pointers from the harness (numpy buffers through ctypes): each must point to at
//! least the number of elements its length arguments state, and output buffers must not overlap inputs.
#![allow(clippy::missing_safety_doc)]
use morlet_core::envelope::{self, LagQuery};
use std::slice;

/// Full-precision query envelope of `n` samples into `out` (capacity `cap`). Returns its length, or -1.
#[no_mangle]
pub unsafe extern "C" fn b10_envelope(
    samples: *const f64,
    n: usize,
    out: *mut f64,
    cap: usize,
) -> isize {
    match envelope::envelope(slice::from_raw_parts(samples, n)) {
        Ok(e) if e.len() <= cap => {
            slice::from_raw_parts_mut(out, e.len()).copy_from_slice(&e);
            e.len() as isize
        }
        _ => -1,
    }
}

/// Stored form (`morlet_envelope_encode`) of `n` samples into `out` (capacity `cap`). Returns its length, or -1.
#[no_mangle]
pub unsafe extern "C" fn b10_encode(
    samples: *const f64,
    n: usize,
    out: *mut u8,
    cap: usize,
) -> isize {
    match envelope::encode(slice::from_raw_parts(samples, n)) {
        Ok(e) if e.len() <= cap => {
            slice::from_raw_parts_mut(out, e.len()).copy_from_slice(&e);
            e.len() as isize
        }
        _ => -1,
    }
}

/// Distances of `count` stored envelopes (each `width` bytes, the stored form) to the query envelope `q` (`m`
/// values) at `max_lag`, into `out`, using `threads` threads. Each window is decoded with `decode_into` and scored
/// with `LagQuery` when it can be prepared, otherwise with `distance`; both are bitwise identical, as in
/// `morlet_envelope_distance`. Returns 0, or -1 on a malformed envelope or length mismatch.
#[no_mangle]
pub unsafe extern "C" fn b10_score(
    q: *const f64,
    m: usize,
    stored: *const u8,
    count: usize,
    width: usize,
    max_lag: usize,
    threads: usize,
    out: *mut f64,
) -> i32 {
    let q = slice::from_raw_parts(q, m);
    let stored = slice::from_raw_parts(stored, count * width);
    let out = slice::from_raw_parts_mut(out, count);
    let prepared = LagQuery::new(q, max_lag);
    let threads = threads.clamp(1, 64);
    let per = count.div_ceil(threads).max(1);
    let failed = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        for (rows, dst) in stored.chunks(per * width).zip(out.chunks_mut(per)) {
            let (prepared, failed) = (&prepared, &failed);
            s.spawn(move || {
                let mut g = Vec::with_capacity(m);
                for (bytes, d) in rows.chunks_exact(width).zip(dst.iter_mut()) {
                    let r = envelope::decode_into(bytes, &mut g).and_then(|_| match prepared {
                        Some(p) => p.distance(&g),
                        None => envelope::distance(q, &g, max_lag),
                    });
                    match r {
                        Ok(v) => *d = v,
                        Err(_) => failed.store(true, std::sync::atomic::Ordering::Relaxed),
                    }
                }
            });
        }
    });
    if failed.into_inner() {
        -1
    } else {
        0
    }
}

/// Decoded, z-scored envelopes (`morlet_envelope_decode`) of `count` stored envelopes of `width` bytes, as float32
/// rows of `m` values into `out` (count x m), for the TileDB-Vector-Search arm. Returns 0, or -1.
#[no_mangle]
pub unsafe extern "C" fn b10_decode_f32(
    stored: *const u8,
    count: usize,
    width: usize,
    m: usize,
    out: *mut f32,
) -> i32 {
    let stored = slice::from_raw_parts(stored, count * width);
    let out = slice::from_raw_parts_mut(out, count * m);
    let mut g = Vec::with_capacity(m);
    for (bytes, dst) in stored.chunks_exact(width).zip(out.chunks_exact_mut(m)) {
        if envelope::decode_into(bytes, &mut g).is_err() || g.len() != m {
            return -1;
        }
        for (d, v) in dst.iter_mut().zip(&g) {
            *d = *v as f32;
        }
    }
    0
}
