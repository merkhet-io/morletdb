//! Storage guard tests (#689). A fake free-space probe simulates a nearly full disk without root.
use crate::guard::Space;
use crate::{Error, OpenOptions, StorageState, Store};
use std::cell::Cell;
use std::path::{Path, PathBuf};

thread_local! {
    static FAKE: Cell<Option<Space>> = const { Cell::new(None) };
}

fn fake(path: &Path) -> std::io::Result<Space> {
    assert!(path.is_absolute(), "the probe gets SQLite's absolute path");
    FAKE.with(|f| f.get())
        .ok_or_else(|| std::io::Error::other("probe failed"))
}

fn set_free(free: Option<u64>) {
    FAKE.with(|f| {
        f.set(free.map(|free| Space {
            free,
            total: 1 << 30,
        }))
    });
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("morlet-sqlite-guard-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn guarded(path: &Path, min_free_bytes: u64) -> Store {
    let mut s = Store::open_with_options(
        path,
        &OpenOptions {
            min_free_bytes,
            ..OpenOptions::default()
        },
    )
    .unwrap();
    s.space = fake;
    set_free(Some(1 << 40));
    s
}

fn chunk_rows(s: &Store) -> Vec<(i64, i64, Vec<u8>)> {
    let mut st = s
        .conn
        .prepare("SELECT start_sample,sample_count,encoded FROM chunks ORDER BY recording_id,start_sample")
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn a_refused_append_changes_nothing_and_reads_go_on() {
    let path = dir("reserve").join("r.morlet");
    let mut s = guarded(&path, 1_000_000);
    s.create_recording("r", 1000.0, "x", "V", 1.0, "{}")
        .unwrap();
    let x: Vec<f64> = (0..20_000).map(|i| (i % 300) as f64).collect();
    set_free(Some(100_000_000));
    assert_eq!(s.append("r", 0, &x[..10_000], 4096).unwrap(), 10_000);
    let before = chunk_rows(&s);

    // just above the reserve: the append's own estimate does not fit
    set_free(Some(1_000_100));
    let e = s
        .append("r", 10_000, &x[10_000..], 4096)
        .unwrap_err()
        .to_string();
    assert!(
        e.starts_with("storage reserve reached: 1000100 bytes free, reserve 1000000 bytes"),
        "{e}"
    );
    let e = s
        .append_chunks("r", 10_000, &x[10_000..], &[5000, 5000])
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("storage reserve reached"), "{e}");
    assert_eq!(s.recording("r").unwrap().unwrap().end_sample, 10_000);
    assert_eq!(
        chunk_rows(&s),
        before,
        "a refused append changes no chunk row"
    );
    assert_eq!(
        s.read("r", 0, 10_000)
            .unwrap()
            .iter()
            .map(|v| v.to_bits())
            .collect::<Vec<_>>(),
        x[..10_000].iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        "reads go on"
    );
    s.interval_stats("r", 0, 10_000).unwrap();
    // an identical retry of stored samples stays a no-op, also while refusing
    assert_eq!(s.append("r", 0, &x[..10_000], 4096).unwrap(), 10_000);
    // a conflicting retry is still a conflict, not a storage refusal
    assert!(s
        .append("r", 0, &[7.5; 10], 4096)
        .unwrap_err()
        .to_string()
        .contains("must start at the recording's end"));
    // creating a recording writes too, and is refused the same way
    let e = s
        .create_recording("q", 1000.0, "x", "V", 1.0, "{}")
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("storage reserve reached"), "{e}");
    assert!(s.recording("q").unwrap().is_none());

    let st = s.storage_status().unwrap();
    assert_eq!(
        (st.free_bytes, st.reserve_bytes, st.state),
        (1_000_100, 1_000_000, StorageState::Warning)
    );
    set_free(Some(999_999));
    assert_eq!(s.storage_status().unwrap().state, StorageState::Refusing);
    set_free(Some(2_000_000));
    assert_eq!(s.storage_status().unwrap().state, StorageState::Ok);

    // space freed elsewhere: the same append goes through
    assert_eq!(s.append("r", 10_000, &x[10_000..], 4096).unwrap(), 20_000);
    assert_eq!(s.read("r", 0, 20_000).unwrap(), x);
    // the file is still readable without the guard
    drop(s);
    assert_eq!(
        Store::open(&path)
            .unwrap()
            .recording("r")
            .unwrap()
            .unwrap()
            .end_sample,
        20_000
    );
}

