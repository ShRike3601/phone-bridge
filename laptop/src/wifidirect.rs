//! Wi-Fi Direct link: the laptop hosts its own Wi-Fi network (an autonomous Wi-Fi Direct group in
//! "legacy" mode, i.e. a WPA2 access point any phone can join with SSID + passphrase) while it stays
//! on the home router. The phone joins it only for Phone Bridge Link traffic, so the link works with no
//! router at all. Same TLS + token as every other link.

use std::{
    fs,
    os::windows::process::CommandExt,
    process::Command,
    sync::{Arc, Condvar, Mutex, OnceLock},
    time::{Duration, Instant},
};

use rand::Rng;
use windows::{
    core::HSTRING,
    Devices::WiFiDirect::*,
    Foundation::TypedEventHandler,
    Security::Credentials::PasswordCredential,
};

use crate::{dpapi, log, state_dir};

pub struct Creds {
    pub ssid: String,
    pub pass: String,
}

fn random(n: usize, set: &[u8]) -> String {
    let mut r = rand::thread_rng();
    (0..n).map(|_| set[r.gen_range(0..set.len())] as char).collect()
}

/// SSID + WPA2 passphrase, made once and kept DPAPI-encrypted (`wifidirect.dpapi`) like the TLS key.
pub fn creds() -> Result<Creds, String> {
    let f = state_dir().join("wifidirect.dpapi");
    if let Ok(sealed) = fs::read(&f) {
        let s = String::from_utf8(dpapi(&sealed, false)?).map_err(|e| e.to_string())?;
        if let Some((ssid, pass)) = s.split_once('\n') {
            return Ok(Creds { ssid: ssid.into(), pass: pass.into() });
        }
    }
    let c = Creds {
        ssid: format!("DIRECT-PB-{}", random(4, b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789")),
        // 24 of 62 characters: ~143 bits, far beyond what an offline WPA2 handshake attack can try.
        pass: random(24, b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"),
    };
    fs::write(&f, dpapi(format!("{}\n{}", c.ssid, c.pass).as_bytes(), true)?).map_err(|e| e.to_string())?;
    Ok(c)
}

/// A running group: drop it to stop advertising.
pub struct Group {
    publisher: WiFiDirectAdvertisementPublisher,
    _listener: WiFiDirectConnectionListener,
}

impl Group {
    pub fn status(&self) -> WiFiDirectAdvertisementPublisherStatus {
        self.publisher.Status().unwrap_or(WiFiDirectAdvertisementPublisherStatus::Aborted)
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        let _ = self.publisher.Stop();
    }
}

/// Starts the group and waits (up to 10 s) until Windows says it is advertising.
pub fn start(c: &Creds) -> Result<Group, String> {
    let e = |e: windows::core::Error| format!("Wi-Fi Direct: {e}");
    let publisher = WiFiDirectAdvertisementPublisher::new().map_err(e)?;
    let adv = publisher.Advertisement().map_err(e)?;
    adv.SetIsAutonomousGroupOwnerEnabled(true).map_err(e)?; // the laptop is the access point; no Wi-Fi Direct handshake
    let legacy = adv.LegacySettings().map_err(e)?;
    legacy.SetIsEnabled(true).map_err(e)?; // plain WPA2 clients (the phone's normal Wi-Fi) may join
    legacy.SetSsid(&HSTRING::from(&c.ssid)).map_err(e)?;
    let cred = PasswordCredential::new().map_err(e)?;
    cred.SetPassword(&HSTRING::from(&c.pass)).map_err(e)?;
    legacy.SetPassphrase(&cred).map_err(e)?;

    // As Microsoft's legacy-AP sample does: accept connection requests and keep the device object,
    // otherwise Windows may drop a client shortly after it joins. Joining still needs the passphrase.
    let listener = WiFiDirectConnectionListener::new().map_err(e)?;
    let held: Arc<Mutex<Vec<WiFiDirectDevice>>> = Arc::default();
    listener
        .ConnectionRequested(&TypedEventHandler::new(move |_, a: windows::core::Ref<WiFiDirectConnectionRequestedEventArgs>| {
            if let Some(a) = a.as_ref() {
                let id = a.GetConnectionRequest()?.DeviceInformation()?.Id()?;
                let d = WiFiDirectDevice::FromIdAsync(&id)?.join()?;
                let mut h = held.lock().unwrap();
                h.push(d);
                // shortcut: keeps the last 8 clients alive without tracking disconnects; fine for one phone.
                if h.len() > 8 {
                    h.remove(0);
                }
            }
            Ok(())
        }))
        .map_err(e)?;

    publisher.Start().map_err(e)?;
    let g = Group { publisher, _listener: listener };
    for _ in 0..100 {
        match g.status() {
            WiFiDirectAdvertisementPublisherStatus::Started => return Ok(g),
            WiFiDirectAdvertisementPublisherStatus::Aborted => {
                return Err("Wi-Fi Direct group did not start (Wi-Fi off, or Mobile hotspot is on?)".into())
            }
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    Err("Wi-Fi Direct group did not start within 10 s".into())
}

/// The laptop's address on its own group (Windows uses its sharing subnet, normally 192.168.137.1).
pub fn group_ipv4() -> Option<String> {
    if_addrs::get_if_addrs().ok()?.into_iter().find_map(|i| match i.ip() {
        std::net::IpAddr::V4(a) if a.octets()[..3] == [192, 168, 137] => Some(a.to_string()),
        _ => None,
    })
}

fn manual_flag() -> std::path::PathBuf {
    state_dir().join("wifidirect-on")
}

fn bssid_file() -> std::path::PathBuf {
    state_dir().join("wifidirect.bssid")
}

struct Ctrl {
    manual: bool,
    clients: u32,
    lease_until: Option<Instant>,
    paused: bool,
    active: bool,
    last_err: Option<String>,
}

static CTRL: OnceLock<(Mutex<Ctrl>, Condvar)> = OnceLock::new();

fn state() -> &'static (Mutex<Ctrl>, Condvar) {
    CTRL.get_or_init(|| {
        (
            Mutex::new(Ctrl {
                manual: manual_flag().is_file(),
                clients: 0,
                lease_until: None,
                paused: *crate::paused().borrow(),
                active: false,
                last_err: None,
            }),
            Condvar::new(),
        )
    })
}

fn want(c: &Ctrl, now: Instant, paired: bool) -> bool {
    !c.paused && (c.lease_until.is_some_and(|t| now < t) || (paired && (c.manual || c.clients > 0)))
}

pub fn is_manual() -> bool {
    state().0.lock().unwrap().manual
}

pub fn is_active() -> bool {
    state().0.lock().unwrap().active
}

pub fn sync_pause() {
    let (m, cv) = state();
    m.lock().unwrap().paused = *crate::paused().borrow();
    cv.notify_all();
}

pub fn client(up: bool) {
    let (m, cv) = state();
    let mut c = m.lock().unwrap();
    if up {
        c.clients = c.clients.saturating_add(1);
        c.lease_until = None;
    } else {
        c.clients = c.clients.saturating_sub(1);
        if c.clients == 0 && !c.manual {
            c.lease_until = Some(Instant::now() + Duration::from_secs(60));
        }
    }
    cv.notify_all();
}

/// Starts the Wi-Fi Direct group briefly while a pairing QR code is open so new phones can pair
/// even with no router or on an isolated mobile hotspot.
pub fn ensure_for_pairing() {
    if *crate::paused().borrow() {
        return;
    }
    let (m, cv) = state();
    let mut c = m.lock().unwrap();
    c.lease_until = Some(Instant::now() + Duration::from_secs(crate::PAIR_SECONDS));
    c.last_err = None;
    c.paused = false;
    cv.notify_all();
}

/// Phone switched to Wi-Fi Direct: start the hotspot on demand and return `(Creds, BSSID)`.
pub fn request_on() -> Result<(Creds, Option<String>), String> {
    let creds = creds()?;
    if *crate::paused().borrow() {
        return Err("Phone Bridge Link is turned off on this PC".into());
    }
    if crate::load_devices().is_empty() {
        return Err("No paired phone".into());
    }
    let (m, cv) = state();
    {
        let mut c = m.lock().unwrap();
        c.lease_until = Some(Instant::now() + Duration::from_secs(300));
        c.last_err = None;
        c.paused = false;
        cv.notify_all();
    }
    wait_started()?;
    Ok((creds, bssid()))
}

/// Phone switched away from Wi-Fi Direct (or turned off): stop any leased hotspot promptly.
pub fn request_off() {
    let (m, cv) = state();
    m.lock().unwrap().lease_until = None;
    cv.notify_all();
}

/// Laptop UI switch ("Wi-Fi Direct"): keep the hotspot on even when no router Wi-Fi exists, or turn it off.
pub fn set_manual(on: bool) -> Result<(), String> {
    if on {
        let _ = fs::write(manual_flag(), "");
    } else {
        let _ = fs::remove_file(manual_flag());
    }
    let (m, cv) = state();
    {
        let mut c = m.lock().unwrap();
        c.manual = on;
        if on {
            c.last_err = None;
        } else {
            c.lease_until = None;
        }
        cv.notify_all();
    }
    if on && !*crate::paused().borrow() && !crate::load_devices().is_empty() {
        if let Err(e) = wait_started() {
            let _ = fs::remove_file(manual_flag());
            m.lock().unwrap().manual = false;
            cv.notify_all();
            return Err(e);
        }
    }
    Ok(())
}

fn wait_started() -> Result<(), String> {
    let (m, cv) = state();
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut c = m.lock().unwrap();
    while !c.active {
        if let Some(e) = c.last_err.clone() {
            return Err(e);
        }
        let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
            return Err("Wi-Fi Direct did not start in time".into());
        };
        let (next, _) = cv.wait_timeout(c, rem).unwrap();
        c = next;
    }
    Ok(())
}

/// MAC address (BSSID) of the active Wi-Fi Direct virtual adapter, or the last known one cached on disk.
pub fn bssid() -> Option<String> {
    if is_active() {
        if let Some(mac) = adapter_bssid() {
            let _ = fs::write(bssid_file(), &mac);
            return Some(mac);
        }
    }
    fs::read_to_string(bssid_file()).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn adapter_bssid() -> Option<String> {
    let out = Command::new("getmac").args(["/v", "/fo", "csv", "/nh"]).creation_flags(0x0800_0000).output().ok()?;
    parse_getmac_bssid(&String::from_utf8_lossy(&out.stdout))
}

fn parse_getmac_bssid(csv: &str) -> Option<String> {
    let group_iface = group_ipv4().and_then(|_| {
        if_addrs::get_if_addrs().ok()?.into_iter().find_map(|i| match i.ip() {
            std::net::IpAddr::V4(a) if a.octets()[..3] == [192, 168, 137] => Some(i.name),
            _ => None,
        })
    });
    let mut fallback = None;
    for line in csv.lines() {
        let cols: Vec<&str> = line.split("\",\"").map(|s| s.trim_matches('"')).collect();
        if cols.len() < 4 {
            continue;
        }
        let (conn, desc, mac, trans) = (cols[0], cols[1], cols[2], cols[3]);
        if trans.eq_ignore_ascii_case("Media disconnected") || mac.eq_ignore_ascii_case("N/A") {
            continue;
        }
        let formatted = mac.replace('-', ":").to_ascii_lowercase();
        if formatted.len() != 17 {
            continue;
        }
        if group_iface.as_deref() == Some(conn) {
            return Some(formatted);
        }
        if desc.contains("Wi-Fi Direct Virtual Adapter") {
            fallback = Some(formatted);
        }
    }
    fallback
}

/// A phone was unpaired: a new passphrase, so it can't join this laptop's group any more.
pub fn forget() {
    let _ = fs::remove_file(state_dir().join("wifidirect.dpapi"));
    let _ = fs::remove_file(bssid_file());
    let (m, cv) = state();
    m.lock().unwrap().lease_until = None;
    cv.notify_all();
}

/// Runs on its own thread: starts the Wi-Fi Direct group ONLY when requested (by the phone or manual toggle),
/// and stops it as soon as idle/unneeded so single-radio Wi-Fi cards don't drop home Wi-Fi.
pub fn watch() {
    let (m, cv) = state();
    let mut said = String::new();
    loop {
        {
            let mut c = m.lock().unwrap();
            while !want(&c, Instant::now(), !crate::load_devices().is_empty()) {
                let (next, _) = cv.wait_timeout(c, Duration::from_secs(30)).unwrap();
                c = next;
            }
        }
        let creds = match creds() {
            Ok(c) => c,
            Err(e) => {
                m.lock().unwrap().last_err = Some(e.clone());
                cv.notify_all();
                return log(&format!("Wi-Fi Direct off: {e}"));
            }
        };
        match start(&creds) {
            Ok(g) => {
                log("Wi-Fi Direct group up");
                said.clear();
                {
                    let mut c = m.lock().unwrap();
                    c.active = true;
                    c.last_err = None;
                }
                cv.notify_all();
                let _ = bssid();
                let f = state_dir().join("wifidirect.dpapi");
                {
                    let mut c = m.lock().unwrap();
                    while g.status() == WiFiDirectAdvertisementPublisherStatus::Started
                        && f.is_file()
                        && want(&c, Instant::now(), !crate::load_devices().is_empty())
                    {
                        let (next, _) = cv.wait_timeout(c, Duration::from_secs(5)).unwrap();
                        c = next;
                    }
                    c.active = false;
                }
                drop(g);
                cv.notify_all();
                log("Wi-Fi Direct group stopped");
            }
            Err(e) => {
                {
                    let mut c = m.lock().unwrap();
                    c.active = false;
                    c.lease_until = None;
                    c.last_err = Some(e.clone());
                }
                cv.notify_all();
                if e != said {
                    log(&e);
                    said = e;
                }
                std::thread::sleep(Duration::from_secs(5));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_getmac_csv_for_wifi_direct() {
        let csv = "\"Wi-Fi\",\"Intel(R) Wi-Fi 6E AX211 160MHz\",\"D0-57-7E-A5-69-AF\",\"\\Device\\Tcpip_{1}\"\n\
                   \"Local Area Connection* 10\",\"Microsoft Wi-Fi Direct Virtual Adapter #2\",\"D2-57-7E-A5-69-AF\",\"\\Device\\Tcpip_{2}\"\n";
        assert_eq!(super::parse_getmac_bssid(csv).as_deref(), Some("d2:57:7e:a5:69:af"));
        let disconnected = "\"Local Area Connection* 10\",\"Microsoft Wi-Fi Direct Virtual Adapter #2\",\"D2-57-7E-A5-69-AF\",\"Media disconnected\"\n";
        assert_eq!(super::parse_getmac_bssid(disconnected), None);
    }
}
