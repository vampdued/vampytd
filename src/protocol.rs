use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolAction {
    Reveal(PathBuf),
    Open(PathBuf),
    Download(String),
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

pub fn parse_protocol_action(uri: &str) -> Option<ProtocolAction> {
    let trimmed = uri.trim();
    let lower = trimmed.to_lowercase();
    let rest = if lower.starts_with("vampytd://") {
        &trimmed["vampytd://".len()..]
    } else {
        return None;
    };

    let (verb_raw, query) = rest.split_once('?')?;
    let verb = verb_raw.trim_end_matches('/').to_lowercase();

    let mut path_val: Option<String> = None;
    let mut url_val: Option<String> = None;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            match k.to_lowercase().as_str() {
                "path" => path_val = Some(percent_decode(v)),
                "url" => url_val = Some(percent_decode(v)),
                _ => {}
            }
        }
    }

    match verb.as_str() {
        "reveal" => path_val
            .filter(|p| !p.is_empty())
            .map(|p| ProtocolAction::Reveal(PathBuf::from(p))),
        "open" => path_val
            .filter(|p| !p.is_empty())
            .map(|p| ProtocolAction::Open(PathBuf::from(p))),
        "download" => url_val
            .filter(|u| !u.is_empty())
            .map(ProtocolAction::Download),
        _ => None,
    }
}

/// Formats `explorer.exe`'s `/select,"<path>"` argument with `/select,` unquoted outside quotes.
pub fn format_explorer_select_raw_arg(path: &Path) -> String {
    let clean = path.to_string_lossy().replace('"', "");
    format!("/select,\"{}\"", clean)
}

/// Executes `Reveal` or `Open` shell actions without blocking on the spawned UI window.
pub fn execute_shell_action(action: &ProtocolAction) {
    match action {
        ProtocolAction::Reveal(path) => {
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                let mut cmd = std::process::Command::new("explorer.exe");
                if path.is_file() {
                    cmd.raw_arg(format_explorer_select_raw_arg(path));
                } else if path.exists() {
                    cmd.arg(path);
                } else if let Some(parent) = path.parent().filter(|p| p.exists()) {
                    cmd.arg(parent);
                } else {
                    cmd.arg(path);
                }
                let _ = cmd.spawn();
            }
            #[cfg(not(target_os = "windows"))]
            {
                let target = if path.is_file() {
                    path.parent().unwrap_or(path)
                } else {
                    path.as_path()
                };
                println!("Reveal: {}", target.display());
            }
        }
        ProtocolAction::Open(path) => {
            #[cfg(target_os = "windows")]
            {
                let mut cmd = std::process::Command::new("explorer.exe");
                if path.exists() {
                    cmd.arg(path);
                } else if let Some(parent) = path.parent().filter(|p| p.exists()) {
                    cmd.arg(parent);
                } else {
                    cmd.arg(path);
                }
                let _ = cmd.spawn();
            }
            #[cfg(not(target_os = "windows"))]
            {
                println!("Open: {}", path.display());
            }
        }
        ProtocolAction::Download(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_protocol_action_reveal_open_download() {
        let reveal = parse_protocol_action(
            "vampytd://reveal?path=C%3A%5CUsers%5Cme%5CDownloads%5CVampYTD%5Cclip.mkv",
        );
        assert_eq!(
            reveal,
            Some(ProtocolAction::Reveal(PathBuf::from(
                "C:\\Users\\me\\Downloads\\VampYTD\\clip.mkv"
            )))
        );

        let open = parse_protocol_action("vampytd://open/?path=C%3A%5CDownloads");
        assert_eq!(
            open,
            Some(ProtocolAction::Open(PathBuf::from("C:\\Downloads")))
        );

        let dl = parse_protocol_action(
            "vampytd://download?url=https%3A%2F%2Fyoutu.be%2FdQw4w9WgXcQ",
        );
        assert_eq!(
            dl,
            Some(ProtocolAction::Download(
                "https://youtu.be/dQw4w9WgXcQ".to_string()
            ))
        );

        assert_eq!(parse_protocol_action("https://example.com"), None);
    }

    #[test]
    fn test_format_explorer_select_raw_arg() {
        let arg = format_explorer_select_raw_arg(Path::new(
            "C:\\Users\\vampdued\\Downloads\\VampYTD\\Shut Up & Bounce, Shilpa [401+251].mkv",
        ));
        assert!(arg.starts_with("/select,\"C:\\Users\\"));
        assert!(arg.ends_with(".mkv\""));
    }
}
