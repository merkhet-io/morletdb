//! Triggered captures in file format 2 (#688): the server's test vectors, retries, rollback, gaps, comparison and
//! retention.
use crate::captures::{self, CaptureAppend};
use crate::{OpenOptions, Store};
use serde_json::Value;

/// The server's setup A (extensions/pg_morlet capture tests), members in another order, with whitespace.
const SETUP_A: &str = r#"{"trigger": {"source": "ia", "level": "-1.5", "edge": "rising", "hysteresis": "0.05"},
    "roles": {"vib": {"unit": "g", "rate_hz": "25600", "pretrigger_samples": 8, "buffer_samples": 32},
              "ia": {"rate_hz": "8000", "quantum": "0.001", "unit": "A", "channel": "I phase A",
                     "buffer_samples": 16, "pretrigger_samples": 4}},
    "buffer_note": "line1\nline2 \"q\" µ"}"#;
const SETUP_B: &str =
    r#"{"roles":{"x":{"rate_hz":"1000","buffer_samples":8,"pretrigger_samples":2}}}"#;

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("morlet-captures-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.join("f.morlet")
}

fn open(name: &str) -> Store {
    let mut s = Store::open(tmp(name)).unwrap();
    assert!(s
        .create_capture_series(
            "axis-3",
            "M7",
            "triggered",
            r#"{"vendor":"v","firmware":"1.2"}"#,
            1
        )
        .unwrap());
    s
}

fn ia() -> Vec<f64> {
    (0..16)
        .map(|i| (i as f64 * 0.001).round() * 0.001)
        .collect()
}
fn vib() -> Vec<f64> {
    (0..32).map(|i| (i as f64).sin()).collect()
}

fn cap<'a>(
    seq: Option<i64>,
    t: i64,
    setup: &'a str,
    roles: &'a [(&'a str, &'a [f64])],
) -> CaptureAppend<'a> {
    CaptureAppend {
        series_id: "axis-3",
        epoch: "boot-1",
        seq,
        trigger_utc_ns: t,
        trigger_uncertainty_ns: Some(1000),
        clock_source: "controller",
        trigger_sample: if setup == SETUP_A { 4 } else { 2 },
        setup_json: setup,
        roles,
        complete: true,
        metadata_json: "{}",
    }
}

fn counts(s: &Store) -> String {
    let c = |t: &str| -> i64 {
        s.connection()
            .query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))
            .unwrap()
    };
    format!(
        "{}/{}/{}/{}/{}/{}",
        c("acquisitions"),
        c("recordings"),
        c("chunks"),
        c("captures"),
        c("capture_setups"),
        c("acquisition_members")
    )
}

fn json(s: &str) -> Value {
    serde_json::from_str(s).unwrap()
}

