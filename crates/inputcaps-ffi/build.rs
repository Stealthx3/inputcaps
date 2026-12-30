// SPDX-License-Identifier: MIT OR Apache-2.0
// Relicensed MIT OR Apache-2.0 for InputCaps by AudioCaps' copyright holder (2026-12-18); AudioCaps itself is LGPL-2.1-or-later.
// Copied from AudioCaps main (commit 6f0fa63) crates/audiocaps-ffi/build.rs; renamed for InputCaps.
//! Sets the shared library's soname to `libinputcaps.so.<ABI major>` on Linux, when the `soname`
//! feature is on (the default).
//!
//! Cargo passes a dependency's `rustc-cdylib-link-arg` on to every cdylib that links it, so a
//! library that links this crate (IceCaps) would get our soname as well; it turns the feature off
//! with `default-features = false`.

fn main() {
    // Keep in step with INC_ABI_VERSION in src/lib.rs. The target, not the host, decides.
    let linux = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux");
    if linux && std::env::var_os("CARGO_FEATURE_SONAME").is_some() {
        println!("cargo:rustc-cdylib-link-arg=-Wl,-soname,libinputcaps.so.1");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
