//! Declarative retention (#689, file format 2): a policy document stored in the file decides which whole recordings
//! may be deleted, oldest first, and every deletion is written to `retention_log`. Without a policy nothing is ever
//! deleted. The policy is the standing approval: nothing else in the library deletes samples.
//!
//! ```json
//! {"schema": "morlet-retention/1",
//!  "apply": "manual",                                  // or "when_reserve_reached"
//!  "keep": [{"metadata": {"retain": true}}],           // never deleted (as are pinned recordings)
//!  "rules": [{"name": "captures", "match": {"metadata": {"capture": {"series": "axis-3"}}},
//!             "max_age_s": 7776000, "max_count": 100000, "max_bytes": 50000000000,
//!             "min_keep": 10, "min_idle_s": 3600}]}
//! ```
//!
//! - A rule's `match` selects recordings: `metadata` by JSON containment (as the server's `@>`), `channel` exactly,
//!   `recording_id_prefix` by prefix; all given parts must hold, and `{}` selects every recording.
//! - Its limits (at least one): `max_age_s` (the recording's last sample older than that), `max_count` and
//!   `max_bytes` (the selected recordings' count and stored chunk bytes). Deleting stops as soon as the limits hold.
//! - Never deleted: pinned recordings, recordings matched by `keep`, the newest `min_keep` (default 1) selected
//!   recordings, recordings whose last sample is within `min_idle_s` (default 3600) of now (they may still be
//!   written), and recordings without a start time (`metadata.start_ns`), whose age is unknown.
//! - Order: oldest first by start time, ties by recording ID. Rules run in order; a recording deleted by one rule no
//!   longer counts for the next.
use crate::{invalid, Error, Result};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Map, Value};

pub const SCHEMA_ID: &str = "morlet-retention/1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Apply {
    Manual,
    WhenReserveReached,
}