#[test]
fn fingerprints_and_identifiers_match_the_server() {
    let a = captures::parse_setup(SETUP_A).unwrap();
    assert_eq!(
        a.canonical,
        r#"{"buffer_note":"line1\nline2 \"q\" µ","roles":{"ia":{"buffer_samples":16,"channel":"I phase A","pretrigger_samples":4,"quantum":"0.001","rate_hz":"8000","unit":"A"},"vib":{"buffer_samples":32,"pretrigger_samples":8,"rate_hz":"25600","unit":"g"}},"trigger":{"edge":"rising","hysteresis":"0.05","level":"-1.5","source":"ia"}}"#
    );
    assert_eq!(
        a.fingerprint,
        "51067c05b5781ec29358fc9becb8afe4f4df65ec90d397e5ee831ef56fb07cf6"
    );
    assert_eq!(
        captures::parse_setup(SETUP_B).unwrap().fingerprint,
        "423b2e64ed4d3146070ce53bf5f5ac2e3557ac4e0aee449b7888e0073c982084"
    );
    let c = r#"{"ﬁ":1,"😀":2,"roles":{"x":{"rate_hz":"1000","buffer_samples":8,"pretrigger_samples":2}}}"#;
    assert_eq!(
        captures::parse_setup(c).unwrap().fingerprint,
        "925ddb20b42a02e719cd7bc7a3faab123423d466c2139dcc68f1f184524e1ac7"
    );
    let acq = captures::acquisition_id("axis-3", "boot-1", Some(7), 0);
    assert_eq!(
        acq,
        "be6033768b9f01cd4edc2948c333212983ac78a98f0b9f78fc82c0954d57493d"
    );
    assert_eq!(
        captures::role_recording_id(&acq, "ia"),
        "cfab0f53d2673e4f054c0fd7d5fec49e8bd735b03dadb97ca2dfc59acd90ff0e"
    );
    assert_eq!(
        captures::role_recording_id(&acq, "vib"),
        "3bf252967f3fec1b13e1aedcadf5cbf8051a9aec9c59b18fea62696f96f60f9d"
    );
    assert_eq!(
        captures::pretrigger_offset("8000", 4).unwrap(),
        (-500_000, 0)
    );
    assert_eq!(
        captures::pretrigger_offset("25600", 8).unwrap(),
        (-312_500, 0)
    );
    assert_eq!(
        captures::pretrigger_offset("3", 1).unwrap(),
        (-333_333_333, 1)
    );
    assert_eq!(
        captures::pretrigger_offset("1.5", 1).unwrap(),
        (-666_666_667, 1)
    );
    // exact beyond 20 decimals and beyond f64 precision, as the server's numeric (expected values from Python's
    // fractions.Fraction)
    assert_eq!(
        captures::pretrigger_offset("1000.000000000000000000000001", 3).unwrap(),
        (-3_000_000, 1)
    );
    assert_eq!(
        captures::pretrigger_offset("25600.0000000000000000000000000000000000001", 8).unwrap(),
        (-312_500, 1)
    );
    let long = format!("128.{}1", "0".repeat(52));
    assert_eq!(
        captures::pretrigger_offset(&long, 4_194_304).unwrap(),
        (-32_768_000_000_000, 1)
    );
    // exactly half way: 10^9 / rate = 5^27 / 2, rounded half up
    assert_eq!(
        captures::pretrigger_offset("0.000000000268435456", 1).unwrap(),
        (-3_725_290_298_461_914_063, 1)
    );
    assert!(captures::pretrigger_offset("0.000000000002147483648", 1)
        .unwrap_err()
        .to_string()
        .contains("overflows"));
    assert!(captures::pretrigger_offset(&format!("1.{}1", "0".repeat(16383)), 1).is_err());
    // the largest offset still fits, although i64::MAX as f64 rounds up to 2^63
    assert_eq!(
        captures::pretrigger_offset("1000000000", i64::MAX).unwrap(),
        (-i64::MAX, 0)
    );
}

#[test]
fn setups_outside_the_restricted_shape_are_refused() {
    for (setup, needle) in [
        (
            r#"{"roles":{"x":{"rate_hz":"1000","buffer_samples":8,"pretrigger_samples":2}},"roles":{}}"#,
            "twice",
        ),
        (
            r#"{"roles":{"x":{"rate_hz":1000.5,"buffer_samples":8,"pretrigger_samples":2}}}"#,
            "integers",
        ),
        (
            r#"{"roles":{"x":{"rate_hz":"1000","buffer_samples":8,"pretrigger_samples":2}},"on":true}"#,
            "booleans",
        ),
        (
            r#"{"roles":{"x":{"rate_hz":"1000","buffer_samples":8,"pretrigger_samples":2}},"n":9007199254740992}"#,
            "2^53",
        ),
        (
            r#"{"roles":{"x":{"rate_hz":"1000.0","buffer_samples":8,"pretrigger_samples":2}}}"#,
            "rate_hz",
        ),
    ] {
        let e = captures::parse_setup(setup).err().expect(setup).to_string();
        assert!(e.contains(needle), "{setup}: {e}");
    }
}

