use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use base64::Engine as _;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use tauri::AppHandle;

const MANIFEST_URL: &str = "https://blaze.pl/downloads/latest.json";
const CHECK_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
// Keep the historical executable filename for in-place upgrades. The Windows
// product metadata and UI are branded Blaze Meetjam.
const REQUIRED_UPDATE_FILES: [&str; 2] = ["Blaze Voice.exe", "WebView2Loader.dll"];

fn is_sha256_hex(value: &str) -> bool {
    let value = value.trim();
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

// Ed25519 public key for verifying update manifests. Private key is kept offline.
const UPDATE_PUBLIC_KEY_B64: &str = "94zKTTPSkuoI/GPhk23Rqv2xgjNITSwh3DyUqePP3Uw=";

static CHECK_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Deserialize, Serialize)]
struct ManifestFile {
    name: String,
    sha256: String,
    size: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct Manifest {
    version: String,
    url: String,
    sha256: String,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    files: Vec<ManifestFile>,
    #[serde(default)]
    signature: String,
}

pub fn spawn_startup_check(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        if let Err(err) = check(app, false) {
            eprintln!("update check failed: {err}");
        }
    });
}

pub fn spawn_manual_check(app: AppHandle) {
    std::thread::spawn(move || {
        if let Err(err) = check(app, true) {
            eprintln!("update check failed: {err}");
            show_error("Update check failed", &err.to_string());
        }
    });
}

fn check(app: AppHandle, manual: bool) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    if CHECK_IN_PROGRESS
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        if manual {
            show_info("Update", "An update check is already in progress.");
        }
        return Ok(());
    }
    let result = check_inner(&app, manual);
    CHECK_IN_PROGRESS.store(false, Ordering::SeqCst);
    result
}

fn check_inner(
    app: &AppHandle,
    manual: bool,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let manifest = fetch_manifest()?;
    let current = env!("CARGO_PKG_VERSION");

    if !is_newer(&manifest.version, current) {
        if manual {
            show_info(
                "No update available",
                &format!("Blaze Meetjam {current} is up to date."),
            );
        }
        return Ok(());
    }

    let notes = if manifest.notes.trim().is_empty() {
        String::new()
    } else {
        format!("\n\n{}", manifest.notes.trim())
    };
    let prompt = format!(
        "A new version of Blaze Meetjam is available.\n\nCurrent: {current}\nLatest: {}{notes}\n\nDownload and install the update now?",
        manifest.version
    );

    if !confirm("Update available", &prompt) {
        return Ok(());
    }

    let zip_path = download_update(app, &manifest)?;
    verify_sha256(&zip_path, &manifest.sha256)?;
    apply_update(app, &zip_path, &manifest)?;
    Ok(())
}

fn fetch_manifest() -> Result<Manifest, Box<dyn std::error::Error + Send + Sync>> {
    let response = ureq::get(MANIFEST_URL)
        .timeout(CHECK_TIMEOUT)
        .set("Accept", "application/json")
        .call()?;
    let manifest: Manifest = response.into_json()?;
    validate_manifest(&manifest)?;
    verify_manifest_signature(&manifest)?;
    Ok(manifest)
}

fn validate_manifest(manifest: &Manifest) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    if manifest.version.trim().is_empty() || manifest.url.trim().is_empty() || manifest.sha256.trim().is_empty() {
        return Err("update manifest is missing required fields".into());
    }
    if !is_sha256_hex(&manifest.sha256) {
        return Err("update manifest has an invalid archive SHA-256".into());
    }
    if manifest.signature.trim().is_empty() {
        return Err("update manifest is missing signature".into());
    }
    if manifest.files.is_empty() {
        return Err("update manifest is missing file hashes".into());
    }

    let mut names = std::collections::HashSet::new();
    for f in &manifest.files {
        if f.name.trim().is_empty() || f.sha256.trim().is_empty() {
            return Err("update manifest contains invalid file entry".into());
        }
        if f.name.contains('/') || f.name.contains('\\') || f.name.contains("..") {
            return Err("update manifest contains unsafe file name".into());
        }
        if !is_sha256_hex(&f.sha256) {
            return Err(format!("update file '{}' has an invalid SHA-256", f.name).into());
        }
        if f.size == 0 {
            return Err(format!("update file '{}' has an invalid size", f.name).into());
        }
        if !names.insert(f.name.as_str()) {
            return Err(format!("update manifest contains duplicate file '{}'", f.name).into());
        }
    }

    for required in REQUIRED_UPDATE_FILES {
        if !manifest.files.iter().any(|f| f.name == required) {
            return Err(format!("update manifest is missing required file '{required}'").into());
        }
    }
    Ok(())
}

