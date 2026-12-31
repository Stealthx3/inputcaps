// SPDX-License-Identifier: LGPL-2.1-or-later
//! The calls to GameInput: list the connected controllers, and nothing else. Loading a runtime is
//! [`super::gameinput_live`]'s part, so these calls are tested on every system with a made-up runtime.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::sync::{Mutex, PoisonError};

use super::gameinput_abi::{
    BLOCKING_ENUMERATION, CONTROLLER_KINDS, E_NOINTERFACE, GameInput, GameInputDevice,
    GameInputInitialize, IID_IGAMEINPUT_V3, STATUS_CONNECTED,
};
use super::{GameInputAnswer, GameInputController};

/// What the callback collects: the device's own id, to count each once, and what is reported.
type Found = Mutex<Vec<([u8; 32], GameInputController)>>;

/// Called by the runtime once per connected controller. It must not panic.
unsafe extern "system" fn on_device(
    _token: u64,
    context: *mut c_void,
    device: *mut GameInputDevice,
    _timestamp: u64,
    current_status: u32,
    _previous_status: u32,
) {
    if context.is_null() || device.is_null() || current_status & STATUS_CONNECTED == 0 {
        return;
    }
    let mut info = std::ptr::null();
    // SAFETY: the runtime hands over a live device for the length of this call; the information
    // belongs to the device and is copied before returning. `context` is the `Found` given at
    // registration, which outlives it.
    unsafe {
        let hr = ((*(*device).vtbl).get_device_info)(device, &mut info);
        if hr < 0 || info.is_null() {
            return;
        }
        let info = &*info;
        let found = &*context.cast::<Found>();
        let mut found = found.lock().unwrap_or_else(PoisonError::into_inner);
        if found.iter().any(|(seen, _)| *seen == info.device_id) {
            return;
        }
        found.push((
            info.device_id,
            GameInputController {
                vendor_id: info.vendor_id,
                product_id: info.product_id,
                container_id: info.container_id.text(),
            },
        ));
    }
}

/// Lists the connected controllers through `init`, then lets go of the callback and the interface.
///
/// Blocks for as long as the runtime does. The callback's context belongs to this call: it is freed
/// here, after the runtime has confirmed that no callback runs or will run, or never. A caller that
/// stops waiting for this thread therefore leaves nothing dangling.
///
/// # Safety
/// `init` must behave as GameInput's `GameInputInitialize`.
pub(super) unsafe fn controllers(init: GameInputInitialize) -> GameInputAnswer {
    let mut out: *mut c_void = std::ptr::null_mut();
    // SAFETY: an interface id and a pointer to fill.
    let hr = unsafe { init(&IID_IGAMEINPUT_V3, &mut out) };
    if hr == E_NOINTERFACE {
        return GameInputAnswer::TooOld {
            detail: format!("GameInputInitialize: {hr:#010x}, no interface of version 3"),
        };
    }
    if hr < 0 || out.is_null() {
        return GameInputAnswer::Failed {
            detail: format!("GameInputInitialize: {hr:#010x}"),
        };
    }
    let input: *mut GameInput = out.cast();
    let context: *mut Found = Box::into_raw(Box::new(Mutex::new(vec![])));
    let mut token = 0u64;
    // SAFETY: a live interface of version 3. The context stays valid until the callback has been
    // unregistered: outside a callback, that waits for calls still running, and none comes after it
    // (Microsoft's page on IGameInput::UnregisterCallback). If it fails, the context is never freed.
    let (hr, unregistered) = unsafe {
        let vtbl = &*(*input).vtbl;
        let hr = (vtbl.register_device_callback)(
            input,
            std::ptr::null_mut(),
            CONTROLLER_KINDS,
            STATUS_CONNECTED,
            BLOCKING_ENUMERATION,
            context.cast(),
            on_device,
            &mut token,
        );
        let unregistered = hr < 0 || (vtbl.unregister_callback)(input, token) != 0;
        (vtbl.release)(input);
        (hr, unregistered)
    };
    // SAFETY: still valid, see above; only shared access, through the lock.
    let list: Vec<GameInputController> = unsafe { &*context }
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .drain(..)
        .map(|(_, c)| c)
        .collect();
    if unregistered {
        // SAFETY: from Box::into_raw above, and nothing else can reach it any more.
        drop(unsafe { Box::from_raw(context) });
    }
    if hr < 0 {
        return GameInputAnswer::Failed {
            detail: format!("RegisterDeviceCallback: {hr:#010x}"),
        };
    }
    GameInputAnswer::Read { controllers: list }
}

