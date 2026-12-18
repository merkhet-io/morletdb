//! WAL checkpoints off the append path (#705).
//!
//! SQLite checkpoints a WAL-mode database from the connection whose commit takes the WAL past
//! `wal_autocheckpoint` pages, inside that commit. On a slow medium (a Raspberry Pi's SD card) that commit then
//! waits for the checkpoint's writes and syncs: appends stalled for seconds, longer as the file grew. Here a
//! thread with its own connection runs a PASSIVE checkpoint whenever the WAL is past [`WAL_BYTES`], so an append
//! never waits for one. The append connection keeps an automatic checkpoint only as a safety net, at
//! [`SAFETY_NET_PAGES`], for a checkpointer that cannot keep up. Durability is unchanged: a checkpoint only copies
//! committed WAL frames into the database file, and recovery replays the WAL either way.

use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

/// Checkpoint once the WAL file is this large (about 8,000 pages of 4 KiB): fewer, larger checkpoints write a page
/// that many appends change once instead of many times, which matters on an SD card (#705: a 40 MiB WAL tripled
/// throughput there).
pub(crate) const WAL_BYTES: u64 = 32 << 20;
/// The append connection's own automatic checkpoint, in pages (256 MiB of 4 KiB pages): a safety net only.
pub(crate) const SAFETY_NET_PAGES: i64 = 65536;
/// How often the checkpointer looks at the WAL's size.
const POLL: Duration = Duration::from_millis(200);

#[derive(Debug)]
pub(crate) struct Checkpointer {
    stop: Arc<AtomicBool>,
    done: Arc<AtomicU64>,
    handle: Option<JoinHandle<()>>,
}

impl Checkpointer {
    /// Starts a checkpointer for the database at `path`, or returns `None` when there is no file to share
    /// (an in-memory database) or the thread cannot be started; SQLite's automatic checkpoint then stays.
    pub(crate) fn start(path: &Path, wal_bytes: u64) -> Option<Checkpointer> {
        let p = path.to_str()?;
        if p.is_empty() || p == ":memory:" || p.starts_with("file::memory:") {
            return None;
        }
        let conn = Connection::open(path).ok()?;
        conn.busy_timeout(Duration::from_secs(10)).ok()?;
        let mut wal = path.as_os_str().to_owned();
        wal.push("-wal");
        let wal = PathBuf::from(wal);
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicU64::new(0));
        let (s, d) = (stop.clone(), done.clone());
        let handle = std::thread::Builder::new()
            .name("morlet-checkpoint".into())
            .spawn(move || run(conn, &wal, wal_bytes, &s, &d))
            .ok()?;
        Some(Checkpointer {
            stop,
            done,
            handle: Some(handle),
        })
    }

    /// The number of checkpoints the thread has run (for tests and diagnostics).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn checkpoints(&self) -> u64 {
        self.done.load(Ordering::Relaxed)
    }
}

fn run(conn: Connection, wal: &Path, wal_bytes: u64, stop: &AtomicBool, done: &AtomicU64) {
    while !stop.load(Ordering::Relaxed) {
        std::thread::park_timeout(POLL);
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if std::fs::metadata(wal).is_ok_and(|m| m.len() >= wal_bytes) {
            // PASSIVE never blocks a writer: it copies the frames no reader still needs. Under continuous appends
            // it rarely finishes before the next commit, so the WAL never restarts and keeps growing; RESTART then
            // copies the few frames left, briefly holding off writers, and lets the next commit start the WAL from
            // the beginning (truncated by journal_size_limit). Busy results are retried on the next poll.
            if conn
                .query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))
                .is_ok()
                && conn
                    .query_row("PRAGMA wal_checkpoint(RESTART)", [], |_| Ok(()))
                    .is_ok()
            {
                done.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

impl Drop for Checkpointer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            h.thread().unpark();
            let _ = h.join();
        }
    }
}
