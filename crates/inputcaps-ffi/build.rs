// SPDX-License-Identifier: LGPL-2.1-or-later
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-ffi/build.rs; renamed for InputCaps.
//! Sets the shared library's soname to `libinputcaps.so.<ABI major>`.

fn main() {
    // Keep in step with INC_ABI_VERSION in src/lib.rs.
    println!("cargo:rustc-cdylib-link-arg=-Wl,-soname,libinputcaps.so.1");
    println!("cargo:rerun-if-changed=build.rs");
}
