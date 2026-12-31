/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* InputCaps from C: probe, read devices and findings, build the icereport attachment, watch with a
 * pollable fd.
 * Build: cc -Iinclude examples/c/probe.c -Ltarget/release -linputcaps -o probe-c
 * Run:   LD_LIBRARY_PATH=target/release ./probe-c [fixture-dir]
 * Windows, with the release zip's files in one folder:
 *        cl /std:c11 /I. probe.c inputcaps.lib, then probe.exe [fixture-dir]
 *        No argument: the live system, then a watch (INC_EXAMPLE_WATCH_S seconds, default 0;
 *        INC_EXAMPLE_WATCH_MODE=thread uses the callback thread instead of the fd). */
#define _POSIX_C_SOURCE 200809L /* poll, nanosleep under -std=c11 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#ifdef _WIN32
#include <windows.h>
#else
#include <poll.h>
#endif

#include "inputcaps.h"

/* Every language prints the same lines. */
static const char *OPTIONS = "{\"deadline_ms\":0}";

static void on_update(void *user, const inc_snapshot *snap, const char *diff_json) {
    (void)user;
    printf("watch generation %llu devices %zu initial %s\n",
           (unsigned long long)inc_snapshot_generation(snap), inc_snapshot_device_count(snap),
           strstr(diff_json, "\"from_generation\":0,") ? "yes" : "no");
    fflush(stdout);
}

static void wait_a_moment(void) {
#ifdef _WIN32
    Sleep(100);
#else
    struct timespec ts = {0, 100 * 1000 * 1000};
    nanosleep(&ts, NULL);
#endif
}

/* Waits up to 100 ms for an update. The watch gives a file descriptor to poll; on Windows, an event. */
static int update_ready(const inc_watch *w) {
#ifdef _WIN32
    return WaitForSingleObject((HANDLE)(intptr_t)inc_watch_fd(w), 100) == WAIT_OBJECT_0;
#else
    struct pollfd pfd = {.fd = inc_watch_fd(w), .events = POLLIN};
    return poll(&pfd, 1, 100) > 0;
#endif
}

static void watch(inc_context *ctx, int seconds, int thread_mode) {
    inc_watch *w = inc_watch_new(ctx, NULL, OPTIONS, thread_mode ? INC_WATCH_THREAD : INC_WATCH_DISPATCH,
                                 on_update, NULL);
    if (!w) {
        fprintf(stderr, "watch: %s\n", inc_last_error());
        return;
    }
    time_t end = time(NULL) + seconds;
    while (time(NULL) < end) {
        if (thread_mode) {
            wait_a_moment();
            continue;
        }
        /* Dispatch mode: wait in your own loop, then dispatch on your thread. */
        if (update_ready(w))
            inc_watch_dispatch(w);
    }
    inc_watch_free(w);
}

int main(int argc, char **argv) {
    printf("abi %u\nversion %s\nschema %s\n", inc_abi_version(), inc_version(), inc_schema_version());
    inc_context *ctx = argc > 1 ? inc_context_new_fixture(argv[1]) : inc_context_new();
    if (!ctx) {
        fprintf(stderr, "context: %s\n", inc_last_error());
        return 1;
    }
    /* NULL scope: everything. deadline_ms 0: wait for every backend (deterministic output). */
    inc_snapshot *snap = inc_probe(ctx, NULL, OPTIONS);
    if (!snap) {
        fprintf(stderr, "probe: %s\n", inc_last_error());
        return 1;
    }
    size_t n = inc_snapshot_device_count(snap);
    printf("generation %llu\ndevices %zu\n", (unsigned long long)inc_snapshot_generation(snap), n);
    for (size_t i = 0; i < n; i++) {
        const char *id = inc_snapshot_device_id(snap, i);
        char *json = inc_snapshot_device_json(snap, id);
        printf("%s device_bytes %zu\n", id, strlen(json));
        inc_string_free(json);
    }
    char *findings = inc_snapshot_findings_json(snap);
    printf("findings_bytes %zu\n", strlen(findings));
    inc_string_free(findings);
    /* The attachment for an icereport bug report: always redacted; 0 means no size cap. */
    char *report = inc_snapshot_report_json(snap, 0);
    printf("report_bytes %zu\n", strlen(report));
    inc_string_free(report);
    report = inc_snapshot_report_json(snap, 4096);
    printf("report_4k %s\n", !report ? "too-large" : strstr(report, "\"truncated\":true") ? "truncated" : "whole");
    inc_string_free(report);
    inc_snapshot_free(snap);

    if (argc == 1) {
        const char *s = getenv("INC_EXAMPLE_WATCH_S");
        const char *m = getenv("INC_EXAMPLE_WATCH_MODE");
        watch(ctx, s ? atoi(s) : 0, m && strcmp(m, "thread") == 0);
    }
    inc_context_free(ctx);
    return 0;
}
