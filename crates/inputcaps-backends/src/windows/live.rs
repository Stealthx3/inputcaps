// SPDX-License-Identifier: LGPL-2.1-or-later
//! The reads behind [`super`]. Lists and capabilities only: see the parent module for what is never
//! done here.

#![allow(unsafe_code)]

use std::ffi::{OsString, c_void};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak, mpsc};
use std::time::{Duration, Instant};

use windows::Gaming::Input::RawGameController;
use windows::Wdk::System::SystemServices::RtlGetVersion;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_DEVICE_NOT_CONNECTED, ERROR_SUCCESS, HANDLE, HMODULE,
};
use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TokenIsAppContainer};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
};
use windows::Win32::System::Com::CoIncrementMTAUsage;
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleFileNameW,
    GetModuleHandleExW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::ProcessStatus::K32EnumProcessModules;
use windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6432KEY, RegGetValueW,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::SystemInformation::{GetSystemDirectoryW, OSVERSIONINFOW};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, OpenProcessToken};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
use windows::Win32::UI::Input::XboxController::{
    XINPUT_BATTERY_INFORMATION, XINPUT_CAPABILITIES, XINPUT_CAPS_FFB_SUPPORTED,
    XINPUT_CAPS_WIRELESS,
};
use windows::Win32::UI::Input::{
    GetRawInputDeviceInfoW, GetRawInputDeviceList, RAW_INPUT_DEVICE_INFO_COMMAND,
    RAWINPUTDEVICELIST, RID_DEVICE_INFO, RIDI_DEVICEINFO, RIDI_DEVICENAME, RIDI_PREPARSEDDATA,
    RIM_TYPEKEYBOARD, RIM_TYPEMOUSE,
};
use windows::core::{PCSTR, PCWSTR, s, w};

use super::{
    Answer, GAMEINPUT_FILES, GameInputFacts, GameInputRuntime, GamingController, GamingInputFacts,
    HidCaps, KeyboardFacts, MouseFacts, OsVersion, RawDevice, RawInputFacts, RawKind, RuntimePlace,
    SystemFacts, XInputController, XInputFacts, XInputSlot, file_version, hex4, raw_list_hidden,
    runtime_place, usage_name, xinput_battery, xinput_subtype,
};

/// What a user32 raw-input call returns when it fails.
const FAILED: u32 = u32::MAX;
/// How long Windows.Gaming.Input's list may take to fill.
const GAMING_WAIT: Duration = Duration::from_secs(2);
/// How long a filled list must stay the same to count as complete.
const GAMING_SETTLE: Duration = Duration::from_millis(300);

/// An error as its text and its code: the text is in the system's language, the code isn't.
pub(super) fn described(e: &windows::core::Error) -> String {
    format!("{} ({:#010x})", e.message().trim(), e.code().0)
}

/// The calling thread's last error, described.
fn last_error() -> String {
    described(&windows::core::Error::from_thread())
}

pub(super) fn system() -> SystemFacts {
    let mut v = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: a correctly sized structure to fill.
    let version = unsafe { RtlGetVersion(&mut v) }
        .is_ok()
        .then_some(OsVersion {
            major: v.dwMajorVersion,
            minor: v.dwMinorVersion,
            build: v.dwBuildNumber,
        });
    SystemFacts {
        version,
        app_container: app_container(),
    }
}

fn app_container() -> Option<bool> {
    let mut token = HANDLE::default();
    // SAFETY: the current process' pseudo handle; `token` is closed below.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.ok()?;
    let (mut value, mut len) = (0u32, 0u32);
    // SAFETY: `value` is the DWORD this class fills, and its size is passed.
    let r = unsafe {
        GetTokenInformation(
            token,
            TokenIsAppContainer,
            Some((&raw mut value).cast::<c_void>()),
            size_of::<u32>() as u32,
            &mut len,
        )
    };
    // SAFETY: opened above, closed once.
    let _ = unsafe { CloseHandle(token) };
    r.ok().map(|()| value != 0)
}

/// The Remote Desktop session this process runs in (0 for services and SSH logins).
fn session_id() -> Option<u32> {
    let mut id = 0u32;
    // SAFETY: writes one u32 for this process's own id.
    unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut id) }
        .ok()
        .map(|()| id)
}

pub(super) fn raw_input() -> Answer<RawInputFacts> {
    match raw_list() {
        Ok(list) if let Some(detail) = raw_list_hidden(list.len(), session_id()) => {
            Answer::Unavailable { detail }
        }
        Ok(list) => Answer::Read {
            facts: RawInputFacts {
                devices: list.iter().map(raw_device).collect(),
            },
        },
        Err(e) => Answer::Unavailable {
            detail: format!("GetRawInputDeviceList: {e}"),
        },
    }
}

