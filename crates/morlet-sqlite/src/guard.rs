//! The storage guard (#689): a free-space reserve that appends may not use, a list of filesystems the file must
//! not be on, and a status report. Off by default: without guard options, nothing is checked.
//!
//! - **Reserve.** Before an append writes anything, the guard estimates the bytes its commit needs (twice an
//!   estimate of the chunks: 8 bytes a sample plus header, summary and key, for the WAL and the table, plus a
//!   margin of pages) and refuses the append while the free space, plus the free pages inside the file up to the
//!   size of the write (new pages reuse them first), minus that estimate would fall below the reserve. The refusal
//!   changes nothing; reads go on.
//! - **Placement.** Opening is refused when the file's directory (or the file) is on the same filesystem as one of
//!   the listed paths. If the guard cannot read a filesystem identity, it refuses (fail closed).
//! - **Status.** Free and total bytes, the reserve, the file and WAL sizes, the free pages inside the file
//!   (`reusable_bytes`, which new writes reuse first) and a state. No time estimate: the library does not know a
//!   write rate, so it reports none.
use crate::{invalid, Durability, Error, Result};
use std::io;
use std::path::{Path, PathBuf};

/// Options for `Store::open_with_options`. The default is the behaviour of `Store::open`: full durability and no
/// storage guard.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenOptions {
    pub durability: Durability,
    /// Free bytes that appends must leave on the file's filesystem (0 = no reserve).
    pub min_free_bytes: u64,
    /// The same as a percentage of the filesystem's size, in `[0, 100)` (0 = none). With both set, the larger
    /// reserve applies.
    pub min_free_percent: f64,
    /// Opening is refused when the file is on the same filesystem as any of these paths (for example `/` or the
    /// mount point of a device's internal flash).
    pub forbid_filesystem_of: Vec<PathBuf>,
    /// The format a new file is created in: 2 (default) or 1 (for readers that only know format 1). An existing
    /// file keeps its format; `Store::upgrade_format` changes it.
    pub file_format: i64,
}

impl Default for OpenOptions {
    fn default() -> Self {
        OpenOptions {
            durability: Durability::Full,
            min_free_bytes: 0,
            min_free_percent: 0.0,
            forbid_filesystem_of: Vec::new(),
            file_format: crate::FORMAT_VERSION,
        }
    }
}

/// Free (available to this process) and total bytes of a filesystem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Space {
    pub free: u64,
    pub total: u64,
}

/// Where the guard reads the free space; tests replace it to simulate a nearly full disk.
pub(crate) type SpaceProbe = fn(&Path) -> io::Result<Space>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Reserve {
    pub bytes: u64,
    pub percent: f64,
}

impl Reserve {
    pub fn is_set(&self) -> bool {
        self.bytes > 0 || self.percent > 0.0
    }

    /// The reserve in bytes on a filesystem of `total` bytes.
    pub fn of(&self, total: u64) -> u64 {
        let pct = (total as f64 * self.percent / 100.0).ceil();
        // pct < total <= u64::MAX, so the cast does not saturate in practice
        self.bytes.max(pct as u64)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageState {
    /// At least twice the reserve is free (always, when there is no reserve).
    Ok,
    /// Less than twice the reserve is free.
    Warning,
    /// Less than the reserve is free: every append is refused.
    Refusing,
}

impl StorageState {
    pub fn as_str(&self) -> &'static str {
        match self {
            StorageState::Ok => "ok",
            StorageState::Warning => "warning",
            StorageState::Refusing => "refusing",
        }
    }
}

/// `Store::storage_status`. An append can be refused in state `ok` or `warning` too, when its own estimate does
/// not fit above the reserve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageStatus {
    pub free_bytes: u64,
    pub total_bytes: u64,
    pub reserve_bytes: u64,
    pub file_bytes: u64,
    pub wal_bytes: u64,
    /// Free pages inside the file (left by deleted recordings), which new writes reuse before growing the file.
    pub reusable_bytes: u64,
    pub state: StorageState,
}

impl StorageStatus {
    pub(crate) fn new(
        space: Space,
        reserve_bytes: u64,
        file_bytes: u64,
        wal_bytes: u64,
        reusable_bytes: u64,
    ) -> Self {
        let state = if space.free < reserve_bytes {
            StorageState::Refusing
        } else if space.free < reserve_bytes.saturating_mul(2) {
            StorageState::Warning
        } else {
            StorageState::Ok
        };
        StorageStatus {
            free_bytes: space.free,
            total_bytes: space.total,
            reserve_bytes,
            file_bytes,
            wal_bytes,
            reusable_bytes,
            state,
        }
    }

    /// One JSON object; no time estimate, since no write rate is known.
    pub fn to_json(&self) -> String {
        format!(
            "{{\"free_bytes\":{},\"total_bytes\":{},\"reserve_bytes\":{},\"file_bytes\":{},\"wal_bytes\":{},\"reusable_bytes\":{},\"state\":\"{}\"}}",
            self.free_bytes,
            self.total_bytes,
            self.reserve_bytes,
            self.file_bytes,
            self.wal_bytes,
            self.reusable_bytes,
            self.state.as_str()
        )
    }
}

