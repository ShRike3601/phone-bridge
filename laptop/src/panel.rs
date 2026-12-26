//! The Phone Bridge Link window on the laptop (Start menu, tray): status, paired phones, shared folders
//! and settings. Served on the loopback viewer port behind its per-run secret, like the screen
//! viewer, so only this laptop's user can open it; it changes the same files the CLI does.

use axum::{
    http::StatusCode,
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::json;

use crate::{load_devices, save_devices, Config};

const ANDROID_APK_URL: &str = "https://github.com/ShRike3601/phone-bridge/releases/latest/download/PhoneBridgeLink.apk";

pub fn routes() -> Router {
    Router::new()
        .route("/app", get(|| async { Html(include_str!("panel.html")) }))
        .route("/api/state", get(state))
        .route("/api/app-qr", get(app_qr))
        .route("/api/bridge", post(|on: String| async move { set_bridge(on == "1") }))
        .route("/api/wifidirect", post(|on: String| async move {
            match tokio::task::spawn_blocking(move || crate::wifidirect::set_manual(on == "1")).await {
                Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
                Ok(Err(e)) => (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
                Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            }
        }))
        .route("/api/autostart", post(autostart))
        .route("/api/tailscale", post(|on: String| async move {
            match tokio::task::spawn_blocking(move || crate::tailscale::set_managed(on == "1")).await {
                Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
                Ok(Err(e)) => (StatusCode::FORBIDDEN, e).into_response(),
                Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            }
        }))
        .route("/api/tailscale/now", post(|| async { tokio::task::spawn_blocking(crate::tailscale::turn_on_now).await.ok(); StatusCode::NO_CONTENT }))
        .route("/api/phone/target", post(target))
        .route("/api/phone/rename", post(rename))
        .route("/api/phone/remove", post(remove))
        .route("/api/pair", post(pair))
        .route("/api/folders/add", post(add_folder))
        .route("/api/folders/readonly", post(set_folder_readonly))
        .route("/api/folders/remove", post(remove_folder))
        .route("/api/firewall/check", post(firewall_check))
        .route("/api/firewall/fix", post(firewall_fix))
        .route("/api/view", post(|| async { crate::open_viewer().map(|_| StatusCode::NO_CONTENT).map_err(|_| StatusCode::NOT_FOUND) }))
        .route("/api/quit", post(|| async {
            crate::log("quit from the window");
            crate::tailscale::stop_now();
            std::process::exit(0);
            #[allow(unreachable_code)]
            StatusCode::NO_CONTENT
        }))
}

async fn state() -> Json<serde_json::Value> {
    let target = crate::send_target();
    let cfg = Config::load().ok();
    let phones: Vec<_> = load_devices()
        .into_iter()
        .map(|d| {
            let status = crate::phone_status(&d.token_hash);
            let display = d.display_name().to_string();
            json!({
                "name": d.name,
                "nickname": d.nickname.unwrap_or_default(),
                "displayName": display,
                "pairedAt": d.paired_at,
                "getsFiles": target.as_deref() == Some(&d.token_hash),
                "status": status,
            })
        })
        .collect();
    let roots: Vec<_> = cfg
        .as_ref()
        .map(|c| {
            c.roots
                .iter()
                .map(|r| json!({ "path": r, "found": r.is_dir(), "readOnly": c.is_read_only(r) }))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let laptop = crate::desk::info().await.0["name"].clone();
    let connected = crate::tray::status();
    let (connected_name, connected_link) = match connected.as_deref().and_then(|s| s.split_once(" connected over ")) {
        Some((n, l)) => (Some(n.to_string()), Some(l.to_string())),
        None => (None, None),
    };
    let phone_status = target.as_deref().and_then(crate::phone_status);
    Json(json!({
        "laptop": laptop,
        "connected": connected, // "<phone> connected over <link>"
        "connectedName": connected_name,
        "connectedLink": connected_link,
        "phoneStatus": phone_status,
        "on": !*crate::paused().borrow(),
        "sharing": crate::screen::sharing(),
        "autostart": crate::autostart(),
        "tailscale": { "installed": crate::tailscale::installed(), "onDemand": crate::tailscale::managed(), "running": tokio::task::spawn_blocking(crate::tailscale::running).await.unwrap_or(false) },
        "wifiDirect": crate::wifidirect::creds().map(|c| c.ssid).unwrap_or_default(),
        "wifiDirectOn": crate::wifidirect::is_active(),
        "wifiDirectManual": crate::wifidirect::is_manual(),
        "wifiDirectFirewallOk": crate::cached_firewall_ok(),
        "phones": phones,
        "roots": roots,
        "transfers": crate::transfers::list(),
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

fn set_bridge(on: bool) -> StatusCode {
    crate::paused().send_replace(!on);
    crate::tailscale::apply();
    crate::wifidirect::sync_pause();
    crate::log(if on { "turned on from the window" } else { "turned off from the window" });
    crate::tray::refresh();
    StatusCode::NO_CONTENT
}

async fn autostart(on: String) -> StatusCode {
    let Ok(exe) = std::env::current_exe() else { return StatusCode::INTERNAL_SERVER_ERROR };
    if crate::set_autostart(on == "1", &exe) { StatusCode::NO_CONTENT } else { StatusCode::INTERNAL_SERVER_ERROR }
}

/// Picks the phone that gets "Send to my phone" files (as `phone-bridge send-to`).
async fn target(name: String) -> StatusCode {
    let mut d = load_devices();
    if !d.iter().any(|x| x.name == name) {
        return StatusCode::NOT_FOUND;
    }
    d.iter_mut().for_each(|x| x.send_to = x.name == name);
    if save_devices(&d).is_ok() { StatusCode::NO_CONTENT } else { StatusCode::INTERNAL_SERVER_ERROR }
}

/// Sets or clears a custom nickname for a paired phone.
async fn rename(Json(body): Json<serde_json::Value>) -> StatusCode {
    let Some(name) = body.get("name").and_then(|v| v.as_str()) else { return StatusCode::BAD_REQUEST };
    let nick = body.get("nickname").and_then(|v| v.as_str()).map(|s| crate::clean_label(s, 40)).unwrap_or_default();
    let mut d = load_devices();
    let Some(dev) = d.iter_mut().find(|x| x.name == name) else { return StatusCode::NOT_FOUND };
    dev.nickname = if nick.is_empty() { None } else { Some(nick) };
    if save_devices(&d).is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR;
    }
    if let Some(target) = crate::send_target() {
        if let Some(dev) = d.iter().find(|x| x.token_hash == target) {
            crate::tray::rename_if_online(dev.display_name());
        }
    }
    StatusCode::NO_CONTENT
}

/// Unpairs a phone (as `phone-bridge revoke`): its key stops working at its next request.
async fn remove(name: String) -> StatusCode {
    let mut d = load_devices();
    let before = d.len();
    d.retain(|x| x.name != name);
    if d.len() == before {
        return StatusCode::NOT_FOUND;
    }
    crate::log("phone unpaired from the window");
    crate::wifidirect::forget();
    if save_devices(&d).is_ok() { StatusCode::NO_CONTENT } else { StatusCode::INTERNAL_SERVER_ERROR }
}

async fn pair() -> Response {
    match crate::new_pairing() {
        Ok((_, svg)) => Json(json!({ "svg": svg, "seconds": crate::PAIR_SECONDS })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    }
}

async fn app_qr() -> Response {
    match qrcode::QrCode::new(ANDROID_APK_URL) {
        Ok(c) => {
            let svg = c.render::<qrcode::render::svg::Color>().min_dimensions(280, 280).build();
            Json(json!({ "url": ANDROID_APK_URL, "svg": svg })).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// Windows' folder picker, then the folder joins the ones the phone can see.
async fn add_folder() -> StatusCode {
    let Some(p) = crate::tray::pick_folder().await else { return StatusCode::NO_CONTENT }; // cancelled
    let Ok(mut c) = Config::load() else { return StatusCode::INTERNAL_SERVER_ERROR };
    let p = std::path::PathBuf::from(p);
    if !c.roots.contains(&p) {
        c.roots.push(p);
    }
    if c.save().is_ok() { StatusCode::NO_CONTENT } else { StatusCode::INTERNAL_SERVER_ERROR }
}

async fn set_folder_readonly(Json(body): Json<serde_json::Value>) -> StatusCode {
    let Some(path) = body.get("path").and_then(|v| v.as_str()) else { return StatusCode::BAD_REQUEST };
    let Some(ro) = body.get("readOnly").and_then(|v| v.as_bool()) else { return StatusCode::BAD_REQUEST };
    let Ok(mut c) = Config::load() else { return StatusCode::INTERNAL_SERVER_ERROR };
    if !c.roots.iter().any(|r| r.as_os_str() == path) {
        return StatusCode::NOT_FOUND;
    }
    let pb = std::path::PathBuf::from(path);
    c.read_only.retain(|r| r.as_os_str() != path);
    if ro {
        c.read_only.push(pb);
    }
    if c.save().is_ok() { StatusCode::NO_CONTENT } else { StatusCode::INTERNAL_SERVER_ERROR }
}

async fn remove_folder(path: String) -> StatusCode {
    let Ok(mut c) = Config::load() else { return StatusCode::INTERNAL_SERVER_ERROR };
    c.roots.retain(|r| r.as_os_str() != path.as_str());
    c.read_only.retain(|r| r.as_os_str() != path.as_str());
    if c.save().is_ok() { StatusCode::NO_CONTENT } else { StatusCode::INTERNAL_SERVER_ERROR }
}

async fn firewall_check() -> Json<serde_json::Value> {
    let ok = tokio::task::spawn_blocking(crate::refresh_firewall_cache).await.unwrap_or(false);
    Json(json!({ "ok": ok }))
}

async fn firewall_fix() -> Json<serde_json::Value> {
    let ok = tokio::task::spawn_blocking(crate::firewall_wifi_direct).await.unwrap_or(false);
    crate::log(if ok { "Wi-Fi Direct firewall repaired from window" } else { "Wi-Fi Direct firewall repair declined or failed" });
    Json(json!({ "ok": ok }))
}
