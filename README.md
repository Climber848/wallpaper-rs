<div align="center">

<img src="assets/app.png" alt="AuraPaper Logo" width="112" />

# AuraPaper (`wallpaper-rs`)

**A lightweight, native Rust 4K live wallpaper engine & macOS-style desktop icon dock for Windows 11.**

> **Project Manifesto:** **Geek Spirit · Fastest · Most Stable · Best to Use.**  
> Zero Electron. Zero Chromium. Zero FFmpeg/mpv. Just a **~7.7 MB** native installer.

<p>
  <a href="README.md"><strong>English</strong></a> ·
  <a href="README.zh-CN.md">简体中文</a>
</p>

<p>
  <img src="https://img.shields.io/badge/version-0.2.7-40A9FF?style=flat-square" alt="Version" />
  <img src="https://img.shields.io/badge/Rust-2024%20Edition-DEA584?style=flat-square&logo=rust&logoColor=white" alt="Rust" />
  <img src="https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011-0078D4?style=flat-square&logo=windows&logoColor=white" alt="Windows" />
  <img src="https://img.shields.io/badge/Installer-~7.7%20MB-2ECC71?style=flat-square" alt="Installer Size" />
  <img src="https://img.shields.io/badge/License-MIT-7265FF?style=flat-square" alt="License" />
</p>

</div>

---

## ✨ Features

- **Native 4K Video & Image Wallpapers**
  - Hardware-decoded dynamic video playback via Windows **Media Foundation (`IMFMediaEngine`)** attached behind desktop icons (`WorkerW`), supporting Windows 11 24H2 / 25H2 / 26H2.
  - Seamless looping, mute/volume, playback speed (`0.5×` – `2.0×`), scaling modes (`Fill` / `Fit` / `Stretch`), multi-monitor targeting, and automatic **WebP → PNG** transcoding for static wallpapers.
- **Smart Resource Saving & Self-Healing**
  - Auto-pause during fullscreen games/videos and on workstation lock (`Win+L`).
  - Automatic recovery after `explorer.exe` restarts or `SPI_SETDESKWALLPAPER` desktop layer rebuilds.
  - Automatic repositioning on monitor hot-plug, resolution, or DPI scaling changes.
- **Free Online Wallpaper Plaza**
  - Built-in, API-key-free sources: **Bing Daily Wallpaper (4K UHD)** and **Wallhaven 4K** (search, categories, sorting, pagination).
  - Native **WinHTTP** client with automatic system proxy support, **HTTP/2 multiplexing**, bounded concurrency (4 workers), generation-based cancellation, retry with small-thumbnail fallback, and a self-pruning `100 MB` disk cache.
- **macOS-Style Left Desktop Icon Dock**
  - Automatically mirrors your user & public desktop shortcuts, folders, and files with real high-DPI transparent shell icons.
  - Smooth hover magnification, live search, category filters, pinned favorites, auto-watch hot refresh (`3s`), quick `This PC` & `Recycle Bin` access, and **one-click hide/restore native Windows desktop icons**.
  - **True macOS auto-hide**: retracts to a slim glowing edge bar `280ms` after the cursor leaves, using global `GetCursorPos` + asymmetric hysteresis hit-zones to eliminate hover flicker.
- **3-Layer Desktop Icon Safety Net**
  - Normal exit restore, panic-hook restore, and a **0% CPU kernel-wait watchdog process (`--watchdog <pid>`)** that restores native Windows desktop icons even if the app is force-killed from Task Manager.
- **System Integration**
  - Native Win32 system tray icon & menu, single-instance lock with existing-window focus handoff, optional launch on Windows startup, auto-rotation timer, and crisp unified vector icons across the UI.

---

## 🏗️ Architecture

AuraPaper uses a **non-blocking, message-driven multi-threaded architecture**. The `egui` UI thread never performs blocking I/O (video decoding, HTTP requests, thumbnail generation, or shell icon extraction).

```mermaid
flowchart TB
    Main["main.rs\nSingle-Instance Lock · Panic Hook · --watchdog Dispatch"]
    UI["src/ui/* (eframe / egui)\nGallery · Plaza · Settings · Left Dock"]

    subgraph Workers["Background Threads (std::sync::mpsc)"]
        Player["player.rs\nWin32 Host Window + Media Foundation"]
        Tray["tray.rs\nWin32 System Tray & Menu"]
        Plaza["plaza.rs\nWinHTTP HTTP/2 · 4-Worker Queue · Cancel Gen"]
        Lib["library.rs / dock.rs\nThumbnails & Shell Icon Extraction"]
    end

    subgraph Win11["Windows 10 / 11 OS Layer"]
        WorkerW["Progman / WorkerW\nDesktop Wallpaper Layer"]
        SPI["SystemParametersInfoW\nStatic Wallpaper & DPI Work Area"]
        Shell["Windows Shell API\nIShellItemImageFactory · ShellExecuteW"]
        WinHTTP["WinHTTP\nSystem Proxy · TLS · HTTP/2"]
    end

    Main --> UI
    UI <-->|"PlayerCommand / PlayerEvent"| Player
    UI <-->|"TrayCommand"| Tray
    UI <-->|"PlazaEvent + AtomicU64"| Plaza
    UI <-->|"mpsc results"| Lib

    Player --> WorkerW
    UI --> SPI
    Lib --> Shell
    Plaza --> WinHTTP
```

---

## 📁 Project Structure

