//! C interface (ABI 1) for language bindings (the Python SDK loads it with ctypes). Every function returns 0 on
//! success, -1 for invalid input or a refused operation, -2 for an SQLite error and -5 for an internal error
//! (a caught panic); `morlet_sqlite_last_error` then gives the message of this thread's last failure. The storage
//! guard's refusals are -1 too: "storage reserve reached: ..." for a full reserve, and "storage I/O error: ..." when
//! the guard cannot read the filesystem (free space, a size or a filesystem identity), so the codes stay as in ABI 1.
use crate::{Durability, Error, OpenOptions, Store};
use std::cell::RefCell;
use std::ffi::{c_char, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};

pub const ABI_VERSION: u32 = 1;

thread_local! {
    static LAST_ERROR: RefCell<String> = const { RefCell::new(String::new()) };
}

fn fail(code: i32, msg: String) -> i32 {
    LAST_ERROR.with(|e| *e.borrow_mut() = msg);
    code
}

fn run(f: impl FnOnce() -> crate::Result<()>) -> i32 {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => 0,
        Ok(Err(e @ (Error::Invalid(_) | Error::Io(_)))) => fail(-1, e.to_string()),
        Ok(Err(e @ Error::Sqlite(_))) => fail(-2, e.to_string()),
        Err(_) => fail(-5, "internal error".into()),
    }
}

unsafe fn text<'a>(p: *const c_char, what: &str) -> crate::Result<&'a str> {
    if p.is_null() {
        return Err(Error::Invalid(format!("{what} must not be NULL")));
    }
    CStr::from_ptr(p)
        .to_str()
        .map_err(|_| Error::Invalid(format!("{what} must be UTF-8")))
}

unsafe fn store<'a>(h: *mut Store) -> crate::Result<&'a mut Store> {
    h.as_mut()
        .ok_or_else(|| Error::Invalid("store handle must not be NULL".into()))
}

/// Copies `s` into `buf` (NUL-terminated when it fits) and returns its length in bytes without the NUL.
unsafe fn copy_out(s: &str, buf: *mut u8, cap: usize) -> usize {
    if !buf.is_null() && cap > s.len() {
        std::ptr::copy_nonoverlapping(s.as_ptr(), buf, s.len());
        *buf.add(s.len()) = 0;
    }
    s.len()
}

#[no_mangle]
pub extern "C" fn morlet_sqlite_abi_version() -> u32 {
    ABI_VERSION
}

/// The message of this thread's last failure; returns its length (call again with a larger buffer if needed).
///
/// # Safety
/// `buf` is NULL or writable for `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_last_error(buf: *mut u8, cap: usize) -> usize {
    LAST_ERROR.with(|e| copy_out(&e.borrow(), buf, cap))
}

/// Opens or creates a file; durability 0 = full (default), 1 = normal.
///
/// # Safety
/// `path` is a NUL-terminated string; `out` is writable.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_open(
    path: *const c_char,
    durability: i32,
    out: *mut *mut Store,
) -> i32 {
    run(|| {
        if out.is_null() {
            return Err(Error::Invalid("out must not be NULL".into()));
        }
        let d = durability_of(durability)?;
        *out = Box::into_raw(Box::new(Store::open_with(text(path, "path")?, d)?));
        Ok(())
    })
}

fn durability_of(d: i32) -> crate::Result<Durability> {
    match d {
        0 => Ok(Durability::Full),
        1 => Ok(Durability::Normal),
        _ => Err(Error::Invalid(
            "durability must be 0 (full) or 1 (normal)".into(),
        )),
    }
}