#[test]
fn the_estimate_covers_the_encoded_chunks_and_the_wal() {
    let path = dir("estimate").join("r.morlet");
    let mut s = guarded(&path, 1);
    s.create_recording("r", 1000.0, "x", "V", 1.0, "{}")
        .unwrap();
    // pseudo-random off-grid values do not compress: about 8 bytes a sample, so at least 2 x 80 kB is needed
    let mut v = 1u64;
    let x: Vec<f64> = (0..10_000)
        .map(|_| {
            v = v
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (v >> 11) as f64 / (1u64 << 53) as f64
        })
        .collect();
    set_free(Some(150_000));
    let e = s.append("r", 0, &x, 4096).unwrap_err().to_string();
    let need: u64 = e
        .split("needs about ")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!(need >= 160_000, "{e}");
    assert_eq!(s.recording("r").unwrap().unwrap().end_sample, 0);
    set_free(Some(need + 1));
    assert_eq!(s.append("r", 0, &x, 4096).unwrap(), 10_000);
}

#[test]
fn fail_closed_when_free_space_cannot_be_read() {
    let path = dir("probe").join("r.morlet");
    let mut s = guarded(&path, 1);
    s.create_recording("r", 1000.0, "x", "V", 1.0, "{}")
        .unwrap();
    set_free(None);
    let e = s.append("r", 0, &[1.0], 1).unwrap_err();
    assert!(
        matches!(e, Error::Io(_)),
        "an I/O failure, not invalid input: {e:?}"
    );
    let e = e.to_string();
    assert!(
        e.starts_with("storage I/O error: cannot read the free space"),
        "{e}"
    );
    assert!(s.create_recording("q", 1.0, "x", "V", 1.0, "{}").is_err());
    assert!(s.recording("q").unwrap().is_none());
    assert_eq!(s.recording("r").unwrap().unwrap().end_sample, 0);
    assert!(s.storage_status().is_err());
}