```text
wallpaper-rs/
├── Cargo.toml            # Dependencies & release optimization (thin LTO, strip)
├── build.rs              # Embeds multi-size app icon via windres
├── installer.iss         # Inno Setup 6 installer script
├── assets/               # app.ico, app.png, app.rc
└── src/
    ├── main.rs           # Entry point, single-instance lock, panic hook, watchdog
    ├── config.rs         # Constants, enums, data models, JSON persistence
    ├── desktop.rs        # WorkerW lookup, multi-monitor, fullscreen/lock detection
    ├── player.rs         # Media Foundation engine, generation isolation, watchdog
    ├── plaza.rs          # WinHTTP HTTP/2 client, Bing/Wallhaven API, LRU disk cache
    ├── library.rs        # Recursive media scan, 720px thumbs, WebP->PNG cache
    ├── platform/         # Cross-platform trait reservation (macOS / Linux ready)
    │   └── mod.rs        # DesktopBackend, WallpaperBackend, DockBackend traits
    ├── dock.rs           # Desktop scan, icon extraction, icon toggle, exit watchdog
    ├── tray.rs           # Native Win32 system tray icon & context menu
    └── ui/
        ├── mod.rs        # App state orchestration, event polling, top/bottom bars
        ├── theme.rs      # Palette, Chinese font loader, vector icons, widgets
        ├── layout.rs     # Responsive grid metrics & Cover-crop UV math
        ├── gallery.rs    # Local wallpaper gallery view
        ├── plaza.rs      # Online wallpaper plaza view
        ├── settings.rs   # Preferences & cache management view
        └── dock.rs       # macOS-style left dock viewport & organizer drawer
```

---

## 🚀 Quick Start

### Option 1: Installer (Recommended)
Download `WallpaperRs-Setup-0.2.7.exe` from the [Releases](https://github.com/Climber848/wallpaper-rs/releases) page and run it. No admin rights required (per-user install, includes desktop/start-menu shortcuts and clean uninstaller).

| App | Full Offline Installer Size | Runtime Model |
| :--- | :--- | :--- |
| **AuraPaper (`wallpaper-rs`)** | **~7.7 MB** | Pure Rust + OS Media Foundation + WinHTTP |
| Lively Wallpaper (full offline setup) | ~200 – 315 MB | .NET + WebView2/CEF + mpv/VLC assets |

### Option 2: Build from Source

**Prerequisites**
- Windows 10 / 11 (x64)
- [Rust](https://rustup.rs/) toolchain (`x86_64-pc-windows-gnu` with MinGW-w64/`windres`, or `x86_64-pc-windows-msvc` with VS Build Tools)
- Optional: [Inno Setup 6](https://jrsoftware.org/isinfo.php) to build the installer

```powershell
git clone https://github.com/Climber848/wallpaper-rs.git
cd wallpaper-rs

# Run tests
cargo test --release

# Build optimized release binary (~20 MB, stripped + thin LTO)
cargo build --release

# Optional: build Windows installer (~7.7 MB)
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" installer.iss
```

---

## 💡 Engineering Highlights

| Challenge | Solution |
| :--- | :--- |
| **Win11 24H2/25H2/26H2 `WorkerW` change** | Supports both legacy top-level sibling `WorkerW` and new `Progman` child `WorkerW` hierarchies. |
| **Error `4` (`0x80070578`) switching static → video** | `SPI_SETDESKWALLPAPER` rebuilds `WorkerW` and invalidates child HWNDs. `player.rs` destroys the host window on `StopVideo` and validates `IsWindow` + `WorkerW` on every play/watchdog tick. |
| **Unicode / bracket filenames in `IMFMediaEngine`** | Preserves raw Unicode characters in `file:///` URIs while escaping only URI delimiters (`%`, `#`, `?`, space). |
| **Auto-hide dock hover flicker** | Uses global Win32 `GetCursorPos` + asymmetric hysteresis hit-zones (covering the `8px` edge gap) + `280ms` leave debounce. |
| **Blank desktop after force-kill** | Spawns a lightweight `wallpaper-rs.exe --watchdog <pid>` using kernel `WaitForSingleObject(INFINITE)` (0% CPU) to restore native desktop icons on any exit. |

---

## 📂 Data & Cache Directory

All user data is stored locally under `%APPDATA%\wallpaper-rs\`:

| Path | Description |
| :--- | :--- |
| `config.json` | Library index, pinned dock items, and user settings |
| `thumbs/` | Local wallpaper thumbnails (`720px` max side) |
| `wallpapers/` | Transcoded static wallpaper cache (e.g., WebP → PNG) |
| `downloads/` | Full-resolution wallpapers downloaded from Plaza |
| `plaza_thumbs/` | Online preview cache (auto-pruned at `100 MB`) |
| `dock_icons/` | Cached transparent `96×96` shell icons for Left Dock |
| `icons_hidden.flag` | Safety flag used by watchdog recovery |
| `crash.log` | Generated only if an unexpected panic occurs |

---

## ❓ FAQ

- **Why does an AV1 or HEVC `.mp4` fail to decode on a fresh Windows PC?**  
  Media Foundation relies on system codecs. Install the official *AV1 Video Extension* or *HEVC Video Extensions* from the Microsoft Store, or use H.264 `.mp4` videos.
- **How do I restore native desktop icons if I ever hide them?**  
  Toggle them from the Dock eye icon, the system tray right-click menu, or **Settings → Startup & Automation**. Exiting or force-killing the app also restores them automatically.

---

## 📄 License

This project is licensed under the [MIT License](LICENSE).
