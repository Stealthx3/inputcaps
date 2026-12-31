// SPDX-License-Identifier: LGPL-2.1-or-later AND MIT
//! The few declarations of Microsoft's GameInput API, version 3, that InputCaps calls. Written by
//! hand after `include/v3/GameInput.h` of <https://github.com/microsoftconnect/GameInput>, which is
//! under the MIT License; its notice:
//!
//! Copyright (c) Microsoft Corporation.
//!
//! This file is licensed under the MIT License.
//!
//! Permission is hereby granted, free of charge, to any person obtaining a copy
//! of this software and associated documentation files (the "Software"), to deal
//! in the Software without restriction, including without limitation the rights
//! to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
//! copies of the Software, and to permit persons to whom the Software is
//! furnished to do so, subject to the following conditions:
//!
//! The above copyright notice and this permission notice shall be included in all
//! copies or substantial portions of the Software.
//!
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
//! IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
//! FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
//! AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
//! LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
//! OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
//! SOFTWARE.
//!
//! Interfaces are tables of functions in a fixed order, so a method that isn't called still takes
//! its place. The checks at the end compare sizes and offsets with the header's at compile time.
//! **They only prove that this file says what was read from the header; that a runtime really
//! behaves so, only a real runtime can prove.**

use std::ffi::c_void;

/// `HRESULT`: negative is a failure.
pub(super) type Hresult = i32;
/// `E_NOINTERFACE`: a runtime that doesn't know the interface asked for.
pub(super) const E_NOINTERFACE: Hresult = 0x8000_4002_u32 as i32;

/// `GameInputKind`: every kind of game controller, no keyboards, mice or sensors. Controller (axes,
/// buttons, switches) 0xe, arcade stick 0x10000, flight stick 0x20000, gamepad 0x40000 and racing
/// wheel 0x80000.
pub(super) const CONTROLLER_KINDS: u32 = 0x000f_000e;
/// `GameInputDeviceConnected`.
pub(super) const STATUS_CONNECTED: u32 = 1;
/// `GameInputBlockingEnumeration`: registering returns once every device has been handed over.
pub(super) const BLOCKING_ENUMERATION: i32 = 2;

/// An interface id, laid out as Windows' `GUID`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

impl Guid {
    /// Lower case without braces, as container ids are written everywhere here.
    pub(super) fn text(&self) -> String {
        let d = self.data4;
        let tail: String = d[2..].iter().map(|x| format!("{x:02x}")).collect();
        format!(
            "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{tail}",
            self.data1, self.data2, self.data3, d[0], d[1]
        )
    }
}

/// `IID_IGameInput` of version 3.
pub(super) const IID_IGAMEINPUT_V3: Guid = Guid {
    data1: 0x20ef_c1c7,
    data2: 0x5d9a,
    data3: 0x43ba,
    data4: [0xb2, 0x6f, 0xb8, 0x07, 0xfa, 0x48, 0x60, 0x9c],
};

/// `GameInputInitialize`, the runtime's export.
pub(super) type GameInputInitialize =
    unsafe extern "system" fn(iid: *const Guid, out: *mut *mut c_void) -> Hresult;

/// `GameInputDeviceCallback`.
pub(super) type DeviceCallback = unsafe extern "system" fn(
    token: u64,
    context: *mut c_void,
    device: *mut GameInputDevice,
    timestamp: u64,
    current_status: u32,
    previous_status: u32,
);

/// A method that isn't called: only its place counts.
type Unused = *const c_void;

/// `IGameInput`.
#[repr(C)]
pub(super) struct GameInput {
    pub vtbl: *const GameInputVtbl,
}

