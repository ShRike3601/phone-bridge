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
        .route("/api/phone/remove", post(remove))
        .route("/api/pair", post(pair))
        .route("/api/folders/add", post(add_folder))
        .route("/api/folders/remove", post(remove_folder))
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
    let phones: Vec<_> = load_devices()
        .into_iter()
        .map(|d| json!({ "name": d.name, "pairedAt": d.paired_at, "getsFiles": target.as_deref() == Some(&d.token_hash) }))
        .collect();
    let roots: Vec<_> = Config::load().map(|c| c.roots).unwrap_or_default().into_iter().map(|r| json!({ "path": r, "found": r.is_dir() })).collect();
    let laptop = crate::desk::info().await.0["name"].clone();
    Json(json!({
        "laptop": laptop,
        "connected": crate::tray::status(), // "<phone> connected over <link>"
        "on": !*crate::paused().borrow(),
        "sharing": crate::screen::sharing(),
        "autostart": crate::autostart(),
        "tailscale": { "installed": crate::tailscale::installed(), "onDemand": crate::tailscale::managed(), "running": tokio::task::spawn_blocking(crate::tailscale::running).await.unwrap_or(false) },
        "wifiDirect": crate::wifidirect::creds().map(|c| c.ssid).unwrap_or_default(),
        "wifiDirectOn": crate::wifidirect::is_active(),
        "wifiDirectManual": crate::wifidirect::is_manual(),
        "phones": phones,
        "roots": roots,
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

async fn remove_folder(path: String) -> StatusCode {
    let Ok(mut c) = Config::load() else { return StatusCode::INTERNAL_SERVER_ERROR };
    c.roots.retain(|r| r.as_os_str() != path.as_str());
    if c.save().is_ok() { StatusCode::NO_CONTENT } else { StatusCode::INTERNAL_SERVER_ERROR }
}