/// As `morlet_sqlite_open`, with the storage guard (#689): appends are refused while they would leave less than
/// `min_free_bytes` (or `min_free_percent` of the filesystem, the larger; 0 = none) free, and opening is refused
/// when the file is on the same filesystem as one of the `nforbid` paths in `forbid_filesystem_of`.
///
/// # Safety
/// `path` is a NUL-terminated string; `forbid_filesystem_of` is NULL (with `nforbid` 0) or holds `nforbid`
/// NUL-terminated strings; `out` is writable.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_open_guarded(
    path: *const c_char,
    durability: i32,
    min_free_bytes: u64,
    min_free_percent: f64,
    forbid_filesystem_of: *const *const c_char,
    nforbid: usize,
    out: *mut *mut Store,
) -> i32 {
    run(|| {
        if out.is_null() {
            return Err(Error::Invalid("out must not be NULL".into()));
        }
        if forbid_filesystem_of.is_null() && nforbid > 0 {
            return Err(Error::Invalid(
                "forbid_filesystem_of must not be NULL".into(),
            ));
        }
        let forbid = if nforbid == 0 {
            vec![]
        } else {
            std::slice::from_raw_parts(forbid_filesystem_of, nforbid)
                .iter()
                .map(|&p| text(p, "forbid_filesystem_of path").map(std::path::PathBuf::from))
                .collect::<crate::Result<Vec<_>>>()?
        };
        let options = OpenOptions {
            durability: durability_of(durability)?,
            min_free_bytes,
            min_free_percent,
            forbid_filesystem_of: forbid,
            ..OpenOptions::default()
        };
        *out = Box::into_raw(Box::new(Store::open_with_options(
            text(path, "path")?,
            &options,
        )?));
        Ok(())
    })
}

/// # Safety
/// `h` is NULL or a handle from `morlet_sqlite_open` that is not used afterwards.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_close(h: *mut Store) {
    if !h.is_null() {
        drop(Box::from_raw(h));
    }
}

/// # Safety
/// `h` is a live handle; the strings are NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_create_recording(
    h: *mut Store,
    recording_id: *const c_char,
    sample_rate_hz: f64,
    channel: *const c_char,
    unit: *const c_char,
    sample_quantum: f64,
    metadata_json: *const c_char,
) -> i32 {
    run(|| {
        store(h)?.create_recording(
            text(recording_id, "recording_id")?,
            sample_rate_hz,
            text(channel, "channel")?,
            text(unit, "unit")?,
            sample_quantum,
            text(metadata_json, "metadata")?,
        )
    })
}

/// Creates a recording and appends its first `n` samples (chunks of `chunk_size`) in one transaction: if the
/// append is refused, the recording is not created either. `n` may be 0 (the recording only).
///
/// # Safety
/// `h` is a live handle; the strings are NUL-terminated; `samples` is readable for `n` values; `out_end` is NULL
/// or writable.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_create_recording_and_append(
    h: *mut Store,
    recording_id: *const c_char,
    sample_rate_hz: f64,
    channel: *const c_char,
    unit: *const c_char,
    sample_quantum: f64,
    metadata_json: *const c_char,
    samples: *const f64,
    n: usize,
    chunk_size: u32,
    out_end: *mut i64,
) -> i32 {
    run(|| {
        if samples.is_null() && n > 0 {
            return Err(Error::Invalid("samples must not be NULL".into()));
        }
        let xs = if n == 0 {
            &[][..]
        } else {
            std::slice::from_raw_parts(samples, n)
        };
        let end = store(h)?.create_recording_and_append(
            text(recording_id, "recording_id")?,
            sample_rate_hz,
            text(channel, "channel")?,
            text(unit, "unit")?,
            sample_quantum,
            text(metadata_json, "metadata")?,
            xs,
            chunk_size as usize,
        )?;
        if !out_end.is_null() {
            *out_end = end;
        }
        Ok(())
    })
}

/// # Safety
/// `h` is a live handle; `samples` is readable for `n` values; `out_end` is NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_append(
    h: *mut Store,
    recording_id: *const c_char,
    start_sample: i64,
    samples: *const f64,
    n: usize,
    chunk_size: u32,
    out_end: *mut i64,
) -> i32 {
    run(|| {
        if samples.is_null() && n > 0 {
            return Err(Error::Invalid("samples must not be NULL".into()));
        }
        let xs = if n == 0 {
            &[][..]
        } else {
            std::slice::from_raw_parts(samples, n)
        };
        let end = store(h)?.append(
            text(recording_id, "recording_id")?,
            start_sample,
            xs,
            chunk_size as usize,
        )?;
        if !out_end.is_null() {
            *out_end = end;
        }
        Ok(())
    })
}