#[test]
fn append_retry_and_conflict() {
    let mut s = open("append");
    let (a, b) = (ia(), vib());
    let roles: [(&str, &[f64]); 2] = [("ia", &a), ("vib", &b)];
    let c = cap(Some(7), 1_767_225_600_123_456_789, SETUP_A, &roles);
    assert!(s.append_capture(&c, 5).unwrap());
    assert!(!s.append_capture(&c, 6).unwrap(), "identical retry");
    assert_eq!(counts(&s), "1/2/2/1/1/2");
    let acq = "be6033768b9f01cd4edc2948c333212983ac78a98f0b9f78fc82c0954d57493d";
    let rid = "cfab0f53d2673e4f054c0fd7d5fec49e8bd735b03dadb97ca2dfc59acd90ff0e";
    let r = s.recording(rid).unwrap().unwrap();
    assert_eq!(
        (
            r.channel.as_str(),
            r.unit.as_str(),
            r.sample_quantum,
            r.sample_rate_hz
        ),
        ("I phase A", "A", 0.001, 8000.0)
    );
    let m = json(&r.metadata);
    assert_eq!(m["capture"]["series"], "axis-3");
    assert_eq!(m["start_ns"], 1_767_225_600_123_456_789i64 - 500_000);
    assert_eq!(s.read(rid, 0, 16).unwrap(), a);
    let off: (i64, i64) = s
        .connection()
        .query_row(
            "SELECT offset_ns, offset_uncertainty_ns FROM acquisition_members WHERE acquisition_id=?1 AND role='vib'",
            [acq],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(off, (-312_500, 0));

    // a signed zero instead of a zero is a different sample
    let mut a2 = a.clone();
    a2[0] = -0.0;
    let roles2: [(&str, &[f64]); 2] = [("ia", &a2), ("vib", &b)];
    let e = s
        .append_capture(
            &cap(Some(7), 1_767_225_600_123_456_789, SETUP_A, &roles2),
            7,
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("already exists with different"), "{e}");
    let mut c3 = cap(Some(7), 1_767_225_600_123_456_789, SETUP_A, &roles);
    c3.trigger_uncertainty_ns = None;
    assert!(s.append_capture(&c3, 7).is_err(), "other uncertainty");
    let mut c4 = cap(Some(7), 1_767_225_600_123_456_789, SETUP_A, &roles);
    c4.metadata_json = r#"{"tenant":"t"}"#;
    assert!(s.append_capture(&c4, 7).is_err(), "other metadata");
    assert_eq!(counts(&s), "1/2/2/1/1/2");
}

#[test]
fn invalid_appends_and_rollback_leave_nothing() {
    let mut s = open("invalid");
    let (a, b) = (ia(), vib());
    let roles: [(&str, &[f64]); 2] = [("ia", &a), ("vib", &b)];
    let t = 1_000_000_000;
    let short = &b[..31];
    let only: [(&str, &[f64]); 1] = [("ia", &a)];
    let partial: [(&str, &[f64]); 2] = [("ia", &a), ("vib", short)];
    let x8 = [0.0; 8];
    let x: [(&str, &[f64]); 1] = [("x", &x8)];
    let setup = |m: &str| {
        format!(r#"{{"roles":{{"x":{{{m},"buffer_samples":8,"pretrigger_samples":2}}}}}}"#)
    };
    let (slow, fast) = (
        setup(r#""rate_hz":"127.9""#),
        setup(r#""rate_hz":"200000.1""#),
    );
    let huge = setup(&format!(
        r#""rate_hz":"1000","quantum":"1{}""#,
        "0".repeat(400)
    ));
    let cases: Vec<(CaptureAppend, &str)> = vec![
        // the server's default extractor takes 128..200000 Hz; a quantum must fit a float8
        (cap(Some(1), t, &slow, &x), "outside 128..200000"),
        (cap(Some(1), t, &fast, &x), "outside 128..200000"),
        (cap(Some(1), t, &huge, &x), "quantum"),
        (cap(Some(1), i64::MIN, SETUP_B, &x), "out of range"),
        (cap(Some(1), t, SETUP_A, &only), "exactly the roles"),
        (cap(Some(1), t, SETUP_A, &partial), "complete capture needs"),
        (
            CaptureAppend {
                trigger_sample: 8,
                ..cap(Some(1), t, SETUP_A, &roles)
            },
            "trigger_sample must equal",
        ),
        (
            CaptureAppend {
                complete: false,
                ..cap(Some(1), t, SETUP_A, &roles)
            },
            "incomplete capture misses",
        ),
        (
            CaptureAppend {
                series_id: "nope",
                ..cap(Some(1), t, SETUP_A, &roles)
            },
            "does not exist",
        ),
        (
            CaptureAppend {
                metadata_json: r#"{"capture":1}"#,
                ..cap(Some(1), t, SETUP_A, &roles)
            },
            "without a capture member",
        ),
        (
            CaptureAppend {
                clock_source: "gps",
                ..cap(Some(1), t, SETUP_A, &roles)
            },
            "clock_source",
        ),
    ];
    for (c, needle) in cases {
        let e = s.append_capture(&c, 1).unwrap_err().to_string();
        assert!(e.contains(needle), "{needle}: {e}");
    }
    assert_eq!(counts(&s), "0/0/0/0/0/0");
    // an incomplete capture keeps only the valid samples
    let c = CaptureAppend {
        complete: false,
        ..cap(Some(1), t, SETUP_A, &partial)
    };
    assert!(s.append_capture(&c, 1).unwrap());
    assert_eq!(counts(&s), "1/2/2/1/1/2");
    // a failure in the middle of the transaction (a recording ID already taken) rolls everything back
    let acq = captures::acquisition_id("axis-3", "boot-1", Some(2), 0);
    let rid = captures::role_recording_id(&acq, "vib");
    s.create_recording(&rid, 1.0, "c", "", 1.0, "{}").unwrap();
    assert!(s
        .append_capture(&cap(Some(2), t + 1, SETUP_A, &roles), 1)
        .is_err());
    assert_eq!(counts(&s), "1/3/2/1/1/2");
    // a trend series takes no triggered captures
    s.create_capture_series("trend-1", "M7", "trend", "{}", 1)
        .unwrap();
    let c = CaptureAppend {
        series_id: "trend-1",
        ..cap(Some(1), t, SETUP_A, &roles)
    };
    assert!(s
        .append_capture(&c, 1)
        .unwrap_err()
        .to_string()
        .contains("trend series"));
    // series: identical retry, conflicting retry
    assert!(!s
        .create_capture_series(
            "axis-3",
            "M7",
            "triggered",
            r#"{"firmware":"1.2","vendor":"v"}"#,
            9
        )
        .unwrap());
    assert!(s
        .create_capture_series("axis-3", "M8", "triggered", "{}", 9)
        .is_err());
}

#[test]
fn gaps_and_listing_follow_the_server_rules() {
    let mut s = open("gaps");
    let x: Vec<f64> = (0..8).map(|i| i as f64).collect();
    let roles: [(&str, &[f64]); 1] = [("x", &x)];
    let sec = 1_000_000_000i64;
    for (seq, t, epoch) in [
        (Some(1), 1, "e1"),
        (Some(2), 2, "e1"),
        (Some(5), 3, "e1"),
        (Some(0), 4, "e2"),
        (None, 5, "e2"),
        (Some(1), 6, "e2"),
    ] {
        let c = CaptureAppend {
            epoch,
            ..cap(seq, t * sec, SETUP_B, &roles)
        };
        assert!(s.append_capture(&c, t).unwrap());
    }
    let list = json(
        &s.list_captures("axis-3", 0, 100 * sec, None, false, 1000)
            .unwrap(),
    );
    let gaps: Vec<(Value, Value)> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["gap_before"].clone(), r["missed_before"].clone()))
        .collect();
    assert_eq!(
        gaps,
        vec![
            (Value::Null, Value::Null),
            ("none".into(), 0.into()),
            ("missed".into(), 2.into()),
            ("unknown".into(), Value::Null),
            ("unknown".into(), Value::Null),
            ("unknown".into(), Value::Null),
        ]
    );
    // the predecessor before t_from counts
    let from3 = json(
        &s.list_captures("axis-3", 3 * sec, 100 * sec, None, false, 1)
            .unwrap(),
    );
    assert_eq!(from3[0]["gap_before"], "missed");
    let g = json(&s.capture_gaps("axis-3", 0, 100 * sec).unwrap());
    let g = g.as_array().unwrap();
    assert_eq!(g.len(), 4);
    assert_eq!(
        (
            g[0]["kind"].as_str(),
            g[0]["first_missed"].as_i64(),
            g[0]["last_missed"].as_i64(),
            g[0]["missed"].as_i64()
        ),
        (Some("missed"), Some(3), Some(4), Some(2))
    );
    let reasons: Vec<&str> = g[1..]
        .iter()
        .map(|r| r["reason"].as_str().unwrap())
        .collect();
    assert_eq!(
        reasons,
        ["epoch change", "no sequence number", "no sequence number"]
    );
    assert!(s.list_captures("axis-3", 5, 5, None, false, 1).is_err());
}

#[test]
fn compare_against_history() {
    let mut s = open("compare");
    let sec = 1_000_000_000i64;
    let mut last = String::new();
    for k in 0..7i64 {
        let amp = if k == 6 { 10.0 } else { 1.0 + 0.01 * k as f64 };
        let x: Vec<f64> = (0..8)
            .map(|i| if i % 2 == 0 { amp } else { -amp })
            .collect();
        let roles: [(&str, &[f64]); 1] = [("x", &x)];
        s.append_capture(&cap(Some(k), k * sec, SETUP_B, &roles), k)
            .unwrap();
        last = captures::acquisition_id("axis-3", "boot-1", Some(k), 0);
    }
    let rows = json(&s.compare_capture(&last, 20).unwrap());
    let rms = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["indicator"] == "rms")
        .unwrap();
    assert_eq!(
        (
            rms["history"].as_i64(),
            rms["rank"].as_i64(),
            rms["status"].as_str()
        ),
        (Some(6), Some(7), Some("outside"))
    );
    assert_eq!(rms["value"].as_f64(), Some(10.0));
    assert!((rms["median"].as_f64().unwrap() - 1.025).abs() < 1e-12);
    // the kurtosis of a square wave is 1 for every capture: MAD 0, equal value, deviation 0
    let k = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["indicator"] == "kurtosis")
        .unwrap();
    assert_eq!(
        (k["robust_deviation"].as_f64(), k["status"].as_str()),
        (Some(0.0), Some("within"))
    );
    let first = captures::acquisition_id("axis-3", "boot-1", Some(1), 0);
    let r = json(&s.compare_capture(&first, 20).unwrap());
    assert_eq!(r[0]["status"], "insufficient_history");
}

