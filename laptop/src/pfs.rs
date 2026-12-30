//! Reverse file browsing + safe built-in preview: lets the PC browse, preview, and pull files
//! from folders explicitly shared on the Android phone (Storage Access Framework — zero All Files Access).
//! Executable/script formats (.exe, .bat, .msi, .ps1, .apk, etc.) are strictly blocked from preview & open.

use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::Duration,
};

use axum::{
    body::Body,
    extract::{Path as AxumPath, Query, Request},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::json;
use tokio::{io::AsyncWriteExt, sync::oneshot};
use tower::ServiceExt;

const BLOCKED_EXTS: &[&str] = &[
    // Executables, scripts, installers & system files
    "exe", "msi", "msp", "msix", "msixbundle", "appx", "appxbundle", "bat", "cmd", "com",
    "ps1", "psm1", "vbs", "vbe", "js", "jse", "ws", "wsf", "wsh", "wsc", "sct", "hta",
    "scr", "pif", "reg", "dll", "sys", "jar", "jnlp", "apk", "sh", "shs", "shb", "cpl",
    "lnk", "url", "inf", "msc", "vb", "chm", "scf", "diagcab", "application", "appref-ms",
    "xbap", "settingcontent-ms", "library-ms", "search-ms", "py", "pyw",
    // Disk images & macro/executable Office/Access formats
    "iso", "img", "vhd", "vhdx", "docm", "xlsm", "pptm", "dotm", "xltm", "xlam", "ppam",
    "xll", "wll", "mdb", "mde", "ade", "adp",
    // Active web content (SVG/HTML can carry scripts if opened directly)
    "svg", "html", "htm", "xhtml", "mht", "mhtml",
];

const MAX_PREVIEW_FILES: usize = 40;
const MAX_PREVIEW_BYTES: u64 = 256 * 1024 * 1024;

fn ext_of(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.trim().to_lowercase()).unwrap_or_default()
}

pub fn is_blocked(name: &str) -> bool {
    let e = ext_of(name);
    !e.is_empty() && BLOCKED_EXTS.contains(&e.as_str())
}

pub fn kind_for(name: &str) -> &'static str {
    if is_blocked(name) {
        return "blocked";
    }
    match ext_of(name).as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "svg" | "ico" | "avif" => "image",
        "mp4" | "webm" | "mov" | "m4v" | "mkv" | "ogv" => "video",
        "mp3" | "wav" | "m4a" | "ogg" | "flac" | "aac" | "opus" => "audio",
        "pdf" => "pdf",
        "csv" | "tsv" => "csv",
        "xlsx" => "xlsx",
        "docx" => "docx",
        "xls" | "doc" | "pptx" | "ppt" | "odt" | "ods" | "odp" | "rtf" => "office",
        "txt" | "md" | "json" | "xml" | "log" | "ini" | "yaml" | "yml" | "toml"
        | "py" | "rs" | "kt" | "java" | "c" | "cpp" | "h" | "css" | "html" | "sql" | "csv2" => "text",
        _ => "binary",
    }
}

pub fn mime_for(name: &str) -> &'static str {
    match ext_of(name).as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "avif" => "image/avif",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "ogv" => "video/ogg",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "ogg" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "aac" => "audio/aac",
        "pdf" => "application/pdf",
        "csv" => "text/csv; charset=utf-8",
        "tsv" => "text/tab-separated-values; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "xml" => "application/xml; charset=utf-8",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "txt" | "md" | "log" | "ini" | "yaml" | "yml" | "toml" | "py" | "rs" | "kt"
        | "java" | "c" | "cpp" | "h" | "css" | "html" | "sql" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn preview_dir() -> PathBuf {
    crate::state_dir().join("preview")
}

/// Wipes temporary phone file previews (called at daemon start and quit).
pub fn clear_preview_cache() {
    let _ = fs::remove_dir_all(preview_dir());
    if let Some(m) = preview_files_opt() {
        m.lock().unwrap().clear();
    }
}

fn preview_files_opt() -> Option<&'static Mutex<HashMap<String, (PathBuf, String, u64)>>> {
    PREVIEW_FILES.get()
}
static PREVIEW_FILES: OnceLock<Mutex<HashMap<String, (PathBuf, String, u64)>>> = OnceLock::new();
fn preview_files() -> &'static Mutex<HashMap<String, (PathBuf, String, u64)>> {
    PREVIEW_FILES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn pending_json() -> &'static Mutex<HashMap<String, oneshot::Sender<Result<String, String>>>> {
    static M: OnceLock<Mutex<HashMap<String, oneshot::Sender<Result<String, String>>>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