/// The devices in scope, from Raw Input and Plug and Play, and whether they could be read.
pub(super) fn devices(
    scope: &inputcaps_model::ProbeScope,
    at: u64,
    opts: &crate::ProbeOptions,
) -> (Vec<inputcaps_model::Device>, inputcaps_model::Availability) {
    use crate::runtime::Backend;
    use inputcaps_model::{AppApi, Availability, UnknownReason};
    match raw_list() {
        Err(e) => (
            vec![],
            Availability::Unknown {
                reason: UnknownReason::ReadError,
                detail: Some(format!("GetRawInputDeviceList: {e}")),
            },
        ),
        Ok(list) if let Some(detail) = raw_list_hidden(list.len(), session_id()) => (
            vec![],
            Availability::Unknown {
                reason: UnknownReason::NoSession,
                detail: Some(detail),
            },
        ),
        Ok(list) => {
            use super::devices::{ControllerApis, devices, wants_controller_apis, wants_xinput};
            let raw: Vec<RawDevice> = list.iter().map(raw_device).collect();
            // Windows.Gaming.Input only for a pad's paths, as it takes up to 2 s; XInput for an
            // Xbox-style pad's battery too.
            let x = wants_xinput(&raw, scope).then(xinput);
            // GameInput is started first, so the two wait side by side.
            let pads = wants_controller_apis(&raw, scope);
            let gi = (pads && scope.app_apis.includes(&AppApi::GameInput)).then(|| {
                super::gameinput_live::ask(opts.gameinput, opts.deadline(Backend::GameInput))
            });
            let g = pads.then(|| gaming_input(opts.deadline(Backend::GamingInput)));
            let gi = gi.map(super::gameinput_live::Asked::answer);
            let apis = ControllerApis {
                xinput: x.as_ref(),
                gaming_input: g.as_ref(),
                gameinput: gi.as_ref(),
            };
            (devices(&raw, &apis, scope, at), Availability::Read)
        }
    }
}

fn raw_list() -> Result<Vec<RAWINPUTDEVICELIST>, String> {
    let each = size_of::<RAWINPUTDEVICELIST>() as u32;
    // A device that arrives between the two calls makes the second fail; then ask again.
    for _ in 0..4 {
        let mut n = 0u32;
        // SAFETY: without a buffer the call only writes the count.
        if unsafe { GetRawInputDeviceList(None, &mut n, each) } == FAILED {
            return Err(last_error());
        }
        if n == 0 {
            return Ok(vec![]);
        }
        let mut list = vec![RAWINPUTDEVICELIST::default(); n as usize];
        // SAFETY: `list` holds `n` entries of the size passed.
        let got = unsafe { GetRawInputDeviceList(Some(list.as_mut_ptr()), &mut n, each) };
        if got != FAILED {
            list.truncate(got as usize);
            return Ok(list);
        }
    }
    Err(last_error())
}

fn raw_info(
    device: HANDLE,
    what: RAW_INPUT_DEVICE_INFO_COMMAND,
    out: *mut c_void,
    size: &mut u32,
) -> bool {
    // SAFETY: `out` is null or has room for `*size` units, as each caller states.
    let r = unsafe { GetRawInputDeviceInfoW(Some(device), what, Some(out), size) };
    r != FAILED
}

/// The device interface's name. The sizes of this query are in characters.
fn raw_name(device: HANDLE) -> Option<String> {
    let mut n = 0u32;
    raw_info(device, RIDI_DEVICENAME, std::ptr::null_mut(), &mut n);
    if n == 0 {
        return None;
    }
    let mut buf = vec![0u16; n as usize + 1];
    // `buf` has room for the `n` characters asked for.
    if !raw_info(device, RIDI_DEVICENAME, buf.as_mut_ptr().cast(), &mut n) {
        return None;
    }
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    (end > 0).then(|| String::from_utf16_lossy(&buf[..end]))
}

fn raw_device(entry: &RAWINPUTDEVICELIST) -> RawDevice {
    let kind = match entry.dwType {
        RIM_TYPEMOUSE => RawKind::Mouse,
        RIM_TYPEKEYBOARD => RawKind::Keyboard,
        _ => RawKind::Hid,
    };
    let name = raw_name(entry.hDevice);
    let mut d = RawDevice::from_interface(kind, name.as_deref());
    d.pnp = name.as_deref().map(pnp::place);
    let mut info = RID_DEVICE_INFO {
        cbSize: size_of::<RID_DEVICE_INFO>() as u32,
        ..Default::default()
    };
    let mut size = info.cbSize;
    // `info` has the size passed.
    if !raw_info(
        entry.hDevice,
        RIDI_DEVICEINFO,
        (&raw mut info).cast(),
        &mut size,
    ) {
        d.error = Some(format!("GetRawInputDeviceInfo: {}", last_error()));
        return d;
    }
    match kind {
        RawKind::Mouse => {
            // SAFETY: the entry's type says which member was filled.
            let m = unsafe { info.Anonymous.mouse };
            d.mouse = Some(MouseFacts {
                buttons: m.dwNumberOfButtons,
                sample_rate: Some(m.dwSampleRate).filter(|r| *r > 0),
                horizontal_wheel: m.fHasHorizontalWheel.as_bool(),
            });
        }
        RawKind::Keyboard => {
            // SAFETY: as above.
            let k = unsafe { info.Anonymous.keyboard };
            d.keyboard = Some(KeyboardFacts {
                kind: k.dwType,
                subtype: k.dwSubType,
                function_keys: k.dwNumberOfFunctionKeys,
                indicators: k.dwNumberOfIndicators,
                keys: k.dwNumberOfKeysTotal,
            });
        }
        RawKind::Hid => {
            // SAFETY: as above.
            let h = unsafe { info.Anonymous.hid };
            // The HID attributes are the device's own words; they win over the name's.
            d.vendor_id = u16::try_from(h.dwVendorId).ok().map(hex4);
            d.product_id = u16::try_from(h.dwProductId).ok().map(hex4);
            d.version = u16::try_from(h.dwVersionNumber).ok().map(hex4);
            d.usage_page = Some(h.usUsagePage);
            d.usage = Some(h.usUsage);
            d.usage_name = usage_name(h.usUsagePage, h.usUsage).map(String::from);
            match hid_caps(entry.hDevice) {
                Ok(c) => d.hid_caps = Some(c),
                Err(e) => d.hid_caps_error = Some(e),
            }
        }
    }
    d
}

