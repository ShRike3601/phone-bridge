//! Phone → laptop screen share. The phone POSTs a stream of length-prefixed frames over the
//! authenticated TLS port; the laptop shows them in a browser page served on 127.0.0.1 only, so
//! nothing else on the network can watch.
//!
//! Two formats: H.264 (`/screen264`, decoded by the browser's WebCodecs) and JPEG frames
//! (`/screen`, fallback for phones without a video encoder).

use std::sync::{
    atomic::{AtomicU64, AtomicUsize, Ordering},
    Mutex, OnceLock,
};

use axum::{
    body::{Body, Bytes},
    http::{header, StatusCode},
    response::{Html, Response},
    routing::{get, post},
    Router,
};
use bytes::{Buf, BytesMut};
use futures_util::StreamExt;
use tokio::sync::{broadcast, watch};

pub const VIEWER_PORT: u16 = 47322;
const MAX_FRAME: usize = 8 << 20;

fn frames() -> &'static watch::Sender<Bytes> {
    static F: OnceLock<watch::Sender<Bytes>> = OnceLock::new();
    F.get_or_init(|| watch::channel(Bytes::new()).0)
}

/// What a viewer that opens mid-share needs: codec config, then the last key frame and the frames
/// after it. A still phone screen sends no new frames, so without this the page would stay blank.
#[derive(Default)]
struct Catchup {
    config: Option<Bytes>,
    gop: Vec<Bytes>,
}
const MAX_GOP: usize = 300;

fn video() -> &'static (broadcast::Sender<Bytes>, Mutex<Catchup>) {
    static V: OnceLock<(broadcast::Sender<Bytes>, Mutex<Catchup>)> = OnceLock::new();
    V.get_or_init(|| (broadcast::channel(256).0, Mutex::new(Catchup::default())))
}

impl Catchup {
    fn add(&mut self, p: &Bytes) {
        match p.first() {
            Some(0) => *self = Catchup { config: Some(p.clone()), gop: Vec::new() },
            Some(1) => self.gop = vec![p.clone()],
            _ if !self.gop.is_empty() && self.gop.len() < MAX_GOP => self.gop.push(p.clone()),
            _ => {}
        }
    }
    fn snapshot(&self) -> Vec<Bytes> {
        self.config.iter().chain(&self.gop).cloned().collect()
    }
}

fn started(view: &str) {
    crate::log("screen share started");
    crate::notify("Phone is sharing its screen", "Shown in your browser. Stop it from the phone notification.");
    let url = format!("http://127.0.0.1:{VIEWER_PORT}/{}/{view}", secret());
    // Kept beside the keys (same user-only folder) so `phone-bridge view` can reopen a closed tab.
    let _ = std::fs::write(crate::state_dir().join("viewer.url"), &url);
    crate::open_window(&url);
}

/// Reads `[u32 big-endian length][payload]` repeatedly until the phone stops, handing each payload on.
async fn read_frames(body: Body, mut each: impl FnMut(Bytes)) -> StatusCode {
    let _live = Live::new();
    let mut s = body.into_data_stream();
    let mut buf = BytesMut::new();
    while let Some(Ok(chunk)) = s.next().await {
        buf.extend_from_slice(&chunk);
        while let Some(n) = next_len(&buf) {
            if n > MAX_FRAME {
                return StatusCode::PAYLOAD_TOO_LARGE;
            }
            if buf.len() < 4 + n {
                break;
            }
            buf.advance(4);
            each(buf.split_to(n).freeze());
        }
    }
    StatusCode::OK
}

/// JPEG frames.
pub async fn upload(axum::Extension(who): axum::Extension<crate::Caller>, body: Body) -> StatusCode {
    *sharer().lock().unwrap() = Some(who.0);
    started("view");
    let status = read_frames(body, |f| {
        frames().send_replace(f);
    })
    .await;
    frames().send_replace(Bytes::new()); // tells viewers the share ended
    crate::log("screen share stopped");
    status
}

