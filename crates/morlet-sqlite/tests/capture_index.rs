//! Paired development control for #795. Only the test's own disposable files may vary.
use morlet_sqlite::captures::{acquisition_id, role_recording_id};
use morlet_sqlite::{CaptureAppend, Store};
use rusqlite::{Connection, Error, Result};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const NAMED: &str = "acquisition_members_by_recording";
const SECOND: i64 = 1_000_000_000;

fn prepare(path: &Path, omit: bool) -> Result<String> {
    assert_eq!(Store::open(path).unwrap().format_version(), 2);
    let db = Connection::open(path)?;
    let implicit: String = db.query_row(
        "SELECT name FROM pragma_index_list('acquisition_members') WHERE origin='u' AND [unique]=1 AND partial=0",
        [],
        |r| r.get(0),
    )?;
    assert!(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_index_list('acquisition_members')
           WHERE name=?1 AND origin='c' AND [unique]=0 AND partial=0)",
        [NAMED],
        |r| r.get::<_, bool>(0),
    )?);
    let columns = |name: &str| -> Result<Vec<(String, bool, String, bool)>> {
        db.prepare("SELECT name, [desc], coll, [key] FROM pragma_index_xinfo(?1) ORDER BY seqno")?
            .query_map([name], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect()
    };
    let keys = columns(&implicit)?;
    assert_eq!(keys, columns(NAMED)?);
    let key_names: Vec<_> = keys.iter().filter(|k| k.3).map(|k| k.0.as_str()).collect();
    assert_eq!(key_names, ["recording_id"]);
    if omit {
        db.execute_batch("DROP INDEX acquisition_members_by_recording")?;
    }
    db.execute_batch("VACUUM")?;
    assert_eq!(
        db.query_row("PRAGMA page_size", [], |r| r.get::<_, u32>(0))?,
        4096
    );
    assert_eq!(
        db.query_row("PRAGMA auto_vacuum", [], |r| r.get::<_, u32>(0))?,
        2
    );
    drop(db);
    let mut store = Store::open(path).unwrap();
    assert!(store
        .create_capture_series("s", "m", "triggered", "{}", 1)
        .unwrap());
    Ok(implicit)
}

fn samples(n: usize, seed: &mut u64) -> Vec<f64> {
    let mut x: Vec<_> = (0..n)
        .map(|_| {
            *seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((*seed >> 40) as i64 - (1 << 23)) as f64
        })
        .collect();
    x[0] = -0.0;
    x
}

#[derive(Default)]
struct Trace {
    salt: Option<[u8; 8]>,
    frames: u64,
    implicit: u64,
    named: u64,
}