/// A HID collection's capabilities from the preparsed data Raw Input keeps for it: no device is
/// opened, so nothing reaches the device. A failure names the call and its code.
fn hid_caps(device: HANDLE) -> Result<HidCaps, String> {
    use windows::Win32::Devices::HumanInterfaceDevice::{
        HIDP_BUTTON_CAPS, HIDP_CAPS, HIDP_REPORT_TYPE, HIDP_STATUS_SUCCESS, HIDP_VALUE_CAPS,
        HidP_Feature, HidP_GetButtonCaps, HidP_GetCaps, HidP_GetValueCaps, HidP_Input, HidP_Output,
        PHIDP_PREPARSED_DATA,
    };
    let raw = "GetRawInputDeviceInfo(RIDI_PREPARSEDDATA)";
    // The size of this query is in bytes.
    let mut n = 0u32;
    if !raw_info(device, RIDI_PREPARSEDDATA, std::ptr::null_mut(), &mut n) {
        return Err(format!("{raw}: {}", last_error()));
    }
    if n == 0 {
        return Err(format!("{raw}: no data"));
    }
    // hid.dll reads this as a structure, so it is kept in u64s (rounded up) for the alignment.
    let mut buf = vec![0u64; (n as usize).div_ceil(size_of::<u64>())];
    // `buf` has room for the `n` bytes asked for.
    if !raw_info(device, RIDI_PREPARSEDDATA, buf.as_mut_ptr().cast(), &mut n) {
        return Err(format!("{raw}: {}", last_error()));
    }
    let pp = PHIDP_PREPARSED_DATA(buf.as_ptr() as isize);
    let mut caps = HIDP_CAPS::default();
    // SAFETY: `pp` points at the preparsed data Windows just wrote: 8-byte aligned, as `buf` holds
    // u64s, and alive and unchanged for this function.
    let status = unsafe { HidP_GetCaps(pp, &mut caps) };
    if status != HIDP_STATUS_SUCCESS {
        return Err(format!("HidP_GetCaps: {:#010x}", status.0));
    }
    let mut vendor = caps.UsagePage >= 0xFF00;
    let mut ids = |kind: HIDP_REPORT_TYPE, buttons: u16, values: u16| -> Vec<u8> {
        let mut out = vec![];
        let mut b = vec![HIDP_BUTTON_CAPS::default(); buttons as usize];
        let mut bn = buttons;
        // SAFETY: `b` holds `bn` entries; `pp` as above.
        if bn > 0
            && unsafe { HidP_GetButtonCaps(kind, b.as_mut_ptr(), &mut bn, pp) }
                == HIDP_STATUS_SUCCESS
        {
            for c in &b[..bn as usize] {
                out.push(c.ReportID);
                vendor |= c.UsagePage >= 0xFF00;
            }
        }
        let mut v = vec![HIDP_VALUE_CAPS::default(); values as usize];
        let mut vn = values;
        // SAFETY: `v` holds `vn` entries; `pp` as above.
        if vn > 0
            && unsafe { HidP_GetValueCaps(kind, v.as_mut_ptr(), &mut vn, pp) }
                == HIDP_STATUS_SUCCESS
        {
            for c in &v[..vn as usize] {
                out.push(c.ReportID);
                vendor |= c.UsagePage >= 0xFF00;
            }
        }
        out.sort_unstable();
        out.dedup();
        // Report id 0 means the collection uses no ids.
        out.retain(|id| *id != 0);
        out
    };
    let input_ids = ids(
        HidP_Input,
        caps.NumberInputButtonCaps,
        caps.NumberInputValueCaps,
    );
    let output_ids = ids(
        HidP_Output,
        caps.NumberOutputButtonCaps,
        caps.NumberOutputValueCaps,
    );
    let feature_ids = ids(
        HidP_Feature,
        caps.NumberFeatureButtonCaps,
        caps.NumberFeatureValueCaps,
    );
    Ok(HidCaps {
        usage_page: caps.UsagePage,
        usage: caps.Usage,
        input_bytes: caps.InputReportByteLength,
        output_bytes: caps.OutputReportByteLength,
        feature_bytes: caps.FeatureReportByteLength,
        input_ids,
        output_ids,
        feature_ids,
        vendor_defined: vendor,
    })
}

type GetCapabilities = unsafe extern "system" fn(u32, u32, *mut XINPUT_CAPABILITIES) -> u32;
type GetBattery = unsafe extern "system" fn(u32, u8, *mut XINPUT_BATTERY_INFORMATION) -> u32;

/// XInput is loaded when asked for, from the system directory only, so InputCaps starts on an
/// edition of Windows without it. It stays loaded: other code in the app may be using it.
fn xinput_library() -> Result<(&'static str, HMODULE), String> {
    let mut why = String::new();
    for (name, wide) in [
        ("xinput1_4.dll", w!("xinput1_4.dll")),
        ("xinput9_1_0.dll", w!("xinput9_1_0.dll")),
    ] {
        // SAFETY: a constant, terminated name.
        match unsafe { LoadLibraryExW(wide, None, LOAD_LIBRARY_SEARCH_SYSTEM32) } {
            Ok(m) => return Ok((name, m)),
            Err(e) => why = format!("{name}: {}", described(&e)),
        }
    }
    Err(why)
}

fn symbol(module: HMODULE, name: PCSTR) -> Option<unsafe extern "system" fn() -> isize> {
    // SAFETY: a module that stays loaded and a terminated name.
    unsafe { GetProcAddress(module, name) }
}

