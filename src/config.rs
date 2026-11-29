use std::path::{Path, PathBuf};

/// Injectable filesystem & environment roots for VampYTD path and cookie discovery.
#[derive(Debug, Clone)]
pub struct PathRoots {
    pub download_dir: PathBuf,
    pub data_local_dir: Option<PathBuf>,
    pub exe_dir: Option<PathBuf>,
    pub env_cookies_yt: Option<PathBuf>,
    pub env_cookies_jhs: Option<PathBuf>,
}

impl PathRoots {
    pub fn from_system() -> Self {
        let download_dir = default_download_dir();
        let data_local_dir = directories::BaseDirs::new().map(|b| b.data_local_dir().to_path_buf());
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()));
        let env_cookies_yt = std::env::var("VAMPYTD_COOKIES_YT").ok().map(PathBuf::from);
        let env_cookies_jhs = std::env::var("VAMPYTD_COOKIES_JHS").ok().map(PathBuf::from);

        Self {
            download_dir,
            data_local_dir,
            exe_dir,
            env_cookies_yt,
            env_cookies_jhs,
        }
    }
}

/// Returns the default VampYTD download directory (`~/Downloads/VampYTD`).
pub fn default_download_dir() -> PathBuf {
    directories::UserDirs::new()
        .and_then(|dirs| dirs.download_dir().map(|d| d.join("VampYTD")))
        .unwrap_or_else(|| PathBuf::from("Downloads").join("VampYTD"))
}

/// Returns the VampYTD application data directory (`%LOCALAPPDATA%/VampYTD` or fallback `./.vampytd`).
pub fn app_data_dir() -> PathBuf {
    if let Some(base_dirs) = directories::BaseDirs::new() {
        base_dirs.data_local_dir().join("VampYTD")
    } else {
        PathBuf::from(".").join(".vampytd")
    }
}

/// Returns the canonical cookie filename for a given target platform.
pub fn cookie_filename(target: &str) -> &'static str {
    match target.to_lowercase().as_str() {
        "hotstar" | "jhs" | "jiohotstar" => "cookies-jhs.txt",
        _ => "cookies-yt.txt",
    }
}

/// Joins a base directory with the canonical cookie filename for a target platform.
pub fn cookie_file_path_in(dir: &Path, target: &str) -> PathBuf {
    dir.join(cookie_filename(target))
}

/// Returns the path to the optional Windows notification icon inside `app_data_dir()`.
#[allow(dead_code)]
pub fn app_icon_path() -> PathBuf {
    app_data_dir().join("app-icon.png")
}

#[derive(Debug, Clone)]
pub struct Config {
    pub download_dir: PathBuf,
    pub cookies_yt: Option<PathBuf>,
    pub cookies_jhs: Option<PathBuf>,
    pub video_template: String,
    pub audio_template: String,
    pub playlist_video_template: String,
    pub playlist_audio_template: String,
}

impl Config {
    pub fn default_config() -> Self {
        Self::from_roots(PathRoots::from_system())
    }

    pub fn from_roots(roots: PathRoots) -> Self {
        let video_template =
            "%(uploader)s - %(title)s [%(id)s] [%(height)sp] [%(vcodec)s] [%(format_id)s].%(ext)s"
                .to_string();
        let audio_template =
            "%(uploader)s - %(title)s [%(id)s] [%(acodec)s] [%(format_id)s].%(ext)s".to_string();
        let playlist_video_template =
            "%(playlist_title|playlist)s/%(playlist_index)02d - %(title)s [%(id)s] [%(height)sp] [%(vcodec)s].%(ext)s"
                .to_string();
        let playlist_audio_template =
            "%(playlist_title|playlist)s/%(playlist_index)02d - %(title)s [%(id)s] [%(acodec)s].%(ext)s"
                .to_string();

        let cookies_yt = discover_cookie_path(
            roots.env_cookies_yt.as_deref(),
            roots.data_local_dir.as_deref(),
            roots.exe_dir.as_deref(),
            cookie_filename("youtube"),
        );
        let cookies_jhs = discover_cookie_path(
            roots.env_cookies_jhs.as_deref(),
            roots.data_local_dir.as_deref(),
            roots.exe_dir.as_deref(),
            cookie_filename("hotstar"),
        );

        Self {
            download_dir: roots.download_dir,
            cookies_yt,
            cookies_jhs,
            video_template,
            audio_template,
            playlist_video_template,
            playlist_audio_template,
        }
    }