fn pending_file() -> &'static Mutex<HashMap<String, oneshot::Sender<Result<serde_json::Value, String>>>> {
    static M: OnceLock<Mutex<HashMap<String, oneshot::Sender<Result<serde_json::Value, String>>>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

fn pending_raw() -> &'static Mutex<HashMap<String, oneshot::Sender<Result<(String, PathBuf, u64), String>>>> {
    static M: OnceLock<Mutex<HashMap<String, oneshot::Sender<Result<(String, PathBuf, u64), String>>>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

fn pending_thumb() -> &'static Mutex<HashMap<String, oneshot::Sender<Result<Vec<u8>, String>>>> {
    static M: OnceLock<Mutex<HashMap<String, oneshot::Sender<Result<Vec<u8>, String>>>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Temporary sources waiting to be pulled by the phone during a `pfs put` upload (`GET /pfs/upload?id=`).
/// `(path, mime, delete_after, transfer_id)`
fn upload_sources() -> &'static Mutex<HashMap<String, (PathBuf, String, bool, Option<u64>)>> {
    static M: OnceLock<Mutex<HashMap<String, (PathBuf, String, bool, Option<u64>)>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Phone → PC: downloads a queued PC-to-phone file upload (`GET /pfs/upload?id=`).
pub async fn upload_source(Query(q): Query<IdQ>) -> Result<Response, StatusCode> {
    let (path, mime, del_after, tid) = upload_sources()
        .lock()
        .unwrap()
        .remove(&q.id)
        .ok_or(StatusCode::NOT_FOUND)?;
    let meta = fs::metadata(&path).map_err(|_| StatusCode::NOT_FOUND)?;
    let total = meta.len();
    let file = tokio::fs::File::open(&path).await.map_err(|_| StatusCode::NOT_FOUND)?;
    let reader = tokio_util_stream(file, path, del_after, tid, total);
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::CONTENT_LENGTH, total.to_string()),
        ],
        Body::from_stream(reader),
    )
        .into_response())
}

fn tokio_util_stream(
    file: tokio::fs::File,
    path: PathBuf,
    del_after: bool,
    tid: Option<u64>,
    total: u64,
) -> impl futures_util::Stream<Item = Result<bytes::Bytes, std::io::Error>> {
    futures_util::stream::unfold(
        (file, 0u64, std::time::Instant::now(), path, del_after, tid, total, false),
        |(mut f, mut sent, mut last_tick, p, del, tid, total, done)| async move {
            use tokio::io::AsyncReadExt;
            if done {
                return None;
            }
            let mut buf = vec![0u8; 64 * 1024];
            match f.read(&mut buf).await {
                Ok(0) => {
                    if let Some(id) = tid {
                        crate::transfers::finish(id, sent, true);
                    }
                    if del {
                        let _ = fs::remove_file(&p);
                    }
                    None
                }
                Ok(n) => {
                    buf.truncate(n);
                    sent += n as u64;
                    if let Some(id) = tid {
                        if last_tick.elapsed() >= Duration::from_millis(80) {
                            crate::transfers::progress(id, sent, total);
                            last_tick = std::time::Instant::now();
                        }
                    }
                    Some((Ok(bytes::Bytes::from(buf)), (f, sent, last_tick, p, del, tid, total, false)))
                }
                Err(e) => {
                    if let Some(id) = tid {
                        crate::transfers::finish(id, sent, false);
                    }
                    if del {
                        let _ = fs::remove_file(&p);
                    }
                    Some((Err(e), (f, sent, last_tick, p, del, tid, total, true)))
                }
            }
        },
    )
}

fn thumb_cache_dir() -> PathBuf {
    preview_dir().join("thumbs")
}

