// SPDX-License-Identifier: MIT OR Apache-2.0
//! InputCaps parsers: pure functions over bytes and text. No I/O, so every parser can be fuzzed
//! directly (see `fuzz/`).
//!
//! - [`os_release`] — `/etc/os-release`.
//! - [`cec`] — CEC message payloads.
//! - [`ids`] — the CEC vendor name table.
//! - [`uevent`] — sysfs `uevent` files and udev database entries (`KEY=value` lines).
//!
//! Phase 2 adds the evdev capability bitmaps, phase 3 HID report descriptors and the SDL mapping
//! database, phase 4 rc-core protocols and LIRC configuration.
//!
//! Parsers never panic on any input; malformed input yields an error, `None`, or a partial result.

pub mod cec;
pub mod ids;
pub mod os_release;
pub mod uevent;
