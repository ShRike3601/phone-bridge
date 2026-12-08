//! Wi-Fi Direct link: the laptop hosts its own Wi-Fi network (an autonomous Wi-Fi Direct group in
//! "legacy" mode, i.e. a WPA2 access point any phone can join with SSID + passphrase) while it stays
//! on the home router. The phone joins it only for Phone Bridge traffic, so the link works with no
//! router at all. Same TLS + token as every other link.

use std::{
    fs,
    sync::{Arc, Mutex},
    time::Duration,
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

/// A phone was unpaired: a new passphrase, so it can't join this laptop's group any more. The group
/// restarts with it; phones still paired use Wi-Fi until they pair again.
pub fn forget() {
    let _ = fs::remove_file(state_dir().join("wifidirect.dpapi"));
}

/// Runs forever on its own thread: keeps the group up, restarting it if Windows aborts it
/// (Wi-Fi turned off, sleep, Mobile hotspot switched on).
pub fn watch() {
    let mut said = String::new();
    loop {
        // Only while a phone is paired: no "DIRECT-PB-…" beacon from a laptop nobody connects to.
        if crate::load_devices().is_empty() {
            std::thread::sleep(Duration::from_secs(30));
            continue;
        }
        let c = match creds() {
            Ok(c) => c,
            Err(e) => return log(&format!("Wi-Fi Direct off: {e}")),
        };
        match start(&c) {
            Ok(g) => {
                log("Wi-Fi Direct group up");
                said.clear();
                let f = state_dir().join("wifidirect.dpapi");
                while g.status() == WiFiDirectAdvertisementPublisherStatus::Started && f.is_file() && !crate::load_devices().is_empty() {
                    std::thread::sleep(Duration::from_secs(10));
                }
                log("Wi-Fi Direct group stopped; restarting");
            }
            Err(e) if e != said => {
                log(&e);
                said = e;
            }
            Err(_) => {}
        }
        std::thread::sleep(Duration::from_secs(30));
    }
}
