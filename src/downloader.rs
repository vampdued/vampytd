use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::process::{Command, Stdio};

use std::path::PathBuf;

use crate::colorizer::{RunOutcome, RunResult};
use crate::config::Config;
use crate::deps::Dependencies;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoMeta {
    pub id: String,
    pub title: String,
    pub uploader: Option<String>,
    pub duration: Option<f64>,
    pub formats: Option<Vec<Format>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistEntry {
    pub id: Option<String>,
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistMeta {
    pub id: Option<String>,
    pub title: Option<String>,
    pub uploader: Option<String>,
    pub playlist_count: Option<usize>,
    pub entries: Option<Vec<PlaylistEntry>>,
}

/// A single resolved download job passed to the Download Runner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadJob {
    pub format_spec: String,
    pub is_audio: bool,
    pub label: String,
}

impl DownloadJob {
    pub fn new(
        format_spec: impl Into<String>,
        is_audio: bool,
        label: impl Into<String>,
    ) -> Self {
        Self {
            format_spec: format_spec.into(),
            is_audio,
            label: label.into(),
        }
    }
}

/// Scope for a `yt-dlp` download command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadScope<'a> {
    SingleVideo,
    Playlist { items: Option<&'a str> },
}

/// Seam for running `yt-dlp` subprocesses (production colorized runner vs. test recorder).
pub trait CommandRunner {
    fn run(&mut self, args: &[String]) -> Result<RunOutcome>;

    fn run_capture(&mut self, args: &[String]) -> Result<RunResult> {
        Ok(RunResult {
            outcome: self.run(args)?,
            output_path: None,
            subtitle_error: false,
        })
    }
}

/// Production adapter that invokes `yt-dlp` through the colorizer.
pub struct YtDlpColorizedRunner;

impl CommandRunner for YtDlpColorizedRunner {
    fn run(&mut self, args: &[String]) -> Result<RunOutcome> {
        Ok(self.run_capture(args)?.outcome)
    }

    fn run_capture(&mut self, args: &[String]) -> Result<RunResult> {
        let mut cmd = Command::new("yt-dlp");
        cmd.args(args);
        crate::colorizer::execute_with_colorizer_capture(cmd)
    }
}

/// Details of an individual failed job within a download series.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobFailure {
    pub index: usize,
    pub job: DownloadJob,
    pub reason: String,
}

/// Aggregated result of executing a single or multi-version download series.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeriesReport {
    pub total: usize,
    pub succeeded: usize,
    pub failed: Vec<JobFailure>,
    pub interrupted: bool,
    pub output_files: Vec<PathBuf>,
}

impl SeriesReport {
    pub fn has_failures(&self) -> bool {
        !self.failed.is_empty()
    }

    pub fn all_succeeded(&self) -> bool {
        !self.interrupted && self.failed.is_empty() && self.succeeded == self.total
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Format {
    pub format_id: String,
    pub ext: String,
    pub resolution: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub filesize: Option<u64>,
    pub filesize_approx: Option<u64>,
    pub tbr: Option<f64>,
    pub vbr: Option<f64>,
    pub abr: Option<f64>,
    pub asr: Option<f64>,
    pub audio_channels: Option<u32>,
    pub protocol: Option<String>,
    pub format_note: Option<String>,
    pub dynamic_range: Option<String>,
    pub language: Option<String>,
    pub quality_label: Option<String>,
}

impl Format {
    pub fn is_video(&self) -> bool {
        self.vcodec.as_deref().unwrap_or("none") != "none"
    }

    pub fn is_audio_only(&self) -> bool {
        if self.is_video() {
            return false;
        }
        self.acodec.as_deref().unwrap_or("none") != "none"
            || matches!(
                self.ext.as_str(),
                "m4a" | "aac" | "opus" | "mp3" | "ogg" | "flac" | "wav"
            )
            || self.abr.is_some()
            || self.asr.is_some()
            || self.audio_channels.is_some()
            || self.resolution.as_deref() == Some("audio only")
    }

    pub fn calculate_estimated_size(&self, duration_sec: f64) -> Option<u64> {
        if duration_sec <= 0.0 || duration_sec.is_nan() || duration_sec.is_infinite() {
            return None;
        }

        let rate_kbps = if self.is_audio_only() {
            self.abr.or(self.tbr)
        } else if self.is_muxed() {
            self.tbr.or_else(|| match (self.vbr, self.abr) {
                (Some(v), Some(a)) => Some(v + a),
                (Some(v), None) => Some(v),
                (None, Some(a)) => Some(a),
                _ => None,
            })
        } else {
            self.vbr.or(self.tbr)
        };

        if let Some(kbps) = rate_kbps {
            if kbps > 0.0 && !kbps.is_nan() && !kbps.is_infinite() {
                let bytes = kbps * 125.0 * duration_sec;
                if bytes > 0.0 && bytes < (u64::MAX as f64) {
                    return Some(bytes.round() as u64);
                }
            }
        }
        None
    }

    pub fn is_size_estimated(&self) -> bool {
        self.filesize.is_none() && self.filesize_approx.is_some()
    }

    pub fn size_string(&self) -> String {
        if let Some(bytes) = self.filesize {
            if bytes > 0 {
                let mb = (bytes as f64) / (1024.0 * 1024.0);
                return if mb >= 1024.0 {
                    format!("{:.1} GB", mb / 1024.0)
                } else {
                    format!("{:.1} MB", mb)
                };
            }
        }

        if let Some(bytes) = self.filesize_approx {
            if bytes > 0 {
                let mb = (bytes as f64) / (1024.0 * 1024.0);
                return if mb >= 1024.0 {
                    format!("~{:.1} GB", mb / 1024.0)
                } else {
                    format!("~{:.1} MB", mb)
                };
            }
        }

        "-".to_string()
    }

    pub fn bitrate_clean(&self) -> String {
        let rate_kbps = if self.is_audio_only() {
            self.abr.or(self.tbr)
        } else {
            self.vbr.or(self.tbr)
        };

        if let Some(kbps) = rate_kbps {
            let rounded = kbps.round() as u64;
            if rounded > 0 {
                format!("{}k", rounded)
            } else {
                "-".to_string()
            }
        } else {
            "-".to_string()
        }
    }

    pub fn is_storyboard(&self) -> bool {
        if self.format_id.starts_with("sb") || self.ext == "mhtml" {
            return true;
        }

        if let Some(ref note) = self.format_note {
            let lower = note.to_lowercase();
            if lower.contains("storyboard") {
                return true;
            }
        }

        let v = self.vcodec.as_deref().unwrap_or("none");
        let a = self.acodec.as_deref().unwrap_or("none");

        if v == "none" && a == "none" {
            let is_known_audio = matches!(
                self.ext.as_str(),
                "m4a" | "aac" | "opus" | "mp3" | "ogg" | "flac" | "wav"
            ) || self.abr.is_some()
                || self.asr.is_some()
                || self.audio_channels.is_some()
                || self.resolution.as_deref() == Some("audio only");
            if !is_known_audio {
                return true;
            }
        }

        false
    }

    pub fn is_muxed(&self) -> bool {
        self.is_video() && self.acodec.as_deref().unwrap_or("none") != "none"
    }

    pub fn stream_type_badge(&self) -> &'static str {
        if self.is_muxed() {
            "MUX"
        } else if self.is_video() {
            "VID"
        } else {
            "AUD"
        }
    }

    pub fn vcodec_clean(&self) -> &'static str {
        let v = self.vcodec.as_deref().unwrap_or("none").to_lowercase();

        if v == "none" {
            "-"
        } else if v.starts_with("av01") {
            "AV1"
        } else if v.starts_with("vp9") || v.starts_with("vp09") {
            "VP9"
        } else if v.starts_with("hvc1")
            || v.starts_with("hev1")
            || v.starts_with("hevc")
            || v.starts_with("h265")
        {
            "HEVC"
        } else if v.starts_with("avc1") || v.starts_with("h264") {
            "H.264"
        } else {
            "Other"
        }
    }