pub(super) fn xinput() -> Answer<XInputFacts> {
    super::gameinput_live::note_loaded();
    let (library, module) = match xinput_library() {
        Ok(m) => m,
        Err(detail) => return Answer::Unavailable { detail },
    };
    let Some(caps) = symbol(module, s!("XInputGetCapabilities")) else {
        return Answer::Unavailable {
            detail: format!("{library} has no XInputGetCapabilities"),
        };
    };
    // SAFETY: the documented signature of XInputGetCapabilities.
    let caps: GetCapabilities = unsafe { std::mem::transmute(caps) };
    // xinput9_1_0.dll has no battery query.
    let battery: Option<GetBattery> = symbol(module, s!("XInputGetBatteryInformation"))
        // SAFETY: the documented signature of XInputGetBatteryInformation.
        .map(|f| unsafe { std::mem::transmute(f) });
    Answer::Read {
        facts: XInputFacts {
            library: library.into(),
            slots: (0..4).map(|i| xinput_slot(i, caps, battery)).collect(),
        },
    }
}

fn xinput_slot(slot: u32, caps: GetCapabilities, battery: Option<GetBattery>) -> XInputSlot {
    let mut out = XInputSlot {
        slot,
        ..Default::default()
    };
    let mut c = XINPUT_CAPABILITIES::default();
    // SAFETY: a slot number in range, no flags, and a structure to fill.
    let r = unsafe { caps(slot, 0, &mut c) };
    if r == ERROR_DEVICE_NOT_CONNECTED.0 {
        return out;
    }
    if r != ERROR_SUCCESS.0 {
        out.error = Some(format!("XInputGetCapabilities: error {r}"));
        return out;
    }
    out.connected = true;
    let query = "XInputGetBatteryInformation";
    let (battery, battery_error) = match battery {
        None => (None, Some(format!("this XInput library has no {query}"))),
        Some(f) => {
            let mut b = XINPUT_BATTERY_INFORMATION::default();
            // SAFETY: as above; 0 asks for the controller, not its headset.
            let r = unsafe { f(slot, 0, &mut b) };
            if r == ERROR_SUCCESS.0 {
                (xinput_battery(b.BatteryType.0, b.BatteryLevel.0), None)
            } else if r == ERROR_DEVICE_NOT_CONNECTED.0 {
                let why = format!("{query}: error {r}, the controller went away meanwhile");
                (None, Some(why))
            } else {
                (None, Some(format!("{query}: error {r}")))
            }
        }
    };
    out.controller = Some(XInputController {
        subtype: xinput_subtype(c.SubType.0).into(),
        wireless: c.Flags.0 & XINPUT_CAPS_WIRELESS.0 != 0,
        force_feedback: c.Flags.0 & XINPUT_CAPS_FFB_SUPPORTED.0 != 0,
        rumble_motors: [
            c.Vibration.wLeftMotorSpeed != 0,
            c.Vibration.wRightMotorSpeed != 0,
        ],
        buttons: c.Gamepad.wButtons.0,
        battery,
        battery_error,
    });
    out
}

/// Keeps the library this code is in (`inputcaps.dll`, or the app itself) loaded until the process
/// ends. For threads that aren't waited for: one may outlast the probe and the app's use of InputCaps,
/// and it must not return into code that is gone.
pub(crate) fn keep_own_code() -> Result<(), String> {
    let here = PCWSTR(keep_own_code as *const u16);
    let mut m = HMODULE::default();
    // SAFETY: with this flag the "name" is an address in the library asked for; it isn't read.
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_PIN | GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
            here,
            &mut m,
        )
    }
    .map_err(|e| format!("GetModuleHandleEx: {}", described(&e)))
}

/// Keeps COM's multithreaded apartment until the process ends. Windows.Gaming.Input goes on working in
/// the background after a list was read, above all when a pad comes or goes. Once the last thread
/// leaves the apartment, COM unloads the libraries that work runs in, and the process crashes
/// (seen on Windows 11, build 26200: `inputcaps watch` while a pad was unplugged).
fn keep_apartment() -> Result<(), String> {
    static KEPT: Mutex<bool> = Mutex::new(false);
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if !*kept {
        // SAFETY: no arguments; the cookie is dropped because the usage is never given back.
        unsafe { CoIncrementMTAUsage() }
            .map_err(|e| format!("CoIncrementMTAUsage: {}", described(&e)))?;
        *kept = true;
    }
    Ok(())
}

/// Runs on its own thread: the app's thread keeps its COM apartment, and a WinRT call that never
/// returns can't hold it up.
/// Windows.Gaming.Input's list, watched for at most `wait` (and never past two seconds).
pub(super) fn gaming_input(wait: Option<Duration>) -> Answer<GamingInputFacts> {
    super::gameinput_live::note_loaded();
    if let Err(detail) = keep_own_code().and_then(|()| keep_apartment()) {
        return Answer::Unavailable { detail };
    }
    let wait = wait.map_or(GAMING_WAIT, |w| w.min(GAMING_WAIT));
    // Past its deadline: a short one counts as a list cut short.
    let late = |watched: Duration| {
        if wait < GAMING_WAIT {
            Answer::Read {
                facts: GamingInputFacts {
                    controllers: vec![],
                    watched_ms: watched.as_millis() as u64,
                    cut_short: true,
                },
            }
        } else {
            Answer::Unavailable {
                detail: "Windows.Gaming.Input didn't answer in time".into(),
            }
        }
    };
    if !room(&GAMING_LEFT) {
        return late(Duration::ZERO);
    }
    let running = Arc::new(());
    let thread = Arc::downgrade(&running);
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("inputcaps-gaming-input".into())
        .spawn(move || {
            // SAFETY: paired with RoUninitialize below when it succeeds.
            // An error becomes its text and code here, before RoUninitialize: nothing WinRT
            // crosses to the caller's thread.
            let r = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
                .map_err(|e| described(&e))
                .and_then(|()| {
                    let r = gaming_controllers(wait).map_err(|e| described(&e));
                    // SAFETY: the matching call; every WinRT object is gone by now.
                    unsafe { RoUninitialize() };
                    r
                });
            let _ = tx.send(r);
            drop(running);
        });
    if let Err(e) = spawned {
        return Answer::Unavailable {
            detail: format!("couldn't start the reader: {e}"),
        };
    }
    // A short deadline isn't waited out: past it the list counts as cut short. The thread is
    // left to finish on its own.
    let grace = if wait < GAMING_WAIT {
        Duration::from_millis(50)
    } else {
        Duration::from_secs(3)
    };
    match rx.recv_timeout(wait + grace) {
        Ok(Ok(facts)) => Answer::Read { facts },
        Ok(Err(e)) => Answer::Unavailable {
            detail: format!("Windows.Gaming.Input: {e}"),
        },
        // A panic in the reader, not a slow system.
        Err(mpsc::RecvTimeoutError::Disconnected) => Answer::Unavailable {
            detail: "the reader ended without an answer (a bug in InputCaps)".into(),
        },
        Err(mpsc::RecvTimeoutError::Timeout) => {
            GAMING_LEFT
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(thread);
            late(wait)
        }
    }
}

