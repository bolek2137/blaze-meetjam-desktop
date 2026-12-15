use std::error::Error;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager};
use url::Url;

use crate::state::AppState;

type OAuthResult<T> = Result<T, Box<dyn Error>>;

const FLOW_TIMEOUT: Duration = Duration::from_secs(600);
const HTTP_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Deserialize)]
struct StartResponse {
    authorization_url: String,
}

#[derive(Deserialize)]
struct ExchangeResponse {
    ticket: String,
    next: String,
}

/// Run native OAuth through the system browser. The browser authenticates
/// against the backend, the backend redirects once to a loopback listener, and
/// the resulting one-time ticket is used to seed the WebView's session cookie.
pub fn begin(app: AppHandle) {
    {
        let state = app.state::<AppState>();
        if state.oauth_running.swap(true, Ordering::SeqCst) {
            drop(state);
            crate::update::show_info(
                "Sign-in in progress",
                "Complete Google sign-in in your browser, then return to Blaze Meetjam.",
            );
            return;
        }
    }

    let base_url = app.state::<AppState>().base_url();
    std::thread::spawn(move || {
        match run_flow(&app, &base_url) {
            Ok(()) => {}
            Err(err) => {
                eprintln!("native sign-in failed: {err}");
                crate::update::show_error("Sign-in failed", &err.to_string());
            }
        }
        if let Some(state) = app.try_state::<AppState>() {
            state.oauth_running.store(false, Ordering::SeqCst);
        }
    });
}

fn run_flow(app: &AppHandle, base_url: &str) -> OAuthResult<()> {
    let listener = bind_loopback_listener()?;
    let port = listener.local_addr()?.port();
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");

    let verifier = random_token(64);
    let challenge = pkce_challenge(&verifier);
    let client_state = random_token(24);

    let mut start = Url::parse(&format!("{base_url}/oidc/google/native/start"))?;
    start
        .query_pairs_mut()
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", &client_state)
        .append_pair("next", "/meetjam");

    let start_response = ureq::get(start.as_str())
        .timeout(HTTP_TIMEOUT)
        .call()
        .map_err(http_error)?;
    let start_body: StartResponse = start_response
        .into_json()
        .map_err(|err| io_error(format!("invalid start response: {err}")))?;
    let authorization_url = Url::parse(&start_body.authorization_url)?;

    open_system_browser(authorization_url.as_str())?;

    let (code, returned_state, flow) = wait_for_callback(listener, FLOW_TIMEOUT)?;
    if returned_state != client_state {
        return Err(io_error("sign-in state did not match; please try again"));
    }

    let exchange = ureq::post(&format!("{base_url}/oidc/google/native/exchange"))
        .timeout(HTTP_TIMEOUT)
        .send_json(serde_json::json!({
            "code": code,
            "code_verifier": verifier,
            "state": flow,
        }))
        .map_err(http_error)?;
    let exchanged: ExchangeResponse = exchange
        .into_json()
        .map_err(|err| io_error(format!("invalid exchange response: {err}")))?;

    let consume = Url::parse_with_params(
        &format!("{base_url}/auth/native/consume"),
        &[
            ("ticket", exchanged.ticket.as_str()),
            ("next", exchanged.next.as_str()),
        ],
    )?;

    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        window.navigate(consume)?;
    }
    Ok(())
}

/// Open the authorization URL through the operating system, never inside the
/// WebView. Windows uses ShellExecute directly so a malformed/custom default
/// browser registration cannot silently break the sign-in click.
#[cfg(windows)]
fn open_system_browser(url: &str) -> OAuthResult<()> {
    use std::ffi::OsStr;
    use std::iter::once;
    use std::os::windows::ffi::OsStrExt;
    use winapi::um::shellapi::ShellExecuteW;
    use winapi::um::winuser::SW_SHOWNORMAL;

    fn wide(value: &str) -> Vec<u16> {
        OsStr::new(value).encode_wide().chain(once(0)).collect()
    }

    let operation = wide("open");
    let target = wide(url);
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        return Err(io_error(format!(
            "could not open the system browser (ShellExecute error {})",
            result as isize
        )));
    }
    Ok(())
}

#[cfg(not(windows))]
fn open_system_browser(url: &str) -> OAuthResult<()> {
    webbrowser::open(url)
        .map_err(|err| io_error(format!("could not open the system browser: {err}")))
}

fn bind_loopback_listener() -> OAuthResult<TcpListener> {
    // Bind only to IPv4 loopback. The browser redirect never needs to be
    // reachable from another machine or network interface.
    Ok(TcpListener::bind(("127.0.0.1", 0))?)
}

fn parse_callback_path(path: &str) -> Option<Url> {
    let parsed = Url::parse(&format!("http://127.0.0.1{path}")).ok()?;
    (parsed.path() == "/callback").then_some(parsed)
}

