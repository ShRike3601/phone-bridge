//! Phone notifications (opt-in on the phone) as Windows toasts with Reply and Dismiss. The answer
//! goes back to the phone that sent the notification as a `reply`/`dismiss` line on its `GET /events`
//! stream; the phone fills in the notification's own reply action (RemoteInput), so any messaging
//! app works without SMS permissions. Phone Bridge never logs or saves content or replies; Windows keeps a
//! shown toast in its own notification history until it is removed (phone dismissed it) or the laptop restarts.
//! Notifications an app marks secret (VISIBILITY_SECRET) are never sent.

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use axum::{http::StatusCode, Extension, Json};
use futures_util::Stream;
use serde::Deserialize;
use tokio::sync::broadcast;
use windows::{
    core::{IInspectable, Interface, Ref, HSTRING},
    Data::Xml::Dom::XmlDocument,
    Foundation::{IPropertyValue, TypedEventHandler},
    UI::Notifications::{ToastActivatedEventArgs, ToastNotification, ToastNotificationManager},
};

// Unpackaged: Windows' own PowerShell entry, so no install-time registration.
const AUMID: &str = r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe";
/// The Store package shows toasts under its own name; the plain install borrows PowerShell's.
fn notifier() -> windows::core::Result<windows::UI::Notifications::ToastNotifier> {
    if crate::packaged() { ToastNotificationManager::CreateToastNotifier() } else { ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID)) }
}
const GROUP: &str = "phone";
const KEEP: usize = 50;

struct Shown {
    _toast: ToastNotification, // kept alive: its Activated handler only fires while we hold it
    content: u64,
    order: u64,
}

fn shown() -> &'static Mutex<(HashMap<String, Shown>, u64)> {
    static S: OnceLock<Mutex<(HashMap<String, Shown>, u64)>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// (phone's token hash, event line) for the phone's `GET /events` stream.
fn out() -> &'static broadcast::Sender<(String, String)> {
    static S: OnceLock<broadcast::Sender<(String, String)>> = OnceLock::new();
    S.get_or_init(|| broadcast::channel(64).0)
}

/// Reply/dismiss lines for one phone, merged into its `GET /events` stream.
pub fn lines_for(phone: String) -> impl Stream<Item = String> {
    futures_util::stream::unfold((out().subscribe(), phone), |(mut rx, phone)| async move {
        loop {
            match rx.recv().await {
                Ok((p, l)) if p == phone => return Some((l, (rx, phone))),
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    })
}

/// Keeps a value on one event line: `\` `\n` `\r` `\t` become `\\` `\n` `\r` `\t`.
fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c => o.push(c),
        }
    }
    o
}

