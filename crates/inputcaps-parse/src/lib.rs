// SPDX-License-Identifier: MIT OR Apache-2.0
//! InputCaps parsers: pure functions over bytes and text. No I/O, so every parser can be fuzzed
//! directly (see `fuzz/`).
//!
//! - [`os_release`] — `/etc/os-release`.
//! - [`cec`] — CEC message payloads.
//! - [`ids`] — the CEC vendor name table.
//! - [`uevent`] — sysfs `uevent` files and udev database entries (`KEY=value` lines).
//! - [`evdev`] — evdev capability bitmaps as sysfs prints them, and the names of their codes.
//!
//! Phase 3 adds HID report descriptors and the SDL mapping
//! database, phase 4 rc-core protocols and LIRC configuration.
//!
//! Parsers never panic on any input; malformed input yields an error, `None`, or a partial result.

pub mod cec;
pub mod evdev;
pub mod hid;
pub mod ids;
pub mod lirc;
pub mod os_release;
pub mod rc;
pub mod sdl;
pub mod uevent;