fn wait_for_callback(
    listener: TcpListener,
    timeout: Duration,
) -> OAuthResult<(String, String, String)> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + timeout;

    loop {
        if Instant::now() >= deadline {
            return Err(io_error("timed out waiting for the browser sign-in"));
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let path = match read_request_path(&mut stream) {
                    Some(path) => path,
                    None => {
                        respond(&mut stream, "400 Bad Request", "Malformed request.");
                        continue;
                    }
                };
                let parsed = parse_callback_path(&path);
                let Some(parsed) = parsed else {
                    respond(&mut stream, "404 Not Found", "Not found.");
                    continue;
                };
                let params: std::collections::HashMap<String, String> =
                    parsed.query_pairs().into_owned().collect();

                if let Some(error) = params.get("error") {
                    respond(
                        &mut stream,
                        "400 Bad Request",
                        "Sign-in was cancelled. Return to Blaze Meetjam and try again.",
                    );
                    return Err(io_error(format!("provider returned error: {error}")));
                }

                let code = match params.get("code") {
                    Some(value) => value.clone(),
                    None => {
                        respond(&mut stream, "400 Bad Request", "Missing authorization code.");
                        return Err(io_error("callback did not include a code"));
                    }
                };
                let state = match params.get("state") {
                    Some(value) => value.clone(),
                    None => {
                        respond(&mut stream, "400 Bad Request", "Missing state.");
                        return Err(io_error("callback did not include a state"));
                    }
                };
                let flow = match params.get("flow") {
                    Some(value) => value.clone(),
                    None => {
                        respond(&mut stream, "400 Bad Request", "Missing sign-in flow.");
                        return Err(io_error("callback did not include a flow"));
                    }
                };

                respond(
                    &mut stream,
                    "200 OK",
                    "Sign-in complete. You can close this tab and return to Blaze Meetjam.",
                );
                return Ok((code, state, flow));
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(err) => return Err(Box::new(err)),
        }
    }
}

fn read_request_path(stream: &mut TcpStream) -> Option<String> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 1024];

    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                buffer.extend_from_slice(&chunk[..read]);
                if buffer.windows(4).any(|window| window == b"\r\n\r\n") || buffer.len() > 16_384 {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    let request = String::from_utf8_lossy(&buffer);
    let line = request.lines().next()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?;
    let path = parts.next()?;
    (method == "GET").then(|| path.to_string())
}

fn respond(stream: &mut TcpStream, status: &str, message: &str) {
    let body = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Blaze Meetjam</title>\
         <body style=\"font-family:system-ui,sans-serif;margin:3rem;max-width:36rem\">\
         <h1>Blaze Meetjam</h1><p>{message}</p></body>"
    );
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn random_token(bytes: usize) -> String {
    let mut buffer = vec![0_u8; bytes];
    rand::thread_rng().fill_bytes(&mut buffer);
    URL_SAFE_NO_PAD.encode(buffer)
}

fn pkce_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

fn io_error(message: impl Into<String>) -> Box<dyn Error> {
    Box::new(std::io::Error::new(
        std::io::ErrorKind::Other,
        message.into(),
    ))
}

fn http_error(error: ureq::Error) -> Box<dyn Error> {
    match error {
        ureq::Error::Status(code, response) => {
            let body = response.into_string().unwrap_or_default();
            io_error(format!("server returned HTTP {code}: {}", body.trim()))
        }
        other => io_error(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    #[test]
    fn pkce_challenge_is_s256_base64url_without_padding() {
        // RFC 7636 appendix B test vector.
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn tokens_are_url_safe_and_unpadded() {
        let token = random_token(32);
        assert!(!token.contains('='));
        assert!(!token.contains('+'));
        assert!(!token.contains('/'));
        assert_ne!(token, random_token(32));
    }

    #[test]
    fn loopback_listener_is_ipv4_only() {
        let listener = bind_loopback_listener().unwrap();
        let address = listener.local_addr().unwrap();
        assert!(address.ip().is_loopback());
        assert_eq!(address.ip().to_string(), "127.0.0.1");
    }

    #[test]
    fn callback_path_must_match_exactly() {
        assert!(parse_callback_path("/callback?code=x&state=y").is_some());
        assert!(parse_callback_path("/callback").is_some());
        assert!(parse_callback_path("/callback-evil?code=x").is_none());
        assert!(parse_callback_path("/other?code=x").is_none());
    }

    #[test]
    fn loopback_callback_receives_code_state_and_flow() {
        let listener = bind_loopback_listener().unwrap();
        let address = listener.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            write!(
                stream,
                "GET /callback?code=native-code&state=desktop-state&flow=signed-flow HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
        });

        let (code, state, flow) =
            wait_for_callback(listener, Duration::from_secs(2)).unwrap();
        assert_eq!(code, "native-code");
        assert_eq!(state, "desktop-state");
        assert_eq!(flow, "signed-flow");
        client.join().unwrap();
    }

    #[test]
    fn loopback_callback_requires_flow_state() {
        let listener = bind_loopback_listener().unwrap();
        let address = listener.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            write!(
                stream,
                "GET /callback?code=native-code&state=desktop-state HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            assert!(response.starts_with("HTTP/1.1 400 Bad Request"), "{response}");
        });

        let result = wait_for_callback(listener, Duration::from_secs(2));
        assert!(result.is_err());
        client.join().unwrap();
    }

    #[test]
    fn loopback_callback_rejects_non_callback_path() {
        let listener = bind_loopback_listener().unwrap();
        let address = listener.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            write!(
                stream,
                "GET /callback-evil?code=x&state=y&flow=z HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            assert!(response.starts_with("HTTP/1.1 404 Not Found"), "{response}");
        });

        let result = wait_for_callback(listener, Duration::from_millis(250));
        assert!(result.is_err());
        client.join().unwrap();
    }
}
