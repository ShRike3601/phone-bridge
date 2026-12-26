//! Reverse file browsing: lets the PC browse and pull files from folders the user explicitly
//! shared on the Android phone (via Android's Storage Access Framework — zero All Files Access).
//! Commands travel over the existing TLS 1.3 `/events` stream; replies arrive on `/pfs/reply` and
//! `/pfs/file` using the phone's authenticated bearer token.

use std::{
    collections::HashMap,
    fs,
    sync::{Mutex, OnceLock},
    time::Duration,
};

use axum::{
    body::Body,
    extract::Query,
    http::StatusCode,
    response::{IntoResponse, Response},
    Extension, Json,
};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::json;
use tokio::{io::AsyncWriteExt, sync::oneshot};

fn pending_json() -> &'static Mutex<HashMap<String, oneshot::Sender<Result<String, String>>>> {
    static M: OnceLock<Mutex<HashMap<String, oneshot::Sender<Result<String, String>>>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

fn pending_file() -> &'static Mutex<HashMap<String, oneshot::Sender<Result<serde_json::Value, String>>>> {
    static M: OnceLock<Mutex<HashMap<String, oneshot::Sender<Result<serde_json::Value, String>>>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Deserialize)]
pub struct IdQ {
    pub id: String,
}

#[derive(Deserialize)]
pub struct FileQ {
    pub id: String,
    pub name: String,
}

