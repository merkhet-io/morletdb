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

fn wal_frames_left(s: &Store) -> (i64, i64) {
    // (frames in the WAL, frames already in the database file); PASSIVE checkpoints nothing new while the
    // checkpointer has caught up, and this reads both counts
    s.conn
        .query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |r| {
            Ok((r.get(1)?, r.get(2)?))
        })
        .unwrap()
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
    assert_eq!((auto, limit), (crate::checkpoint::SAFETY_NET_PAGES, 0));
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
    // and nothing is left behind: every WAL frame is in the database file
    let t = Instant::now();
    let mut left = wal_frames_left(&s);
    while left.0 != left.1 && t.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
        left = wal_frames_left(&s);
    }
    assert_eq!(left.0, left.1);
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
