use anyhow::{Context, Result};
use regex::Regex;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// Typed exit classification for a subprocess run so callers can distinguish
/// normal stream failures from user cancellation (`Ctrl+C`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOutcome {
    Completed,
    Failed(Option<i32>),
    Interrupted,
}

/// Windows Terminal / ConEmu OSC 9;4 taskbar & tab progress states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Osc94State {
    Hidden,
    Normal(u8),
    Error(u8),
    Indeterminate,
}

/// Formats an `OSC 9;4` escape sequence supported by Windows Terminal (tab ring + taskbar bar).
pub fn format_osc94(state: Osc94State) -> String {
    match state {
        Osc94State::Hidden => "\x1b]9;4;0;0\x07".to_string(),
        Osc94State::Normal(pct) => format!("\x1b]9;4;1;{}\x07", pct.min(100)),
        Osc94State::Error(pct) => format!("\x1b]9;4;2;{}\x07", pct.min(100)),
        Osc94State::Indeterminate => "\x1b]9;4;3;0\x07".to_string(),
    }
}

fn emit_osc94(state: Osc94State) {
    print!("{}", format_osc94(state));
    let _ = io::stdout().flush();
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

/// Result of running a colorized `yt-dlp` subprocess, including the last detected output file path
/// and whether `yt-dlp` reported a fatal subtitle download error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunResult {
    pub outcome: RunOutcome,
    pub output_path: Option<PathBuf>,
    pub subtitle_error: bool,
}

/// Returns `true` if a `yt-dlp` output line reports a fatal subtitle download error.
pub fn is_subtitle_error_line(line: &str) -> bool {
    let trimmed = line.trim();
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("error:")
        && (lower.contains("unable to download video subtitles")
            || lower.contains("unable to download subtitle"))
}

pub fn execute_with_colorizer_capture(mut cmd: Command) -> Result<RunResult> {
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    // Force progress output from yt-dlp even when stdout is piped
    cmd.arg("--progress");

    let mut child = cmd.spawn().context("Failed to spawn yt-dlp process")?;

    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();

    let last_osc = Arc::new(Mutex::new(None::<Osc94State>));
    let captured_path = Arc::new(Mutex::new(None::<PathBuf>));
    let has_subtitle_error = Arc::new(AtomicBool::new(false));

    let out_osc = Arc::clone(&last_osc);
    let out_path = Arc::clone(&captured_path);
    let out_sub_err = Arc::clone(&has_subtitle_error);
    let out_thread = std::thread::spawn(move || {
        process_stream(stdout, out_osc, out_path, out_sub_err);
    });

    let err_osc = Arc::clone(&last_osc);
    let err_path = Arc::clone(&captured_path);
    let err_sub_err = Arc::clone(&has_subtitle_error);
    let err_thread = std::thread::spawn(move || {
        process_stream(stderr, err_osc, err_path, err_sub_err);
    });

    let _ = out_thread.join();
    let _ = err_thread.join();

    let status = child
        .wait()
        .context("Failed to wait on yt-dlp child process")?;
    let outcome = classify_exit_status(status);
    match outcome {
        RunOutcome::Completed => {
            emit_osc94(Osc94State::Hidden);
            println!("\n\x1b[32;1m✔ Download complete\x1b[0m\n");
        }
        RunOutcome::Interrupted => {
            emit_osc94(Osc94State::Hidden);
        }
        RunOutcome::Failed(_) => {
            emit_osc94(Osc94State::Error(100));
        }
    }

    let output_path = captured_path.lock().ok().and_then(|g| g.clone());
    let subtitle_error = has_subtitle_error.load(Ordering::Relaxed);
    Ok(RunResult {
        outcome,
        output_path,
        subtitle_error,
    })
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

/// Extracts an integer percentage (`0..=100`) from a `yt-dlp` or `aria2c` progress line.
pub fn extract_progress_pct(line: &str) -> Option<u8> {
    let trimmed = line.trim();
    if trimmed.starts_with("[#") && (trimmed.contains("CN:") || trimmed.contains("DL:")) {
        if let Some(ref re) = aria2_regex() {
            if let Some(caps) = re.captures(trimmed) {
                if let Some(pct_match) = caps.get(3) {
                    let digits = pct_match.as_str().trim_end_matches(&['%', ')'][..]);
                    if let Ok(val) = digits.parse::<f64>() {
                        return Some(val.round().clamp(0.0, 100.0) as u8);
                    }
                }
            }
        }
        return None;
    }

    if trimmed.starts_with("[download]") && trimmed.contains('%') {
        if let Some(ref re) = progress_regex() {
            if let Some(caps) = re.captures(trimmed) {
                if let Some(pct_match) = caps.get(1) {
                    let digits = pct_match.as_str().trim_end_matches('%');
                    if let Ok(val) = digits.parse::<f64>() {
                        return Some(val.round().clamp(0.0, 100.0) as u8);
                    }
                }
            }
        }
    }

    None
}

/// Extracts a downloaded or merged output file path from `yt-dlp` stdout milestones.
pub fn extract_output_path(line: &str) -> Option<PathBuf> {
    let trimmed = line.trim();

    if let Some(rest) = trimmed.strip_prefix("[Merger] Merging formats into \"") {
        if let Some(path) = rest.strip_suffix('"') {
            if !path.is_empty() {
                return Some(PathBuf::from(path));
            }
        }
    }

    if let Some(rest) = trimmed.strip_prefix("[VideoRemuxer] Remuxing video from ") {
        if let Some((_, dest_part)) = rest.split_once("; Destination: ") {
            let clean = dest_part.trim();
            if !clean.is_empty() {
                return Some(PathBuf::from(clean));
            }
        }
    }

    if let Some(rest) = trimmed.strip_prefix("[download] Destination: ") {
        let clean = rest.trim();
        if !clean.is_empty() {
            return Some(PathBuf::from(clean));
        }
    }

    if let Some(rest) = trimmed.strip_prefix("[download] ") {
        if let Some(path) = rest.strip_suffix(" has already been downloaded") {
            let clean = path.trim();
            if !clean.is_empty() {
                return Some(PathBuf::from(clean));
            }
        }
    }

    None
}

fn detect_osc94_state(line: &str) -> Option<Osc94State> {
    if let Some(pct) = extract_progress_pct(line) {
        return Some(Osc94State::Normal(pct));
    }
    let trimmed = line.trim();
    if trimmed.starts_with("[Merger]")
        || trimmed.starts_with("[VideoRemuxer]")
        || trimmed.starts_with("[ThumbnailsConvertor]")
        || trimmed.starts_with("[Metadata]")
    {
        return Some(Osc94State::Indeterminate);
    }
    None
}

fn process_stream<R: Read>(
    mut reader: R,
    last_osc: Arc<Mutex<Option<Osc94State>>>,
    captured_path: Arc<Mutex<Option<PathBuf>>>,
    has_subtitle_error: Arc<AtomicBool>,
) {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];

    loop {
        match reader.read(&mut byte) {
            Ok(0) => {
                if !buf.is_empty() {
                    let line = String::from_utf8_lossy(&buf);
                    handle_line(&line, b'\n', &last_osc, &captured_path, &has_subtitle_error);
                }
                break;
            }
            Ok(_) => {
                let b = byte[0];
                if b == b'\r' || b == b'\n' {
                    let line = String::from_utf8_lossy(&buf);
                    handle_line(&line, b, &last_osc, &captured_path, &has_subtitle_error);
                    buf.clear();
                } else {
                    buf.push(b);
                }
            }
            Err(_) => break,
        }
    }
}

