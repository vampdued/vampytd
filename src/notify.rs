use std::path::{Path, PathBuf};

/// Structured notification payload for rich Windows 11 toasts (and cross-platform fallback).
#[derive(Debug, Clone, Default)]
pub struct DownloadNotification {
    pub title: String,
    pub body: String,
    pub download_dir: Option<PathBuf>,
    pub output_file: Option<PathBuf>,
    pub hero_image: Option<PathBuf>,
    pub tag: Option<String>,
    pub is_error: bool,
}

impl DownloadNotification {
    pub fn simple(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            ..Default::default()
        }
    }
}

/// Backward-compatible entry point for simple title/body notifications.
#[allow(dead_code)]
pub fn send_notification(title: &str, body: &str) {
    send_download_notification(&DownloadNotification::simple(title, body));
}

/// Sends a rich Windows 11 protocol-activated toast (with Open Folder / Play buttons,
/// app logo, optional hero image, and Notification Center Tag/Group replacement),
/// falling back cleanly to `notify-rust` if PowerShell/WinRT is unavailable.
pub fn send_download_notification(notif: &DownloadNotification) {
    #[cfg(target_os = "windows")]
    {
        let logo = crate::config::app_icon_path();
        let logo_opt = if logo.exists() {
            Some(logo.as_path())
        } else {
            None
        };
        let xml = build_windows_toast_xml(notif, logo_opt);
        if show_windows_toast_xml(&xml, notif.tag.as_deref()).is_ok() {
            return;
        }
        send_fallback_notify_rust(notif, logo_opt);
    }

    #[cfg(not(target_os = "windows"))]
    {
        send_fallback_notify_rust(notif, None);
    }
}

fn send_fallback_notify_rust(notif: &DownloadNotification, icon_path: Option<&Path>) {
    use notify_rust::Notification;
    let mut n = Notification::new();
    n.appname("VampYTD").summary(&notif.title).body(&notif.body);

    #[cfg(target_os = "windows")]
    {
        n.app_id("VampYTD");
        if let Some(icon) = icon_path {
            if let Some(icon_str) = icon.to_str() {
                n.icon(icon_str);
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = icon_path;

    let _ = n.show();
}

/// Escapes XML special characters for safe WinRT Toast XML construction.
pub fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Percent-encodes a UTF-8 string for safe inclusion in a `vampytd://` query parameter or `file:///` URI.
pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            _ => {
                out.push_str(&format!("%{:02X}", byte));
            }
        }
    }
    out
}

/// Percent-decodes a query parameter from a `vampytd://` protocol URI.
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Converts a local filesystem path into a valid `file:///` URI for Windows protocol activation.
pub fn path_to_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let encoded_segments: Vec<String> = raw
        .split('/')
        .map(|seg| {
            // Preserve Windows drive letter colons like `C:`
            if seg.len() == 2 && seg.as_bytes()[0].is_ascii_alphabetic() && seg.as_bytes()[1] == b':'
            {
                seg.to_string()
            } else {
                percent_encode(seg)
            }
        })
        .collect();
    let joined = encoded_segments.join("/");
    if joined.starts_with('/') {
        format!("file://{}", joined)
    } else {
        format!("file:///{}", joined)
    }
}

fn build_protocol_uri(verb: &str, path: &Path) -> String {
    format!(
        "vampytd://{}?path={}",
        verb,
        percent_encode(&path.to_string_lossy())
    )
}

/// Builds a stateless `vampytd://reveal?path=...` URI that highlights a file in Windows Explorer.
pub fn build_reveal_uri(path: &Path) -> String {
    build_protocol_uri("reveal", path)
}

/// Builds a stateless `vampytd://open?path=...` URI that opens a file or folder via the Windows Shell.
pub fn build_open_uri(path: &Path) -> String {
    build_protocol_uri("open", path)
}

