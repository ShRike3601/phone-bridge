//! Desktop integration: clipboard both ways (only when the phone asks) and the laptop's name
//! (phone notifications: `notes.rs`). Uses Windows' own clip.exe / PowerShell, so no extra dependency.

use std::{
    io::Write,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};

use axum::{http::StatusCode, Json};

const NO_WINDOW: u32 = 0x0800_0000;

/// Phone → laptop clipboard.
pub async fn clip_set(text: String) -> StatusCode {
    if text.len() > 1 << 20 {
        return StatusCode::PAYLOAD_TOO_LARGE;
    }
    let r = tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        // Text goes through stdin, never the command line, so nothing in it is ever run.
        // (clip.exe mangles non-ASCII text, hence Set-Clipboard.)
        let mut c = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", "[Console]::InputEncoding=[Text.Encoding]::UTF8; Set-Clipboard -Value ([Console]::In.ReadToEnd())"])
            .stdin(Stdio::piped())
            .creation_flags(NO_WINDOW)
            .spawn()?;
        c.stdin.take().expect("piped").write_all(text.as_bytes())?;
        c.wait()?;
        Ok(())
    })
    .await;
    match r {
        Ok(Ok(())) => {
            crate::log("clipboard set from phone");
            StatusCode::OK
        }
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// Laptop → phone clipboard.
pub async fn clip_get() -> Result<String, StatusCode> {
    let out = tokio::task::spawn_blocking(|| {
        Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-Clipboard -Raw"])
            .creation_flags(NO_WINDOW)
            .output()
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    crate::log("clipboard sent to phone");
    // PowerShell 5 prefixes UTF-8 output with a BOM; drop it.
    Ok(String::from_utf8_lossy(&out.stdout).trim_start_matches('\u{feff}').trim_end_matches(['\r', '\n']).to_string())
}

/// The laptop's friendly name for the phone's home screen, e.g. "MSI Crosshair 16 HX AI".
/// Read once from WMI (Win32_ComputerSystem) and cached; falls back to the computer name.
pub async fn info() -> Json<serde_json::Value> {
    static NAME: tokio::sync::OnceCell<String> = tokio::sync::OnceCell::const_new();
    let host = std::env::var("COMPUTERNAME").unwrap_or_default();
    let name = NAME
        .get_or_init(|| async {
            let out = tokio::task::spawn_blocking(|| {
                Command::new("powershell")
                    .args(["-NoProfile", "-NonInteractive", "-Command", "$c = Get-CimInstance Win32_ComputerSystem; $c.Manufacturer; $c.Model"])
                    .creation_flags(NO_WINDOW)
                    .output()
            })
            .await;
            let text = match out {
                Ok(Ok(o)) => String::from_utf8_lossy(&o.stdout).into_owned(),
                _ => String::new(),
            };
            let mut l = text.lines().map(str::trim);
            let n = friendly_name(l.next().unwrap_or(""), l.next().unwrap_or(""));
            if n.is_empty() { std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into()) } else { n }
        })
        .await;
    Json(serde_json::json!({
        "name": name,
        "host": host,
        "latestAndroidCode": crate::LATEST_ANDROID_CODE,
        "latestAndroidVersion": crate::LATEST_ANDROID_VERSION,
        "androidUpdateUrl": crate::ANDROID_APK_URL,
    }))
}

/// "Micro-Star International Co., Ltd." + "Crosshair 16 HX AI D2XWFKG" → "MSI Crosshair 16 HX AI".
/// Empty when the firmware has no real name (the caller falls back to the computer name).
fn friendly_name(maker: &str, model: &str) -> String {
    let filler = |s: &str| ["", "to be filled by o.e.m.", "system manufacturer", "system product name", "default string"].contains(&s.trim().to_lowercase().as_str());
    if filler(maker) && filler(model) {
        return String::new();
    }
    let m = maker.trim().to_lowercase();
    let maker = if filler(maker) {
        String::new()
    } else {
        [("micro-star", "MSI"), ("hewlett-packard", "HP"), ("hp", "HP"), ("asustek", "ASUS"), ("lenovo", "Lenovo"), ("dell", "Dell"), ("acer", "Acer")]
            .iter()
            .find(|(k, _)| m.starts_with(k))
            .map(|(_, v)| v.to_string())
            .unwrap_or_else(|| maker.trim().to_string())
    };
    let mut words: Vec<&str> = if filler(model) { vec![] } else { model.split_whitespace().collect() };
    // Trailing SKU code: only capitals and digits, both present, 5+ chars (D2XWFKG).
    let sku = |w: &str| {
        w.len() >= 5
            && w.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            && w.chars().any(|c| c.is_ascii_digit())
            && w.chars().any(|c| c.is_ascii_uppercase())
    };
    if words.len() > 1 && sku(words[words.len() - 1]) {
        words.pop();
    }
    let model = words.join(" ");
    // Some makers repeat themselves in the model ("HP Pavilion …"): don't say it twice.
    if maker.is_empty() || model.to_lowercase().starts_with(&maker.to_lowercase()) {
        model
    } else if model.is_empty() {
        maker
    } else {
        format!("{maker} {model}")
    }
}

#[cfg(test)]
mod tests {
    use super::friendly_name as f;

    #[test]
    fn friendly_names() {
        assert_eq!(f("Micro-Star International Co., Ltd.", "Crosshair 16 HX AI D2XWFKG"), "MSI Crosshair 16 HX AI");
        assert_eq!(f("Hewlett-Packard", "HP Pavilion Laptop 15"), "HP Pavilion Laptop 15");
        assert_eq!(f("ASUSTeK COMPUTER INC.", "ROG Strix G16 G614JV"), "ASUS ROG Strix G16");
        assert_eq!(f("LENOVO", "82RB"), "Lenovo 82RB");
        assert_eq!(f("Dell Inc.", "XPS 15 9520"), "Dell XPS 15 9520");
        assert_eq!(f("To be filled by O.E.M.", "To be filled by O.E.M."), "");
    }
}
