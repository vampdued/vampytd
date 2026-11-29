use anyhow::{Context, Result};
use regex::Regex;
use std::io::{self, Read, Write};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::OnceLock;

/// Typed exit classification for a subprocess run so callers can distinguish
/// normal stream failures from user cancellation (`Ctrl+C`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOutcome {
    Completed,
    Failed(Option<i32>),
    Interrupted,
}

/// Windows `STATUS_CONTROL_C_EXIT` (`0xC000013A`) represented as signed `i32`.
const WINDOWS_CTRL_C_EXIT_CODE: i32 = -1073741510;

/// Classifies an exit code + optional Unix termination signal into a `RunOutcome`.
pub fn classify_exit_code(code: Option<i32>, signal: Option<i32>) -> RunOutcome {
    if matches!(signal, Some(2)) {
        return RunOutcome::Interrupted;
    }
    match code {
        Some(0) => RunOutcome::Completed,
        Some(130) | Some(WINDOWS_CTRL_C_EXIT_CODE) => RunOutcome::Interrupted,
        other => RunOutcome::Failed(other),
    }
}

/// Classifies a platform `ExitStatus` into a `RunOutcome`.
pub fn classify_exit_status(status: ExitStatus) -> RunOutcome {
    if status.success() {
        return RunOutcome::Completed;
    }
    #[cfg(unix)]
    let signal = {
        use std::os::unix::process::ExitStatusExt;
        status.signal()
    };
    #[cfg(not(unix))]
    let signal: Option<i32> = None;

    classify_exit_code(status.code(), signal)
}

pub fn execute_with_colorizer(mut cmd: Command) -> Result<RunOutcome> {
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    // Force progress output from yt-dlp even when stdout is piped
    cmd.arg("--progress");

    let mut child = cmd.spawn().context("Failed to spawn yt-dlp process")?;

    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();

    let out_thread = std::thread::spawn(move || {
        process_stream(stdout);
    });

    let err_thread = std::thread::spawn(move || {
        process_stream(stderr);
    });

    let _ = out_thread.join();
    let _ = err_thread.join();

    let status = child
        .wait()
        .context("Failed to wait on yt-dlp child process")?;
    let outcome = classify_exit_status(status);
    if outcome == RunOutcome::Completed {
        println!("\n\x1b[32;1m✔ Download complete\x1b[0m\n");
    }
    Ok(outcome)
}

fn progress_regex() -> &'static Option<Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(\d+\.?\d*%)(\s+of\s+[^\s]+)?(\s+at\s+[^\s]+)?(\s+ETA\s+[^\s]+)?").ok()
    })
}

fn aria2_regex() -> &'static Option<Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"\[#([a-f0-9]+)\s+([^\(]+)\((\d+%\))\s+(CN:\d+)\s+(DL:[^\s\]]+)(\s+ETA:[^\s\]]+)?\]",
        )
        .ok()
    })
}

fn process_stream<R: Read>(mut reader: R) {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];

    loop {
        match reader.read(&mut byte) {
            Ok(0) => {
                if !buf.is_empty() {
                    let line = String::from_utf8_lossy(&buf);
                    emit_line(&line, b'\n');
                }
                break;
            }
            Ok(_) => {
                let b = byte[0];
                if b == b'\r' || b == b'\n' {
                    let line = String::from_utf8_lossy(&buf);
                    emit_line(&line, b);
                    buf.clear();
                } else {
                    buf.push(b);
                }
            }
            Err(_) => break,
        }
    }
}

