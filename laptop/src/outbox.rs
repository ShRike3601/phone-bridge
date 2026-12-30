//! Laptop → phone file sending ("Send to my phone" in Explorer's right-click menu).
//! Explorer runs `phone-bridge-daemon.exe send <path>`, which hands the path to the running daemon on
//! the loopback viewer port (behind its secret). The daemon offers the file to the phone over
//! `GET /events`, a stream the phone keeps open while it is connected; the phone then downloads it
//! from `GET /outbox?id=` and confirms with `POST /outbox/done?id=`. Offers wait in memory until the
//! phone takes them, so a phone that connects later still gets them.
//! Only files the user picked are reachable here, never anything else on the laptop.

use std::{
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use axum::{
    body::{Body, Bytes},
    extract::{ConnectInfo, Query, Request},
    Extension,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
};
use futures_util::StreamExt;
use serde::Deserialize;
use tokio::sync::broadcast;
use tower::ServiceExt;

struct Offer {
    id: String,
    path: PathBuf,
    name: String, // relative, `/`-separated: "photo.jpg" or "Folder/sub/a.txt"
    size: u64,
}

// shortcut: offers live in memory until the phone takes them; a daemon restart forgets them (send again).
fn state() -> &'static (Mutex<Vec<Offer>>, broadcast::Sender<String>) {
    static S: OnceLock<(Mutex<Vec<Offer>>, broadcast::Sender<String>)> = OnceLock::new();
    S.get_or_init(|| (Mutex::new(Vec::new()), broadcast::channel(1024).0))
}

fn line(o: &Offer) -> String {
    let clean = o.name.replace(['\t', '\r', '\n'], "_");
    format!("file {}\t{clean}\t{}", o.id, o.size)
}

/// Files to send for one picked path: itself, or every file under a folder (names keep the folder).
fn expand(p: &Path) -> Vec<(PathBuf, String)> {
    let top = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if p.is_file() {
        return vec![(p.to_path_buf(), top)];
    }
    let mut out = Vec::new();
    let mut todo = vec![(p.to_path_buf(), top)];
    while let Some((dir, rel)) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let Ok(t) = e.file_type() else { continue };
            let r = format!("{rel}/{}", e.file_name().to_string_lossy());
            if t.is_dir() {
                todo.push((e.path(), r)); // links (junctions, symlinks) are neither dir nor file here: skipped
            } else if t.is_file() {
                out.push((e.path(), r));
            }
        }
    }
    out
}

/// Loopback, from `phone-bridge-daemon.exe send`: one path per line.
pub async fn send_local(body: String) -> StatusCode {
    let (offers, tx) = state();
    let target_name = crate::send_target().map(|h| crate::device_display_name(&h)).unwrap_or_else(|| "Phone".into());
    // Collect file metadata outside the mutex so filesystem walks never stall SSE listeners.
    let mut prepared = Vec::new();
    for p in body.lines().filter(|l| !l.is_empty()) {
        for (path, name) in expand(Path::new(p)) {
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            prepared.push((path, name, size));
        }
    }
    let mut n = 0;
    {
        let mut o = offers.lock().unwrap();
        for (path, name, size) in prepared {
            let id = crate::random_token();
            crate::transfers::start_offer(&id, &name, size, &target_name, Some(path.clone()));
            let offer = Offer { id, path, name, size };
            let _ = tx.send(line(&offer));
            o.push(offer);
            n += 1;
        }
    }
    if n == 0 {
        return StatusCode::NOT_FOUND;
    }
    // Explorer starts one `send` per selected item: one toast per burst, not per file.
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    if last.map_or(true, |t| t.elapsed() > Duration::from_secs(3)) {
        *last = Some(Instant::now());
        if tx.receiver_count() > 0 {
            crate::notify("Sending to your phone", "It lands in Downloads › Phone Bridge on the phone.");
        } else {
            crate::notify("Phone not connected", "It will be sent when Phone Bridge Link on the phone connects.");
        }
    }
    StatusCode::NO_CONTENT
}