/// As `morlet_sqlite_append` with the chunk boundaries given: `lengths` holds `nlen` chunk lengths (1..32768) that
/// add up to `n`.
///
/// # Safety
/// `h` is a live handle; `samples` is readable for `n` values, `lengths` for `nlen`; `out_end` is NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_append_chunks(
    h: *mut Store,
    recording_id: *const c_char,
    start_sample: i64,
    samples: *const f64,
    n: usize,
    lengths: *const u32,
    nlen: usize,
    out_end: *mut i64,
) -> i32 {
    run(|| {
        if (samples.is_null() && n > 0) || (lengths.is_null() && nlen > 0) {
            return Err(Error::Invalid(
                "samples and lengths must not be NULL".into(),
            ));
        }
        let xs = if n == 0 {
            &[][..]
        } else {
            std::slice::from_raw_parts(samples, n)
        };
        let ls: Vec<usize> = if nlen == 0 {
            vec![]
        } else {
            std::slice::from_raw_parts(lengths, nlen)
                .iter()
                .map(|&l| l as usize)
                .collect()
        };
        let end =
            store(h)?.append_chunks(text(recording_id, "recording_id")?, start_sample, xs, &ls)?;
        if !out_end.is_null() {
            *out_end = end;
        }
        Ok(())
    })
}

/// Reads `[a, b)` into `out`, which must hold exactly `b - a` values.
///
/// # Safety
/// `h` is a live handle; `out` is writable for `cap` values.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_read(
    h: *mut Store,
    recording_id: *const c_char,
    a: i64,
    b: i64,
    out: *mut f64,
    cap: usize,
) -> i32 {
    run(|| {
        let xs = store(h)?.read(text(recording_id, "recording_id")?, a, b)?;
        if out.is_null() || cap != xs.len() {
            return Err(Error::Invalid(
                "the output buffer must hold exactly end - start values".into(),
            ));
        }
        std::ptr::copy_nonoverlapping(xs.as_ptr(), out, xs.len());
        Ok(())
    })
}

/// `[count, min, max, mean, rms]` of `[a, b)` into `out` (5 values).
///
/// # Safety
/// `h` is a live handle; `out` is writable for 5 values.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_stats(
    h: *mut Store,
    recording_id: *const c_char,
    a: i64,
    b: i64,
    out: *mut f64,
) -> i32 {
    run(|| {
        let st = store(h)?.interval_stats(text(recording_id, "recording_id")?, a, b)?;
        if out.is_null() {
            return Err(Error::Invalid("out must not be NULL".into()));
        }
        std::ptr::copy_nonoverlapping(st.as_ptr(), out, 5);
        Ok(())
    })
}

/// The file's recordings as JSON (`Store::info_json`) into `buf`; `out_len` gets the length in bytes. If it does
/// not fit (`*out_len >= cap`), call again with a larger buffer.
///
/// # Safety
/// `h` is a live handle; `buf` is NULL or writable for `cap` bytes; `out_len` is writable.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_info_json(
    h: *mut Store,
    buf: *mut u8,
    cap: usize,
    out_len: *mut usize,
) -> i32 {
    run(|| {
        let s = store(h)?.info_json()?;
        if out_len.is_null() {
            return Err(Error::Invalid("out_len must not be NULL".into()));
        }
        *out_len = copy_out(&s, buf, cap);
        Ok(())
    })
}

/// One recording as JSON (`Store::recording_json`: the object `morlet_sqlite_info_json` lists for it) into `buf`,
/// with the convention of `morlet_sqlite_info_json`; -1 and "no recording ..." for an unknown id (#716).
///
/// # Safety
/// `h` is a live handle; `recording_id` is a NUL-terminated string; `buf` is NULL or writable for `cap` bytes;
/// `out_len` is writable.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_recording_json(
    h: *mut Store,
    recording_id: *const c_char,
    buf: *mut u8,
    cap: usize,
    out_len: *mut usize,
) -> i32 {
    run(|| {
        let s = store(h)?.recording_json(text(recording_id, "recording_id")?)?;
        if out_len.is_null() {
            return Err(Error::Invalid("out_len must not be NULL".into()));
        }
        *out_len = copy_out(&s, buf, cap);
        Ok(())
    })
}

