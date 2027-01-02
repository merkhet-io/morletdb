//! MorletDB's embedded edition (#351): lossless waveform recordings in one SQLite file.
//!
//! Experimental. The chunks are `morlet_core::rawcodec` encodings with `IntervalStats` summaries, exactly as
//! pg_morlet stores them, so a chunk moves between the editions bit for bit. Interval statistics merge the same
//! pieces in the same order as pg_morlet's aggregate (exact sums), so they are the same bit for bit.
//!
//! File format 1 (`PRAGMA user_version`, `PRAGMA application_id` = `MRLT`), specified in docs/file-format.md:
//!
//! - `morlet_meta(key, value)`: `format`, `format_version`, `created_by`.
//! - `recordings(recording_id, sample_rate_hz, channel, unit, sample_quantum, metadata, end_sample)`, as pg_morlet's
//!   recording rows (the start time is in the metadata as `start` and `start_ns`, as the Python SDK writes it).
//! - `chunks(recording_id, start_sample, sample_count, encoded, summary)`, contiguous from 0 per recording; the
//!   summary may be NULL (files from other writers), and statistics then decode the chunk, with the same result.
//!
//! Every other tool can read the tables; only the samples need this library (or pg_morlet) to decode.
use morlet_core::exactstats::ExactStats;
use morlet_core::intervalstats::IntervalStats;
use morlet_core::{rawcodec, MAX_SAMPLES};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use std::fmt;
use std::path::{Path, PathBuf};

/// The format new files are created in. Format 1 files are read and written as they are (docs/file-format.md).
pub const FORMAT_VERSION: i64 = 2;
/// `PRAGMA application_id`: "MRLT".
pub const APPLICATION_ID: i64 = 0x4d52_4c54;
/// The largest interval `read` returns in one call (as pg_morlet's interval reads, 2^24 samples).
pub const MAX_READ: i64 = 1 << 24;

const SCHEMA: &str = "
CREATE TABLE morlet_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE recordings(
  recording_id TEXT PRIMARY KEY,
  sample_rate_hz REAL NOT NULL CHECK(sample_rate_hz > 0 AND sample_rate_hz < 9e999),
  channel TEXT NOT NULL CHECK(channel <> ''),
  unit TEXT NOT NULL,
  sample_quantum REAL NOT NULL DEFAULT 1 CHECK(sample_quantum > 0 AND sample_quantum < 9e999),
  metadata TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(metadata)),
  end_sample INTEGER NOT NULL DEFAULT 0 CHECK(end_sample >= 0)
) WITHOUT ROWID;
CREATE TABLE chunks(
  recording_id TEXT NOT NULL REFERENCES recordings(recording_id),
  start_sample INTEGER NOT NULL CHECK(start_sample >= 0),
  sample_count INTEGER NOT NULL CHECK(sample_count BETWEEN 1 AND 32768),
  encoded BLOB NOT NULL,
  summary BLOB,
  PRIMARY KEY(recording_id, start_sample)
) WITHOUT ROWID;
";