#[derive(Debug, Serialize)]
struct SignedFile<'a> {
    name: &'a str,
    sha256: String,
    size: u64,
}

#[derive(Debug, Serialize)]
struct SignedPayloadNormalized<'a> {
    version: &'a str,
    url: &'a str,
    sha256: String,
    notes: &'a str,
    files: Vec<SignedFile<'a>>,
}

fn signed_payload_bytes(manifest: &Manifest) -> Result<Vec<u8>, Box<dyn std::error::Error + Send + Sync>> {
    let files = manifest
        .files
        .iter()
        .map(|f| SignedFile {
            name: f.name.trim(),
            sha256: f.sha256.trim().to_ascii_lowercase(),
            size: f.size,
        })
        .collect();
    let payload = SignedPayloadNormalized {
        version: manifest.version.trim(),
        url: manifest.url.trim(),
        sha256: manifest.sha256.trim().to_ascii_lowercase(),
        notes: &manifest.notes,
        files,
    };
    Ok(serde_json::to_vec(&payload)?)
}

fn verify_manifest_signature(manifest: &Manifest) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let pubkey_bytes = base64::engine::general_purpose::STANDARD
        .decode(UPDATE_PUBLIC_KEY_B64)
        .map_err(|_| "embedded update public key is invalid")?;
    let pubkey: [u8; 32] = pubkey_bytes
        .as_slice()
        .try_into()
        .map_err(|_| "embedded update public key has wrong length")?;
    let verifying_key = VerifyingKey::from_bytes(&pubkey)
        .map_err(|_| "embedded update public key is invalid")?;

    let sig_bytes = base64::engine::general_purpose::STANDARD
        .decode(manifest.signature.trim())
        .map_err(|_| "update manifest signature is invalid base64")?;
    let sig_arr: [u8; 64] = sig_bytes
        .as_slice()
        .try_into()
        .map_err(|_| "update manifest signature has wrong length")?;
    let signature = Signature::from_bytes(&sig_arr);

    let payload = signed_payload_bytes(manifest)?;
    verifying_key
        .verify(&payload, &signature)
        .map_err(|_| "update manifest signature verification failed")?;
    Ok(())
}

fn is_newer(latest: &str, current: &str) -> bool {
    fn parse(v: &str) -> Vec<u64> {
        v.trim()
            .trim_start_matches(['v', 'V'])
            .split('.')
            .map(|p| p.chars().take_while(|c| c.is_ascii_digit()).collect::<String>())
            .map(|p| p.parse::<u64>().unwrap_or(0))
            .collect()
    }
    let l = parse(latest);
    let c = parse(current);
    let len = l.len().max(c.len());
    for i in 0..len {
        let lv = *l.get(i).unwrap_or(&0);
        let cv = *c.get(i).unwrap_or(&0);
        if lv > cv {
            return true;
        }
        if lv < cv {
            return false;
        }
    }
    false
}

fn download_update(
    app: &AppHandle,
    manifest: &Manifest,
) -> Result<PathBuf, Box<dyn std::error::Error + Send + Sync>> {
    show_progress(app, 0, "Downloading update…");

    let response = ureq::get(&manifest.url)
        .timeout(DOWNLOAD_TIMEOUT)
        .call()?;
    let total = response
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);

    let mut reader = response.into_reader();
    let mut path = std::env::temp_dir();
    path.push(format!(
        "blaze-voice-update-{}.zip",
        manifest.version.replace(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-', "_")
    ));
    let mut file = fs::File::create(&path)?;
    let mut downloaded: u64 = 0;
    let mut buf = [0u8; 64 * 1024];
    let mut last_pct: u64 = 0;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        downloaded += n as u64;
        if total > 0 {
            let pct = ((downloaded * 100) / total).min(100);
            if pct >= last_pct + 5 || pct == 100 {
                last_pct = pct;
                show_progress(app, pct, &format!("Downloading update… {pct}%"));
            }
        }
    }
    file.flush()?;
    show_progress(app, 100, "Verifying update…");
    Ok(path)
}

