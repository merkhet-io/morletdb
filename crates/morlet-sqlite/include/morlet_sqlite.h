/* MorletDB embedded edition (#351, experimental): lossless waveform recordings in one SQLite file.
 * C interface, ABI 1 (crates/morlet-sqlite/src/ffi.rs). Every function except abi_version, last_error and close
 * returns 0 on success, -1 for invalid input or a refused operation, -2 for an SQLite error and -5 for an internal
 * error; morlet_sqlite_last_error() then gives this thread's message (storage guard refusals: -1, see
 * morlet_sqlite_open_guarded). Samples are float64; intervals are half-open
 * sample ranges [start, end). Apache-2.0. */
#ifndef MORLET_SQLITE_H
#define MORLET_SQLITE_H
#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif

typedef struct morlet_sqlite_store morlet_sqlite_store;

#define MORLET_SQLITE_ABI 1
#define MORLET_SQLITE_DURABILITY_FULL 0   /* an append survives a power loss once it returns (default) */
#define MORLET_SQLITE_DURABILITY_NORMAL 1 /* may lose the newest appends on a power loss, never older ones */

uint32_t morlet_sqlite_abi_version(void);
size_t morlet_sqlite_last_error(char *buf, size_t cap);
int32_t morlet_sqlite_open(const char *path, int32_t durability, morlet_sqlite_store **out);
/* As open, with the storage guard (#689). Appends and new recordings (create_recording,
 * create_recording_and_append) are refused with -1 and "storage reserve reached: ..." while they would leave less
 * than min_free_bytes, or min_free_percent [0, 100) of the filesystem (the larger; 0 = none), free. Opening is
 * refused when the file is on the same filesystem as any of the nforbid paths (NULL when nforbid is 0). When the
 * guard cannot read the filesystem (free space, a size or a filesystem identity), the operation is refused with -1
 * and "storage I/O error: ..." (fail closed). Also -1: a placement refusal ("... is on the same filesystem as
 * ..."), an invalid option (min_free_percent outside [0, 100)), and a guard option with a path that is not a plain
 * file (":memory:", "" or a "file:" URI). Unix (verified on Linux and macOS); on other platforms a guard option is
 * refused. */
int32_t morlet_sqlite_open_guarded(const char *path, int32_t durability, uint64_t min_free_bytes,
                                   double min_free_percent, const char *const *forbid_filesystem_of, size_t nforbid,
                                   morlet_sqlite_store **out);
void morlet_sqlite_close(morlet_sqlite_store *store);
int32_t morlet_sqlite_create_recording(morlet_sqlite_store *store, const char *recording_id, double sample_rate_hz,
                                       const char *channel, const char *unit, double sample_quantum,
                                       const char *metadata_json);
/* Creates a recording and appends its first n samples (chunks of chunk_size) in one transaction: if the append
 * is refused, the recording is not created either. n may be 0 (the recording only); chunk_size must be 1..32768
 * in either case. With the storage guard, the reserve is checked for the row and an estimate of all chunks
 * (8 bytes a sample plus overheads) before anything is written. A chunk that encodes larger than its estimate is
 * checked again before it is written; a refusal then rolls back the whole call, so nothing is created. */
int32_t morlet_sqlite_create_recording_and_append(morlet_sqlite_store *store, const char *recording_id,
                                                  double sample_rate_hz, const char *channel, const char *unit,
                                                  double sample_quantum, const char *metadata_json,
                                                  const double *samples, size_t n, uint32_t chunk_size,
                                                  int64_t *out_end);
/* Appends at the recording's end in chunks of chunk_size (1..32768); an identical replay is a no-op. */
int32_t morlet_sqlite_append(morlet_sqlite_store *store, const char *recording_id, int64_t start_sample,
                             const double *samples, size_t n, uint32_t chunk_size, int64_t *out_end);
/* As append, with the chunk lengths given (1..32768 each, adding up to n). */
int32_t morlet_sqlite_append_chunks(morlet_sqlite_store *store, const char *recording_id, int64_t start_sample,
                                    const double *samples, size_t n, const uint32_t *lengths, size_t nlen,
                                    int64_t *out_end);
/* out must hold exactly end - start values. */
int32_t morlet_sqlite_read(morlet_sqlite_store *store, const char *recording_id, int64_t start, int64_t end,
                           double *out, size_t cap);
/* out[5] = count, min, max, mean, rms. */
int32_t morlet_sqlite_stats(morlet_sqlite_store *store, const char *recording_id, int64_t start, int64_t end,
                            double *out);