fn thumb_key(tree: &str, doc: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(tree.as_bytes());
    h.update(b"\t");
    h.update(doc.as_bytes());
    h.finalize().iter().take(12).map(|b| format!("{b:02x}")).collect()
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
    let msg: String = body.chars().take(200).collect();
    if let Some((path, _, del, tid)) = upload_sources().lock().unwrap().remove(&q.id) {
        if let Some(id) = tid {
            crate::transfers::finish(id, 0, false);
        }
        if del {
            let _ = fs::remove_file(&path);
        }
    }
    if let Some(tx) = pending_json().lock().unwrap().remove(&q.id) {
        let _ = tx.send(Err(msg.clone()));
    }
    if let Some(tx) = pending_file().lock().unwrap().remove(&q.id) {
        let _ = tx.send(Err(msg.clone()));
    }
    if let Some(tx) = pending_raw().lock().unwrap().remove(&q.id) {
        let _ = tx.send(Err(msg.clone()));
    }
    if let Some(tx) = pending_thumb().lock().unwrap().remove(&q.id) {
        let _ = tx.send(Err(msg));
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
    let expected = expected_size(&q.id);
    let tid = crate::transfers::start("down", &clean, expected, &phone, "active");
    let dir = crate::inbox();
    if fs::create_dir_all(&dir).is_err() {
        crate::transfers::finish(tid, 0, false);
        if let Some(tx) = pending_file().lock().unwrap().remove(&q.id) {
            let _ = tx.send(Err("Could not create Downloads\\Phone Bridge".into()));
        }
        return StatusCode::INTERNAL_SERVER_ERROR;
    }
    let part = dir.join(format!(".incoming-{}.part", &crate::random_token()[..10]));
    let written = match stream_to_file(&part, body, Some((tid, expected))).await {
        Ok(n) => n,
        Err(e) => {
            let _ = fs::remove_file(&part);
            crate::transfers::finish(tid, 0, false);
            if let Some(tx) = pending_file().lock().unwrap().remove(&q.id) {
                let _ = tx.send(Err(e));
            }
            return StatusCode::BAD_REQUEST;
        }
    };
    let target = crate::free_name(&dir, &clean);
    if fs::rename(&part, &target).is_err() {
        let _ = fs::remove_file(&part);
        crate::transfers::finish(tid, written, false);
        return StatusCode::INTERNAL_SERVER_ERROR;
    }
    crate::transfers::finish(tid, written, true);
    crate::transfers::set_path(tid, target.clone());
    let saved = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    crate::log("pulled a file from the phone");
    crate::notify("File saved from phone", &format!("Saved to Downloads\\Phone Bridge as {saved}"));
    if let Some(tx) = pending_file().lock().unwrap().remove(&q.id) {
        let _ = tx.send(Ok(json!({ "saved": saved, "size": written })));
    }
    StatusCode::NO_CONTENT
}

fn expected_sizes() -> &'static Mutex<HashMap<String, u64>> {
    static M: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

fn expected_size(id: &str) -> u64 {
    expected_sizes().lock().unwrap().remove(id).unwrap_or(0)
}

fn evict_preview_cache() {
    let mut map = preview_files().lock().unwrap();
    let mut total: u64 = map.values().map(|(_, _, sz)| *sz).sum();
    if map.len() <= MAX_PREVIEW_FILES && total <= MAX_PREVIEW_BYTES {
        return;
    }
    let keys: Vec<String> = map.keys().cloned().collect();
    for k in keys {
        if map.len() <= MAX_PREVIEW_FILES && total <= MAX_PREVIEW_BYTES {
            break;
        }
        if let Some((path, _, sz)) = map.remove(&k) {
            total = total.saturating_sub(sz);
            let _ = fs::remove_file(path);
        }
    }
}

/// Phone → PC: streams a requested file into the temporary preview cache (no Downloads clutter, no toast).
pub async fn raw_reply(Extension(who): Extension<crate::Caller>, Query(q): Query<FileQ>, body: Body) -> StatusCode {
    let clean = clean_filename(&q.name);
    if !crate::valid_name(&clean) || is_blocked(&clean) {
        expected_sizes().lock().unwrap().remove(&q.id);
        if let Some(tx) = pending_raw().lock().unwrap().remove(&q.id) {
            let _ = tx.send(Err("Blocked for safety".into()));
        }
        return StatusCode::FORBIDDEN;
    }
    let dir = preview_dir();
    if fs::create_dir_all(&dir).is_err() {
        expected_sizes().lock().unwrap().remove(&q.id);
        return StatusCode::INTERNAL_SERVER_ERROR;
    }
    let phone = crate::device_display_name(&who.0);
    let expected = expected_size(&q.id);
    let tid = crate::transfers::start_ex("down", &clean, expected, &phone, "active", true);
    let token = crate::random_token()[..16].to_string();
    let path = dir.join(format!("{token}-{clean}"));
    let written = match stream_to_file(&path, body, Some((tid, expected))).await {
        Ok(n) => n,
        Err(e) => {
            let _ = fs::remove_file(&path);
            crate::transfers::finish(tid, 0, false);
            if let Some(tx) = pending_raw().lock().unwrap().remove(&q.id) {
                let _ = tx.send(Err(e));
            }
            return StatusCode::BAD_REQUEST;
        }
    };
    crate::transfers::finish(tid, written, true);
    preview_files().lock().unwrap().insert(token.clone(), (path.clone(), clean, written));
    evict_preview_cache();
    if let Some(tx) = pending_raw().lock().unwrap().remove(&q.id) {
        let _ = tx.send(Ok((token, path, written)));
    }
    StatusCode::NO_CONTENT
}

async fn stream_to_file(path: &PathBuf, body: Body, track: Option<(u64, u64)>) -> Result<u64, String> {
    let f = tokio::fs::File::create(path).await.map_err(|_| "Could not write temp file".to_string())?;
    let mut w = tokio::io::BufWriter::with_capacity(256 * 1024, f);
    let mut s = body.into_data_stream();
    let mut written: u64 = 0;
    let mut last_tick = std::time::Instant::now();
    while let Some(chunk) = s.next().await {
        match chunk {
            Ok(b) => {
                written = written.saturating_add(b.len() as u64);
                if written > crate::MAX_UPLOAD_BYTES {
                    return Err("File exceeds 10 GiB safety limit".into());
                }
                if w.write_all(&b).await.is_err() {
                    return Err("Transfer interrupted".into());
                }
                if let Some((tid, total)) = track {
                    if last_tick.elapsed() >= Duration::from_millis(80) {
                        crate::transfers::progress(tid, written, total);
                        last_tick = std::time::Instant::now();
                    }
                }
            }
            _ => return Err("Transfer interrupted".into()),
        }
    }
    if let Some((tid, total)) = track {
        crate::transfers::progress(tid, written, total);
    }
    w.flush().await.map_err(|_| "Flush failed".to_string())?;
    Ok(written)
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

/// Asks the connected phone for its shared folder list (reusable by panel API and Explorer sync).
pub async fn request_roots() -> Result<String, String> {
    if !crate::outbox::has_listener() {
        return Err("Phone is not connected".into());
    }
    let id = crate::random_token()[..12].to_string();
    let (tx, rx) = oneshot::channel();
    pending_json().lock().unwrap().insert(id.clone(), tx);
    crate::outbox::push_event(format!("pfs {id}\troots"));
    match tokio::time::timeout(Duration::from_secs(10), rx).await {
        Ok(Ok(Ok(raw))) => Ok(raw),
        Ok(Ok(Err(e))) => Err(e),
        _ => {
            pending_json().lock().unwrap().remove(&id);
            Err("Phone did not respond (update the Android app to v1.6.0+)".into())
        }
    }
}

/// Asks the connected phone for its shared folder list (`GET /api/phone/roots`).
pub async fn api_roots() -> Response {
    match request_roots().await {
        Ok(raw) => ([(header::CONTENT_TYPE, "application/json")], raw).into_response(),
        Err(e) if e == "Phone is not connected" => (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
        Err(e) => (StatusCode::GATEWAY_TIMEOUT, e).into_response(),
    }
}

#[derive(Deserialize)]
pub struct ListReq {
    pub tree: String,
    #[serde(default)]
    pub doc: String,
}

/// Asks the connected phone to list one folder (reusable by panel API and Explorer sync).
pub async fn request_list(tree: &str, doc: &str) -> Result<String, String> {
    if !crate::outbox::has_listener() {
        return Err("Phone is not connected".into());
    }
    let id = crate::random_token()[..12].to_string();
    let (tx, rx) = oneshot::channel();
    pending_json().lock().unwrap().insert(id.clone(), tx);
    let tree = tree.replace(['\t', '\r', '\n'], "");
    let doc = doc.replace(['\t', '\r', '\n'], "");
    crate::outbox::push_event(format!("pfs {id}\tlist\t{tree}\t{doc}"));
    match tokio::time::timeout(Duration::from_secs(12), rx).await {
        Ok(Ok(Ok(raw))) => Ok(raw),
        Ok(Ok(Err(e))) => Err(e),
        _ => {
            pending_json().lock().unwrap().remove(&id);
            Err("Phone did not respond".into())
        }
    }
}

/// Asks the connected phone to list one folder (`POST /api/phone/list`).
pub async fn api_list(Json(r): Json<ListReq>) -> Response {
    match request_list(&r.tree, &r.doc).await {
        Ok(raw) => ([(header::CONTENT_TYPE, "application/json")], raw).into_response(),
        Err(e) if e == "Phone is not connected" => (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, e).into_response(),
    }
}

/// Pulls a file from the phone into the temp preview cache (reused by Explorer hydration).
pub async fn request_fetch_temp(tree: &str, doc: &str, name: &str, size: u64) -> Result<(String, PathBuf, u64), String> {
    if is_blocked(name) {
        return Err("Blocked executable format".into());
    }
    if !crate::outbox::has_listener() {
        return Err("Phone is not connected".into());
    }
    let id = crate::random_token()[..12].to_string();
    let (tx, rx) = oneshot::channel();
    if size > 0 {
        expected_sizes().lock().unwrap().insert(id.clone(), size);
    }
    pending_raw().lock().unwrap().insert(id.clone(), tx);
    let tree = tree.replace(['\t', '\r', '\n'], "");
    let doc = doc.replace(['\t', '\r', '\n'], "");
    let name = name.replace(['\t', '\r', '\n'], "");
    crate::outbox::push_event(format!("pfs {id}\traw\t{tree}\t{doc}\t{name}"));
    match tokio::time::timeout(Duration::from_secs(300), rx).await {
        Ok(Ok(res)) => res,
        _ => {
            pending_raw().lock().unwrap().remove(&id);
            expected_sizes().lock().unwrap().remove(&id);
            Err("Timed out fetching file from phone".into())
        }
    }
}

/// Sends a local file into an Editor-enabled phone folder (reused by panel upload & Explorer writeback).
pub async fn request_put_path(
    tree: &str,
    parent_doc: &str,
    name: &str,
    path: PathBuf,
    overwrite: bool,
    delete_after: bool,
) -> Result<String, String> {
    if !crate::outbox::has_listener() {
        if delete_after {
            let _ = fs::remove_file(&path);
        }
        return Err("Phone is not connected".into());
    }
    let clean = clean_filename(name);
    if !crate::valid_name(&clean) {
        if delete_after {
            let _ = fs::remove_file(&path);
        }
        return Err("Invalid filename".into());
    }
    let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let tid = crate::transfers::start("up", &clean, size, "Phone", "active");
    let id = crate::random_token()[..12].to_string();
    let (tx, rx) = oneshot::channel();
    let mime = mime_for(&clean).to_string();
    upload_sources().lock().unwrap().insert(id.clone(), (path.clone(), mime, delete_after, Some(tid)));
    pending_json().lock().unwrap().insert(id.clone(), tx);
    let tree = tree.replace(['\t', '\r', '\n'], "");
    let parent_doc = parent_doc.replace(['\t', '\r', '\n'], "");
    let name_clean = clean.replace(['\t', '\r', '\n'], "");
    let ov = if overwrite { "1" } else { "0" };
    crate::outbox::push_event(format!("pfs {id}\tput\t{tree}\t{parent_doc}\t{name_clean}\t{ov}"));
    let res = match tokio::time::timeout(Duration::from_secs(300), rx).await {
        Ok(Ok(Ok(raw))) => Ok(raw),
        Ok(Ok(Err(e))) => Err(e),
        _ => {
            pending_json().lock().unwrap().remove(&id);
            Err("Timed out uploading file to phone".into())
        }
    };
    if let Some((p, _, del, t)) = upload_sources().lock().unwrap().remove(&id) {
        if let Some(tid_left) = t {
            crate::transfers::finish(tid_left, 0, false);
        }
        if del {
            let _ = fs::remove_file(p);
        }
    }
    if res.is_ok() {
        crate::transfers::finish(tid, size, true);
        if !delete_after {
            crate::transfers::set_path(tid, path);
        }
    } else {
        crate::transfers::finish(tid, 0, false);
    }
    res
}

pub async fn request_mkdir(tree: &str, parent_doc: &str, name: &str) -> Result<String, String> {
    if !crate::outbox::has_listener() {
        return Err("Phone is not connected".into());
    }
    let clean = clean_filename(name);
    if !crate::valid_name(&clean) {
        return Err("Invalid folder name".into());
    }
    let id = crate::random_token()[..12].to_string();
    let (tx, rx) = oneshot::channel();
    pending_json().lock().unwrap().insert(id.clone(), tx);
    crate::outbox::push_event(format!(
        "pfs {id}\tmkdir\t{}\t{}\t{}",
        tree.replace(['\t', '\r', '\n'], ""),
        parent_doc.replace(['\t', '\r', '\n'], ""),
        clean.replace(['\t', '\r', '\n'], "")
    ));
    match tokio::time::timeout(Duration::from_secs(12), rx).await {
        Ok(Ok(res)) => res,
        _ => {
            pending_json().lock().unwrap().remove(&id);
            Err("Phone did not respond".into())
        }
    }
}

pub async fn request_rename(tree: &str, doc: &str, new_name: &str) -> Result<String, String> {
    if !crate::outbox::has_listener() {
        return Err("Phone is not connected".into());
    }
    let clean = clean_filename(new_name);
    if !crate::valid_name(&clean) {
        return Err("Invalid name".into());
    }
    let id = crate::random_token()[..12].to_string();
    let (tx, rx) = oneshot::channel();
    pending_json().lock().unwrap().insert(id.clone(), tx);
    crate::outbox::push_event(format!(
        "pfs {id}\trename\t{}\t{}\t{}",
        tree.replace(['\t', '\r', '\n'], ""),
        doc.replace(['\t', '\r', '\n'], ""),
        clean.replace(['\t', '\r', '\n'], "")
    ));
    match tokio::time::timeout(Duration::from_secs(12), rx).await {
        Ok(Ok(res)) => res,
        _ => {
            pending_json().lock().unwrap().remove(&id);
            Err("Phone did not respond".into())
        }
    }
}

pub async fn request_delete(tree: &str, doc: &str) -> Result<String, String> {
    if !crate::outbox::has_listener() {
        return Err("Phone is not connected".into());
    }
    let id = crate::random_token()[..12].to_string();
    let (tx, rx) = oneshot::channel();
    pending_json().lock().unwrap().insert(id.clone(), tx);
    crate::outbox::push_event(format!(
        "pfs {id}\tdelete\t{}\t{}",
        tree.replace(['\t', '\r', '\n'], ""),
        doc.replace(['\t', '\r', '\n'], "")
    ));
    match tokio::time::timeout(Duration::from_secs(20), rx).await {
        Ok(Ok(res)) => res,
        _ => {
            pending_json().lock().unwrap().remove(&id);
            Err("Phone did not respond".into())
        }
    }
}

#[derive(Deserialize)]
pub struct PutQ {
    pub tree: String,
    #[serde(default)]
    pub doc: String,
    pub name: String,
    #[serde(default)]
    pub overwrite: String,
}

/// Uploads a file from the PC panel straight into an Editor-enabled phone folder (`POST /api/phone/put`).
pub async fn api_put(Query(q): Query<PutQ>, body: Body) -> Response {
    let clean = clean_filename(&q.name);
    if !crate::valid_name(&clean) {
        return (StatusCode::BAD_REQUEST, "Invalid filename").into_response();
    }
    let dir = preview_dir().join("up");
    if fs::create_dir_all(&dir).is_err() {
        return (StatusCode::INTERNAL_SERVER_ERROR, "Could not create temp folder").into_response();
    }
    let tmp = dir.join(format!("{}-{clean}", &crate::random_token()[..10]));
    if let Err(e) = stream_to_file(&tmp, body, None).await {
        let _ = fs::remove_file(&tmp);
        return (StatusCode::BAD_REQUEST, e).into_response();
    }
    match request_put_path(&q.tree, &q.doc, &clean, tmp, q.overwrite == "1", true).await {
        Ok(raw) => ([(header::CONTENT_TYPE, "application/json")], raw).into_response(),
        Err(e) if e.contains("Read-only") || e.contains("Viewer") => (StatusCode::FORBIDDEN, e).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, e).into_response(),
    }
}

#[derive(Deserialize)]
pub struct MutNameReq {
    pub tree: String,
    #[serde(default)]
    pub doc: String,
    pub name: String,
}

pub async fn api_mkdir(Json(r): Json<MutNameReq>) -> Response {
    match request_mkdir(&r.tree, &r.doc, &r.name).await {
        Ok(raw) => ([(header::CONTENT_TYPE, "application/json")], raw).into_response(),
        Err(e) if e.contains("Read-only") || e.contains("Viewer") => (StatusCode::FORBIDDEN, e).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, e).into_response(),
    }
}

pub async fn api_rename(Json(r): Json<MutNameReq>) -> Response {
    match request_rename(&r.tree, &r.doc, &r.name).await {
        Ok(raw) => ([(header::CONTENT_TYPE, "application/json")], raw).into_response(),
        Err(e) if e.contains("Read-only") || e.contains("Viewer") => (StatusCode::FORBIDDEN, e).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, e).into_response(),
    }
}