/// Threads that passed their deadline, until they end.
type LeftBehind = Mutex<Vec<Weak<()>>>;
static GAMING_LEFT: LeftBehind = Mutex::new(Vec::new());
/// How many of them there may be before Windows.Gaming.Input isn't asked again: a call that never
/// returns would cost a thread per probe.
const MAX_LEFT: usize = 4;

/// Whether another thread may be started.
fn room(left: &LeftBehind) -> bool {
    let mut left = left.lock().unwrap_or_else(PoisonError::into_inner);
    left.retain(|t| t.strong_count() > 0);
    left.len() < MAX_LEFT
}

fn gaming_controllers(wait: Duration) -> windows::core::Result<GamingInputFacts> {
    let start = Instant::now();
    let mut count = RawGameController::RawGameControllers()?.Size()?;
    let mut since = start;
    while start.elapsed() < wait && (count == 0 || since.elapsed() < GAMING_SETTLE) {
        std::thread::sleep(Duration::from_millis(50));
        let now = RawGameController::RawGameControllers()?.Size()?;
        if now != count {
            (count, since) = (now, Instant::now());
        }
    }
    // Stopped by the deadline rather than by the list settling (or the full two seconds).
    let cut_short = wait < GAMING_WAIT && (count == 0 || since.elapsed() < GAMING_SETTLE);
    let list = RawGameController::RawGameControllers()?;
    let watched_ms = start.elapsed().as_millis() as u64;
    let mut controllers = vec![];
    for i in 0..list.Size()? {
        // One that is unplugged meanwhile is left out.
        let Ok(c) = list.GetAt(i) else { continue };
        controllers.push(GamingController {
            name: c
                .DisplayName()
                .ok()
                .map(|n| n.to_string_lossy())
                .filter(|n| !n.is_empty()),
            vendor_id: c.HardwareVendorId().ok().map(hex4),
            product_id: c.HardwareProductId().ok().map(hex4),
            axes: c.AxisCount().ok(),
            buttons: c.ButtonCount().ok(),
            switches: c.SwitchCount().ok(),
            wireless: c.IsWireless().ok(),
            force_feedback_motors: c.ForceFeedbackMotors().and_then(|m| m.Size()).ok(),
        });
    }
    Ok(GamingInputFacts {
        controllers,
        watched_ms,
        cut_short,
    })
}

/// The system directory. A buffer that is too small gets the size Windows asks for (that return
/// isn't an error, so the last error would say nothing); 0 is the failure.
pub(super) fn system_directory() -> Option<PathBuf> {
    let mut buf = vec![0u16; 260];
    for _ in 0..2 {
        // SAFETY: the call writes at most the buffer's length.
        let n = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
        if n == 0 {
            return None;
        }
        if n < buf.len() {
            return Some(PathBuf::from(String::from_utf16_lossy(&buf[..n])));
        }
        // `n` is the size needed, the terminating NUL included.
        buf = vec![0u16; n];
    }
    None
}

/// The copies of GameInput's runtime, with their paths. Files and the process' module list only:
/// nothing is loaded, and no GameInput service is started.
pub(super) fn runtime_files() -> Result<Vec<(GameInputRuntime, PathBuf)>, String> {
    let system =
        system_directory().ok_or_else(|| format!("GetSystemDirectory: {}", last_error()))?;
    let app = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from));
    let redist = redistributable_directory();
    // Only names that can be one of the two, also in their short form: a look at every module's file
    // would cost too much.
    let modules: Vec<(PathBuf, PathBuf)> = loaded_modules()?
        .into_iter()
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with("gamein"))
        })
        .map(|p| (real_path(&p), p))
        .collect();
    let text = |p: &Path| real_path(p).to_string_lossy().into_owned();
    let (system_text, app_text, redist_text) = (
        text(&system),
        app.as_deref().map(text),
        redist.as_deref().map(text),
    );
    let mut out: Vec<(GameInputRuntime, PathBuf)> = vec![];
    for file in GAMEINPUT_FILES {
        let loaded: Vec<&PathBuf> = modules
            .iter()
            .filter(|(real, _)| {
                real.file_name()
                    .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(file))
            })
            .map(|(_, p)| p)
            .collect();
        let mut paths: Vec<PathBuf> = [Some(&system), redist.as_ref(), app.as_ref()]
            .into_iter()
            .flatten()
            .map(|dir| dir.join(file))
            .filter(|p| p.exists())
            .collect();
        paths.extend(loaded.iter().map(|p| (*p).clone()));
        for path in paths {
            if out.iter().any(|(_, p)| same_path(p, &path)) {
                continue;
            }
            // A loaded one by the path Windows knows it by.
            let in_use = loaded.iter().find(|l| same_path(l, &path));
            let path = in_use.map_or(path, |l| (*l).clone());
            let (version, version_error) = match module_version(&path) {
                Ok(v) => (Some(v), None),
                Err(e) => (None, Some(e)),
            };
            let runtime = GameInputRuntime {
                file: file.into(),
                place: runtime_place(
                    &text(path.parent().unwrap_or(&path)),
                    app_text.as_deref(),
                    &system_text,
                    redist_text.as_deref(),
                ),
                loaded: in_use.is_some(),
                version,
                version_error,
            };
            out.push((runtime, path));
        }
    }
    Ok(out)
}