/// Pure line formatter: returns `None` for empty or noise-filtered lines,
/// or `Some((colorized_text, is_live_progress))` for lines that should be rendered.
pub fn format_colorized_line(line: &str) -> Option<(String, bool)> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Noise filtering: hide internal player API chatter
    if trimmed.contains("samsung player API")
        || trimmed.contains("visionos player API")
        || trimmed.contains("Downloading player ")
        || trimmed.contains("Downloading m3u8 information")
    {
        return None;
    }

    // In-place aria2c live progress bar update
    if trimmed.starts_with("[#") && (trimmed.contains("CN:") || trimmed.contains("DL:")) {
        let mut colorized = trimmed.to_string();
        if let Some(ref re) = aria2_regex() {
            if let Some(caps) = re.captures(trimmed) {
                if let Some(gid) = caps.get(1) {
                    let colored_gid = format!("\x1b[35;1m[#aria2:{}]\x1b[0m", gid.as_str());
                    let full_tag = format!("[#{}]", gid.as_str());
                    colorized = colorized.replace(&full_tag, &colored_gid);
                }
                if let Some(pct) = caps.get(3) {
                    let colored_pct = format!("\x1b[36;1m{}\x1b[0m", pct.as_str());
                    colorized = colorized.replace(pct.as_str(), &colored_pct);
                }
                if let Some(cn) = caps.get(4) {
                    let colored_cn = format!("\x1b[33;1m{}\x1b[0m", cn.as_str());
                    colorized = colorized.replace(cn.as_str(), &colored_cn);
                }
                if let Some(dl) = caps.get(5) {
                    let colored_dl = format!("\x1b[92;1m{}\x1b[0m", dl.as_str());
                    colorized = colorized.replace(dl.as_str(), &colored_dl);
                }
                if let Some(eta) = caps.get(6) {
                    let colored_eta = format!("\x1b[33;1m{}\x1b[0m", eta.as_str().trim());
                    colorized = colorized.replace(eta.as_str().trim(), &colored_eta);
                }
            }
        }
        return Some((colorized, true));
    }

    // In-place live progress bar update from yt-dlp native
    if trimmed.starts_with("[download]") && trimmed.contains('%') {
        let mut colorized = trimmed.to_string();
        colorized = colorized.replacen("[download]", "\x1b[32;1m[download]\x1b[0m", 1);

        if let Some(ref re) = progress_regex() {
            if let Some(caps) = re.captures(trimmed) {
                if let Some(pct) = caps.get(1) {
                    let colored_pct = format!("\x1b[36;1m{}\x1b[0m", pct.as_str());
                    colorized = colorized.replace(pct.as_str(), &colored_pct);
                }
                if let Some(speed) = caps.get(3) {
                    let colored_speed = format!("\x1b[92;1m{}\x1b[0m", speed.as_str());
                    colorized = colorized.replace(speed.as_str(), &colored_speed);
                }
                if let Some(eta) = caps.get(4) {
                    let colored_eta = format!("\x1b[33;1m{}\x1b[0m", eta.as_str());
                    colorized = colorized.replace(eta.as_str(), &colored_eta);
                }
            }
        }
        return Some((colorized, true));
    }

    // Tag and milestone colorization
    let mut out = trimmed.to_string();

    if out.starts_with("[youtube]") {
        out = out.replacen("[youtube]", "\x1b[31;1m[youtube]\x1b[0m", 1);
    } else if out.starts_with("[info]") {
        out = out.replacen("[info]", "\x1b[36;1m[info]\x1b[0m", 1);
    } else if out.starts_with("[download]") {
        out = out.replacen("[download]", "\x1b[32;1m[download]\x1b[0m", 1);
    } else if out.starts_with("[ThumbnailsConvertor]") {
        out = out.replacen("[ThumbnailsConvertor]", "\x1b[35;1m[Thumbnail]\x1b[0m", 1);
    } else if out.starts_with("[Merger]") {
        out = out.replacen("[Merger]", "\x1b[35;1m[Merger]\x1b[0m", 1);
    } else if out.starts_with("[Metadata]") {
        out = out.replacen("[Metadata]", "\x1b[35;1m[Metadata]\x1b[0m", 1);
    } else if out.starts_with("WARNING:") {
        out = out.replacen("WARNING:", "\x1b[33;1mWARNING:\x1b[0m", 1);
    } else if out.starts_with("ERROR:") {
        out = out.replacen("ERROR:", "\x1b[91;1mERROR:\x1b[0m", 1);
    } else if out.starts_with("Deleting original file") {
        out = format!("\x1b[2m{}\x1b[0m", out);
    }

    // Highlight Destination path
    if out.contains("Destination: ") {
        out = out.replace("Destination: ", "Destination: \x1b[34;1m");
        out.push_str("\x1b[0m");
    }

    Some((out, false))
}

fn emit_line(line: &str, delimiter: u8) {
    let Some((formatted, is_progress)) = format_colorized_line(line) else {
        return;
    };

    if delimiter == b'\r' {
        print!("\r\x1b[2K{}", formatted);
        let _ = io::stdout().flush();
    } else if is_progress {
        println!("\r\x1b[2K{}", formatted);
    } else {
        println!("{}", formatted);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_classify_exit_code() {
        assert_eq!(classify_exit_code(Some(0), None), RunOutcome::Completed);
        assert_eq!(classify_exit_code(Some(1), None), RunOutcome::Failed(Some(1)));
        assert_eq!(classify_exit_code(None, None), RunOutcome::Failed(None));
        assert_eq!(classify_exit_code(Some(130), None), RunOutcome::Interrupted);
        assert_eq!(
            classify_exit_code(Some(WINDOWS_CTRL_C_EXIT_CODE), None),
            RunOutcome::Interrupted
        );
        assert_eq!(classify_exit_code(None, Some(2)), RunOutcome::Interrupted);
    }

    #[test]
    fn test_format_colorized_line_filters_noise() {
        assert!(format_colorized_line("").is_none());
        assert!(format_colorized_line("   ").is_none());
        assert!(format_colorized_line("[youtube] Fetching samsung player API").is_none());
        assert!(format_colorized_line("[info] Downloading m3u8 information").is_none());
    }

    #[test]
    fn test_format_colorized_line_progress_and_tags() {
        let (line, is_prog) =
            format_colorized_line("[download]  42.5% of 83.20MiB at 12.40MiB/s ETA 00:04")
                .expect("Should format progress line");
        assert!(is_prog);
        assert!(line.contains("\x1b[32;1m[download]\x1b[0m"));
        assert!(line.contains("\x1b[36;1m42.5%\x1b[0m"));

        let (dest, is_prog2) =
            format_colorized_line("[download] Destination: video.mkv").unwrap();
        assert!(!is_prog2);
        assert!(dest.contains("Destination: \x1b[34;1mvideo.mkv\x1b[0m"));
    }
}
