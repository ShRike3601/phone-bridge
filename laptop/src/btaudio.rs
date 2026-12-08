//! The laptop as a Bluetooth speaker (A2DP sink), so it shows up in the phone's own "Media output"
//! switcher. Windows 10 2004+ does this through WinRT `AudioPlaybackConnection`: for every paired
//! Bluetooth device that can send audio we create one and call `StartAsync`, which "configures the
//! system to allow connections from the remote audio source"; the phone then connects when the user
//! picks the laptop in Media output. `OpenAsync` (tray: "Connect phone audio now") makes the laptop
//! connect instead; it is only ever called on the user's click, because it pulls the phone's audio over.
//! Opt-out: the file `bt-audio-off` in the state folder (tray: "Play phone audio on this laptop").

use std::sync::Mutex;

use windows::{
    core::{Ref, HSTRING},
    Devices::Enumeration::*,
    Foundation::TypedEventHandler,
    Media::Audio::*,
};

use crate::{log, state_dir};

/// Running sink: drop it to stop (closes every connection).
pub struct Sink {
    watcher: DeviceWatcher,
}

impl Drop for Sink {
    fn drop(&mut self) {
        let _ = self.watcher.Stop();
        for (_, c) in held().lock().unwrap().drain(..) {
            let _ = c.Close();
        }
    }
}

/// Enabled connections by device id; kept alive here, or Windows forgets them.
fn held() -> &'static Mutex<Vec<(String, AudioPlaybackConnection)>> {
    static H: Mutex<Vec<(String, AudioPlaybackConnection)>> = Mutex::new(Vec::new());
    &H
}

fn enable(id: &HSTRING) -> windows::core::Result<AudioPlaybackConnection> {
    let c = AudioPlaybackConnection::TryCreateFromId(id)?;
    c.StartAsync()?.join()?;
    Ok(c)
}

fn start() -> Result<Sink, String> {
    let e = |e: windows::core::Error| format!("Bluetooth audio: {e}");
    let watcher = DeviceInformation::CreateWatcherAqsFilter(&AudioPlaybackConnection::GetDeviceSelector().map_err(e)?).map_err(e)?;
    watcher
        .Added(&TypedEventHandler::new(|_, d: Ref<DeviceInformation>| {
            if let Some(d) = d.as_ref() {
                let id = d.Id()?;
                match enable(&id) {
                    Ok(c) => {
                        held().lock().unwrap().push((id.to_string(), c));
                        log("bluetooth audio: ready for a paired device"); // never the device name
                    }
                    Err(e) => log(&format!("bluetooth audio: could not enable a device: {e}")),
                }
            }
            Ok(())
        }))
        .map_err(e)?;
    watcher
        .Removed(&TypedEventHandler::new(|_, u: Ref<DeviceInformationUpdate>| {
            if let Some(u) = u.as_ref() {
                let id = u.Id()?.to_string();
                let mut h = held().lock().unwrap();
                if let Some(i) = h.iter().position(|(x, _)| *x == id) {
                    let _ = h.remove(i).1.Close();
                }
            }
            Ok(())
        }))
        .map_err(e)?;
    watcher.Start().map_err(e)?;
    Ok(Sink { watcher })
}

fn off_file() -> std::path::PathBuf {
    state_dir().join("bt-audio-off")
}

pub fn enabled() -> bool {
    !off_file().exists()
}

fn sink() -> &'static Mutex<Option<Sink>> {
    static S: Mutex<Option<Sink>> = Mutex::new(None);
    &S
}

/// Daemon start, and the tray toggle: remembers the choice and starts or stops the sink.
pub fn set_enabled(on: bool) {
    let _ = if on { std::fs::remove_file(off_file()) } else { std::fs::write(off_file(), "") };
    let mut s = sink().lock().unwrap();
    *s = None; // stop the old one first
    if on {
        match start() {
            Ok(x) => *s = Some(x),
            Err(e) => log(&e),
        }
    }
}

/// Tray "Connect phone audio now": the laptop opens the connection to every enabled device in reach.
/// Returns how many opened.
pub fn open_all() -> usize {
    let conns: Vec<_> = held().lock().unwrap().iter().map(|(_, c)| c.clone()).collect();
    conns
        .iter()
        .filter(|c| {
            let r = c.OpenAsync().and_then(|op| op.join()).and_then(|r| r.Status());
            r.is_ok_and(|s| s == AudioPlaybackConnectionOpenResultStatus::Success)
        })
        .count()
}

/// `phone-bridge bt-audio`: names of the paired devices Windows offers, and whether each one could
/// be enabled. Enabling here lasts only while this command runs.
pub fn check() -> Result<(), String> {
    let e = |e: windows::core::Error| format!("Bluetooth audio: {e}");
    let sel = AudioPlaybackConnection::GetDeviceSelector().map_err(e)?;
    let all = DeviceInformation::FindAllAsyncAqsFilter(&sel).map_err(e)?.join().map_err(e)?;
    if all.Size().map_err(e)? == 0 {
        println!("No paired Bluetooth device can send audio here. Pair the phone in Settings > Bluetooth & devices first.");
    }
    for d in all {
        let name = d.Name().map(|n| n.to_string()).unwrap_or_default();
        match d.Id().and_then(|id| enable(&id)) {
            Ok(c) => {
                let _ = c.Close();
                println!("{name}: StartAsync OK");
            }
            Err(x) => println!("{name}: StartAsync failed: {x}"),
        }
    }
    println!("Play phone audio on this laptop: {}", if enabled() { "on" } else { "off (turn on in the tray menu)" });
    Ok(())
}
