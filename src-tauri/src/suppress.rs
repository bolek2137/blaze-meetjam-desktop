//! Windows-only mouse hook for bound side buttons.
//!
//! `rdev` installs global hooks but forwards every event, so it cannot stop a
//! bound side button from reaching the WebView. WebView2 maps the mouse back
//! and forward buttons to history navigation, which would leave the call
//! whenever the default push-to-talk button is pressed.
//!
//! This module installs a second low-level mouse hook *before* `rdev` starts.
//! Windows calls the most recently installed hook first, so `rdev` observes the
//! event and drives push-to-talk, then calls `CallNextHookEx`, which reaches
//! this hook. Returning 1 there discards the event before any application (and
//! therefore WebView2) receives it.
//!
//! The hook also drives `ptt::handle_token` itself. That keeps push-to-talk
//! working even if Windows ever invokes this hook first: the edge detector in
//! `ptt-core` ignores the duplicate event from `rdev`.

use std::os::raw::c_int;
use std::ptr::null_mut;
use std::sync::OnceLock;

use tauri::{AppHandle, Manager};
use winapi::shared::minwindef::{LPARAM, LRESULT, WPARAM};
use winapi::um::winuser::{
    CallNextHookEx, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId,
    SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, KBDLLHOOKSTRUCT, MSLLHOOKSTRUCT,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
    WM_XBUTTONDOWN, WM_XBUTTONUP, XBUTTON1, XBUTTON2,
};

static APP: OnceLock<AppHandle> = OnceLock::new();

fn should_suppress(app: &AppHandle, token: &str) -> bool {
    let state = app.state::<crate::state::AppState>();
    if state.is_capturing() {
        // During capture, don't suppress; we want to see the key.
        return false;
    }
    let binding = state.binding.lock().unwrap();
    if !binding.is_extra_mouse_button() || binding.as_str() != token {
        return false;
    }

    // While Blaze is focused, let the page receive the side button so its
    // capture and navigation guards can handle it. Suppress the bound button
    // only when another application is in the foreground.
    let foreground = unsafe { GetForegroundWindow() };
    if foreground.is_null() {
        return true;
    }
    let mut process_id = 0;
    unsafe { GetWindowThreadProcessId(foreground, &mut process_id) };
    process_id != std::process::id()
}

unsafe extern "system" fn mouse_hook(code: c_int, w_param: WPARAM, l_param: LPARAM) -> LRESULT {
    if code != HC_ACTION as c_int {
        return CallNextHookEx(null_mut(), code, w_param, l_param);
    }

    let (is_press, token) = match w_param as u32 {
        WM_XBUTTONDOWN | WM_XBUTTONUP => {
            let info = *(l_param as *const MSLLHOOKSTRUCT);
            let xbutton = ((info.mouseData >> 16) & 0xffff) as u16;
            let token = match xbutton {
                XBUTTON1 => "mouse:1",
                XBUTTON2 => "mouse:2",
                _ => {
                    return CallNextHookEx(null_mut(), code, w_param, l_param);
                }
            };
            (w_param as u32 == WM_XBUTTONDOWN, token)
        }
        _ => return CallNextHookEx(null_mut(), code, w_param, l_param),
    };

    let Some(app) = APP.get() else {
        return CallNextHookEx(null_mut(), code, w_param, l_param);
    };

    // Drive the state machine before forwarding the hook so duplicate delivery
    // from rdev is harmless and suppression cannot out-run the press event.
    crate::ptt::handle_token(app, token, is_press);

    // Suppress only the side button currently bound to push-to-talk. Unbound
    // buttons must keep working normally in other applications.
    if should_suppress(app, token) {
        1
    } else {
        CallNextHookEx(null_mut(), code, w_param, l_param)
    }
}

fn vk_to_token(vk: u32) -> Option<String> {
    let name: String = match vk {
        0x08 => "Backspace".into(),
        0x09 => "Tab".into(),
        0x0D => "Return".into(),
        0x11 => "Ctrl".into(),
        0x1B => "Escape".into(),
        0x20 => "Space".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x23 => "End".into(),
        0x24 => "Home".into(),
        0x25 => "LeftArrow".into(),
        0x26 => "UpArrow".into(),
        0x27 => "RightArrow".into(),
        0x28 => "DownArrow".into(),
        0x2D => "Insert".into(),
        0x2E => "Delete".into(),
        0x30..=0x39 => char::from_u32(vk).unwrap().to_string(),
        0x41..=0x5A => char::from_u32(vk).unwrap().to_string(),
        0x5B => "MetaLeft".into(),
        0x5C => "MetaRight".into(),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        0x6A => "NumMultiply".into(),
        0x6B => "NumAdd".into(),
        0x6D => "NumSubtract".into(),
        0x6E => "NumDecimal".into(),
        0x6F => "NumDivide".into(),
        0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
        0x90 => "NumLock".into(),
        0x91 => "ScrollLock".into(),
        0xA0 => "ShiftLeft".into(),
        0xA1 => "ShiftRight".into(),
        0xA2 => "Ctrl".into(),
        0xA3 => "Ctrl".into(),
        0xA4 => "Alt".into(),
        0xA5 => "AltGr".into(),
        0xBA => "SemiColon".into(),
        0xBB => "Equal".into(),
        0xBC => "Comma".into(),
        0xBD => "Minus".into(),
        0xBE => "Dot".into(),
        0xBF => "Slash".into(),
        0xC0 => "BackQuote".into(),
        0xDB => "LeftBracket".into(),
        0xDC => "BackSlash".into(),
        0xDD => "RightBracket".into(),
        0xDE => "Quote".into(),
        _ => return None,
    };
    Some(format!("key:{name}"))
}

unsafe extern "system" fn keyboard_hook(code: c_int, w_param: WPARAM, l_param: LPARAM) -> LRESULT {
    if code != HC_ACTION as c_int {
        return CallNextHookEx(null_mut(), code, w_param, l_param);
    }

    let is_press = match w_param as u32 {
        WM_KEYDOWN | WM_SYSKEYDOWN => true,
        WM_KEYUP | WM_SYSKEYUP => false,
        _ => return CallNextHookEx(null_mut(), code, w_param, l_param),
    };

    let Some(app) = APP.get() else {
        return CallNextHookEx(null_mut(), code, w_param, l_param);
    };

    let info = *(l_param as *const KBDLLHOOKSTRUCT);
    if let Some(token) = vk_to_token(info.vkCode) {
        crate::ptt::handle_token(app, &token, is_press);
    }

    CallNextHookEx(null_mut(), code, w_param, l_param)
}

/// Install the side-button suppression hook on a dedicated thread.
///
/// A low-level hook needs a Windows message loop on its thread. We create that
/// loop here; the hook itself lives for the rest of the process.
pub fn start(app: AppHandle) {
    if APP.set(app).is_err() {
        return;
    }

    std::thread::spawn(|| unsafe {
        let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), null_mut(), 0);
        if mouse.is_null() {
            eprintln!("failed to install mouse suppression hook");
        }

        let keyboard = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), null_mut(), 0);
        if keyboard.is_null() {
            eprintln!("failed to install keyboard hook");
        }

        // Pump messages so the hook stays active.
        let mut msg = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {}

        if !mouse.is_null() {
            UnhookWindowsHookEx(mouse);
        }
        if !keyboard.is_null() {
            UnhookWindowsHookEx(keyboard);
        }
    });
}