#[derive(Deserialize)]
pub struct DelReq {
    pub tree: String,
    pub doc: String,
}

pub async fn api_delete(Json(r): Json<DelReq>) -> Response {
    match request_delete(&r.tree, &r.doc).await {
        Ok(raw) => ([(header::CONTENT_TYPE, "application/json")], raw).into_response(),
        Err(e) if e.contains("Read-only") || e.contains("Viewer") => (StatusCode::FORBIDDEN, e).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, e).into_response(),
    }
}

#[derive(Deserialize)]
pub struct GetReq {
    pub tree: String,
    pub doc: String,
    pub name: String,
    #[serde(default)]
    pub size: u64,
}

/// Asks the connected phone to save one file into `Downloads\Phone Bridge` (`POST /api/phone/get`).
pub async fn api_get(Json(r): Json<GetReq>) -> Response {
    if !crate::outbox::has_listener() {
        return (StatusCode::SERVICE_UNAVAILABLE, "Phone is not connected").into_response();
    }
    let id = crate::random_token()[..12].to_string();
    let (tx, rx) = oneshot::channel();
    if r.size > 0 {
        expected_sizes().lock().unwrap().insert(id.clone(), r.size);
    }
    pending_file().lock().unwrap().insert(id.clone(), tx);
    let tree = r.tree.replace(['\t', '\r', '\n'], "");
    let doc = r.doc.replace(['\t', '\r', '\n'], "");
    let name = r.name.replace(['\t', '\r', '\n'], "");
    crate::outbox::push_event(format!("pfs {id}\tget\t{tree}\t{doc}\t{name}"));
    match tokio::time::timeout(Duration::from_secs(300), rx).await {
        Ok(Ok(Ok(v))) => Json(v).into_response(),
        Ok(Ok(Err(e))) => (StatusCode::BAD_GATEWAY, e).into_response(),
        _ => {
            pending_file().lock().unwrap().remove(&id);
            expected_sizes().lock().unwrap().remove(&id);
            (StatusCode::GATEWAY_TIMEOUT, "Timed out waiting for file from phone").into_response()
        }
    }
}

