//! Triggered captures in file format 2 (#688, docs/triggered-captures.md): the embedded counterpart of the server's
//! capture SQL (SQL 0.3.21), with the same model, fingerprints, identifiers, retry rules, gap report and comparison.
//!
//! One trigger event is one acquisition; each captured channel is one recording in it (a role), with its offset to
//! the trigger. A small `captures` row adds the series key, sequence, setup fingerprint, exact trigger time and
//! completeness. Setups are validated and canonicalized by `morlet_core::capture` (RFC 8785), so the fingerprint is
//! the server's bit for bit.
use crate::{invalid, Error, Result};
use morlet_core::capture::{self as cc, Value as SValue};
use morlet_core::spectrum;
use rusqlite::{params, Connection, OptionalExtension};
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fmt;

/// The capture tables of file format 2 (docs/file-format.md).
pub(crate) const SCHEMA: &str = "
CREATE TABLE acquisitions(
  acquisition_id TEXT PRIMARY KEY CHECK(acquisition_id <> ''),
  machine TEXT NOT NULL,
  origin_utc_ns INTEGER NOT NULL,
  metadata TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(metadata))
) WITHOUT ROWID;
CREATE TABLE acquisition_members(
  acquisition_id TEXT NOT NULL REFERENCES acquisitions(acquisition_id) ON DELETE CASCADE,
  role TEXT NOT NULL CHECK(role <> ''),
  recording_id TEXT NOT NULL UNIQUE REFERENCES recordings(recording_id),
  offset_ns INTEGER NOT NULL,
  offset_uncertainty_ns INTEGER NOT NULL CHECK(offset_uncertainty_ns >= 0),
  clock_source TEXT NOT NULL,
  PRIMARY KEY(acquisition_id, role)
) WITHOUT ROWID;
CREATE TABLE capture_series(
  series_id TEXT PRIMARY KEY CHECK(series_id <> ''),
  machine TEXT NOT NULL,
  kind TEXT NOT NULL CHECK(kind IN ('triggered','trend')),
  provenance TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(provenance)),
  created_at_ns INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE capture_setups(
  fingerprint TEXT PRIMARY KEY CHECK(length(fingerprint) = 64),
  setup TEXT NOT NULL CHECK(json_valid(setup))
) WITHOUT ROWID;
CREATE TABLE captures(
  acquisition_id TEXT PRIMARY KEY REFERENCES acquisitions(acquisition_id) ON DELETE CASCADE,
  series_id TEXT NOT NULL REFERENCES capture_series(series_id),
  epoch TEXT NOT NULL,
  seq INTEGER CHECK(seq >= 0),
  fingerprint TEXT NOT NULL REFERENCES capture_setups(fingerprint),
  trigger_utc_ns INTEGER NOT NULL,
  trigger_uncertainty_ns INTEGER CHECK(trigger_uncertainty_ns >= 0),
  clock_source TEXT NOT NULL CHECK(clock_source IN ('daq','wallclock','controller')),
  trigger_sample INTEGER NOT NULL CHECK(trigger_sample >= 0),
  reference_role TEXT NOT NULL,
  complete INTEGER NOT NULL CHECK(complete IN (0,1)),
  received_at_ns INTEGER NOT NULL,
  UNIQUE(series_id, epoch, seq)
) WITHOUT ROWID;
CREATE UNIQUE INDEX captures_unsequenced ON captures(series_id, trigger_utc_ns) WHERE seq IS NULL;
CREATE INDEX captures_by_trigger ON captures(series_id, trigger_utc_ns);
CREATE INDEX captures_by_setup ON captures(series_id, fingerprint, trigger_utc_ns);
CREATE INDEX acquisition_members_by_recording ON acquisition_members(recording_id);
";

/// Chunk size of capture recordings: the server's (`morlet_append_chunks_raw(..., 32768)`), so chunks are the same.
pub(crate) const CHUNK: usize = 32768;

// --- setup parsing: the restricted JSON shape, duplicates refused --------------------------------------------------

struct Restricted(SValue);

impl<'de> serde::Deserialize<'de> for Restricted {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        d.deserialize_any(RestrictedVisitor).map(Restricted)
    }
}

struct RestrictedVisitor;

