use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

mod bridge;
mod colorizer;
mod config;
mod cookies;
mod deps;
mod downloader;
mod notify;
mod selection;
mod tui;

use crate::colorizer::RunOutcome;
use crate::downloader::{DownloadJob, SeriesReport};
use crate::notify::DownloadNotification;

#[derive(Parser, Debug)]
#[command(
    name = "vampytd",
    version,
    about = "Unified high-performance YouTube downloader and Chrome Native Messaging Bridge"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,

    /// Video or Playlist URL to download
    #[arg(index = 1)]
    url: Option<String>,

    /// Download mode: interactive, quick-max, quick-1080p, quick-4k
    #[arg(short, long, default_value = "interactive")]
    mode: String,

    /// Preferred codec: auto, av1, vp9, hevc, h264
    #[arg(short, long, default_value = "auto")]
    codec: String,

    /// Force enable browser cookies
    #[arg(long)]
    cookies: bool,

    /// Force disable browser cookies
    #[arg(long)]
    no_cookies: bool,

    /// Download full playlist if URL contains a list
    #[arg(long)]
    playlist: bool,

    /// Force single-video download and strip playlist parameters
    #[arg(long)]
    no_playlist: bool,

    /// Playlist item range to download (e.g. 1-10, 5, 8:)
    #[arg(long)]
    items: Option<String>,

    /// Explicit format selector string (e.g. 137+140, or comma-separated series like 401+ba,313+ba)
    #[arg(short, long)]
    format: Option<String>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Run as Chrome/Edge Native Messaging Host (stdin/stdout JSON)
    Bridge,
    /// Update yt-dlp to latest version (yt-dlp -U)
    Update,
    /// Manage, sanitize, and verify YouTube / Hotstar cookies
    Cookies {
        #[command(subcommand)]
        action: CookieCommands,
    },
    /// Handle stateless vampytd:// Windows URI protocol activations (e.g. from notification buttons)
    Protocol {
        /// Full vampytd:// URI passed by Windows Shell
        uri: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum CookieCommands {
    /// Import, sanitize, and save a cookie file (.txt)
    Import {
        /// Path to cookie file (.txt)
        path: PathBuf,
        /// Target platform: youtube (default) or hotstar
        #[arg(short, long, default_value = "youtube")]
        target: String,
    },
    /// Audit and display status of saved cookies
    Status,
    /// Delete / clear saved cookies
    Clear {
        /// Target platform: youtube (default), hotstar, or all
        #[arg(short, long, default_value = "all")]
        target: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ProtocolAction {
    Reveal(PathBuf),
    Open(PathBuf),
    Download(String),
}

fn parse_protocol_action(uri: &str) -> Option<ProtocolAction> {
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
                "path" => path_val = Some(notify::percent_decode(v)),
                "url" => url_val = Some(notify::percent_decode(v)),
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

fn handle_protocol_uri(uri: &str) -> Result<()> {
    let Some(action) = parse_protocol_action(uri) else {
        anyhow::bail!("Unrecognized vampytd:// protocol URI: {}", uri);
    };

    match action {
        ProtocolAction::Reveal(path) => {
            #[cfg(target_os = "windows")]
            {
                let mut cmd = std::process::Command::new("explorer.exe");
                if path.is_file() {
                    cmd.arg(format!("/select,{}", path.display()));
                } else if path.exists() {
                    cmd.arg(&path);
                } else if let Some(parent) = path.parent().filter(|p| p.exists()) {
                    cmd.arg(parent);
                } else {
                    cmd.arg(&path);
                }
                let _ = cmd.spawn();
            }
            #[cfg(not(target_os = "windows"))]
            {
                let target = if path.is_file() {
                    path.parent().unwrap_or(&path)
                } else {
                    path.as_path()
                };
                println!("Reveal: {}", target.display());
            }
            Ok(())
        }
        ProtocolAction::Open(path) => {
            #[cfg(target_os = "windows")]
            {
                let mut cmd = std::process::Command::new("explorer.exe");
                if path.exists() {
                    cmd.arg(&path);
                } else if let Some(parent) = path.parent().filter(|p| p.exists()) {
                    cmd.arg(parent);
                } else {
                    cmd.arg(&path);
                }
                let _ = cmd.spawn();
            }
            #[cfg(not(target_os = "windows"))]
            {
                println!("Open: {}", path.display());
            }
            Ok(())
        }
        ProtocolAction::Download(url) => {
            let cli = Cli {
                command: None,
                url: Some(url),
                mode: "interactive".to_string(),
                codec: "auto".to_string(),
                cookies: false,
                no_cookies: false,
                playlist: false,
                no_playlist: false,
                items: None,
                format: None,
            };
            run_cli(cli)
        }
    }
}

fn main() -> Result<()> {
    // Chrome launches native messaging hosts with `chrome-extension://<id>/` as the first argument
    let raw_args: Vec<String> = std::env::args().collect();
    if raw_args.iter().any(|a| a.starts_with("chrome-extension://")) {
        return bridge::run_bridge();
    }

    let cli = Cli::parse();

    match cli.command {
        Some(Commands::Bridge) => return bridge::run_bridge(),
        Some(Commands::Update) => return downloader::update_ytdlp(),
        Some(Commands::Cookies { action }) => return handle_cookies_cli(action),
        Some(Commands::Protocol { uri }) => return handle_protocol_uri(&uri),
        None => {}
    }

    // Default: CLI Downloader
    run_cli(cli)
}

fn handle_cookies_cli(action: CookieCommands) -> Result<()> {
    match action {
        CookieCommands::Import { path, target } => {
            println!("\x1b[38;2;255;10;33;1m>> VampYTD Cookie Sanitizer\x1b[0m");
            if !path.exists() {
                anyhow::bail!("Specified cookie file not found: {}", path.display());
            }

            let content = std::fs::read_to_string(&path)?;
            let status = cookies::import_and_save(&content, &target)?;

            println!(
                "\x1b[32;1m[✓] Saved Destination:\x1b[0m  {}",
                status.path.unwrap_or_default()
            );
            println!(
                "\x1b[32;1m[✓] Sanitization:\x1b[0m       Kept {} valid cookies (stripped {} ad/trackers)",
                status.sanitized_cookies,
                status.total_cookies.saturating_sub(status.sanitized_cookies)
            );
            println!(
                "\x1b[32;1m[✓] Session Status:\x1b[0m     {}",
                status.status_label
            );
            if status.has_login_info && status.has_sid {
                println!("\x1b[36m[✓] Core Auth:\x1b[0m         LOGIN_INFO (✓), SID (✓)");
            }
        }
        CookieCommands::Status => {
            println!("\x1b[38;2;255;10;33;1m================================================================================\x1b[0m");
            println!("\x1b[1;37m>> VampYTD Cookie Health Audit\x1b[0m");
            println!("\x1b[38;2;164;164;176m--------------------------------------------------------------------------------\x1b[0m");

            for target in &["youtube", "hotstar"] {
                let status = cookies::get_cookie_status(target)?;
                let display_name = if *target == "youtube" {
                    "YouTube"
                } else {
                    "JioHotstar"
                };

                let badge = if status.valid {
                    "\x1b[32;1m[✓] ACTIVE\x1b[0m"
                } else if status.exists {
                    "\x1b[33;1m[!] EXPIRED/INVALID\x1b[0m"
                } else {
                    "\x1b[38;2;164;164;176m[-] MISSING\x1b[0m"
                };

                println!("\x1b[1;37m[{}]\x1b[0m {}", display_name, badge);
                if status.exists {
                    println!("  Path:        {}", status.path.unwrap_or_default());
                    println!("  Status:      {}", status.status_label);
                    println!("  Cookies:     {} active cookies", status.total_cookies);
                    if *target == "youtube" {
                        let auth_info = match (status.has_login_info, status.has_sid) {
                            (true, true) => "\x1b[32mLOGIN_INFO (✓), SID (✓)\x1b[0m",
                            (true, false) => "\x1b[33mLOGIN_INFO (✓), SID (missing)\x1b[0m",
                            (false, true) => "\x1b[33mLOGIN_INFO (missing), SID (✓)\x1b[0m",
                            (false, false) => "\x1b[31mMissing Core Auth Cookies\x1b[0m",
                        };
                        println!("  Auth Keys:   {}", auth_info);
                    }
                } else {
                    println!("  Path:        {}", status.path.unwrap_or_default());
                    println!("  Note:        File not found (Import via 'vampytd cookies import <path>' or extension)");
                }
                println!();
            }
            println!("\x1b[38;2;255;10;33;1m================================================================================\x1b[0m");
        }
        CookieCommands::Clear { target } => {
            println!("\x1b[38;2;255;10;33;1m>> VampYTD Cookie Clear\x1b[0m");
            if target == "all" {
                let y = cookies::clear_cookie("youtube")?;
                let j = cookies::clear_cookie("hotstar")?;
                if y || j {
                    println!("\x1b[32;1m[✓] All cookies cleared.\x1b[0m");
                } else {
                    println!("\x1b[38;2;164;164;176m[-] No saved cookies found to delete.\x1b[0m");
                }
            } else {
                let deleted = cookies::clear_cookie(&target)?;
                if deleted {
                    println!("\x1b[32;1m[✓] Cleared {} cookies.\x1b[0m", target);
                } else {
                    println!(
                        "\x1b[38;2;164;164;176m[-] No cookie file found for {}.\x1b[0m",
                        target
                    );
                }
            }
        }
    }
    Ok(())
}

fn set_terminal_title(title: &str) {
    use std::io::Write;
    print!("\x1b]0;VampYTD: {}\x07", title);
    let _ = std::io::stdout().flush();
}

fn print_download_banner(
    title: &str,
    uploader: Option<&str>,
    format_str: &str,
    dest_dir: &std::path::Path,
    is_audio: bool,
    series_step: Option<(usize, usize)>,
) {
    let uploader_str = uploader.unwrap_or("YouTube");
    let container = if is_audio {
        "Audio (Native/Opus/M4A)"
    } else {
        "MKV (Matroska Universal)"
    };
    println!();
    println!("\x1b[38;2;255;10;33;1m================================================================================\x1b[0m");
    if let Some((step, total)) = series_step {
        println!(
            "\x1b[1;37m>> Series:      \x1b[0m\x1b[32;1m[{}/{}]\x1b[0m",
            step, total
        );
    }
    println!("\x1b[1;37m>> Title:       \x1b[0m\x1b[33;1m{}\x1b[0m", title);
    println!("\x1b[1;37m>> Channel:     \x1b[0m\x1b[36m{}\x1b[0m", uploader_str);
    println!(
        "\x1b[1;37m>> Stream:      \x1b[0m\x1b[38;2;255;10;33;1m{}\x1b[0m",
        format_str
    );
    println!(
        "\x1b[1;37m>> Container:   \x1b[0m\x1b[35;1m{}\x1b[0m",
        container
    );
    println!(
        "\x1b[1;37m>> Destination: \x1b[0m\x1b[38;2;164;164;176m{}\x1b[0m",
        dest_dir.display()
    );
    println!("\x1b[38;2;255;10;33;1m================================================================================\x1b[0m");
    println!();
}

fn print_series_summary(report: &SeriesReport) {
    println!("\x1b[38;2;255;10;33;1m================================================================================\x1b[0m");
    println!(
        "\x1b[1;37m>> Series Summary: \x1b[0m\x1b[32;1m{}/{} succeeded\x1b[0m{}",
        report.succeeded,
        report.total,
        if report.failed.is_empty() {
            String::new()
        } else {
            format!(" · \x1b[31;1m{} failed\x1b[0m", report.failed.len())
        }
    );
    for failure in &report.failed {
        println!(
            "   \x1b[31m[✗] [{}/{}] {} — {}\x1b[0m",
            failure.index, report.total, failure.job.format_spec, failure.reason
        );
    }
    println!("\x1b[38;2;255;10;33;1m================================================================================\x1b[0m");
    println!();
}

fn run_video_series(
    url: &str,
    video_id: Option<&str>,
    title: Option<&str>,
    uploader: Option<&str>,
    jobs: &[DownloadJob],
    deps: &deps::Dependencies,
    config: &config::Config,
    use_cookies: bool,
) -> Result<()> {
    let display_title = title.unwrap_or(url);
    let notif_target = title
        .map(str::to_string)
        .unwrap_or_else(|| format!("Saved to {}", config.download_dir.display()));

    let report = downloader::execute_download_series(
        url,
        jobs,
        deps,
        config,
        use_cookies,
        |step, total, job| {
            let series_step = if total > 1 { Some((step, total)) } else { None };
            if total > 1 {
                set_terminal_title(&format!("[{}/{}] {}", step, total, display_title));
            } else {
                set_terminal_title(title.unwrap_or("Downloading video..."));
            }
            print_download_banner(
                display_title,
                uploader,
                &job.label,
                &config.download_dir,
                job.is_audio,
                series_step,
            );
        },
    );

    if report.interrupted {
        println!(
            "\n\x1b[33;1m>> Download interrupted ({}/{} completed).\x1b[0m\n",
            report.succeeded, report.total
        );
        std::process::exit(130);
    }

    let single_output_file = if report.total == 1 {
        report
            .output_files
            .first()
            .map(|p| downloader::resolve_existing_output_path(p, &config.download_dir, video_id))
    } else {
        None
    };
    let toast_tag = video_id.map(str::to_string);

    if report.total > 1 {
        print_series_summary(&report);
        let (summary_title, summary_body) = if report.all_succeeded() {
            (
                "Series download complete".to_string(),
                format!(
                    "{}/{} versions saved — {}",
                    report.succeeded, report.total, notif_target
                ),
            )
        } else {
            (
                "Series download finished with errors".to_string(),
                format!(
                    "{}/{} succeeded, {} failed — {}",
                    report.succeeded,
                    report.total,
                    report.failed.len(),
                    notif_target
                ),
            )
        };
        notify::send_download_notification(&DownloadNotification {
            title: summary_title,
            body: summary_body,
            download_dir: Some(config.download_dir.clone()),
            output_file: None,
            hero_image: None,
            tag: toast_tag,
            is_error: report.has_failures(),
        });
    } else if report.all_succeeded() {
        notify::send_download_notification(&DownloadNotification {
            title: "Download complete".to_string(),
            body: notif_target,
            download_dir: Some(config.download_dir.clone()),
            output_file: single_output_file,
            hero_image: None,
            tag: toast_tag,
            is_error: false,
        });
    } else if report.has_failures() {
        notify::send_download_notification(&DownloadNotification {
            title: "Download failed".to_string(),
            body: notif_target,
            download_dir: Some(config.download_dir.clone()),
            output_file: None,
            hero_image: None,
            tag: toast_tag,
            is_error: true,
        });
    }

    if report.has_failures() {
        anyhow::bail!(
            "{} of {} download(s) failed.",
            report.failed.len(),
            report.total
        );
    }

    Ok(())
}

fn run_cli(cli: Cli) -> Result<()> {
    println!(
        "\x1b[38;2;255;10;33;1m>> VampYTD v{}\x1b[0m",
        env!("CARGO_PKG_VERSION")
    );

    let deps = deps::Dependencies::check();
    if !deps.ytdlp {
        eprintln!("\x1b[31m>> Error: yt-dlp was not found on PATH. Please install yt-dlp.\x1b[0m");
        std::process::exit(1);
    }
    if !deps.ffmpeg {
        println!("\x1b[33m>> Warning: ffmpeg not found. Stream merging may fail.\x1b[0m");
    }

    let raw_url = match cli.url {
        Some(u) => u,
        None => {
            println!("Enter video or playlist URL: ");
            let mut input = String::new();
            std::io::stdin().read_line(&mut input)?;
            let trimmed = input.trim().to_string();
            if trimmed.is_empty() {
                println!("No URL provided. Exiting.");
                return Ok(());
            }
            trimmed
        }
    };

    let config = config::Config::default_config();

    // Dual Mode Discovery: CLI auto-loads discovered cookies unless --no-cookies was passed
    let use_cookies = !cli.no_cookies;

    // Default /watch?v=...&list=... URLs to single-video unless --playlist is passed;
    // dedicated /playlist URLs still trigger playlist mode unless --no-playlist is passed.
    let is_playlist = if cli.no_playlist {
        false
    } else {
        cli.playlist || downloader::is_playlist_url(&raw_url)
    };

    let url = if is_playlist {
        raw_url
    } else {
        downloader::strip_playlist_params(&raw_url)
    };

    if is_playlist {
        let (title, uploader, fmt, is_audio) = if cli.mode == "interactive" {
            println!("\x1b[36m>> Fetching playlist metadata: {}\x1b[0m", url);
            let meta = downloader::fetch_playlist_metadata(&url, &deps, &config, use_cookies)?;

            println!("\x1b[32m>> Launching playlist preset selector...\x1b[0m");
            let Some(preset) = tui::run_playlist_preset_picker(&meta)? else {
                println!("\x1b[33m>> Playlist download cancelled.\x1b[0m");
                return Ok(());
            };

            let title = meta
                .title
                .clone()
                .unwrap_or_else(|| "Playlist".to_string());
            let (fmt, is_audio) = downloader::build_playlist_format(&preset, &cli.codec);
            (title, meta.uploader, fmt, is_audio)
        } else {
            let preset = match cli.mode.as_str() {
                "quick-1080p" => "1080p",
                "quick-4k" => "2160p",
                _ => "best",
            };
            let (fmt, is_audio) = downloader::build_playlist_format(preset, &cli.codec);
            (url.clone(), None, fmt, is_audio)
        };

        set_terminal_title(&format!("Playlist: {}", title));
        print_download_banner(
            &title,
            uploader.as_deref(),
            &fmt,
            &config.download_dir,
            is_audio,
            None,
        );
        match downloader::execute_playlist_download(
            &url,
            &fmt,
            is_audio,
            cli.items.as_deref(),
            &deps,
            &config,
            use_cookies,
        )? {
            RunOutcome::Completed => {
                notify::send_download_notification(&DownloadNotification {
                    title: "Playlist download complete".to_string(),
                    body: title,
                    download_dir: Some(config.download_dir.clone()),
                    output_file: None,
                    hero_image: None,
                    tag: Some("playlist".to_string()),
                    is_error: false,
                });
            }
            RunOutcome::Interrupted => {
                println!("\n\x1b[33;1m>> Playlist download interrupted.\x1b[0m\n");
                std::process::exit(130);
            }
            RunOutcome::Failed(code) => {
                notify::send_download_notification(&DownloadNotification {
                    title: "Playlist download failed".to_string(),
                    body: title,
                    download_dir: Some(config.download_dir.clone()),
                    output_file: None,
                    hero_image: None,
                    tag: Some("playlist".to_string()),
                    is_error: true,
                });
                anyhow::bail!("yt-dlp playlist download failed (exit status: {:?})", code);
            }
        }
    } else if cli.mode == "interactive" && cli.format.is_none() {
        println!("\x1b[36m>> Fetching formats for: {}\x1b[0m", url);
        let meta = downloader::fetch_metadata(&url, &deps, &config, use_cookies)?;

        println!("\x1b[32m>> Launching interactive stream selector...\x1b[0m");
        if let Some(jobs) = tui::run_format_picker(&meta)? {
            run_video_series(
                &url,
                Some(&meta.id),
                Some(&meta.title),
                meta.uploader.as_deref(),
                &jobs,
                &deps,
                &config,
                use_cookies,
            )?;
        } else {
            println!("\x1b[33m>> Selection cancelled.\x1b[0m");
        }
    } else {
        let jobs = downloader::resolve_cli_jobs(&cli.mode, &cli.codec, cli.format.as_deref());
        run_video_series(&url, None, None, None, &jobs, &deps, &config, use_cookies)?;
    }

    Ok(())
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
}
