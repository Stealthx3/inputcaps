// SPDX-License-Identifier: LGPL-2.1-or-later
// Does an app crash that unloads libinputcaps.so while a probe's thread still runs?
//   unload-test LIB CAPTURE [thread]
// CAPTURE is a capture whose etc/os-release is a named pipe, so the probe waits there until this program
// writes to it: after the library has been closed. With "thread" the library is used by a thread that has
// ended by then, so nothing of the app's own can keep it loaded. Run by scripts/check-unload.sh.
#include <dlfcn.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static const char *lib, *capture;

static int mapped(void) {
    char line[4096];
    int n = 0;
    FILE *f = fopen("/proc/self/maps", "r");
    while (f && fgets(line, sizeof line, f)) n += strstr(line, "libinputcaps") != NULL;
    if (f) fclose(f);
    return n;
}

static int threads(void) {
    char line[256];
    int n = -1;
    FILE *f = fopen("/proc/self/status", "r");
    while (f && fgets(line, sizeof line, f))
        if (sscanf(line, "Threads: %d", &n) == 1) break;
    if (f) fclose(f);
    return n;
}

static void *symbol(void *h, const char *name) {
    void *p = dlsym(h, name);
    if (!p) {
        fprintf(stderr, "%s\n", dlerror());
        exit(2);
    }
    return p;
}

static void *use(void *unused) {
    (void)unused;
    void *h = dlopen(lib, RTLD_NOW | RTLD_LOCAL);
    if (!h) {
        fprintf(stderr, "%s\n", dlerror());
        exit(2);
    }
    void *(*context_new)(const char *);
    void *(*probe)(void *, const char *, const char *);
    void (*context_free)(void *), (*snapshot_free)(void *);
    *(void **)&context_new = symbol(h, "inc_context_new_fixture");
    *(void **)&probe = symbol(h, "inc_probe");
    *(void **)&context_free = symbol(h, "inc_context_free");
    *(void **)&snapshot_free = symbol(h, "inc_snapshot_free");
    void *c = context_new(capture);
    if (!c) {
        fprintf(stderr, "no context\n");
        exit(2);
    }
    void *s = probe(c, NULL, "{\"deadline_ms\":50}");
    snapshot_free(s);
    context_free(c);
    const int running = threads();
    const int closed = dlclose(h);
    printf("threads at dlclose %d, dlclose %d, ", running, closed);
    return NULL;
}

int main(int argc, char **argv) {
    if (argc < 3) return 2;
    lib = argv[1];
    capture = argv[2];
    if (argc > 3) {
        pthread_t t;
        if (pthread_create(&t, NULL, use, NULL) || pthread_join(t, NULL)) return 2;
    } else {
        use(NULL);
    }
    // The main thread and the probe's: without the second there is nothing to test.
    const int left = threads();
    printf("then %d, library %s, ", left, mapped() ? "still mapped" : "gone");
    fflush(stdout);
    if (left < 2) {
        printf("the probe had ended: nothing tested\n");
        return 3;
    }
    char pipe_path[4096];
    snprintf(pipe_path, sizeof pipe_path, "%s/root/etc/os-release", capture);
    const int fd = open(pipe_path, O_WRONLY | O_NONBLOCK);
    if (fd < 0 || write(fd, "ID=test\n", 8) != 8) {
        printf("nobody reads the pipe: nothing tested\n");
        return 3;
    }
    close(fd);
    for (int i = 0; i < 50 && threads() > 1; i++) usleep(100000);
    printf("in the end %d, library %s: no crash\n", threads(), mapped() ? "still mapped" : "gone");
    return threads() > 1 ? 4 : 0;
}
