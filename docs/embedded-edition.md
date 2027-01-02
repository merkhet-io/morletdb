# Embedded edition: MorletDB in one SQLite file (experimental, #351)

**Status: experimental.** The edition is experimental. The file format ([file-format.md](file-format.md),
format 1) is frozen with the release that first ships it, with a compatibility promise. The server edition
(PostgreSQL with pg_morlet) is the supported product. Nothing here is a benchmark statement yet (see "Evidence").

The embedded edition stores recordings in **one SQLite file**, in the program that uses it: no server, no
installation, no administration. It uses the same chunk encoding and summaries as pg_morlet (`morlet-core`), so the
two editions hold the same bytes for the same samples and compute the same interval statistics.

| | Embedded edition (SQLite) | Server edition (PostgreSQL + pg_morlet) |
|---|---|---|
| Where | inside one program: logger, test bench, device, laptop, notebook | a shared database for a line or a plant |
| Writers | one at a time per file (readers alongside) | many, in parallel |
| Access | the file's permissions | roles, row-level security |
| Operations | copy the file | replication, point-in-time recovery, monitoring, the steward |
| Search | not yet | envelope and probe search, memory levels, roll-ups |
| Interval statistics, 128,000 samples | about 0.12 ms in-process (development figure) | about 0.41 ms end to end (#349) |

Use it to record next to the machine, to keep a test run or a failure case as a file, or to analyse recordings
without Docker. Use the server edition when several machines, people or agents share the data.

## Use

Python (the same package as the server client; the platform wheels carry the library):

```python
import morletdb
with morletdb.open("line3.morlet") as db:                # created if missing
    db.ingest("pump-7/accel-x", samples, sample_rate_hz=25_600, channel="accel-x", unit="m/s^2",
              start_time=datetime(2026, 3, 1, 8, 0, tzinfo=timezone.utc), metadata={"asset": "pump-7"})
    db.append("pump-7/accel-x", len(samples), more)       # at the recording's end; a replay is a no-op
    iv = db.read("pump-7/accel-x", 40_960, 45_056)        # the stored samples, bit for bit
    st = db.stats("pump-7/accel-x", 0, 1_000_000)         # count, min, max, mean, rms
```

Command line (`crates/morlet-sqlite`, samples as raw little-endian float64 files):

```sh
morlet-sqlite create line3.morlet pump-7/accel-x 25600 --channel accel-x --unit m/s^2
morlet-sqlite append line3.morlet pump-7/accel-x 0 samples.f64 --chunk-size 4096
morlet-sqlite stats  line3.morlet pump-7/accel-x 0 1000000
morlet-sqlite read   line3.morlet pump-7/accel-x 40960 45056 out.f64
morlet-sqlite info   line3.morlet
```

Between a file and a server (Python):

```python
with morletdb.Client.connect("postgresql://...") as server:
    server.import_file("line3.morlet", "public.signals")          # file -> server; continues where it stopped
    server.export_file("public.signals", "case-1187.morlet", ["pump-7/accel-x"])   # server -> file
```

The receiving side encodes with the sending side's chunk boundaries. Each batch of 256 chunks is checked by what
lossless means, the samples: a hash of the decoded float64 values (every bit, including the sign of zero) on both
sides (#356). The chunk bytes need not match, so a file written by an older or newer encoder, which may store the
same samples as other bytes, imports and exports as well. When both sides report the same encoder version (the
file's `created_by`, the server's `morlet_version()`) the copied chunk bytes are compared too; with
`report=[...]` each transfer appends a `TransferCheck` per recording (samples copied and verified; chunk bytes
`identical`, `different` or `not compared`). Equal versions with different bytes give a warning, not an error: the
samples are verified. A recording that already exists continues from its end if its samples equal the other side's
first samples (identical chunk bytes settle that without decoding); otherwise the transfer is refused. Recordings
whose raw samples a memory level removed cannot be exported (they are no longer lossless).

Rust: `morlet_sqlite::Store`. C and every language that calls C (C++, Go, .NET, LabVIEW, Node): the shared
library with `include/morlet_sqlite.h` (ABI 1: open, create, append, append with chunk lengths, read, stats,
recordings as JSON, one recording as JSON by its id (`morlet_sqlite_recording_json`, an addition to ABI 1), last
error, and the storage guard's open, status and create-with-first-append); `tests/c/smoke.c` is a complete example.

## Storage guard

Off by default: without these options nothing is checked, as before. On edge devices two things matter, a disk
that fills up and a file in the wrong place (#689).

```python
db = morletdb.open("/data/line3.morlet", min_free_bytes=2 << 30,        # keep 2 GiB free
                   min_free_percent=5,                                   # or 5 % of the disk, the larger
                   forbid_filesystem_of=["/"])                           # never on the system's filesystem
db.storage_status()
# {'free_bytes': ..., 'total_bytes': ..., 'reserve_bytes': ..., 'file_bytes': ..., 'wal_bytes': ..., 'state': 'ok'}
```

- **Reserve** (`min_free_bytes`, `min_free_percent`). Before an append or a new recording writes anything, the guard
  estimates the bytes the commit needs: twice an estimate of the chunks (8 bytes a sample, as plain float64, plus
  each chunk's header, summary and key; they are written to the WAL and, at a checkpoint, to the table) plus eight
  pages. The estimate is usually generous, since chunks usually compress, and it keeps memory at one chunk: chunks
  are encoded while they are written. It is not a hard cap for chunks on the declared grid, so a chunk that encodes
  larger is checked against the reserve again before it is written. It refuses while the free space (statvfs
  `f_bavail`, what a process without special rights may use) minus that estimate would fall below the reserve:
  `storage reserve reached: N bytes free, reserve M bytes (this append needs about K bytes)` (Python:
  `StorageReserveError`). Appends and new recordings are refused alike. A refused transaction changes nothing,
  an identical replay of stored samples stays a no-op, and reads go on. The Python `append` commits one transaction
  per 262,144 samples, so a refusal keeps the batches before it; an identical retry of the same call resumes.
  `ingest` creates the recording and its first batch in one transaction (C `morlet_sqlite_create_recording_and_append`),
  so a refused first batch leaves no recording. If the free space cannot be read, writes are refused with
  `storage I/O error: ...` (Python: `StorageIOError`, not `InvalidInputError`).
- **Placement** (`forbid_filesystem_of`). Opening is refused, before the file is created, when the file's directory
  (or an existing file) is on the same filesystem (device id) as one of the listed paths, for example `/` or the
  mount point of the internal flash of a controller or gateway, where continuous recording wears the medium out.
  If a filesystem identity cannot be read, opening is refused too (`storage I/O error: ...`).
- **Status** (`storage_status()`, C `morlet_sqlite_storage_status_json`, Rust `Store::storage_status`): free and
  total bytes, the reserve, the file and WAL sizes, and the state: `ok`, `warning` (less than twice the reserve
  free) or `refusing` (less than the reserve free). An append can be refused in `ok` or `warning` too when its own
  estimate does not fit. It reports no time until the reserve is reached: the library does not know the write
  rate, so the caller estimates it from successive readings if needed. One statvfs and two stat calls, cheap to poll.

Rust: `Store::open_with_options(path, &OpenOptions { durability, min_free_bytes, min_free_percent,
forbid_filesystem_of })`. C: `morlet_sqlite_open_guarded(path, durability, min_free_bytes, min_free_percent,
paths, npaths, &store)`; its refusals return -1 like other refused operations, told apart by the message:
`storage reserve reached` (Python `StorageReserveError`), `storage I/O error` (`StorageIOError`), and for a
placement refusal (`... is on the same filesystem as ...`), an invalid option (such as `min_free_percent` outside
[0, 100)) or a path that is not a plain file, the plain message (`InvalidInputError`). The guard is available on Unix (verified on Linux and macOS);
on other platforms a guard option is refused, not ignored. It needs a plain file path (not `:memory:` or a
`file:` URI).

**Free pages inside the file.** `storage_status()` also reports `reusable_bytes`: pages left free inside the file by
deleted recordings. New writes reuse them first, so the guard counts them towards the table half of an append's
estimate (the WAL half always needs filesystem space).

## Retention: a declarative policy (file format 2)

Nothing in the embedded edition deletes samples on its own. A file can hold a **retention policy**: a JSON document,
set by a person, that is the standing approval for deleting whole recordings, oldest first (#689, decided
2026-11-30). Without a policy nothing is ever deleted, as before.

```python
db.set_retention_policy({
    "schema": "morlet-retention/1",
    "apply": "when_reserve_reached",             # or "manual" (default): only apply_retention() deletes
    "keep": [{"metadata": {"retain": True}}],     # never deleted
    "rules": [
        {"name": "captures", "match": {"metadata": {"capture": {"series": "axis-3"}}},
         "max_age_s": 90 * 86_400, "max_count": 100_000, "min_keep": 10},
        {"name": "everything", "match": {}, "max_bytes": 50_000_000_000},
    ]}, set_by="maintenance")
db.pin("pump-7/accel-x", "incident 1187")         # protected until db.unpin(...)
db.plan_retention()                               # what would be deleted now; deletes nothing
db.apply_retention()                              # deletes, and logs each deletion in the file
```

- **Selecting recordings.** A rule's `match` uses `metadata` (JSON containment, like the server's `@>`), `channel`
  (exact) and `recording_id_prefix`. All the given parts must hold, and `{}` selects every recording.
- **Limits.** Each rule needs at least one:
  - `max_age_s`: the last sample is older than that;
  - `max_count` and `max_bytes`: the selected recordings' number and stored chunk bytes.

  Deleting stops as soon as the limits hold. Rules run in order, and a recording deleted by one no longer counts
  for the next.
- **Never deleted:**
  - pinned recordings and recordings matched by `keep`;
  - the newest `min_keep` selected recordings (default 1);
  - recordings whose last sample is within `min_idle_s` of now (default 3600: they may still be written);
  - recordings without a start time (`metadata.start_ns`), whose age is unknown.

  A limit those protections prevent from being met is reported under `unmet`, not forced.
- **Order:** oldest first by start time, ties by recording ID, so plans are deterministic.
- **Exact numeric selectors.** Retention refuses a policy or stored metadata whose JSON numbers would be rounded
  by its parser (for example, adjacent integers beyond uint64). Planning and applying fail before deleting anything;
  malformed metadata JSON also blocks the entire run. Ordinary reads are unaffected. Ingestion can be refused
  when automatic retention runs at the reserve limit and encounters such metadata. Store identifiers of that size
  as strings. Accepted decimal numbers compare by decimal value, so `1`, `1.0` and `1e0` match without conflating
  nearby integers.
- **Strict documents.** Unknown keys are refused, so a misspelt limit cannot select recordings without limiting
  them. Every `set_retention_policy` stores a new version; the old ones stay in the file. `"rules": []` turns
  deleting off.
- **Applying.** `apply_retention` runs as one transaction. It deletes the chunks and recording rows and writes one
  `retention_log` row per recording: time, policy version, rule, reason (`age`, `count` or `bytes`), samples,
  bytes, and the deleted recording's row (rate, channel, unit, quantum, metadata). The log is the audit trail, and
  `plan_retention` shows the same list without deleting.
- **Automatic.** With `"apply": "when_reserve_reached"` and a storage-guard reserve, an append or a new recording
  that would be refused first applies the policy, then is checked again. It is still refused if the policy freed too
  little.
- **Giving space back.** New format-2 files use incremental vacuum: after deleting, freed pages go back to the
  filesystem at the next checkpoint, which `apply_retention` attempts. In a format-1 file upgraded to format 2, freed
  pages stay inside the file and are reused by new writes (`reusable_bytes`).

From C: `morlet_sqlite_set_retention_policy`, `morlet_sqlite_pin`, `morlet_sqlite_retention` (plan or apply) and
`morlet_sqlite_last_retention_json` (`include/morlet_sqlite.h`).

## Triggered captures (file format 2)

Devices that record triggered captures (servo-drive traces, oscilloscopes, DAQ systems in trigger mode, test
benches) store each trigger event as one capture: every channel's buffer, the trigger time and position, the setup
and the device's capture counter, in one transaction ([design](triggered-captures.md)).

```python
db.create_capture_series("axis-3", machine="M7", provenance={"firmware": "1.2"})
setup = {"roles": {"ia": {"rate_hz": "8000", "unit": "A", "buffer_samples": 8192, "pretrigger_samples": 1024},
                   "vib": {"rate_hz": "8000", "unit": "g", "buffer_samples": 8192, "pretrigger_samples": 1024}},
         "trigger": {"source": "ia", "edge": "rising", "level": "12.5"}}
db.append_capture("axis-3", epoch="boot-1", seq=42, trigger_utc_ns=t, trigger_uncertainty_ns=1000,
                  clock_source="controller", trigger_sample=1024, setup=setup,
                  samples={"ia": ia, "vib": vib})           # False for an identical retry
db.list_captures("axis-3", t0, t1)                      # with the gap before each: none, missed, unknown
db.capture_gaps("axis-3", t0, t1)                       # missed sequence ranges, unknown spans
db.compare_capture(acquisition_id, previous=20)         # rank and robust deviation against the history
```

The capture's IDs and the setup fingerprint are the server's, so a capture keeps its identity when it moves to
PostgreSQL. From C: `morlet_sqlite_create_capture_series`, `morlet_sqlite_append_capture` and
`morlet_sqlite_capture_query`.

## Guarantees

- **Lossless:** every chunk is decoded again after encoding and compared bit for bit before it is written.
- **Durable:** an append is one SQLite transaction in WAL mode with `synchronous=FULL` (default): once it returns,
  it survives a power loss. `durability="normal"` may lose the newest appends on a power loss, never older ones.
- **Contiguous:** an append starts at the recording's end; an identical replay of stored samples is a no-op;
  gaps and different values are refused, and a refused append changes nothing.
- **Same as the server:** for the same samples and chunk size, the chunk bytes, the summaries and the interval
  statistics equal pg_morlet's bit for bit (`crates/morlet-sqlite/tests/cross/cross_pg.py`: 293 chunks, 200
  intervals, 0 differences).

## Slow storage: checkpoints off the append path, occasional stalls remain (#705)

SQLite copies the write-ahead log into the file in checkpoints. By default the append that takes the log past a
threshold does that copy itself, and on slow storage, such as a Raspberry Pi's SD card, that append then stalls for
seconds. Each file opened by the embedded edition has its own background thread for this
(`morlet-checkpoint`, with its own connection). It monitors the WAL next to the file SQLite opened,
including when the caller supplied a symlink or a file URI. In-memory databases have no WAL to monitor.
- The worker starts a passive checkpoint once the log reaches 32 MiB. The writer and worker still compete for
  storage bandwidth.
- When a background pass leaves at most 1 MiB of pages, the next append tries to copy the rest, including any
  frames committed since that pass, just before its write transaction. With a single writer,
  that transaction can restart the log. A reader holding an older snapshot can prevent the copy from
  finishing. A second writer (another `Store` on the same file) can also commit between the copy and the
  next write transaction. Either case can defer the restart to a later append without failing this one.
- The append connection keeps SQLite's automatic checkpoint at 256 MiB of pages as a safety net.

The 1 MiB and 256 MiB thresholds count page payload, excluding WAL headers. The library uses the file's
actual page size. With 4 KiB pages the writer can take over at 256 remaining frames, with 64 KiB pages
at 16 frames. Neither threshold caps the size of the WAL or the time spent by an append.

The durability guarantees above are unchanged: a checkpoint only copies committed log frames, and recovery replays
the log either way. With the default `synchronous=FULL` an acknowledged append survives a power loss; with
`durability="normal"` the newest appends may be lost on a power loss, as with any file.

**Development measurement** (not a frozen study; #705). Raspberry Pi 3B+ with 1 GB RAM, SD card, 5,000 triggered
captures with `durability="normal"` (not the default `synchronous=FULL`), one same-session pair against the previous
behaviour. The measured revision copied the rest right after an append's commit rather than before the next one;
the version here copies less on the append path and was not measured separately.

| | background checkpoint | previous (checkpoint inside an append) |
|---|---:|---:|
| total time for 5,000 captures | 1,980 s | 4,211 s |
| captures/s, captures 2,500–5,000 (file 425–845 MB) | 2.2 | 0.85 |
| append p95, captures 2,500–5,000 | 0.49 s | 4.6 s |
| longest single append | 54 s | 52 s |

So throughput and typical append times improve, but **single appends can still stall for tens of seconds** once the
file approaches the device's RAM size. Only the timings were measured; the likely cause is that the card is then
busy with the checkpoint's writes and with reading back pages that no longer fit in memory, and an append's own
write waits behind them. On such devices:
- **Keep the file small with a retention policy** (above), for example `max_count` per capture series or `max_bytes`,
  so that it stays well below the device's RAM.
- **Do not rely on a bound for a single append's time.** Buffer in the caller, and expect occasional stalls.
- **Prefer storage that is faster than an SD card** (a USB SSD) for files that must grow large.

## File format

Formats 1 and 2 are specified in [file-format.md](file-format.md):
- **The file:** an ordinary SQLite database with `recordings` and `chunks` tables, and an application id and
  version. Format 2 adds the retention policy, pins and the retention log, and the capture tables.
- **New files** are format 2. `morletdb.open(path, file_format=1)` creates format 1 for readers that only know
  format 1. An existing file keeps its format until `upgrade_format()`.
- **Promise:** a format-1 file stays readable by every later version.
- **Without MorletDB:** the reference reader `reference/python/morletfile.py` (Python standard library only)
  reads both formats, and CI checks both readers against corpora that cover every chunk kind
  (`testdata/morlet-file-1`, `testdata/morlet-file-2`).

## Distribution (plan)

| Channel | What | State |
|---|---|---|
| Python wheels | `morletdb` with `libmorlet_sqlite` in `_lib/`, one wheel per platform for every Python ≥ 3.10 (C ABI via ctypes): Linux x86_64 and aarch64 (manylinux; Raspberry Pi OS 64-bit), macOS arm64 | built and tested from the installed wheel in `sdk-wheels.yml`; attached to GitHub releases |
| Command line and C library | `morlet-sqlite-<platform>.tar.gz`: the `morlet-sqlite` binary, `libmorlet_sqlite` and its C header, for the same platforms, with checksums and build provenance | built in `sdk-wheels.yml`, smoke-tested from the unpacked archive (command line and a C program); attached to GitHub releases |
| Rust | the `morlet-sqlite` crate | after `morlet-core` is published |
| PyPI | `pip install morletdb` | the owner's decision, together with the server client |

Next in the edition itself: envelope search, Windows and macOS x86_64 builds, a Homebrew formula, and a SQLite
loadable extension for SQL access from other SQLite tools.

## Evidence before claims

Before any number goes public: a frozen B3-style protocol, same session, on the Mac and the Raspberry Pi 3B+
(ingest, interval reads, statistics, storage), and an FD1- and L1-style full-disk and power-loss test of the file.
