<p align="center">
  <img src="assets/og-image-dark.png" alt="VampYTD - Watch. Save. Go." width="100%">
</p>

<p align="center">
  <a href="https://github.com/vampdued/vampytd/releases"><img src="https://img.shields.io/badge/version-2.4.1-FF0A21?style=flat-square" alt="Version 2.4.1"></a>
  <img src="https://img.shields.io/badge/rust-2021_edition-FF0A21?style=flat-square&logo=rust&logoColor=white" alt="Rust 2021">
  <img src="https://img.shields.io/badge/platform-Windows_x64-0E0E12?style=flat-square&logo=windows&logoColor=white" alt="Windows x64">
  <img src="https://img.shields.io/badge/engine-yt--dlp-FF0A21?style=flat-square&logo=youtube&logoColor=white" alt="yt-dlp Engine">
  <img src="https://img.shields.io/badge/license-MIT-0E0E12?style=flat-square" alt="License MIT">
</p>

Unified high-performance YouTube downloader and Chrome Native Messaging Bridge with embedded Ratatui & Nucleo fuzzy terminal UI.

This repository is a **monorepo** containing both the core Rust CLI / native messaging engine and the Manifest V3 browser extension.

---

## 📁 Repository Structure

```
vampytd/
├── src/                      # Core Rust engine, GUI protocol helper & Native Messaging host
│   ├── bin/
│   │   └── vampytd_protocol.rs # Silent GUI-subsystem vampytd:// URI protocol handler
│   ├── bridge.rs             # Browser extension communication bridge (stdin/stdout JSON)
│   ├── colorizer.rs          # ANSI real-time stream colorizer & OSC 9;4 taskbar progress
│   ├── config.rs             # User configuration, path discovery & cookie routing
│   ├── cookies.rs            # Netscape cookie sanitization & session health audit
│   ├── deps.rs               # Dependency validation (yt-dlp, ffmpeg, JS runtimes)
│   ├── downloader.rs         # Stream sorting, series runner & yt-dlp execution
│   ├── main.rs               # CLI argument parsing & command dispatch
│   ├── notify.rs             # Native in-process Windows WinRT toast notifications
│   ├── protocol.rs           # Shared vampytd:// protocol parser & Windows Shell actions
│   ├── selection.rs          # Single, Combine & Multi-Version Series selection planner
│   └── tui.rs                # Interactive Ratatui + Nucleo fuzzy format picker (Vamp theme)
├── extension/                # Chrome / Brave / Edge browser extension (Manifest V3)
│   ├── background.js         # Background service worker & native port manager
│   ├── content.js            # YouTube in-page UI enhancements & context menus
│   ├── manifest.json         # Extension manifest with fixed deterministic ID
│   ├── popup.html/js         # Extension popup dashboard, tool diagnostics & Inter fonts
│   ├── fonts/                # Offline bundled Inter OTF font family
│   └── icons/                # Theme-adaptive SVG vector logos & PNG icons
├── assets/                   # Brand assets, multi-res .ico, app-icon.png & social cards
├── build.rs                  # Windows resource compiler embedding .ico into binaries
├── install.ps1               # Automated build, vdl alias, registry & protocol setup script
└── Cargo.toml                # Rust workspace dependencies & release profile
```

---

## 🌟 Key Features

- 🚀 **Unified Binary + Silent Protocol Helper**: `vampytd.exe` combines the interactive CLI/TUI downloader and Chrome/Edge Native Messaging Bridge (with a `vdl` short CLI alias), paired with `vampytd-protocol.exe` for zero-console Windows toast actions.
- 🔍 **Embedded Fuzzy Selector (No external `fzf` required)**: Features a custom YouTube Crimson-themed TUI powered by **Ratatui** and **Nucleo-Matcher** (the multi-threaded fuzzy engine behind the Helix editor).
- 📦 **Multi-Version Series Downloads**:
  - Tag multiple video streams in your preferred order with `Space` (`[1]`, `[2]`, ...) to download sequential versions in one run.
  - Pair a single tagged audio track across multiple tagged videos (`[+]`), or download multiple audio tracks as standalone audio jobs.
  - Supports comma-separated CLI format series (e.g., `vdl <url> -f 401+ba,313+251,ba`) with resilient per-job reporting and clean `Ctrl+C` abort (`exit 130`).
- 🎨 **Dynamic Stream Inspector**:
  - **YouTube Premium Stream Detection**: Detects format `616` (1080p Enhanced Bitrate) with `[PREM]` gold badging and top-tier ranking.
  - **Filesize Estimation**: Calculates approximate sizes (`~XX.X MB`) for adaptive/HLS streams missing Content-Length headers.
  - **Delivery Protocol Column (`PROTO`)**: Clear tagging for `https`, `m3u8`, and `dash` streams.
  - **Rich Audio Diagnostics**: Detailed sampling rates and audio channels (e.g. `Opus 48k [hi]`, `AAC 48k 5.1 [en]`).
  - **Smart Codec Ranking**: Quality sorting using efficiency multipliers (AV1 2.0x, VP9/HEVC 1.45x, H.264 1.0x).
  - Pure numeric bitrate column (`2540k`, `128k`) indexed for fuzzy searching, **`4K 2160p HDR`** badges, and multi-track language tagging.