fn sha256_hex(path: &Path) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    use sha2::{Digest, Sha256};
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn verify_sha256(
    path: &Path,
    expected_hex: &str,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let got = sha256_hex(path)?;
    let expected = expected_hex.trim().to_ascii_lowercase();
    if got != expected {
        let _ = fs::remove_file(path);
        return Err(format!("SHA-256 mismatch: expected {expected}, got {got}").into());
    }
    Ok(())
}

fn verify_staged_files(
    staging_dir: &Path,
    files: &[ManifestFile],
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    for f in files {
        let path = staging_dir.join(&f.name);
        if !path.exists() {
            return Err(format!("update missing expected file '{}'", f.name).into());
        }
        let meta = fs::metadata(&path)?;
        if meta.len() != f.size {
            return Err(format!("update file '{}' has unexpected size", f.name).into());
        }
        let got = sha256_hex(&path)?;
        let expected = f.sha256.trim().to_ascii_lowercase();
        if got != expected {
            return Err(format!("update file '{}' failed SHA-256 verification", f.name).into());
        }
    }
    Ok(())
}

fn apply_update(
    app: &AppHandle,
    zip_path: &Path,
    manifest: &Manifest,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let version = &manifest.version;
    let current_exe = std::env::current_exe()?;
    let install_dir = current_exe
        .parent()
        .ok_or("cannot determine install directory")?
        .to_path_buf();
    let staging_dir = install_dir.join(".update-staging");
    if staging_dir.exists() {
        let _ = fs::remove_dir_all(&staging_dir);
    }
    fs::create_dir_all(&staging_dir)?;

    extract_zip(zip_path, &staging_dir, &manifest.files)?;
    verify_staged_files(&staging_dir, &manifest.files)?;

    show_progress(app, 100, &format!("Installing update {version}…"));

    #[cfg(windows)]
    {
        launch_windows_helper(&install_dir, &staging_dir, &current_exe)?;
        // Give the helper a moment to start, then exit.
        std::thread::sleep(Duration::from_millis(500));
        app.exit(0);
        return Ok(());
    }

    #[cfg(not(windows))]
    {
        let _ = (install_dir, staging_dir, current_exe, version);
        let _ = fs::remove_file(zip_path);
        show_error(
            "Update downloaded",
            "Update downloaded and verified, but automatic install is only supported on Windows. Staged files were left in .update-staging next to the executable.",
        );
        hide_progress(app);
        Ok(())
    }
}

fn extract_zip(
    zip_path: &Path,
    staging_dir: &Path,
    files: &[ManifestFile],
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let allowed: std::collections::HashMap<&str, u64> = files
        .iter()
        .map(|f| (f.name.as_str(), f.size))
        .collect();
    let file = fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let Some(enclosed) = entry.enclosed_name() else {
            continue;
        };
        let file_name = enclosed
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        let Some(expected_size) = allowed.get(file_name) else {
            continue;
        };
        if entry.size() != *expected_size {
            return Err(format!(
                "update archive entry '{}' has unexpected size",
                file_name
            )
            .into());
        }
        let out_path = staging_dir.join(file_name);
        let mut out = fs::File::create(&out_path)?;
        std::io::copy(&mut entry, &mut out)?;
        out.flush()?;
    }
    Ok(())
}