    pub fn acodec_clean(&self) -> &'static str {
        let a = self.acodec.as_deref().unwrap_or("none").to_lowercase();

        if a == "none" {
            "-"
        } else if a.contains("opus") {
            "Opus"
        } else if a.contains("mp4a") || a.contains("aac") {
            "AAC"
        } else if a.contains("mp3") {
            "MP3"
        } else if a.contains("vorbis") {
            "Vorbis"
        } else {
            "Other"
        }
    }

    pub fn fps_clean(&self) -> String {
        if let Some(f) = self.fps {
            let rounded = f.round();
            if rounded > 0.0 {
                return format!("{}", rounded as u32);
            }
        }
        "-".to_string()
    }

    pub fn is_hdr(&self) -> bool {
        if let Some(ref dr) = self.dynamic_range {
            if dr.to_uppercase().contains("HDR") {
                return true;
            }
        }
        if let Some(ref note) = self.format_note {
            if note.to_uppercase().contains("HDR") {
                return true;
            }
        }
        false
    }

    pub fn is_premium(&self) -> bool {
        if self.format_id == "616" || self.format_id == "356" {
            return true;
        }
        if let Some(ref note) = self.format_note {
            if note.to_lowercase().contains("premium") {
                return true;
            }
        }
        if let Some(ref ql) = self.quality_label {
            if ql.to_lowercase().contains("premium") {
                return true;
            }
        }
        false
    }

    pub fn proto_clean(&self) -> &'static str {
        let p = self.protocol.as_deref().unwrap_or("").to_lowercase();
        if p.contains("m3u8") {
            "m3u8"
        } else if p.contains("dash") {
            "dash"
        } else if p.contains("http") {
            "https"
        } else {
            "-"
        }
    }

    pub fn res_clean(&self) -> String {
        let base = if let Some(h) = self.height {
            match h {
                4320.. => format!("8K {}p", h),
                2160.. => format!("4K {}p", h),
                1440.. => format!("2K {}p", h),
                1080 => {
                    if self.is_premium() {
                        "1080p [PREM]".to_string()
                    } else {
                        "1080p FHD".to_string()
                    }
                }
                720 => "720p HD".to_string(),
                _ => format!("{}p", h),
            }
        } else if self.is_audio_only() {
            "Audio Only".to_string()
        } else if let Some(ref r) = self.resolution {
            r.clone()
        } else {
            "?".to_string()
        };

        if self.is_hdr() && !self.is_audio_only() {
            format!("{} HDR", base)
        } else {
            base
        }
    }

    pub fn acodec_with_details(&self) -> String {
        let mut base = self.acodec_clean().to_string();

        if base == "-" {
            if self.is_audio_only() {
                base = "Audio".to_string();
            } else {
                return "-".to_string();
            }
        }

        if let Some(asr) = self.asr {
            let khz = (asr / 1000.0).round() as u32;
            if khz > 0 {
                base = format!("{} {}k", base, khz);
            }
        }

        if let Some(ch) = self.audio_channels {
            if ch == 6 {
                base = format!("{} 5.1", base);
            } else if ch == 8 {
                base = format!("{} 7.1", base);
            } else if ch == 1 {
                base = format!("{} 1ch", base);
            }
        }

        if let Some(ref lang) = self.language {
            let l = lang.trim();
            if !l.is_empty() && l != "und" {
                base = format!("{} [{}]", base, l);
            }
        }

        base
    }

    pub fn acodec_with_lang(&self) -> String {
        self.acodec_with_details()
    }

    pub fn effective_bitrate(&self) -> f64 {
        let raw = self.vbr.or(self.tbr).unwrap_or(0.0);
        let factor = match self.vcodec_clean() {
            "AV1" => 2.0,
            "VP9" => 1.45,
            "HEVC" => 1.45,
            "H.264" => 1.0,
            _ => 1.0,
        };
        raw * factor
    }

    pub fn vcodec_rank(&self) -> u8 {
        let v = self.vcodec.as_deref().unwrap_or("none").to_lowercase();
        if v.starts_with("av01") {
            1
        } else if v.starts_with("vp9") || v.starts_with("vp09") {
            2
        } else if v.starts_with("hvc1")
            || v.starts_with("hev1")
            || v.starts_with("hevc")
            || v.starts_with("h265")
        {
            3
        } else if v.starts_with("avc1") || v.starts_with("h264") {
            4
        } else {
            99
        }
    }

    pub fn acodec_rank(&self) -> u8 {
        let a = self.acodec.as_deref().unwrap_or("none").to_lowercase();
        if a.contains("opus") {
            1
        } else if a.contains("aac") || a.contains("mp4a") {
            2
        } else if a.contains("mp3") {
            3
        } else {
            99
        }
    }
}