#[cfg(test)]
pub(super) mod tests {
    use std::cell::RefCell;

    use super::super::gameinput_abi::{
        DeviceCallback, GameInputDeviceInfo, GameInputDeviceVtbl, GameInputVtbl, Guid, Hresult,
    };
    use super::*;

    /// How the made-up runtime behaves, and what it was asked. One per thread, so that tests don't
    /// meet; each test's calls stay on its thread.
    #[derive(Default)]
    struct Made {
        init: Hresult,
        register: Hresult,
        stuck_callback: bool,
        released: u32,
        unregistered: Vec<u64>,
        late: Option<(DeviceCallback, *mut c_void)>,
    }

    thread_local! {
        static MADE: RefCell<Made> = RefCell::default();
    }

    fn info(n: u8, vendor: u16) -> GameInputDeviceInfo {
        // SAFETY: integers, byte arrays and raw pointers only; all zero is a value of each.
        let mut i: GameInputDeviceInfo = unsafe { std::mem::zeroed() };
        i.vendor_id = vendor;
        i.product_id = 0x028e;
        i.device_id = [n; 32];
        i.container_id = Guid {
            data1: 0x0102_0304,
            data2: 0x0506,
            data3: 0x0708,
            data4: [9, 10, 11, 12, 13, 14, 15, n],
        };
        i
    }

    #[repr(C)]
    struct MadeDevice {
        device: GameInputDevice,
        info: GameInputDeviceInfo,
        broken: bool,
    }

    unsafe extern "system" fn get_info(
        this: *mut GameInputDevice,
        out: *mut *const GameInputDeviceInfo,
    ) -> Hresult {
        // SAFETY: `this` is the first field of a MadeDevice made below.
        unsafe {
            let d = this.cast::<MadeDevice>();
            if (*d).broken {
                return -1;
            }
            *out = &raw const (*d).info;
        }
        0
    }

    unsafe extern "system" fn release(_: *mut GameInput) -> u32 {
        MADE.with_borrow_mut(|m| m.released += 1);
        0
    }

    #[allow(clippy::too_many_arguments)]
    unsafe extern "system" fn register(
        _: *mut GameInput,
        device: *mut GameInputDevice,
        kinds: u32,
        status: u32,
        how: i32,
        context: *mut c_void,
        callback: DeviceCallback,
        token: *mut u64,
    ) -> Hresult {
        assert!(device.is_null());
        assert_eq!((kinds, status, how), (0x000f_000e, 1, 2));
        let hr = MADE.with_borrow_mut(|m| {
            m.late = Some((callback, context));
            m.register
        });
        if hr < 0 {
            return hr;
        }
        for (n, status, broken) in [
            (1, 1, false),
            (2, 1, false),
            (2, 0x0020_0001, false), // the same device again, with another status
            (3, 0, false),           // not connected
            (4, 1, true),            // gives no information
        ] {
            // SAFETY: as the runtime: a live device for the length of the call.
            unsafe { call(callback, context, n, status, broken) };
        }
        // SAFETY: the caller's token.
        unsafe { *token = 77 };
        0
    }

    unsafe fn call(cb: DeviceCallback, context: *mut c_void, n: u8, status: u32, broken: bool) {
        // SAFETY: a table of functions that are null where they aren't called.
        let mut vtbl: std::mem::MaybeUninit<GameInputDeviceVtbl> = std::mem::MaybeUninit::zeroed();
        let mut d = MadeDevice {
            device: GameInputDevice {
                vtbl: vtbl.as_ptr(),
            },
            info: info(n, 0x045e),
            broken,
        };
        // SAFETY: the one function that is called is set; the device outlives the call.
        unsafe {
            (&raw mut (*vtbl.as_mut_ptr()).get_device_info).write(get_info);
            d.device.vtbl = vtbl.as_ptr();
            cb(77, context, (&raw mut d).cast(), 0, status, 0);
        }
    }