/// `IGameInput`'s functions, up to the last one called. Reading input, focus policy and aggregate
/// devices are never called.
#[repr(C)]
pub(super) struct GameInputVtbl {
    query_interface: Unused,
    add_ref: Unused,
    pub release: unsafe extern "system" fn(this: *mut GameInput) -> u32,
    get_current_timestamp: Unused,
    get_current_reading: Unused,
    get_next_reading: Unused,
    get_previous_reading: Unused,
    register_reading_callback: Unused,
    pub register_device_callback: unsafe extern "system" fn(
        this: *mut GameInput,
        device: *mut GameInputDevice,
        input_kind: u32,
        status_filter: u32,
        enumeration_kind: i32,
        context: *mut c_void,
        callback: DeviceCallback,
        token: *mut u64,
    ) -> Hresult,
    register_system_button_callback: Unused,
    register_keyboard_layout_callback: Unused,
    stop_callback: Unused,
    /// A C++ `bool`: one byte, 0 for false.
    pub unregister_callback: unsafe extern "system" fn(this: *mut GameInput, token: u64) -> u8,
}

/// `IGameInputDevice`.
#[repr(C)]
pub(super) struct GameInputDevice {
    pub vtbl: *const GameInputDeviceVtbl,
}

/// `IGameInputDevice`'s functions, up to the last one called. Rumble and force feedback come after
/// it and are never called.
#[repr(C)]
pub(super) struct GameInputDeviceVtbl {
    query_interface: Unused,
    add_ref: Unused,
    release: Unused,
    pub get_device_info: unsafe extern "system" fn(
        this: *mut GameInputDevice,
        info: *mut *const GameInputDeviceInfo,
    ) -> Hresult,
}

/// `GameInputDeviceInfo`. It belongs to the device and is only read while the device is held.
#[repr(C)]
pub(super) struct GameInputDeviceInfo {
    pub vendor_id: u16,
    pub product_id: u16,
    revision_number: u16,
    /// `GameInputUsage`: page and id.
    usage: [u16; 2],
    /// `GameInputVersion`: major, minor, build, revision.
    hardware_version: [u16; 4],
    firmware_version: [u16; 4],
    /// `APP_LOCAL_DEVICE_ID`.
    pub device_id: [u8; 32],
    device_root_id: [u8; 32],
    device_family: i32,
    supported_input: u32,
    supported_rumble_motors: u32,
    supported_system_buttons: u32,
    pub container_id: Guid,
    display_name: *const c_void,
    pnp_path: *const c_void,
    /// Keyboard, mouse, sensors, controller, arcade stick, flight stick, gamepad, racing wheel.
    kind_info: [*const c_void; 8],
    force_feedback_motor_count: u32,
    force_feedback_motor_info: *const c_void,
    input_report_count: u32,
    input_report_info: *const c_void,
    output_report_count: u32,
    output_report_info: *const c_void,
}

// The layout, as the header gives it for 64-bit Windows (and, up to the container id, for any).
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    let p = size_of::<usize>();
    assert!(size_of::<Guid>() == 16 && align_of::<Guid>() == 4);
    assert!(offset_of!(GameInputVtbl, release) == 2 * p);
    assert!(offset_of!(GameInputVtbl, register_device_callback) == 8 * p);
    assert!(offset_of!(GameInputVtbl, unregister_callback) == 12 * p);
    assert!(offset_of!(GameInputDeviceVtbl, get_device_info) == 3 * p);

    assert!(offset_of!(GameInputDeviceInfo, vendor_id) == 0);
    assert!(offset_of!(GameInputDeviceInfo, product_id) == 2);
    assert!(offset_of!(GameInputDeviceInfo, usage) == 6);
    assert!(offset_of!(GameInputDeviceInfo, hardware_version) == 10);
    assert!(offset_of!(GameInputDeviceInfo, device_id) == 26);
    assert!(offset_of!(GameInputDeviceInfo, device_root_id) == 58);
    assert!(offset_of!(GameInputDeviceInfo, device_family) == 92);
    assert!(offset_of!(GameInputDeviceInfo, supported_input) == 96);
    assert!(offset_of!(GameInputDeviceInfo, container_id) == 108);
    if p == 8 {
        assert!(offset_of!(GameInputDeviceInfo, display_name) == 128);
        assert!(offset_of!(GameInputDeviceInfo, kind_info) == 144);
        assert!(offset_of!(GameInputDeviceInfo, output_report_info) == 248);
        assert!(size_of::<GameInputDeviceInfo>() == 256);
    }
};
