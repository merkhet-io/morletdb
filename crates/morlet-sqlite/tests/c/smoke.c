/* C smoke test of the release archive: cc smoke.c -I include -L lib -lmorlet_sqlite && ./a.out FILE */
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "morlet_sqlite.h"

static int check(int32_t rc, const char *what) {
    if (rc != 0) {
        char msg[512];
        morlet_sqlite_last_error(msg, sizeof msg);
        fprintf(stderr, "%s failed (%d): %s\n", what, rc, msg);
        exit(1);
    }
    return 0;
}

int main(int argc, char **argv) {
    if (argc != 2 || morlet_sqlite_abi_version() != MORLET_SQLITE_ABI) return 2;
    morlet_sqlite_store *s = NULL;
    check(morlet_sqlite_open(argv[1], MORLET_SQLITE_DURABILITY_FULL, &s), "open");
    check(morlet_sqlite_create_recording(s, "bench-1/force", 10000.0, "force", "N", 0.001, "{\"bench\":1}"), "create");
    enum { N = 100000 };
    double *x = malloc(N * sizeof *x), *y = malloc(N * sizeof *y), st[5];
    for (int i = 0; i < N; i++) x[i] = round(1000.0 * sin(i / 50.0)) / 1000.0;
    int64_t end = -1;
    check(morlet_sqlite_append(s, "bench-1/force", 0, x, N, 4096, &end), "append");
    check(morlet_sqlite_read(s, "bench-1/force", 0, N, y, N), "read");
    check(morlet_sqlite_stats(s, "bench-1/force", 0, N, st), "stats");
    if (end != N || memcmp(x, y, N * sizeof *x) != 0 || st[0] != N || st[1] != -1.0 || st[2] != 1.0) {
        fprintf(stderr, "wrong result\n");
        return 1;
    }
    if (morlet_sqlite_append(s, "bench-1/force", 5, x, 10, 4096, &end) != -1) return 1;   /* a gap is refused */
    morlet_sqlite_close(s);

    /* storage guard (#689): a reserve larger than any disk refuses appends and changes nothing; reads go on */
    const char *forbid[] = {"/dev"};
    check(morlet_sqlite_open_guarded(argv[1], MORLET_SQLITE_DURABILITY_FULL, UINT64_MAX, 0.0, forbid, 1, &s),
          "open_guarded");
    if (morlet_sqlite_append(s, "bench-1/force", N, x, 10, 4096, &end) != -1) return 1;
    char msg[512], status[512];
    morlet_sqlite_last_error(msg, sizeof msg);
    size_t len = 0;
    check(morlet_sqlite_storage_status_json(s, status, sizeof status, &len), "storage_status_json");
    if (strncmp(msg, "storage reserve reached", 23) != 0 || len >= sizeof status ||
        strstr(status, "\"state\":\"refusing\"") == NULL) {
        fprintf(stderr, "storage guard: %s / %s\n", msg, status);
        return 1;
    }
    /* nothing was appended at N, and [0, N) is unchanged */
    if (morlet_sqlite_read(s, "bench-1/force", N, N + 1, y, 1) != -1 ||
        morlet_sqlite_read(s, "bench-1/force", 0, N, y, N) != 0 || memcmp(x, y, N * sizeof *x) != 0) {
        fprintf(stderr, "storage guard changed the recording\n");
        return 1;
    }
    /* a refused create-and-append creates no recording */
    if (morlet_sqlite_create_recording_and_append(s, "bench-2/force", 10000.0, "force", "N", 0.001, "{}", x, 10, 4096,
                                                  &end) != -1 ||
        morlet_sqlite_info_json(s, status, sizeof status, &len) != 0 || strstr(status, "bench-2") != NULL) {
        fprintf(stderr, "storage guard created a recording\n");
        return 1;
    }
    morlet_sqlite_close(s);

    /* file format 2 and declarative retention (#689): a format-1 file, upgraded, with a policy that deletes the
     * one old recording; the report fits a small buffer only through last_retention_json */
    char path1[1024];
    snprintf(path1, sizeof path1, "%s.f1", argv[1]);
    check(morlet_sqlite_open_with(path1, "{\"file_format\":1}", &s), "open_with");
    int64_t fmt = 0, version = 0;
    int32_t changed = 0;
    check(morlet_sqlite_format_version(s, &fmt), "format_version");
    if (fmt != 1 || morlet_sqlite_set_retention_policy(s, "{}", "c", 0, &version) != -1) return 1;
    check(morlet_sqlite_upgrade_format(s, &changed), "upgrade_format");
    check(morlet_sqlite_format_version(s, &fmt), "format_version");
    if (changed != 1 || fmt != 2) return 1;
    check(morlet_sqlite_create_recording_and_append(s, "old", 1000.0, "x", "", 1.0, "{\"start_ns\":0}", x, 10, 4096,
                                                    &end), "create old");
    check(morlet_sqlite_create_recording_and_append(s, "kept", 1000.0, "x", "", 1.0, "{\"start_ns\":0}", x, 10, 4096,
                                                    &end), "create kept");
    check(morlet_sqlite_pin(s, "kept", 1, "evidence", 0), "pin");
    check(morlet_sqlite_set_retention_policy(s, "{\"schema\":\"morlet-retention/1\",\"rules\":[{\"name\":\"day\","
                                             "\"match\":{},\"max_age_s\":86400,\"min_keep\":0}]}", "c", 0, &version),
          "set_retention_policy");
    char tiny[8], report[4096];
    check(morlet_sqlite_retention(s, 1, 1000000000LL * 86400 * 30, tiny, sizeof tiny, &len), "retention");
    check(morlet_sqlite_last_retention_json(s, report, sizeof report, &len), "last_retention_json");
    check(morlet_sqlite_info_json(s, status, sizeof status, &len), "info_json");
    if (version != 1 || strstr(report, "\"recording_id\":\"old\"") == NULL || strstr(report, "\"kept\"") != NULL ||
        strstr(status, "\"old\"") != NULL || strstr(status, "\"kept\"") == NULL) {
        fprintf(stderr, "retention: %s / %s\n", report, status);
        return 1;
    }
    /* one recording by its id (#716): the object info_json lists; the deleted one is unknown */
    char one[512];
    check(morlet_sqlite_recording_json(s, "kept", one, sizeof one, &len), "recording_json");
    if (len >= sizeof one || strstr(status, one) == NULL || morlet_sqlite_recording_json(s, "old", one, sizeof one,
                                                                                          &len) != -1) {
        fprintf(stderr, "recording_json: %s / %s\n", one, status);
        return 1;
    }
    /* a triggered capture (#688): written once, an identical retry is a no-op, then listed */
    int32_t created = -1, flag = -1;
    check(morlet_sqlite_create_capture_series(s, "ax", "m", "triggered", "{}", 0, &created), "create_capture_series");
    double cap[4] = {1.0, -0.0, 2.5, 3.0};
    const char *req = "{\"series_id\":\"ax\",\"epoch\":\"b\",\"seq\":1,\"trigger_utc_ns\":1000,"
                      "\"trigger_uncertainty_ns\":null,\"clock_source\":\"daq\",\"trigger_sample\":1,"
                      "\"complete\":true,\"roles\":[{\"role\":\"x\",\"samples\":4}]}";
    const char *setup = "{\"roles\":{\"x\":{\"rate_hz\":\"1000\",\"buffer_samples\":4,\"pretrigger_samples\":1}}}";
    check(morlet_sqlite_append_capture(s, req, setup, cap, 4, 0, &flag), "append_capture");
    int32_t again = -1;
    check(morlet_sqlite_append_capture(s, req, setup, cap, 4, 0, &again), "append_capture retry");
    char list[2048];
    check(morlet_sqlite_capture_query(s, "{\"op\":\"list\",\"series_id\":\"ax\",\"t_from\":0,\"t_to\":2000}", list,
                                      sizeof list, &len), "capture_query");
    if (created != 1 || flag != 1 || again != 0 || strstr(list, "\"seq\":1") == NULL) {
        fprintf(stderr, "captures: %d %d %d %s\n", created, flag, again, list);
        return 1;
    }
    morlet_sqlite_close(s);
    const char *suffixes[] = {"", "-wal", "-shm"};
    for (int i = 0; i < 3; i++) {
        char f[1100];
        snprintf(f, sizeof f, "%s%s", path1, suffixes[i]);
        remove(f);
    }
    printf("C smoke: PASS (%d samples, mean %.6f, rms %.6f)\n", N, st[3], st[4]);
    free(x);
    free(y);
    return 0;
}
