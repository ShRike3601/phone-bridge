//! Local Windows toast notifications (file received, pairing, screen share).

use windows::{
    core::HSTRING,
    Data::Xml::Dom::XmlDocument,
    UI::Notifications::{ToastNotification, ToastNotificationManager},
};

// Unpackaged: Windows' own PowerShell entry, so no install-time registration.
const AUMID: &str = r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe";
/// The Store package shows toasts under its own name; the plain install borrows PowerShell's.
fn notifier() -> windows::core::Result<windows::UI::Notifications::ToastNotifier> {
    if crate::packaged() {
        ToastNotificationManager::CreateToastNotifier()
    } else {
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))
    }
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

pub(crate) fn show(title: &str, text: &str) -> windows::core::Result<()> {
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text><text placement="attribution">via Phone Bridge Link</text></binding></visual></toast>"#,
        xml(title),
        xml(text)
    )))?;
    let toast = ToastNotification::CreateToastNotification(&doc)?;
    notifier()?.Show(&toast)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn xml_escapes_and_filters() {
        assert_eq!(super::xml("<b>&\"x\u{7}"), "&lt;b&gt;&amp;&quot;x");
    }
}
