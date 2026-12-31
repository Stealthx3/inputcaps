// SPDX-License-Identifier: LGPL-2.1-or-later
// focus-test.cpp: which Windows input APIs still give an app a pad's input while another app is in
// front? A lab tool, never part of InputCaps: unlike the library it reads a controller's state.
//
// Runs on the Windows guest's signed-in desktop with usb-pad.sh's plain pad attached and
// `usb-pad.sh press` running:
//   cl /nologo /MT /std:c++17 /EHsc focus-test.cpp user32.lib windowsapp.lib
//   focus-test.exe [SECONDS per phase, default 8]
//
// Phase 1: its own window is in front. Phase 2: a second process of it puts a window in front.
// Each API's button presses are counted by what GetForegroundWindow says at that moment, not by
// what was asked for. An API that saw nothing in front gets no verdict: silence in the background
// would prove nothing. Windows.Gaming.Input takes any button of any controller, XInput slots 0-3.
#include <windows.h>
#include <xinput.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.Gaming.Input.h>
#include <cstdio>
#include <cstdlib>
#include <memory>
#include <string>

using winrt::Windows::Gaming::Input::GameControllerSwitchPosition;
using winrt::Windows::Gaming::Input::RawGameController;

static HWND make_window(const wchar_t* title) {
    WNDCLASSW c{};
    c.lpfnWndProc = DefWindowProcW;
    c.hInstance = GetModuleHandleW(nullptr);
    c.lpszClassName = L"InputCapsFocusTest";
    c.hbrBackground = reinterpret_cast<HBRUSH>(COLOR_WINDOW + 1);
    RegisterClassW(&c);
    HWND w = CreateWindowExW(0, c.lpszClassName, title, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 500,
                             300, nullptr, nullptr, c.hInstance, nullptr);
    SetForegroundWindow(w);
    return w;
}

static void pump() {
    MSG m;
    while (PeekMessageW(&m, nullptr, 0, 0, PM_REMOVE)) {
        TranslateMessage(&m);
        DispatchMessageW(&m);
    }
}

struct Counter {
    const char* api;
    bool listed = false, down = false;
    int front = 0, back = 0;
    void sample(bool now, bool in_front) {
        if (now && !down) ++(in_front ? front : back);
        down = now;
    }
    void report() const {
        const char* verdict = !listed       ? "no verdict: this API lists no controller"
                              : front < 3   ? "no verdict: it saw no presses in front either"
                              : back == 0   ? "nothing arrives in the background"
                              : back < front / 2 ? "unclear: some presses arrive in the background"
                                                 : "presses arrive in the background";
        std::printf("%-22s front %3d  background %3d  %s\n", api, front, back, verdict);
    }
};

static bool gaming_input_down(Counter& c) {
    bool any = false;
    for (auto const& pad : RawGameController::RawGameControllers()) {
        c.listed = true;
        const int n = pad.ButtonCount(), s = pad.SwitchCount(), a = pad.AxisCount();
        auto buttons = std::make_unique<bool[]>(n + 1);
        winrt::com_array<GameControllerSwitchPosition> switches(s);
        winrt::com_array<double> axes(a);
        pad.GetCurrentReading(winrt::array_view<bool>(buttons.get(), n), switches, axes);
        for (int i = 0; i < n; ++i) any |= buttons[i];
    }
    return any;
}

// Loaded by name: windowsapp.lib would link the Store apps' XINPUTUAP.dll instead of the library that
// desktop programs use.
static decltype(&XInputGetState) xinput_get_state() {
    HMODULE m = LoadLibraryExW(L"xinput1_4.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
    return m ? reinterpret_cast<decltype(&XInputGetState)>(
                   reinterpret_cast<void*>(GetProcAddress(m, "XInputGetState")))
             : nullptr;
}

static bool xinput_down(Counter& c) {
    static const auto get_state = xinput_get_state();
    if (!get_state) return false;
    bool any = false;
    for (DWORD i = 0; i < 4; ++i) {
        XINPUT_STATE s{};
        if (get_state(i, &s) == ERROR_SUCCESS) {
            c.listed = true;
            any |= s.Gamepad.wButtons != 0;
        }
    }
    return any;
}

int main(int argc, char** argv) {
    if (argc > 2 && std::string(argv[1]) == "--cover") {
        make_window(L"In front of the focus test");
        for (ULONGLONG end = GetTickCount64() + 1000ULL * std::atoi(argv[2]); GetTickCount64() < end; Sleep(20)) pump();
        return 0;
    }
    const int secs = argc > 1 ? std::atoi(argv[1]) : 8;
    winrt::init_apartment();
    HWND self = make_window(L"InputCaps focus test");
    Counter wgi{"Windows.Gaming.Input"}, xi{"XInput (xinput1_4)"};
    // Its list fills by itself within up to two seconds.
    (void)RawGameController::RawGameControllers();
    for (ULONGLONG end = GetTickCount64() + 2500; GetTickCount64() < end; Sleep(20)) pump();

    ULONGLONG in_front_ms = 0, behind_ms = 0;
    PROCESS_INFORMATION cover{};
    for (int phase = 0; phase < 2; ++phase) {
        if (phase == 1) {
            char exe[MAX_PATH];
            GetModuleFileNameA(nullptr, exe, MAX_PATH);
            std::string cmd = "\"" + std::string(exe) + "\" --cover " + std::to_string(secs + 2);
            STARTUPINFOA si{sizeof si};
            AllowSetForegroundWindow(ASFW_ANY);
            if (!CreateProcessA(nullptr, cmd.data(), nullptr, nullptr, FALSE, 0, nullptr, nullptr, &si, &cover)) {
                std::printf("couldn't start the covering window: error %lu\n", GetLastError());
                return 1;
            }
            Sleep(1500);
        } else {
            SetForegroundWindow(self);
        }
        for (ULONGLONG last = GetTickCount64(), end = last + 1000ULL * secs; GetTickCount64() < end;) {
            pump();
            const bool front = GetForegroundWindow() == self;
            const ULONGLONG now = GetTickCount64();
            (front ? in_front_ms : behind_ms) += now - last;
            last = now;
            wgi.sample(gaming_input_down(wgi), front);
            xi.sample(xinput_down(xi), front);
            Sleep(10);
        }
    }
    if (cover.hProcess) WaitForSingleObject(cover.hProcess, 5000);
    std::printf("in front %llu ms, behind %llu ms\n", in_front_ms, behind_ms);
    if (in_front_ms < 500ULL * secs || behind_ms < 500ULL * secs) {
        std::printf("no result: the window wasn't in front, or behind, for long enough\n");
        return 1;
    }
    wgi.report();
    xi.report();
    return 0;
}