/// Which copies of GameInput's runtime are there.
pub(super) fn gameinput() -> Answer<GameInputFacts> {
    match runtime_files() {
        Err(detail) => Answer::Unavailable { detail },
        Ok(files) => {
            let runtimes: Vec<GameInputRuntime> = files.into_iter().map(|(r, _)| r).collect();
            let system = |file: &str| {
                runtimes
                    .iter()
                    .any(|r| r.file == file && r.place == RuntimePlace::System)
            };
            Answer::Read {
                facts: GameInputFacts {
                    inbox_runtime: system(GAMEINPUT_FILES[0]),
                    redistributable_in_system_directory: system(GAMEINPUT_FILES[1]),
                    runtimes,
                    loaded_by_other_apis: None,
                },
            }
        }
    }
}

/// The copies loaded now that weren't in `before`; `None` when that can't be read.
pub(super) fn newly_loaded(before: &[GameInputRuntime]) -> Option<Vec<String>> {
    let mut old: Vec<&GameInputRuntime> = before.iter().filter(|b| b.loaded).collect();
    let mut new = vec![];
    for (r, _) in runtime_files().ok()?.into_iter().filter(|(r, _)| r.loaded) {
        let was = |b: &&GameInputRuntime| {
            b.file == r.file && b.place == r.place && b.version == r.version
        };
        match old.iter().position(was) {
            Some(i) => {
                old.remove(i);
            }
            None => new.push(r.file),
        }
    }
    Some(new)
}

/// Whether two paths name the same file: short names, a `\\?\` prefix and links count as what they
/// stand for, and Windows' paths don't tell upper from lower case.
pub(super) fn same_path(a: &Path, b: &Path) -> bool {
    let key = |p: &Path| real_path(p).to_string_lossy().to_lowercase();
    a == b || key(a) == key(b)
}

/// The one full path of an existing file or folder; the path itself when that can't be read. Only to
/// compare: a library is loaded by the path it was found with.
fn real_path(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.into())
}

/// The paths of every library this process has loaded. Listed rather than asked for by name, as two
/// copies can have the same name.
fn loaded_modules() -> Result<Vec<PathBuf>, String> {
    let mut modules = vec![HMODULE::default(); 512];
    // The list can grow between two calls.
    for _ in 0..8 {
        let mut needed = 0u32;
        // SAFETY: the pseudo handle of this process, and a buffer of the size given.
        let ok = unsafe {
            K32EnumProcessModules(
                GetCurrentProcess(),
                modules.as_mut_ptr(),
                size_of_val(modules.as_slice()) as u32,
                &mut needed,
            )
        };
        if !ok.as_bool() {
            return Err(format!("EnumProcessModules: {}", last_error()));
        }
        let n = needed as usize / size_of::<HMODULE>();
        if n <= modules.len() {
            modules.truncate(n);
            return Ok(modules.into_iter().filter_map(module_path).collect());
        }
        modules = vec![HMODULE::default(); n + 64];
    }
    Err("EnumProcessModules: the list kept growing".into())
}

/// A loaded library's file; `None` when it was let go meanwhile.
fn module_path(module: HMODULE) -> Option<PathBuf> {
    // Long enough for any path Windows gives.
    for size in [260, 32_768] {
        let mut buf = vec![0u16; size];
        // SAFETY: the call writes at most the buffer's length; it looks the handle up in the loader's
        // list and fails when it isn't there any more.
        let n = unsafe { GetModuleFileNameW(Some(module), &mut buf) } as usize;
        if n == 0 {
            return None;
        }
        if n < buf.len() {
            return Some(PathBuf::from(OsString::from_wide(&buf[..n])));
        }
    }
    None
}

/// The folder that the redistributable's installer has registered, where Microsoft's loader looks too.
/// Only administrators can write there.
fn redistributable_directory() -> Option<PathBuf> {
    let mut buf = vec![0u16; 32_768];
    let mut bytes = size_of_val(buf.as_slice()) as u32;
    // SAFETY: terminated names, and a buffer of the size given in bytes.
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\GameInput"),
            w!("RedistDir"),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6432KEY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if r != ERROR_SUCCESS {
        return None;
    }
    let n = buf.iter().position(|c| *c == 0)?;
    Some(PathBuf::from(OsString::from_wide(&buf[..n]))).filter(|p| p.is_absolute())
}

