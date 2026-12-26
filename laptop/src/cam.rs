//! Phone → PC live camera stream (MJPEG). Uses the existing TLS 1.3 port for upload (`/cam`) and
//! serves a loopback-only MJPEG stream (`/<secret>/cam.mjpeg`) + viewer (`/<secret>/cam`) that works
//! natively in WebView2, Edge, and OBS Browser Source (for Zoom / Meet / Discord / Teams).

use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Mutex, OnceLock,
};

use axum::{
    body::{Body, Bytes},
    http::{header, StatusCode},
    response::{Html, Response},
};
use bytes::{Buf, BytesMut};
use futures_util::StreamExt;
use tokio::sync::watch;

const MAX_FRAME: usize = 6 << 20;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static TORCH: AtomicBool = AtomicBool::new(false);
static FRONT: AtomicBool = AtomicBool::new(false);

fn frames() -> &'static watch::Sender<Bytes> {
    static F: OnceLock<watch::Sender<Bytes>> = OnceLock::new();
    F.get_or_init(|| watch::channel(Bytes::new()).0)
}

fn last_jpeg() -> &'static Mutex<Option<Bytes>> {
    static L: OnceLock<Mutex<Option<Bytes>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(None))
}

struct Guard;
impl Guard {
    fn new() -> Self {
        LIVE.fetch_add(1, Ordering::SeqCst);
        Self
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::SeqCst);
    }
}

pub fn active() -> bool {
    LIVE.load(Ordering::SeqCst) > 0
}

pub fn is_front() -> bool {
    FRONT.load(Ordering::Relaxed)
}

pub fn is_torch() -> bool {
    TORCH.load(Ordering::Relaxed)
}

pub fn set_meta(front: bool, torch: bool) {
    FRONT.store(front, Ordering::Relaxed);
    TORCH.store(torch, Ordering::Relaxed);
}

#[derive(serde::Deserialize)]
pub struct CamQ {
    #[serde(default)]
    pub front: bool,
    #[serde(default)]
    pub torch: bool,
}

/// Phone → PC: length-prefixed JPEG frames (`[u32 be len][jpeg]`).
pub async fn upload(axum::extract::Query(q): axum::extract::Query<CamQ>, body: Body) -> StatusCode {
    set_meta(q.front, q.torch);
    let _g = Guard::new();
    crate::log("phone camera started");
    let mut s = body.into_data_stream();
    let mut buf = BytesMut::new();
    while let Some(Ok(chunk)) = s.next().await {
        buf.extend_from_slice(&chunk);
        while buf.len() >= 4 {
            let n = u32::from_be_bytes(buf[..4].try_into().unwrap()) as usize;
            if n == 0 || n > MAX_FRAME {
                return StatusCode::PAYLOAD_TOO_LARGE;
            }
            if buf.len() < 4 + n {
                break;
            }
            buf.advance(4);
            let jpg = buf.split_to(n).freeze();
            *last_jpeg().lock().unwrap() = Some(jpg.clone());
            frames().send_replace(jpg);
        }
    }
    frames().send_replace(Bytes::new());
    crate::log("phone camera stopped");
    StatusCode::OK
}

/// Loopback multipart MJPEG stream (`/<secret>/cam.mjpeg`) — works in `<img>` and OBS Browser Source.
pub async fn stream() -> Response {
    let rx = frames().subscribe();
    let first = last_jpeg().lock().unwrap().clone();
    let head = futures_util::stream::iter(first.into_iter().map(mjpeg_part));
    let live = futures_util::stream::unfold(rx, |mut rx| async move {
        loop {
            rx.changed().await.ok()?;
            let f = rx.borrow_and_update().clone();
            if f.is_empty() {
                continue;
            }
            return Some((mjpeg_part(f), rx));
        }
    });
    Response::builder()
        .header(header::CONTENT_TYPE, "multipart/x-mixed-replace; boundary=frame")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from_stream(head.chain(live)))
        .unwrap()
}

fn mjpeg_part(f: Bytes) -> Result<Bytes, std::convert::Infallible> {
    let mut part = format!("--frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n", f.len()).into_bytes();
    part.extend_from_slice(&f);
    part.extend_from_slice(b"\r\n");
    Ok(Bytes::from(part))
}

/// Loopback viewer page (`/<secret>/cam`).
pub async fn page() -> Html<&'static str> {
    Html(include_str!("cam.html"))
}

/// Saves the latest camera frame to `Downloads\Phone Bridge\Camera-<ts>.jpg`.
pub fn save_snapshot() -> Result<String, String> {
    let jpg = last_jpeg().lock().unwrap().clone().ok_or_else(|| "No camera frame yet".to_string())?;
    let dir = crate::inbox();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = format!("Camera-{}.jpg", crate::now());
    let target = crate::free_name(&dir, &name);
    std::fs::write(&target, &jpg).map_err(|e| e.to_string())?;
    let shown = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    crate::notify("Camera snapshot saved", &format!(r"Downloads\Phone Bridge\{shown}"));
    Ok(shown)
}

pub fn control(cmd: &str) -> StatusCode {
    match cmd {
        "flip" => {
            FRONT.store(!FRONT.load(Ordering::Relaxed), Ordering::Relaxed);
            crate::outbox::push_event("cam flip".into());
            StatusCode::NO_CONTENT
        }
        "torch" => {
            TORCH.store(!TORCH.load(Ordering::Relaxed), Ordering::Relaxed);
            crate::outbox::push_event("cam torch".into());
            StatusCode::NO_CONTENT
        }
        "start" => {
            crate::outbox::push_event("cam start".into());
            StatusCode::NO_CONTENT
        }
        "stop" => {
            crate::outbox::push_event("cam stop".into());
            StatusCode::NO_CONTENT
        }
        _ => StatusCode::BAD_REQUEST,
    }
}

pub fn obs_url() -> Option<String> {
    std::fs::read_to_string(crate::state_dir().join("local.url"))
        .ok()
        .map(|base| format!("{base}cam.mjpeg"))
}