/// Builds a Windows 11 ToastGeneric XML payload with protocol-activated action buttons,
/// app logo override, optional hero thumbnail, and error-aware sound.
pub fn build_windows_toast_xml(notif: &DownloadNotification, app_logo: Option<&Path>) -> String {
    let body_launch = notif
        .output_file
        .as_deref()
        .map(build_reveal_uri)
        .or_else(|| notif.download_dir.as_deref().map(build_open_uri));

    let launch_attrs = match body_launch {
        Some(ref uri) => format!(
            " launch=\"{}\" activationType=\"protocol\"",
            escape_xml(uri)
        ),
        None => String::new(),
    };

    let mut visual_inner = String::new();
    visual_inner.push_str(&format!("<text>{}</text>", escape_xml(&notif.title)));
    visual_inner.push_str(&format!("<text>{}</text>", escape_xml(&notif.body)));

    if let Some(logo) = app_logo {
        visual_inner.push_str(&format!(
            "<image placement=\"appLogoOverride\" src=\"{}\"/>",
            escape_xml(&path_to_file_uri(logo))
        ));
    }

    if let Some(ref hero) = notif.hero_image {
        if hero.exists() {
            visual_inner.push_str(&format!(
                "<image placement=\"hero\" src=\"{}\"/>",
                escape_xml(&path_to_file_uri(hero))
            ));
        }
    }

    let mut actions = String::new();
    if let Some(ref file_path) = notif.output_file {
        let play_uri = build_open_uri(file_path);
        let reveal_uri = build_reveal_uri(file_path);
        actions.push_str(&format!(
            "<action content=\"Play\" activationType=\"protocol\" arguments=\"{}\"/>",
            escape_xml(&play_uri)
        ));
        actions.push_str(&format!(
            "<action content=\"Show in Folder\" activationType=\"protocol\" arguments=\"{}\"/>",
            escape_xml(&reveal_uri)
        ));
    } else if let Some(ref dir_path) = notif.download_dir {
        let dir_uri = build_open_uri(dir_path);
        actions.push_str(&format!(
            "<action content=\"Open Folder\" activationType=\"protocol\" arguments=\"{}\"/>",
            escape_xml(&dir_uri)
        ));
    }

    let actions_block = if actions.is_empty() {
        String::new()
    } else {
        format!("<actions>{}</actions>", actions)
    };

    let audio_block = if notif.is_error {
        "<audio src=\"ms-winsoundevent:Notification.Reminder\"/>"
    } else {
        "<audio src=\"ms-winsoundevent:Notification.Default\"/>"
    };

    format!(
        "<toast{launch_attrs}><visual><binding template=\"ToastGeneric\">{visual_inner}</binding></visual>{actions_block}{audio_block}</toast>"
    )
}

#[cfg(any(target_os = "windows", test))]
fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(any(target_os = "windows", test))]
fn encode_utf16le_base64(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    encode_base64(&bytes)
}

#[cfg(any(target_os = "windows", test))]
pub fn build_windows_toast_powershell_script(xml: &str, tag: Option<&str>) -> String {
    // Base64-encode the XML payload so Unicode smart quotes (‘, ’, ‚, ‛) and other
    // PowerShell-significant characters inside titles/paths can never break script parsing.
    let xml_b64 = encode_base64(xml.as_bytes());
    let tag_snippet = match tag {
        Some(t) => {
            let safe_tag: String = t
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .take(16)
                .collect();
            if safe_tag.is_empty() {
                String::new()
            } else {
                format!("$toast.Tag = '{}'; $toast.Group = 'vampytd';", safe_tag)
            }
        }
        None => "$toast.Group = 'vampytd';".to_string(),
    };

    format!(
        "$ErrorActionPreference = 'Stop'; \
         [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null; \
         [Windows.UI.Notifications.ToastNotification, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null; \
         [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null; \
         $xmlStr = [System.Text.Encoding]::UTF8.GetString([System.Convert]::FromBase64String('{xml_b64}')); \
         $xml = New-Object Windows.Data.Xml.Dom.XmlDocument; \
         $xml.LoadXml($xmlStr); \
         $toast = [Windows.UI.Notifications.ToastNotification]::new($xml); \
         {tag_snippet} \
         [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('VampYTD').Show($toast);"
    )
}