    pub fn get_cookie_for_url(&self, url: &str) -> Option<&Path> {
        let lower = url.to_lowercase();
        if lower.contains("hotstar.com") || lower.contains("jiohotstar.com") {
            self.cookies_jhs.as_deref()
        } else if lower.contains("youtube.com") || lower.contains("youtu.be") {
            self.cookies_yt.as_deref()
        } else {
            None
        }
    }
}

fn discover_cookie_path(
    env_override: Option<&Path>,
    data_local_dir: Option<&Path>,
    exe_dir: Option<&Path>,
    filename: &str,
) -> Option<PathBuf> {
    // 1. Environment variable override
    if let Some(p) = env_override {
        if p.exists() {
            return Some(p.to_path_buf());
        }
    }

    // 2. User AppData / LocalConfig directory
    if let Some(local_app_data) = data_local_dir {
        for folder_name in ["VampYTD", "vampytd"] {
            let candidate = local_app_data.join(folder_name).join(filename);
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }

    // 3. Executable parent directory
    if let Some(dir) = exe_dir {
        let candidate = dir.join(filename);
        if candidate.exists() {
            return Some(candidate);
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("vampytd_cfg_{}_{}", label, nanos));
        fs::create_dir_all(&dir).expect("Failed to create temp test dir");
        dir
    }

    #[test]
    fn test_cookie_discovery_precedence() {
        let root = make_temp_dir("precedence");
        let env_file = root.join("env-yt.txt");
        let app_dir = root.join("local");
        let exe_dir = root.join("exe");
        fs::create_dir_all(app_dir.join("VampYTD")).unwrap();
        fs::create_dir_all(&exe_dir).unwrap();

        let app_yt = app_dir.join("VampYTD").join("cookies-yt.txt");
        let exe_yt = exe_dir.join("cookies-yt.txt");
        let exe_jhs = exe_dir.join("cookies-jhs.txt");
        fs::write(&env_file, "env").unwrap();
        fs::write(&app_yt, "app").unwrap();
        fs::write(&exe_yt, "exe").unwrap();
        fs::write(&exe_jhs, "jhs").unwrap();

        let cfg = Config::from_roots(PathRoots {
            download_dir: root.join("dl"),
            data_local_dir: Some(app_dir.clone()),
            exe_dir: Some(exe_dir.clone()),
            env_cookies_yt: Some(env_file.clone()),
            env_cookies_jhs: None,
        });

        assert_eq!(cfg.cookies_yt.as_deref(), Some(env_file.as_path()));
        assert_eq!(cfg.cookies_jhs.as_deref(), Some(exe_jhs.as_path()));

        // Without env override, AppData wins over exe_dir
        let cfg2 = Config::from_roots(PathRoots {
            download_dir: root.join("dl"),
            data_local_dir: Some(app_dir),
            exe_dir: Some(exe_dir),
            env_cookies_yt: None,
            env_cookies_jhs: None,
        });
        assert_eq!(cfg2.cookies_yt.as_deref(), Some(app_yt.as_path()));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_get_cookie_for_url_routing() {
        let cfg = Config {
            download_dir: PathBuf::from("/tmp/dl"),
            cookies_yt: Some(PathBuf::from("/tmp/yt.txt")),
            cookies_jhs: Some(PathBuf::from("/tmp/jhs.txt")),
            video_template: String::new(),
            audio_template: String::new(),
            playlist_video_template: String::new(),
            playlist_audio_template: String::new(),
        };

        assert_eq!(
            cfg.get_cookie_for_url("https://www.youtube.com/watch?v=abc"),
            Some(Path::new("/tmp/yt.txt"))
        );
        assert_eq!(
            cfg.get_cookie_for_url("https://youtu.be/abc"),
            Some(Path::new("/tmp/yt.txt"))
        );
        assert_eq!(
            cfg.get_cookie_for_url("https://www.jiohotstar.com/in/movies/x"),
            Some(Path::new("/tmp/jhs.txt"))
        );
        assert_eq!(cfg.get_cookie_for_url("https://vimeo.com/12345"), None);
    }

    #[test]
    fn test_cookie_filename_mapping() {
        assert_eq!(cookie_filename("youtube"), "cookies-yt.txt");
        assert_eq!(cookie_filename("hotstar"), "cookies-jhs.txt");
        assert_eq!(cookie_filename("jiohotstar"), "cookies-jhs.txt");
        assert_eq!(cookie_filename("jhs"), "cookies-jhs.txt");
    }
}
