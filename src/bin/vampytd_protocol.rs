#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[path = "../protocol.rs"]
mod protocol;

use protocol::{execute_shell_action, parse_protocol_action, ProtocolAction};
use std::process::Command;

fn launch_cli_download(url: &str) {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|dir| dir.join("vampytd.exe")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| std::path::PathBuf::from("vampytd.exe"));

    #[cfg(target_os = "windows")]
    {
        if Command::new("wt.exe")
            .args(["new-tab", "--title", "VampYTD"])
            .arg(&exe)
            .arg(url)
            .spawn()
            .is_ok()
        {
            return;
        }
        let _ = Command::new("cmd.exe")
            .args(["/c", "start", "VampYTD"])
            .arg(&exe)
            .arg(url)
            .spawn();
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = Command::new("vampytd").arg(url).spawn();
    }
}

fn main() {
    let Some(uri) = std::env::args().nth(1) else {
        return;
    };
    let Some(action) = parse_protocol_action(&uri) else {
        return;
    };

    match action {
        ProtocolAction::Download(url) => launch_cli_download(&url),
        other => execute_shell_action(&other),
    }
}
