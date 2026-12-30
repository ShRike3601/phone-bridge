//! Native in-app Microsoft Store rating (`StoreContext::RequestRateAndReviewAppAsync`) +
//! strictly opt-in, user-initiated feedback/bug/feature ticket submission over HTTPS (WinHTTP).
//!
//! Zero background telemetry: nothing ever leaves this PC unless the user explicitly types a
//! message and clicks Send.

use std::fs;

use serde::Deserialize;
use serde_json::{json, Value};

/// Set this to your deployed Cloudflare Worker URL (see `release/feedback-worker/README.md`).
/// Users/testers can also override it via `%APPDATA%\phone-bridge\feedback-url.txt`.
const DEFAULT_ENDPOINT: &str = "";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackReq {
    pub kind: String,
    #[serde(default)]
    pub title: String,
    pub message: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub include_diagnostics: bool,
}

pub fn endpoint() -> Option<String> {
    let custom = fs::read_to_string(crate::state_dir().join("feedback-url.txt"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| s.starts_with("https://"));
    if custom.is_some() {
        return custom;
    }
    let d = DEFAULT_ENDPOINT.trim();
    if d.starts_with("https://") {
        Some(d.to_string())
    } else {
        None
    }
}

pub fn info_json() -> Value {
    json!({
        "configured": endpoint().is_some(),
        "packaged": crate::packaged(),
    })
}

/// Opens the native Microsoft Store 5-star review popup right inside the app window.
pub fn rate_in_store() -> Result<Value, String> {
    if !crate::packaged() {
        return Ok(json!({
            "ok": false,
            "reason": "Native Store rating opens inside the Microsoft Store version of Phone Bridge Link."
        }));
    }
    let ctx = windows::Services::Store::StoreContext::GetDefault()
        .map_err(|e| format!("Store context unavailable: {e}"))?;
    let res = ctx
        .RequestRateAndReviewAppAsync()
        .and_then(|op| op.join())
        .map_err(|e| format!("Could not open Store rating prompt: {e}"))?;
    let status = res.Status().map(|s| format!("{s:?}")).unwrap_or_default();
    Ok(json!({ "ok": true, "status": status }))
}

fn diagnostics_json() -> Value {
    let link = crate::tray::status()
        .and_then(|s| s.split_once(" connected over ").map(|(_, l)| l.to_string()))
        .unwrap_or_else(|| "offline".into());
    let android_ver = crate::send_target()
        .as_deref()
        .and_then(crate::phone_status)
        .map(|s| s.app_version_name)
        .unwrap_or_default();
    json!({
        "appVersion": env!("CARGO_PKG_VERSION"),
        "packaged": crate::packaged(),
        "osArch": std::env::consts::ARCH,
        "link": link,
        "androidVersion": android_ver,
    })
}

pub fn submit(req: FeedbackReq) -> Result<Value, String> {
    let kind = match req.kind.trim().to_lowercase().as_str() {
        "bug" | "bug-report" => "bug",
        "feature" | "feature-request" => "feature-request",
        _ => "suggestion",
    };
    let title = req.title.chars().filter(|c| !c.is_control()).take(120).collect::<String>().trim().to_string();
    let message = req.message.chars().filter(|c| *c == '\n' || *c == '\t' || !c.is_control()).take(4000).collect::<String>().trim().to_string();
    let email = req.email.chars().filter(|c| !c.is_control()).take(120).collect::<String>().trim().to_string();
    if message.len() < 8 {
        return Err("Please write a short description (at least 8 characters).".into());
    }

    let mut payload = json!({
        "kind": kind,
        "title": if title.is_empty() { format!("[{kind}] User feedback") } else { title },
        "message": message,
    });
    if !email.is_empty() {
        payload["email"] = json!(email);
    }
    if req.include_diagnostics {
        payload["diagnostics"] = diagnostics_json();
    }
    let body_str = serde_json::to_string_pretty(&payload).unwrap();

    let Some(url) = endpoint() else {
        return Ok(json!({
            "sent": false,
            "draft": true,
            "report": body_str,
            "message": "Feedback endpoint is not configured in this build yet. Your report is ready below to copy — nothing was sent."
        }));
    };

    match winhttp_post_json(&url, &body_str) {
        Ok((200..=299, resp)) => {
            let ticket = serde_json::from_str::<Value>(&resp)
                .ok()
                .and_then(|v| v.get("ticket").and_then(|t| t.as_str()).map(String::from));
            Ok(json!({
                "sent": true,
                "ticket": ticket,
                "message": "Sent — thank you! Your feedback goes directly to the developer's review queue."
            }))
        }
        Ok((code, _)) => Ok(json!({
            "sent": false,
            "draft": true,
            "report": body_str,
            "message": format!("Feedback server answered HTTP {code}. Your report is kept below to copy.")
        })),
        Err(e) => Ok(json!({
            "sent": false,
            "draft": true,
            "report": body_str,
            "message": format!("Could not reach feedback server ({e}). Your report is kept below to copy.")
        })),
    }
}

/// Zero-dependency HTTPS POST using Windows' built-in WinHTTP (respects system TLS & proxies).
fn winhttp_post_json(url: &str, json_body: &str) -> Result<(u32, String), String> {
    use windows::core::PCWSTR;
    use windows::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData,
        WinHttpReceiveResponse, WinHttpSendRequest, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
        WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };

    let without_scheme = url.strip_prefix("https://").ok_or("Feedback URL must use HTTPS")?;
    let (host_port, path) = match without_scheme.find('/') {
        Some(i) => (&without_scheme[..i], &without_scheme[i..]),
        None => (without_scheme, "/"),
    };
    if host_port.contains('@') {
        return Err("Feedback URL must not contain userinfo".into());
    }
    let (host, port) = if let Some(rest) = host_port.strip_prefix('[') {
        let end = rest.find(']').ok_or("Invalid IPv6 host")?;
        let h = &rest[..end];
        let p = rest[end + 1..].strip_prefix(':').and_then(|s| s.parse::<u16>().ok()).unwrap_or(443);
        (h, p)
    } else {
        match host_port.rsplit_once(':') {
            Some((h, p)) => (h, p.parse::<u16>().unwrap_or(443)),
            None => (host_port, 443),
        }
    };

    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let ua = wide("PhoneBridgeLink-Feedback/1.0");
    let host_w = wide(host);
    let verb_w = wide("POST");
    let path_w = wide(path);
    let hdr_w = wide("Content-Type: application/json\r\n");

    unsafe {
        let session = WinHttpOpen(PCWSTR(ua.as_ptr()), WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
        if session.is_null() {
            return Err("WinHttpOpen failed".into());
        }
        let _ = windows::Win32::Networking::WinHttp::WinHttpSetTimeouts(session, 5000, 5000, 10000, 15000);
        let conn = WinHttpConnect(session, PCWSTR(host_w.as_ptr()), port, 0);
        if conn.is_null() {
            let _ = WinHttpCloseHandle(session);
            return Err("WinHttpConnect failed".into());
        }
        let req = WinHttpOpenRequest(
            conn,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if req.is_null() {
            let _ = WinHttpCloseHandle(conn);
            let _ = WinHttpCloseHandle(session);
            return Err("WinHttpOpenRequest failed".into());
        }
        let body = json_body.as_bytes();
        let sent = WinHttpSendRequest(
            req,
            Some(&hdr_w[..hdr_w.len() - 1]),
            Some(body.as_ptr() as *const core::ffi::c_void),
            body.len() as u32,
            body.len() as u32,
            0,
        );
        if sent.is_err() || WinHttpReceiveResponse(req, std::ptr::null_mut()).is_err() {
            let _ = WinHttpCloseHandle(req);
            let _ = WinHttpCloseHandle(conn);
            let _ = WinHttpCloseHandle(session);
            return Err("Network request failed".into());
        }
        let mut status: u32 = 0;
        let mut status_sz: u32 = std::mem::size_of::<u32>() as u32;
        let _ = WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut core::ffi::c_void),
            &mut status_sz,
            std::ptr::null_mut(),
        );
        let mut out = Vec::new();
        loop {
            let mut avail: u32 = 0;
            if WinHttpQueryDataAvailable(req, &mut avail).is_err() || avail == 0 {
                break;
            }
            let take = avail.min(64 * 1024) as usize;
            let mut chunk = vec![0u8; take];
            let mut read = 0u32;
            if WinHttpReadData(req, chunk.as_mut_ptr() as *mut core::ffi::c_void, take as u32, &mut read).is_err() || read == 0 {
                break;
            }
            out.extend_from_slice(&chunk[..read as usize]);
            if out.len() > 64 * 1024 {
                break;
            }
        }
        let _ = WinHttpCloseHandle(req);
        let _ = WinHttpCloseHandle(conn);
        let _ = WinHttpCloseHandle(session);
        Ok((status, String::from_utf8_lossy(&out).into_owned()))
    }
}
