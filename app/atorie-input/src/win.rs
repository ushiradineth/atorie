//! Raw Input listener (Windows only). A hidden message-only window receives WM_INPUT for the
//! requested devices. Scan codes go straight into `tracker`, and only its lines are written out.
//! Nothing else is logged or printed, so no key name or scan code leaves this process.

use atorie_input::tracker::{Keys, Line, Motion};
use std::ffi::c_void;
use std::io::{Read, Write};
use std::mem::size_of;
use std::sync::Mutex;
use std::thread;
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_F9,
};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, MOUSE_MOVE_ABSOLUTE, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RAWKEYBOARD, RAWMOUSE, RID_INPUT, RIDEV_DEVNOTIFY, RIDEV_INPUTSINK, RIM_TYPEKEYBOARD,
    RIM_TYPEMOUSE, RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GIDC_REMOVAL, GetMessageW, HWND_MESSAGE,
    KillTimer, MSG, PostMessageW, PostQuitMessage, RI_KEY_BREAK, RI_KEY_E0, RI_KEY_E1,
    RI_MOUSE_LEFT_BUTTON_DOWN, RI_MOUSE_LEFT_BUTTON_UP, RegisterClassW, SetTimer, TranslateMessage,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_HOTKEY, WM_INPUT, WM_INPUT_DEVICE_CHANGE, WM_TIMER,
    WM_WTSSESSION_CHANGE, WNDCLASSW, WTS_SESSION_LOCK,
};
use windows::core::w;

const MOTION_TIMER: usize = 1;
const HOTKEY_ID: i32 = 1;
const STDIN_CLOSED: u32 = WM_APP + 1;

struct State {
    keys: Keys,
    motion: Motion,
    started: Instant,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with_state<T>(f: impl FnOnce(&mut State) -> T) -> Option<T> {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    guard.as_mut().map(f)
}

fn emit(lines: &[Line]) {
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for line in lines {
        let _ = writeln!(out, "{}", line.to_json());
    }
    let _ = out.flush();
}

/// Runs until the hotkey is pressed or stdin closes. Returns an error only if setup fails.
pub fn run(kb: bool, mouse: bool) -> Result<(), String> {
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = Some(State {
        keys: Keys::default(),
        motion: Motion::default(),
        started: Instant::now(),
    });

    unsafe {
        let instance = GetModuleHandleW(None).map_err(|_| "no module handle".to_string())?;
        let class = w!("AtorieInput");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("atorie-input"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|_| "could not create the input window".to_string())?;

        let flags = RIDEV_INPUTSINK | RIDEV_DEVNOTIFY;
        let mut devices = Vec::new();
        if kb {
            devices.push(RAWINPUTDEVICE {
                usUsagePage: 0x01,
                usUsage: 0x06,
                dwFlags: flags,
                hwndTarget: hwnd,
            });
        }
        if mouse {
            devices.push(RAWINPUTDEVICE {
                usUsagePage: 0x01,
                usUsage: 0x02,
                dwFlags: flags,
                hwndTarget: hwnd,
            });
        }
        RegisterRawInputDevices(&devices, size_of::<RAWINPUTDEVICE>() as u32)
            .map_err(|_| "could not listen to the keyboard or mouse".to_string())?;

        // a session lock releases everything; failure here only loses that one release
        let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);

        let hotkey_mods = HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0 | MOD_NOREPEAT.0);
        let hotkey_ok = RegisterHotKey(Some(hwnd), HOTKEY_ID, hotkey_mods, VK_F9.0 as u32).is_ok();
        if !hotkey_ok {
            emit(&[Line::Hotkey { ok: false }]);
        }

        SetTimer(Some(hwnd), MOTION_TIMER, 17, None);

