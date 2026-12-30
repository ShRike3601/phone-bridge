//! In-memory recent transfer log + live progress telemetry for the Windows-style transfer dialog.
//! Strictly kept in RAM: filenames are never written to disk or `daemon.log` (see `_shared/rules.md`).

use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, OnceLock,
    },
    time::{SystemTime, UNIX_EPOCH},
};

use serde::Serialize;

const MAX_ITEMS: usize = 60;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Transfer {
    pub id: u64,
    #[serde(skip)]
    offer_id: Option<String>,
    /// `"up"` = PC → phone, `"down"` = phone → PC
    pub dir: &'static str,
    pub name: String,
    pub size: u64,
    pub done_bytes: u64,
    pub speed_bps: u64,
    pub eta_secs: Option<u64>,
    pub at: u64,
    pub started_ms: u64,
    /// `"queued"` | `"active"` | `"done"` | `"failed"`
    pub status: &'static str,
    pub phone: String,
    /// Hidden from the Transfers history list (e.g. temporary preview/open downloads).
    #[serde(skip)]
    pub ephemeral: bool,
    /// Full path on this PC (kept in RAM only, never serialized to the UI).
    #[serde(skip)]
    local_path: Option<std::path::PathBuf>,
    pub can_locate: bool,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn log_buf() -> &'static Mutex<VecDeque<Transfer>> {
    static BUF: OnceLock<Mutex<VecDeque<Transfer>>> = OnceLock::new();
    BUF.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_ITEMS)))
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn push(t: Transfer) -> u64 {
    let id = t.id;
    let mut b = log_buf().lock().unwrap();
    b.push_front(t);
    while b.len() > MAX_ITEMS {
        b.pop_back();
    }
    id
}

pub fn start(dir: &'static str, name: &str, size: u64, phone: &str, status: &'static str) -> u64 {
    start_ex(dir, name, size, phone, status, false)
}

pub fn start_ex(dir: &'static str, name: &str, size: u64, phone: &str, status: &'static str, ephemeral: bool) -> u64 {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    push(Transfer {
        id,
        offer_id: None,
        dir,
        name: name.to_string(),
        size,
        done_bytes: 0,
        speed_bps: 0,
        eta_secs: None,
        at: crate::now(),
        started_ms: now_ms(),
        status,
        phone: phone.to_string(),
        ephemeral,
        local_path: None,
        can_locate: false,
    })
}

pub fn start_offer(offer_id: &str, name: &str, size: u64, phone: &str, local_path: Option<std::path::PathBuf>) -> u64 {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let can_locate = local_path.as_ref().is_some_and(|p| p.is_file() && !p.starts_with(crate::state_dir().join("drop")));
    push(Transfer {
        id,
        offer_id: Some(offer_id.to_string()),
        dir: "up",
        name: name.to_string(),
        size,
        done_bytes: 0,
        speed_bps: 0,
        eta_secs: None,
        at: crate::now(),
        started_ms: now_ms(),
        status: "queued",
        phone: phone.to_string(),
        ephemeral: false,
        local_path: if can_locate { local_path } else { None },
        can_locate,
    })
}

pub fn set_path(id: u64, path: std::path::PathBuf) {
    let exists = path.exists();
    let mut b = log_buf().lock().unwrap();
    if let Some(t) = b.iter_mut().find(|x| x.id == id) {
        t.can_locate = exists;
        t.local_path = Some(path);
    }
}

pub fn path_of(id: u64) -> Option<std::path::PathBuf> {
    log_buf().lock().unwrap().iter().find(|x| x.id == id).and_then(|x| x.local_path.clone())
}

pub fn remove(id: u64) -> bool {
    let mut b = log_buf().lock().unwrap();
    let before = b.len();
    b.retain(|x| x.id != id);
    b.len() != before
}

pub fn clear_finished() {
    let mut b = log_buf().lock().unwrap();
    b.retain(|x| x.status == "active");
}

pub fn progress(id: u64, done_bytes: u64, total: u64) {
    let mut b = log_buf().lock().unwrap();
    if let Some(t) = b.iter_mut().find(|x| x.id == id) {
        t.done_bytes = done_bytes;
        if total > 0 {
            t.size = total;
        }
        let elapsed_s = (now_ms().saturating_sub(t.started_ms) as f64 / 1000.0).max(0.05);
        let speed = (done_bytes as f64 / elapsed_s) as u64;
        t.speed_bps = speed;
        t.eta_secs = if t.size > done_bytes && speed > 0 {
            Some(((t.size - done_bytes) as f64 / speed as f64).ceil() as u64)
        } else if t.size > 0 && done_bytes >= t.size {
            Some(0)
        } else {
            None
        };
    }
}

pub fn finish(id: u64, size: u64, ok: bool) {
    let mut b = log_buf().lock().unwrap();
    if let Some(t) = b.iter_mut().find(|x| x.id == id) {
        t.size = size.max(t.size);
        t.done_bytes = if ok { t.size } else { t.done_bytes };
        t.eta_secs = Some(0);
        t.status = if ok { "done" } else { "failed" };
        t.at = crate::now();
    }
}

pub fn mark_offer(offer_id: &str, status: &'static str) {
    let mut b = log_buf().lock().unwrap();
    if let Some(t) = b.iter_mut().find(|x| x.offer_id.as_deref() == Some(offer_id)) {
        t.status = status;
        if status == "active" {
            t.started_ms = now_ms();
        }
        if status == "done" {
            t.done_bytes = t.size;
            t.eta_secs = Some(0);
            t.at = crate::now();
        }
    }
}

pub fn list() -> Vec<Transfer> {
    log_buf().lock().unwrap().iter().filter(|t| !t.ephemeral).cloned().collect()
}

pub fn active_list() -> Vec<Transfer> {
    log_buf()
        .lock()
        .unwrap()
        .iter()
        .filter(|t| t.status == "active")
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_and_updates_in_memory() {
        let up = start_offer("offer-test-1", "doc.pdf", 1234, "My Phone", None);
        mark_offer("offer-test-1", "active");
        mark_offer("offer-test-1", "done");
        let dn = start("down", "pic.jpg", 4321, "My Phone", "active");
        progress(dn, 2000, 4321);
        assert!(active_list().iter().any(|t| t.id == dn && t.done_bytes == 2000));
        finish(dn, 4321, true);
        let items = list();
        let u = items.iter().find(|t| t.id == up).unwrap();
        assert_eq!(u.status, "done");
        assert_eq!(u.dir, "up");
        assert_eq!(u.size, 1234);
        let d = items.iter().find(|t| t.id == dn).unwrap();
        assert_eq!(d.status, "done");
        assert_eq!(d.dir, "down");
        assert_eq!(d.size, 4321);
        assert!(remove(up));
        assert!(list().iter().all(|t| t.id != up));
        clear_finished();
        assert!(list().iter().all(|t| t.status == "active"));
    }
}