#[test]
fn retention_removes_whole_captures() {
    let mut s = open("retention");
    let x: Vec<f64> = (0..8).map(|i| i as f64).collect();
    let roles: [(&str, &[f64]); 1] = [("x", &x)];
    let sec = 1_000_000_000i64;
    for k in 0..5i64 {
        s.append_capture(&cap(Some(k), k * sec, SETUP_B, &roles), k)
            .unwrap();
    }
    s.set_retention_policy(
        r#"{"schema":"morlet-retention/1","rules":[{"name":"last 2","match":{"metadata":{"capture":{"series":"axis-3"}}},"max_count":2,"min_idle_s":0}]}"#,
        "test",
        1,
    )
    .unwrap();
    let report = json(&s.apply_retention(100 * sec).unwrap());
    assert_eq!(report["deletions"].as_array().unwrap().len(), 3);
    assert_eq!(counts(&s), "2/2/2/2/1/2");
    let list = json(
        &s.list_captures("axis-3", 0, 100 * sec, None, false, 100)
            .unwrap(),
    );
    let seqs: Vec<i64> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["seq"].as_i64().unwrap())
        .collect();
    assert_eq!(seqs, [3, 4]);
    // a retry of a deleted capture cannot be verified against its samples: it is written again
    assert!(s
        .append_capture(&cap(Some(0), 0, SETUP_B, &roles), 9)
        .unwrap());
}