/// The storage guard's status (`Store::storage_status_json`: free, total, reserve, file and WAL bytes, state) into
/// `buf`, with the convention of `morlet_sqlite_info_json`.
///
/// # Safety
/// `h` is a live handle; `buf` is NULL or writable for `cap` bytes; `out_len` is writable.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_storage_status_json(
    h: *mut Store,
    buf: *mut u8,
    cap: usize,
    out_len: *mut usize,
) -> i32 {
    run(|| {
        let s = store(h)?.storage_status_json()?;
        if out_len.is_null() {
            return Err(Error::Invalid("out_len must not be NULL".into()));
        }
        *out_len = copy_out(&s, buf, cap);
        Ok(())
    })
}

fn out_json(s: &str, buf: *mut u8, cap: usize, out_len: *mut usize) -> crate::Result<()> {
    if out_len.is_null() {
        return Err(Error::Invalid("out_len must not be NULL".into()));
    }
    unsafe { *out_len = copy_out(s, buf, cap) };
    Ok(())
}

/// Opens (or creates) a file with options as a JSON object (all optional): `durability` ("full" or "normal"),
/// `min_free_bytes`, `min_free_percent`, `forbid_filesystem_of` (an array of paths) and `file_format` (1 or 2,
/// for a new file; default 2). Unknown keys are refused.
///
/// # Safety
/// `path` and `options_json` are NUL-terminated strings (`options_json` may be NULL: no options); `out` is
/// writable.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_open_with(
    path: *const c_char,
    options_json: *const c_char,
    out: *mut *mut Store,
) -> i32 {
    run(|| {
        if out.is_null() {
            return Err(Error::Invalid("out must not be NULL".into()));
        }
        let mut o = OpenOptions::default();
        if !options_json.is_null() {
            let v: serde_json::Value = serde_json::from_str(text(options_json, "options_json")?)
                .map_err(|e| Error::Invalid(format!("options_json: {e}")))?;
            let m = v
                .as_object()
                .ok_or_else(|| Error::Invalid("options_json must be an object".into()))?;
            for (k, v) in m {
                let bad = || Error::Invalid(format!("options_json: invalid {k}"));
                match k.as_str() {
                    "durability" => {
                        o.durability = match v.as_str() {
                            Some("full") => Durability::Full,
                            Some("normal") => Durability::Normal,
                            _ => return Err(bad()),
                        }
                    }
                    "min_free_bytes" => o.min_free_bytes = v.as_u64().ok_or_else(bad)?,
                    "min_free_percent" => o.min_free_percent = v.as_f64().ok_or_else(bad)?,
                    "file_format" => o.file_format = v.as_i64().ok_or_else(bad)?,
                    "forbid_filesystem_of" => {
                        o.forbid_filesystem_of = v
                            .as_array()
                            .ok_or_else(bad)?
                            .iter()
                            .map(|p| p.as_str().map(std::path::PathBuf::from).ok_or_else(bad))
                            .collect::<crate::Result<_>>()?
                    }
                    _ => return Err(Error::Invalid(format!("options_json: unknown key {k:?}"))),
                }
            }
        }
        *out = Box::into_raw(Box::new(Store::open_with_options(text(path, "path")?, &o)?));
        Ok(())
    })
}

/// The file's format (1 or 2) into `out`.
///
/// # Safety
/// `h` is a live handle; `out` is writable.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_format_version(h: *mut Store, out: *mut i64) -> i32 {
    run(|| {
        let v = store(h)?.format_version();
        out.as_mut()
            .map(|o| *o = v)
            .ok_or_else(|| Error::Invalid("out must not be NULL".into()))
    })
}

/// Upgrades a format-1 file to format 2; `changed` gets 1 if it did, 0 if the file already was format 2.
///
/// # Safety
/// `h` is a live handle; `changed` is writable.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_upgrade_format(h: *mut Store, changed: *mut i32) -> i32 {
    run(|| {
        // checked before the file changes, so that an error never follows a committed upgrade
        let out = changed
            .as_mut()
            .ok_or_else(|| Error::Invalid("changed must not be NULL".into()))?;
        *out = store(h)?.upgrade_format()? as i32;
        Ok(())
    })
}