#[derive(Clone, Debug, PartialEq)]
struct Matcher {
    metadata: Option<Value>,
    channel: Option<String>,
    prefix: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct Rule {
    name: String,
    matcher: Matcher,
    max_age_s: Option<i64>,
    max_count: Option<i64>,
    max_bytes: Option<i64>,
    min_keep: i64,
    min_idle_s: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Policy {
    pub version: i64,
    pub apply: Apply,
    keep: Vec<Matcher>,
    rules: Vec<Rule>,
}

fn only_keys(o: &Map<String, Value>, what: &str, allowed: &[&str]) -> Result<()> {
    for k in o.keys() {
        if !allowed.contains(&k.as_str()) {
            return invalid(format!(
                "retention policy: unknown key {k:?} in {what} (allowed: {allowed:?})"
            ));
        }
    }
    Ok(())
}

fn non_negative(o: &Map<String, Value>, key: &str, what: &str) -> Result<Option<i64>> {
    match o.get(key) {
        None => Ok(None),
        Some(v) => match v.as_i64() {
            Some(n) if n >= 0 => Ok(Some(n)),
            _ => invalid(format!(
                "retention policy: {what}.{key} must be a non-negative integer"
            )),
        },
    }
}

fn matcher(v: &Value, what: &str) -> Result<Matcher> {
    let o = v
        .as_object()
        .ok_or_else(|| Error::Invalid(format!("retention policy: {what} must be an object")))?;
    only_keys(o, what, &["metadata", "channel", "recording_id_prefix"])?;
    let text = |k: &str| -> Result<Option<String>> {
        match o.get(k) {
            None => Ok(None),
            Some(Value::String(s)) if !s.is_empty() => Ok(Some(s.clone())),
            _ => invalid(format!(
                "retention policy: {what}.{k} must be a non-empty string"
            )),
        }
    };
    let metadata = match o.get("metadata") {
        None => None,
        Some(m @ Value::Object(_)) => Some(m.clone()),
        _ => {
            return invalid(format!(
                "retention policy: {what}.metadata must be an object"
            ))
        }
    };
    Ok(Matcher {
        metadata,
        channel: text("channel")?,
        prefix: text("recording_id_prefix")?,
    })
}

/// Parses and checks a policy document. Unknown keys are refused, so a misspelt limit cannot silently select
/// recordings without limiting them.
pub fn parse(document: &str, version: i64) -> Result<Policy> {
    check_numbers(document)?;
    let v: Value = serde_json::from_str(document)
        .map_err(|e| Error::Invalid(format!("retention policy: not JSON: {e}")))?;
    let o = v
        .as_object()
        .ok_or_else(|| Error::Invalid("retention policy: must be a JSON object".into()))?;
    only_keys(o, "the policy", &["schema", "apply", "keep", "rules"])?;
    if o.get("schema").and_then(Value::as_str) != Some(SCHEMA_ID) {
        return invalid(format!(
            "retention policy: \"schema\" must be {SCHEMA_ID:?}"
        ));
    }
    let apply = match o.get("apply").map(|a| a.as_str()) {
        None | Some(Some("manual")) => Apply::Manual,
        Some(Some("when_reserve_reached")) => Apply::WhenReserveReached,
        _ => {
            return invalid(
                "retention policy: \"apply\" must be \"manual\" or \"when_reserve_reached\"",
            )
        }
    };
    let keep = match o.get("keep") {
        None => Vec::new(),
        Some(Value::Array(a)) => a
            .iter()
            .enumerate()
            .map(|(i, m)| matcher(m, &format!("keep[{i}]")))
            .collect::<Result<_>>()?,
        _ => return invalid("retention policy: \"keep\" must be an array"),
    };
    let mut rules = Vec::new();
    match o.get("rules") {
        Some(Value::Array(a)) => {
            for (i, r) in a.iter().enumerate() {
                let what = format!("rules[{i}]");
                let ro = r.as_object().ok_or_else(|| {
                    Error::Invalid(format!("retention policy: {what} must be an object"))
                })?;
                only_keys(
                    ro,
                    &what,
                    &[
                        "name",
                        "match",
                        "max_age_s",
                        "max_count",
                        "max_bytes",
                        "min_keep",
                        "min_idle_s",
                    ],
                )?;
                let name = match ro.get("name") {
                    Some(Value::String(s)) if !s.is_empty() => s.clone(),
                    _ => {
                        return invalid(format!(
                            "retention policy: {what}.name must be a non-empty string"
                        ))
                    }
                };
                if rules.iter().any(|x: &Rule| x.name == name) {
                    return invalid(format!("retention policy: two rules are named {name:?}"));
                }
                let m = ro.get("match").ok_or_else(|| {
                    Error::Invalid(format!("retention policy: {what}.match is missing"))
                })?;
                let rule = Rule {
                    name,
                    matcher: matcher(m, &format!("{what}.match"))?,
                    max_age_s: non_negative(ro, "max_age_s", &what)?,
                    max_count: non_negative(ro, "max_count", &what)?,
                    max_bytes: non_negative(ro, "max_bytes", &what)?,
                    min_keep: non_negative(ro, "min_keep", &what)?.unwrap_or(1),
                    min_idle_s: non_negative(ro, "min_idle_s", &what)?.unwrap_or(3600),
                };
                if rule.max_age_s.is_none() && rule.max_count.is_none() && rule.max_bytes.is_none()
                {
                    return invalid(format!(
                        "retention policy: {what} has no limit (max_age_s, max_count or max_bytes)"
                    ));
                }
                rules.push(rule);
            }
        }
        _ => {
            return invalid(
                "retention policy: \"rules\" must be an array (empty to delete nothing)",
            )
        }
    }
    Ok(Policy {
        version,
        apply,
        keep,
        rules,
    })
}

/// JSON containment, as PostgreSQL's `jsonb @>` for objects: every key of `want` is in `have` with a contained
/// value; arrays contain when every wanted element is contained in some element; scalars compare equal.
fn contains(have: &Value, want: &Value) -> bool {
    match (have, want) {
        (Value::Object(h), Value::Object(w)) => w
            .iter()
            .all(|(k, wv)| h.get(k).is_some_and(|hv| contains(hv, wv))),
        (Value::Array(h), Value::Array(w)) => {
            w.iter().all(|wv| h.iter().any(|hv| contains(hv, wv)))
        }
        (Value::Number(a), Value::Number(b)) => same_number(a, b),
        _ => have == want,
    }
}

/// Compare decimal JSON values, not the binary approximation of their float64 representation.
fn same_number(a: &serde_json::Number, b: &serde_json::Number) -> bool {
    decimal(&a.to_string()) == decimal(&b.to_string())
}

/// Canonical decimal coefficient and power of ten. No float conversion or expansion of exponents.
fn decimal(text: &str) -> Option<(bool, String, i64)> {
    let negative = text.starts_with('-');
    let text = text.strip_prefix('-').unwrap_or(text);
    let (mantissa, exponent) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    let exponent: i64 = exponent.parse().ok()?;
    let fraction = mantissa.split_once('.').map_or(0, |(_, f)| f.len());
    let digits = mantissa.replace('.', "");
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Some((false, "0".into(), 0));
    }
    let significant = digits.trim_end_matches('0');
    let power = exponent
        .checked_sub(i64::try_from(fraction).ok()?)?
        .checked_add(i64::try_from(digits.len() - significant.len()).ok()?)?;
    Some((negative, significant.into(), power))
}

/// Fail closed before parsing a policy or stored metadata into Value: serde_json otherwise rounds numbers
/// outside its integer range or float64's round-trip decimal spelling. raw_value does not change number
/// handling elsewhere in the workspace (unlike the globally unified arbitrary_precision feature).
fn check_numbers(document: &str) -> Result<()> {
    use serde_json::value::RawValue;
    fn walk(raw: &RawValue, depth: usize) -> Result<()> {
        if depth > 128 {
            return invalid("retention JSON exceeds the nesting limit");
        }
        let text = raw.get();
        let bad_json = |e| Error::Invalid(format!("retention JSON: {e}"));
        match text.as_bytes().first() {
            Some(b'{') => {
                let members: std::collections::BTreeMap<String, Box<RawValue>> =
                    serde_json::from_str(text).map_err(bad_json)?;
                for v in members.values() {
                    walk(v, depth + 1)?;
                }
            }
            Some(b'[') => {
                let elements: Vec<Box<RawValue>> = serde_json::from_str(text).map_err(bad_json)?;
                for v in elements {
                    walk(&v, depth + 1)?;
                }
            }
            Some(b'-' | b'0'..=b'9') => {
                let n: serde_json::Number = serde_json::from_str(text).map_err(bad_json)?;
                let original = decimal(text);
                if original.is_none() || original != decimal(&n.to_string()) {
                    return invalid("retention JSON contains a number that cannot be represented exactly; no recordings were deleted");
                }
            }
            _ => {}
        }
        Ok(())
    }
    let raw: Box<RawValue> = serde_json::from_str(document)
        .map_err(|e| Error::Invalid(format!("retention JSON: {e}")))?;
    walk(&raw, 0)
}

#[derive(Clone, Debug)]
struct Rec {
    id: String,
    channel: String,
    metadata: Value,
    row: Value,
    samples: i64,
    bytes: i64,
    start_ns: Option<i64>,
    end_ns: Option<i64>,
    pinned: bool,
}

impl Matcher {
    fn selects(&self, r: &Rec) -> bool {
        self.metadata
            .as_ref()
            .is_none_or(|m| contains(&r.metadata, m))
            && self.channel.as_ref().is_none_or(|c| *c == r.channel)
            && self
                .prefix
                .as_ref()
                .is_none_or(|p| r.id.starts_with(p.as_str()))
    }
}

fn load(conn: &Connection) -> Result<Vec<Rec>> {
    let mut st = conn.prepare(
        "SELECT r.recording_id, r.sample_rate_hz, r.channel, r.unit, r.sample_quantum, r.metadata, r.end_sample,
                (SELECT coalesce(sum(length(c.encoded) + coalesce(length(c.summary), 0)), 0)
                   FROM chunks c WHERE c.recording_id = r.recording_id),
                EXISTS(SELECT 1 FROM pins p WHERE p.recording_id = r.recording_id)
         FROM recordings r ORDER BY r.recording_id",
    )?;
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, f64>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, f64>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, i64>(6)?,
            r.get::<_, i64>(7)?,
            r.get::<_, bool>(8)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, rate, channel, unit, quantum, metadata, end, bytes, pinned) = row?;
        check_numbers(&metadata)?;
        let meta: Value = serde_json::from_str(&metadata)
            .map_err(|e| Error::Invalid(format!("retention metadata: {e}")))?;
        let start_ns = meta.get("start_ns").and_then(Value::as_i64);
        // the time just after the last sample; exact enough for ages in seconds
        let end_ns = start_ns.map(|s| s.saturating_add((end as f64 * 1e9 / rate).round() as i64));
        let row = json!({"recording_id": id, "sample_rate_hz": rate, "channel": channel, "unit": unit,
                         "sample_quantum": quantum, "metadata": meta, "end_sample": end});
        out.push(Rec {
            id,
            channel,
            metadata: meta,
            row,
            samples: end,
            bytes,
            start_ns,
            end_ns,
            pinned,
        });
    }
    Ok(out)
}

