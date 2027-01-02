//! WAL checkpoints off the append path (#705).
//!
//! SQLite checkpoints a WAL-mode database from the connection whose commit takes the WAL past
//! `wal_autocheckpoint` pages, inside that commit. On a slow medium (a Raspberry Pi's SD card) that commit then
//! waits for the checkpoint's writes and syncs: appends stalled for seconds, longer as the file grew. Here a
//! thread with its own connection runs a PASSIVE checkpoint whenever the WAL is past [`WAL_BYTES`], without taking
//! a blocking writer lock. The append connection keeps an automatic checkpoint only as a safety net, at
//! 256 MiB of pages, for a checkpointer that cannot keep up. Durability is unchanged: a checkpoint only copies
//! committed WAL frames into the database file, and recovery replays the WAL either way.
//!
//! SQLite starts the WAL over only at a write transaction whose snapshot began with every frame already in the
//! database file. Under continuous appends a checkpoint from another connection never achieves that, because the
//! writer has always just committed new frames, so the WAL never started over and kept growing (#705, Pi run 1).
//! RESTART from this thread forced it but held off writers while it copied and synced; on an SD card that
//! outlasted the append connection's busy timeout and an append failed with "database is locked" (Pi run 2). So
//! this thread never holds a lock a writer waits for: once its PASSIVE has left at most 1 MiB of pages,
//! it raises a flag, and the append connection, just before its next write transaction, copies the frames
//! left itself ([`Checkpointer::finish_on_writer`]). PASSIVE waits for no lock, the copy is at most about 1 MiB plus
//! what was committed since the flag, never the coming append's own frames, and with a single writer the write
//! transaction that follows starts the WAL over. A reader still holding an older snapshot can stop the copy short,
//! and another writer (a second `Store` on the same file) can commit between the copy and the transaction; the WAL
//! then starts over at a later append. Both still compete for the storage's I/O: on a busy device an
//! append can wait behind the checkpoint's writes (#705).

use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

/// Checkpoint once the WAL file is this large (about 8,000 pages of 4 KiB): fewer, larger checkpoints write a page
/// that many appends change once instead of many times, which matters on an SD card (#705: a 40 MiB WAL tripled
/// throughput there).
pub(crate) const WAL_BYTES: u64 = 32 << 20;
/// SQLite counts frames for both writer thresholds. One frame contains one database page.
/// Count page payload only, excluding WAL headers. The worker's file size trigger is already in bytes.
#[derive(Clone, Copy)]
pub(crate) struct Limits {
    wal_bytes: u64,
    pub(crate) auto_pages: i64,
    catch_up_frames: i64,
}

impl Limits {
    pub(crate) fn for_file(conn: &Connection, wal_bytes: u64) -> rusqlite::Result<Self> {
        let page_size: i64 = conn.pragma_query_value(None, "page_size", |r| r.get(0))?;
        // SQLite page sizes are powers of two from 512 to 65536. Both divisions are exact.
        Ok(Self {
            wal_bytes,
            auto_pages: (256 << 20) / page_size,
            catch_up_frames: (1 << 20) / page_size,
        })
    }

    pub(crate) fn writer_can_finish(&self, frames_left: i64) -> bool {
        frames_left <= self.catch_up_frames
    }
}

/// How often the checkpointer looks at the WAL's size.
const POLL: Duration = Duration::from_millis(200);

#[derive(Debug)]
pub(crate) struct Checkpointer {
    stop: Arc<AtomicBool>,
    done: Arc<AtomicU64>,
    /// Set when a background pass left at most 1 MiB of pages, for the append connection to copy.
    ready: Arc<AtomicBool>,
    /// Frames the last background pass left uncopied, or -1 before the first pass (for tests and diagnostics).
    left: Arc<AtomicI64>,
    /// Checkpoints the append connection finished (for tests and diagnostics).
    finished: AtomicU64,
    handle: Option<JoinHandle<()>>,
}

// Read the main filename from SQLite itself. Connection::path() loses
// non-UTF-8 names on Unix, even for an ordinary UTF-8 symlink.
#[cfg(unix)]
fn database_path(row: &rusqlite::Row<'_>) -> rusqlite::Result<PathBuf> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    match row.get_ref(2)? {
        rusqlite::types::ValueRef::Text(bytes) => Ok(PathBuf::from(OsStr::from_bytes(bytes))),
        _ => Ok(PathBuf::new()),
    }
}

#[cfg(all(test, unix))]
#[test]
fn sqlite_filename_preserves_raw_bytes() {
    // Exercise the same result-column conversion even on filesystems
    // that reject such a filename on disk.
    let conn = Connection::open_in_memory().unwrap();
    let path = conn
        .query_row(
            "SELECT 0, 'main', CAST(x'2f78ff' AS TEXT)",
            [],
            database_path,
        )
        .unwrap();
    assert_eq!(path.as_os_str().as_encoded_bytes(), b"/x\xff");
}