#[cfg_attr(not(windows), allow(dead_code))]
fn windows_update_script(
    pid: u32,
    install_dir: &Path,
    staging_dir: &Path,
    exe_name: &str,
) -> String {
    // Helper waits for the process to exit, removes old files, moves new files,
    // relaunches, and cleans up files left by older updaters.
    format!(
        "@echo off\r\n\
setlocal enableextensions\r\n\
set \"PID={pid}\"\r\n\
set \"INSTALL={install}\"\r\n\
set \"STAGING={staging}\"\r\n\
set \"EXE={exe_name}\"\r\n\
:waitloop\r\n\
tasklist /FI \"PID eq %PID%\" 2>NUL | find \"%PID%\" >NUL\r\n\
if %ERRORLEVEL%==0 (\r\n\
  timeout /t 1 /nobreak >NUL\r\n\
  goto waitloop\r\n\
)\r\n\
timeout /t 1 /nobreak >NUL\r\n\
if exist \"%INSTALL%\\%EXE%\" del /f /q \"%INSTALL%\\%EXE%\" >NUL 2>NUL\r\n\
if exist \"%INSTALL%\\WebView2Loader.dll\" del /f /q \"%INSTALL%\\WebView2Loader.dll\" >NUL 2>NUL\r\n\
if exist \"%INSTALL%\\%EXE%.old\" del /f /q \"%INSTALL%\\%EXE%.old\" >NUL 2>NUL\r\n\
if exist \"%INSTALL%\\WebView2Loader.dll.old\" del /f /q \"%INSTALL%\\WebView2Loader.dll.old\" >NUL 2>NUL\r\n\
move /y \"%STAGING%\\Blaze Voice.exe\" \"%INSTALL%\\%EXE%\" >NUL 2>NUL\r\n\
move /y \"%STAGING%\\WebView2Loader.dll\" \"%INSTALL%\\WebView2Loader.dll\" >NUL 2>NUL\r\n\
start \"\" \"%INSTALL%\\%EXE%\"\r\n\
rmdir /s /q \"%STAGING%\" >NUL 2>NUL\r\n\
del /f /q \"%~f0\" >NUL 2>NUL\r\n\
",
        pid = pid,
        install = install_dir.display(),
        staging = staging_dir.display(),
        exe_name = exe_name,
    )
}

#[cfg(windows)]
fn launch_windows_helper(
    install_dir: &Path,
    staging_dir: &Path,
    current_exe: &Path,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;

    let exe_name = current_exe
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Blaze Voice.exe");
    let pid = std::process::id();
    let script_path = std::env::temp_dir().join("blaze-voice-update.cmd");
    let script = windows_update_script(pid, install_dir, staging_dir, exe_name);
    fs::write(&script_path, script)?;

    std::process::Command::new("cmd.exe")
        .args(["/C", &script_path.to_string_lossy()])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    Ok(())
}

fn show_progress(app: &AppHandle, pct: u64, text: &str) {
    let text_js = serde_json::to_string(text).unwrap_or_else(|_| "\"Updating…\"".to_string());
    let script = format!(
        "(function(){{var id='__blazeUpdateProgress';var el=document.getElementById(id);if(!el){{el=document.createElement('div');el.id=id;el.style.cssText='position:fixed;right:16px;bottom:16px;z-index:99999;background:#111827;color:#e5e7eb;padding:12px 14px;border-radius:10px;font:13px/1.4 system-ui,sans-serif;box-shadow:0 6px 24px rgba(0,0,0,.35);min-width:260px';el.innerHTML='<div id=\"__blazeUpdateText\" style=\"margin-bottom:8px\"></div><div style=\"height:8px;background:#374151;border-radius:999px;overflow:hidden\"><div id=\"__blazeUpdateBar\" style=\"height:8px;width:0%;background:#60a5fa\"></div></div>';document.body.appendChild(el);}}var t=document.getElementById('__blazeUpdateText');if(t)t.textContent={text_js};var b=document.getElementById('__blazeUpdateBar');if(b)b.style.width='{pct}%';}})();",
        text_js = text_js,
        pct = pct.min(100),
    );
    crate::eval(app, &script);
}

#[cfg(not(windows))]
fn hide_progress(app: &AppHandle) {
    crate::eval(app, "var e=document.getElementById('__blazeUpdateProgress'); if(e) e.remove();");
}

