//! USB link: when a phone with USB debugging is plugged in, `adb reverse` makes the phone's
//! 127.0.0.1:<port> reach this daemon through the cable. Same TLS + token as Wi-Fi; the cable
//! only carries the bytes, faster and with no radio. Needs the Android platform-tools (adb).

use std::{
    collections::HashSet,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::Command,
    time::Duration,
};

const NO_WINDOW: u32 = 0x0800_0000;

fn adb() -> Option<PathBuf> {
    let sdk = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
        .iter()
        .filter_map(|v| std::env::var_os(v).map(PathBuf::from))
        .chain(std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Android").join("Sdk")));
    sdk.map(|s| s.join("platform-tools").join("adb.exe"))
        .find(|p| p.is_file())
        .or_else(|| std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join("adb.exe")).find(|p| p.is_file())))
}

/// Serials of attached phones that trust this laptop ("device" state; not "unauthorized").
fn ready_serials(adb_devices_output: &str) -> HashSet<String> {
    adb_devices_output
        .lines()
        .skip(1)
        .filter_map(|l| l.split_once('\t'))
        .filter(|(_, state)| state.trim() == "device")
        .map(|(s, _)| s.to_string())
        .collect()
}

/// Runs forever on its own thread: every 2 s, makes sure every plugged-in phone has the tunnel.
/// Checks the tunnel itself, not just the device list: an adb restart or a quick replug drops
/// tunnels while the phone still shows as attached.
pub fn watch(port: u16) {
    let Some(adb) = adb() else {
        crate::log("USB link off: adb (Android platform-tools) not found");
        return;
    };
    let run = |args: &[&str]| Command::new(&adb).args(args).creation_flags(NO_WINDOW).output().ok();
    let spec = format!("tcp:{port}");
    loop {
        let devices = run(&["devices"]).map(|o| ready_serials(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default();
        for s in &devices {
            let has = run(&["-s", s, "reverse", "--list"]).is_some_and(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("{spec} {spec}")));
            if !has {
                let ok = run(&["-s", s, "reverse", &spec, &spec]).is_some_and(|o| o.status.success());
                crate::log(if ok { "USB link ready" } else { "USB link: adb reverse failed" });
            }
        }
        std::thread::sleep(Duration::from_secs(if devices.is_empty() { 6 } else { 2 }));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_trusted_devices() {
        let out = "List of devices attached\nAAA\tdevice\nBBB\tunauthorized\nemulator-5554\tdevice\n\n";
        let mut s: Vec<_> = super::ready_serials(out).into_iter().collect();
        s.sort();
        assert_eq!(s, ["AAA", "emulator-5554"]);
    }
}