/// A file's version, read from its version resource; the file isn't loaded as a library.
fn module_version(path: &Path) -> Result<String, String> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let name = PCWSTR(wide.as_ptr());
    // SAFETY: `wide` is NUL-terminated and outlives both calls; no handle is asked for.
    let size = unsafe { GetFileVersionInfoSizeW(name, None) };
    if size == 0 {
        return Err(format!("GetFileVersionInfoSize: {}", last_error()));
    }
    // 32-bit units, so that the structure inside is aligned.
    let mut data = vec![0u32; (size as usize).div_ceil(4)];
    // SAFETY: the same path, and a buffer of at least `size` bytes.
    unsafe { GetFileVersionInfoW(name, None, size, data.as_mut_ptr().cast()) }
        .map_err(|e| format!("GetFileVersionInfo: {}", described(&e)))?;
    let mut info: *mut c_void = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: `data` is a version resource as the call above filled it.
    let found =
        unsafe { VerQueryValueW(data.as_ptr().cast(), w!("\\"), &mut info, &mut len) }.as_bool();
    if !found || info.is_null() || (len as usize) < size_of::<VS_FIXEDFILEINFO>() {
        return Err("the file's version resource has no fixed part".into());
    }
    // SAFETY: Windows gave a pointer into `data` to at least this many bytes; read without assuming
    // alignment.
    let v = unsafe { info.cast::<VS_FIXEDFILEINFO>().read_unaligned() };
    Ok(file_version(v.dwFileVersionMS, v.dwFileVersionLS))
}

