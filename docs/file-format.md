# MorletDB file formats 1 and 2

**Format 1: frozen** in the release that first ships it (0.3.10-alpha.1, #351). **Format 2: frozen** in 0.4.0-beta.10,
the release that first ships it (#689, #688); it is format 1 plus the retention and capture tables below. It is the format of the embedded edition
([embedded-edition.md](embedded-edition.md)): a lossless waveform recording, with its timing and metadata, in
one SQLite file that any SQLite tool can open. It uses the same chunk encoding as the server
([chunk-format.md](chunk-format.md)).

Two implementations read it: the library (`crates/morlet-sqlite`, also inside the Python SDK) and the reference
reader `reference/python/morletfile.py` (Python standard library only, no MorletDB code). The corpus in
`testdata/morlet-file-1` covers every chunk kind, and both implementations must read it bit for bit (CI).

## The file

An SQLite 3 database with:

- `PRAGMA application_id` = `0x4D524C54` ("MRLT") and `PRAGMA user_version` = `1` or `2`. A reader refuses any
  other application id, and any version it does not know.
- Any journal mode. The library writes in WAL mode; a file copied while it has a `-wal` file next to it needs
  that file too, or a checkpoint first. Files exchanged as one file should use `journal_mode=DELETE`.
- Exactly these tables (more tables or columns are an extension; readers ignore them, and writers of format 1
  never rely on them):

```sql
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
```

## Format 2

Format 2 is format 1 (every table and rule above, unchanged) plus the retention tables and the capture tables. `user_version` and
`morlet_meta.format_version` are `2`. A file upgraded from format 1 also has `morlet_meta.upgraded_by`.

```sql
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
```

- **`retention_policies`:** every version of the declarative retention policy, a `morlet-retention/1` JSON
  document ([embedded edition](embedded-edition.md#retention-a-declarative-policy-file-format-2)). The highest
  version is in force. Versions are never changed or removed.
- **`pins`:** recordings that no retention rule may delete.
- **`retention_log`:** one row per recording deleted by retention:
  - the run (`run_id`, one more for each applied run that deleted something), its time (`run_ns`, UTC
    nanoseconds, as the caller gave it) and the policy version;
  - the rule and the reason;
  - the samples and stored chunk bytes it had;
  - `recording`, the deleted recording's row as JSON: `recording_id`, `sample_rate_hz`, `channel`, `unit`,
    `sample_quantum`, `metadata` and `end_sample`.

  A deleted recording's ID may be used again later. Its log rows stay.
- **Chunks:** the same versions as format 1 (2 and 3). A new chunk version still needs a new file format.
- **New files** use `auto_vacuum=INCREMENTAL`, so that space freed by retention can go back to the filesystem. A
  file upgraded from format 1 keeps its setting. Readers need not care.

### Capture tables (#688)

```sql
CREATE TABLE acquisitions(
  acquisition_id TEXT PRIMARY KEY CHECK(acquisition_id <> ''),
  machine TEXT NOT NULL,
  origin_utc_ns INTEGER NOT NULL,
  metadata TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(metadata))
) WITHOUT ROWID;
CREATE TABLE acquisition_members(
  acquisition_id TEXT NOT NULL REFERENCES acquisitions(acquisition_id) ON DELETE CASCADE,
  role TEXT NOT NULL CHECK(role <> ''),
  recording_id TEXT NOT NULL UNIQUE REFERENCES recordings(recording_id),
  offset_ns INTEGER NOT NULL,
  offset_uncertainty_ns INTEGER NOT NULL CHECK(offset_uncertainty_ns >= 0),
  clock_source TEXT NOT NULL,
  PRIMARY KEY(acquisition_id, role)
) WITHOUT ROWID;
CREATE TABLE capture_series(
  series_id TEXT PRIMARY KEY CHECK(series_id <> ''),
  machine TEXT NOT NULL,
  kind TEXT NOT NULL CHECK(kind IN ('triggered','trend')),
  provenance TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(provenance)),
  created_at_ns INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE capture_setups(
  fingerprint TEXT PRIMARY KEY CHECK(length(fingerprint) = 64),
  setup TEXT NOT NULL CHECK(json_valid(setup))
) WITHOUT ROWID;
CREATE TABLE captures(
  acquisition_id TEXT PRIMARY KEY REFERENCES acquisitions(acquisition_id) ON DELETE CASCADE,
  series_id TEXT NOT NULL REFERENCES capture_series(series_id),
  epoch TEXT NOT NULL,
  seq INTEGER CHECK(seq >= 0),
  fingerprint TEXT NOT NULL REFERENCES capture_setups(fingerprint),
  trigger_utc_ns INTEGER NOT NULL,
  trigger_uncertainty_ns INTEGER CHECK(trigger_uncertainty_ns >= 0),
  clock_source TEXT NOT NULL CHECK(clock_source IN ('daq','wallclock','controller')),
  trigger_sample INTEGER NOT NULL CHECK(trigger_sample >= 0),
  reference_role TEXT NOT NULL,
  complete INTEGER NOT NULL CHECK(complete IN (0,1)),
  received_at_ns INTEGER NOT NULL,
  UNIQUE(series_id, epoch, seq)
) WITHOUT ROWID;
CREATE UNIQUE INDEX captures_unsequenced ON captures(series_id, trigger_utc_ns) WHERE seq IS NULL;
CREATE INDEX captures_by_trigger ON captures(series_id, trigger_utc_ns);
CREATE INDEX captures_by_setup ON captures(series_id, fingerprint, trigger_utc_ns);
CREATE INDEX acquisition_members_by_recording ON acquisition_members(recording_id);
```

The meaning is the server's ([triggered-captures.md](triggered-captures.md)): one trigger event is one acquisition,
each captured channel one recording in it (a role), offset by minus its pre-trigger duration so that the trigger is
at time 0.
- **`capture_setups.setup`** is the setup's RFC 8785 canonical JSON, and `fingerprint` the lowercase hex SHA-256 of
  its UTF-8 bytes. The schema cannot check this: it is a validity rule for every writer, and a file whose setup is
  not canonical or whose fingerprint is not the setup's digest is invalid. The embedded edition writes both itself and
  trusts the stored fingerprint when it lists or compares captures; a reader of files from other writers should
  recompute the digest.
- **IDs** are the server's: the acquisition ID is the digest of the capture key, a role's recording ID the digest of
  the acquisition ID and the role (length-prefixed parts). They are never parsed.
- **Capture recordings** have `metadata.capture` (`series`, `fingerprint`) and `metadata.start_ns` (the trigger time
  plus the role's offset), and chunks of at most 32,768 samples as the server writes them. `complete = 0` marks a
  partly filled buffer: only its valid samples are stored.
- **`origin_utc_ns`** is the trigger time floored to the microsecond (the server's `origin_utc`); the exact time is
  `captures.trigger_utc_ns`. Times are UTC nanoseconds.

A format-1 reader cannot open a format-2 file: the version check refuses it. Reading recordings and chunks is
otherwise exactly as in format 1, and `reference/python/morletfile.py` reads both.

## Meaning

- **`morlet_meta`:** at least `format` = `morletdb-sqlite`, `format_version` (`1` or `2`, equal to
  `user_version`) and `created_by` (the writer and its version). Other keys are free.
- **A recording** is one uniformly sampled channel. Sample `i` is at `i / sample_rate_hz` seconds after
  sample 0.
  - `sample_quantum`: the value grid the writer encoded with. It is a compression hint only; a reader never
    needs it.
  - `metadata`: a JSON object.
  - `metadata.start`: the UTC time of sample 0 as ISO 8601 (with `Z`), when known.
  - `metadata.start_ns`: the same as integer nanoseconds since the Unix epoch. It is exact; prefer it.
  - `end_sample`: the number of samples stored.
- **Chunks:**
  - The chunks of a recording cover `[0, end_sample)` contiguously, without gaps or overlaps: the first
    starts at 0, each next one at the previous `start_sample + sample_count`, and the last ends at
    `end_sample`.
  - `encoded` is one encoded chunk (chunk format versions 2 and 3) that decodes to exactly `sample_count`
    float64 samples, checksum verified.
  - `summary` is NULL or a version-1 chunk summary of exactly those samples (chunk-format.md).
- **Samples** are finite float64 within ±1e9. Every bit is significant, including the sign of zero.

## Compatibility promise

- A file of format 1 stays readable by every later version of the library and of the reference reader; so does a
  file of format 2 once a release ships it.
- New files are format 2 unless format 1 is asked for. A format-1 file becomes format 2 only through an explicit
  upgrade (`upgrade_format`).
- A later format gets a new `user_version`. The library reads it and every earlier format; it never changes a
  file's format unless asked.
- Chunk format versions 2 and 3 stay decodable (chunk-format.md, Compatibility). A new chunk version needs a
  new file format version, so a format-1 reader never meets a chunk it cannot decode. Version 5 (Grizzbit 2.1,
  opt-in) is therefore never written into a format-1 or format-2 file, and the library refuses it when reading one.
- Files are not compatible with format 0, which was only on the development branch of #352 and was never
  released.

## Reading without MorletDB

1. Open the file with SQLite and check the application id and the version.
2. List `recordings`.
3. For an interval `[a, b)`, select the chunks with `start_sample < b AND start_sample + sample_count > a`
   in `start_sample` order.
4. Decode each chunk (chunk-format.md) and check its length and the contiguity.
5. Cut the edges.

`reference/python/morletfile.py` does exactly this in about 250 lines:

```sh
python reference/python/morletfile.py testdata/morlet-file-1/corpus.morlet                  # recordings
python reference/python/morletfile.py testdata/morlet-file-1/corpus.morlet edge-values 0 9   # samples
```