impl<'de> Visitor<'de> for RestrictedVisitor {
    type Value = SValue;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("objects, arrays, strings and integers below 2^53")
    }
    fn visit_i64<E: de::Error>(self, v: i64) -> std::result::Result<SValue, E> {
        if v.unsigned_abs() >= cc::INTEGER_LIMIT as u64 {
            return Err(E::custom("setup integers must be below 2^53 in magnitude"));
        }
        Ok(SValue::Integer(v))
    }
    fn visit_u64<E: de::Error>(self, v: u64) -> std::result::Result<SValue, E> {
        if v >= cc::INTEGER_LIMIT as u64 {
            return Err(E::custom("setup integers must be below 2^53 in magnitude"));
        }
        Ok(SValue::Integer(v as i64))
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<SValue, E> {
        Err(E::custom(
            "setup numbers must be integers; write other quantities as normalized decimal strings",
        ))
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<SValue, E> {
        Err(E::custom("setup values must not be booleans"))
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<SValue, E> {
        Err(E::custom("setup values must not be null"))
    }
    fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<SValue, E> {
        Ok(SValue::String(v.to_owned()))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> std::result::Result<SValue, A::Error> {
        let mut out = Vec::new();
        while let Some(Restricted(v)) = a.next_element()? {
            out.push(v);
        }
        Ok(SValue::Array(out))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> std::result::Result<SValue, A::Error> {
        let mut out: Vec<(String, SValue)> = Vec::new();
        let mut seen = HashSet::new();
        while let Some(k) = a.next_key::<String>()? {
            if !seen.insert(k.clone()) {
                return Err(de::Error::custom(format!(
                    "setup has the member {k:?} twice"
                )));
            }
            let Restricted(v) = a.next_value()?;
            out.push((k, v));
        }
        Ok(SValue::Object(out))
    }
}

/// A validated setup: its value, roles, canonical JSON and fingerprint.
pub struct Setup {
    pub value: SValue,
    pub roles: Vec<cc::Role>,
    pub canonical: String,
    pub fingerprint: String,
}

/// Parses and validates a setup (refusing duplicate member names, which the server's `jsonb` cannot see) and
/// computes its fingerprint: the lowercase hex SHA-256 of its RFC 8785 canonical JSON.
pub fn parse_setup(setup_json: &str) -> Result<Setup> {
    let Restricted(value) =
        serde_json::from_str(setup_json).map_err(|e| Error::Invalid(format!("setup: {e}")))?;
    let roles = cc::validate_setup(&value).map_err(Error::Invalid)?;
    let canonical = cc::canonical(&value);
    let fingerprint = hex(&Sha256::digest(canonical.as_bytes()));
    Ok(Setup {
        value,
        roles,
        canonical,
        fingerprint,
    })
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The server's `morlet_capture_digest`: SHA-256 of the parts, each as its UTF-8 length (4 bytes, big-endian)
/// followed by its bytes, in lowercase hex.
pub fn digest(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u32).to_be_bytes());
        h.update(p.as_bytes());
    }
    hex(&h.finalize())
}

/// The acquisition ID of a capture key (the server's rule).
pub fn acquisition_id(
    series_id: &str,
    epoch: &str,
    seq: Option<i64>,
    trigger_utc_ns: i64,
) -> String {
    match seq {
        Some(s) => digest(&["capture", "seq", series_id, epoch, &s.to_string()]),
        None => digest(&["capture", "time", series_id, &trigger_utc_ns.to_string()]),
    }
}

/// A role's recording ID in a capture (the server's rule).
pub fn role_recording_id(acquisition_id: &str, role: &str) -> String {
    digest(&["capture-role", acquisition_id, role])
}

/// Minus the pre-trigger duration `pretrigger / rate` in ns, exactly from the normalized decimal rate and rounded
/// half up, and its uncertainty (0 when exact, else 1): the server's rule. Exact for any scale the server's
/// `numeric` accepts (up to 16383 decimals): with `rate = den / 10^scale` the duration is
/// `pretrigger * 10^(9+scale) / den` ns, computed on base-10^9 limbs.
pub fn pretrigger_offset(rate_hz: &str, pretrigger: i64) -> Result<(i64, i64)> {
    let (int, frac) = rate_hz.split_once('.').unwrap_or((rate_hz, ""));
    if int.is_empty() || !int.bytes().chain(frac.bytes()).all(|b| b.is_ascii_digit()) {
        return invalid(format!("rate_hz {rate_hz:?} is not a decimal"));
    }
    if frac.len() > 16383 {
        return invalid("rate_hz has more than 16383 decimals");
    }
    if pretrigger < 0 {
        return invalid("pretrigger_samples must not be negative");
    }
    let den = limbs(&format!("{int}{frac}"));
    if den.is_empty() {
        return invalid("rate_hz must be positive");
    }
    if pretrigger == 0 {
        return Ok((0, 0));
    }
    let overflow = || Error::Invalid("pre-trigger offset overflows".into());
    // twice the numerator, 2 * pretrigger * 10^(9+scale)
    let num2 = limbs(&format!(
        "{}{}",
        2 * pretrigger as i128,
        "0".repeat(9 + frac.len())
    ));
    // the rounded quotient r satisfies (2r-1)*den <= 2*num < (2r+1)*den; start from a float estimate
    let rate: f64 = rate_hz.parse().map_err(|_| overflow())?;
    let estimate = (pretrigger as f64 * 1e9 / rate).round();
    if estimate.is_nan() || estimate >= i64::MAX as f64 {
        return Err(overflow());
    }
    let mut r = estimate.max(0.0) as u128;
    loop {
        if cmp_limbs(&mul_small(&den, 2 * r + 1), &num2).is_le() {
            r += 1;
        } else if r > 0 && cmp_limbs(&mul_small(&den, 2 * r - 1), &num2).is_gt() {
            r -= 1;
        } else {
            break;
        }
    }
    let off = i64::try_from(r).map_err(|_| overflow())?;
    let exact = cmp_limbs(&mul_small(&den, 2 * r), &num2).is_eq();
    Ok((-off, if exact { 0 } else { 1 }))
}

const LIMB: u128 = 1_000_000_000;

/// A decimal digit string as base-10^9 limbs, least significant first, without high zero limbs.
fn limbs(digits: &str) -> Vec<u64> {
    let b = digits.as_bytes();
    let mut out: Vec<u64> = b
        .rchunks(9)
        .map(|c| c.iter().fold(0u64, |a, d| a * 10 + u64::from(d - b'0')))
        .collect();
    while out.last() == Some(&0) {
        out.pop();
    }
    out
}

fn mul_small(a: &[u64], k: u128) -> Vec<u64> {
    let mut out = Vec::with_capacity(a.len() + 3);
    let mut carry = 0u128;
    for &x in a {
        let t = u128::from(x) * k + carry;
        out.push((t % LIMB) as u64);
        carry = t / LIMB;
    }
    while carry > 0 {
        out.push((carry % LIMB) as u64);
        carry /= LIMB;
    }
    while out.last() == Some(&0) {
        out.pop();
    }
    out
}

fn cmp_limbs(a: &[u64], b: &[u64]) -> std::cmp::Ordering {
    a.len()
        .cmp(&b.len())
        .then_with(|| a.iter().rev().cmp(b.iter().rev()))
}

/// Recording metadata of a capture: the caller's object plus `capture` (series and fingerprint).
fn capture_metadata(metadata_json: &str, series_id: &str, fingerprint: &str) -> Result<Value> {
    let mut m: Value = serde_json::from_str(metadata_json)
        .map_err(|e| Error::Invalid(format!("metadata: {e}")))?;
    let obj = m
        .as_object_mut()
        .filter(|o| !o.contains_key("capture"))
        .ok_or_else(|| {
            Error::Invalid("metadata must be a JSON object without a capture member".into())
        })?;
    obj.insert(
        "capture".into(),
        json!({"series": series_id, "fingerprint": fingerprint}),
    );
    Ok(m)
}

// --- the append ---------------------------------------------------------------------------------------------------

/// One capture to append: every role's samples and the capture's attributes (docs/triggered-captures.md).
pub struct CaptureAppend<'a> {
    pub series_id: &'a str,
    /// Changes when the device's capture counter restarts.
    pub epoch: &'a str,
    /// The device's capture counter; `None` without one (the trigger time is then the key).
    pub seq: Option<i64>,
    pub trigger_utc_ns: i64,
    pub trigger_uncertainty_ns: Option<i64>,
    /// `daq`, `wallclock` or `controller`.
    pub clock_source: &'a str,
    /// The pre-trigger length of the reference role (the first role).
    pub trigger_sample: i64,
    pub setup_json: &'a str,
    /// Role name and samples, the reference role first; exactly the setup's roles.
    pub roles: &'a [(&'a str, &'a [f64])],
    pub complete: bool,
    /// A JSON object without `capture`, merged into every recording's and the acquisition's metadata.
    pub metadata_json: &'a str,
}

/// Everything the append writes, checked before the transaction.
pub(crate) struct Prepared {
    pub setup: Setup,
    pub acquisition_id: String,
    pub metadata: String,
    /// The acquisition origin: the trigger time floored to whole microseconds, as the server's timestamptz.
    pub origin_utc_ns: i64,
    pub roles: Vec<PreparedRole>,
}

pub(crate) struct PreparedRole {
    pub role: String,
    pub recording_id: String,
    pub rate_hz: f64,
    pub channel: String,
    pub unit: String,
    pub quantum: f64,
    pub offset_ns: i64,
    pub offset_uncertainty_ns: i64,
    pub metadata: String,
    pub index: usize,
}

fn role_member<'v>(setup: &'v SValue, role: &str) -> &'v [(String, SValue)] {
    let SValue::Object(top) = setup else {
        unreachable!("validated")
    };
    let roles = top.iter().find(|(k, _)| k == "roles").map(|(_, v)| v);
    match roles {
        Some(SValue::Object(r)) => match r.iter().find(|(k, _)| k == role).map(|(_, v)| v) {
            Some(SValue::Object(m)) => m,
            _ => unreachable!("validated"),
        },
        _ => unreachable!("validated"),
    }
}