#[cfg(target_os = "windows")]
fn show_windows_toast_xml(xml: &str, tag: Option<&str>) -> anyhow::Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x08000000;

    let script = build_windows_toast_powershell_script(xml, tag);
    let encoded = encode_utf16le_base64(&script);
    let status = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-EncodedCommand",
            &encoded,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()?;

    if !status.success() {
        anyhow::bail!("PowerShell WinRT toast failed with status {}", status);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_escape_xml() {
        assert_eq!(
            escape_xml("A & B <\"C\"> 'D'"),
            "A &amp; B &lt;&quot;C&quot;&gt; &apos;D&apos;"
        );
    }

    #[test]
    fn test_percent_encode_decode_roundtrip() {
        let orig = "C:\\Users\\vampdued\\Downloads\\VampYTD\\Video [4K] & Audio (1).mkv";
        let enc = percent_encode(orig);
        assert!(!enc.contains(' '));
        assert!(!enc.contains('&'));
        assert_eq!(percent_decode(&enc), orig);
    }

    #[test]
    fn test_path_to_file_uri() {
        let p = Path::new("C:\\Users\\vampdued\\Downloads\\VampYTD");
        assert_eq!(
            path_to_file_uri(p),
            "file:///C:/Users/vampdued/Downloads/VampYTD"
        );
    }

    #[test]
    fn test_build_windows_toast_xml_with_file_and_logo() {
        let notif = DownloadNotification {
            title: "Download complete".to_string(),
            body: "Test & Clip".to_string(),
            download_dir: Some(PathBuf::from("C:\\Downloads\\VampYTD")),
            output_file: Some(PathBuf::from("C:\\Downloads\\VampYTD\\clip.mkv")),
            hero_image: None,
            tag: Some("abc123".to_string()),
            is_error: false,
        };
        let xml = build_windows_toast_xml(&notif, Some(Path::new("C:\\App\\app-icon.png")));
        assert!(xml.contains("activationType=\"protocol\""));
        assert!(xml.contains("content=\"Play\""));
        assert!(xml.contains("content=\"Show in Folder\""));
        assert!(xml.contains("vampytd://open?path="));
        assert!(xml.contains("vampytd://reveal?path="));
        assert!(xml.contains("Test &amp; Clip"));
        assert!(xml.contains("placement=\"appLogoOverride\""));
    }

    #[test]
    fn test_build_windows_toast_xml_dir_only() {
        let notif = DownloadNotification {
            title: "Series download complete".to_string(),
            body: "2/2 versions saved".to_string(),
            download_dir: Some(PathBuf::from("C:\\Downloads\\VampYTD")),
            output_file: None,
            hero_image: None,
            tag: Some("series".to_string()),
            is_error: false,
        };
        let xml = build_windows_toast_xml(&notif, None);
        assert!(xml.contains("content=\"Open Folder\""));
        assert!(xml.contains("vampytd://open?path="));
        assert!(!xml.contains("content=\"Play\""));
    }

    #[test]
    fn test_powershell_script_isolates_smart_quotes_and_emojis() {
        let notif = DownloadNotification {
            title: "Download complete".to_string(),
            body: "Check In or Check Out? 🧐 | Sharvari’s ‘Ultimate’ 'Challenge'!".to_string(),
            download_dir: Some(PathBuf::from("C:\\Downloads\\VampYTD")),
            output_file: Some(PathBuf::from(
                "C:\\Downloads\\VampYTD\\Check In 🤔 ｜ Sharvari’s [ux-A1LTigN4].mkv",
            )),
            hero_image: None,
            tag: Some("ux-A1LTigN4".to_string()),
            is_error: false,
        };
        let xml = build_windows_toast_xml(&notif, Some(Path::new("C:\\App\\app-icon.png")));
        let script = build_windows_toast_powershell_script(&xml, notif.tag.as_deref());

        // Raw Unicode smart quotes or unescaped XML must not appear inline in the script
        assert!(!script.contains('’'));
        assert!(!script.contains('‘'));
        assert!(!script.contains("Sharvari"));
        assert!(script.contains("FromBase64String('"));
        assert!(script.contains("$toast.Tag = 'ux-A1LTigN4';"));

        let expected_b64 = encode_base64(xml.as_bytes());
        assert!(script.contains(&expected_b64));
    }
}