/// H.264 packets: `[type: 0 config, 1 key, 2 delta][u64 time µs][Annex-B data]`; viewers also get
/// `3` (no data) once the phone has really stopped, and close their window.
pub async fn upload264(axum::Extension(who): axum::Extension<crate::Caller>, body: Body) -> StatusCode {
    *sharer().lock().unwrap() = Some(who.0);
    let (tx, catchup) = video();
    let share = SHARES.fetch_add(1, Ordering::SeqCst) + 1;
    // A share that comes back within seconds is the phone switching links: the open window just
    // continues. Anything else gets a window (an old viewer may linger after its window closed).
    let resumed = last_end().lock().unwrap().is_some_and(|t| t.elapsed() < RESUME_WINDOW) && tx.receiver_count() > 0;
    if resumed {
        crate::log("screen share resumed");
    } else {
        started("view264");
    }
    // Numbers only, for the log: frame rate and bitrate (a still screen sends no frames, so peak matters).
    let (t0, mut sec, mut in_sec, mut peak, mut frames, mut bytes) = (std::time::Instant::now(), 0u64, 0u32, 0u32, 0u64, 0u64);
    let status = read_frames(body, |p| {
        if p.first().is_some_and(|&t| t != 0) {
            let s = t0.elapsed().as_secs();
            if s != sec { (sec, in_sec) = (s, 0) }
            in_sec += 1;
            peak = peak.max(in_sec);
            frames += 1;
        }
        bytes += p.len() as u64;
        let mut c = catchup.lock().unwrap(); // held while sending, so a new viewer never misses or repeats a packet
        c.add(&p);
        let _ = tx.send(p); // no viewer yet is fine
    })
    .await;
    *last_end().lock().unwrap() = Some(std::time::Instant::now());
    let secs = t0.elapsed().as_secs_f64().max(0.001);
    crate::log(&format!(
        "screen share stopped: {frames} frames in {secs:.0} s, avg {:.0} fps, peak {peak} fps, {:.1} Mbit/s",
        frames as f64 / secs,
        bytes as f64 * 8.0 / secs / 1e6
    ));
    // No share back within the resume window: the phone really stopped. Tell open windows to close.
    tokio::spawn(async move {
        tokio::time::sleep(RESUME_WINDOW).await;
        let mut c = catchup.lock().unwrap(); // a new share adds frames under this lock, so no race with it
        if SHARES.load(Ordering::SeqCst) == share {
            *c = Catchup::default();
            let _ = tx.send(Bytes::from_static(&[3, 0, 0, 0, 0, 0, 0, 0, 0]));
        }
    });
    status
}

/// Phone screens being received right now (tray: "Show phone screen").
static LIVE: AtomicUsize = AtomicUsize::new(0);
struct Live;
impl Live {
    fn new() -> Live {
        LIVE.fetch_add(1, Ordering::SeqCst);
        Live
    }
}
impl Drop for Live {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::SeqCst); // also when the phone's connection drops mid-share
    }
}
pub fn sharing() -> bool {
    LIVE.load(Ordering::SeqCst) > 0
}

/// Counts H.264 shares, so a stop can tell whether another share started since.
static SHARES: AtomicU64 = AtomicU64::new(0);

/// Laptop → phone control: lines like `tap 0.5 0.25` from the viewer window, relayed to the phone,
/// which holds `GET /input` open while it shares. See `_shared/protocol.md` for the line format.
fn input() -> &'static broadcast::Sender<String> {
    static I: OnceLock<broadcast::Sender<String>> = OnceLock::new();
    I.get_or_init(|| broadcast::channel(256).0)
}

/// Viewer → here. Only the page under the secret URL can post.
async fn control(body: String) -> StatusCode {
    for l in body.lines().filter(|l| !l.is_empty()) {
        let _ = input().send(l.to_string()); // no phone listening: dropped, like a click on a frozen picture
    }
    StatusCode::NO_CONTENT
}

#[derive(serde::Deserialize)]
struct ShotQ {
    name: String,
}

/// Viewer's screenshot button: a PNG of the frame on screen, saved like a file from the phone.
async fn shot(axum::extract::Query(q): axum::extract::Query<ShotQ>, body: Bytes) -> StatusCode {
    if !crate::valid_name(&q.name) || !q.name.ends_with(".png") || !body.starts_with(b"\x89PNG\r\n\x1a\n") {
        return StatusCode::BAD_REQUEST;
    }
    let dir = crate::inbox();
    let target = crate::free_name(&dir, &q.name);
    if std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&target, &body)).is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR;
    }
    let shown = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    crate::notify("Screenshot saved", &format!(r"Downloads\Phone Bridge\{shown}"));
    StatusCode::NO_CONTENT
}

/// The phone whose screen is shown (token hash): only it gets the viewer's clicks and typing.
fn sharer() -> &'static Mutex<Option<String>> {
    static S: Mutex<Option<String>> = Mutex::new(None);
    &S
}

