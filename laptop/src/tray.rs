//! Notification-area (tray) icon of the daemon: status in the tooltip, quick actions in a menu.
//! Runs a Win32 message loop on its own thread (`run`); the server tells it about the phone through
//! `online` (a guard held while the phone's `/events` stream is open), so there is no polling.

use std::{
    net::IpAddr,
    sync::{
        atomic::{AtomicIsize, AtomicU32, Ordering},
        Mutex,
    },
};

use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::{
            Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED},
            LibraryLoader::GetModuleHandleW,
        },
        UI::{HiDpi::*, Shell::*, WindowsAndMessaging::*},
    },
};

use crate::{log, notify, paused};

const WM_TRAY: u32 = WM_APP + 1;
const WM_TIP: u32 = WM_APP + 2;
const WM_PICK: u32 = WM_APP + 3;
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static ICON: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
/// (connection number, "<phone> connected over <link>") of the connected phone.
static STATUS: Mutex<(u64, Option<String>)> = Mutex::new((0, None));
/// Fallback recent activity from any authenticated phone request (`GET /info`, `POST /status`, etc.)
/// so the PC immediately shows connected even if `/events` is reconnecting.
static LAST_SEEN: Mutex<Option<(String, String, &'static str, std::time::Instant)>> = Mutex::new(None);

pub fn touch(token_hash: &str, name: &str, peer: IpAddr) {
    let kind = link_kind(peer);
    *LAST_SEEN.lock().unwrap() = Some((token_hash.to_string(), name.to_string(), kind, std::time::Instant::now()));
    if STATUS.lock().unwrap().1.is_none() {
        refresh();
    }
}

/// How the phone reached us, from its address (see `_shared/protocol.md`, Links).
pub fn link_kind(ip: IpAddr) -> &'static str {
    let ip = match ip {
        IpAddr::V6(a) => a.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    };
    match ip {
        IpAddr::V4(a) if a.is_loopback() => "USB cable", // adb reverse tunnel
        IpAddr::V4(a) if a.octets()[..3] == [192, 168, 137] => "Wi-Fi Direct",
        IpAddr::V4(a) if a.octets()[0] == 100 && a.octets()[1] & 0xC0 == 64 => "Tailscale", // 100.64.0.0/10
        IpAddr::V6(a) if a.is_loopback() => "USB cable",
        _ => "Wi-Fi",
    }
}

