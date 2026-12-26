//! In-memory recent transfer log for the UI (`Transfers` page and Home bento card).
//! Strictly kept in RAM: filenames are never written to disk or `daemon.log` (see `_shared/rules.md`).

use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, OnceLock,
    },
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
    pub at: u64,
    /// `"queued"` | `"active"` | `"done"` | `"failed"`
    pub status: &'static str,
    pub phone: String,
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
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    push(Transfer {
        id,
        offer_id: None,
        dir,
        name: name.to_string(),
        size,
        at: crate::now(),
        status,
        phone: phone.to_string(),
    })
}

pub fn start_offer(offer_id: &str, name: &str, size: u64, phone: &str) -> u64 {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    push(Transfer {
        id,
        offer_id: Some(offer_id.to_string()),
        dir: "up",
        name: name.to_string(),
        size,
        at: crate::now(),
        status: "queued",
        phone: phone.to_string(),
    })
}

pub fn finish(id: u64, size: u64, ok: bool) {
    let mut b = log_buf().lock().unwrap();
    if let Some(t) = b.iter_mut().find(|x| x.id == id) {
        t.size = size;
        t.status = if ok { "done" } else { "failed" };
        t.at = crate::now();
    }
}

pub fn mark_offer(offer_id: &str, status: &'static str) {
    let mut b = log_buf().lock().unwrap();
    if let Some(t) = b.iter_mut().find(|x| x.offer_id.as_deref() == Some(offer_id)) {
        t.status = status;
        if status == "done" {
            t.at = crate::now();
        }
    }
}

pub fn list() -> Vec<Transfer> {
    log_buf().lock().unwrap().iter().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_and_updates_in_memory() {
        let up = start_offer("offer-test-1", "doc.pdf", 1234, "My Phone");
        mark_offer("offer-test-1", "active");
        mark_offer("offer-test-1", "done");
        let dn = start("down", "pic.jpg", 0, "My Phone", "active");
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
    }
}