/// Phone → here (authenticated): the control lines, one per line, for as long as it stays connected.
pub async fn input_stream(axum::Extension(who): axum::Extension<crate::Caller>) -> Response {
    let rx = input().subscribe();
    let s = futures_util::stream::unfold((rx, who.0), |(mut rx, who)| async move {
        loop {
            match rx.recv().await {
                Ok(_) if sharer().lock().unwrap().as_deref() != Some(&who) => continue, // typed text is for the sharing phone only
                Ok(l) => return Some((Ok::<_, std::convert::Infallible>(Bytes::from(l + "
")), (rx, who))),
                Err(broadcast::error::RecvError::Lagged(_)) => continue, // old input is stale anyway
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    });
    Response::builder()
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from_stream(s))
        .unwrap()
}

const RESUME_WINDOW: std::time::Duration = std::time::Duration::from_secs(10);

fn last_end() -> &'static Mutex<Option<std::time::Instant>> {
    static T: OnceLock<Mutex<Option<std::time::Instant>>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(None))
}

fn next_len(buf: &[u8]) -> Option<usize> {
    Some(u32::from_be_bytes(buf.get(..4)?.try_into().ok()?) as usize)
}

/// Loopback-only viewer pages and their streams.
pub async fn serve_viewer() -> std::io::Result<()> {
    let _ = std::fs::remove_file(crate::state_dir().join("viewer.url")); // the secret is new each run
    // Lets `phone-bridge-daemon.exe send` (Explorer's "Send to my phone") reach this daemon.
    let _ = std::fs::write(crate::state_dir().join("local.url"), format!("http://127.0.0.1:{VIEWER_PORT}/{}/", secret()));
    // Routes live under a random per-run secret: other programs on this laptop cannot guess the URL.
    let app = Router::new().nest(
        &format!("/{}", secret()),
        Router::new()
            .route("/view", get(page))
            .route("/stream", get(stream))
            .route("/view264", get(page264))
            .route("/stream264", get(stream264))
            .route("/input", post(control))
            .route("/send", post(crate::outbox::send_local))
            .route("/drop", post(crate::outbox::drop_file))
            .route("/ring", post(crate::outbox::ring))
            .route("/shot", post(shot).layer(axum::extract::DefaultBodyLimit::max(MAX_FRAME * 8)))
            .route("/icon.ico", get(|| async { ([(header::CONTENT_TYPE, "image/x-icon")], &include_bytes!("../assets/icon.ico")[..]) }))
            .route("/icon.png", get(|| async { ([(header::CONTENT_TYPE, "image/png")], &include_bytes!("../assets/icon.png")[..]) }))
            .route("/icon.svg", get(|| async { ([(header::CONTENT_TYPE, "image/svg+xml")], include_str!("../assets/icon.svg")) }))
            .route("/fonts/bricolage-200.ttf", get(|| async { ([(header::CONTENT_TYPE, "font/ttf"), (header::CACHE_CONTROL, "public, max-age=31536000, immutable")], &include_bytes!("../assets/fonts/bricolage_extralight.ttf")[..]) }))
            .route("/fonts/bricolage-400.ttf", get(|| async { ([(header::CONTENT_TYPE, "font/ttf"), (header::CACHE_CONTROL, "public, max-age=31536000, immutable")], &include_bytes!("../assets/fonts/bricolage_regular.ttf")[..]) }))
            .route("/fonts/bricolage-800.ttf", get(|| async { ([(header::CONTENT_TYPE, "font/ttf"), (header::CACHE_CONTROL, "public, max-age=31536000, immutable")], &include_bytes!("../assets/fonts/bricolage_extrabold.ttf")[..]) }))
            .route("/fonts/fraunces-200.ttf", get(|| async { ([(header::CONTENT_TYPE, "font/ttf"), (header::CACHE_CONTROL, "public, max-age=31536000, immutable")], &include_bytes!("../assets/fonts/fraunces_extralight.ttf")[..]) }))
            .route("/fonts/fraunces-800.ttf", get(|| async { ([(header::CONTENT_TYPE, "font/ttf"), (header::CACHE_CONTROL, "public, max-age=31536000, immutable")], &include_bytes!("../assets/fonts/fraunces_extrabold.ttf")[..]) }))
            .route("/fonts/jetbrains-400.ttf", get(|| async { ([(header::CONTENT_TYPE, "font/ttf"), (header::CACHE_CONTROL, "public, max-age=31536000, immutable")], &include_bytes!("../assets/fonts/jetbrains_mono_regular.ttf")[..]) }))
            .route("/fonts/jetbrains-800.ttf", get(|| async { ([(header::CONTENT_TYPE, "font/ttf"), (header::CACHE_CONTROL, "public, max-age=31536000, immutable")], &include_bytes!("../assets/fonts/jetbrains_mono_extrabold.ttf")[..]) }))
            .merge(crate::panel::routes()),
    );
    let l = tokio::net::TcpListener::bind(("127.0.0.1", VIEWER_PORT)).await?;
    axum::serve(l, app).await
}

async fn page() -> Html<&'static str> {
    Html(concat!(
        "<!doctype html><title>Phone Bridge Link — Screen</title>",
        "<link rel=icon href=icon.ico sizes='16x16 20x20 24x24 32x32 40x40 48x48 64x64 96x96 128x128 256x256'>",
        "<body style='margin:0;background:#0F0E0D;height:100vh;display:grid;place-items:center'>",
        "<img src='stream' alt='Waiting for the phone to share its screen…' ",
        "style='max-width:100vw;max-height:100vh;color:#9D9589;font:16px sans-serif'></body>"
    ))
}

async fn page264() -> Html<&'static str> {
    Html(include_str!("view264.html"))
}

async fn stream() -> Response {
    let rx = frames().subscribe();
    let s = futures_util::stream::unfold(rx, |mut rx| async move {
        loop {
            rx.changed().await.ok()?; // sender lives forever, so this only waits
            let f = rx.borrow_and_update().clone();
            if f.is_empty() {
                continue; // share ended; keep the last picture on screen
            }
            let mut part = format!("--frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n", f.len()).into_bytes();
            part.extend_from_slice(&f);
            part.extend_from_slice(b"\r\n");
            return Some((Ok::<_, std::convert::Infallible>(Bytes::from(part)), rx));
        }
    });
    Response::builder()
        .header(header::CONTENT_TYPE, "multipart/x-mixed-replace; boundary=frame")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from_stream(s))
        .unwrap()
}

