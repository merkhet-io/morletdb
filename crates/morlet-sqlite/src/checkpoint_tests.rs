//! WAL checkpoints off the append path (#705).
use crate::Store;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("morlet-sqlite-ckpt-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Noise that does not compress, so the WAL grows quickly.
fn noise(n: usize, seed: &mut u64) -> Vec<f64> {
    (0..n)
        .map(|_| {
            *seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((*seed >> 40) as i64 - (1 << 23)) as f64
        })
        .collect()
}

#[test]
fn appends_leave_checkpoints_to_the_background_thread() {
    let path = dir("bg").join("r.morlet");
    let mut s = Store::open(&path).unwrap();
    // the append connection only checkpoints as a safety net, and the WAL is truncated on restart
    let auto: i64 = s
        .conn
        .pragma_query_value(None, "wal_autocheckpoint", |r| r.get(0))
        .unwrap();
    let limit: i64 = s
        .conn
        .pragma_query_value(None, "journal_size_limit", |r| r.get(0))
        .unwrap();
    let page_size: i64 = s
        .conn
        .pragma_query_value(None, "page_size", |r| r.get(0))
        .unwrap();
    assert_eq!((auto * page_size, limit), (256 << 20, 0));
    // a small threshold for the test, so that a few appends pass it
    s.checkpointer = None;
    s.start_checkpointer(&path, 64 << 10).unwrap();
    s.create_recording("r", 1000.0, "x", "V", 1.0, "{}")
        .unwrap();
    let mut seed = 705;
    let mut at = 0;
    for _ in 0..20 {
        let x = noise(20_000, &mut seed);
        at = s.append("r", at, &x, 4096).unwrap();
    }
    let ck = s.checkpointer.as_ref().unwrap();
    let t = Instant::now();
    while ck.checkpoints() == 0 && t.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(ck.checkpoints() > 0, "the background thread checkpointed");
    // and the background thread itself leaves nothing behind once the appends stop: its own pass reports every
    // WAL frame in the database file (read from the thread, not from a checkpoint run here)
    let t = Instant::now();
    while ck.frames_left() != 0 && t.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(ck.frames_left(), 0);
    let first = s.read("r", 0, 20_000).unwrap();
    let mut seed = 705;
    assert_eq!(first, noise(20_000, &mut seed));
}

#[test]
fn closing_checkpoints_and_removes_the_wal() {
    let path = dir("close").join("r.morlet");
    let mut seed = 1;
    let x = noise(50_000, &mut seed);
    {
        let mut s = Store::open(&path).unwrap();
        s.create_recording("r", 1000.0, "x", "V", 1.0, "{}")
            .unwrap();
        s.append("r", 0, &x, 4096).unwrap();
    }
    let mut wal = path.clone().into_os_string();
    wal.push("-wal");
    assert!(
        !PathBuf::from(wal).exists(),
        "the append connection closed last and checkpointed"
    );
    let s = Store::open(&path).unwrap();
    assert_eq!(s.read("r", 0, 50_000).unwrap(), x);
}

fn wal_len(path: &std::path::Path) -> u64 {
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    std::fs::metadata(PathBuf::from(wal)).map_or(0, |m| m.len())
}

/// #705, Pi run 1 and 2: under continuous appends a PASSIVE checkpoint from another connection never copied the
/// last frames, so the WAL never started over; RESTART from that connection blocked writers and an append failed
/// with "database is locked". Now the WAL starts over while appends run without a pause, and no append fails,
/// also while another connection keeps reading.
#[test]
fn continuous_appends_restart_the_wal_without_blocking() {
    let path = dir("continuous").join("r.morlet");
    let mut s = Store::open(&path).unwrap();
    s.checkpointer = None;
    s.start_checkpointer(&path, 256 << 10).unwrap();
    s.create_recording("r", 1000.0, "x", "V", 1.0, "{}")
        .unwrap();
    let mut seed = 7050;
    let mut at = s.append("r", 0, &noise(8192, &mut seed), 4096).unwrap();
    // a reader on its own connection, reading the first samples over and over while the appends run
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    // stops the reader also when an assertion below panics, so that no thread keeps reading after this test
    struct Stop(std::sync::Arc<std::sync::atomic::AtomicBool>);
    impl Drop for Stop {
        fn drop(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
    let stopper = Stop(stop.clone());
    let reader = {
        let (path, stop) = (path.clone(), stop.clone());
        std::thread::spawn(move || {
            let r = Store::open(&path).unwrap();
            let mut reads = 0u64;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                r.read("r", 0, 1000).expect("no read fails");
                reads += 1;
            }
            reads
        })
    };
    let (mut shrank, mut was, mut max_wal) = (0, 0, 0);
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(4) {
        let x = noise(8192, &mut seed);
        at = s.append("r", at, &x, 4096).expect("no append fails");
        let now = wal_len(&path);
        if now < was {
            shrank += 1;
        }
        (was, max_wal) = (now, max_wal.max(now));
    }
    drop(stopper);
    assert!(reader.join().expect("the reader never failed") > 0);
    let ck = s.checkpointer.as_ref().unwrap();
    assert!(
        shrank > 0,
        "the WAL started over during the appends (max {max_wal} bytes, {} background passes, {} finished on the writer)",
        ck.checkpoints(),
        ck.finished_on_writer()
    );
    // far below the 256 MiB safety net: the background checkpoint kept up
    assert!(max_wal < 64 << 20, "WAL reached {max_wal} bytes");
    let mut seed = 7050;
    assert_eq!(s.read("r", 0, 8192).unwrap(), noise(8192, &mut seed));
}

#[cfg(unix)]
fn check_wal_through_alias(path: &std::path::Path, alias: &std::path::Path) {
    let mut store = Store::open(alias).unwrap();
    store.checkpointer = None;
    store.start_checkpointer(alias, 64 << 10).unwrap();
    store
        .create_recording("r", 1000., "x", "V", 1., "{}")
        .unwrap();
    let samples = noise(32_768, &mut 705);
    let end = store.append("r", 0, &samples, 4096).unwrap();
    assert!(wal_len(path) >= 64 << 10);
    assert_eq!(wal_len(alias), 0);
    let worker = store.checkpointer.as_ref().unwrap();
    let start = Instant::now();
    while worker.frames_left() != 0 && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(worker.frames_left(), 0, "worker missed the real WAL");
    drop(store);
    assert_eq!(
        Store::open(path).unwrap().read("r", 0, end).unwrap(),
        samples
    );
}

#[cfg(unix)]
#[test]
fn checkpoint_follows_database_symlink() {
    let path = dir("link").join("store.morlet");
    drop(Store::open(&path).unwrap());
    let link = path.with_file_name("link.morlet");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    check_wal_through_alias(&path, &link);
}

#[cfg(unix)]
#[test]
fn checkpoint_uses_database_filename_for_uri() {
    let path = dir("uri").join("store.morlet");
    let uri = PathBuf::from(format!("file:{}?mode=rwc", path.display()));
    check_wal_through_alias(&path, &uri);
}

#[test]
fn named_memory_database_needs_no_file_worker() {
    let store = Store::open("file:checkpoint-test?mode=memory&cache=shared").unwrap();
    assert!(store.checkpointer.is_none());
}

#[cfg(target_os = "linux")]
#[test]
fn checkpoint_handles_symlink_to_non_utf8_filename() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let path = dir("bytes").join(OsStr::from_bytes(b"store-\xff.morlet"));
    let link = path.with_file_name("link.morlet");
    std::fs::File::create(&path).unwrap();
    std::os::unix::fs::symlink(&path, &link).unwrap();
    check_wal_through_alias(&path, &link);
}

fn open_with_page_size(path: &std::path::Path, page_size: i64) -> Store {
    // Simulate an existing file packed by another SQLite writer.
    drop(Store::open(path).unwrap());
    {
        let c = rusqlite::Connection::open(path).unwrap();
        c.pragma_update(None, "journal_mode", "DELETE").unwrap();
        c.pragma_update(None, "page_size", page_size).unwrap();
        c.execute_batch("VACUUM").unwrap();
    }
    let store = Store::open(path).unwrap();
    let actual: i64 = store
        .conn
        .pragma_query_value(None, "page_size", |r| r.get(0))
        .unwrap();
    assert_eq!(actual, page_size);
    store
}

#[test]
fn checkpoint_budgets_follow_the_file_page_size() {
    for size in [65536, 512, 4096] {
        let path = dir(&format!("pages-{size}")).join("r.morlet");
        let mut store = open_with_page_size(&path, size);
        let pages: i64 = store
            .conn
            .pragma_query_value(None, "wal_autocheckpoint", |r| r.get(0))
            .unwrap();
        assert_eq!(pages * size, 256 << 20, "safety net at page size {size}");
        let limits =
            crate::checkpoint::Limits::for_file(&store.conn, crate::checkpoint::WAL_BYTES).unwrap();
        let boundary = (1 << 20) / size;
        assert!(limits.writer_can_finish(boundary));
        assert!(!limits.writer_can_finish(boundary + 1));
        store
            .create_recording("r", 1000., "x", "V", 1., "{}")
            .unwrap();
        let samples = noise(8192, &mut 705);
        store.append("r", 0, &samples, 4096).unwrap();
        assert_eq!(store.read("r", 0, 8192).unwrap(), samples);
    }
}

/// Development control for #705. Measure SQLite frames, not device I/O or time.
/// See evaluation/capture_wal/README.md for the protocol and interpretation.
#[test]
#[ignore = "development measurement, run in release mode"]
fn capture_wal_volume() {
    use crate::captures::{acquisition_id, role_recording_id, CaptureAppend};

    fn samples(n: usize, seed: &mut u64) -> Vec<f64> {
        let mut x = noise(n, seed);
        x[0] = -0.0;
        x
    }

    const COUNT: i64 = 64;
    println!(
        "sqlite={} samples,page_size,frames,wal_bytes,growth_bytes",
        rusqlite::version()
    );
    for n in [128, 32768] {
        let setup = format!(
            r#"{{"roles":{{"x":{{"rate_hz":"32768","buffer_samples":{n},"pretrigger_samples":2}}}}}}"#
        );
        for size in [512, 1024, 2048, 4096, 8192, 16384, 65536] {
            let d = dir(&format!("volume-{n}-{size}"));
            let path = d.join("r.morlet");
            let mut s = open_with_page_size(&path, size);
            // Keep every frame from the first to the last commit in the same WAL.
            s.checkpointer = None;
            s.conn.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
            s.create_capture_series("s", "m", "triggered", "{}", 1)
                .unwrap();
            let checkpoint = |store: &Store, sql: &str| {
                store
                    .conn
                    .query_row(sql, [], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, i64>(2)?,
                        ))
                    })
                    .unwrap()
            };
            assert_eq!(checkpoint(&s, "PRAGMA wal_checkpoint(TRUNCATE)"), (0, 0, 0));
            let before = std::fs::metadata(&path).unwrap().len();
            let mut seed = 705;
            for seq in 1..=COUNT {
                let x = samples(n, &mut seed);
                let capture = CaptureAppend {
                    series_id: "s",
                    epoch: "boot",
                    seq: Some(seq),
                    trigger_utc_ns: seq * 1_000_000_000,
                    trigger_uncertainty_ns: Some(0),
                    clock_source: "controller",
                    trigger_sample: 2,
                    setup_json: &setup,
                    roles: &[("x", &x)],
                    complete: true,
                    metadata_json: "{}",
                };
                assert!(s.append_capture(&capture, capture.trigger_utc_ns).unwrap());
                let bytes = wal_len(&path);
                assert!(!s
                    .append_capture(&capture, capture.trigger_utc_ns + 1)
                    .unwrap());
                assert_eq!(wal_len(&path), bytes);
            }
            let bytes = wal_len(&path);
            let (busy, frames, copied) = checkpoint(&s, "PRAGMA wal_checkpoint(PASSIVE)");
            assert_eq!((busy, copied), (0, frames));
            // One WAL header and one 24-byte header for each full page.
            assert_eq!(bytes, 32 + frames as u64 * (size as u64 + 24));
            drop(s);
            let growth = std::fs::metadata(&path).unwrap().len() - before;
            let s = Store::open(&path).unwrap();
            let mut seed = 705;
            for seq in 1..=COUNT {
                let id = acquisition_id("s", "boot", Some(seq), seq * 1_000_000_000);
                let rid = role_recording_id(&id, "x");
                let got = s.read(&rid, 0, n as i64).unwrap();
                assert!(got
                    .iter()
                    .map(|x| x.to_bits())
                    .eq(samples(n, &mut seed).iter().map(|x| x.to_bits())));
            }
            println!("{n},{size},{frames},{bytes},{growth}");
            drop(s);
            std::fs::remove_dir_all(d).unwrap();
        }
    }
}