/// Held while the phone is connected; dropping it (stream closed) shows "not connected" again.
pub struct Online(u64, &'static str);

pub fn online(name: &str, peer: IpAddr) -> Online {
    let kind = link_kind(peer);
    let id = {
        let mut s = STATUS.lock().unwrap();
        s.0 += 1;
        s.1 = Some(format!("{name} connected over {kind}"));
        s.0
    };
    refresh();
    crate::tailscale::link(kind, true);
    if kind == "Wi-Fi Direct" {
        crate::wifidirect::client(true);
    }
    Online(id, kind)
}

impl Drop for Online {
    fn drop(&mut self) {
        {
            let mut s = STATUS.lock().unwrap();
            if s.0 == self.0 {
                s.1 = None; // a newer connection (link switch) keeps its own text
            }
        }
        crate::tailscale::link(self.1, false);
        if self.1 == "Wi-Fi Direct" {
            crate::wifidirect::client(false);
        }
        refresh();
    }
}

/// Asks the tray thread to redraw the tooltip (no-op without a tray, e.g. in the CLI).
pub fn refresh() {
    let h = WINDOW.load(Ordering::Relaxed);
    if h != 0 {
        let _ = unsafe { PostMessageW(Some(HWND(h as _)), WM_TIP, WPARAM(0), LPARAM(0)) };
    }
}

/// "<phone> connected over <link>" while the phone is connected (via `/events` stream, or recent authenticated activity within 35 s).
pub fn status() -> Option<String> {
    if let Some(s) = STATUS.lock().unwrap().1.clone() {
        return Some(s);
    }
    let seen = LAST_SEEN.lock().unwrap();
    if let Some((_, name, kind, at)) = seen.as_ref() {
        if at.elapsed() < std::time::Duration::from_secs(35) {
            return Some(format!("{name} connected over {kind}"));
        }
    }
    None
}

pub fn last_seen_hash() -> Option<String> {
    let seen = LAST_SEEN.lock().unwrap();
    seen.as_ref()
        .filter(|(_, _, _, at)| at.elapsed() < std::time::Duration::from_secs(35))
        .map(|(h, _, _, _)| h.clone())
}

pub fn clear_if_paused() {
    *LAST_SEEN.lock().unwrap() = None;
    refresh();
}

pub fn rename_if_online(new_name: &str) {
    {
        let mut s = STATUS.lock().unwrap();
        if let Some(cur) = s.1.as_mut() {
            if let Some((_, link)) = cur.split_once(" connected over ") {
                *cur = format!("{new_name} connected over {link}");
            }
        }
    }
    {
        let mut seen = LAST_SEEN.lock().unwrap();
        if let Some(entry) = seen.as_mut() {
            entry.1 = new_name.to_string();
        }
    }
    refresh();
}

type Picked = tokio::sync::oneshot::Sender<Option<String>>;

/// Windows' folder picker for the window's "Add folder". Runs on the tray thread, which has COM and
/// a message loop; None when cancelled or without a tray.
pub async fn pick_folder() -> Option<String> {
    let h = WINDOW.load(Ordering::Relaxed);
    if h == 0 {
        return None;
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    let tx = Box::into_raw(Box::new(tx)) as usize;
    if unsafe { PostMessageW(Some(HWND(h as _)), WM_PICK, WPARAM(tx), LPARAM(0)) }.is_err() {
        drop(unsafe { Box::from_raw(tx as *mut Picked) });
        return None;
    }
    rx.await.ok().flatten()
}

fn tip() -> String {
    if *paused().borrow() {
        return "Phone Bridge Link · off".into();
    }
    match &status() {
        Some(s) => format!("Phone Bridge Link · {s}"),
        None => "Phone Bridge Link · phone not connected".into(),
    }
}

/// The best picture in a .ico file for `want` pixels: the smallest one at least that big, else the
/// biggest. Returns its bytes (PNG or DIB), as `CreateIconFromResourceEx` takes them.
fn ico_entry(ico: &[u8], want: u32) -> Option<&[u8]> {
    let n = u16::from_le_bytes(ico.get(4..6)?.try_into().ok()?) as usize;
    let u32_at = |e: &[u8], i: usize| u32::from_le_bytes(e[i..i + 4].try_into().unwrap()) as usize;
    (0..n)
        .filter_map(|i| {
            let e = ico.get(6 + 16 * i..22 + 16 * i)?;
            let w = if e[0] == 0 { 256 } else { e[0] as u32 };
            Some((w, ico.get(u32_at(e, 12)..u32_at(e, 12) + u32_at(e, 8))?))
        })
        .min_by_key(|&(w, _)| if w >= want { (0, w) } else { (1, u32::MAX - w) })
        .map(|(_, b)| b)
}

// shortcut: the icon size is picked for the DPI at start; moving the taskbar to a monitor with
// another scale leaves it slightly soft until the next logon.
pub(crate) unsafe fn load_icon_size(h: HWND, metric: SYSTEM_METRICS_INDEX) -> HICON {
    let dpi = match GetDpiForWindow(h) {
        0 => 96,
        d => d,
    };
    let px = GetSystemMetricsForDpi(metric, dpi);
    ico_entry(include_bytes!("../assets/icon.ico"), px as u32)
        .and_then(|b| CreateIconFromResourceEx(b, true, 0x0003_0000, px, px, LR_DEFAULTCOLOR).ok())
        .unwrap_or_default()
}

unsafe fn load_icon(h: HWND) -> HICON {
    load_icon_size(h, SM_CXSMICON)
}

unsafe fn icon_data(h: HWND) -> NOTIFYICONDATAW {
    let mut n = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: h, uID: 1, ..Default::default() };
    n.uFlags = NIF_TIP | NIF_SHOWTIP;
    let t: Vec<u16> = tip().encode_utf16().take(n.szTip.len() - 1).collect();
    n.szTip[..t.len()].copy_from_slice(&t);
    n
}

unsafe fn add_icon(h: HWND) {
    let mut n = icon_data(h);
    n.uFlags |= NIF_ICON | NIF_MESSAGE;
    n.uCallbackMessage = WM_TRAY;
    n.hIcon = HICON(ICON.load(Ordering::Relaxed) as _);
    if !Shell_NotifyIconW(NIM_ADD, &n).as_bool() {
        return log("tray: no taskbar yet; the icon appears when it starts");
    }
    log("tray: icon shown");
    n.Anonymous.uVersion = NOTIFYICON_VERSION_4; // keyboard (Enter, menu key) works; anchor point in wParam
    let _ = Shell_NotifyIconW(NIM_SETVERSION, &n);
}

/// The daemon's tray thread: never returns (Quit exits the process).
pub fn run() {
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); // sharp icon and menu
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); // the file dialog is COM
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
        let inst = GetModuleHandleW(None).unwrap_or_default().into();
        let class = w!("PhoneBridgeTray");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: inst, lpszClassName: class, ..Default::default() });
        // A hidden top-level window (not message-only), so it hears TaskbarCreated when Explorer restarts.
        let Ok(h) = CreateWindowExW(WINDOW_EX_STYLE(0), class, w!("Phone Bridge Link"), WINDOW_STYLE(0), 0, 0, 0, 0, None, None, Some(inst), None) else {
            return log("tray: could not create its window");
        };
        WINDOW.store(h.0 as isize, Ordering::Relaxed);
        ICON.store(load_icon(h).0 as isize, Ordering::Relaxed);
        add_icon(h); // may fail at logon before the taskbar exists: TaskbarCreated adds it then
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_TRAY => match (l.0 & 0xffff) as u32 {
                NIN_SELECT | NIN_KEYSELECT => crate::open_panel("").unwrap_or_else(|e| log(&e)),
            WM_CONTEXTMENU => menu(h, w),
            _ => {}
        },
        WM_PICK => {
            let tx = Box::from_raw(w.0 as *mut Picked);
            let _ = tx.send(pick(h, true).ok().and_then(|p| p.into_iter().next()));
        }
        WM_TIP => {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &icon_data(h));
        }
        _ if m == TASKBAR_CREATED.load(Ordering::Relaxed) => add_icon(h),
        _ => return DefWindowProcW(h, m, w, l),
    }
    LRESULT(0)
}

