use std::time::Duration;

use ptt_core::Transition;
use rdev::{Button, Event, EventType, Key};
use tauri::{AppHandle, Manager};

use crate::state::{AppState, CaptureGuard};

const CAPTURE_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) fn parse_bindable(token: &str) -> Result<ptt_core::Binding, String> {
    let binding = ptt_core::Binding::parse(token)
        .map_err(|_| "That key/button could not be captured. Try another.".to_string())?;
    if binding.is_mouse() && !binding.is_extra_mouse_button() {
        return Err("Mouse left/right/middle cannot be used as push-to-talk.".to_string());
    }
    Ok(binding)
}

/// Web fallback for builds where Tauri's JavaScript command global is not
/// exposed. The page has already captured a concrete token, so persist it
/// directly instead of requiring native capture state.
pub(crate) fn bind_from_web(app: &AppHandle, token: &str) {
    let state = app.state::<AppState>();
    match parse_bindable(token) {
        Ok(binding) => state.set_binding(app, binding),
        Err(message) => {
            let message = message.replace('\\', "\\\\").replace('\'', "\\'");
            crate::eval(
                app,
                &format!(
                    "window.__blazePtt && window.__blazePtt.onCapture && window.__blazePtt.onCapture({{state:'capturing', error:'{message}'}});"
                ),
            );
        }
    }
}

/// Install a global keyboard/mouse hook. It runs for the whole application
/// lifetime so push-to-talk still works while the window is minimized or
/// hidden in the tray.
pub fn start(app: AppHandle) {
    // Windows gets an extra low-level mouse hook that swallows the bound side
    // button. Install it before rdev's hook so the chain order lets rdev see
    // the event first and this hook suppress delivery to the page afterwards.
    #[cfg(windows)]
    crate::suppress::start(app.clone());

    std::thread::spawn(move || {
        let result = rdev::listen(move |event| handle_event(&app, event));
        if let Err(err) = result {
            eprintln!("push-to-talk hook stopped: {err:?}");
        }
    });
}

fn handle_event(app: &AppHandle, event: Event) {
    let (is_press, token) = match event.event_type {
        EventType::KeyPress(key) => (true, key_token(key)),
        EventType::KeyRelease(key) => (false, key_token(key)),
        EventType::ButtonPress(button) => (true, button_token(button)),
        EventType::ButtonRelease(button) => (false, button_token(button)),
        _ => return,
    };
    handle_token(app, &token, is_press);
}

/// Shared edge handling. Both the rdev listener and the Windows suppression
/// hook call this; `PttState` ignores duplicate press/release edges, so it does
/// not matter which hook sees the event first.
pub(crate) fn handle_token(app: &AppHandle, token: &str, is_press: bool) {
    let state = app.state::<AppState>();

    // Capture mode: Esc/cancel, timeout, or bind on next press.
    {
        let mut capture = state.capture.lock().unwrap();
        if let Some(mode) = capture.as_ref() {
            if mode.started_at.elapsed() > CAPTURE_TIMEOUT {
                *capture = None;
                *state.capture_guard.lock().unwrap() = None;
                drop(capture);
                crate::eval(app, "window.__blazePtt && window.__blazePtt.onCapture && window.__blazePtt.onCapture({state:'cancelled',reason:'timeout'});");
                return;
            }
            if is_press {
                if token == "key:Escape" {
                    *capture = None;
                    *state.capture_guard.lock().unwrap() = None;
                    drop(capture);
                    crate::eval(app, "window.__blazePtt && window.__blazePtt.onCapture && window.__blazePtt.onCapture({state:'cancelled',reason:'escape'});");
                    return;
                }
                match parse_bindable(token) {
                    Ok(binding) => {
                        // The same physical press is delivered by both the
                        // rdev hook and the Windows suppression hook, and may
                        // also arrive through the web fallback. Ignore the
                        // rest of this press/release cycle so binding a key
                        // does not immediately key the microphone.
                        *state.capture_guard.lock().unwrap() = Some(CaptureGuard {
                            token: token.to_string(),
                        });
                        *capture = None;
                        drop(capture);
                        state.set_binding(app, binding);
                        return;
                    }
                    Err(message) => {
                        let message = message.replace('\\', "\\\\").replace('\'', "\\'");
                        crate::eval(app, &format!("window.__blazePtt && window.__blazePtt.onCapture && window.__blazePtt.onCapture({{state:'capturing',error:'{message}'}});"));
                        return;
                    }
                }
            }
            // While capturing, ignore non-binding events.
            return;
        }
    }

    // A binding was just captured. Ignore the remaining press/release edges
    // from that same physical input so it does not immediately key the radio.
    {
        let mut guard = state.capture_guard.lock().unwrap();
        if guard.as_ref().is_some_and(|entry| entry.token == token) {
            if !is_press {
                *guard = None;
            }
            return;
        }
    }

    let binding_matches = state.binding.lock().unwrap().as_str() == token;
    let transition = state
        .ptt
        .lock()
        .unwrap()
        .on_event(binding_matches, is_press);

    match transition {
        Transition::Pressed => {
            crate::eval(app, "window.__blazePtt && window.__blazePtt.press();");
        }
        Transition::Released => {
            crate::eval(app, "window.__blazePtt && window.__blazePtt.release();");
        }
        Transition::None => {}
    }
}

fn key_token(key: Key) -> String {
    match key {
        Key::ControlLeft | Key::ControlRight => "key:Ctrl".to_string(),
        Key::Unknown(17) => "key:Ctrl".to_string(),
        Key::Unknown(code) => format!("key:Unknown{code}"),
        other => {
            let debug = format!("{other:?}");
            // "KeyA" reads better as "A" in the tray menu.
            if let Some(letter) = debug.strip_prefix("Key") {
                if letter.len() == 1 {
                    return format!("key:{letter}");
                }
            }
            format!("key:{debug}")
        }
    }
}

fn button_token(button: Button) -> String {
    match button {
        Button::Left => "mouse:left".to_string(),
        Button::Right => "mouse:right".to_string(),
        Button::Middle => "mouse:middle".to_string(),
        // Windows reports XBUTTON1/XBUTTON2 as Unknown(1)/Unknown(2); most
        // other platforms use higher numbers for extra buttons.
        Button::Unknown(number) => format!("mouse:{number}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_side_buttons_use_stable_tokens() {
        assert_eq!(button_token(Button::Unknown(1)), "mouse:1");
        assert_eq!(button_token(Button::Unknown(2)), "mouse:2");
        assert_eq!(button_token(Button::Left), "mouse:left");
    }

    #[test]
    fn keys_use_rdev_variant_names() {
        assert_eq!(key_token(Key::F8), "key:F8");
        assert_eq!(key_token(Key::Space), "key:Space");
        assert_eq!(key_token(Key::KeyA), "key:A");
        assert_eq!(key_token(Key::ControlLeft), "key:Ctrl");
        assert_eq!(key_token(Key::ControlRight), "key:Ctrl");
        assert_eq!(key_token(Key::Unknown(17)), "key:Ctrl");
        assert_eq!(key_token(Key::Unknown(42)), "key:Unknown42");
    }

    #[test]
    fn web_capture_accepts_only_bindable_tokens() {
        assert_eq!(parse_bindable("key:F8").unwrap().as_str(), "key:F8");
        assert_eq!(parse_bindable("mouse:1").unwrap().as_str(), "mouse:1");
        assert!(parse_bindable("mouse:left").is_err());
        assert!(parse_bindable("mouse:right").is_err());
        assert!(parse_bindable("not a binding").is_err());
    }
}