/// Phone → PC: lightweight JPEG thumbnail for a phone photo or video (`POST /pfs/thumb?id=`).
pub async fn thumb_reply(Query(q): Query<IdQ>, body: axum::body::Bytes) -> StatusCode {
    if let Some(tx) = pending_thumb().lock().unwrap().remove(&q.id) {
        let _ = tx.send(Ok(body.to_vec()));
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}

#[derive(Deserialize)]
pub struct ThumbQ {
    pub tree: String,
    pub doc: String,
    pub name: String,
}

/// Returns a cached 320px JPEG thumbnail for a phone photo or video, asking the phone if uncached.
pub async fn api_thumb(Query(q): Query<ThumbQ>) -> Response {
    let k = kind_for(&q.name);
    if k != "image" && k != "video" {
        return StatusCode::NO_CONTENT.into_response();
    }
    let key = thumb_key(&q.tree, &q.doc);
    let cache_path = thumb_cache_dir().join(format!("{key}.jpg"));
    if let Ok(bytes) = fs::read(&cache_path) {
        if !bytes.is_empty() {
            return (
                [
                    (header::CONTENT_TYPE, "image/jpeg"),
                    (header::CACHE_CONTROL, "public, max-age=3600"),
                ],
                bytes,
            )
                .into_response();
        }
    }
    if !crate::outbox::has_listener() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let Ok(_slot) = SLOTS.acquire().await else { return StatusCode::SERVICE_UNAVAILABLE.into_response() };
    let id = crate::random_token()[..12].to_string();
    let (tx, rx) = oneshot::channel();
    pending_thumb().lock().unwrap().insert(id.clone(), tx);
    let tree = q.tree.replace(['\t', '\r', '\n'], "");
    let doc = q.doc.replace(['\t', '\r', '\n'], "");
    let name = q.name.replace(['\t', '\r', '\n'], "");
    crate::outbox::push_event(format!("pfs {id}\tthumb\t{tree}\t{doc}\t{name}"));
    match tokio::time::timeout(Duration::from_secs(12), rx).await {
        Ok(Ok(Ok(bytes))) if !bytes.is_empty() => {
            let _ = fs::create_dir_all(thumb_cache_dir());
            let _ = fs::write(&cache_path, &bytes);
            ([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "public, max-age=3600")], bytes).into_response()
        }
        _ => {
            pending_thumb().lock().unwrap().remove(&id);
            StatusCode::NOT_FOUND.into_response()
        }
    }
}