/// Stores a new version of the retention policy (a `morlet-retention/1` JSON document); `out_version` gets its
/// version. `set_by` names who set it (free text); `now_ns` is the time to record.
///
/// # Safety
/// `h` is a live handle; `document` and `set_by` are NUL-terminated strings; `out_version` is writable.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_set_retention_policy(
    h: *mut Store,
    document: *const c_char,
    set_by: *const c_char,
    now_ns: i64,
    out_version: *mut i64,
) -> i32 {
    run(|| {
        if out_version.is_null() {
            return Err(Error::Invalid("out_version must not be NULL".into()));
        }
        *out_version = store(h)?.set_retention_policy(
            text(document, "document")?,
            text(set_by, "set_by")?,
            now_ns,
        )?;
        Ok(())
    })
}

/// The current policy as `{"version": n, "document": {...}}`, or `null` without one, with the buffer convention
/// of `morlet_sqlite_info_json`.
///
/// # Safety
/// `h` is a live handle; `buf` is NULL or writable for `cap` bytes; `out_len` is writable.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_retention_policy_json(
    h: *mut Store,
    buf: *mut u8,
    cap: usize,
    out_len: *mut usize,
) -> i32 {
    run(|| {
        let s = match store(h)?.retention_policy()? {
            Some((v, doc)) => format!("{{\"version\":{v},\"document\":{doc}}}"),
            None => "null".to_string(),
        };
        out_json(&s, buf, cap, out_len)
    })
}

/// Pins (`pin` = 1, with a reason) or unpins (`pin` = 0) a recording; pinned recordings are never deleted by
/// retention.
///
/// # Safety
/// `h` is a live handle; `recording_id` and `reason` are NUL-terminated strings (`reason` may be NULL to unpin).
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_pin(
    h: *mut Store,
    recording_id: *const c_char,
    pin: i32,
    reason: *const c_char,
    now_ns: i64,
) -> i32 {
    run(|| {
        let s = store(h)?;
        let rid = text(recording_id, "recording_id")?;
        if pin != 0 {
            s.pin(rid, text(reason, "reason")?, now_ns)
        } else {
            s.unpin(rid).map(|_| ())
        }
    })
}

/// Plans (`apply` = 0) or applies (`apply` = 1) the retention policy at `now_ns`, and writes the report (JSON:
/// deletions, unmet limits) into `buf`. The report is also kept with the handle: if it did not fit, fetch it with
/// `morlet_sqlite_last_retention_json` rather than applying again.
///
/// # Safety
/// `h` is a live handle; `buf` is NULL or writable for `cap` bytes; `out_len` is writable.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_retention(
    h: *mut Store,
    apply: i32,
    now_ns: i64,
    buf: *mut u8,
    cap: usize,
    out_len: *mut usize,
) -> i32 {
    run(|| {
        // checked before anything is deleted, so that an error never follows an applied policy
        if out_len.is_null() {
            return Err(Error::Invalid("out_len must not be NULL".into()));
        }
        let s = store(h)?;
        let report = if apply != 0 {
            s.apply_retention(now_ns)?
        } else {
            s.plan_retention(now_ns)?
        };
        s.last_report = report;
        out_json(&s.last_report, buf, cap, out_len)
    })
}

/// The report of this handle's last `morlet_sqlite_retention` call (an empty string before any).
///
/// # Safety
/// `h` is a live handle; `buf` is NULL or writable for `cap` bytes; `out_len` is writable.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_last_retention_json(
    h: *mut Store,
    buf: *mut u8,
    cap: usize,
    out_len: *mut usize,
) -> i32 {
    run(|| {
        let s = store(h)?;
        out_json(&s.last_report, buf, cap, out_len)
    })
}

// --- triggered captures (#688, file format 2) --------------------------------------------------------------------