#[cfg(windows)]
fn confirm(title: &str, message: &str) -> bool {
    use std::ffi::OsStr;
    use std::iter::once;
    use std::os::windows::ffi::OsStrExt;
    use winapi::um::winuser::{MessageBoxW, IDYES, MB_ICONQUESTION, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO};
    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(once(0)).collect()
    }
    let title_w = wide(title);
    let msg_w = wide(message);
    let result = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            msg_w.as_ptr(),
            title_w.as_ptr(),
            MB_YESNO | MB_ICONQUESTION | MB_SETFOREGROUND | MB_TOPMOST,
        )
    };
    result == IDYES
}

#[cfg(not(windows))]
fn confirm(title: &str, message: &str) -> bool {
    eprintln!("[update] {title}: {message}");
    false
}

#[cfg(windows)]
pub(crate) fn show_info(title: &str, message: &str) {
    use std::ffi::OsStr;
    use std::iter::once;
    use std::os::windows::ffi::OsStrExt;
    use winapi::um::winuser::{MessageBoxW, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_TOPMOST};
    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(once(0)).collect()
    }
    let title_w = wide(title);
    let msg_w = wide(message);
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            msg_w.as_ptr(),
            title_w.as_ptr(),
            MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND | MB_TOPMOST,
        );
    }
}

#[cfg(not(windows))]
pub(crate) fn show_info(title: &str, message: &str) {
    eprintln!("[update] {title}: {message}");
}

#[cfg(windows)]
pub(crate) fn show_error(title: &str, message: &str) {
    use std::ffi::OsStr;
    use std::iter::once;
    use std::os::windows::ffi::OsStrExt;
    use winapi::um::winuser::{MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MB_TOPMOST};
    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(once(0)).collect()
    }
    let title_w = wide(title);
    let msg_w = wide(message);
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            msg_w.as_ptr(),
            title_w.as_ptr(),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND | MB_TOPMOST,
        );
    }
}

#[cfg(not(windows))]
pub(crate) fn show_error(title: &str, message: &str) {
    eprintln!("[update] {title}: {message}");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn required_file(name: &str) -> ManifestFile {
        ManifestFile {
            name: name.to_string(),
            sha256: "a".repeat(64),
            size: 1,
        }
    }

    fn valid_manifest() -> Manifest {
        Manifest {
            version: "1.2.3".to_string(),
            url: "https://blaze.pl/downloads/blaze.zip".to_string(),
            sha256: "b".repeat(64),
            notes: String::new(),
            files: vec![
                required_file("Blaze Voice.exe"),
                required_file("WebView2Loader.dll"),
            ],
            signature: "signature".to_string(),
        }
    }

    #[test]
    fn updater_never_creates_old_backup_files() {
        let script = windows_update_script(
            42,
            Path::new(r"C:\Blaze Voice"),
            Path::new(r"C:\Blaze Voice\.update-staging"),
            "Blaze Voice.exe",
        );
        assert!(script.contains(r#"del /f /q "%INSTALL%\%EXE%""#));
        assert!(script.contains(r#"del /f /q "%INSTALL%\WebView2Loader.dll""#));
        assert!(!script.contains(r#"move /y "%INSTALL%\%EXE%" "%INSTALL%\%EXE%.old""#));
        assert!(!script.contains(
            r#"move /y "%INSTALL%\WebView2Loader.dll" "%INSTALL%\WebView2Loader.dll.old""#
        ));
        // Older builds left .old files behind; the new helper removes them.
        assert!(script.contains(r#"del /f /q "%INSTALL%\%EXE%.old""#));
        assert!(script.contains(r#"del /f /q "%INSTALL%\WebView2Loader.dll.old""#));
    }

    #[test]
    fn manifest_requires_installer_files() {
        let mut manifest = valid_manifest();
        assert!(validate_manifest(&manifest).is_ok());

        manifest.files.pop();
        assert!(validate_manifest(&manifest).is_err());
    }

    #[test]
    fn manifest_rejects_bad_hashes_and_duplicate_names() {
        let mut manifest = valid_manifest();
        manifest.files[0].sha256 = "not-a-hash".to_string();
        assert!(validate_manifest(&manifest).is_err());

        let mut manifest = valid_manifest();
        manifest.files.push(manifest.files[0].clone());
        assert!(validate_manifest(&manifest).is_err());
    }
}