fn str_member<'v>(m: &'v [(String, SValue)], key: &str) -> Option<&'v str> {
    m.iter().find(|(k, _)| k == key).and_then(|(_, v)| match v {
        SValue::String(s) => Some(s.as_str()),
        _ => None,
    })
}

/// Validates the append request without touching the file.
pub(crate) fn prepare(c: &CaptureAppend) -> Result<Prepared> {
    if c.series_id.is_empty() {
        return invalid("series_id must not be empty");
    }
    if !matches!(c.clock_source, "daq" | "wallclock" | "controller") {
        return invalid("clock_source must be daq, wallclock or controller");
    }
    if c.seq.is_some_and(|s| s < 0) {
        return invalid("seq must not be negative");
    }
    if c.trigger_uncertainty_ns.is_some_and(|u| u < 0) {
        return invalid("trigger_uncertainty_ns must not be negative");
    }
    if c.trigger_sample < 0 {
        return invalid("trigger_sample must not be negative");
    }
    let setup = parse_setup(c.setup_json)?;
    let mut names: Vec<&str> = c.roles.iter().map(|(r, _)| *r).collect();
    names.sort_unstable();
    if names.windows(2).any(|w| w[0] == w[1]) {
        return invalid("roles must be distinct");
    }
    let mut want: Vec<&str> = setup.roles.iter().map(|r| r.name.as_str()).collect();
    want.sort_unstable();
    if names != want {
        return invalid("roles must be exactly the roles of the setup");
    }
    let mut full = 0;
    for (name, samples) in c.roles {
        let spec = setup
            .roles
            .iter()
            .find(|r| r.name == *name)
            .expect("checked");
        let n = samples.len() as i64;
        if n > spec.buffer_samples {
            return invalid(format!(
                "role {name} has {n} samples, more than the setup's buffer_samples {}",
                spec.buffer_samples
            ));
        }
        if n == spec.buffer_samples {
            full += 1;
        }
    }
    if c.complete && full < c.roles.len() {
        return invalid("a complete capture needs buffer_samples samples in every role");
    }
    if !c.complete && full == c.roles.len() {
        return invalid("an incomplete capture misses samples in at least one role");
    }
    let reference = setup
        .roles
        .iter()
        .find(|r| r.name == c.roles[0].0)
        .expect("checked");
    if c.trigger_sample != reference.pretrigger_samples {
        return invalid(format!(
            "trigger_sample must equal pretrigger_samples of the reference role {} (the first role)",
            reference.name
        ));
    }
    let acq = acquisition_id(c.series_id, c.epoch, c.seq, c.trigger_utc_ns);
    let origin_utc_ns = c
        .trigger_utc_ns
        .div_euclid(1000)
        .checked_mul(1000)
        .ok_or_else(|| Error::Invalid("trigger_utc_ns is out of range".into()))?;
    let meta = capture_metadata(c.metadata_json, c.series_id, &setup.fingerprint)?;
    let mut roles = Vec::with_capacity(c.roles.len());
    for (index, (name, _)) in c.roles.iter().enumerate() {
        let spec = setup
            .roles
            .iter()
            .find(|r| r.name == *name)
            .expect("checked");
        let m = role_member(&setup.value, name);
        // as the server, which casts both to float8 and starts the recording with its default extractor
        let float = |what: &str, v: &str| -> Result<f64> {
            v.parse::<f64>()
                .ok()
                .filter(|x| x.is_finite())
                .ok_or_else(|| Error::Invalid(format!("role {name}: {what} {v} is out of range")))
        };
        let rate_hz = float("rate_hz", &spec.rate_hz)?;
        if !(128.0..=200000.0).contains(&rate_hz) {
            return invalid(format!(
                "role {name}: rate_hz {} is outside 128..200000 Hz",
                spec.rate_hz
            ));
        }
        let quantum = str_member(m, "quantum").map_or(Ok(1.0), |q| float("quantum", q))?;
        let (offset_ns, offset_uncertainty_ns) =
            pretrigger_offset(&spec.rate_hz, spec.pretrigger_samples)?;
        // the first sample's time, so that retention can tell a capture recording's age
        let mut rmeta = meta.clone();
        rmeta["start_ns"] = json!(c
            .trigger_utc_ns
            .checked_add(offset_ns)
            .ok_or_else(|| Error::Invalid("trigger_utc_ns overflows".into()))?);
        roles.push(PreparedRole {
            role: name.to_string(),
            recording_id: role_recording_id(&acq, name),
            rate_hz,
            channel: str_member(m, "channel").unwrap_or(name).to_string(),
            unit: str_member(m, "unit").unwrap_or("").to_string(),
            quantum,
            offset_ns,
            offset_uncertainty_ns,
            metadata: rmeta.to_string(),
            index,
        });
    }
    Ok(Prepared {
        setup,
        acquisition_id: acq,
        metadata: meta.to_string(),
        origin_utc_ns,
        roles,
    })
}