/// Creates a capture series; `created` gets 1 if it was created, 0 for an identical existing one (a series with the
/// same ID and other attributes is refused). `kind` is "triggered" or "trend"; `provenance_json` a JSON object.
///
/// # Safety
/// `h` is a live handle; the strings are NUL-terminated; `created` is writable.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_create_capture_series(
    h: *mut Store,
    series_id: *const c_char,
    machine: *const c_char,
    kind: *const c_char,
    provenance_json: *const c_char,
    now_ns: i64,
    created: *mut i32,
) -> i32 {
    run(|| {
        let out = created
            .as_mut()
            .ok_or_else(|| Error::Invalid("created must not be NULL".into()))?;
        *out = store(h)?.create_capture_series(
            text(series_id, "series_id")?,
            text(machine, "machine")?,
            text(kind, "kind")?,
            text(provenance_json, "provenance_json")?,
            now_ns,
        )? as i32;
        Ok(())
    })
}

/// Appends one capture atomically. `request_json` is an object: `series_id`, `epoch` (strings), `seq` (integer or
/// null, but present), `trigger_utc_ns` (integer), `trigger_uncertainty_ns` (integer or null, but present), `clock_source`, `trigger_sample`,
/// `complete` (boolean), `metadata` (object, optional) and `roles`: an array of `{"role": name, "samples": n}`,
/// the reference role first. `samples` holds every role's samples one after the other, in that order (the counts
/// add up to `n_samples`). The setup is passed separately as JSON text (`setup_json`), so that duplicate member
/// names can be refused. `written` gets 1 if written, 0 for an identical retry.
///
/// # Safety
/// `h` is a live handle; the strings are NUL-terminated; `samples` is NULL (with `n_samples` 0) or readable for
/// `n_samples` doubles; `written` is writable.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_append_capture(
    h: *mut Store,
    request_json: *const c_char,
    setup_json: *const c_char,
    samples: *const f64,
    n_samples: usize,
    received_at_ns: i64,
    written: *mut i32,
) -> i32 {
    run(|| {
        let out = written
            .as_mut()
            .ok_or_else(|| Error::Invalid("written must not be NULL".into()))?;
        let req: serde_json::Value = serde_json::from_str(text(request_json, "request_json")?)
            .map_err(|e| Error::Invalid(format!("request_json: {e}")))?;
        let bad = |k: &str| Error::Invalid(format!("request_json: missing or invalid {k}"));
        let obj = req.as_object().ok_or_else(|| bad("object"))?;
        for k in obj.keys() {
            if !matches!(
                k.as_str(),
                "series_id"
                    | "epoch"
                    | "seq"
                    | "trigger_utc_ns"
                    | "trigger_uncertainty_ns"
                    | "clock_source"
                    | "trigger_sample"
                    | "complete"
                    | "metadata"
                    | "roles"
            ) {
                return Err(Error::Invalid(format!("request_json: unknown key {k:?}")));
            }
        }
        let s = |k: &str| obj.get(k).and_then(|v| v.as_str()).ok_or_else(|| bad(k));
        let i = |k: &str| obj.get(k).and_then(|v| v.as_i64()).ok_or_else(|| bad(k));
        // seq and trigger_uncertainty_ns may be null but must be given, as the server's parameters
        let opt = |k: &str| match obj.get(k) {
            None => Err(bad(k)),
            Some(serde_json::Value::Null) => Ok(None),
            Some(v) => v.as_i64().map(Some).ok_or_else(|| bad(k)),
        };
        let metadata = match obj.get("metadata") {
            None => "{}".to_string(),
            Some(v) => v.to_string(),
        };
        let all: &[f64] = if n_samples == 0 {
            &[]
        } else if samples.is_null() {
            return Err(Error::Invalid("samples must not be NULL".into()));
        } else {
            std::slice::from_raw_parts(samples, n_samples)
        };
        let specs = obj
            .get("roles")
            .and_then(|v| v.as_array())
            .ok_or_else(|| bad("roles"))?;
        let mut at = 0usize;
        let mut roles: Vec<(&str, &[f64])> = Vec::with_capacity(specs.len());
        for r in specs {
            let name = r
                .get("role")
                .and_then(|v| v.as_str())
                .ok_or_else(|| bad("roles[].role"))?;
            let n = r
                .get("samples")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| bad("roles[].samples"))? as usize;
            let end = at
                .checked_add(n)
                .filter(|&e| e <= all.len())
                .ok_or_else(|| Error::Invalid("the role sample counts exceed n_samples".into()))?;
            roles.push((name, &all[at..end]));
            at = end;
        }
        if at != all.len() {
            return Err(Error::Invalid(
                "the role sample counts must add up to n_samples".into(),
            ));
        }
        if roles.is_empty() {
            return Err(bad("roles"));
        }
        let c = crate::CaptureAppend {
            series_id: s("series_id")?,
            epoch: s("epoch")?,
            seq: opt("seq")?,
            trigger_utc_ns: i("trigger_utc_ns")?,
            trigger_uncertainty_ns: opt("trigger_uncertainty_ns")?,
            clock_source: s("clock_source")?,
            trigger_sample: i("trigger_sample")?,
            setup_json: text(setup_json, "setup_json")?,
            roles: &roles,
            complete: obj
                .get("complete")
                .and_then(|v| v.as_bool())
                .ok_or_else(|| bad("complete"))?,
            metadata_json: &metadata,
        };
        *out = store(h)?.append_capture(&c, received_at_ns)? as i32;
        Ok(())
    })
}