/// Phone: waiting offers first, then new ones as they come, and a `ping` line every 20 s so the
/// phone notices a dead link (it gives up after 45 s of silence).
pub async fn events(Extension(who): Extension<crate::Caller>, ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>) -> Response {
    let (offers, tx) = state();
    // Other paired phones keep the stream (link keep-alive) but get no offers.
    let mine = crate::send_target().as_deref() == Some(&who.0);
    // Show connected for the primary phone, or any paired phone if no primary stream is currently active.
    let show_online = mine || crate::tray::status().is_none();
    let online = show_online.then(|| {
        let name = crate::device_display_name(&who.0);
        crate::tray::online(&name, peer.ip())
    });
    let pause = async {
        let _ = crate::paused().subscribe().wait_for(|p| *p).await;
    };
    let (first, rx) = {
        let o = offers.lock().unwrap();
        (if mine { o.iter().map(line).collect::<Vec<_>>() } else { Vec::new() }, mine.then(|| tx.subscribe()))
    };
    let live = futures_util::stream::unfold(rx, |rx| async move {
        let mut rx = rx?;
        loop {
            match rx.recv().await {
                Ok(l) => return Some((l, Some(rx))),
                Err(broadcast::error::RecvError::Lagged(_)) => continue, // still waiting in the list: sent on reconnect
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    });
    let pings = futures_util::stream::unfold((), |_| async {
        tokio::time::sleep(Duration::from_secs(20)).await;
        Some(("ping".to_string(), ()))
    });
    let s = futures_util::stream::iter(first)
        .chain(futures_util::stream::select(live, pings))
        .take_until(pause) // Pause in the tray ends the stream; the phone gets 503 until Resume
        .map(move |l| {
            let _keep = &online;
            Ok::<_, std::convert::Infallible>(Bytes::from(l + "\n"))
        });
    Response::builder()
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from_stream(s))
        .unwrap()
}

#[derive(Deserialize)]
pub struct IdQ {
    id: String,
}

fn path_of(id: &str) -> Option<PathBuf> {
    state().0.lock().unwrap().iter().find(|o| o.id == id).map(|o| o.path.clone())
}

pub async fn take(Extension(who): Extension<crate::Caller>, Query(q): Query<IdQ>, req: Request) -> Result<Response, StatusCode> {
    if crate::send_target().as_deref() != Some(&who.0) {
        return Err(StatusCode::NOT_FOUND); // offered to another phone
    }
    let p = path_of(&q.id).ok_or(StatusCode::NOT_FOUND)?;
    if !p.is_file() {
        crate::transfers::mark_offer(&q.id, "failed");
        done(Query(q)).await; // deleted or moved since it was sent: stop offering it
        return Err(StatusCode::NOT_FOUND);
    }
    crate::transfers::mark_offer(&q.id, "active");
    let res = tower_http::services::ServeFile::new(p).oneshot(req).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(res.map(Body::new).into_response())
}

pub async fn done(Query(q): Query<IdQ>) -> StatusCode {
    crate::transfers::mark_offer(&q.id, "done");
    let gone: Vec<PathBuf> = {
        let mut o = state().0.lock().unwrap();
        let g = o.iter().filter(|x| x.id == q.id).map(|x| x.path.clone()).collect();
        o.retain(|x| x.id != q.id);
        g
    };
    for p in gone.iter().filter(|p| p.starts_with(drops())) {
        let _ = std::fs::remove_file(p); // a dropped file's copy is not needed once the phone has it
        if let Some(d) = p.parent() { let _ = std::fs::remove_dir(d); }
    }
    StatusCode::OK
}

/// Copies of files dropped on the screen viewer, kept until the phone takes them.
/// Emptied at daemon start: offers don't survive a restart either.
fn drops() -> &'static Path {
    static D: OnceLock<PathBuf> = OnceLock::new();
    D.get_or_init(|| {
        let d = crate::state_dir().join("drop");
        let _ = std::fs::remove_dir_all(&d);
        d
    })
}

#[derive(Deserialize)]
pub struct NameQ {
    name: String,
}