/// The stored capture with this request's key, if any.
pub(crate) fn existing(conn: &Connection, c: &CaptureAppend) -> Result<Option<Existing>> {
    let sql = "SELECT acquisition_id, epoch, trigger_utc_ns, trigger_uncertainty_ns, clock_source, trigger_sample,
                      reference_role, fingerprint, complete FROM captures ";
    let row = |r: &rusqlite::Row| {
        Ok(Existing {
            acquisition_id: r.get(0)?,
            epoch: r.get(1)?,
            trigger_utc_ns: r.get(2)?,
            trigger_uncertainty_ns: r.get(3)?,
            clock_source: r.get(4)?,
            trigger_sample: r.get(5)?,
            reference_role: r.get(6)?,
            fingerprint: r.get(7)?,
            complete: r.get(8)?,
        })
    };
    Ok(match c.seq {
        Some(s) => conn
            .query_row(
                &format!("{sql} WHERE series_id=?1 AND epoch=?2 AND seq=?3"),
                params![c.series_id, c.epoch, s],
                row,
            )
            .optional()?,
        None => conn
            .query_row(
                &format!("{sql} WHERE series_id=?1 AND trigger_utc_ns=?2 AND seq IS NULL"),
                params![c.series_id, c.trigger_utc_ns],
                row,
            )
            .optional()?,
    })
}