pub fn sort_and_filter_formats(formats: &[Format]) -> Vec<Format> {
    let mut valid: Vec<Format> = formats
        .iter()
        .filter(|f| !f.is_storyboard())
        .cloned()
        .collect();

    valid.sort_by(|a, b| {
        if a.is_audio_only() != b.is_audio_only() {
            return a.is_audio_only().cmp(&b.is_audio_only());
        }

        if a.is_audio_only() && b.is_audio_only() {
            if a.acodec_rank() != b.acodec_rank() {
                return a.acodec_rank().cmp(&b.acodec_rank());
            }

            let a_ch = a.audio_channels.unwrap_or(2);
            let b_ch = b.audio_channels.unwrap_or(2);
            if a_ch != b_ch {
                return b_ch.cmp(&a_ch);
            }

            let a_abr = a.abr.or(a.tbr).unwrap_or(0.0) as u64;
            let b_abr = b.abr.or(b.tbr).unwrap_or(0.0) as u64;
            if a_abr != b_abr {
                return b_abr.cmp(&a_abr);
            }

            let a_size = a.filesize.or(a.filesize_approx).unwrap_or(0);
            let b_size = b.filesize.or(b.filesize_approx).unwrap_or(0);
            return b_size.cmp(&a_size);
        }

        let a_h = a.height.unwrap_or(0);
        let b_h = b.height.unwrap_or(0);
        if a_h != b_h {
            return b_h.cmp(&a_h);
        }

        if a.is_premium() != b.is_premium() {
            return b.is_premium().cmp(&a.is_premium());
        }

        let a_eff = a.effective_bitrate() as u64;
        let b_eff = b.effective_bitrate() as u64;
        if a_eff != b_eff {
            return b_eff.cmp(&a_eff);
        }

        let a_fps = a.fps.map(|f| f.round() as u32).unwrap_or(0);
        let b_fps = b.fps.map(|f| f.round() as u32).unwrap_or(0);
        if a_fps != b_fps {
            return b_fps.cmp(&a_fps);
        }

        if a.vcodec_rank() != b.vcodec_rank() {
            return a.vcodec_rank().cmp(&b.vcodec_rank());
        }

        let a_size = a.filesize.or(a.filesize_approx).unwrap_or(0);
        let b_size = b.filesize.or(b.filesize_approx).unwrap_or(0);
        b_size.cmp(&a_size)
    });

    valid
}

pub fn find_best_audio<'a>(formats: &'a [Format]) -> Option<&'a Format> {
    formats
        .iter()
        .find(|f| f.is_audio_only())
        .or_else(|| {
            formats
                .iter()
                .find(|f| f.acodec.as_deref().unwrap_or("none") != "none")
        })
}

pub fn is_playlist_url(url: &str) -> bool {
    let lower = url.to_lowercase();
    let path_part = lower.split('?').next().unwrap_or(&lower);
    path_part.contains("/playlist")
}

pub fn strip_playlist_params(url: &str) -> String {
    let (base, query_and_frag) = match url.split_once('?') {
        Some(parts) => parts,
        None => return url.to_string(),
    };

    if base.to_lowercase().contains("/playlist") {
        return url.to_string();
    }

    let (query, frag) = match query_and_frag.split_once('#') {
        Some((q, f)) => (q, Some(f)),
        None => (query_and_frag, None),
    };

    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| {
            if pair.is_empty() {
                return false;
            }
            let key = pair.split('=').next().unwrap_or("").to_lowercase();
            !matches!(key.as_str(), "list" | "index" | "start_radio" | "pp")
        })
        .collect();

    let mut out = if kept.is_empty() {
        base.to_string()
    } else {
        format!("{}?{}", base, kept.join("&"))
    };

    if let Some(f) = frag {
        out.push('#');
        out.push_str(f);
    }
    out
}

/// Single codec-filter mapping shared across CLI quick modes and playlist presets.
fn codec_filter(codec: &str) -> &'static str {
    match codec.to_lowercase().as_str() {
        "av1" => "[vcodec^=av01]",
        "vp9" => "[vcodec^=vp09]",
        "hevc" => "[vcodec^=hvc1]",
        "h264" => "[vcodec^=avc1]",
        _ => "",
    }
}

/// Builds a height-capped (or unconstrained) `yt-dlp` format selector with optional codec preference.
fn build_height_selector(max_height: Option<u32>, codec: &str, final_fallback: &str) -> String {
    let cf = codec_filter(codec);
    match max_height {
        Some(h) => {
            if cf.is_empty() {
                format!(
                    "bv*[height<={h}]+ba/b[height<={h}]/{final_fallback}"
                )
            } else {
                format!(
                    "bv*[height<={h}]{cf}+ba/bv*[height<={h}]+ba/b[height<={h}]/{final_fallback}"
                )
            }
        }
        None => {
            if cf.is_empty() {
                "bv*+ba/b".to_string()
            } else {
                format!("bv*{cf}+ba/bv*+ba/b")
            }
        }
    }
}

/// Heuristic for detecting audio-only format strings passed directly via CLI `-f`.
/// Interactive TUI jobs set `DownloadJob::is_audio` authoritatively from `Format::is_audio_only()`.
pub fn is_audio_format_spec(spec: &str) -> bool {
    let trimmed = spec.trim();
    trimmed == "ba"
        || trimmed == "ba/b"
        || trimmed.starts_with("ba[")
        || trimmed == "bestaudio"
        || trimmed.starts_with("bestaudio[")
        || trimmed.starts_with("bestaudio/")
}

pub fn build_format_string(mode: &str, codec: &str, custom_format: Option<&str>) -> String {
    if let Some(f) = custom_format {
        return f.to_string();
    }

    match mode {
        "quick-max" => build_height_selector(None, codec, "bv*+ba/b"),
        "quick-1080p" => build_height_selector(Some(1080), codec, "bv*+ba/b"),
        "quick-4k" => build_height_selector(Some(2160), codec, "bv*+ba/b"),
        _ => "bv*+ba/b".to_string(),
    }
}

pub fn build_playlist_format(preset: &str, codec: &str) -> (String, bool) {
    match preset.to_lowercase().as_str() {
        "audio" | "6" => ("ba/b".to_string(), true),
        "720p" | "5" => (build_height_selector(Some(720), codec, "best"), false),
        "1080p" | "4" => (build_height_selector(Some(1080), codec, "best"), false),
        "1440p" | "2k" | "3" => (build_height_selector(Some(1440), codec, "best"), false),
        "2160p" | "4k" | "2" => (build_height_selector(Some(2160), codec, "best"), false),
        _ => (build_height_selector(None, codec, "best"), false),
    }
}

/// Resolves CLI options (`--mode`, `--codec`, and optional comma-separated `-f`)
/// into one or more sequential `DownloadJob`s.
pub fn resolve_cli_jobs(mode: &str, codec: &str, custom_format: Option<&str>) -> Vec<DownloadJob> {
    if let Some(raw) = custom_format {
        let parts: Vec<DownloadJob> = raw
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|spec| DownloadJob::new(spec, is_audio_format_spec(spec), spec))
            .collect();
        if !parts.is_empty() {
            return parts;
        }
    }

    let spec = build_format_string(mode, codec, None);
    let is_audio = is_audio_format_spec(&spec);
    vec![DownloadJob::new(spec.clone(), is_audio, spec)]
}