/// Loopback viewer (behind its secret): a file dropped on the phone screen window. The browser gives
/// its bytes, not its path, so they are copied into `drop\<random>\<name>` and offered like `send`.
pub async fn drop_file(Query(q): Query<NameQ>, body: Body) -> StatusCode {
    use tokio::io::AsyncWriteExt;
    let Some(os_name) = Path::new(&q.name).file_name() else { return StatusCode::BAD_REQUEST }; // no folders, no `..`
    let name = os_name.to_string_lossy().into_owned();
    if !crate::valid_name(&name) {
        return StatusCode::BAD_REQUEST;
    }
    let dir = drops().join(crate::random_token());
    let path = dir.join(&name);
    let copy = async {
        tokio::fs::create_dir_all(&dir).await?;
        let f = tokio::fs::File::create(&path).await?;
        let mut w = tokio::io::BufWriter::with_capacity(256 * 1024, f);
        let mut s = body.into_data_stream();
        let mut total: u64 = 0;
        while let Some(c) = s.next().await {
            let chunk = c.map_err(std::io::Error::other)?;
            total = total.saturating_add(chunk.len() as u64);
            if total > crate::MAX_UPLOAD_BYTES {
                return Err(std::io::Error::other("file too large"));
            }
            w.write_all(&chunk).await?;
        }
        w.flush().await
    };
    if copy.await.is_err() {
        let _ = tokio::fs::remove_dir_all(&dir).await; // cancelled or disk full: leave nothing behind
        return StatusCode::INTERNAL_SERVER_ERROR;
    }
    send_local(path.to_string_lossy().into_owned()).await
}

/// Loopback (`phone-bridge ring`, tray): rings the phone that gets "Send to my phone", even on silent.
/// Not kept for later like files: a phone that isn't connected now just doesn't ring.
pub async fn ring() -> StatusCode {
    if state().1.send("ring".into()).is_ok() { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND }
}

pub fn push_event(line: String) {
    let _ = state().1.send(line);
}

pub fn has_listener() -> bool {
    state().1.receiver_count() > 0
}

/// Client side, run by Explorer: hands the paths to the running daemon.
pub fn send_from_explorer(paths: &[String]) -> Result<(), String> {
    post_local("send", &paths.join("\n"))
}

/// Client side of `phone-bridge ring`.
pub fn ring_phone() -> Result<(), String> {
    post_local("ring", "").map_err(|e| if e.contains(" 404") { "The phone is not connected.".into() } else { e })
}

/// POSTs to the running daemon's loopback viewer port, behind its per-run secret.
fn post_local(route: &str, body: &str) -> Result<(), String> {
    let base = std::fs::read_to_string(crate::state_dir().join("local.url")).map_err(|_| "Phone Bridge Link is not running".to_string())?;
    let rest = base.strip_prefix("http://127.0.0.1:").ok_or("local.url looks wrong")?;
    let (port, path) = rest.split_once('/').ok_or("local.url looks wrong")?;
    let req = format!("POST /{path}{route} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port.parse::<u16>().map_err(|e| e.to_string())?)).map_err(|_| "Phone Bridge Link is not running".to_string())?;
    use std::io::{Read, Write};
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut r = String::new();
    let _ = s.read_to_string(&mut r);
    if r.starts_with("HTTP/1.1 204") { Ok(()) } else { Err(r.lines().next().unwrap_or("no answer").to_string()) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn folder_keeps_its_name_and_tree() {
        let d = std::env::temp_dir().join(format!("pb-outbox-{}", crate::random_token()));
        std::fs::create_dir_all(d.join("Trip/sub")).unwrap();
        std::fs::write(d.join("Trip/a.txt"), "a").unwrap();
        std::fs::write(d.join("Trip/sub/b.txt"), "b").unwrap();
        let mut got: Vec<String> = super::expand(&d.join("Trip")).into_iter().map(|(_, n)| n).collect();
        got.sort();
        assert_eq!(got, ["Trip/a.txt", "Trip/sub/b.txt"]);
        assert_eq!(super::expand(&d.join("Trip/a.txt"))[0].1, "a.txt");
        std::fs::remove_file(d.join("Trip/sub/b.txt")).unwrap();
        std::fs::remove_file(d.join("Trip/a.txt")).unwrap();
        std::fs::remove_dir(d.join("Trip/sub")).unwrap();
        std::fs::remove_dir(d.join("Trip")).unwrap();
        std::fs::remove_dir(d).unwrap();
    }
}
