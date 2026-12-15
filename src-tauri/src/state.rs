use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use std::time::Instant;

use ptt_core::{Binding, PttState, Transition};
use tauri::AppHandle;
use tauri::Manager;

use crate::settings::Settings;

#[derive(Debug, Clone)]
pub struct CaptureMode {
    pub started_at: Instant,
}

#[derive(Debug, Clone)]
pub struct CaptureGuard {
    pub token: String,
}

pub struct AppState {
    pub settings: Mutex<Settings>,
    pub settings_path: PathBuf,
    pub binding: Mutex<Binding>,
    pub ptt: Mutex<PttState>,
    pub capture: Mutex<Option<CaptureMode>>,
    pub capture_guard: Mutex<Option<CaptureGuard>>,
    pub oauth_running: AtomicBool,
}

impl AppState {
    pub fn new(settings: Settings, settings_path: PathBuf) -> Self {
        let binding = settings.binding();
        Self {
            settings: Mutex::new(settings),
            settings_path,
            binding: Mutex::new(binding),
            ptt: Mutex::new(PttState::new()),
            capture: Mutex::new(None),
            capture_guard: Mutex::new(None),
            oauth_running: AtomicBool::new(false),
        }
    }

    pub fn base_url(&self) -> String {
        self.settings.lock().unwrap().base_url.clone()
    }

    pub fn binding_label(&self) -> String {
        self.binding.lock().unwrap().label()
    }

    pub fn binding_token(&self) -> String {
        self.binding.lock().unwrap().as_str().to_string()
    }

    pub fn is_capturing(&self) -> bool {
        self.capture.lock().unwrap().is_some()
    }

    pub fn begin_capture(&self, app: &AppHandle) {
        *self.capture_guard.lock().unwrap() = None;
        *self.capture.lock().unwrap() = Some(CaptureMode { started_at: Instant::now() });
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
        crate::eval(app, "window.__blazePtt && window.__blazePtt.onCapture && window.__blazePtt.onCapture({state:'capturing'});");
    }

    pub fn cancel_capture(&self, app: &AppHandle) {
        let was_capturing = self.capture.lock().unwrap().take().is_some();
        *self.capture_guard.lock().unwrap() = None;
        if !was_capturing {
            return;
        }
        crate::eval(app, "window.__blazePtt && window.__blazePtt.onCapture && window.__blazePtt.onCapture({state:'cancelled'});");
    }

    /// Persist a new binding and release the microphone if the old binding was being held.
    pub fn set_binding(&self, app: &AppHandle, binding: Binding) {
        *self.capture.lock().unwrap() = None;
        *self.binding.lock().unwrap() = binding.clone();

        {
            let mut settings = self.settings.lock().unwrap();
            settings.ptt_binding = binding.as_str().to_string();
            if let Err(err) = settings.save(&self.settings_path) {
                eprintln!("could not save push-to-talk binding: {err}");
            }
        }

        let label = binding.label();
        let token = binding.as_str().to_string();
        crate::eval(app, &format!(
            "window.__blazePtt && window.__blazePtt.onCapture && window.__blazePtt.onCapture({{state:'bound',binding:'{}',label:'{}'}});",
            token.replace('\\', "\\\\").replace('\'', "\\'"),
            label.replace('\\', "\\\\").replace('\'', "\\'")
        ));

        if self.ptt.lock().unwrap().force_release() == Transition::Released {
            crate::eval(app, "window.__blazePtt && window.__blazePtt.release();");
        }
    }
}