#[test]
fn a_percentage_reserve_and_the_larger_of_both() {
    let path = dir("percent").join("r.morlet");
    let mut s = Store::open_with_options(
        &path,
        &OpenOptions {
            min_free_bytes: 1000,
            min_free_percent: 10.0,
            ..OpenOptions::default()
        },
    )
    .unwrap();
    s.space = fake;
    set_free(Some(200 << 20));
    let st = s.storage_status().unwrap();
    assert_eq!(
        (st.total_bytes, st.reserve_bytes, st.state),
        (1 << 30, 107_374_183, StorageState::Warning)
    );
    s.create_recording("r", 1000.0, "x", "V", 1.0, "{}")
        .unwrap();
    set_free(Some(107_374_183));
    assert!(s.append("r", 0, &[1.0], 1).is_err());
    for bad in [-1.0, 100.0, f64::NAN, f64::INFINITY] {
        let e = Store::open_with_options(
            &path,
            &OpenOptions {
                min_free_percent: bad,
                ..OpenOptions::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("min_free_percent"), "{e}");
    }
}

#[test]
fn no_guard_by_default() {
    let path = dir("default").join("r.morlet");
    let mut s = Store::open(&path).unwrap();
    s.space = fake;
    set_free(Some(0)); // never consulted without a reserve
    s.create_recording("r", 1000.0, "x", "V", 1.0, "{}")
        .unwrap();
    assert_eq!(s.append("r", 0, &[1.0, 2.0], 1).unwrap(), 2);
    let st = s.storage_status().unwrap();
    assert_eq!((st.reserve_bytes, st.state), (0, StorageState::Ok));
}

#[cfg(unix)]
#[test]
fn status_from_the_real_filesystem() {
    let path = dir("real").join("r.morlet");
    let mut s = Store::open(&path).unwrap();
    s.create_recording("r", 1000.0, "x", "V", 1.0, "{}")
        .unwrap();
    s.append("r", 0, &[1.0; 5000], 4096).unwrap();
    let st = s.storage_status().unwrap();
    assert!(
        st.total_bytes > 0 && st.free_bytes <= st.total_bytes,
        "{st:?}"
    );
    assert!(st.file_bytes > 0 && st.wal_bytes > 0, "{st:?}");
    let j = s.storage_status_json().unwrap();
    assert!(
        j.starts_with("{\"free_bytes\":") && j.ends_with(",\"state\":\"ok\"}"),
        "{j}"
    );
    assert!(
        !j.contains("seconds"),
        "no time estimate without a known write rate"
    );
    // a reserve larger than the disk refuses every append on the real probe too
    drop(s);
    let mut s = Store::open_with_options(
        &path,
        &OpenOptions {
            min_free_bytes: u64::MAX,
            ..OpenOptions::default()
        },
    )
    .unwrap();
    assert!(s
        .append("r", 5000, &[1.0], 1)
        .unwrap_err()
        .to_string()
        .starts_with("storage reserve reached"));
    assert_eq!(s.storage_status().unwrap().state, StorageState::Refusing);
}

#[cfg(unix)]
#[test]
fn placement_on_a_forbidden_filesystem_is_refused() {
    let d = dir("placement");
    let path = d.join("sub").join("r.morlet");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let forbid = |paths: &[&Path]| OpenOptions {
        forbid_filesystem_of: paths.iter().map(|p| p.to_path_buf()).collect(),
        ..OpenOptions::default()
    };
    // the directory itself, and another directory on the same filesystem
    for p in [path.parent().unwrap(), d.as_path()] {
        let e = Store::open_with_options(&path, &forbid(&[p]))
            .unwrap_err()
            .to_string();
        assert!(e.contains("same filesystem"), "{e}");
        assert!(!path.exists(), "a refused open creates no file");
    }
    // fail closed: an unreadable forbidden path refuses
    let e = Store::open_with_options(&path, &forbid(&[&d.join("missing")]))
        .unwrap_err()
        .to_string();
    assert!(e.contains("cannot read the filesystem"), "{e}");
    // ... and so does a database directory that does not exist
    let e = Store::open_with_options(
        d.join("nowhere").join("r.morlet"),
        &forbid(&[Path::new("/dev")]),
    )
    .unwrap_err()
    .to_string();
    assert!(e.contains("cannot read the filesystem"), "{e}");
    // another filesystem (devices) is allowed
    use std::os::unix::fs::MetadataExt;
    if std::fs::metadata("/dev").unwrap().dev() != std::fs::metadata(&d).unwrap().dev() {
        Store::open_with_options(&path, &forbid(&[Path::new("/dev")])).unwrap();
        assert!(path.exists());
        // an existing file is checked as well
        let e = Store::open_with_options(&path, &forbid(&[&d]))
            .unwrap_err()
            .to_string();
        assert!(e.contains("same filesystem"), "{e}");
    }
}

#[test]
fn the_guard_needs_a_file() {
    for p in [":memory:", "", "file:x.morlet?mode=rwc"] {
        let e = Store::open_with_options(
            p,
            &OpenOptions {
                min_free_bytes: 1,
                ..OpenOptions::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("plain file path"), "{e}");
    }
    let s = Store::open(":memory:").unwrap();
    assert!(s.storage_status().is_err());
}

fn noise(n: usize) -> Vec<f64> {
    let mut v = 7u64;
    (0..n)
        .map(|_| {
            v = v
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (v >> 11) as f64 / (1u64 << 53) as f64
        })
        .collect()
}

#[test]
fn a_refused_first_append_creates_no_recording() {
    // the row alone fits above the reserve, its 10,000 incompressible samples do not
    let path = dir("atomic").join("r.morlet");
    let mut s = guarded(&path, 1_000_000);
    let x = noise(10_000);
    set_free(Some(1_000_000 + 50_000));
    let e = s
        .create_recording_and_append("r", 1000.0, "x", "V", 1.0, "{}", &x, 4096)
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("storage reserve reached"), "{e}");
    assert!(
        s.recording("r").unwrap().is_none(),
        "no empty recording is left"
    );
    // the reserve is checked before the transaction: the refused operation writes no WAL frame
    let wal = s.storage_status().unwrap().wal_bytes;
    assert!(s
        .create_recording_and_append("r", 1000.0, "x", "V", 1.0, "{}", &x, 4096)
        .is_err());
    assert_eq!(s.storage_status().unwrap().wal_bytes, wal);
    // an empty recording is estimated as its row: refused when even that does not fit
    set_free(Some(1_000_000));
    assert!(s
        .create_recording_and_append("r", 1000.0, "x", "V", 1.0, "{}", &[], 4096)
        .unwrap_err()
        .to_string()
        .starts_with("storage reserve reached"));
    assert!(s.recording("r").unwrap().is_none());
    set_free(Some(1_000_000 + 50_000));
    // two steps instead: the row is created, the append refused (why ingest uses the atomic call)
    s.create_recording("r", 1000.0, "x", "V", 1.0, "{}")
        .unwrap();
    assert!(s.append("r", 0, &x, 4096).is_err());
    assert_eq!(s.recording("r").unwrap().unwrap().end_sample, 0);
    // with room, recording and samples arrive together; no samples creates the recording only
    set_free(Some(1 << 40));
    assert_eq!(
        s.create_recording_and_append("q", 1000.0, "x", "V", 1.0, "{}", &x, 4096)
            .unwrap(),
        10_000
    );
    assert_eq!(s.read("q", 0, 10_000).unwrap(), x);
    assert_eq!(
        s.create_recording_and_append("e", 1000.0, "x", "V", 1.0, "{}", &[], 4096)
            .unwrap(),
        0
    );
    assert!(s
        .create_recording_and_append("q", 1000.0, "x", "V", 1.0, "{}", &x, 4096)
        .unwrap_err()
        .to_string()
        .contains("exists"));
    // invalid samples roll the row back too, also without a guard
    let mut plain = Store::open(dir("atomic-plain").join("r.morlet")).unwrap();
    assert!(plain
        .create_recording_and_append("n", 1000.0, "x", "V", 1.0, "{}", &[1.0, f64::NAN], 4096)
        .is_err());
    assert!(plain.recording("n").unwrap().is_none());
}