/// Builds the complete `yt-dlp` argument vector for any single, series, or playlist job.
pub fn build_ytdlp_args(
    url: &str,
    job: &DownloadJob,
    scope: DownloadScope<'_>,
    deps: &Dependencies,
    config: &Config,
    use_cookies: bool,
) -> Vec<String> {
    build_ytdlp_args_with_options(url, job, scope, deps, config, use_cookies, true)
}

/// Builds the complete `yt-dlp` argument vector with explicit control over subtitle embedding.
pub fn build_ytdlp_args_with_options(
    url: &str,
    job: &DownloadJob,
    scope: DownloadScope<'_>,
    deps: &Dependencies,
    config: &Config,
    use_cookies: bool,
    embed_subs: bool,
) -> Vec<String> {
    let mut args = deps.client_args();

    if use_cookies {
        if let Some(cookie_path) = config.get_cookie_for_url(url) {
            args.push("--cookies".to_string());
            args.push(cookie_path.to_string_lossy().to_string());
        }
    }

    args.push("-P".to_string());
    args.push(config.download_dir.to_string_lossy().to_string());

    let template = match scope {
        DownloadScope::SingleVideo => {
            args.push("--no-playlist".to_string());
            if job.is_audio {
                &config.audio_template
            } else {
                &config.video_template
            }
        }
        DownloadScope::Playlist { .. } => {
            args.push("--yes-playlist".to_string());
            args.push("--ignore-errors".to_string());
            if job.is_audio {
                &config.playlist_audio_template
            } else {
                &config.playlist_video_template
            }
        }
    };

    args.push("-o".to_string());
    args.push(template.clone());

    // Rich media embedding
    args.push("--embed-chapters".to_string());
    args.push("--embed-thumbnail".to_string());
    args.push("--convert-thumbnails".to_string());
    args.push("png".to_string());

    if !job.is_audio {
        args.push("--merge-output-format".to_string());
        args.push("mkv".to_string());
        args.push("--remux-video".to_string());
        args.push("mkv".to_string());
        if embed_subs {
            args.push("--embed-subs".to_string());
            args.push("--sub-langs".to_string());
            args.push("en.*,en".to_string());
        }
    }

    args.push("-f".to_string());
    args.push(job.format_spec.clone());

    if let DownloadScope::Playlist { items: Some(range) } = scope {
        let trimmed = range.trim();
        if !trimmed.is_empty() {
            args.push("--playlist-items".to_string());
            args.push(trimmed.to_string());
        }
    }

    args.push(url.to_string());
    args
}

pub fn fetch_metadata(
    url: &str,
    deps: &Dependencies,
    config: &Config,
    use_cookies: bool,
) -> Result<VideoMeta> {
    let mut cmd = Command::new("yt-dlp");
    cmd.arg("--dump-json").arg("--no-playlist");
    cmd.args(deps.client_args());

    if use_cookies {
        if let Some(cookie_path) = config.get_cookie_for_url(url) {
            cmd.arg("--cookies").arg(cookie_path);
        }
    }

    cmd.arg(url);

    let output = cmd
        .output()
        .context("Failed to invoke yt-dlp to extract video metadata")?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("yt-dlp metadata dump failed: {}", err);
    }

    let mut meta: VideoMeta =
        serde_json::from_slice(&output.stdout).context("Failed to parse yt-dlp JSON output")?;

    if let Some(dur) = meta.duration {
        if dur > 0.0 {
            if let Some(ref mut formats) = meta.formats {
                for f in formats.iter_mut() {
                    if f.filesize.is_none() && f.filesize_approx.is_none() {
                        f.filesize_approx = f.calculate_estimated_size(dur);
                    }
                }
            }
        }
    }

    Ok(meta)
}

pub fn fetch_playlist_metadata(
    url: &str,
    deps: &Dependencies,
    config: &Config,
    use_cookies: bool,
) -> Result<PlaylistMeta> {
    let mut cmd = Command::new("yt-dlp");
    cmd.arg("--flat-playlist").arg("--dump-single-json");
    cmd.args(deps.client_args());

    if use_cookies {
        if let Some(cookie_path) = config.get_cookie_for_url(url) {
            cmd.arg("--cookies").arg(cookie_path);
        }
    }

    cmd.arg(url);

    let output = cmd
        .output()
        .context("Failed to invoke yt-dlp to extract playlist metadata")?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("yt-dlp playlist metadata dump failed: {}", err);
    }

    let meta: PlaylistMeta = serde_json::from_slice(&output.stdout)
        .context("Failed to parse yt-dlp playlist JSON output")?;

    Ok(meta)
}

/// Runs a single or multi-version series of downloads sequentially through a `CommandRunner`.
/// Continues on per-version failures, automatically retries without subtitles if `yt-dlp` fails on
/// subtitle download (e.g. YouTube HTTP 429), and aborts immediately on `RunOutcome::Interrupted` (`Ctrl+C`).
pub fn execute_download_series_with_runner<R, F>(
    url: &str,
    jobs: &[DownloadJob],
    deps: &Dependencies,
    config: &Config,
    use_cookies: bool,
    runner: &mut R,
    mut on_job_start: F,
) -> SeriesReport
where
    R: CommandRunner,
    F: FnMut(usize, usize, &DownloadJob),
{
    let total = jobs.len();
    let mut succeeded = 0usize;
    let mut failed = Vec::new();
    let mut interrupted = false;
    let mut output_files = Vec::new();
    let mut disable_subs = false;

    for (idx, job) in jobs.iter().enumerate() {
        let step = idx + 1;
        on_job_start(step, total, job);

        let args = build_ytdlp_args_with_options(
            url,
            job,
            DownloadScope::SingleVideo,
            deps,
            config,
            use_cookies,
            !disable_subs,
        );
        let mut result = runner.run_capture(&args);

        if let Ok(ref res) = result {
            if matches!(res.outcome, RunOutcome::Failed(_))
                && res.subtitle_error
                && !job.is_audio
                && !disable_subs
            {
                disable_subs = true;
                println!(
                    "\n\x1b[33;1m>> Warning: Subtitle download failed (rate-limited or unavailable). Retrying video without subtitles...\x1b[0m\n"
                );
                let retry_args = build_ytdlp_args_with_options(
                    url,
                    job,
                    DownloadScope::SingleVideo,
                    deps,
                    config,
                    use_cookies,
                    false,
                );
                result = runner.run_capture(&retry_args);
            }
        }

        match result {
            Ok(res) => match res.outcome {
                RunOutcome::Completed => {
                    succeeded += 1;
                    if let Some(path) = res.output_path {
                        output_files.push(path);
                    }
                }
                RunOutcome::Interrupted => {
                    interrupted = true;
                    break;
                }
                RunOutcome::Failed(code) => {
                    let reason = match code {
                        Some(c) => format!("yt-dlp exited with status {}", c),
                        None => "yt-dlp exited with an unknown error".to_string(),
                    };
                    failed.push(JobFailure {
                        index: step,
                        job: job.clone(),
                        reason,
                    });
                }
            },
            Err(e) => {
                failed.push(JobFailure {
                    index: step,
                    job: job.clone(),
                    reason: e.to_string(),
                });
            }
        }
    }

    SeriesReport {
        total,
        succeeded,
        failed,
        interrupted,
        output_files,
    }
}