        // stdin closing means atorie.exe is gone or has asked us to stop
        let raw = hwnd.0 as isize;
        thread::spawn(move || {
            let mut buf = [0u8; 256];
            let mut stdin = std::io::stdin().lock();
            loop {
                match stdin.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
            let _ = PostMessageW(
                Some(HWND(raw as *mut c_void)),
                STDIN_CLOSED,
                WPARAM(0),
                LPARAM(0),
            );
        });

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = KillTimer(Some(hwnd), MOTION_TIMER);
        let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID);
        let _ = WTSUnRegisterSessionNotification(hwnd);
    }
    emit(&[Line::Release]);
    Ok(())
}

fn release_everything() {
    if let Some(lines) = with_state(|s| s.keys.release_all()) {
        emit(&lines);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_INPUT => {
            unsafe { read_raw_input(HRAWINPUT(lparam.0 as *mut c_void)) };
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_TIMER if wparam.0 == MOTION_TIMER => {
            let line = with_state(|s| {
                let now = s.started.elapsed().as_millis() as u64;
                s.motion.flush(now)
            })
            .flatten();
            if let Some(line) = line {
                emit(&[line]);
            }
            LRESULT(0)
        }
        WM_INPUT_DEVICE_CHANGE if wparam.0 == GIDC_REMOVAL as usize => {
            release_everything();
            LRESULT(0)
        }
        WM_WTSSESSION_CHANGE if wparam.0 == WTS_SESSION_LOCK as usize => {
            release_everything();
            LRESULT(0)
        }
        WM_HOTKEY if wparam.0 == HOTKEY_ID as usize => {
            // the stop shortcut: say so, then exit
            emit(&[Line::Stop]);
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        STDIN_CLOSED => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Reads one WM_INPUT. Relative mouse movement is summed; absolute movement is ignored.
unsafe fn read_raw_input(handle: HRAWINPUT) {
    let header_size = size_of::<RAWINPUTHEADER>() as u32;
    let mut size = 0u32;
    unsafe { GetRawInputData(handle, RID_INPUT, None, &mut size, header_size) };
    if size == 0 || size > 4096 {
        return;
    }
    // u64 storage keeps the buffer aligned for RAWINPUT
    let mut buf = vec![0u64; (size as usize).div_ceil(8)];
    let got = unsafe {
        GetRawInputData(
            handle,
            RID_INPUT,
            Some(buf.as_mut_ptr().cast()),
            &mut size,
            header_size,
        )
    };
    if got == u32::MAX {
        return;
    }
    let raw = unsafe { &*(buf.as_ptr() as *const RAWINPUT) };
    if raw.header.dwType == RIM_TYPEKEYBOARD.0 {
        keyboard(unsafe { raw.data.keyboard });
    } else if raw.header.dwType == RIM_TYPEMOUSE.0 {
        mouse(unsafe { raw.data.mouse });
    }
}

fn keyboard(k: RAWKEYBOARD) {
    let flags = k.Flags as u32;
    // Pause arrives with E1 and has no block; ignore it
    if flags & RI_KEY_E1 != 0 {
        return;
    }
    let Ok(scan) = u8::try_from(k.MakeCode) else {
        return;
    };
    let down = flags & RI_KEY_BREAK == 0;
    let e0 = flags & RI_KEY_E0 != 0;
    if let Some(lines) = with_state(|s| s.keys.key(scan, e0, down)) {
        emit(&lines);
    }
}

fn mouse(m: RAWMOUSE) {
    if m.usFlags.0 & MOUSE_MOVE_ABSOLUTE.0 == 0 {
        with_state(|s| s.motion.add(m.lLastX, m.lLastY));
    }
    let buttons = unsafe { m.Anonymous.Anonymous.usButtonFlags } as u32;
    if buttons & RI_MOUSE_LEFT_BUTTON_DOWN != 0 {
        emit(&[Line::Click { down: true }]);
    }
    if buttons & RI_MOUSE_LEFT_BUTTON_UP != 0 {
        emit(&[Line::Click { down: false }]);
    }
}