fn handle_line(
    line: &str,
    delimiter: u8,
    last_osc: &Arc<Mutex<Option<Osc94State>>>,
    captured_path: &Arc<Mutex<Option<PathBuf>>>,
    has_subtitle_error: &Arc<AtomicBool>,
) {
    if is_subtitle_error_line(line) {
        has_subtitle_error.store(true, Ordering::Relaxed);
    }

    if let Some(path) = extract_output_path(line) {
        if let Ok(mut guard) = captured_path.lock() {
            *guard = Some(path);
        }
    }

    if let Some(next_state) = detect_osc94_state(line) {
        if let Ok(mut guard) = last_osc.lock() {
            if *guard != Some(next_state) {
                *guard = Some(next_state);
                emit_osc94(next_state);
            }
        }
    }

    emit_line(line, delimiter);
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
    fn test_osc94_formatting_and_progress_extraction() {
        assert_eq!(format_osc94(Osc94State::Hidden), "\x1b]9;4;0;0\x07");
        assert_eq!(format_osc94(Osc94State::Normal(42)), "\x1b]9;4;1;42\x07");
        assert_eq!(format_osc94(Osc94State::Normal(140)), "\x1b]9;4;1;100\x07");
        assert_eq!(format_osc94(Osc94State::Error(100)), "\x1b]9;4;2;100\x07");
        assert_eq!(format_osc94(Osc94State::Indeterminate), "\x1b]9;4;3;0\x07");

        assert_eq!(
            extract_progress_pct("[download]  42.6% of 83.20MiB at 12.40MiB/s ETA 00:04"),
            Some(43)
        );
        assert_eq!(
            extract_progress_pct("[#1a2b3c 12MiB/24MiB(50%) CN:8 DL:4.2MiB ETA:3s]"),
            Some(50)
        );
        assert_eq!(
            detect_osc94_state("[Merger] Merging formats into \"video.mkv\""),
            Some(Osc94State::Indeterminate)
        );
    }

    #[test]
    fn test_extract_output_path() {
        assert_eq!(
            extract_output_path("[Merger] Merging formats into \"C:\\Users\\me\\Downloads\\VampYTD\\clip.mkv\""),
            Some(PathBuf::from("C:\\Users\\me\\Downloads\\VampYTD\\clip.mkv"))
        );
        assert_eq!(
            extract_output_path("[download] Destination: C:\\Users\\me\\Downloads\\VampYTD\\song.opus"),
            Some(PathBuf::from("C:\\Users\\me\\Downloads\\VampYTD\\song.opus"))
        );
        assert_eq!(
            extract_output_path("[download] C:\\Users\\me\\Downloads\\VampYTD\\clip.mkv has already been downloaded"),
            Some(PathBuf::from("C:\\Users\\me\\Downloads\\VampYTD\\clip.mkv"))
        );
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

    #[test]
    fn test_is_subtitle_error_line() {
        assert!(is_subtitle_error_line(
            "ERROR: Unable to download video subtitles for 'en': HTTP Error 429: Too Many Requests"
        ));
        assert!(is_subtitle_error_line(
            "  ERROR: Unable to download subtitle for 'en-US': HTTP Error 403: Forbidden  "
        ));
        assert!(!is_subtitle_error_line(
            "WARNING: Unable to download video subtitles for 'en': HTTP Error 429: Too Many Requests"
        ));
        assert!(!is_subtitle_error_line(
            "ERROR: [youtube] enjkcCdAlXc: This video is unavailable"
        ));
        assert!(!is_subtitle_error_line(
            "ERROR: Postprocessing: ffmpeg exited with code 1"
        ));
    }
}