pub fn execute_download_series<F>(
    url: &str,
    jobs: &[DownloadJob],
    deps: &Dependencies,
    config: &Config,
    use_cookies: bool,
    on_job_start: F,
) -> SeriesReport
where
    F: FnMut(usize, usize, &DownloadJob),
{
    let mut runner = YtDlpColorizedRunner;
    execute_download_series_with_runner(
        url,
        jobs,
        deps,
        config,
        use_cookies,
        &mut runner,
        on_job_start,
    )
}

fn extract_bracket_tags(name_lower: &str) -> Vec<String> {
    let mut tags = Vec::new();
    let mut rest = name_lower;
    while let Some(start) = rest.find('[') {
        let after_start = &rest[start..];
        if let Some(end) = after_start.find(']') {
            let tag = &after_start[..=end];
            if tag.is_ascii() && tag.len() > 2 {
                tags.push(tag.to_string());
            }
            rest = &after_start[end + 1..];
        } else {
            break;
        }
    }
    tags
}

fn ascii_alnum_skeleton(name_lower: &str) -> String {
    name_lower
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

/// Resolves a `yt-dlp`-captured output path to the actual Unicode file on disk when Windows
/// piped stdout encoding (`cp1252`) replaces emojis or smart quotes with spaces or `\u{FFFD}`.
pub fn resolve_existing_output_path(
    captured: &std::path::Path,
    download_dir: &std::path::Path,
    video_id: Option<&str>,
) -> PathBuf {
    if captured.exists() {
        return captured.to_path_buf();
    }

    let search_dir = captured
        .parent()
        .filter(|p| p.is_dir())
        .unwrap_or(download_dir);
    let Ok(entries) = std::fs::read_dir(search_dir) else {
        return captured.to_path_buf();
    };

    let Some(captured_name) = captured.file_name().map(|n| n.to_string_lossy().to_lowercase())
    else {
        return captured.to_path_buf();
    };
    let captured_ext = captured
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase());
    let captured_tags = extract_bracket_tags(&captured_name);
    let captured_skeleton = ascii_alnum_skeleton(&captured_name);
    let id_tag = video_id
        .map(|id| format!("[{}]", id.to_lowercase()))
        .filter(|t| t.len() > 2);

    let mut best: Option<((u8, usize, u8, std::time::SystemTime), PathBuf)> = None;

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }

        if let Some(ref ext) = captured_ext {
            let cand_ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase());
            if cand_ext.as_deref() != Some(ext.as_str()) {
                continue;
            }
        }

        let cand_name = entry.file_name().to_string_lossy().to_lowercase();
        let id_match = u8::from(
            id_tag
                .as_ref()
                .is_some_and(|tag| cand_name.contains(tag.as_str())),
        );
        let tag_matches = captured_tags
            .iter()
            .filter(|t| cand_name.contains(t.as_str()))
            .count();
        let skeleton_match = u8::from(
            !captured_skeleton.is_empty() && ascii_alnum_skeleton(&cand_name) == captured_skeleton,
        );

        let plausible = id_match > 0
            || (!captured_tags.is_empty() && tag_matches == captured_tags.len())
            || (captured_tags.is_empty() && skeleton_match > 0);
        if !plausible {
            continue;
        }

        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        let score = (id_match, tag_matches, skeleton_match, modified);
        if best.as_ref().is_none_or(|(best_score, _)| score > *best_score) {
            best = Some((score, path));
        }
    }

    best.map(|(_, p)| p)
        .unwrap_or_else(|| captured.to_path_buf())
}

pub fn execute_playlist_download_with_runner<R: CommandRunner>(
    url: &str,
    format_spec: &str,
    is_audio: bool,
    items: Option<&str>,
    deps: &Dependencies,
    config: &Config,
    use_cookies: bool,
    runner: &mut R,
) -> Result<RunOutcome> {
    let job = DownloadJob::new(format_spec, is_audio, format_spec);
    let args = build_ytdlp_args(
        url,
        &job,
        DownloadScope::Playlist { items },
        deps,
        config,
        use_cookies,
    );
    runner.run(&args)
}

pub fn execute_playlist_download(
    url: &str,
    format_spec: &str,
    is_audio: bool,
    items: Option<&str>,
    deps: &Dependencies,
    config: &Config,
    use_cookies: bool,
) -> Result<RunOutcome> {
    let mut runner = YtDlpColorizedRunner;
    execute_playlist_download_with_runner(
        url,
        format_spec,
        is_audio,
        items,
        deps,
        config,
        use_cookies,
        &mut runner,
    )
}