const SEND: usize = 1;
const SCREEN: usize = 2;
const PAIR: usize = 3;
const PAUSE: usize = 6;
const QUIT: usize = 7;
const RING: usize = 8;
const OPEN: usize = 9;

unsafe fn item(m: HMENU, id: usize, text: &str, enabled: bool, checked: bool) {
    let mut f = MF_STRING;
    if !enabled {
        f |= MF_GRAYED;
    }
    if checked {
        f |= MF_CHECKED;
    }
    let _ = AppendMenuW(m, f, id, &HSTRING::from(text));
}

/// The whole menu. To add an item: give it a new id above, append it here, and handle the id in `act`.
unsafe fn build_menu(m: HMENU) {
    item(m, OPEN, "Open Phone Bridge Link", true, false);
    let _ = SetMenuDefaultItem(m, OPEN as u32, 0);
    let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
    item(m, SEND, "Send files to phone…", true, false);
    item(m, SCREEN, "Show phone screen", crate::screen::sharing(), false);
    item(m, RING, "Find my phone", true, false);
    item(m, PAIR, "Pair a phone…", true, false);
    let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
    item(m, PAUSE, if *paused().borrow() { "Turn Phone Bridge Link on" } else { "Turn Phone Bridge Link off" }, true, false);
    item(m, QUIT, "Quit", true, false);
}