/* The recordings as JSON; *out_len gets the length. If *out_len >= cap, call again with a larger buffer. */
int32_t morlet_sqlite_info_json(morlet_sqlite_store *store, char *buf, size_t cap, size_t *out_len);
/* One recording as JSON, the object info_json lists for it, found without listing the others (#716); -1 and
 * "no recording ..." for an unknown id; same buffer convention. An addition to ABI 1. */
int32_t morlet_sqlite_recording_json(morlet_sqlite_store *store, const char *recording_id, char *buf, size_t cap,
                                     size_t *out_len);
/* {"free_bytes","total_bytes","reserve_bytes","file_bytes","wal_bytes","reusable_bytes","state"} as JSON, state
 * "ok", "warning" (less than twice the reserve free) or "refusing" (less than the reserve free); reusable_bytes are
 * free pages inside the file, which new writes reuse first; same buffer convention. */
int32_t morlet_sqlite_storage_status_json(morlet_sqlite_store *store, char *buf, size_t cap, size_t *out_len);

/* File format 2 and declarative retention (docs/file-format.md, docs/embedded-edition.md). */
/* Opens or creates a file with options as a JSON object (NULL: none): "durability" ("full"/"normal"),
 * "min_free_bytes", "min_free_percent", "forbid_filesystem_of" (array of paths), "file_format" (1 or 2 for a new
 * file; default 2). Unknown keys are refused (-1). */
int32_t morlet_sqlite_open_with(const char *path, const char *options_json, morlet_sqlite_store **out);
/* The file's format (1 or 2). */
int32_t morlet_sqlite_format_version(morlet_sqlite_store *store, int64_t *out);
/* Upgrades a format-1 file to format 2 (*changed = 1), or leaves a format-2 file (*changed = 0). Format-1 readers
 * cannot open the file afterwards. */
int32_t morlet_sqlite_upgrade_format(morlet_sqlite_store *store, int32_t *changed);
/* Stores a new version of the retention policy (a "morlet-retention/1" JSON document, checked first) and returns
 * its version. Needs format 2. */
int32_t morlet_sqlite_set_retention_policy(morlet_sqlite_store *store, const char *document, const char *set_by,
                                           int64_t now_ns, int64_t *out_version);
/* {"version":n,"document":{...}} or null; same buffer convention as info_json. */
int32_t morlet_sqlite_retention_policy_json(morlet_sqlite_store *store, char *buf, size_t cap, size_t *out_len);
/* pin = 1 protects a recording from retention (reason required); pin = 0 removes the pin (reason may be NULL). */
int32_t morlet_sqlite_pin(morlet_sqlite_store *store, const char *recording_id, int32_t pin, const char *reason,
                          int64_t now_ns);
/* Plans (apply = 0) or applies (apply = 1) the policy at now_ns and writes the report (JSON). Applying deletes whole
 * recordings and logs them in retention_log. If the report does not fit, do not apply again: fetch it with
 * morlet_sqlite_last_retention_json. Without a policy nothing is deleted. */
int32_t morlet_sqlite_retention(morlet_sqlite_store *store, int32_t apply, int64_t now_ns, char *buf, size_t cap,
                                size_t *out_len);
/* The report of this handle's last morlet_sqlite_retention call (empty before any). */
int32_t morlet_sqlite_last_retention_json(morlet_sqlite_store *store, char *buf, size_t cap, size_t *out_len);

/* Triggered captures in file format 2 (#688, docs/triggered-captures.md). Experimental. */
/* created = 1 if created, 0 for an identical existing series; kind "triggered" or "trend". */
int32_t morlet_sqlite_create_capture_series(morlet_sqlite_store *store, const char *series_id, const char *machine,
                                            const char *kind, const char *provenance_json, int64_t now_ns,
                                            int32_t *created);
/* One capture, atomically. request_json: series_id, epoch, seq (null allowed, never omitted), trigger_utc_ns,
 * trigger_uncertainty_ns (null allowed, never omitted), clock_source, trigger_sample, complete, metadata (optional
 * object) and roles: [{"role", "samples": n}], reference role first; samples holds the roles' samples one after the
 * other. written = 0 for an identical retry. */
int32_t morlet_sqlite_append_capture(morlet_sqlite_store *store, const char *request_json, const char *setup_json,
                                     const double *samples, size_t n_samples, int64_t received_at_ns,
                                     int32_t *written);
/* Read-only queries as JSON: request_json {"op": "list" | "gaps" | "compare" | "fingerprint", ...}. */
int32_t morlet_sqlite_capture_query(morlet_sqlite_store *store, const char *request_json, char *buf, size_t cap,
                                    size_t *out_len);

#ifdef __cplusplus
}
#endif
#endif
