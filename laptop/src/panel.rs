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
        .route("/api/phone/roots", get(crate::pfs::api_roots))
        .route("/api/phone/list", post(crate::pfs::api_list))
        .route("/api/phone/get", post(crate::pfs::api_get))
        .route("/api/phone/preview", post(crate::pfs::api_preview))
        .route("/api/phone/preview-file/:token", get(crate::pfs::api_preview_file))
        .route("/api/phone/open", post(crate::pfs::api_open_cached))
        .route("/api/phone/thumb", get(crate::pfs::api_thumb))
        .route("/api/phone/put", post(crate::pfs::api_put))
        .route("/api/phone/mkdir", post(crate::pfs::api_mkdir))
        .route("/api/phone/file-rename", post(crate::pfs::api_rename))
        .route("/api/phone/delete", post(crate::pfs::api_delete))
        .route("/api/explorer", get(|| async { Json(crate::explorer::status_json()) }).post(|on: String| async move {
            match tokio::task::spawn_blocking(move || crate::explorer::set_enabled(on.trim() == "1")).await {
                Ok(Ok(())) => Json(crate::explorer::status_json()).into_response(),
                Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
                Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            }
        }))
        .route("/api/explorer/open", post(|| async {
            match crate::explorer::open_in_explorer() {
                Ok(()) => StatusCode::NO_CONTENT.into_response(),
                Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
            }
        }))
        .route("/api/explorer/refresh", post(|| async {
            tokio::task::spawn_blocking(crate::explorer::refresh_roots).await.ok();
            StatusCode::NO_CONTENT
        }))
        .route("/api/review/store", post(|| async {
            match tokio::task::spawn_blocking(crate::feedback::rate_in_store).await {
                Ok(Ok(v)) => Json(v).into_response(),
                Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
                Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            }
        }))
        .route("/api/feedback/info", get(|| async { Json(crate::feedback::info_json()) }))
        .route("/api/feedback/submit", post(|Json(req): Json<crate::feedback::FeedbackReq>| async move {
            match tokio::task::spawn_blocking(move || crate::feedback::submit(req)).await {
                Ok(Ok(v)) => Json(v).into_response(),
                Ok(Err(e)) => (StatusCode::BAD_REQUEST, e).into_response(),
                Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            }
        }))
        .route("/api/transfers/active", get(|| async { Json(crate::transfers::active_list()) }))
        .route("/api/transfers/locate", post(transfer_locate))
        .route("/api/transfers/remove", post(transfer_remove))
        .route("/api/transfers/clear", post(|| async { crate::transfers::clear_finished(); StatusCode::NO_CONTENT }))
        .route("/api/open-dir", post(open_dir))
        .route("/api/open-url", post(open_helper_url))
        .route("/api/obs/launch", post(obs_launch))
        .route("/api/cam/control", post(|cmd: String| async move { crate::cam::control(cmd.trim()) }))
        .route("/api/cam/open", post(|| async {
            match crate::cam::obs_url() {
                Some(u) => { crate::open_window(&u.replace("cam.mjpeg", "cam")); StatusCode::NO_CONTENT }
                None => StatusCode::NOT_FOUND,
            }
        }))
        .route("/api/cam/snapshot", post(|| async {
            match crate::cam::save_snapshot() {
                Ok(n) => Json(json!({ "saved": n })).into_response(),
                Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
            }
        }))
        .route("/api/mic/level", get(|| async { Json(crate::mic::level_json()) }))
        .route("/api/mic/control", post(|cmd: String| async move {
            match cmd.trim() {
                "start" => { crate::outbox::push_event("mic start".into()); StatusCode::NO_CONTENT }
                "stop" => { crate::outbox::push_event("mic stop".into()); StatusCode::NO_CONTENT }
                _ => StatusCode::BAD_REQUEST,
            }
        }))
        .route("/api/mic/monitor", post(|on: String| async move {
            crate::mic::set_monitoring(on.trim() == "1");
            StatusCode::NO_CONTENT
        }))
        .route("/api/mic/device", post(|id: String| async move {
            if let Ok(n) = id.trim().parse::<i32>() {
                crate::mic::set_device(n);
                StatusCode::NO_CONTENT
            } else {
                StatusCode::BAD_REQUEST
            }
        }))
        .route("/api/mic/record", post(|on: String| async move {
            if on.trim() == "1" {
                match crate::mic::start_recording(16000) {
                    Ok(n) => Json(json!({ "recording": true, "name": n })).into_response(),
                    Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
                }
            } else {
                let saved = crate::mic::stop_recording();
                Json(json!({ "recording": false, "saved": saved })).into_response()
            }
        }))
        .route("/api/pair", post(pair))
        .route("/api/folders/add", post(add_folder))
        .route("/api/folders/readonly", post(set_folder_readonly))
        .route("/api/folders/remove", post(remove_folder))
        .route("/api/firewall/check", post(firewall_check))
        .route("/api/firewall/fix", post(firewall_fix))
        .route("/api/view", post(|| async { crate::open_viewer().map(|_| StatusCode::NO_CONTENT).map_err(|_| StatusCode::NOT_FOUND) }))
        .route("/api/quit", post(|| async {
            crate::log("quit from the window");
            crate::pfs::clear_preview_cache();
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
    let phone_status = target
        .as_deref()
        .and_then(crate::phone_status)
        .or_else(|| crate::tray::last_seen_hash().as_deref().and_then(crate::phone_status));
    let android_outdated = connected.is_some()
        && phone_status
            .as_ref()
            .and_then(|s| s.app_version_code)
            .map(|c| c < crate::LATEST_ANDROID_CODE)
            .unwrap_or(true);
    let mic_devs = crate::mic::list_devices();
    let mic_selected = crate::mic::selected_device_from(&mic_devs);
    let mic_has_vb = mic_devs.iter().any(|d| d.is_virtual_cable);
    Json(json!({
        "laptop": laptop,
        "connected": connected, // "<phone> connected over <link>"
        "connectedName": connected_name,
        "connectedLink": connected_link,
        "phoneStatus": phone_status,
        "latestAndroidCode": crate::LATEST_ANDROID_CODE,
        "latestAndroidVersion": crate::LATEST_ANDROID_VERSION,
        "androidOutdated": android_outdated,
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
        "cam": {
            "active": crate::cam::active(),
            "front": crate::cam::is_front(),
            "torch": crate::cam::is_torch(),
            "obsUrl": crate::cam::obs_url(),
            "obsInstalled": obs_exe().is_some(),
        },
        "mic": {
            "active": crate::mic::active(),
            "level": crate::mic::level(),
            "monitoring": crate::mic::monitoring(),
            "recording": crate::mic::recording(),
            "selected": mic_selected,
            "hasVirtualCable": mic_has_vb,
            "devices": mic_devs,
        },
        "version": env!("CARGO_PKG_VERSION"),
        "explorer": crate::explorer::status_json(),
        "feedback": crate::feedback::info_json(),
    }))
}

fn set_bridge(on: bool) -> StatusCode {
    crate::paused().send_replace(!on);
    crate::tailscale::apply();
    crate::wifidirect::sync_pause();
    if !on {
        crate::tray::clear_if_paused();
    }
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
            crate::explorer::update_label(dev.display_name());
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

fn obs_exe() -> Option<std::path::PathBuf> {
    [
        r"C:\Program Files\obs-studio\bin\64bit\obs64.exe",
        r"C:\Program Files (x86)\obs-studio\bin\64bit\obs64.exe",
    ]
    .iter()
    .map(std::path::PathBuf::from)
    .find(|p| p.is_file())
}

async fn obs_launch() -> StatusCode {
    let Some(exe) = obs_exe() else { return StatusCode::NOT_FOUND };
    let mut cmd = std::process::Command::new(&exe);
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
    }
    if cmd.spawn().is_ok() { StatusCode::NO_CONTENT } else { StatusCode::INTERNAL_SERVER_ERROR }
}

async fn transfer_locate(Json(body): Json<serde_json::Value>) -> StatusCode {
    let Some(id) = body.get("id").and_then(|v| v.as_u64()) else { return StatusCode::BAD_REQUEST };
    if let Some(p) = crate::transfers::path_of(id) {
        if p.is_file() {
            if std::process::Command::new("explorer.exe")
                .arg(format!("/select,{}", p.display()))
                .spawn()
                .is_ok()
            {
                return StatusCode::NO_CONTENT;
            }
        }
    }
    let dl = crate::inbox();
    let _ = std::fs::create_dir_all(&dl);
    if std::process::Command::new("explorer.exe").arg(dl).spawn().is_ok() {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

async fn transfer_remove(Json(body): Json<serde_json::Value>) -> StatusCode {
    let Some(id) = body.get("id").and_then(|v| v.as_u64()) else { return StatusCode::BAD_REQUEST };
    if crate::transfers::remove(id) { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND }
}

async fn open_dir(which: String) -> StatusCode {
    let target = match which.trim() {
        "downloads" => {
            let d = crate::inbox();
            let _ = std::fs::create_dir_all(&d);
            d
        }
        "data" => crate::state_dir(),
        _ => return StatusCode::BAD_REQUEST,
    };
    if std::process::Command::new("explorer.exe").arg(target).spawn().is_ok() {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

async fn open_helper_url(which: String) -> StatusCode {
    let url = match which.trim() {
        "obs" => "https://obsproject.com/download",
        "vbcable" => "https://vb-audio.com/Cable/",
        _ => return StatusCode::BAD_REQUEST,
    };
    use std::os::windows::process::CommandExt;
    if std::process::Command::new("rundll32.exe").args(["url.dll,FileProtocolHandler", url]).creation_flags(0x0800_0000).spawn().is_ok() {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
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

#[cfg(test)]
mod tests {
    #[test]
    fn routes_build_without_overlap() {
        let _ = super::routes();
    }
}