    unsafe extern "system" fn unregister(_: *mut GameInput, token: u64) -> u8 {
        MADE.with_borrow_mut(|m| {
            m.unregistered.push(token);
            u8::from(!m.stuck_callback)
        })
    }

    /// A made-up `GameInputInitialize`. What it hands out is never freed.
    pub(in super::super) unsafe extern "system" fn init(
        iid: *const Guid,
        out: *mut *mut c_void,
    ) -> Hresult {
        // SAFETY: the caller's interface id.
        assert_eq!(
            unsafe { (*iid).text() },
            "20efc1c7-5d9a-43ba-b26f-b807fa48609c"
        );
        let hr = MADE.with_borrow(|m| m.init);
        if hr < 0 {
            return hr;
        }
        let vtbl: *mut GameInputVtbl =
            Box::into_raw(Box::new(std::mem::MaybeUninit::<GameInputVtbl>::zeroed())).cast();
        // SAFETY: memory for one table, and the caller's pointer to fill.
        unsafe {
            (&raw mut (*vtbl).release).write(release);
            (&raw mut (*vtbl).register_device_callback).write(register);
            (&raw mut (*vtbl).unregister_callback).write(unregister);
            *out = Box::into_raw(Box::new(GameInput { vtbl })).cast();
        }
        0
    }

    fn ask() -> GameInputAnswer {
        // SAFETY: the made-up runtime above.
        unsafe { controllers(init) }
    }

    #[test]
    fn lists_each_connected_controller_once_and_lets_go() {
        for round in 1..=2 {
            let GameInputAnswer::Read { controllers } = ask() else {
                panic!("not read")
            };
            let ids: Vec<_> = controllers
                .iter()
                .map(|c| (c.vendor_id, c.product_id, c.container_id.as_str()))
                .collect();
            assert_eq!(
                ids,
                [
                    (0x045e, 0x028e, "01020304-0506-0708-090a-0b0c0d0e0f01"),
                    (0x045e, 0x028e, "01020304-0506-0708-090a-0b0c0d0e0f02"),
                ]
            );
            MADE.with_borrow(|m| {
                assert_eq!(m.released, round);
                assert_eq!(m.unregistered.len(), round as usize);
                assert!(m.unregistered.iter().all(|t| *t == 77));
            });
        }
    }

    #[test]
    fn a_callback_that_cant_be_stopped_still_finds_its_context() {
        MADE.with_borrow_mut(|m| m.stuck_callback = true);
        assert!(matches!(ask(), GameInputAnswer::Read { .. }));
        let (cb, context) = MADE.with_borrow_mut(|m| m.late.take()).unwrap();
        // SAFETY: what a runtime does that calls after a failed unregistering. The context was kept
        // for this, so it can be read, and is freed here only because the test ends it.
        unsafe {
            call(cb, context, 9, 1, false);
            let found = Box::from_raw(context.cast::<Found>());
            assert_eq!(found.lock().unwrap().len(), 1);
        }
    }

    #[test]
    fn failures_are_told_apart() {
        MADE.with_borrow_mut(|m| m.init = E_NOINTERFACE);
        assert!(matches!(ask(), GameInputAnswer::TooOld { .. }));
        MADE.with_borrow_mut(|m| m.init = 0x8007_000e_u32 as i32);
        assert!(
            matches!(ask(), GameInputAnswer::Failed { detail } if detail.contains("0x8007000e"))
        );
        MADE.with_borrow_mut(|m| {
            m.init = 0;
            m.register = 0x8000_4005_u32 as i32;
        });
        assert!(
            matches!(ask(), GameInputAnswer::Failed { detail } if detail.starts_with("RegisterDeviceCallback: 0x80004005"))
        );
        // Nothing was registered, so nothing is unregistered; the interface is let go all the same.
        MADE.with_borrow(|m| assert_eq!((m.released, m.unregistered.len()), (1, 0)));
    }
}