/// A read-only capture query, as JSON into `buf` (the buffer convention of `morlet_sqlite_info_json`).
/// `request_json` is an object with `op`:
/// - `"list"`: `series_id`, `t_from`, `t_to`, optional `fingerprint`, `only_complete` (default false), `limit`
///   (default 1000);
/// - `"gaps"`: `series_id`, `t_from`, `t_to`;
/// - `"compare"`: `acquisition_id`, optional `previous` (default 20);
/// - `"fingerprint"`: `setup` (JSON text of a setup): `{"fingerprint": ..., "canonical": ...}`.
///
/// # Safety
/// `h` is a live handle; `request_json` is NUL-terminated; `buf` is NULL or writable for `cap` bytes; `out_len` is
/// writable.
#[no_mangle]
pub unsafe extern "C" fn morlet_sqlite_capture_query(
    h: *mut Store,
    request_json: *const c_char,
    buf: *mut u8,
    cap: usize,
    out_len: *mut usize,
) -> i32 {
    run(|| {
        let req: serde_json::Value = serde_json::from_str(text(request_json, "request_json")?)
            .map_err(|e| Error::Invalid(format!("request_json: {e}")))?;
        let bad = |k: &str| Error::Invalid(format!("request_json: missing or invalid {k}"));
        let s = |k: &str| req.get(k).and_then(|v| v.as_str()).ok_or_else(|| bad(k));
        let i = |k: &str| req.get(k).and_then(|v| v.as_i64()).ok_or_else(|| bad(k));
        let st = store(h)?;
        let out = match s("op")? {
            "list" => st.list_captures(
                s("series_id")?,
                i("t_from")?,
                i("t_to")?,
                match req.get("fingerprint") {
                    None | Some(serde_json::Value::Null) => None,
                    Some(_) => Some(s("fingerprint")?),
                },
                match req.get("only_complete") {
                    None => false,
                    Some(v) => v.as_bool().ok_or_else(|| bad("only_complete"))?,
                },
                if req.get("limit").is_some() {
                    i("limit")?
                } else {
                    1000
                },
            )?,
            "gaps" => st.capture_gaps(s("series_id")?, i("t_from")?, i("t_to")?)?,
            "compare" => st.compare_capture(
                s("acquisition_id")?,
                if req.get("previous").is_some() {
                    i("previous")?
                } else {
                    20
                },
            )?,
            "fingerprint" => {
                let p = crate::captures::parse_setup(s("setup")?)?;
                serde_json::json!({"fingerprint": p.fingerprint, "canonical": p.canonical})
                    .to_string()
            }
            o => return Err(Error::Invalid(format!("request_json: unknown op {o:?}"))),
        };
        out_json(&out, buf, cap, out_len)
    })
}