#[test]
fn formats_and_upgrade() {
    let p = tmp("format1");
    let o = OpenOptions {
        file_format: 1,
        ..OpenOptions::default()
    };
    let mut s = Store::open_with_options(&p, &o).unwrap();
    let e = s
        .create_capture_series("a", "m", "triggered", "{}", 1)
        .unwrap_err()
        .to_string();
    assert!(e.contains("needs file format 2"), "{e}");
    assert!(s.upgrade_format().unwrap());
    assert!(s
        .create_capture_series("a", "m", "triggered", "{}", 1)
        .unwrap());
    drop(s);
    // a format-2 file of a development build without the capture tables gets them when opened
    let p = tmp("prerelease");
    let s = Store::open(&p).unwrap();
    s.connection()
        .execute_batch(
            "DROP TABLE captures; DROP TABLE capture_setups; DROP TABLE capture_series;
             DROP TABLE acquisition_members; DROP TABLE acquisitions;",
        )
        .unwrap();
    drop(s);
    let mut s = Store::open(&p).unwrap();
    assert!(s
        .create_capture_series("a", "m", "triggered", "{}", 1)
        .unwrap());
}

#[test]
fn published_capture_members_cannot_grow() {
    for complete in [true, false] {
        let mut s = open(if complete {
            "frozen-full"
        } else {
            "frozen-short"
        });
        let x = vec![1.; if complete { 8 } else { 4 }];
        let roles = [("x", x.as_slice())];
        let mut c = cap(Some(1), 1_000_000_000, SETUP_B, &roles);
        c.complete = complete;
        assert!(s.append_capture(&c, 1).unwrap());
        let rid = s.recordings().unwrap()[0].recording_id.clone();
        let before = counts(&s);
        assert!(s
            .append(&rid, x.len() as i64, &[99.], 4096)
            .unwrap_err()
            .to_string()
            .contains("cannot be extended"));
        assert!(s
            .append_chunks(&rid, x.len() as i64, &[99., 100.], &[1, 1])
            .unwrap_err()
            .to_string()
            .contains("cannot be extended"));
        assert_eq!(s.append(&rid, 0, &x, 4096).unwrap(), x.len() as i64);
        assert!(!s.append_capture(&c, 2).unwrap());
        assert_eq!(counts(&s), before);
        assert_eq!(s.read(&rid, 0, x.len() as i64).unwrap(), x);
    }
}
