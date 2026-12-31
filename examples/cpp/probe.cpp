// SPDX-License-Identifier: LGPL-2.1-or-later
// InputCaps from C++: the C header with small RAII owners; output identical to examples/c.
// Build: c++ -std=c++17 -Iinclude examples/cpp/probe.cpp -Ltarget/release -linputcaps -o probe-cpp
// Run:   LD_LIBRARY_PATH=target/release ./probe-cpp [fixture-dir]
// Windows, with the release zip's files in one folder: cl /std:c++17 /EHsc /I. probe.cpp inputcaps.lib
#include <cstdio>
#include <memory>
#include <stdexcept>
#include <string>

#include "inputcaps.h"

namespace {

struct Free {
    void operator()(inc_context *c) const { inc_context_free(c); }
    void operator()(inc_snapshot *s) const { inc_snapshot_free(s); }
    void operator()(char *s) const { inc_string_free(s); }
};
using Context = std::unique_ptr<inc_context, Free>;
using Snapshot = std::unique_ptr<inc_snapshot, Free>;
using Owned = std::unique_ptr<char, Free>;

template <typename T> T check(T handle, const char *what) {
    if (!handle) throw std::runtime_error(std::string(what) + ": " + inc_last_error());
    return handle;
}

std::string take(char *s) { // copies an owned string and frees it; "" for NULL
    Owned o(s);
    return o ? std::string(o.get()) : std::string();
}

} // namespace

int main(int argc, char **argv) try {
    std::printf("abi %u\nversion %s\nschema %s\n", inc_abi_version(), inc_version(), inc_schema_version());
    Context ctx(check(argc > 1 ? inc_context_new_fixture(argv[1]) : inc_context_new(), "context"));
    Snapshot snap(check(inc_probe(ctx.get(), nullptr, "{\"deadline_ms\":0}"), "probe"));
    size_t n = inc_snapshot_device_count(snap.get());
    std::printf("generation %llu\ndevices %zu\n",
                static_cast<unsigned long long>(inc_snapshot_generation(snap.get())), n);
    for (size_t i = 0; i < n; i++) {
        const char *id = inc_snapshot_device_id(snap.get(), i);
        std::printf("%s device_bytes %zu\n", id, take(inc_snapshot_device_json(snap.get(), id)).size());
    }
    std::printf("findings_bytes %zu\n", take(inc_snapshot_findings_json(snap.get())).size());
    std::printf("report_bytes %zu\n", take(inc_snapshot_report_json(snap.get(), 0)).size());
    char *capped = inc_snapshot_report_json(snap.get(), 4096);
    const bool too_large = capped == nullptr;
    const std::string r = take(capped);
    std::printf("report_4k %s\n", too_large ? "too-large"
                                   : r.find("\"truncated\":true") != std::string::npos ? "truncated"
                                                                                        : "whole");
    return 0;
} catch (const std::exception &e) {
    std::fprintf(stderr, "%s\n", e.what());
    return 1;
}