fn xml(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .take(1000)
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn tag(key: &str) -> HSTRING {
    HSTRING::from(&crate::hash(key)[..16]) // toast tags are short; the phone's key can be long
}

#[derive(Deserialize)]
pub struct PhoneNote {
    app: String,
    title: String,
    text: String,
    #[serde(default)]
    key: String,
    #[serde(default, rename = "canReply")]
    can_reply: bool,
}

/// A notification mirrored from the phone.
pub async fn posted(Extension(who): Extension<crate::Caller>, Json(n): Json<PhoneNote>) -> StatusCode {
    let title = if n.title.is_empty() { n.app.clone() } else { format!("{} · {}", n.app, n.title) };
    let content = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&title, &n.text, n.can_reply).hash(&mut h);
        h.finish()
    };
    let key = (!n.key.is_empty()).then(|| n.key.clone());
    if let Some(k) = &key {
        // Messaging apps repost the same notification (e.g. after a reply): don't pop it up again.
        if shown().lock().unwrap().0.get(k).is_some_and(|s| s.content == content) {
            return StatusCode::OK;
        }
    }
    match show(&title, &n.text, key.as_deref().map(|k| (k, who.0.as_str(), n.can_reply))) {
        Ok(t) => {
            if let (Some(k), Some(toast)) = (key, t) {
                let mut s = shown().lock().unwrap();
                s.1 += 1;
                let order = s.1;
                s.0.insert(k, Shown { _toast: toast, content, order });
                if s.0.len() > KEEP {
                    let old = s.0.iter().min_by_key(|(_, v)| v.order).map(|(k, _)| k.clone()).unwrap();
                    s.0.remove(&old);
                }
            }
            crate::log("phone notification shown"); // never log the content
            StatusCode::OK
        }
        Err(e) => {
            crate::log(&format!("phone notification toast failed: {e}"));
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

/// `Some((key, phone, can_reply))` adds Dismiss (and Reply) buttons that answer that phone.
pub(crate) fn show(title: &str, text: &str, reply_to: Option<(&str, &str, bool)>) -> windows::core::Result<Option<ToastNotification>> {
    let actions = match reply_to {
        Some((_, _, true)) => r#"<actions><input id="reply" type="text" placeHolderContent="Reply"/><action content="Send" arguments="reply" hint-inputId="reply"/><action content="Dismiss" arguments="dismiss"/></actions>"#,
        Some(_) => r#"<actions><action content="Dismiss" arguments="dismiss"/></actions>"#,
        None => "",
    };
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text><text placement="attribution">via Phone Bridge Link</text></binding></visual>{actions}</toast>"#,
        xml(title),
        xml(text)
    )))?;
    let toast = ToastNotification::CreateToastNotification(&doc)?;
    if reply_to.is_some() {
        toast.SetExpiresOnReboot(true)?; // phone content leaves Windows' notification history at restart at the latest
    }
    let Some((key, phone, _)) = reply_to else {
        notifier()?.Show(&toast)?;
        return Ok(None);
    };
    toast.SetTag(&tag(key))?;
    toast.SetGroup(&HSTRING::from(GROUP))?;
    let (key, phone) = (key.to_string(), phone.to_string());
    toast.Activated(&TypedEventHandler::new(move |_, a: Ref<IInspectable>| {
        let Some(a) = a.as_ref().and_then(|a| a.cast::<ToastActivatedEventArgs>().ok()) else { return Ok(()) };
        let line = match a.Arguments()?.to_string().as_str() {
            "reply" => {
                let text = a.UserInput()?.Lookup(&HSTRING::from("reply"))?.cast::<IPropertyValue>()?.GetString()?.to_string();
                if text.trim().is_empty() {
                    return Ok(());
                }
                format!("reply {}\t{}", escape(&key), escape(&text))
            }
            "dismiss" => format!("dismiss {}", escape(&key)),
            _ => return Ok(()), // a click on the toast itself
        };
        let _ = out().send((phone.clone(), line));
        crate::log("phone notification answered from the laptop"); // never the text
        Ok(())
    }))?;
    notifier()?.Show(&toast)?;
    Ok(Some(toast))
}

#[derive(Deserialize)]
pub struct Removed {
    key: String,
}

/// The phone's notification went away (read, answered or dismissed there): drop its toast too.
pub async fn removed(Json(r): Json<Removed>) -> StatusCode {
    shown().lock().unwrap().0.remove(&r.key);
    let _ = ToastNotificationManager::History().and_then(|h| if crate::packaged() { h.RemoveGroupedTag(&tag(&r.key), &HSTRING::from(GROUP)) } else { h.RemoveGroupedTagWithId(&tag(&r.key), &HSTRING::from(GROUP), &HSTRING::from(AUMID)) });
    StatusCode::OK
}

#[cfg(test)]
mod tests {
    #[test]
    fn escape_keeps_one_line() {
        assert_eq!(super::escape("a\tb\nc\\d\re"), "a\\tb\\nc\\\\d\\re");
        assert_eq!(super::escape("héllo 👋"), "héllo 👋");
        assert_eq!(super::xml("<b>&\"x\u{7}"), "&lt;b&gt;&amp;&quot;x");
    }
}