/// Plug and Play (Configuration Manager): where a Raw Input interface sits, read-only.
mod pnp {
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_DevNode_PropertyW, CM_Get_Device_Interface_PropertyW, CM_Get_Parent,
        CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CONFIGRET, CR_BUFFER_SMALL, CR_SUCCESS,
    };
    use windows::Win32::Devices::Properties::{
        DEVPKEY_Device_BusReportedDeviceDesc, DEVPKEY_Device_ContainerId,
        DEVPKEY_Device_DriverVersion, DEVPKEY_Device_EnumeratorName, DEVPKEY_Device_InstanceId,
        DEVPKEY_Device_Service, DEVPROP_TYPE_GUID, DEVPROP_TYPE_STRING, DEVPROPTYPE,
    };
    use windows::Win32::Foundation::DEVPROPKEY;
    use windows::core::PCWSTR;

    use crate::windows::{
        GENERIC_HID_SERVICES, NULL_CONTAINER, PnpPlace, bluetooth_address_in_instance,
        serial_in_instance,
    };

    /// The driver service of a device node, unless it is one of the generic HID class layers.
    fn driver_of(dev: u32) -> Option<String> {
        node_text(dev, &DEVPKEY_Device_Service).filter(|s| {
            !GENERIC_HID_SERVICES
                .iter()
                .any(|g| s.eq_ignore_ascii_case(g))
        })
    }

    /// How far up the tree a unit is looked for (a USB composite pad is three or four levels).
    const MAX_UP: usize = 8;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// A property of type `want`, through a call that first gives the size; the failing code.
    fn bytes(
        want: DEVPROPTYPE,
        get: impl Fn(*mut DEVPROPTYPE, Option<*mut u8>, *mut u32) -> CONFIGRET,
    ) -> Result<Vec<u8>, String> {
        let mut ty = DEVPROPTYPE::default();
        let mut size = 0u32;
        let r = get(&mut ty, None, &mut size);
        if r != CR_BUFFER_SMALL || size == 0 {
            return Err(format!("CONFIGRET {:#x}", r.0));
        }
        let mut buf = vec![0u8; size as usize];
        let r = get(&mut ty, Some(buf.as_mut_ptr()), &mut size);
        if r != CR_SUCCESS {
            return Err(format!("CONFIGRET {:#x}", r.0));
        }
        if ty != want {
            return Err(format!("property type {:#x}, not {:#x}", ty.0, want.0));
        }
        buf.truncate(size as usize);
        Ok(buf)
    }

    fn text(b: Vec<u8>) -> Option<String> {
        let w: Vec<u16> = b
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        let end = w.iter().position(|c| *c == 0).unwrap_or(w.len());
        (end > 0).then(|| String::from_utf16_lossy(&w[..end]))
    }

    fn node(dev: u32, key: &DEVPROPKEY, want: DEVPROPTYPE) -> Result<Vec<u8>, String> {
        bytes(want, |ty, buf, size| {
            // SAFETY: `buf` is None or has room for `*size` bytes, as `bytes` arranges.
            unsafe { CM_Get_DevNode_PropertyW(dev, key, ty, buf, size, 0) }
        })
    }

    /// A string property; absent when the device has none (most have no bus-reported name).
    fn node_text(dev: u32, key: &DEVPROPKEY) -> Option<String> {
        node(dev, key, DEVPROP_TYPE_STRING).ok().and_then(text)
    }

    /// The container id, lower case without braces. A GUID is stored as a little-endian u32,
    /// two little-endian u16 and eight bytes.
    fn container(dev: u32) -> Result<String, String> {
        let b = node(dev, &DEVPKEY_Device_ContainerId, DEVPROP_TYPE_GUID)?;
        let b: [u8; 16] = b
            .get(..16)
            .and_then(|x| x.try_into().ok())
            .ok_or("a container id that isn't 16 bytes")?;
        let d1 = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let d2 = u16::from_le_bytes([b[4], b[5]]);
        let d3 = u16::from_le_bytes([b[6], b[7]]);
        let tail: String = b[10..].iter().map(|x| format!("{x:02x}")).collect();
        Ok(format!(
            "{d1:08x}-{d2:04x}-{d3:04x}-{:02x}{:02x}-{tail}",
            b[8], b[9]
        ))
    }

    fn parent(dev: u32) -> Option<u32> {
        let mut p = 0u32;
        // SAFETY: writes one devnode handle.
        (unsafe { CM_Get_Parent(&mut p, dev, 0) } == CR_SUCCESS).then_some(p)
    }

    fn enumerator(dev: u32) -> Option<String> {
        node_text(dev, &DEVPKEY_Device_EnumeratorName)
    }

    /// Where the interface `name` sits: its container, the outermost device of that container
    /// (the unit) and the bus above it. A failed call leaves the reason and code in `error`.
    pub(super) fn place(name: &str) -> PnpPlace {
        let failed = |what: &str, why: String| PnpPlace {
            error: Some(format!("{what}: {why}")),
            ..PnpPlace::default()
        };
        let w = wide(name);
        let instance = match bytes(DEVPROP_TYPE_STRING, |ty, buf, size| {
            // SAFETY: `w` is a NUL-terminated interface name; `buf` as in `bytes`.
            unsafe {
                CM_Get_Device_Interface_PropertyW(
                    PCWSTR(w.as_ptr()),
                    &DEVPKEY_Device_InstanceId,
                    ty,
                    buf,
                    size,
                    0,
                )
            }
        })
        .map(text)
        {
            Ok(Some(i)) => i,
            Ok(None) => return failed("the interface's instance id", "empty".into()),
            Err(e) => return failed("CM_Get_Device_Interface_PropertyW(InstanceId)", e),
        };
        let wi = wide(&instance);
        let mut dev = 0u32;
        // SAFETY: `wi` is a NUL-terminated instance id; writes one devnode handle.
        let r =
            unsafe { CM_Locate_DevNodeW(&mut dev, PCWSTR(wi.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) };
        if r != CR_SUCCESS {
            return failed("CM_Locate_DevNodeW", format!("CONFIGRET {:#x}", r.0));
        }
        let (own, mut error) = match container(dev) {
            Ok(c) => (Some(c), None),
            Err(e) => (
                None,
                Some(format!("CM_Get_DevNode_PropertyW(ContainerId): {e}")),
            ),
        };
        let null = own.as_deref().is_none_or(|c| c == NULL_CONTAINER);
        let mut top = dev;
        let mut bus_name = node_text(dev, &DEVPKEY_Device_BusReportedDeviceDesc);
        // The driver nearest the interface, up through the unit.
        let mut driver = driver_of(dev).map(|s| (s, dev));
        for _ in 0..MAX_UP {
            let Some(p) = parent(top) else { break };
            // A unit of its own: up while the container stays the same. A part of the computer
            // (null container): up through the HID collections and a USB composite's interfaces
            // (`USB\…&MI_xx`) only, or every built-in device would become one unit.
            let up = if null {
                let e = enumerator(top).unwrap_or_default();
                let inst = node_text(top, &DEVPKEY_Device_InstanceId).unwrap_or_default();
                e.eq_ignore_ascii_case("HID")
                    || (e.eq_ignore_ascii_case("USB") && inst.to_ascii_uppercase().contains("&MI_"))
            } else {
                container(p).ok() == own
            };
            if !up {
                break;
            }
            top = p;
            if bus_name.is_none() {
                bus_name = node_text(top, &DEVPKEY_Device_BusReportedDeviceDesc);
            }
            if driver.is_none() {
                driver = driver_of(top).map(|s| (s, top));
            }
        }
        let top_enum = enumerator(top);
        let top_instance = node_text(top, &DEVPKEY_Device_InstanceId);
        if top_enum.is_none() && error.is_none() {
            error = Some("the unit names no enumerator".into());
        }
        let bluetooth = top_enum.as_deref().is_some_and(|e| {
            ["BTHENUM", "BTHLEDEVICE", "BTHLE"]
                .iter()
                .any(|b| e.eq_ignore_ascii_case(b))
        });
        PnpPlace {
            container_id: own,
            parent_enumerator: parent(top).and_then(enumerator),
            serial: top_enum
                .as_deref()
                .zip(top_instance.as_deref())
                .and_then(|(e, i)| serial_in_instance(e, i)),
            bluetooth_address: top_instance
                .as_deref()
                .filter(|_| bluetooth)
                .and_then(bluetooth_address_in_instance),
            unit_hash: top_instance
                .as_deref()
                .map(|i| inputcaps_model::redact::stable_hash(&i.to_ascii_uppercase())),
            enumerator: top_enum,
            bus_name,
            driver_version: driver
                .as_ref()
                .and_then(|(_, at)| node_text(*at, &DEVPKEY_Device_DriverVersion)),
            driver: driver.map(|(s, _)| s),
            error,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{APTTYPE, APTTYPE_MTA, APTTYPEQUALIFIER, CoGetApartmentType};

    #[test]
    fn threads_left_behind_are_limited_until_they_end() {
        let running: Vec<Arc<()>> = (0..MAX_LEFT).map(|_| Arc::new(())).collect();
        let left: LeftBehind = Mutex::new(running.iter().map(Arc::downgrade).collect());
        assert!(!room(&left));
        drop(running);
        assert!(room(&left));
        assert!(left.lock().unwrap().is_empty());
    }

    #[test]
    fn the_apartment_outlives_a_look_at_gaming_input() {
        let _ = gaming_input(Some(Duration::from_millis(1)));
        // A thread that never started COM is in the multithreaded apartment only while there is one.
        let kind = std::thread::spawn(|| {
            let (mut kind, mut how) = (APTTYPE::default(), APTTYPEQUALIFIER::default());
            // SAFETY: two out parameters that live for the call.
            unsafe { CoGetApartmentType(&mut kind, &mut how) }.map(|()| kind)
        })
        .join()
        .unwrap();
        assert_eq!(kind.unwrap(), APTTYPE_MTA);
    }
}