- 🔔 **Native Windows 11 Integration**:
  - In-process WinRT `ToastNotification` payloads (zero PowerShell subprocesses) with brand icon, Notification Center tag replacement, and interactive **Play**, **Show in Folder**, and **Open Folder** buttons via `vampytd://`.
  - Real-time Windows Terminal `OSC 9;4` tab ring & taskbar progress bar updates (`yt-dlp`, `aria2c`, and indeterminate muxing states).
- 🍪 **Smart Cookie Management & Sanitizer**:
  - Automatically strips third-party ad/tracking telemetry (DoubleClick, Analytics) and retains essential authentication tokens (`LOGIN_INFO`, `SID`, `HSID`, `SSID`).
  - 1-click file import & drag-and-drop right inside the Chrome/Edge extension popup.
  - Built-in `vdl cookies status` CLI audit tool reporting session validity, token checklists, and days remaining.
- 🌐 **Seamless Browser Extension Bridge**: One-click download trigger directly from YouTube pages in Chrome, Brave, and Edge via Chrome Native Messaging.

---

## 📋 Prerequisites

VampYTD leverages dedicated media engines for streaming and multiplexing. You can install the recommended tools on Windows with `winget`:

```powershell
# Required: Downloader and media multiplexer
winget install yt-dlp Gyan.FFmpeg

# Optional: Multi-connection download accelerator
winget install aria2

# Optional: JavaScript runtime for player extraction
winget install OpenJS.NodeJS.LTS
```

---

## 🚀 Quick Install (Windows PowerShell)

Because VampYTD is hosted on a public GitHub repository, you can download, extract, and install the latest pre-compiled release binary and browser extension with a single PowerShell command—no GitHub CLI, Git, or Rust installation required:

```powershell
$zip = "$env:TEMP\VampYTD.zip"; $dir = "$env:TEMP\VampYTD-Install"; $url = ((Invoke-RestMethod "https://api.github.com/repos/vampdued/vampytd/releases/latest").assets | Where-Object { $_.name -like "*.zip" } | Select-Object -First 1).browser_download_url; Invoke-WebRequest -Uri $url -OutFile $zip; Expand-Archive -Path $zip -DestinationPath $dir -Force; & "$dir\install.ps1" -SkipBuild; Remove-Item -Path $zip, $dir -Recurse -Force
```

> **Note**: This automatically deploys `vampytd.exe`, the `vdl.exe` short CLI alias, `vampytd-protocol.exe` (silent toast action handler), and the extension to `%LOCALAPPDATA%\VampYTD`, sets up Native Messaging host registry keys, registers Windows `AppUserModelId` notifications and the `vampytd://` URI protocol, and adds `%LOCALAPPDATA%\VampYTD` to your user PATH.

<details>
<summary><b>Alternative: Manual Release Download</b></summary>

