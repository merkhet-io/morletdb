//! File format 2 and declarative retention (#689).
use crate::guard::Space;
use crate::{OpenOptions, Store};
use serde_json::Value;
use std::path::{Path, PathBuf};

const S: i64 = 1_000_000_000;
const NOW: i64 = 1_800_000_000 * S;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("morlet-sqlite-ret-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A recording of `n` samples at 1 kHz starting `age_s` seconds before NOW (no start time if None).
fn rec(s: &mut Store, id: &str, age_s: Option<i64>, n: usize, extra: &str) {
    let meta = match age_s {
        Some(a) => format!(r#"{{"start_ns":{}{extra}}}"#, NOW - a * S),
        None => format!(r#"{{"x":0{extra}}}"#),
    };
    let x: Vec<f64> = (0..n)
        .map(|i| ((i * 7919 + id.len()) % 1000) as f64)
        .collect();
    s.create_recording_and_append(id, 1000.0, "ch", "g", 1.0, &meta, &x, 4096)
        .unwrap();
}

fn ids(s: &Store) -> Vec<String> {
    s.recordings()
        .unwrap()
        .into_iter()
        .map(|r| r.recording_id)
        .collect()
}

fn policy(rules: &str) -> String {
    format!(r#"{{"schema":"morlet-retention/1","rules":[{rules}]}}"#)
}

#[test]
fn new_files_are_format_2_and_format_1_stays_available() {
    let d = dir("format");
    let s = Store::open(d.join("new.morlet")).unwrap();
    assert_eq!(s.format_version(), 2);
    let uv: i64 = s
        .conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    let av: i64 = s
        .conn
        .pragma_query_value(None, "auto_vacuum", |r| r.get(0))
        .unwrap();
    assert_eq!((uv, av), (2, 2));
    drop(s);
    assert_eq!(
        Store::open(d.join("new.morlet")).unwrap().format_version(),
        2
    );

    let one = d.join("one.morlet");
    let mut s = Store::open_with_options(
        &one,
        &OpenOptions {
            file_format: 1,
            ..OpenOptions::default()
        },
    )
    .unwrap();
    assert_eq!(s.format_version(), 1);
    rec(&mut s, "a", Some(10), 100, "");
    let tables: i64 = s
        .conn
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE type='table'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(tables, 3, "a format-1 file has exactly the format-1 tables");
    let err = s
        .set_retention_policy(&policy(""), "t", NOW)
        .unwrap_err()
        .to_string();
    assert!(err.contains("upgrade_format"), "{err}");
    assert!(s.pin("a", "x", NOW).is_err());
    assert!(s.plan_retention(NOW).is_err());
    assert!(s.upgrade_format().unwrap());
    assert!(!s.upgrade_format().unwrap());
    assert_eq!(s.format_version(), 2);
    assert_eq!(s.read("a", 0, 100).unwrap().len(), 100);
    drop(s);
    let s = Store::open(&one).unwrap();
    assert_eq!(s.format_version(), 2);
    for bad in [0, 3] {
        assert!(Store::open_with_options(
            d.join("x.morlet"),
            &OpenOptions {
                file_format: bad,
                ..OpenOptions::default()
            }
        )
        .is_err());
    }
}

#[test]
fn without_a_policy_nothing_is_deleted() {
    let d = dir("none");
    let mut s = Store::open(d.join("f.morlet")).unwrap();
    rec(&mut s, "old", Some(10 * 86400), 100, "");
    let r: Value = serde_json::from_str(&s.apply_retention(NOW).unwrap()).unwrap();
    assert_eq!(r["deletions"], serde_json::json!([]));
    assert_eq!(ids(&s), ["old"]);
    // an empty rule list deletes nothing either
    s.set_retention_policy(&policy(""), "t", NOW).unwrap();
    s.apply_retention(NOW).unwrap();
    assert_eq!(ids(&s), ["old"]);
}

#[test]
fn invalid_policies_are_refused_and_versions_increase() {
    let d = dir("versions");
    let mut s = Store::open(d.join("f.morlet")).unwrap();
    assert!(s
        .set_retention_policy(
            r#"{"schema":"morlet-retention/1","rules":[{"name":"a","match":{}}]}"#,
            "t",
            NOW
        )
        .is_err());
    assert_eq!(s.retention_policy().unwrap(), None);
    let p1 = policy(r#"{"name":"a","match":{},"max_count":5}"#);
    assert_eq!(s.set_retention_policy(&p1, "ops", NOW).unwrap(), 1);
    assert_eq!(s.set_retention_policy(&policy(""), "ops", NOW).unwrap(), 2);
    assert_eq!(s.retention_policy().unwrap().unwrap().0, 2);
}

#[test]
fn age_count_and_bytes_delete_oldest_first_and_protections_hold() {
    let d = dir("rules");
    let mut s = Store::open(d.join("f.morlet")).unwrap();
    // ages in days: a 30, b 20, c 10, pinned 40, kept 35, recent (10 minutes, still within min_idle), undated
    rec(&mut s, "a", Some(30 * 86400), 1000, "");
    rec(&mut s, "b", Some(20 * 86400), 1000, "");
    rec(&mut s, "c", Some(10 * 86400), 1000, "");
    rec(&mut s, "pinned", Some(40 * 86400), 1000, "");
    rec(&mut s, "kept", Some(35 * 86400), 1000, r#","retain":true"#);
    rec(&mut s, "recent", Some(600), 1000, "");
    rec(&mut s, "undated", None, 1000, "");
    s.pin("pinned", "incident 1187", NOW).unwrap();
    let doc = format!(
        r#"{{"schema":"morlet-retention/1","keep":[{{"metadata":{{"retain":true}}}}],"rules":[{}]}}"#,
        r#"{"name":"age","match":{"channel":"ch"},"max_age_s":1728000,"min_keep":0}"# // 20 days
    );
    s.set_retention_policy(&doc, "ops", NOW).unwrap();
    let plan: Value = serde_json::from_str(&s.plan_retention(NOW).unwrap()).unwrap();
    let planned: Vec<&str> = plan["deletions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["recording_id"].as_str().unwrap())
        .collect();
    assert_eq!(
        planned,
        ["a"],
        "b ends 20 days minus 1 s ago: not older than 20 days"
    );
    assert_eq!(plan["applied"], false);
    assert_eq!(ids(&s).len(), 7, "a plan deletes nothing");
    let before = s.read("c", 0, 1000).unwrap();
    s.apply_retention(NOW).unwrap();
    assert_eq!(ids(&s), ["b", "c", "kept", "pinned", "recent", "undated"]);
    assert_eq!(s.read("c", 0, 1000).unwrap(), before);
    let chunks: i64 = s
        .conn
        .query_row(
            "SELECT count(*) FROM chunks WHERE recording_id='a'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(chunks, 0);
    let (rule, reason, samples, row): (String, String, i64, String) = s
        .conn
        .query_row(
            "SELECT rule, reason, samples, recording FROM retention_log WHERE recording_id='a'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        (rule.as_str(), reason.as_str(), samples),
        ("age", "age", 1000)
    );
    let row: Value = serde_json::from_str(&row).unwrap();
    assert_eq!(
        (row["channel"].as_str(), row["sample_rate_hz"].as_f64()),
        (Some("ch"), Some(1000.0))
    );

    // count: at most 2 dated recordings matched by channel; min_keep 1. Oldest unprotected first (b, then c);
    // kept, pinned, recent and undated never go, so the limit stays unmet and is reported.
    let doc = r#"{"schema":"morlet-retention/1","keep":[{"metadata":{"retain":true}}],
                  "rules":[{"name":"n","match":{"channel":"ch"},"max_count":2}]}"#;
    s.set_retention_policy(doc, "ops", NOW).unwrap();
    let r: Value = serde_json::from_str(&s.apply_retention(NOW).unwrap()).unwrap();
    let deleted: Vec<&str> = r["deletions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["recording_id"].as_str().unwrap())
        .collect();
    assert_eq!(deleted, ["b", "c"]);
    assert_eq!(r["unmet"][0]["limit"], "count");
    assert_eq!(r["unmet"][0]["remaining"], 4);
    assert_eq!(ids(&s), ["kept", "pinned", "recent", "undated"]);
    // unpinned, the pinned recording goes next time
    assert!(s.unpin("pinned").unwrap());
    let r: Value = serde_json::from_str(&s.apply_retention(NOW).unwrap()).unwrap();
    assert_eq!(r["deletions"][0]["recording_id"], "pinned");
}

#[test]
fn bytes_limit_min_keep_and_ties_are_deterministic() {
    let d = dir("bytes");
    let mut s = Store::open(d.join("f.morlet")).unwrap();
    for id in ["t2", "t1", "t3"] {
        rec(
            &mut s,
            id,
            Some(5 * 86400),
            1000,
            r#","capture":{"series":"axis-3"}"#,
        ); // same start: ties by ID
    }
    rec(&mut s, "other", Some(9 * 86400), 1000, "");
    let per: i64 = s
        .conn
        .query_row(
            "SELECT sum(length(encoded)+length(summary)) FROM chunks WHERE recording_id='t1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    s.set_retention_policy(
        &policy(&format!(r#"{{"name":"axis","match":{{"metadata":{{"capture":{{"series":"axis-3"}}}}}},"max_bytes":{},"min_keep":1}}"#, per)),
        "ops",
        NOW,
    )
    .unwrap();
    let r: Value = serde_json::from_str(&s.apply_retention(NOW).unwrap()).unwrap();
    let deleted: Vec<&str> = r["deletions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["recording_id"].as_str().unwrap())
        .collect();
    assert_eq!(
        deleted,
        ["t1", "t2"],
        "oldest first, equal starts by recording ID; the newest (t3) is kept"
    );
    assert_eq!(r["deletions"][0]["reason"], "bytes");
    assert_eq!(
        ids(&s),
        ["other", "t3"],
        "a recording outside the match is untouched"
    );
}

thread_local! {
    static BUDGET: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A disk of BUDGET bytes holding only this file (and its WAL).
fn disk(path: &Path) -> std::io::Result<Space> {
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    let used = size(path) + size(Path::new(&wal));
    let budget = BUDGET.with(|b| b.get());
    Ok(Space {
        free: budget.saturating_sub(used),
        total: budget,
    })
}

#[test]
fn a_policy_applied_when_the_reserve_is_reached_makes_room() {
    let d = dir("auto");
    let path = d.join("f.morlet");
    let open = || {
        let mut s = Store::open_with_options(
            &path,
            &OpenOptions {
                min_free_bytes: 1 << 20,
                ..OpenOptions::default()
            },
        )
        .unwrap();
        s.space = disk;
        s
    };
    BUDGET.with(|b| b.set(64 << 20));
    let mut s = open();
    // incompressible samples, 1 MB each, old enough to be deleted
    for k in 0..12 {
        let x: Vec<f64> = (0..131_072u64)
            .map(|i| {
                f64::from_bits(
                    (i.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ k) >> 12 | 0x3FF0_0000_0000_0000,
                )
            })
            .collect();
        // relative to the real clock: the automatic apply runs at the current time
        let meta = format!(
            r#"{{"start_ns":{}}}"#,
            crate::now_ns() - (100 - k as i64) * 86400 * S
        );
        s.create_recording_and_append(
            &format!("r{k:02}"),
            1000.0,
            "ch",
            "g",
            1.0,
            &meta,
            &x,
            32768,
        )
        .unwrap();
    }
    let _ = s
        .conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    // shrink the disk so that the next 1 MB append no longer fits
    let used = 64u64 << 20;
    let st = s.storage_status().unwrap();
    BUDGET.with(|b| b.set(used - st.free_bytes + (2 << 20)));
    let x: Vec<f64> = (0..131_072u64)
        .map(|i| {
            f64::from_bits((i.wrapping_mul(0xD1B5_4A32_D192_ED03)) >> 12 | 0x3FF0_0000_0000_0000)
        })
        .collect();
    let fresh = format!(r#"{{"start_ns":{}}}"#, crate::now_ns());
    let err = s
        .create_recording_and_append("new", 1000.0, "ch", "g", 1.0, &fresh, &x, 32768)
        .unwrap_err();
    assert!(err.to_string().contains("storage reserve reached"), "{err}");
    // a manual policy does not run by itself
    s.set_retention_policy(
        &policy(r#"{"name":"all","match":{},"max_count":1}"#),
        "ops",
        NOW,
    )
    .unwrap();
    assert!(s
        .create_recording_and_append("new", 1000.0, "ch", "g", 1.0, &fresh, &x, 32768)
        .is_err());
    assert_eq!(ids(&s).len(), 12);
    // with apply = when_reserve_reached it does, and the append then fits
    s.set_retention_policy(
        r#"{"schema":"morlet-retention/1","apply":"when_reserve_reached","rules":[{"name":"all","match":{},"max_count":4}]}"#,
        "ops",
        NOW,
    )
    .unwrap();
    s.create_recording_and_append("new", 1000.0, "ch", "g", 1.0, &fresh, &x, 32768)
        .unwrap();
    let st = s.storage_status().unwrap();
    assert!(
        st.reusable_bytes < 1 << 20,
        "freed pages went back to the filesystem: {st:?}"
    );
    let left = ids(&s);
    assert_eq!(left.len(), 5, "{left:?}");
    assert!(left.contains(&"new".to_string()));
    let logged = |s: &Store| -> i64 {
        s.conn
            .query_row("SELECT count(*) FROM retention_log", [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(logged(&s), 8);

    // tight again: an identical retry of a stored append, and a refused append, must never delete anything
    let _ = s
        .conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    let st = s.storage_status().unwrap();
    BUDGET.with(|b| b.set(st.total_bytes - st.free_bytes + (1 << 20)));
    s.set_retention_policy(
        r#"{"schema":"morlet-retention/1","apply":"when_reserve_reached","rules":[{"name":"all","match":{},"max_count":1}]}"#,
        "ops",
        NOW,
    )
    .unwrap();
    assert_eq!(
        s.append("new", 0, &x, 32768).unwrap(),
        131_072,
        "an identical retry is a no-op"
    );
    assert!(
        s.append("new", 5, &x[..10], 32768).is_err(),
        "not at the end: refused"
    );
    assert!(s
        .create_recording_and_append("new", 1000.0, "ch", "g", 1.0, &fresh, &x, 32768)
        .is_err());
    // a capture for a missing series is refused before the policy can make room
    let x8 = [0.0; 8];
    let roles: [(&str, &[f64]); 1] = [("x", &x8)];
    let c = crate::captures::CaptureAppend {
        series_id: "nope",
        epoch: "e",
        seq: Some(1),
        trigger_utc_ns: crate::now_ns(),
        trigger_uncertainty_ns: None,
        clock_source: "daq",
        trigger_sample: 2,
        setup_json: r#"{"roles":{"x":{"rate_hz":"1000","buffer_samples":8,"pretrigger_samples":2}}}"#,
        roles: &roles,
        complete: true,
        metadata_json: "{}",
    };
    let err = s.append_capture(&c, 1).unwrap_err().to_string();
    assert!(err.contains("does not exist"), "{err}");
    assert_eq!(
        (ids(&s).len(), logged(&s)),
        (5, 8),
        "nothing was deleted for writes that do not happen"
    );
    // the free space cannot be read: the write is refused with an I/O error, and nothing is deleted
    s.space = |_| Err(std::io::Error::other("probe failed"));
    let err = s.append("new", 131_072, &x[..1000], 32768).unwrap_err();
    assert!(matches!(err, crate::Error::Io(_)), "{err}");
    assert_eq!((ids(&s).len(), logged(&s)), (5, 8));
}

#[test]
fn a_reused_id_deleted_twice_at_the_same_time_is_logged_twice() {
    let d = dir("runs");
    let mut s = Store::open(d.join("f.morlet")).unwrap();
    s.set_retention_policy(
        &policy(r#"{"name":"day","match":{},"max_age_s":86400,"min_keep":0}"#),
        "t",
        NOW,
    )
    .unwrap();
    for _ in 0..2 {
        rec(&mut s, "x", Some(10 * 86400), 100, "");
        let r: Value = serde_json::from_str(&s.apply_retention(NOW).unwrap()).unwrap();
        assert_eq!(r["deletions"][0]["recording_id"], "x");
    }
    let runs: Vec<i64> = s
        .conn
        .prepare("SELECT run_id FROM retention_log ORDER BY run_id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(runs, [1, 2]);
    // without a policy the report has the same keys
    let mut t = Store::open(d.join("g.morlet")).unwrap();
    let r: Value = serde_json::from_str(&t.apply_retention(NOW).unwrap()).unwrap();
    let keys = |v: &Value| -> Vec<String> {
        let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    };
    let full: Value = serde_json::from_str(&s.plan_retention(NOW).unwrap()).unwrap();
    assert_eq!(
        keys(&r),
        keys(&full),
        "the same keys with and without a policy"
    );
    assert_eq!(
        keys(&r),
        [
            "applied",
            "deleted_bytes",
            "deleted_samples",
            "deletions",
            "now_ns",
            "policy_version",
            "unmet",
            "without_start_time"
        ]
    );
}

#[test]
fn unrepresentable_selector_or_metadata_refuses_before_deleting() {
    let p = dir("exact-json").join("x.morlet");
    let mut s = Store::open(p).unwrap();
    rec(&mut s, "a-ordinary", Some(10_000), 1, "");
    rec(
        &mut s,
        "z-large",
        Some(10_000),
        1,
        ",\"run\":18446744073709551617",
    );
    let policy = r#"{"schema":"morlet-retention/1","rules":[{"name":"all","match":{},"max_count":0,"min_keep":0,"min_idle_s":0}]}"#;
    s.set_retention_policy(policy, "test", NOW).unwrap();
    for doc in [
        r#"{"schema":"morlet-retention/1","keep":[{"metadata":{"run":18446744073709551617}}],"rules":[]}"#,
        r#"{"schema":"morlet-retention/1","rules":[{"name":"one","match":{"metadata":{"run":18446744073709551616}},"max_count":0}]}"#,
        r#"{"schema":"morlet-retention/1","keep":[{"metadata":{"run":0.10000000000000001}}],"rules":[]}"#,
    ] {
        assert!(s
            .set_retention_policy(doc, "test", NOW)
            .unwrap_err()
            .to_string()
            .contains("represented exactly"));
    }
    assert!(s
        .plan_retention(NOW)
        .unwrap_err()
        .to_string()
        .contains("represented exactly"));
    assert!(s
        .apply_retention(NOW)
        .unwrap_err()
        .to_string()
        .contains("represented exactly"));
    assert_eq!(ids(&s), ["a-ordinary", "z-large"]);
    assert_eq!(
        s.connection()
            .query_row("SELECT count(*) FROM retention_log", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn numeric_selectors_and_deletion_audit_preserve_decimal_identity() {
    let p = dir("decimal-json").join("x.morlet");
    let mut s = Store::open(p).unwrap();
    rec(
        &mut s,
        "integer",
        Some(10_000),
        1,
        ",\"run\":1000000000000000128",
    );
    rec(
        &mut s,
        "decimal",
        Some(10_000),
        1,
        ",\"run\":1000000000000000100.0",
    );
    rec(
        &mut s,
        "max-u64",
        Some(10_000),
        1,
        ",\"run\":18446744073709551615",
    );
    s.set_retention_policy(r#"{"schema":"morlet-retention/1","keep":[{"metadata":{"run":1.0000000000000001e18}}],"rules":[{"name":"all","match":{},"max_count":0,"min_keep":0,"min_idle_s":0}]}"#, "test", NOW).unwrap();
    let plan = s.plan_retention(NOW).unwrap();
    let applied = s.apply_retention(NOW).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&plan).unwrap()["deletions"],
        serde_json::from_str::<Value>(&applied).unwrap()["deletions"]
    );
    assert_eq!(ids(&s), ["decimal"]);
    let audit: String = s
        .connection()
        .query_row(
            "SELECT recording FROM retention_log WHERE recording_id='max-u64'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(audit.contains("18446744073709551615"));
}