/// Fetches a file into the temporary preview cache (`POST /api/phone/preview`).
/// Strictly refuses executable/script formats for safety.
pub async fn api_preview(Json(r): Json<GetReq>) -> Response {
    if is_blocked(&r.name) {
        return Json(json!({
            "blocked": true,
            "kind": "blocked",
            "name": r.name,
            "reason": "Executable and script files (.exe, .msi, .bat, .ps1, .apk, etc.) cannot be previewed or opened for safety."
        }))
        .into_response();
    }
    if !crate::outbox::has_listener() {
        return (StatusCode::SERVICE_UNAVAILABLE, "Phone is not connected").into_response();
    }
    let id = crate::random_token()[..12].to_string();
    let (tx, rx) = oneshot::channel();
    if r.size > 0 {
        expected_sizes().lock().unwrap().insert(id.clone(), r.size);
    }
    pending_raw().lock().unwrap().insert(id.clone(), tx);
    let tree = r.tree.replace(['\t', '\r', '\n'], "");
    let doc = r.doc.replace(['\t', '\r', '\n'], "");
    let name = r.name.replace(['\t', '\r', '\n'], "");
    crate::outbox::push_event(format!("pfs {id}\traw\t{tree}\t{doc}\t{name}"));
    match tokio::time::timeout(Duration::from_secs(300), rx).await {
        Ok(Ok(Ok((token, _path, size)))) => Json(json!({
            "blocked": false,
            "token": token,
            "name": r.name,
            "size": size,
            "kind": kind_for(&r.name),
            "mime": mime_for(&r.name),
            "url": format!("api/phone/preview-file/{token}"),
        }))
        .into_response(),
        Ok(Ok(Err(e))) => (StatusCode::BAD_GATEWAY, e).into_response(),
        _ => {
            pending_raw().lock().unwrap().remove(&id);
            expected_sizes().lock().unwrap().remove(&id);
            (StatusCode::GATEWAY_TIMEOUT, "Timed out loading preview (update Android app to v1.4.0+)").into_response()
        }
    }
}