1. Download the latest `VampYTD-v*-windows-x64.zip` from [GitHub Releases](https://github.com/vampdued/vampytd/releases/latest).
2. Extract the ZIP archive to a folder.
3. Open PowerShell inside the extracted folder and run:
   ```powershell
   .\install.ps1 -SkipBuild
   ```
</details>

<details>
<summary><b>Alternative: Install via GitHub CLI (gh)</b></summary>

If you have the GitHub CLI (`gh`) installed, you can download and install directly:
```powershell
gh release download -R vampdued/vampytd --pattern "*.zip" --dir "$env:TEMP\VampYTD-Install" --clobber; Expand-Archive "$env:TEMP\VampYTD-Install\*.zip" -DestinationPath "$env:TEMP\VampYTD-Install\extracted" -Force; & "$env:TEMP\VampYTD-Install\extracted\install.ps1" -SkipBuild; Remove-Item "$env:TEMP\VampYTD-Install" -Recurse -Force
```
</details>

---

## 🛠️ Build & Install from Source

To build from source using the public Git repository:

```powershell
# 1. Clone the public repository
git clone https://github.com/vampdued/vampytd.git
cd vampytd

# 2. Build the release binary and register Native Messaging
.\install.ps1
```

*(Requires the [Rust toolchain](https://rustup.rs)).*

To skip rebuilding the binary when re-deploying configuration or extension changes:
```powershell
.\install.ps1 -SkipBuild
```

### Loading the Browser Extension:
1. Open **`chrome://extensions`** (or **`edge://extensions`** / **`brave://extensions`** / **`vivaldi://extensions`**).
2. Enable **Developer mode** (toggle in the top-right corner).
3. Click **Load unpacked** and select the extension directory:
   - **Prebuilt / Quick Install**: `%LOCALAPPDATA%\VampYTD\extension`
   - **Local Source Repo**: `vampytd\extension` (or `%LOCALAPPDATA%\VampYTD\extension`)

---

## ⌨️ TUI Keyboard Controls

When running in interactive mode, the terminal opens the stream selector:

| Key | Action |
| :--- | :--- |
| `↑` / `k`, `↓` / `j` | Move selection up / down |
| `/` | Focus search bar (type filter text) |
| `v` | Filter to Video-only streams |
| `a` | Filter to Audio-only streams |
| `h` | Filter to HD+ streams (1080p and above) |
| `c` | Reset active filter |
| `Space` | Tag / untag stream in order (`[1]`, `[2]`, ...) for combining or series downloads |
| `Enter` | Download highlighted stream, combined pair, or tagged series |
| `Esc` / `q` | Cancel / Exit |

---

## 💻 CLI Usage

Both `vampytd` and the shorter **`vdl`** alias work identically from any terminal.

### Interactive Mode (Default)
```powershell
vdl https://www.youtube.com/watch?v=VIDEO_ID
```

### Quick Modes & Series Format Selectors
```powershell
# Best quality available
vdl https://www.youtube.com/watch?v=VIDEO_ID --mode quick-max

# Full HD (1080p)
vdl https://www.youtube.com/watch?v=VIDEO_ID --mode quick-1080p

# Ultra HD (4K)
vdl https://www.youtube.com/watch?v=VIDEO_ID --mode quick-4k

# Explicit format or comma-separated multi-version series
vdl https://www.youtube.com/watch?v=VIDEO_ID -f 401+ba,313+251,ba
```

### Playlists
```powershell
# Single video from a playlist URL (default — strips playlist params)
vdl "https://www.youtube.com/watch?v=VIDEO_ID&list=PLAYLIST_ID"

# Full playlist
vdl "https://www.youtube.com/playlist?list=PLAYLIST_ID" --playlist

# Specific playlist items (e.g. items 1 to 5)
vdl https://www.youtube.com/playlist?list=PLAYLIST_ID --playlist --items 1-5
```

### Update yt-dlp
```powershell
vdl update
```

### Cookie Management (Sanitized Auth)
```powershell
# Audit health and validity of saved cookies
vdl cookies status

# Sanitize and import any Netscape cookies.txt file
vdl cookies import "C:\path\to\downloaded_cookies.txt"

# Clear saved cookies
vdl cookies clear
```

### Native Messaging Host Mode (Automated)
```powershell
vampytd bridge
```
*Invoked automatically by the browser extension via standard I/O length-prefixed JSON.*

---

## 🔒 Security & Privacy

- **Local Execution**: All media operations and downloads execute directly on your local system.
- **Zero Telemetry**: VampYTD does not collect, log, or send any telemetry, usage patterns, or analytics.
- **Sanitized Authentication**: The cookie sanitizer actively deletes third-party tracking, ad-targeting, and analytics identifiers before storing YouTube session cookies.
- **Direct Native Messaging**: Extension communication operates over standard OS input/output pipes with no local web server or open listening ports.

---

## ❓ Troubleshooting & FAQ

<details>
<summary><b>Extension displays "Offline" or fails to connect to bridge</b></summary>

1. Confirm that `install.ps1` was executed to register the host in the Windows Registry.
2. Fully restart your browser (close all browser windows) so native messaging host registrations take effect.
3. Check `chrome://extensions` to ensure the unpacked extension is loaded from `%LOCALAPPDATA%\VampYTD\extension`.
</details>

<details>
<summary><b>Video downloads succeed but lack audio or fail during merge</b></summary>

High-resolution streams require `ffmpeg` to merge separate video and audio tracks. Verify that `ffmpeg` is present in your system PATH by running `ffmpeg -version`. To install:
```powershell
winget install Gyan.FFmpeg
```
</details>

<details>
<summary><b>How do I keep yt-dlp up to date?</b></summary>

Run the included update command in your terminal:
```powershell
vdl update
```
</details>

<details>
<summary><b>Windows Defender flags or quarantines the local binary</b></summary>

Unsigned locally built binaries in `%LOCALAPPDATA%\VampYTD` can occasionally trigger false-positive heuristics. Run `install.ps1` in an elevated PowerShell (which registers the folder exclusion automatically), or add `%LOCALAPPDATA%\VampYTD` manually in **Windows Security → Virus & threat protection → Exclusions**:
```powershell
Add-MpPreference -ExclusionPath "$env:LOCALAPPDATA\VampYTD"
```
</details>

---

## 📄 License

MIT