/// One planned deletion.
#[derive(Clone, Debug, PartialEq)]
pub struct Deletion {
    pub recording_id: String,
    pub rule: String,
    pub reason: &'static str,
    pub samples: i64,
    pub bytes: i64,
    row: String,
}

/// What a policy deletes now, and which limits it cannot meet (everything left is protected).
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub policy_version: i64,
    pub now_ns: i64,
    pub deletions: Vec<Deletion>,
    pub unmet: Vec<Value>,
    pub without_start_time: usize,
}

impl Plan {
    pub fn to_json(&self, applied: bool) -> String {
        json!({
            "policy_version": self.policy_version,
            "now_ns": self.now_ns,
            "applied": applied,
            "deletions": self.deletions.iter().map(|d| json!({"recording_id": d.recording_id, "rule": d.rule,
                "reason": d.reason, "samples": d.samples, "bytes": d.bytes})).collect::<Vec<_>>(),
            "deleted_samples": self.deletions.iter().map(|d| d.samples).sum::<i64>(),
            "deleted_bytes": self.deletions.iter().map(|d| d.bytes).sum::<i64>(),
            "unmet": self.unmet,
            "without_start_time": self.without_start_time,
        })
        .to_string()
    }
}

pub(crate) fn plan(conn: &Connection, policy: &Policy, now_ns: i64) -> Result<Plan> {
    let recs = load(conn)?;
    let mut deleted = vec![false; recs.len()];
    let mut deletions = Vec::new();
    let mut unmet = Vec::new();
    let protected: Vec<bool> = recs
        .iter()
        .map(|r| r.pinned || policy.keep.iter().any(|k| k.selects(r)))
        .collect();
    let without_start_time = recs.iter().filter(|r| r.start_ns.is_none()).count();
    for rule in &policy.rules {
        // the selected recordings still present, oldest first (unknown start times last: they are never deleted)
        let mut sel: Vec<usize> = (0..recs.len())
            .filter(|&i| !deleted[i] && rule.matcher.selects(&recs[i]))
            .collect();
        sel.sort_by(|&a, &b| {
            let (ra, rb) = (&recs[a], &recs[b]);
            (ra.start_ns.is_none(), ra.start_ns, &ra.id).cmp(&(
                rb.start_ns.is_none(),
                rb.start_ns,
                &rb.id,
            ))
        });
        // the newest min_keep (by start time) stay
        let dated: Vec<usize> = sel
            .iter()
            .copied()
            .filter(|&i| recs[i].start_ns.is_some())
            .collect();
        let newest: Vec<usize> = dated
            .iter()
            .rev()
            .take(rule.min_keep as usize)
            .copied()
            .collect();
        let idle_before = now_ns.saturating_sub(rule.min_idle_s.saturating_mul(1_000_000_000));
        let eligible = |i: usize| {
            !protected[i]
                && !newest.contains(&i)
                && recs[i].end_ns.is_some_and(|e| e <= idle_before)
        };
        let mut count = sel.len() as i64;
        let mut bytes: i64 = sel.iter().map(|&i| recs[i].bytes).sum();
        let mut take = |i: usize,
                        reason: &'static str,
                        deleted: &mut Vec<bool>,
                        count: &mut i64,
                        bytes: &mut i64| {
            deleted[i] = true;
            *count -= 1;
            *bytes -= recs[i].bytes;
            deletions.push(Deletion {
                recording_id: recs[i].id.clone(),
                rule: rule.name.clone(),
                reason,
                samples: recs[i].samples,
                bytes: recs[i].bytes,
                row: recs[i].row.to_string(),
            });
        };
        if let Some(age) = rule.max_age_s {
            let cutoff = now_ns.saturating_sub(age.saturating_mul(1_000_000_000));
            for &i in &sel {
                if eligible(i) && recs[i].end_ns.is_some_and(|e| e < cutoff) {
                    take(i, "age", &mut deleted, &mut count, &mut bytes);
                }
            }
        }
        for (limit, reason) in [(rule.max_count, "count"), (rule.max_bytes, "bytes")] {
            let Some(limit) = limit else { continue };
            let over = |count: i64, bytes: i64| {
                if reason == "count" {
                    count > limit
                } else {
                    bytes > limit
                }
            };
            for &i in &sel {
                if !over(count, bytes) {
                    break;
                }
                if !deleted[i] && eligible(i) {
                    take(i, reason, &mut deleted, &mut count, &mut bytes);
                }
            }
            if over(count, bytes) {
                unmet.push(json!({"rule": rule.name, "limit": reason, "value": limit,
                                  "remaining": if reason == "count" { count } else { bytes },
                                  "why": "the remaining recordings are pinned, kept, among the newest min_keep, \
                                          still within min_idle_s, or without a start time"}));
            }
        }
    }
    Ok(Plan {
        policy_version: policy.version,
        now_ns,
        deletions,
        unmet,
        without_start_time,
    })
}