impl Trace {
    // One writer, idle after each commit. Attribute pages using that commit's
    // snapshot because later splits can change which tree owns a page.
    fn commit(&mut self, wal: &Path, db: &Connection, implicit: &str) -> Result<()> {
        let pages = db
            .prepare("SELECT pageno, name FROM dbstat WHERE name IN (?1, ?2)")?
            .query_map([implicit, NAMED], |r| {
                Ok((r.get::<_, u32>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<Result<std::collections::BTreeMap<_, _>>>()?;
        let mut f = fs::File::open(wal).unwrap();
        let end = f.metadata().unwrap().len();
        let mut header = [0; 32];
        f.read_exact(&mut header).unwrap();
        assert_eq!(&header[8..12], &4096u32.to_be_bytes());
        let salt: [u8; 8] = header[16..24].try_into().unwrap();
        assert_eq!(*self.salt.get_or_insert(salt), salt, "WAL restarted");
        let first = 32 + self.frames * 4120;
        assert!(first < end && (end - first).is_multiple_of(4120));
        f.seek(SeekFrom::Start(first)).unwrap();
        let mut frame = [0; 4120];
        for pos in (first..end).step_by(4120) {
            f.read_exact(&mut frame).unwrap();
            assert_eq!(frame[8..16], salt);
            // A nonzero database size marks the last frame of a commit.
            assert_eq!(frame[4..8] != [0; 4], pos + 4120 == end);
            let page = u32::from_be_bytes(frame[..4].try_into().unwrap());
            if let Some(name) = pages.get(&page) {
                self.named += u64::from(name == NAMED);
                self.implicit += u64::from(name == implicit);
            }
            self.frames += 1;
        }
        Ok(())
    }
}

fn verify(path: &Path, n: usize, omit: bool) -> Result<()> {
    let mut store = Store::open(path).unwrap();
    let mut seed = 705;
    for seq in 1..=64 {
        let id = acquisition_id("s", "boot", Some(seq), seq * SECOND);
        let got = store
            .read(&role_recording_id(&id, "x"), 0, n as i64)
            .unwrap();
        assert!(got
            .iter()
            .map(|x| x.to_bits())
            .eq(samples(n, &mut seed).iter().map(|x| x.to_bits())));
    }
    let db = Connection::open(path)?;
    db.pragma_update(None, "foreign_keys", true)?;
    let named: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name=?1 AND type='index')",
        [NAMED],
        |r| r.get(0),
    )?;
    assert_eq!(named, !omit);
    // A different role leaves the primary key distinct. Only recording_id conflicts.
    let duplicate = db
        .execute(
            "INSERT INTO acquisition_members
             SELECT acquisition_id, 'other', recording_id, offset_ns, offset_uncertainty_ns, clock_source
             FROM acquisition_members LIMIT 1",
            [],
        )
        .unwrap_err();
    assert!(
        matches!(duplicate, Error::SqliteFailure(e, _) if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE)
    );
    let plan: String = db.query_row(
        "EXPLAIN QUERY PLAN DELETE FROM acquisition_members
         WHERE recording_id = ?1 RETURNING acquisition_id",
        ["r"],
        |r| r.get(3),
    )?;
    println!("retention: {plan}");
    assert!(plan.contains("SEARCH") && plan.contains("recording_id"));
    store.set_retention_policy(
        r#"{"schema":"morlet-retention/1","rules":[{"name":"last 2","match":{"metadata":{"capture":{"series":"s"}}},"max_count":2,"min_idle_s":0}]}"#,
        "test", 1,
    ).unwrap();
    store.apply_retention(100 * SECOND).unwrap();
    let kept: Vec<i64> = db
        .prepare("SELECT seq FROM captures ORDER BY seq")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_>>()?;
    assert_eq!(kept, [63, 64]);
    assert!(!db.prepare("PRAGMA foreign_key_check")?.exists([])?);
    assert_eq!(
        db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))?,
        "ok"
    );
    Ok(())
}

fn measure(path: &Path, n: usize, omit: bool) -> Result<()> {
    let implicit = prepare(path, omit)?;
    let before = fs::metadata(path).unwrap().len();
    let mut store = Store::open(path).unwrap();
    let db = Connection::open(path)?;
    let wal = path.with_extension("morlet-wal");
    let setup = format!(
        r#"{{"roles":{{"x":{{"rate_hz":"32768","buffer_samples":{n},"pretrigger_samples":2}}}}}}"#
    );
    let mut trace = Trace::default();
    let mut seed = 705;
    for seq in 1..=64 {
        let x = samples(n, &mut seed);
        let capture = CaptureAppend {
            series_id: "s",
            epoch: "boot",
            seq: Some(seq),
            trigger_utc_ns: seq * SECOND,
            trigger_uncertainty_ns: Some(0),
            clock_source: "controller",
            trigger_sample: 2,
            setup_json: &setup,
            roles: &[("x", &x)],
            complete: true,
            metadata_json: "{}",
        };
        assert!(store.append_capture(&capture, seq * SECOND).unwrap());
        trace.commit(&wal, &db, &implicit)?;
        assert!(!store.append_capture(&capture, seq * SECOND + 1).unwrap());
        assert_eq!(fs::metadata(&wal).unwrap().len(), 32 + trace.frames * 4120);
    }
    let counters = db.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |r| {
        Ok((
            r.get::<_, u64>(0)?,
            r.get::<_, u64>(1)?,
            r.get::<_, u64>(2)?,
        ))
    })?;
    assert_eq!(counters, (0, trace.frames, trace.frames));
    drop(db);
    drop(store);
    assert!(trace.implicit > 0);
    assert_eq!(trace.named == 0, omit);
    let after = fs::metadata(path).unwrap().len();
    println!(
        "{n},{omit},{},{},{},{before},{after}",
        trace.frames, trace.implicit, trace.named
    );
    verify(path, n, omit)
}

#[test]
#[ignore = "development experiment on scratch files only, see evaluation/member_index"]
fn recording_id_index() -> Result<()> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("member-index-{}-{nonce}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    println!("SQLite {}", rusqlite::version());
    println!("samples,omit_named,frames,unique_frames,named_frames,initial_bytes,final_bytes");
    for n in [128, 32768] {
        for omit in [false, true] {
            measure(&dir.join(format!("{n}-{omit}.morlet")), n, omit)?;
        }
    }
    fs::remove_dir_all(dir).unwrap();
    Ok(())
}
