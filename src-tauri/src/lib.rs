mod oauth;
mod ptt;
mod settings;
mod state;
#[cfg(windows)]
mod suppress;
mod tray;
mod update;

use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};

pub use state::AppState;

#[tauri::command]
fn get_ptt_binding(state: tauri::State<'_, AppState>) -> serde_json::Value {
    serde_json::json!({
        "token": state.binding_token(),
        "label": state.binding_label(),
    })
}

#[tauri::command]
fn start_ptt_capture(app: AppHandle, state: tauri::State<'_, AppState>) {
    if state.is_capturing() {
        state.cancel_capture(&app);
    } else {
        state.begin_capture(&app);
    }
}

#[tauri::command]
fn set_ptt_binding(app: AppHandle, state: tauri::State<'_, AppState>, token: String) -> Result<serde_json::Value, String> {
    let binding = ptt::parse_bindable(&token)?;
    state.set_binding(&app, binding);
    Ok(serde_json::json!({ "token": state.binding_token(), "label": state.binding_label() }))
}

/// Evaluate JavaScript in the main webview. The remote page only needs the
/// small `window.__blazePtt` bridge; it never receives native Tauri IPC.
pub fn eval(app: &AppHandle, script: &str) {
    if let Some(window) = app.get_webview_window("main") {
        if let Err(err) = window.eval(script) {
            eprintln!("webview eval failed: {err}");
        }
    }
}

/// Force the microphone off before the process exits.
pub fn release_microphone(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        state.ptt.lock().unwrap().force_release();
    }
    eval(app, "window.__blazePtt && window.__blazePtt.release();");
}

/// Compare web origins without treating paths or queries as part of the origin.
fn is_same_origin(left: &url::Url, right: &url::Url) -> bool {
    left.scheme() == right.scheme()
        && left.host_str() == right.host_str()
        && left.port_or_known_default() == right.port_or_known_default()
}

fn is_native_signin_start(url: &url::Url) -> bool {
    let segments: Vec<&str> = url
        .path_segments()
        .map(|segments| segments.filter(|segment| !segment.is_empty()).collect())
        .unwrap_or_default();
    segments.len() == 3
        && segments[0] == "oidc"
        && segments[1] == "google"
        && segments[2] == "start"
}