/// Deletes what `plan` lists and logs each deletion, in the caller's transaction. Only `Store::apply_retention`
/// calls it, with a plan made in that same transaction, so pins, `keep`, `min_keep` and `min_idle_s` hold for the
/// data it deletes.
pub(crate) fn apply(tx: &Transaction, plan: &Plan) -> Result<()> {
    let run_id: i64 = tx.query_row(
        "SELECT coalesce(max(run_id), 0) + 1 FROM retention_log",
        [],
        |r| r.get(0),
    )?;
    for d in &plan.deletions {
        tx.execute(
            "DELETE FROM chunks WHERE recording_id = ?1",
            [&d.recording_id],
        )?;
        // a capture's acquisition (and its capture row) goes with its last recording
        let acq: Option<String> = tx
            .query_row(
                "DELETE FROM acquisition_members WHERE recording_id = ?1 RETURNING acquisition_id",
                [&d.recording_id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(acq) = acq {
            tx.execute(
                "DELETE FROM acquisitions WHERE acquisition_id = ?1
                   AND NOT EXISTS (SELECT 1 FROM acquisition_members WHERE acquisition_id = ?1)",
                [&acq],
            )?;
        }
        tx.execute(
            "DELETE FROM recordings WHERE recording_id = ?1",
            [&d.recording_id],
        )?;
        tx.execute(
            "INSERT INTO retention_log(run_id, run_ns, policy_version, recording_id, rule, reason, samples, bytes,
                                       recording)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![run_id, plan.now_ns, plan.policy_version, d.recording_id, d.rule, d.reason, d.samples, d.bytes, d.row],
        )?;
    }
    Ok(())
}

/// The report without a policy: nothing deleted, with the same keys as a plan's.
pub fn empty_report(now_ns: i64, applied: bool) -> String {
    json!({"policy_version": null, "now_ns": now_ns, "applied": applied, "deletions": [], "deleted_samples": 0,
           "deleted_bytes": 0, "unmet": [], "without_start_time": null})
    .to_string()
}

/// The newest policy in the file, if any.
pub fn current(conn: &Connection) -> Result<Option<(i64, String)>> {
    Ok(conn
        .query_row(
            "SELECT version, document FROM retention_policies ORDER BY version DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn containment_matches_jsonb() {
        let have = json!({"capture": {"series": "a", "tags": ["x", "y"]}, "n": 1.0});
        assert!(contains(&have, &json!({})));
        assert!(contains(&have, &json!({"capture": {"series": "a"}})));
        assert!(contains(&have, &json!({"capture": {"tags": ["y"]}})));
        assert!(contains(&have, &json!({"n": 1})));
        assert!(!contains(&have, &json!({"capture": {"series": "b"}})));
        assert!(!contains(&have, &json!({"missing": null})));
        // as jsonb: integers beyond 2^53 stay distinct, 1 equals 1.0, and inside an object an array does not
        // contain a bare value (checked against PostgreSQL 17)
        let big = json!({"n": 9007199254740993u64});
        assert!(!contains(&big, &json!({"n": 9007199254740992u64})));
        assert!(contains(&big, &json!({"n": 9007199254740993u64})));
        assert!(contains(&json!({"n": 1.0}), &json!({"n": 1})));
        assert!(contains(&json!({"n": -3}), &json!({"n": -3.0})));
        assert!(!contains(&json!({"n": 1.5}), &json!({"n": 1})));
        assert!(!contains(
            &json!({"tags": ["critical"]}),
            &json!({"tags": "critical"})
        ));
        assert!(!contains(&json!({"t": [[1, 2]]}), &json!({"t": [1]})));
        assert!(contains(&json!({"t": [1, [2]]}), &json!({"t": [[2]]})));
    }

    #[test]
    fn policies_are_checked() {
        let ok =
            r#"{"schema":"morlet-retention/1","rules":[{"name":"a","match":{},"max_count":3}]}"#;
        let p = parse(ok, 1).unwrap();
        assert_eq!(
            (p.apply, p.rules[0].min_keep, p.rules[0].min_idle_s),
            (Apply::Manual, 1, 3600)
        );
        for bad in [
            "[]",
            r#"{"rules":[]}"#,
            r#"{"schema":"morlet-retention/2","rules":[]}"#,
            r#"{"schema":"morlet-retention/1"}"#,
            r#"{"schema":"morlet-retention/1","rules":[{"name":"a","match":{}}]}"#,
            r#"{"schema":"morlet-retention/1","rules":[{"name":"a","match":{},"max_cout":3}]}"#,
            r#"{"schema":"morlet-retention/1","rules":[{"name":"a","match":{},"max_count":-1}]}"#,
            r#"{"schema":"morlet-retention/1","rules":[{"name":"a","match":{},"max_count":1.5}]}"#,
            r#"{"schema":"morlet-retention/1","rules":[{"name":"a","match":{"chanel":"x"},"max_count":1}]}"#,
            r#"{"schema":"morlet-retention/1","rules":[{"name":"a","match":{},"max_count":1},{"name":"a","match":{},"max_count":1}]}"#,
            r#"{"schema":"morlet-retention/1","apply":"always","rules":[]}"#,
            r#"{"schema":"morlet-retention/1","keep":{},"rules":[]}"#,
        ] {
            assert!(parse(bad, 1).is_err(), "{bad}");
        }
    }
}