/// Phone → PC: reply to a `pfs <id> roots` or `pfs <id> list` request.
pub async fn reply(Query(q): Query<IdQ>, body: String) -> StatusCode {
    if let Some(tx) = pending_json().lock().unwrap().remove(&q.id) {
        let _ = tx.send(Ok(body));
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}

/// Phone → PC: error reply for a `pfs` request.
pub async fn error(Query(q): Query<IdQ>, body: String) -> StatusCode {
    if let Some(tx) = pending_json().lock().unwrap().remove(&q.id) {
        let _ = tx.send(Err(body.chars().take(200).collect()));
    }
    if let Some(tx) = pending_file().lock().unwrap().remove(&q.id) {
        let _ = tx.send(Err(body.chars().take(200).collect()));
    }
    StatusCode::NO_CONTENT
}

/// Phone → PC: streams a requested file directly into `Downloads\Phone Bridge`.
pub async fn file_reply(Extension(who): Extension<crate::Caller>, Query(q): Query<FileQ>, body: Body) -> StatusCode {
    let clean = clean_filename(&q.name);
    if !crate::valid_name(&clean) {
        if let Some(tx) = pending_file().lock().unwrap().remove(&q.id) {
            let _ = tx.send(Err("Invalid filename from phone".into()));
        }
        return StatusCode::BAD_REQUEST;
    }
    let phone = crate::device_display_name(&who.0);
    let tid = crate::transfers::start("down", &clean, 0, &phone, "active");
    let dir = crate::inbox();
    if fs::create_dir_all(&dir).is_err() {
        crate::transfers::finish(tid, 0, false);
        if let Some(tx) = pending_file().lock().unwrap().remove(&q.id) {
            let _ = tx.send(Err("Could not create Downloads\\Phone Bridge".into()));
        }
        return StatusCode::INTERNAL_SERVER_ERROR;
    }
    let part = dir.join(format!(".incoming-{}.part", &crate::random_token()[..10]));
    let mut f = match tokio::fs::File::create(&part).await {
        Ok(f) => f,
        Err(_) => {
            crate::transfers::finish(tid, 0, false);
            return StatusCode::INTERNAL_SERVER_ERROR;
        }
    };
    let mut s = body.into_data_stream();
    let mut ok = true;
    let mut written: u64 = 0;
    while let Some(chunk) = s.next().await {
        match chunk {
            Ok(b) if f.write_all(&b).await.is_ok() => written += b.len() as u64,
            _ => {
                ok = false;
                break;
            }
        }
    }
    ok &= f.flush().await.is_ok();
    drop(f);
    if !ok {
        let _ = fs::remove_file(&part);
        crate::transfers::finish(tid, written, false);
        if let Some(tx) = pending_file().lock().unwrap().remove(&q.id) {
            let _ = tx.send(Err("Transfer interrupted".into()));
        }
        return StatusCode::BAD_REQUEST;
    }
    let target = crate::free_name(&dir, &clean);
    if fs::rename(&part, &target).is_err() {
        let _ = fs::remove_file(&part);
        crate::transfers::finish(tid, written, false);
        return StatusCode::INTERNAL_SERVER_ERROR;
    }
    crate::transfers::finish(tid, written, true);
    let saved = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    crate::log("pulled a file from the phone");
    crate::notify("File saved from phone", &format!("Saved to Downloads\\Phone Bridge as {saved}"));
    if let Some(tx) = pending_file().lock().unwrap().remove(&q.id) {
        let _ = tx.send(Ok(json!({ "saved": saved, "size": written })));
    }
    StatusCode::NO_CONTENT
}

fn clean_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let s: String = base
        .chars()
        .map(|c| if c < ' ' || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .take(180)
        .collect();
    s.trim().trim_end_matches(['.', ' ']).to_string()
}

/// Asks the connected phone for its shared folder list (`GET /api/phone/roots`).
pub async fn api_roots() -> Response {
    if !crate::outbox::has_listener() {
        return (StatusCode::SERVICE_UNAVAILABLE, "Phone is not connected").into_response();
    }
    let id = crate::random_token()[..12].to_string();
    let (tx, rx) = oneshot::channel();
    pending_json().lock().unwrap().insert(id.clone(), tx);
    crate::outbox::push_event(format!("pfs {id}\troots"));
    match tokio::time::timeout(Duration::from_secs(10), rx).await {
        Ok(Ok(Ok(raw))) => ([(axum::http::header::CONTENT_TYPE, "application/json")], raw).into_response(),
        Ok(Ok(Err(e))) => (StatusCode::BAD_GATEWAY, e).into_response(),
        _ => {
            pending_json().lock().unwrap().remove(&id);
            (StatusCode::GATEWAY_TIMEOUT, "Phone did not respond (update the Android app to v1.3.0+)").into_response()
        }
    }
}

#[derive(Deserialize)]
pub struct ListReq {
    pub tree: String,
    #[serde(default)]
    pub doc: String,
}

/// Asks the connected phone to list one folder (`POST /api/phone/list`).
pub async fn api_list(Json(r): Json<ListReq>) -> Response {
    if !crate::outbox::has_listener() {
        return (StatusCode::SERVICE_UNAVAILABLE, "Phone is not connected").into_response();
    }
    let id = crate::random_token()[..12].to_string();
    let (tx, rx) = oneshot::channel();
    pending_json().lock().unwrap().insert(id.clone(), tx);
    let tree = r.tree.replace(['\t', '\r', '\n'], "");
    let doc = r.doc.replace(['\t', '\r', '\n'], "");
    crate::outbox::push_event(format!("pfs {id}\tlist\t{tree}\t{doc}"));
    match tokio::time::timeout(Duration::from_secs(12), rx).await {
        Ok(Ok(Ok(raw))) => ([(axum::http::header::CONTENT_TYPE, "application/json")], raw).into_response(),
        Ok(Ok(Err(e))) => (StatusCode::BAD_GATEWAY, e).into_response(),
        _ => {
            pending_json().lock().unwrap().remove(&id);
            (StatusCode::GATEWAY_TIMEOUT, "Phone did not respond").into_response()
        }
    }
}

#[derive(Deserialize)]
pub struct GetReq {
    pub tree: String,
    pub doc: String,
    pub name: String,
}

/// Asks the connected phone to upload one file into `Downloads\Phone Bridge` (`POST /api/phone/get`).
pub async fn api_get(Json(r): Json<GetReq>) -> Response {
    if !crate::outbox::has_listener() {
        return (StatusCode::SERVICE_UNAVAILABLE, "Phone is not connected").into_response();
    }
    let id = crate::random_token()[..12].to_string();
    let (tx, rx) = oneshot::channel();
    pending_file().lock().unwrap().insert(id.clone(), tx);
    let tree = r.tree.replace(['\t', '\r', '\n'], "");
    let doc = r.doc.replace(['\t', '\r', '\n'], "");
    let name = r.name.replace(['\t', '\r', '\n'], "");
    crate::outbox::push_event(format!("pfs {id}\tget\t{tree}\t{doc}\t{name}"));
    match tokio::time::timeout(Duration::from_secs(120), rx).await {
        Ok(Ok(Ok(v))) => Json(v).into_response(),
        Ok(Ok(Err(e))) => (StatusCode::BAD_GATEWAY, e).into_response(),
        _ => {
            pending_file().lock().unwrap().remove(&id);
            (StatusCode::GATEWAY_TIMEOUT, "Timed out waiting for file from phone").into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn cleans_unsafe_filenames() {
        assert_eq!(super::clean_filename("DCIM/Camera/IMG_1.jpg"), "IMG_1.jpg");
        assert_eq!(super::clean_filename("bad:name?.png "), "bad_name_.png");
    }
}