/// The tables format 2 adds (docs/file-format.md): the declarative retention policy, pins and the deletion log.
const SCHEMA_2: &str = "
CREATE TABLE retention_policies(
  version INTEGER PRIMARY KEY CHECK(version >= 1),
  document TEXT NOT NULL CHECK(json_valid(document)),
  set_at_ns INTEGER NOT NULL,
  set_by TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE pins(
  recording_id TEXT PRIMARY KEY REFERENCES recordings(recording_id),
  reason TEXT NOT NULL,
  pinned_at_ns INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE retention_log(
  run_id INTEGER NOT NULL CHECK(run_id >= 1),
  run_ns INTEGER NOT NULL,
  policy_version INTEGER NOT NULL,
  recording_id TEXT NOT NULL,
  rule TEXT NOT NULL,
  reason TEXT NOT NULL CHECK(reason IN ('age','count','bytes')),
  samples INTEGER NOT NULL CHECK(samples >= 0),
  bytes INTEGER NOT NULL CHECK(bytes >= 0),
  recording TEXT NOT NULL CHECK(json_valid(recording)),
  PRIMARY KEY(run_id, recording_id)
) WITHOUT ROWID;
";

#[derive(Debug)]
pub enum Error {
    Sqlite(rusqlite::Error),
    Invalid(String),
    /// The storage guard could not read the filesystem (free space, a size or a filesystem identity); the
    /// operation was refused (fail closed). Not a problem of the arguments.
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Sqlite(e) => write!(f, "sqlite: {e}"),
            Error::Invalid(m) => f.write_str(m),
            Error::Io(m) => write!(f, "storage I/O error: {m}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Sqlite(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub mod captures;
#[cfg(all(test, unix))]
mod captures_tests;
mod checkpoint;
#[cfg(test)]
mod checkpoint_tests;
pub mod ffi;
mod guard;
#[cfg(all(test, unix))]
mod guard_tests;
pub mod retention;
#[cfg(all(test, unix))]
mod retention_tests;

pub use captures::CaptureAppend;
pub use guard::{OpenOptions, StorageState, StorageStatus};

/// Decodes one stored chunk. File format 1 holds chunk format versions 2 and 3 only (docs/file-format.md), so a
/// chunk of a later version (version 5, Grizzbit 2.1 under study B6) is refused although the codec could decode
/// it: this library writes Grizzbit 1 (`rawcodec::encode`) into format-1 files, and a format-1 reader never has
/// to meet a later version.
fn decode_chunk(enc: &[u8]) -> Result<Vec<f64>> {
    if let Some(&v) = enc.first().filter(|&&v| v > rawcodec::FORMAT_VERSION) {
        return invalid(format!(
            "chunk format version {v} is not allowed in file formats 1 and 2"
        ));
    }
    rawcodec::decode(enc).map_err(|e| Error::Invalid(e.to_string()))
}

fn invalid<T>(m: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(m.into()))
}

/// Durability of a committed append. `Full` (default): the commit returns after the file is synced, so an
/// acknowledged append survives a power loss. `Normal`: WAL mode may lose the newest commits on power loss, never
/// older ones, and the file stays consistent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Durability {
    Full,
    Normal,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub recording_id: String,
    pub sample_rate_hz: f64,
    pub channel: String,
    pub unit: String,
    pub sample_quantum: f64,
    pub metadata: String,
    pub end_sample: i64,
}

#[derive(Debug)]
pub struct Store {
    // Dropped before `conn` (fields drop in order), so the append connection is the last one and its close
    // still checkpoints the WAL into the file.
    checkpointer: Option<checkpoint::Checkpointer>,
    conn: Connection,
    reserve: guard::Reserve,
    space: guard::SpaceProbe,
    format: i64,
    /// The last retention report given out through the C interface.
    pub(crate) last_report: String,
}

impl Store {
    /// Opens (or creates) a MorletDB file.
    pub fn open(path: impl AsRef<Path>) -> Result<Store> {
        Self::open_with(path, Durability::Full)
    }

    pub fn open_with(path: impl AsRef<Path>, durability: Durability) -> Result<Store> {
        Self::open_with_options(
            path,
            &OpenOptions {
                durability,
                ..OpenOptions::default()
            },
        )
    }

    /// Opens (or creates) a MorletDB file with the storage guard (#689): a free-space reserve that appends may
    /// not use, and filesystems the file must not be on (checked before the file is opened or created).
    pub fn open_with_options(path: impl AsRef<Path>, options: &OpenOptions) -> Result<Store> {
        let path = path.as_ref();
        if !(1..=FORMAT_VERSION).contains(&options.file_format) {
            return invalid(format!("file_format must be 1 or {FORMAT_VERSION}"));
        }
        let reserve = guard::validate(path, options)?;
        let durability = options.durability;
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(10))?;
        let pages: i64 = conn.pragma_query_value(None, "page_count", |r| r.get(0))?;
        if pages == 0 && options.file_format >= 2 {
            // a new file: before WAL mode and the first table, so that freed pages can go back to the filesystem
            // (PRAGMA incremental_vacuum after retention deletes)
            conn.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
        }
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(
            None,
            "synchronous",
            match durability {
                Durability::Full => "FULL",
                Durability::Normal => "NORMAL",
            },
        )?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let mut store = Store {
            checkpointer: None,
            conn,
            reserve,
            space: guard::statvfs_space,
            format: options.file_format,
            last_report: String::new(),
        };
        store.format = store.init(options.file_format)?;
        store.start_checkpointer(path, checkpoint::WAL_BYTES)?;
        Ok(store)
    }

    /// WAL checkpoints off the append path (#705): a thread with its own connection checkpoints once the WAL
    /// passes `wal_bytes`; the append connection's automatic checkpoint becomes a 256 MiB safety net, and the WAL
    /// is truncated when it restarts so that its size shows what is waiting. Without a file to share, SQLite's
    /// own automatic checkpoint stays as it was.
    fn start_checkpointer(&mut self, path: &Path, wal_bytes: u64) -> Result<()> {
        let limits = checkpoint::Limits::for_file(&self.conn, wal_bytes)?;
        self.checkpointer = checkpoint::Checkpointer::start(path, limits);
        if self.checkpointer.is_some() {
            self.conn
                .pragma_update(None, "wal_autocheckpoint", limits.auto_pages)?;
            self.conn.pragma_update(None, "journal_size_limit", 0)?;
        }
        Ok(())
    }

    /// Creates a new file in `create_format`, or checks an existing one; returns the file's format.
    fn init(&self, create_format: i64) -> Result<i64> {
        let app: i64 = self
            .conn
            .pragma_query_value(None, "application_id", |r| r.get(0))?;
        let version: i64 = self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))?;
        let tables: i64 = self.conn.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE type='table'",
            [],
            |r| r.get(0),
        )?;
        if app == 0 && tables == 0 {
            let tx = self.conn.unchecked_transaction()?;
            tx.execute_batch(SCHEMA)?;
            if create_format >= 2 {
                tx.execute_batch(SCHEMA_2)?;
                tx.execute_batch(captures::SCHEMA)?;
            }
            tx.execute(
                "INSERT INTO morlet_meta VALUES ('format','morletdb-sqlite'),('format_version',?1),('created_by',?2)",
                params![create_format.to_string(), format!("morlet-sqlite {}", env!("CARGO_PKG_VERSION"))],
            )?;
            tx.pragma_update(None, "application_id", APPLICATION_ID)?;
            tx.pragma_update(None, "user_version", create_format)?;
            tx.commit()?;
            return Ok(create_format);
        }
        if app != APPLICATION_ID {
            return invalid("not a MorletDB file (application_id differs)");
        }
        if !(1..=FORMAT_VERSION).contains(&version) {
            return invalid(format!(
                "MorletDB file format {version}; this library reads formats 1 to {FORMAT_VERSION}"
            ));
        }
        if version == 2 {
            // format-2 files written before the capture tables were added (development builds only, format 2 was
            // not released without them) get them now
            let has: i64 = self.conn.query_row(
                "SELECT count(*) FROM sqlite_schema WHERE type='table' AND name='captures'",
                [],
                |r| r.get(0),
            )?;
            if has == 0 {
                let tx = self.conn.unchecked_transaction()?;
                tx.execute_batch(captures::SCHEMA)?;
                tx.commit()?;
            }
        }
        Ok(version)
    }

    /// The file's format (1 or 2).
    pub fn format_version(&self) -> i64 {
        self.format
    }

    /// Upgrades a format-1 file to format 2 (adds the retention and capture tables); a format-2 file is left as it is. Returns
    /// true if the file changed. Format-1 readers cannot open the file afterwards.
    pub fn upgrade_format(&mut self) -> Result<bool> {
        if self.format >= 2 {
            return Ok(false);
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version == 1 {
            tx.execute_batch(SCHEMA_2)?;
            tx.execute_batch(captures::SCHEMA)?;
            tx.execute(
                "UPDATE morlet_meta SET value='2' WHERE key='format_version'",
                [],
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO morlet_meta VALUES ('upgraded_by', ?1)",
                [format!("morlet-sqlite {}", env!("CARGO_PKG_VERSION"))],
            )?;
            tx.pragma_update(None, "user_version", 2)?;
        }
        tx.commit()?;
        self.format = 2;
        Ok(version == 1)
    }

    fn need_format_2(&self, what: &str) -> Result<()> {
        if self.format < 2 {
            return invalid(format!(
                "{what} needs file format 2; this file is format 1 (upgrade it with upgrade_format)"
            ));
        }
        Ok(())
    }

    /// Stores a new version of the retention policy (a `morlet-retention/1` document, see `retention`) and returns
    /// its version. The document is checked first; a policy with `"rules": []` deletes nothing.
    pub fn set_retention_policy(
        &mut self,
        document: &str,
        set_by: &str,
        now_ns: i64,
    ) -> Result<i64> {
        self.need_format_2("a retention policy")?;
        retention::parse(document, 0)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.query_row(
            "SELECT coalesce(max(version), 0) + 1 FROM retention_policies",
            [],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT INTO retention_policies(version, document, set_at_ns, set_by) VALUES (?1, ?2, ?3, ?4)",
            params![version, document, now_ns, set_by],
        )?;
        tx.commit()?;
        Ok(version)
    }

    /// The current policy (version and document), if any.
    pub fn retention_policy(&self) -> Result<Option<(i64, String)>> {
        if self.format < 2 {
            return Ok(None);
        }
        retention::current(&self.conn)
    }

    fn policy(&self) -> Result<Option<retention::Policy>> {
        match self.retention_policy()? {
            Some((v, doc)) => Ok(Some(retention::parse(&doc, v)?)),
            None => Ok(None),
        }
    }

    /// Protects a recording from every retention rule until it is unpinned.
    pub fn pin(&mut self, recording_id: &str, reason: &str, now_ns: i64) -> Result<()> {
        self.need_format_2("pinning")?;
        if self.recording(recording_id)?.is_none() {
            return invalid(format!("no recording {recording_id:?}"));
        }
        self.conn.execute(
            "INSERT INTO pins(recording_id, reason, pinned_at_ns) VALUES (?1, ?2, ?3)
             ON CONFLICT(recording_id) DO UPDATE SET reason=excluded.reason",
            params![recording_id, reason, now_ns],
        )?;
        Ok(())
    }

    /// Removes a pin; returns whether there was one.
    pub fn unpin(&mut self, recording_id: &str) -> Result<bool> {
        self.need_format_2("pinning")?;
        Ok(self
            .conn
            .execute("DELETE FROM pins WHERE recording_id = ?1", [recording_id])?
            > 0)
    }

    /// What the current policy would delete at `now_ns`, without deleting anything (JSON). Without a policy the
    /// plan is empty.
    pub fn plan_retention(&self, now_ns: i64) -> Result<String> {
        self.need_format_2("retention")?;
        match self.policy()? {
            Some(p) => Ok(retention::plan(&self.conn, &p, now_ns)?.to_json(false)),
            None => Ok(retention::empty_report(now_ns, false)),
        }
    }

    /// Applies the current policy at `now_ns`: deletes the planned recordings and logs each one, in one
    /// transaction, then returns freed pages to the filesystem where the file allows it. Returns the plan (JSON).
    pub fn apply_retention(&mut self, now_ns: i64) -> Result<String> {
        self.apply_retention_in(now_ns)
    }

    fn apply_retention_in(&self, now_ns: i64) -> Result<String> {
        self.need_format_2("retention")?;
        let Some(policy) = self.policy()? else {
            return Ok(retention::empty_report(now_ns, true));
        };
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let plan = retention::plan(&tx, &policy, now_ns)?;
        retention::apply(&tx, &plan)?;
        tx.commit()?;
        if !plan.deletions.is_empty() {
            let auto: i64 = self
                .conn
                .pragma_query_value(None, "auto_vacuum", |r| r.get(0))?;
            if auto == 2 {
                // each step frees pages; the statement must run to its end
                let mut st = self.conn.prepare("PRAGMA incremental_vacuum")?;
                let mut rows = st.query([])?;
                while rows.next()?.is_some() {}
            }
            // in WAL mode the file shrinks, and the WAL is reset, only at a checkpoint; best effort (a reader may
            // hold it back, and the space then comes back at a later checkpoint)
            let _ = self
                .conn
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        }
        Ok(plan.to_json(true))
    }

    /// With a policy that applies `when_reserve_reached`: if a write of about `payload` bytes would be refused by
    /// the storage guard, apply the policy first (at the current time). The write is checked again afterwards.
    fn make_room(&self, payload: u64) -> Result<()> {
        let Some(g) = self.guard()? else {
            return Ok(());
        };
        if self.format < 2 {
            return Ok(());
        }
        match check_space(&self.conn, &g, payload) {
            Ok(()) => return Ok(()),
            Err(Error::Invalid(m)) if m.starts_with("storage reserve reached") => {}
            Err(e) => return Err(e), // the free space cannot be read: never delete on a guess
        }
        if self
            .policy()?
            .is_some_and(|p| p.apply == retention::Apply::WhenReserveReached)
        {
            self.apply_retention_in(now_ns())?;
        }
        Ok(())
    }

    // --- triggered captures (#688, file format 2) -------------------------------------------------------------

    /// Creates a capture series (`kind` is `triggered` or `trend`; `provenance` a JSON object). Returns false for
    /// an identical existing series; a series with the same ID and different attributes is refused.
    pub fn create_capture_series(
        &mut self,
        series_id: &str,
        machine: &str,
        kind: &str,
        provenance_json: &str,
        now_ns: i64,
    ) -> Result<bool> {
        self.need_format_2("captures")?;
        if series_id.is_empty() {
            return invalid("series_id must not be empty");
        }
        if !matches!(kind, "triggered" | "trend") {
            return invalid("kind must be triggered or trend");
        }
        let prov: serde_json::Value = serde_json::from_str(provenance_json)
            .map_err(|e| Error::Invalid(format!("provenance: {e}")))?;
        if !prov.is_object() {
            return invalid("provenance must be a JSON object");
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let have: Option<(String, String, String)> = tx
            .query_row(
                "SELECT machine, kind, provenance FROM capture_series WHERE series_id=?1",
                [series_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        if let Some((m, k, p)) = have {
            let same = m == machine
                && k == kind
                && serde_json::from_str::<serde_json::Value>(&p).ok() == Some(prov);
            if same {
                return Ok(false);
            }
            return invalid(format!(
                "capture series {series_id} already exists with different attributes"
            ));
        }
        tx.execute(
            "INSERT INTO capture_series(series_id, machine, kind, provenance, created_at_ns) VALUES (?1,?2,?3,?4,?5)",
            params![series_id, machine, kind, prov.to_string(), now_ns],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Appends one capture atomically (docs/triggered-captures.md): the setup if new, the acquisition, one
    /// recording per role with its samples, and the capture row. Returns true when written, false for an identical
    /// retry (every attribute and every sample bit for bit); a conflicting retry is refused, and a refused or
    /// interrupted append leaves nothing. `received_at_ns` is recorded with the capture.
    pub fn append_capture(&mut self, c: &CaptureAppend, received_at_ns: i64) -> Result<bool> {
        self.need_format_2("captures")?;
        let p = captures::prepare(c)?;
        let settle = |conn: &Connection| -> Result<Option<bool>> {
            match captures::existing(conn, c)? {
                None => Ok(None),
                Some(e) if captures::is_identical(conn, &e, c, &p)? => Ok(Some(false)),
                Some(_) => invalid(format!(
                    "capture {} of series {} already exists with different attributes or samples",
                    c.seq
                        .map_or(format!("at {}", c.trigger_utc_ns), |s| s.to_string()),
                    c.series_id
                )),
            }
        };
        // the series' machine; a missing or trend series is refused before anything can make room
        let series = |conn: &Connection| -> Result<String> {
            let (machine, kind): (String, String) = conn
                .query_row(
                    "SELECT machine, kind FROM capture_series WHERE series_id=?1",
                    [c.series_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
                .ok_or_else(|| {
                    Error::Invalid(format!("capture series {} does not exist", c.series_id))
                })?;
            if kind != "triggered" {
                return invalid(format!(
                    "capture series {} is a {kind} series; append_capture takes triggered captures only",
                    c.series_id
                ));
            }
            Ok(machine)
        };
        if let Some(r) = settle(&self.conn)? {
            return Ok(r); // a retry never makes room
        }
        series(&self.conn)?;
        let lengths: Vec<Vec<usize>> = p
            .roles
            .iter()
            .map(|r| chunk_lengths(c.roles[r.index].1.len(), captures::CHUNK))
            .collect::<Result<_>>()?;
        let rows: Vec<NewRecording> = p
            .roles
            .iter()
            .map(|r| NewRecording {
                recording_id: &r.recording_id,
                sample_rate_hz: r.rate_hz,
                channel: &r.channel,
                unit: &r.unit,
                sample_quantum: r.quantum,
                metadata_json: &r.metadata,
            })
            .collect();
        for row in &rows {
            row.validate()?;
        }
        let payload: u64 = rows
            .iter()
            .zip(&lengths)
            .map(|(row, l)| row.payload() + chunks_bound(row.recording_id, l) + 256)
            .sum::<u64>()
            + (p.metadata.len() + p.setup.canonical.len() + 512) as u64;
        self.make_room(payload)?;
        let guard = self.guard()?;
        if let Some(g) = &guard {
            check_space(&self.conn, g, payload)?;
        }
        self.before_append();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(r) = settle(&tx)? {
            return Ok(r);
        }
        let machine = series(&tx)?;
        tx.execute(
            "INSERT OR IGNORE INTO capture_setups(fingerprint, setup) VALUES (?1, ?2)",
            params![p.setup.fingerprint, p.setup.canonical],
        )?;
        tx.execute(
            "INSERT INTO acquisitions(acquisition_id, machine, origin_utc_ns, metadata) VALUES (?1,?2,?3,?4)",
            params![p.acquisition_id, machine, p.origin_utc_ns, p.metadata],
        )
        .map_err(|e| match e {
            rusqlite::Error::SqliteFailure(f, _)
                if f.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                Error::Invalid(format!(
                    "acquisition {} exists without its capture row",
                    p.acquisition_id
                ))
            }
            e => Error::Sqlite(e),
        })?;
        for (r, row) in p.roles.iter().zip(&rows) {
            row.insert(&tx)?;
            tx.execute(
                "INSERT INTO acquisition_members(acquisition_id, role, recording_id, offset_ns, offset_uncertainty_ns,
                                                 clock_source) VALUES (?1,?2,?3,?4,?5,?6)",
                params![p.acquisition_id, r.role, r.recording_id, r.offset_ns, r.offset_uncertainty_ns, c.clock_source],
            )?;
        }
        let mut written = 0u64;
        for ((r, row), l) in p.roles.iter().zip(&rows).zip(&lengths) {
            let samples = c.roles[r.index].1;
            if !samples.is_empty() {
                write_chunks(
                    &tx,
                    guard.as_ref(),
                    &r.recording_id,
                    0,
                    samples,
                    l,
                    r.quantum,
                    written + row.payload(),
                )?;
            }
            written += row.payload() + chunks_bound(&r.recording_id, l);
        }
        tx.execute(
            "INSERT INTO captures(acquisition_id, series_id, epoch, seq, fingerprint, trigger_utc_ns,
                                  trigger_uncertainty_ns, clock_source, trigger_sample, reference_role, complete,
                                  received_at_ns) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![
                p.acquisition_id,
                c.series_id,
                c.epoch,
                c.seq,
                p.setup.fingerprint,
                c.trigger_utc_ns,
                c.trigger_uncertainty_ns,
                c.clock_source,
                c.trigger_sample,
                c.roles[0].0,
                c.complete,
                received_at_ns
            ],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// The captures of a series with trigger times in `[t_from, t_to)` (ns), in series order, with the gap before
    /// each (`none`, `missed` with `missed_before`, `unknown`, or null for the series' first capture), as a JSON
    /// array. Optionally only one setup (`fingerprint`) or complete captures; at most `limit` (1..100000).
    pub fn list_captures(
        &self,
        series_id: &str,
        t_from: i64,
        t_to: i64,
        fingerprint: Option<&str>,
        only_complete: bool,
        limit: i64,
    ) -> Result<String> {
        self.need_format_2("captures")?;
        captures::list_json(
            &self.conn,
            series_id,
            t_from,
            t_to,
            fingerprint,
            only_complete,
            limit,
        )
    }

    /// Missed ranges (a jump in `seq` within an epoch) and unknown spans (epoch change, no sequence number, a
    /// sequence that does not increase) of a series in `[t_from, t_to)`, as a JSON array.
    pub fn capture_gaps(&self, series_id: &str, t_from: i64, t_to: i64) -> Result<String> {
        self.need_format_2("captures")?;
        captures::gaps_json(&self.conn, series_id, t_from, t_to)
    }

    /// Per role and indicator (rms, peak, crest factor, kurtosis), a capture against the `previous` (1..1000)
    /// latest complete captures of the same series and setup before it: rank, median, MAD, robust deviation and
    /// status, as a JSON array (the server's `morlet_compare_capture` without bands).
    pub fn compare_capture(&self, acquisition_id: &str, previous: i64) -> Result<String> {
        self.need_format_2("captures")?;
        captures::compare_json(&self.conn, acquisition_id, previous)
    }

    /// The underlying connection, for queries over the tables (read-only use is advised).
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    pub fn create_recording(
        &self,
        recording_id: &str,
        sample_rate_hz: f64,
        channel: &str,
        unit: &str,
        sample_quantum: f64,
        metadata_json: &str,
    ) -> Result<()> {
        let rec = NewRecording {
            recording_id,
            sample_rate_hz,
            channel,
            unit,
            sample_quantum,
            metadata_json,
        };
        rec.validate()?;
        if self.recording(recording_id)?.is_none() {
            // only a write that will happen may make room (an existing ID is refused below)
            self.make_room(rec.payload())?;
        }
        if let Some(g) = self.guard()? {
            check_space(&self.conn, &g, rec.payload())?;
        }
        rec.insert(&self.conn)
    }

    /// Creates a recording and appends its first samples (chunks of `chunk_size`) in one transaction: if the
    /// append is refused (by the storage guard or otherwise), the recording is not created either. With no
    /// samples, only the recording is created. Returns the new end.
    #[allow(clippy::too_many_arguments)]
    pub fn create_recording_and_append(
        &mut self,
        recording_id: &str,
        sample_rate_hz: f64,
        channel: &str,
        unit: &str,
        sample_quantum: f64,
        metadata_json: &str,
        samples: &[f64],
        chunk_size: usize,
    ) -> Result<i64> {
        let rec = NewRecording {
            recording_id,
            sample_rate_hz,
            channel,
            unit,
            sample_quantum,
            metadata_json,
        };
        rec.validate()?;
        let lengths = chunk_lengths(samples.len(), chunk_size)?;
        if !samples.is_empty() {
            check_layout(samples, &lengths)?;
        }
        // the reserve is checked for the row and an estimate of the chunks before the transaction
        if self.recording(recording_id)?.is_none() {
            self.make_room(rec.payload() + chunks_bound(recording_id, &lengths))?;
        }
        let guard = self.guard()?;
        if let Some(g) = &guard {
            check_space(
                &self.conn,
                g,
                rec.payload() + chunks_bound(recording_id, &lengths),
            )?;
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        rec.insert(&tx)?;
        let end = write_chunks(
            &tx,
            guard.as_ref(),
            recording_id,
            0,
            samples,
            &lengths,
            sample_quantum,
            rec.payload(),
        )?;
        tx.commit()?;
        Ok(end)
    }

    pub fn recording(&self, recording_id: &str) -> Result<Option<Recording>> {
        Ok(self
            .conn
            .query_row(
                "SELECT recording_id,sample_rate_hz,channel,unit,sample_quantum,metadata,end_sample
                 FROM recordings WHERE recording_id=?1",
                [recording_id],
                |r| {
                    Ok(Recording {
                        recording_id: r.get(0)?,
                        sample_rate_hz: r.get(1)?,
                        channel: r.get(2)?,
                        unit: r.get(3)?,
                        sample_quantum: r.get(4)?,
                        metadata: r.get(5)?,
                        end_sample: r.get(6)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn recordings(&self) -> Result<Vec<Recording>> {
        let mut st = self
            .conn
            .prepare("SELECT recording_id FROM recordings ORDER BY recording_id")?;
        let ids: Vec<String> = st
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        ids.iter()
            .map(|id| Ok(self.recording(id)?.expect("listed")))
            .collect()
    }

    /// Appends samples at `start_sample`, which must be the recording's current end (an identical retry of the
    /// last append is a no-op). Chunks of `chunk_size` (1..32768) samples are encoded, decoded again and compared
    /// bit for bit, summarized, and committed in one transaction. Returns the new end.
    pub fn append(
        &mut self,
        recording_id: &str,
        start_sample: i64,
        samples: &[f64],
        chunk_size: usize,
    ) -> Result<i64> {
        let lengths = chunk_lengths(samples.len(), chunk_size)?;
        self.append_chunks(recording_id, start_sample, samples, &lengths)
    }

    /// As `append`, with the chunk boundaries given: `lengths` (each 1..32768) must add up to `samples.len()`.
    /// Used to reproduce another store's chunk layout, so that the chunks are the same bytes.
    pub fn append_chunks(
        &mut self,
        recording_id: &str,
        start_sample: i64,
        samples: &[f64],
        lengths: &[usize],
    ) -> Result<i64> {
        check_layout(samples, lengths)?;
        // only an append at the recording's end writes: an identical retry (which replays stored samples) and a
        // refused append must never make room by deleting other recordings
        if self.recording(recording_id)?.map(|r| r.end_sample) == Some(start_sample) {
            check_capture_write(&self.conn, recording_id)?;
            self.make_room(chunks_bound(recording_id, lengths))?;
        }
        let guard = self.guard()?;
        self.before_append();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let end = append_in(
            &tx,
            guard.as_ref(),
            recording_id,
            start_sample,
            samples,
            lengths,
        )?;
        tx.commit()?;
        Ok(end)
    }

    /// Before an append's write transaction: finishes a background checkpoint that has nearly caught up (#705), so
    /// that this transaction starts the WAL over. Run before, not after, the commit, so that it never copies the
    /// append's own frames: only the at most 1 MiB of pages the background pass left, plus what was committed
    /// since.
    fn before_append(&self) {
        if let Some(ck) = &self.checkpointer {
            ck.finish_on_writer(&self.conn);
        }
    }

    /// The samples of `[a, b)`, bit for bit as appended.
    pub fn read(&self, recording_id: &str, a: i64, b: i64) -> Result<Vec<f64>> {
        read_in(&self.conn, recording_id, a, b)
    }

    /// `[count, min, max, mean, rms]` of `[a, b)`: whole chunks from their summaries, partial chunks decoded,
    /// merged exactly in start order, as pg_morlet's `morlet_interval_stats`.
    pub fn interval_stats(&self, recording_id: &str, a: i64, b: i64) -> Result<[f64; 5]> {
        check_interval(&self.conn, recording_id, a, b, i64::MAX)?;
        let mut st = self.conn.prepare_cached(
            "SELECT start_sample,sample_count,CASE WHEN summary IS NULL OR start_sample<?2 OR start_sample+sample_count>?3 THEN encoded END,
                    summary
             FROM chunks WHERE recording_id=?1 AND start_sample<?3 AND start_sample>?2-32768 AND start_sample+sample_count>?2
             ORDER BY start_sample",
        )?;
        let mut rows = st.query(params![recording_id, a, b])?;
        let mut total = ExactStats::default();
        let mut covered = 0i64;
        while let Some(r) = rows.next()? {
            let (start, count): (i64, i64) = (r.get(0)?, r.get(1)?);
            let (lo, hi) = (a.max(start), b.min(start + count));
            let summary: Option<Vec<u8>> = r.get(3)?;
            let piece = if let (true, Some(sm)) = (start >= a && start + count <= b, summary) {
                let s = IntervalStats::from_summary(&sm)
                    .ok_or_else(|| Error::Invalid("invalid chunk summary".into()))?;
                if s.count() != count as u64 {
                    return invalid("chunk summary does not match the chunk's sample count");
                }
                s
            } else {
                let enc: Vec<u8> = r.get(2)?;
                let samples = decode_chunk(&enc)?;
                if samples.len() != count as usize {
                    return invalid("encoded chunk does not match its sample count");
                }
                let mut s = IntervalStats::default();
                s.add(&samples[(lo - start) as usize..(hi - start) as usize]);
                s
            };
            let mut e = ExactStats::default();
            e.add_piece(&piece);
            total.merge(&e);
            covered += hi - lo;
        }
        if covered != b - a {
            return invalid("stored chunks do not cover the interval");
        }
        Ok(total.finish())
    }
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o + "\""
}

fn json_f64(x: f64) -> String {
    if x.is_finite() {
        format!("{x:?}")
    } else {
        "null".into()
    }
}

impl Recording {
    /// The recording as one JSON object (`metadata` as stored).
    pub fn to_json(&self) -> String {
        format!(
            "{{\"recording_id\":{},\"sample_rate_hz\":{},\"channel\":{},\"unit\":{},\"sample_quantum\":{},\"end_sample\":{},\"metadata\":{}}}",
            json_str(&self.recording_id),
            json_f64(self.sample_rate_hz),
            json_str(&self.channel),
            json_str(&self.unit),
            json_f64(self.sample_quantum),
            self.end_sample,
            self.metadata
        )
    }
}

impl Store {
    /// `{"format_version": .., "recordings": [..]}`.
    pub fn info_json(&self) -> Result<String> {
        let items: Vec<String> = self.recordings()?.iter().map(Recording::to_json).collect();
        Ok(format!(
            "{{\"format_version\":{},\"recordings\":[{}]}}",
            self.format,
            items.join(",")
        ))
    }

    /// One recording as JSON: the same object as its element of `info_json`'s `recordings`, found with one
    /// indexed lookup whatever the number of recordings in the file (#716). An unknown id is
    /// `Invalid("no recording ..")`, as for the other per-recording calls.
    pub fn recording_json(&self, recording_id: &str) -> Result<String> {
        match self.recording(recording_id)? {
            Some(r) => Ok(r.to_json()),
            None => invalid(format!("no recording {recording_id:?}")),
        }
    }
}

impl Store {
    /// The file's path as SQLite opened it (absolute), or an error for an in-memory database.
    fn file_path(&self) -> Result<PathBuf> {
        match self.conn.path() {
            Some(p) if !p.is_empty() => Ok(PathBuf::from(p)),
            _ => invalid("the storage guard needs a database file, not an in-memory database"),
        }
    }

    fn guard(&self) -> Result<Option<Guard>> {
        if !self.reserve.is_set() {
            return Ok(None);
        }
        Ok(Some(Guard {
            reserve: self.reserve,
            probe: self.space,
            path: self.file_path()?,
        }))
    }

    /// The storage guard's view of the file's filesystem (#689): free and total bytes, the reserve, the file and
    /// WAL sizes and the state. Cheap enough to poll (one statvfs and two stat calls).
    pub fn storage_status(&self) -> Result<StorageStatus> {
        let path = self.file_path()?;
        let space = free_space(self.space, &path)?;
        let size = |p: &Path| match std::fs::metadata(p) {
            Ok(m) => Ok(m.len()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
            Err(e) => Err(Error::Io(format!("cannot read the size of {p:?}: {e}"))),
        };
        let mut wal = path.clone().into_os_string();
        wal.push("-wal");
        Ok(StorageStatus::new(
            space,
            self.reserve.of(space.total),
            size(&path)?,
            size(Path::new(&wal))?,
            reusable_bytes(&self.conn)?,
        ))
    }

    /// `Store::storage_status` as one JSON object.
    pub fn storage_status_json(&self) -> Result<String> {
        Ok(self.storage_status()?.to_json())
    }
}

/// The storage guard's check before a write of about `payload` bytes (#689). Free pages inside the file (left by
/// deleted recordings) count towards the table half of the estimate, since new pages reuse them first; the WAL
/// half always needs filesystem space.
fn check_space(conn: &Connection, g: &Guard, payload: u64) -> Result<()> {
    let page_size: i64 = conn.pragma_query_value(None, "page_size", |r| r.get(0))?;
    let need = guard::commit_estimate(payload, page_size.max(512) as u64);
    let mut space = free_space(g.probe, &g.path)?;
    space.free = space
        .free
        .saturating_add(reusable_bytes(conn)?.min(payload));
    guard::check_reserve(space, g.reserve, need)
}

/// Bytes of the free pages inside the file.
fn reusable_bytes(conn: &Connection) -> Result<u64> {
    let free: i64 = conn.pragma_query_value(None, "freelist_count", |r| r.get(0))?;
    let page: i64 = conn.pragma_query_value(None, "page_size", |r| r.get(0))?;
    Ok((free.max(0) as u64).saturating_mul(page.max(0) as u64))
}

/// Now, in nanoseconds since the Unix epoch.
pub fn now_ns() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

fn free_space(probe: guard::SpaceProbe, path: &Path) -> Result<guard::Space> {
    probe(path).map_err(|e| {
        Error::Io(format!(
            "cannot read the free space of the filesystem of {path:?}: {e}"
        ))
    })
}

/// A recording row to insert, checked before anything is written.
struct NewRecording<'a> {
    recording_id: &'a str,
    sample_rate_hz: f64,
    channel: &'a str,
    unit: &'a str,
    sample_quantum: f64,
    metadata_json: &'a str,
}

impl NewRecording<'_> {
    fn validate(&self) -> Result<()> {
        if self.recording_id.is_empty() || self.channel.is_empty() {
            return invalid("recording_id and channel must not be empty");
        }
        if !(self.sample_rate_hz > 0.0 && self.sample_rate_hz.is_finite()) {
            return invalid("sample_rate_hz must be positive and finite");
        }
        if !(self.sample_quantum > 0.0 && self.sample_quantum.is_finite()) {
            return invalid("sample_quantum must be positive and finite");
        }
        Ok(())
    }

    /// The bytes of the row, for the storage guard's estimate.
    fn payload(&self) -> u64 {
        (self.recording_id.len()
            + self.channel.len()
            + self.unit.len()
            + self.metadata_json.len()
            + 64) as u64
    }

    fn insert(&self, conn: &Connection) -> Result<()> {
        let rid = self.recording_id;
        conn.execute(
            "INSERT INTO recordings(recording_id,sample_rate_hz,channel,unit,sample_quantum,metadata)
             VALUES (?1,?2,?3,?4,?5,json(?6))",
            params![
                rid,
                self.sample_rate_hz,
                self.channel,
                self.unit,
                self.sample_quantum,
                self.metadata_json
            ],
        )
        .map_err(|e| match e {
            rusqlite::Error::SqliteFailure(f, _)
                if f.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                Error::Invalid(format!(
                    "recording {rid:?} exists or its metadata is not JSON"
                ))
            }
            e => Error::Sqlite(e),
        })?;
        Ok(())
    }
}

fn chunk_lengths(n: usize, chunk_size: usize) -> Result<Vec<usize>> {
    if !(1..=MAX_SAMPLES).contains(&chunk_size) {
        return invalid("chunk_size must be 1..32768");
    }
    Ok((0..n)
        .step_by(chunk_size)
        .map(|i| chunk_size.min(n - i))
        .collect())
}

/// The storage guard of an open store: the reserve, where free space is read, and the file.
struct Guard {
    reserve: guard::Reserve,
    probe: guard::SpaceProbe,
    path: PathBuf,
}

fn check_layout(samples: &[f64], lengths: &[usize]) -> Result<()> {
    if samples.is_empty() {
        return invalid("no samples to append");
    }
    if lengths.iter().any(|l| !(1..=MAX_SAMPLES).contains(l))
        || lengths.iter().sum::<usize>() != samples.len()
    {
        return invalid("chunk lengths must be 1..32768 each and add up to the number of samples");
    }
    Ok(())
}

/// The bytes a chunk row of `len` samples takes at most, for the storage guard: its encoding (Grizzbit 1 keeps an
/// off-grid chunk at most plain float64, 8 bytes a sample, with a header of version, kind, length and checksum),
/// its summary and its key. Grid chunks have no such cap in the codec; `write_chunks` re-checks if one exceeds it.
fn chunk_bound(recording_id: &str, len: usize) -> u64 {
    (8 * len + CHUNK_HEADER_BOUND + SUMMARY_BOUND + recording_id.len() + 32) as u64
}

/// Version, kind, a length varint of up to 3 bytes (32,768 samples) and a 4-byte checksum, rounded up.
const CHUNK_HEADER_BOUND: usize = 16;
/// The bytes of an `IntervalStats` summary, rounded up.
const SUMMARY_BOUND: usize = 128;

fn chunks_bound(recording_id: &str, lengths: &[usize]) -> u64 {
    lengths.iter().map(|&l| chunk_bound(recording_id, l)).sum()
}

/// Encodes, verifies (bit for bit), summarizes and inserts the chunks one at a time from `start_sample`, then moves
/// the recording's end. The caller has checked the reserve for `extra` bytes plus `chunks_bound`; should a chunk
/// take more than its bound, the reserve is checked again for what is written plus the rest's bound, before the
/// chunk is written (a refusal then rolls back the whole transaction).
#[allow(clippy::too_many_arguments)]
fn write_chunks(
    tx: &Connection,
    guard: Option<&Guard>,
    recording_id: &str,
    start_sample: i64,
    samples: &[f64],
    lengths: &[usize],
    quantum: f64,
    extra: u64,
) -> Result<i64> {
    let mut offset = start_sample;
    let mut at = 0usize;
    let mut written = extra;
    let mut rest = chunks_bound(recording_id, lengths);
    {
        let mut ins = tx.prepare_cached(
            "INSERT INTO chunks(recording_id,start_sample,sample_count,encoded,summary) VALUES (?1,?2,?3,?4,?5)",
        )?;
        for &len in lengths {
            let chunk = &samples[at..at + len];
            at += len;
            let encoded =
                rawcodec::encode(chunk, quantum).map_err(|e| Error::Invalid(e.to_string()))?;
            let back = decode_chunk(&encoded)?;
            if back.len() != chunk.len()
                || back
                    .iter()
                    .zip(chunk)
                    .any(|(a, b)| a.to_bits() != b.to_bits())
            {
                return invalid("encoded chunk does not decode to its input samples");
            }
            let mut st = IntervalStats::default();
            st.add(chunk);
            let summary = st.to_summary();
            let bound = chunk_bound(recording_id, len);
            let size = (encoded.len() + summary.len() + recording_id.len() + 32) as u64;
            rest -= bound;
            if let Some(g) = guard.filter(|_| size > bound) {
                check_space(tx, g, written + size + rest)?;
            }
            written += size.max(bound);
            ins.execute(params![
                recording_id,
                offset,
                len as i64,
                encoded,
                summary.as_slice()
            ])?;
            offset += len as i64;
        }
    }
    tx.execute(
        "UPDATE recordings SET end_sample=?2 WHERE recording_id=?1",
        params![recording_id, offset],
    )?;
    Ok(offset)
}

/// Capture creation writes its members before the capture row exists. Thereafter members are immutable,
/// including incomplete buffers; only an identical replay (handled before this check) is allowed.
fn check_capture_write(conn: &Connection, recording_id: &str) -> Result<()> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version < 2 {
        return Ok(());
    }
    let captured: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM acquisition_members m JOIN captures c USING(acquisition_id)
         WHERE m.recording_id=?1)",
        [recording_id],
        |r| r.get(0),
    )?;
    if captured {
        return invalid("capture recordings cannot be extended; append a new capture instead");
    }
    Ok(())
}

/// Appends inside `tx` (see `Store::append_chunks`; the layout is checked there). An identical retry is settled
/// first; then the storage guard checks the reserve for an estimate of the chunks before anything is written,
/// and the chunks are encoded and written one at a time (memory stays one chunk).
fn append_in(
    tx: &Connection,
    guard: Option<&Guard>,
    recording_id: &str,
    start_sample: i64,
    samples: &[f64],
    lengths: &[usize],
) -> Result<i64> {
    let (end, quantum): (i64, f64) = tx
        .query_row(
            "SELECT end_sample,sample_quantum FROM recordings WHERE recording_id=?1",
            [recording_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| Error::Invalid(format!("no recording {recording_id:?}")))?;
    let new_end = start_sample
        .checked_add(samples.len() as i64)
        .ok_or_else(|| Error::Invalid("sample offset overflow".into()))?;
    if start_sample != end {
        if new_end <= end
            && start_sample >= 0
            && read_in(tx, recording_id, start_sample, new_end)?
                .iter()
                .zip(samples)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        {
            return Ok(end); // an identical retry of samples already stored
        }
        return invalid(format!(
            "append must start at the recording's end ({end}), not {start_sample}"
        ));
    }
    check_capture_write(tx, recording_id)?;
    if let Some(g) = guard {
        check_space(tx, g, chunks_bound(recording_id, lengths))?;
    }
    write_chunks(
        tx,
        guard,
        recording_id,
        start_sample,
        samples,
        lengths,
        quantum,
        0,
    )
}

fn check_interval(conn: &Connection, recording_id: &str, a: i64, b: i64, max: i64) -> Result<()> {
    let end: i64 = conn
        .query_row(
            "SELECT end_sample FROM recordings WHERE recording_id=?1",
            [recording_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| Error::Invalid(format!("no recording {recording_id:?}")))?;
    if a < 0 || b <= a {
        return invalid("the interval must be a nonempty [start, end) with start >= 0");
    }
    if b > end {
        return invalid("source interval exceeds recording length");
    }
    if b - a > max {
        return invalid(format!("an interval read returns at most {max} samples"));
    }
    Ok(())
}

fn read_in(conn: &Connection, recording_id: &str, a: i64, b: i64) -> Result<Vec<f64>> {
    check_interval(conn, recording_id, a, b, MAX_READ)?;
    let mut st = conn.prepare_cached(
        "SELECT start_sample,sample_count,encoded FROM chunks
         WHERE recording_id=?1 AND start_sample<?3 AND start_sample>?2-32768 AND start_sample+sample_count>?2
         ORDER BY start_sample",
    )?;
    let mut rows = st.query(params![recording_id, a, b])?;
    let mut out = Vec::with_capacity((b - a) as usize);
    while let Some(r) = rows.next()? {
        let (start, count): (i64, i64) = (r.get(0)?, r.get(1)?);
        let enc = r.get_ref(2)?.as_blob().map_err(rusqlite::Error::from)?;
        let samples = decode_chunk(enc)?;
        if samples.len() != count as usize {
            return invalid("encoded chunk does not match its sample count");
        }
        if start - a != out.len() as i64 && !(out.is_empty() && start < a) {
            return invalid("stored chunks do not cover the interval");
        }
        let (lo, hi) = (a.max(start), b.min(start + count));
        out.extend_from_slice(&samples[(lo - start) as usize..(hi - start) as usize]);
    }
    if out.len() as i64 != b - a {
        return invalid("stored chunks do not cover the interval");
    }
    Ok(out)
}

#[cfg(test)]
mod bound_tests {
    use super::*;

    fn lcg(s: &mut u64) -> u64 {
        *s = s
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        *s
    }

    /// The guard's per-chunk bound holds for adversarial inputs (the write loop re-checks if it ever did not).
    #[test]
    fn encoded_chunks_stay_within_the_guard_bound() {
        let mut seed = 1u64;
        let n = MAX_SAMPLES;
        let random_bits: Vec<f64> = (0..n)
            .map(|_| loop {
                let x = f64::from_bits(lcg(&mut seed));
                if x.is_finite() && x.abs() <= rawcodec::MAX_AMPLITUDE {
                    break x;
                }
            })
            .collect();
        let alternating: Vec<f64> = (0..n)
            .map(|i| if i % 2 == 0 { 1e9 } else { -1e9 })
            .collect();
        let alt_ulp: Vec<f64> = (0..n)
            .map(|i| {
                let x: f64 = if i % 2 == 0 { 1e9 } else { -1e9 };
                f64::from_bits(x.to_bits() - (i as u64 % 3))
            })
            .collect();
        // random signs of zero, mixed with a few values so the chunk is not constant
        let signed_zeros: Vec<f64> = (0..n)
            .map(|i| match (i % 7, lcg(&mut seed) % 2) {
                (0, _) => 1e9,
                (_, 0) => 0.0,
                _ => -0.0,
            })
            .collect();
        assert!(signed_zeros
            .iter()
            .any(|z| z.to_bits() == (-0.0f64).to_bits()));
        let subnormal: Vec<f64> = (0..n)
            .map(|_| f64::from_bits(lcg(&mut seed) >> 12))
            .collect();
        let grid_extremes: Vec<f64> = (0..n)
            .map(|_| ((lcg(&mut seed) >> 11) as f64 - 4.5e15) * 1e-7)
            .collect();
        let near_grid: Vec<f64> = (0..n)
            .map(|i| {
                let v = ((lcg(&mut seed) % 2_000_001) as f64 - 1e6) * 1e-3;
                f64::from_bits(v.to_bits() ^ (i as u64 % 4))
            })
            .collect();
        for (name, xs) in [
            ("random bits", &random_bits),
            ("alternating extremes", &alternating),
            ("alternating extremes off by ulps", &alt_ulp),
            ("signed zeros", &signed_zeros),
            ("subnormals", &subnormal),
            ("grid extremes", &grid_extremes),
            ("near grid", &near_grid),
        ] {
            for quantum in [1.0, 1e-3, 1e-7, 1e-12, 0.1] {
                for len in [1, 2, 3, 17, 4096, n] {
                    let chunk = &xs[..len];
                    let enc = rawcodec::encode(chunk, quantum).unwrap();
                    let bound = 8 * len + CHUNK_HEADER_BOUND;
                    assert!(
                        enc.len() <= bound,
                        "{name}, quantum {quantum}, {len} samples: {} > {bound}",
                        enc.len()
                    );
                }
            }
        }
        let mut st = IntervalStats::default();
        st.add(&random_bits);
        assert!(st.to_summary().len() <= SUMMARY_BOUND);
        // non-finite samples (NaN payloads, infinities) are refused, never encoded
        for bad in [
            f64::NAN,
            f64::from_bits(0x7ff8_dead_beef_0001),
            f64::INFINITY,
        ] {
            assert!(rawcodec::encode(&[1.0, bad], 1.0).is_err());
        }
    }
}