pub fn update_ytdlp() -> Result<()> {
    println!("\x1b[36m>> Checking for yt-dlp updates (yt-dlp -U)...\x1b[0m");

    let mut cmd = Command::new("yt-dlp");
    cmd.arg("-U");
    cmd.stdin(Stdio::inherit());
    cmd.stdout(Stdio::inherit());
    cmd.stderr(Stdio::inherit());

    let status = cmd.status().context("Failed to run yt-dlp -U")?;
    if !status.success() {
        anyhow::bail!("yt-dlp update exited with status {}", status);
    }

    println!("\x1b[32m>> yt-dlp update completed successfully.\x1b[0m");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeRunner {
        outcomes: Vec<Result<RunResult>>,
        calls: Vec<Vec<String>>,
    }

    impl FakeRunner {
        fn new(outcomes: Vec<Result<RunOutcome>>) -> Self {
            Self {
                outcomes: outcomes
                    .into_iter()
                    .map(|res| {
                        res.map(|outcome| RunResult {
                            outcome,
                            output_path: None,
                            subtitle_error: false,
                        })
                    })
                    .collect(),
                calls: Vec::new(),
            }
        }

        fn with_results(outcomes: Vec<Result<RunResult>>) -> Self {
            Self {
                outcomes,
                calls: Vec::new(),
            }
        }
    }

    impl CommandRunner for FakeRunner {
        fn run(&mut self, args: &[String]) -> Result<RunOutcome> {
            Ok(self.run_capture(args)?.outcome)
        }

        fn run_capture(&mut self, args: &[String]) -> Result<RunResult> {
            self.calls.push(args.to_vec());
            if self.outcomes.is_empty() {
                Ok(RunResult {
                    outcome: RunOutcome::Completed,
                    output_path: None,
                    subtitle_error: false,
                })
            } else {
                self.outcomes.remove(0)
            }
        }
    }

    fn test_deps() -> Dependencies {
        Dependencies {
            ytdlp: true,
            ffmpeg: true,
            aria2: false,
            js_runtime: Some("node".to_string()),
            ytdlp_path: None,
            ffmpeg_path: None,
            aria2_path: None,
        }
    }

    fn test_config() -> Config {
        Config {
            download_dir: PathBuf::from("/tmp/VampYTD"),
            cookies_yt: Some(PathBuf::from("/tmp/cookies-yt.txt")),
            cookies_jhs: None,
            video_template: "%(title)s [%(height)sp] [%(vcodec)s] [%(format_id)s].%(ext)s"
                .to_string(),
            audio_template: "%(title)s [%(acodec)s] [%(format_id)s].%(ext)s".to_string(),
            playlist_video_template: "%(playlist_title)s/%(title)s.%(ext)s".to_string(),
            playlist_audio_template: "%(playlist_title)s/%(title)s.%(ext)s".to_string(),
        }
    }

    #[test]
    fn test_bitrate_clean_numeric() {
        let mut fmt = Format {
            format_id: "137".to_string(),
            ext: "mp4".to_string(),
            resolution: Some("1920x1080".to_string()),
            width: Some(1920),
            height: Some(1080),
            fps: Some(60.0),
            vcodec: Some("avc1.640028".to_string()),
            filesize: Some(100_000_000),
            tbr: Some(2540.0),
            vbr: Some(2539.6),
            ..Default::default()
        };

        assert_eq!(fmt.bitrate_clean(), "2540k");

        let audio_fmt = Format {
            format_id: "251".to_string(),
            ext: "webm".to_string(),
            acodec: Some("opus".to_string()),
            filesize: Some(5_000_000),
            tbr: Some(135.0),
            abr: Some(128.0),
            ..Default::default()
        };

        assert_eq!(audio_fmt.bitrate_clean(), "128k");

        fmt.vbr = None;
        fmt.tbr = None;
        assert_eq!(fmt.bitrate_clean(), "-");
    }

    #[test]
    fn test_hdr_and_language_detection() {
        let hdr_fmt = Format {
            format_id: "313".to_string(),
            ext: "webm".to_string(),
            resolution: Some("3840x2160".to_string()),
            width: Some(3840),
            height: Some(2160),
            fps: Some(60.0),
            vcodec: Some("vp9.2".to_string()),
            tbr: Some(18000.0),
            vbr: Some(18000.0),
            format_note: Some("2160p60 HDR".to_string()),
            dynamic_range: Some("HDR10".to_string()),
            ..Default::default()
        };

        assert!(hdr_fmt.is_hdr());
        assert_eq!(hdr_fmt.res_clean(), "4K 2160p HDR");

        let audio_lang_fmt = Format {
            format_id: "251".to_string(),
            ext: "webm".to_string(),
            acodec: Some("opus".to_string()),
            tbr: Some(128.0),
            abr: Some(128.0),
            format_note: Some("original".to_string()),
            language: Some("en".to_string()),
            ..Default::default()
        };

        assert!(!audio_lang_fmt.is_hdr());
        assert_eq!(audio_lang_fmt.acodec_with_lang(), "Opus [en]");
    }

    #[test]
    fn test_serde_format_json_with_bitrates() {
        let json_data = "{\"format_id\":\"137\",\"ext\":\"mp4\",\"resolution\":\"1920x1080\",\"width\":1920,\"height\":1080,\"fps\":60,\"vcodec\":\"avc1.640028\",\"acodec\":\"none\",\"vbr\":4200.5,\"abr\":null,\"tbr\":4200.5}";
        let fmt: Format =
            serde_json::from_str(json_data).expect("Failed to deserialize Format JSON");
        assert_eq!(fmt.vbr, Some(4200.5));
        assert_eq!(fmt.abr, None);
        assert_eq!(fmt.bitrate_clean(), "4201k");
    }

    #[test]
    fn test_find_best_audio_prioritizes_audio_only() {
        let video_only = Format {
            format_id: "605".to_string(),
            ext: "mp4".to_string(),
            resolution: Some("640x360".to_string()),
            width: Some(640),
            height: Some(360),
            fps: Some(24.0),
            vcodec: Some("vp09.00.20.08".to_string()),
            vbr: Some(589.0),
            tbr: Some(589.0),
            ..Default::default()
        };

        let muxed = Format {
            format_id: "18".to_string(),
            ext: "mp4".to_string(),
            resolution: Some("640x360".to_string()),
            width: Some(640),
            height: Some(360),
            fps: Some(24.0),
            vcodec: Some("avc1.42001E".to_string()),
            acodec: Some("mp4a.40.2".to_string()),
            abr: Some(96.0),
            tbr: Some(714.0),
            filesize: Some(14500000),
            language: Some("hi".to_string()),
            ..Default::default()
        };

        let audio_only = Format {
            format_id: "251".to_string(),
            ext: "webm".to_string(),
            acodec: Some("opus".to_string()),
            abr: Some(131.0),
            tbr: Some(131.0),
            filesize: Some(2621440),
            language: Some("hi".to_string()),
            ..Default::default()
        };

        let formats = vec![video_only, muxed, audio_only];
        let best = find_best_audio(&formats).expect("Should find an audio stream");
        assert_eq!(best.format_id, "251");
        assert_eq!(best.acodec_with_lang(), "Opus [hi]");
    }

    #[test]
    fn test_calculate_estimated_size() {
        let mut fmt = Format {
            format_id: "616".to_string(),
            ext: "mp4".to_string(),
            height: Some(1080),
            vcodec: Some("vp09.00.40.08".to_string()),
            tbr: Some(4362.0),
            format_note: Some("Premium".to_string()),
            ..Default::default()
        };

        assert!(fmt.is_premium());
        assert_eq!(fmt.size_string(), "-");
        assert!(!fmt.is_size_estimated());

        let est = fmt.calculate_estimated_size(198.0);
        assert!(est.is_some());
        fmt.filesize_approx = est;

        assert!(fmt.is_size_estimated());
        assert!(fmt.size_string().starts_with('~'));
        assert!(fmt.size_string().ends_with("MB"));
    }

    #[test]
    fn test_hls_audio_preserved() {
        let hls_audio = Format {
            format_id: "234".to_string(),
            ext: "mp4".to_string(),
            resolution: Some("audio only".to_string()),
            vcodec: Some("none".to_string()),
            acodec: Some("none".to_string()),
            protocol: Some("m3u8_native".to_string()),
            format_note: Some("Default, high".to_string()),
            ..Default::default()
        };

        assert!(!hls_audio.is_storyboard());
        assert!(hls_audio.is_audio_only());
        assert_eq!(hls_audio.stream_type_badge(), "AUD");
        assert_eq!(hls_audio.proto_clean(), "m3u8");
    }

    #[test]
    fn test_smart_ranking_prioritizes_premium() {
        let premium = Format {
            format_id: "616".to_string(),
            ext: "mp4".to_string(),
            resolution: Some("1920x1080".to_string()),
            height: Some(1080),
            fps: Some(24.0),
            vcodec: Some("vp09.00.40.08".to_string()),
            tbr: Some(4362.0),
            format_note: Some("Premium".to_string()),
            ..Default::default()
        };

        let av1_1080 = Format {
            format_id: "399".to_string(),
            ext: "mp4".to_string(),
            resolution: Some("1920x1080".to_string()),
            height: Some(1080),
            fps: Some(24.0),
            vcodec: Some("av01.0.08M.08".to_string()),
            tbr: Some(1571.0),
            filesize: Some(38_890_000),
            ..Default::default()
        };

        let h264_1080 = Format {
            format_id: "137".to_string(),
            ext: "mp4".to_string(),
            resolution: Some("1920x1080".to_string()),
            height: Some(1080),
            fps: Some(24.0),
            vcodec: Some("avc1.640028".to_string()),
            tbr: Some(2564.0),
            filesize: Some(63_460_000),
            ..Default::default()
        };

        let raw = vec![h264_1080, av1_1080, premium];
        let sorted = sort_and_filter_formats(&raw);

        assert_eq!(sorted[0].format_id, "616");
        assert!(sorted[0].res_clean().contains("[PREM]"));
    }

    #[test]
    fn test_acodec_with_details() {
        let fmt = Format {
            format_id: "251".to_string(),
            ext: "webm".to_string(),
            acodec: Some("opus".to_string()),
            asr: Some(48000.0),
            audio_channels: Some(2),
            language: Some("hi".to_string()),
            ..Default::default()
        };
        assert_eq!(fmt.acodec_with_details(), "Opus 48k [hi]");

        let fmt_surround = Format {
            format_id: "328".to_string(),
            ext: "mp4".to_string(),
            acodec: Some("mp4a.40.2".to_string()),
            asr: Some(48000.0),
            audio_channels: Some(6),
            language: Some("en".to_string()),
            ..Default::default()
        };
        assert_eq!(fmt_surround.acodec_with_details(), "AAC 48k 5.1 [en]");
    }

    #[test]
    fn test_proto_clean() {
        let f_m3u8 = Format {
            format_id: "1".to_string(),
            protocol: Some("m3u8_native".to_string()),
            ..Default::default()
        };
        assert_eq!(f_m3u8.proto_clean(), "m3u8");

        let f_dash = Format {
            format_id: "2".to_string(),
            protocol: Some("http_dash_segments".to_string()),
            ..Default::default()
        };
        assert_eq!(f_dash.proto_clean(), "dash");

        let f_https = Format {
            format_id: "3".to_string(),
            protocol: Some("https".to_string()),
            ..Default::default()
        };
        assert_eq!(f_https.proto_clean(), "https");
    }

    #[test]
    fn test_playlist_url_and_stripping() {
        assert!(is_playlist_url("https://www.youtube.com/playlist?list=PL123"));
        assert!(!is_playlist_url(
            "https://www.youtube.com/watch?v=abc&list=PL123"
        ));
        assert_eq!(
            strip_playlist_params("https://www.youtube.com/watch?v=abc&list=PL123&index=2"),
            "https://www.youtube.com/watch?v=abc"
        );
        assert_eq!(
            strip_playlist_params("https://youtu.be/abc?list=RD123&start_radio=1"),
            "https://youtu.be/abc"
        );
        assert_eq!(
            strip_playlist_params("https://www.youtube.com/playlist?list=PL123"),
            "https://www.youtube.com/playlist?list=PL123"
        );
    }

    #[test]
    fn test_unified_format_and_playlist_builders() {
        assert_eq!(
            build_format_string("quick-1080p", "av1", None),
            "bv*[height<=1080][vcodec^=av01]+ba/bv*[height<=1080]+ba/b[height<=1080]/bv*+ba/b"
        );
        assert_eq!(
            build_format_string("quick-4k", "auto", None),
            "bv*[height<=2160]+ba/b[height<=2160]/bv*+ba/b"
        );
        assert_eq!(
            build_playlist_format("1080p", "vp9"),
            (
                "bv*[height<=1080][vcodec^=vp09]+ba/bv*[height<=1080]+ba/b[height<=1080]/best"
                    .to_string(),
                false
            )
        );
        assert_eq!(
            build_playlist_format("audio", "av1"),
            ("ba/b".to_string(), true)
        );
    }

    #[test]
    fn test_resolve_cli_jobs_splits_comma_series() {
        let jobs = resolve_cli_jobs("interactive", "auto", Some("401+ba, 313+251 , ba "));
        assert_eq!(jobs.len(), 3);
        assert_eq!(jobs[0].format_spec, "401+ba");
        assert!(!jobs[0].is_audio);
        assert_eq!(jobs[1].format_spec, "313+251");
        assert!(!jobs[1].is_audio);
        assert_eq!(jobs[2].format_spec, "ba");
        assert!(jobs[2].is_audio);
    }

    #[test]
    fn test_build_ytdlp_args_distinguishes_video_and_audio() {
        let deps = test_deps();
        let cfg = test_config();

        let video_job = DownloadJob::new("401+251", false, "4K AV1");
        let v_args = build_ytdlp_args(
            "https://www.youtube.com/watch?v=abc",
            &video_job,
            DownloadScope::SingleVideo,
            &deps,
            &cfg,
            true,
        );
        assert!(v_args.contains(&"--remux-video".to_string()));
        assert!(v_args.contains(&"--embed-subs".to_string()));
        assert!(v_args.contains(&cfg.video_template));
        assert!(v_args.contains(&"401+251".to_string()));

        // Explicit audio format ID with is_audio=true must use audio_template and skip mkv/subs
        let audio_job = DownloadJob::new("251", true, "Opus [en]");
        let a_args = build_ytdlp_args(
            "https://www.youtube.com/watch?v=abc",
            &audio_job,
            DownloadScope::SingleVideo,
            &deps,
            &cfg,
            true,
        );
        assert!(!a_args.contains(&"--remux-video".to_string()));
        assert!(!a_args.contains(&"--embed-subs".to_string()));
        assert!(a_args.contains(&cfg.audio_template));
        assert!(a_args.contains(&"251".to_string()));

        // embed_subs=false omits subtitle flags while keeping mkv mux/remux & thumbnail embedding
        let no_sub_args = build_ytdlp_args_with_options(
            "https://www.youtube.com/watch?v=abc",
            &video_job,
            DownloadScope::SingleVideo,
            &deps,
            &cfg,
            true,
            false,
        );
        assert!(no_sub_args.contains(&"--remux-video".to_string()));
        assert!(no_sub_args.contains(&"--embed-thumbnail".to_string()));
        assert!(!no_sub_args.contains(&"--embed-subs".to_string()));
        assert!(!no_sub_args.contains(&"--sub-langs".to_string()));
    }

    #[test]
    fn test_series_runner_retries_without_subs_on_subtitle_error() {
        let deps = test_deps();
        let cfg = test_config();
        let jobs = vec![
            DownloadJob::new("401+251", false, "4K AV1"),
            DownloadJob::new("313+251", false, "4K VP9"),
        ];

        // Job 1 fails with subtitle_error=true -> retries without subs and succeeds;
        // Job 2 inherits disable_subs=true and skips subs immediately.
        let mut runner = FakeRunner::with_results(vec![
            Ok(RunResult {
                outcome: RunOutcome::Failed(Some(1)),
                output_path: None,
                subtitle_error: true,
            }),
            Ok(RunResult {
                outcome: RunOutcome::Completed,
                output_path: Some(PathBuf::from("/tmp/VampYTD/v1.mkv")),
                subtitle_error: false,
            }),
            Ok(RunResult {
                outcome: RunOutcome::Completed,
                output_path: Some(PathBuf::from("/tmp/VampYTD/v2.mkv")),
                subtitle_error: false,
            }),
        ]);

        let report = execute_download_series_with_runner(
            "https://www.youtube.com/watch?v=abc",
            &jobs,
            &deps,
            &cfg,
            false,
            &mut runner,
            |_, _, _| {},
        );

        assert_eq!(runner.calls.len(), 3);
        assert!(runner.calls[0].contains(&"--embed-subs".to_string()));
        assert!(!runner.calls[1].contains(&"--embed-subs".to_string()));
        assert!(!runner.calls[2].contains(&"--embed-subs".to_string()));
        assert_eq!(report.succeeded, 2);
        assert!(report.failed.is_empty());
        assert!(!report.interrupted);
        assert_eq!(report.output_files.len(), 2);

        // Non-subtitle failures must NOT trigger a retry
        let mut runner_non_sub = FakeRunner::with_results(vec![Ok(RunResult {
            outcome: RunOutcome::Failed(Some(1)),
            output_path: None,
            subtitle_error: false,
        })]);
        let report_non_sub = execute_download_series_with_runner(
            "https://www.youtube.com/watch?v=abc",
            &jobs[..1],
            &deps,
            &cfg,
            false,
            &mut runner_non_sub,
            |_, _, _| {},
        );
        assert_eq!(runner_non_sub.calls.len(), 1);
        assert_eq!(report_non_sub.succeeded, 0);
        assert_eq!(report_non_sub.failed.len(), 1);
    }

    #[test]
    fn test_series_runner_continues_on_failure_and_aborts_on_ctrl_c() {
        let deps = test_deps();
        let cfg = test_config();
        let jobs = vec![
            DownloadJob::new("401+ba", false, "4K AV1"),
            DownloadJob::new("313+ba", false, "4K VP9"),
            DownloadJob::new("251", true, "Opus"),
        ];

        // Case 1: Job 1 fails, Jobs 2 & 3 still run
        let mut runner = FakeRunner::new(vec![
            Ok(RunOutcome::Failed(Some(1))),
            Ok(RunOutcome::Completed),
            Ok(RunOutcome::Completed),
        ]);
        let mut steps = Vec::new();
        let report = execute_download_series_with_runner(
            "https://www.youtube.com/watch?v=abc",
            &jobs,
            &deps,
            &cfg,
            false,
            &mut runner,
            |step, total, _| steps.push((step, total)),
        );
        assert_eq!(steps, vec![(1, 3), (2, 3), (3, 3)]);
        assert_eq!(runner.calls.len(), 3);
        assert_eq!(report.succeeded, 2);
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].job.format_spec, "401+ba");
        assert!(!report.interrupted);

        // Case 2: Ctrl+C on Job 1 aborts Jobs 2 & 3 immediately
        let mut runner2 = FakeRunner::new(vec![Ok(RunOutcome::Interrupted)]);
        let report2 = execute_download_series_with_runner(
            "https://www.youtube.com/watch?v=abc",
            &jobs,
            &deps,
            &cfg,
            false,
            &mut runner2,
            |_, _, _| {},
        );
        assert_eq!(runner2.calls.len(), 1);
        assert!(report2.interrupted);
        assert_eq!(report2.succeeded, 0);
        assert!(report2.failed.is_empty());
    }

    #[test]
    fn test_resolve_existing_output_path_recovers_unicode_filename() {
        let dir = std::env::temp_dir().join(format!(
            "vampytd_resolve_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let real_v1 = dir.join("Channel - Check Out？ 🤔 ｜ Sharvari’s [ux-A1LTigN4] [1080p] [137+251].mkv");
        let real_v2 = dir.join("Channel - Check Out？ 🤔 ｜ Sharvari’s [ux-A1LTigN4] [1080p] [270+251].mkv");
        std::fs::write(&real_v1, b"v1").unwrap();
        std::fs::write(&real_v2, b"v2").unwrap();

        let captured_lossy = dir.join(
            "Channel - Check Out   Sharvari\u{FFFD}s [ux-A1LTigN4] [1080p] [270+251].mkv",
        );

        let resolved = resolve_existing_output_path(&captured_lossy, &dir, Some("ux-A1LTigN4"));
        assert_eq!(resolved, real_v2);

        // Quick-mode without video_id still resolves via matching bracket tags
        let resolved_no_id = resolve_existing_output_path(&captured_lossy, &dir, None);
        assert_eq!(resolved_no_id, real_v2);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