fn create_main_window(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let base_url = app.state::<AppState>().base_url();
    let target = format!("{base_url}/meetjam");
    let url = url::Url::parse(&target)?;
    let nav_origin = url.clone();

    let nav_app = app.clone();
    let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
        .title("Blaze Meetjam")
        .inner_size(1280.0, 820.0)
        .min_inner_size(960.0, 620.0)
        .disable_drag_drop_handler()
        .initialization_script(
            r#"window.__BLAZE_DESKTOP__ = true;
var __blazeLockScroll = /\/(?:meetjam|voice)\/?$/.test(window.location.pathname);
(function(){
  var s=document.createElement('style');
  var scrollbars='html,body{scrollbar-width:none!important;-ms-overflow-style:none!important;}*{scrollbar-width:none!important;scrollbar-gutter:auto!important;}::-webkit-scrollbar{width:0!important;height:0!important;display:none!important;}';
  s.textContent=(__blazeLockScroll ? 'html,body{overflow:hidden!important;}' : '') + scrollbars;
  function attach(){ var root=document.head||document.documentElement; if(root) root.appendChild(s); }
  if (document.head || document.documentElement) attach();
  else document.addEventListener('DOMContentLoaded', attach, {once:true});
})();
window.addEventListener('contextmenu', function(e){ e.preventDefault(); }, {capture: true});
window.addEventListener('keydown', function(e) {
  const t = e.target;
  const tag = (t && t.tagName || '').toLowerCase();
  const editable = tag === 'input' || tag === 'textarea' || tag === 'select' || (t && t.isContentEditable);
  if (editable) return;
  const interactive = tag === 'button' || tag === 'a' || tag === 'summary' || tag === 'audio' || tag === 'video';
  if (interactive) return;
  // Space must not scroll the desktop page, even outside Meetjam.
  if (e.code === 'Space') { e.preventDefault(); return; }
  if (!__blazeLockScroll) return;
  const block = ['PageUp','PageDown','Home','End','ArrowUp','ArrowDown','ArrowLeft','ArrowRight'];
  if (block.includes(e.code)) { e.preventDefault(); }
}, {capture: true});
function __blazeBlockMouseNav(e){ if (e.button === 3 || e.button === 4) { e.preventDefault(); e.stopPropagation(); } }
window.addEventListener('mousedown', __blazeBlockMouseNav, {capture: true});
window.addEventListener('mouseup', __blazeBlockMouseNav, {capture: true});
window.addEventListener('auxclick', __blazeBlockMouseNav, {capture: true});"#,
        )
        .on_navigation(move |url| {
            // Keep untrusted external sites out of the native bridge. Normal
            // web links still open in the user's browser.
            if url.scheme() != "about" && !is_same_origin(&nav_origin, &url) {
                if matches!(url.scheme(), "http" | "https") {
                    let _ = webbrowser::open(url.as_str());
                }
                return false;
            }
            // Desktop Google sign-in must use the native PKCE flow, not the
            // web flow. Only start it from an explicit user action; opening
            // /login must not silently consume the next click.
            if is_native_signin_start(&url) {
                oauth::begin(nav_app.clone());
                return false;
            }
            if url.path() == "/__blaze_ptt_capture" {
                let mut token = None;
                let mut start_capture = false;
                for (key, value) in url.query_pairs() {
                    match key.as_ref() {
                        "token" => token = Some(value.into_owned()),
                        "capture" => start_capture = value == "1",
                        _ => {}
                    }
                }
                if let Some(token) = token {
                    // Prefer native capture when the page started it. The
                    // direct path keeps older web pages working too.
                    if nav_app.state::<AppState>().is_capturing() {
                        crate::ptt::handle_token(&nav_app, &token, true);
                    } else {
                        crate::ptt::bind_from_web(&nav_app, &token);
                    }
                } else if start_capture {
                    nav_app.state::<AppState>().begin_capture(&nav_app);
                }
                return false;
            }
            true
        })
        .build()?;

    window.show()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{is_native_signin_start, is_same_origin};

    #[test]
    fn navigation_origin_ignores_paths_but_checks_scheme_host_and_port() {
        let base = url::Url::parse("https://blaze.pl/meetjam").unwrap();
        let same = url::Url::parse("https://blaze.pl/__blaze_ptt_capture?token=key%3AF8").unwrap();
        let other_path = url::Url::parse("https://blaze.pl/login").unwrap();
        let other_host = url::Url::parse("https://example.com/meetjam").unwrap();
        let other_scheme = url::Url::parse("http://blaze.pl/meetjam").unwrap();
        let other_port = url::Url::parse("https://blaze.pl:8443/meetjam").unwrap();

        assert!(is_same_origin(&base, &same));
        assert!(is_same_origin(&base, &other_path));
        assert!(!is_same_origin(&base, &other_host));
        assert!(!is_same_origin(&base, &other_scheme));
        assert!(!is_same_origin(&base, &other_port));
    }

    #[test]
    fn native_oauth_starts_from_the_desktop_google_link() {
        let google = url::Url::parse("https://blaze.pl/oidc/google/start?next=%2Fmeetjam").unwrap();
        let native = url::Url::parse("https://blaze.pl/oidc/google/native/start").unwrap();
        let other_provider = url::Url::parse("https://blaze.pl/oidc/microsoft/start").unwrap();
        let login = url::Url::parse("https://blaze.pl/login").unwrap();

        assert!(is_native_signin_start(&google));
        assert!(!is_native_signin_start(&native));
        assert!(!is_native_signin_start(&other_provider));
        assert!(!is_native_signin_start(&login));
    }
}

#[cfg(windows)]
fn ensure_single_instance() -> bool {
    use std::ffi::OsStr;
    use std::iter::once;
    use std::os::windows::ffi::OsStrExt;
    use winapi::shared::winerror::ERROR_ALREADY_EXISTS;
    use winapi::um::errhandlingapi::GetLastError;
    use winapi::um::handleapi::CloseHandle;
    use winapi::um::synchapi::CreateMutexW;
    use winapi::um::winuser::{FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE};

    let name: Vec<u16> = OsStr::new("Local\\BlazeVoiceDesktopSingleton")
        .encode_wide()
        .chain(once(0))
        .collect();
    let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr()) };
    if handle.is_null() {
        return true;
    }
    let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if already_exists {
        // A second launch should surface the running tray instance instead
        // of appearing to do nothing.
        let title: Vec<u16> = OsStr::new("Blaze Meetjam")
            .encode_wide()
            .chain(once(0))
            .collect();
        let hwnd = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
        if !hwnd.is_null() {
            unsafe {
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
            }
        }
        unsafe { CloseHandle(handle) };
        eprintln!("Blaze Meetjam is already running.");
        return false;
    }
    // Keep the mutex handle open for the lifetime of the process. A raw
    // pointer has no destructor, so there is nothing to forget explicitly.
    let _ = handle;
    true
}

pub fn run() {
    #[cfg(windows)]
    if !ensure_single_instance() {
        return;
    }
    let app = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![get_ptt_binding, start_ptt_capture, set_ptt_binding])
        .setup(|app| {
            let config_dir = app.path().app_config_dir()?;
            std::fs::create_dir_all(&config_dir)?;
            let settings_path = config_dir.join("settings.json");
            let settings = settings::Settings::load(&settings_path);

            app.manage(AppState::new(settings, settings_path));
            tray::create(app.handle())?;
            create_main_window(app.handle())?;
            ptt::start(app.handle().clone());
            update::spawn_startup_check(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window keeps the tray client and push-to-talk alive.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!())
        .expect("failed to build Blaze Meetjam");

    app.run(|app, event| {
        if let RunEvent::ExitRequested { .. } = event {
            release_microphone(app);
        }
    });
}