/// The bytes a commit of `payload` bytes needs: twice the payload (pages go to the WAL first and to the table at a
/// checkpoint) plus a margin of pages for b-tree splits and the recording row. The payload is an estimate of the
/// chunks, summaries and keys (8 bytes a sample plus overheads). Off-grid chunks never exceed it; grid chunks have
/// no hard cap, so the writer checks the reserve again before any chunk that turns out larger.
pub(crate) fn commit_estimate(payload: u64, page_size: u64) -> u64 {
    payload
        .saturating_mul(2)
        .saturating_add(page_size.saturating_mul(8))
}

/// The refusal of an append that would take the free space below the reserve.
pub(crate) fn check_reserve(space: Space, reserve: Reserve, need: u64) -> Result<()> {
    let r = reserve.of(space.total);
    if space.free < r.saturating_add(need) {
        return invalid(format!(
            "storage reserve reached: {} bytes free, reserve {r} bytes (this append needs about {need} bytes)",
            space.free
        ));
    }
    Ok(())
}

pub(crate) fn validate(path: &Path, o: &OpenOptions) -> Result<Reserve> {
    if !(o.min_free_percent.is_finite() && (0.0..100.0).contains(&o.min_free_percent)) {
        return invalid("min_free_percent must be in [0, 100)");
    }
    let reserve = Reserve {
        bytes: o.min_free_bytes,
        percent: o.min_free_percent,
    };
    if !reserve.is_set() && o.forbid_filesystem_of.is_empty() {
        return Ok(reserve);
    }
    let s = path.to_string_lossy();
    if s.is_empty() || s == ":memory:" || s.starts_with("file:") {
        return invalid("the storage guard needs a plain file path (not :memory: or a file: URI)");
    }
    if !cfg!(unix) {
        return invalid("the storage guard (min_free_bytes, min_free_percent, forbid_filesystem_of) is not supported on this platform");
    }
    check_placement(path, &o.forbid_filesystem_of)?;
    Ok(reserve)
}

#[cfg(unix)]
fn check_placement(db: &Path, forbidden: &[PathBuf]) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    if forbidden.is_empty() {
        return Ok(());
    }
    let dev = |p: &Path, what: &str| -> Result<u64> {
        std::fs::metadata(p).map(|m| m.dev()).map_err(|e| {
            Error::Io(format!(
                "cannot read the filesystem of {what} {p:?}: {e}; refusing to open (forbid_filesystem_of)"
            ))
        })
    };
    let dir = match db.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    // the WAL is created next to the file; the file itself may be a link to another filesystem
    let mut ours = vec![dev(dir, "the database directory")?];
    match std::fs::metadata(db) {
        Ok(_) => ours.push(dev(db, "the database file")?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(Error::Io(format!(
                "cannot read the filesystem of the database file {db:?}: {e}; refusing to open (forbid_filesystem_of)"
            )))
        }
    }
    for p in forbidden {
        if ours.contains(&dev(p, "the forbidden path")?) {
            return invalid(format!(
                "the database file {db:?} is on the same filesystem as {p:?}, which forbid_filesystem_of excludes"
            ));
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_placement(_db: &Path, forbidden: &[PathBuf]) -> Result<()> {
    if forbidden.is_empty() {
        return Ok(());
    }
    invalid("forbid_filesystem_of is not supported on this platform")
}

/// Free and total bytes of the filesystem holding `path`, from statvfs (`f_bavail`: what an unprivileged writer
/// may use).
#[cfg(unix)]
pub(crate) fn statvfs_space(path: &Path) -> io::Result<Space> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a NUL"))?;
    let mut st = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: `c` is NUL-terminated and `st` is writable for one statvfs.
    if unsafe { libc::statvfs(c.as_ptr(), st.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: statvfs returned 0 and filled the struct.
    let st = unsafe { st.assume_init() };
    // the field types differ between platforms (u32 on macOS, u64 on Linux)
    #[allow(clippy::unnecessary_cast)]
    let (frsize, bavail, blocks) = (st.f_frsize as u64, st.f_bavail as u64, st.f_blocks as u64);
    Ok(Space {
        free: bavail.saturating_mul(frsize),
        total: blocks.saturating_mul(frsize),
    })
}

#[cfg(not(unix))]
pub(crate) fn statvfs_space(_path: &Path) -> io::Result<Space> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "free space is not available on this platform",
    ))
}

#[cfg(all(test, not(unix)))]
mod tests {
    use crate::{OpenOptions, Store};

    #[test]
    fn guard_options_are_refused_off_unix() {
        let path =
            std::env::temp_dir().join(format!("morlet-sqlite-guard-{}.morlet", std::process::id()));
        let e = Store::open_with_options(
            &path,
            &OpenOptions {
                min_free_bytes: 1,
                ..OpenOptions::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("not supported on this platform"), "{e}");
    }
}