/// Serves a cached preview file with Range support (for video/audio seeking and native PDF viewing).
pub async fn api_preview_file(AxumPath(token): AxumPath<String>, req: Request) -> Result<Response, StatusCode> {
    let (path, name, _size) = preview_files()
        .lock()
        .unwrap()
        .get(&token)
        .cloned()
        .ok_or(StatusCode::NOT_FOUND)?;
    if is_blocked(&name) || !path.is_file() {
        return Err(StatusCode::FORBIDDEN);
    }
    let mime = mime_for(&name);
    let mut res = tower_http::services::ServeFile::new(path)
        .oneshot(req)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    res.headers_mut().insert(header::CONTENT_TYPE, header::HeaderValue::from_static(mime));
    res.headers_mut().insert("X-Content-Type-Options", header::HeaderValue::from_static("nosniff"));
    res.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    if mime != "application/pdf" {
        res.headers_mut().insert(
            header::CONTENT_SECURITY_POLICY,
            header::HeaderValue::from_static("sandbox; default-src 'none'"),
        );
    }
    Ok(res.map(Body::new).into_response())
}

#[derive(Deserialize)]
pub struct TokenReq {
    pub token: String,
}

/// Opens a cached non-executable file (e.g. .docx, .xlsx, .pptx, .pdf) with Windows' default app.
pub async fn api_open_cached(Json(r): Json<TokenReq>) -> Response {
    let Some((path, name, _)) = preview_files().lock().unwrap().get(&r.token).cloned() else {
        return (StatusCode::NOT_FOUND, "Preview expired; click the file again.").into_response();
    };
    if is_blocked(&name) {
        return (StatusCode::FORBIDDEN, "Executable files are blocked from opening for safety.").into_response();
    }
    if !path.is_file() {
        return (StatusCode::NOT_FOUND, "Preview file missing.").into_response();
    }
    match std::process::Command::new("explorer.exe").arg(&path).spawn() {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "Could not open file.").into_response(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn cleans_unsafe_filenames() {
        assert_eq!(super::clean_filename("DCIM/Camera/IMG_1.jpg"), "IMG_1.jpg");
        assert_eq!(super::clean_filename("bad:name?.png "), "bad_name_.png");
    }

    #[test]
    fn blocks_executables_and_classifies_media() {
        for bad in ["setup.exe", "INSTALL.MSI", "run.bat", "script.ps1", "app.apk", "bad.js"] {
            assert!(super::is_blocked(bad), "should block {bad}");
            assert_eq!(super::kind_for(bad), "blocked");
        }
        assert_eq!(super::kind_for("photo.JPG"), "image");
        assert_eq!(super::kind_for("clip.mp4"), "video");
        assert_eq!(super::kind_for("report.pdf"), "pdf");
        assert_eq!(super::kind_for("sheet.xlsx"), "xlsx");
        assert_eq!(super::kind_for("notes.docx"), "docx");
        assert_eq!(super::kind_for("data.csv"), "csv");
        assert_eq!(super::kind_for("readme.md"), "text");
    }
}