pub(crate) struct Existing {
    acquisition_id: String,
    epoch: String,
    trigger_utc_ns: i64,
    trigger_uncertainty_ns: Option<i64>,
    clock_source: String,
    trigger_sample: i64,
    reference_role: String,
    fingerprint: String,
    complete: bool,
}

fn same_json(a: &str, b: &str) -> bool {
    match (
        serde_json::from_str::<Value>(a),
        serde_json::from_str::<Value>(b),
    ) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// Whether a stored capture is this request, bit for bit (the server's retry rule). A role whose recording was
/// since deleted (by retention) cannot be verified, so the retry is not identical.
pub(crate) fn is_identical(
    conn: &Connection,
    e: &Existing,
    c: &CaptureAppend,
    p: &Prepared,
) -> Result<bool> {
    let same = e.acquisition_id == p.acquisition_id
        && e.epoch == c.epoch
        && e.trigger_utc_ns == c.trigger_utc_ns
        && e.trigger_uncertainty_ns == c.trigger_uncertainty_ns
        && e.clock_source == c.clock_source
        && e.trigger_sample == c.trigger_sample
        && e.reference_role == c.roles[0].0
        && e.fingerprint == p.setup.fingerprint
        && e.complete == c.complete;
    if !same {
        return Ok(false);
    }
    let acq_meta: Option<String> = conn
        .query_row(
            "SELECT metadata FROM acquisitions WHERE acquisition_id=?1",
            [&e.acquisition_id],
            |r| r.get(0),
        )
        .optional()?;
    if !acq_meta.is_some_and(|m| same_json(&m, &p.metadata)) {
        return Ok(false);
    }
    let mut st = conn.prepare(
        "SELECT m.role, m.recording_id, r.end_sample, r.metadata FROM acquisition_members m
         JOIN recordings r ON r.recording_id=m.recording_id WHERE m.acquisition_id=?1 ORDER BY m.role",
    )?;
    let have: Vec<(String, String, i64, String)> = st
        .query_map([&e.acquisition_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    if have.len() != c.roles.len() {
        return Ok(false);
    }
    for (role, rid, end, meta) in &have {
        let Some(pr) = p.roles.iter().find(|r| &r.role == role) else {
            return Ok(false);
        };
        let samples = c.roles[pr.index].1;
        if *end != samples.len() as i64 || !same_json(meta, &pr.metadata) {
            return Ok(false);
        }
        if *end > 0 {
            let stored = crate::read_in(conn, rid, 0, *end)?;
            if stored
                .iter()
                .zip(samples)
                .any(|(a, b)| a.to_bits() != b.to_bits())
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

// --- reads --------------------------------------------------------------------------------------------------------

struct Row {
    acquisition_id: String,
    epoch: String,
    seq: Option<i64>,
    trigger_utc_ns: i64,
    trigger_uncertainty_ns: Option<i64>,
    clock_source: String,
    trigger_sample: i64,
    reference_role: String,
    fingerprint: String,
    complete: bool,
    received_at_ns: i64,
}

const ROW_COLUMNS: &str =
    "acquisition_id, epoch, seq, trigger_utc_ns, trigger_uncertainty_ns, clock_source,
    trigger_sample, reference_role, fingerprint, complete, received_at_ns";

fn read_row(r: &rusqlite::Row) -> rusqlite::Result<Row> {
    Ok(Row {
        acquisition_id: r.get(0)?,
        epoch: r.get(1)?,
        seq: r.get(2)?,
        trigger_utc_ns: r.get(3)?,
        trigger_uncertainty_ns: r.get(4)?,
        clock_source: r.get(5)?,
        trigger_sample: r.get(6)?,
        reference_role: r.get(7)?,
        fingerprint: r.get(8)?,
        complete: r.get(9)?,
        received_at_ns: r.get(10)?,
    })
}

/// A capture with its predecessor in the series and the gap between them (the server's sequence rule).
struct Sequenced {
    row: Row,
    prev: Option<(String, String, Option<i64>, i64)>,
    gap: Option<&'static str>,
    reason: Option<&'static str>,
    missed: Option<i64>,
}

/// The captures of a series with trigger times in `[t_from, t_to)` in series order (trigger time, then seq with
/// NULL first, then acquisition ID), each with its predecessor in the whole series (also before `t_from`).
fn sequenced(conn: &Connection, series_id: &str, t_from: i64, t_to: i64) -> Result<Vec<Sequenced>> {
    if t_to <= t_from {
        return invalid("t_to must be after t_from");
    }
    let mut st = conn.prepare(&format!(
        "SELECT {ROW_COLUMNS} FROM captures WHERE series_id=?1 AND trigger_utc_ns>=?2 AND trigger_utc_ns<?3
         ORDER BY trigger_utc_ns, coalesce(seq,-1), acquisition_id"
    ))?;
    let rows: Vec<Row> = st
        .query_map(params![series_id, t_from, t_to], read_row)?
        .collect::<rusqlite::Result<_>>()?;
    let mut prev: Option<(String, String, Option<i64>, i64)> = match rows.first() {
        None => None,
        Some(f) => conn
            .query_row(
                "SELECT acquisition_id, epoch, seq, trigger_utc_ns FROM captures
                 WHERE series_id=?1 AND trigger_utc_ns<=?2
                   AND (trigger_utc_ns, coalesce(seq,-1), acquisition_id) < (?2, coalesce(?3,-1), ?4)
                 ORDER BY trigger_utc_ns DESC, coalesce(seq,-1) DESC, acquisition_id DESC LIMIT 1",
                params![series_id, f.trigger_utc_ns, f.seq, f.acquisition_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?,
    };
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let (gap, reason, missed) = match &prev {
            None => (None, None, None),
            Some((_, pe, ps, _)) => match (row.seq, *ps) {
                (None, _) | (_, None) => (Some("unknown"), Some("no sequence number"), None),
                _ if *pe != row.epoch => (Some("unknown"), Some("epoch change"), None),
                (Some(k), Some(p)) if k <= p => {
                    (Some("unknown"), Some("sequence not increasing"), None)
                }
                (Some(k), Some(p)) if k == p + 1 => (Some("none"), None, Some(0)),
                (Some(k), Some(p)) => (Some("missed"), None, Some(k - p - 1)),
            },
        };
        let next = (
            row.acquisition_id.clone(),
            row.epoch.clone(),
            row.seq,
            row.trigger_utc_ns,
        );
        out.push(Sequenced {
            row,
            prev: prev.take(),
            gap,
            reason,
            missed,
        });
        prev = Some(next);
    }
    Ok(out)
}

/// `morlet_list_captures`: JSON array of captures in series order, with the gap before each.
pub(crate) fn list_json(
    conn: &Connection,
    series_id: &str,
    t_from: i64,
    t_to: i64,
    fingerprint: Option<&str>,
    only_complete: bool,
    limit: i64,
) -> Result<String> {
    if !(1..=100_000).contains(&limit) {
        return invalid("limit must be 1..100000");
    }
    let out: Vec<Value> = sequenced(conn, series_id, t_from, t_to)?
        .into_iter()
        .filter(|s| fingerprint.is_none_or(|f| s.row.fingerprint == f))
        .filter(|s| !only_complete || s.row.complete)
        .take(limit as usize)
        .map(|s| {
            let r = s.row;
            json!({"acquisition_id": r.acquisition_id, "epoch": r.epoch, "seq": r.seq,
                   "trigger_utc_ns": r.trigger_utc_ns, "trigger_uncertainty_ns": r.trigger_uncertainty_ns,
                   "clock_source": r.clock_source, "trigger_sample": r.trigger_sample,
                   "reference_role": r.reference_role, "setup_fingerprint": r.fingerprint,
                   "complete": r.complete, "received_at_ns": r.received_at_ns,
                   "gap_before": s.gap, "missed_before": s.missed})
        })
        .collect();
    Ok(Value::Array(out).to_string())
}

/// `morlet_capture_gaps`: JSON array of missed ranges and unknown spans.
pub(crate) fn gaps_json(
    conn: &Connection,
    series_id: &str,
    t_from: i64,
    t_to: i64,
) -> Result<String> {
    let out: Vec<Value> = sequenced(conn, series_id, t_from, t_to)?
        .into_iter()
        .filter(|s| matches!(s.gap, Some("missed" | "unknown")))
        .map(|s| {
            let (pa, pe, ps, pt) = s.prev.expect("a gap has a predecessor");
            let missed = s.gap == Some("missed");
            json!({"kind": s.gap, "reason": s.reason, "epoch_before": pe, "epoch_after": s.row.epoch,
                   "first_missed": if missed { ps.map(|p| p + 1) } else { None },
                   "last_missed": if missed { s.row.seq.map(|k| k - 1) } else { None },
                   "missed": if missed { s.missed } else { None },
                   "acquisition_before": pa, "trigger_before_ns": pt,
                   "acquisition_after": s.row.acquisition_id, "trigger_after_ns": s.row.trigger_utc_ns})
        })
        .collect();
    Ok(Value::Array(out).to_string())
}

/// rms, peak, crest factor and kurtosis of a whole recording (as `morlet_interval_indicators`; undefined values
/// are `None`); `None` for an empty recording.
fn indicators(conn: &Connection, recording_id: &str) -> Result<Option<[Option<f64>; 4]>> {
    let end: i64 = conn.query_row(
        "SELECT end_sample FROM recordings WHERE recording_id=?1",
        [recording_id],
        |r| r.get(0),
    )?;
    if end == 0 {
        return Ok(None);
    }
    let samples = crate::read_in(conn, recording_id, 0, end)?;
    let i = spectrum::indicators(&samples).map_err(|e| Error::Invalid(e.to_string()))?;
    let f = |v: f64| v.is_finite().then_some(v);
    Ok(Some([
        f(i.rms),
        f(i.peak),
        f(i.crest_factor),
        f(i.kurtosis),
    ]))
}

/// PostgreSQL's `percentile_cont(0.5)` of sorted values.
fn median(sorted: &[f64]) -> f64 {
    let pos = (sorted.len() - 1) as f64 * 0.5;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    sorted[lo] + (sorted[hi] - sorted[lo]) * (pos - lo as f64)
}

/// `morlet_compare_capture` without bands: per role and indicator, this capture against the `previous` latest
/// complete captures of the same series and fingerprint before it.
pub(crate) fn compare_json(
    conn: &Connection,
    acquisition_id: &str,
    previous: i64,
) -> Result<String> {
    if !(1..=1000).contains(&previous) {
        return invalid("previous must be 1..1000");
    }
    let cap = conn
        .query_row(
            &format!("SELECT {ROW_COLUMNS}, series_id FROM captures WHERE acquisition_id=?1"),
            [acquisition_id],
            |r| Ok((read_row(r)?, r.get::<_, String>(11)?)),
        )
        .optional()?;
    let Some((cap, series_id)) = cap else {
        return invalid(format!("capture {acquisition_id} does not exist"));
    };
    let mut st = conn.prepare(
        "SELECT acquisition_id FROM captures
         WHERE series_id=?1 AND fingerprint=?2 AND complete AND acquisition_id<>?3
           AND (trigger_utc_ns, coalesce(seq,-1), acquisition_id) < (?4, coalesce(?5,-1), ?3)
         ORDER BY trigger_utc_ns DESC, coalesce(seq,-1) DESC, acquisition_id DESC LIMIT ?6",
    )?;
    let history: Vec<String> = st
        .query_map(
            params![
                series_id,
                cap.fingerprint,
                cap.acquisition_id,
                cap.trigger_utc_ns,
                cap.seq,
                previous
            ],
            |r| r.get(0),
        )?
        .collect::<rusqlite::Result<_>>()?;
    let mut members = conn.prepare(
        "SELECT role, recording_id FROM acquisition_members WHERE acquisition_id=?1 ORDER BY role",
    )?;
    let roles: Vec<(String, String)> = members
        .query_map([&cap.acquisition_id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut one = conn.prepare(
        "SELECT recording_id FROM acquisition_members WHERE acquisition_id=?1 AND role=?2",
    )?;
    let names = ["rms", "peak", "crest_factor", "kurtosis"];
    let mut out = Vec::new();
    for (role, rid) in &roles {
        let cur = indicators(conn, rid)?;
        let mut hist: Vec<[Option<f64>; 4]> = Vec::new();
        for h in &history {
            let hr: Option<String> = one.query_row(params![h, role], |r| r.get(0)).optional()?;
            if let Some(hr) = hr {
                if let Some(v) = indicators(conn, &hr)? {
                    hist.push(v);
                }
            }
        }
        for (j, name) in names.iter().enumerate() {
            let value = cur.and_then(|c| c[j]);
            let mut vals: Vec<f64> = hist.iter().filter_map(|h| h[j]).collect();
            vals.sort_by(f64::total_cmp);
            let n = vals.len();
            let rank = value.map(|v| 1 + vals.iter().filter(|&&x| x < v).count() as i64);
            let (med, mad) = if n > 0 {
                let m = median(&vals);
                let mut dev: Vec<f64> = vals.iter().map(|v| (v - m).abs()).collect();
                dev.sort_by(f64::total_cmp);
                (Some(m), Some(median(&dev)))
            } else {
                (None, None)
            };
            let (robust, status) = match value {
                None => (None, "undefined"),
                Some(_) if n < 5 => (None, "insufficient_history"),
                Some(v) => {
                    let (m, d) = (med.unwrap(), mad.unwrap());
                    let r = if d > 0.0 {
                        Some(0.6745 * (v - m) / d)
                    } else if v == m {
                        Some(0.0)
                    } else {
                        None
                    };
                    let s = match r {
                        Some(r) if r.abs() <= 3.5 => "within",
                        _ => "outside",
                    };
                    (r, s)
                }
            };
            out.push(json!({"role": role, "indicator": name, "value": value, "history": n, "rank": rank,
                            "median": med, "mad": mad, "robust_deviation": robust, "status": status}));
        }
    }
    Ok(Value::Array(out).to_string())
}
