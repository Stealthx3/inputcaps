// SPDX-License-Identifier: MIT OR Apache-2.0
// Relicensed MIT OR Apache-2.0 for InputCaps by AudioCaps' copyright holder (2026-12-18); AudioCaps itself is LGPL-2.1-or-later.
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-ffi/build.rs; renamed for InputCaps.
//! Sets the shared library's soname to `libinputcaps.so.<ABI major>`.

fn main() {
    // Keep in step with INC_ABI_VERSION in src/lib.rs.
    println!("cargo:rustc-cdylib-link-arg=-Wl,-soname,libinputcaps.so.1");
    println!("cargo:rerun-if-changed=build.rs");
}