unsafe fn menu(h: HWND, anchor: WPARAM) {
    let (x, y) = ((anchor.0 & 0xffff) as i16 as i32, ((anchor.0 >> 16) & 0xffff) as i16 as i32);
    let Ok(m) = CreatePopupMenu() else { return };
    build_menu(m);
    let _ = SetForegroundWindow(h); // else the menu does not close when clicking elsewhere
    let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, None, h, None).0 as usize;
    let _ = PostMessageW(Some(h), WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(m);
    act(h, cmd);
}

unsafe fn act(h: HWND, cmd: usize) {
    match cmd {
        OPEN => crate::open_panel("").unwrap_or_else(|e| log(&e)),
        SEND => match pick(h, false) {
            Ok(p) if p.is_empty() => {}
            Ok(p) => {
                if let Err(e) = crate::send_from_explorer(&p) {
                    notify("Could not send to your phone", &e);
                }
            }
            Err(e) => log(&format!("tray: file dialog: {e}")),
        },
        SCREEN => crate::open_viewer().unwrap_or_else(|e| log(&e)),
        RING => {
            if let Err(e) = crate::ring_phone() {
                notify("Could not ring your phone", &e);
            }
        }
        PAIR => crate::open_panel("#pair").unwrap_or_else(|e| log(&e)),
        PAUSE => {
            let off = !*paused().borrow();
            paused().send_replace(off);
            crate::tailscale::apply();
            crate::wifidirect::sync_pause();
            log(if off { "turned off from the tray" } else { "turned on from the tray" });
            refresh();
        }
        QUIT => {
            let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(h));
            log("quit from the tray");
            crate::pfs::clear_preview_cache();
            crate::tailscale::stop_now();
            std::process::exit(0);
        }
        _ => {}
    }
}

/// Windows' own open dialog: several files, or one folder. Empty when cancelled.
unsafe fn pick(h: HWND, folder: bool) -> windows::core::Result<Vec<String>> {
    let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
    let kind = if folder { FOS_PICKFOLDERS } else { FOS_ALLOWMULTISELECT };
    d.SetOptions(d.GetOptions()? | kind | FOS_FORCEFILESYSTEM)?;
    d.SetTitle(if folder { w!("Share a folder with your phone") } else { w!("Send files to phone") })?;
    // Asked from the window (another program has the focus): join its input so the dialog comes to the front.
    let fg = GetForegroundWindow();
    let them = GetWindowThreadProcessId(fg, None);
    let me = windows::Win32::System::Threading::GetCurrentThreadId();
    let joined = them != 0 && them != me && windows::Win32::System::Threading::AttachThreadInput(me, them, true).as_bool();
    let _ = SetForegroundWindow(h);
    if joined {
        let _ = windows::Win32::System::Threading::AttachThreadInput(me, them, false);
    }
    if d.Show(Some(h)).is_err() {
        return Ok(Vec::new()); // cancelled
    }
    let r = d.GetResults()?;
    (0..r.GetCount()?)
        .map(|i| {
            let p = r.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let s = String::from_utf16_lossy(p.as_wide());
            CoTaskMemFree(Some(p.0 as _));
            Ok(s)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_from_address() {
        let k = |s: &str| link_kind(s.parse().unwrap());
        assert_eq!(k("127.0.0.1"), "USB cable");
        assert_eq!(k("::ffff:127.0.0.1"), "USB cable");
        assert_eq!(k("192.168.137.23"), "Wi-Fi Direct");
        assert_eq!(k("100.101.102.103"), "Tailscale");
        assert_eq!(k("100.128.0.1"), "Wi-Fi"); // outside 100.64.0.0/10
        assert_eq!(k("192.168.0.42"), "Wi-Fi");
    }

    #[test]
    fn icon_size_for_dpi() {
        let ico = include_bytes!("../assets/icon.ico");
        let size = |want| {
            let b = ico_entry(ico, want).unwrap();
            u32::from_be_bytes(b[16..20].try_into().unwrap()) // PNG IHDR width
        };
        assert_eq!(size(16), 16);
        assert_eq!(size(18), 20);
        assert_eq!(size(24), 24); // 150 %
        assert_eq!(size(32), 32); // 200 %
        assert_eq!(size(300), 256);
    }
}