/// Same framing as the upload: the catch-up packets first, then live ones.
/// A viewer that falls behind loses packets; it then gets nothing until the next key frame, because
/// frames that build on lost ones would show as smeared blocks.
async fn stream264() -> Response {
    let (tx, catchup) = video();
    let (first, rx) = {
        let c = catchup.lock().unwrap();
        (c.snapshot(), tx.subscribe())
    };
    let head = futures_util::stream::iter(first);
    let live = futures_util::stream::unfold((rx, false), |(mut rx, mut skipping)| async move {
        loop {
            match rx.recv().await {
                Ok(p) if passes(&p, &mut skipping) => return Some((p, (rx, skipping))),
                Ok(_) => continue,
                Err(broadcast::error::RecvError::Lagged(_)) => skipping = true,
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    });
    let s = head.chain(live).map(|p| {
        let mut f = BytesMut::with_capacity(4 + p.len());
        f.extend_from_slice(&(p.len() as u32).to_be_bytes());
        f.extend_from_slice(&p);
        Ok::<_, std::convert::Infallible>(f.freeze())
    });
    Response::builder()
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from_stream(s))
        .unwrap()
}

/// While `skipping`, drop delta frames; a config or key frame is a clean restart.
fn passes(p: &[u8], skipping: &mut bool) -> bool {
    if p.first() != Some(&2) {
        *skipping = false;
    }
    !*skipping
}

#[cfg(test)]
mod tests {
    #[test]
    fn frame_length_prefix() {
        assert_eq!(super::next_len(&[0, 0, 1, 0, 9]), Some(256));
        assert_eq!(super::next_len(&[0, 0, 1]), None);
    }

    #[test]
    fn catchup_keeps_config_and_last_gop() {
        use axum::body::Bytes;
        let mut c = super::Catchup::default();
        for p in [&[2u8][..], &[0, 9], &[2], &[1, 1], &[2, 2], &[1, 3], &[2, 4]] {
            c.add(&Bytes::copy_from_slice(p));
        }
        let got: Vec<Vec<u8>> = c.snapshot().iter().map(|b| b.to_vec()).collect();
        assert_eq!(got, vec![vec![0, 9], vec![1, 3], vec![2, 4]]);
    }

    #[test]
    fn after_lag_waits_for_key_frame() {
        let mut skipping = true; // a packet was just lost
        let got: Vec<u8> = [2u8, 2, 1, 2, 0, 2].iter().filter(|&&t| super::passes(&[t], &mut skipping)).copied().collect();
        assert_eq!(got, vec![1, 2, 0, 2]);
    }

    #[tokio::test]
    async fn reads_split_frames() {
        let chunks: Vec<Result<&'static [u8], std::io::Error>> = vec![Ok(&[0, 0, 0, 2, 7]), Ok(&[8, 0, 0]), Ok(&[0, 1, 9])];
        let body = axum::body::Body::from_stream(futures_util::stream::iter(chunks));
        let mut got = Vec::new();
        assert_eq!(super::read_frames(body, |f| got.push(f.to_vec())).await, axum::http::StatusCode::OK);
        assert_eq!(got, vec![vec![7, 8], vec![9]]);
    }
}

fn secret() -> &'static str {
    static S: OnceLock<String> = OnceLock::new();
    S.get_or_init(crate::random_token)
}