impl Checkpointer {
    /// Starts a checkpointer for the database at `path`, or returns `None` when there is no file to share
    /// (an in-memory database) or the thread cannot be started; SQLite's automatic checkpoint then stays.
    pub(crate) fn start(path: &Path, limits: Limits) -> Option<Checkpointer> {
        let p = path.as_os_str().as_encoded_bytes();
        if p.is_empty() || p == b":memory:" || p.starts_with(b"file::memory:") {
            return None;
        }
        let conn = Connection::open(path).ok()?;
        conn.busy_timeout(Duration::from_secs(10)).ok()?;
        // SQLite locates the WAL beside its resolved database file. The
        // caller may have supplied a symlink, a relative name or a file: URI.
        // Leave automatic checkpointing alone if there is no shared file.
        // This fresh connection has only the main database.
        #[cfg(unix)]
        let mut wal = conn
            .query_row("PRAGMA database_list", [], database_path)
            .ok()?;
        #[cfg(not(unix))]
        let mut wal = PathBuf::from(conn.path()?);
        if wal.as_os_str().is_empty() {
            return None;
        }
        wal.as_mut_os_string().push("-wal");
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicU64::new(0));
        let ready = Arc::new(AtomicBool::new(false));
        let left = Arc::new(AtomicI64::new(-1));
        let (s, d, r, l) = (stop.clone(), done.clone(), ready.clone(), left.clone());
        let handle = std::thread::Builder::new()
            .name("morlet-checkpoint".into())
            .spawn(move || run(conn, &wal, limits, &s, &d, &r, &l))
            .ok()?;
        Some(Checkpointer {
            stop,
            done,
            ready,
            left,
            finished: AtomicU64::new(0),
            handle: Some(handle),
        })
    }

    /// Called on the append connection just before an append's write transaction: when the background pass has
    /// left at most 1 MiB of pages, copies them (PASSIVE: it waits for no lock, and no other writer adds
    /// frames meanwhile), so that the write transaction starts the WAL over. A busy or incomplete checkpoint (a
    /// reader on an older snapshot) is left for a later pass; it never fails the append.
    pub(crate) fn finish_on_writer(&self, conn: &Connection) {
        if !self.ready.swap(false, Ordering::AcqRel) {
            return;
        }
        let r = conn.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        });
        if let Ok((0, log, copied)) = r {
            if log == copied {
                self.finished.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// Frames the last background pass left uncopied, or -1 before the first pass (for tests and diagnostics).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn frames_left(&self) -> i64 {
        self.left.load(Ordering::Relaxed)
    }

    /// The number of checkpoints the append connection finished (for tests and diagnostics).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn finished_on_writer(&self) -> u64 {
        self.finished.load(Ordering::Relaxed)
    }

    /// The number of checkpoints the thread has run (for tests and diagnostics).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn checkpoints(&self) -> u64 {
        self.done.load(Ordering::Relaxed)
    }
}

fn run(
    conn: Connection,
    wal: &Path,
    limits: Limits,
    stop: &AtomicBool,
    done: &AtomicU64,
    ready: &AtomicBool,
    left: &AtomicI64,
) {
    let (mut again, mut last_copied) = (false, -1);
    while !stop.load(Ordering::Relaxed) {
        // right after a pass that left many frames, go again at once: each pass copies what the appends added
        // during the previous one, so the passes shrink until few frames are left
        if !again {
            std::thread::park_timeout(POLL);
        }
        again = false;
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if !std::fs::metadata(wal).is_ok_and(|m| m.len() >= limits.wal_bytes) {
            continue;
        }
        // PASSIVE never blocks a writer. Returns (busy, frames in the WAL, frames now in the database file);
        // a busy result (another checkpoint is running) is retried on the next poll
        let Ok((busy, log, copied)) = conn.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        }) else {
            continue;
        };
        if busy != 0 || log < 0 {
            continue;
        }
        done.fetch_add(1, Ordering::Relaxed);
        left.store(log - copied, Ordering::Relaxed);
        // Even with every frame copied the WAL does not start over by itself: SQLite restarts it only at a write
        // transaction whose snapshot began with every frame already copied, and under continuous appends the
        // writer has always just committed new frames. So the writer finishes the copy itself, before its next
        // write transaction.
        if limits.writer_can_finish(log - copied) {
            ready.store(true, Ordering::Release);
        } else {
            // only while passes make progress: a reader holding an old snapshot stops the copy, and then the
            // thread waits for the next poll instead of spinning
            again = copied > last_copied;
        }
        last_copied = copied;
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
