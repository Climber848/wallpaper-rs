<div align="center">

<img src="assets/app.png" alt="AuraPaper Logo" width="112" />

# 哲风本地壁纸（`wallpaper-rs`）

**轻量、纯 Rust 原生的 Windows 11 4K 动态壁纸引擎与 macOS 风格桌面图标整理 Dock。**

> **项目宗旨：** **极客精神 · 最快 · 最稳 · 最好用。**  
> 零 Electron · 零 Chromium · 零 FFmpeg/mpv · 安装包仅 **~7.7 MB**。

<p>
  <a href="README.md">English</a> ·
  <a href="README.zh-CN.md"><strong>简体中文</strong></a>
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

## ✨ 核心特性

- **原生 4K 动态视频 & 静态图片壁纸**
  - 基于 Windows 原生 **Media Foundation (`IMFMediaEngine`)** 硬件解码挂载于桌面图标层背后（`WorkerW`），完美兼容 Windows 11 24H2 / 25H2 / 26H2。
  - 支持无缝循环、静音/音量、倍速（`0.5×` – `2.0×`）、画面缩放（填充 / 适应 / 拉伸）、多显示器选择，以及静态图片 **WebP → PNG** 自动转码缓存。
- **智能节能与异常自愈**
  - 前台全屏游戏/视频自动暂停、`Win+L` 锁屏自动暂停节能。
  - `explorer.exe` 重启后自动重挂恢复播放；显示器热插拔、分辨率或 DPI 变更自动重定位。
- **免费在线壁纸广场（免 API Key）**
  - 内置 **Bing 每日壁纸（4K UHD，国内直连稳定）** 与 **Wallhaven 4K 广场**（支持分类、排序、关键词搜索与分页）。
  - 基于原生 **WinHTTP**（自动继承系统代理），启用 **HTTP/2 多路复用**、并发限流（上限 `4`）、代际号取消旧请求、退避重试 + 小图降级，以及 `100 MB` 上限自动淘汰磁盘缓存。
- **macOS 风格左侧图标整理 Dock**
  - 自动扫描当前用户与公共桌面所有快捷方式、文件夹与文件，提取高清透明系统图标。
  - 支持悬停放大、实时搜索、分类筛选、星标置顶、桌面增删自动热刷新（`3s`）、「此电脑 / 回收站」快捷入口与 **一键隐藏/恢复 Windows 原生桌面图标**。
  - **真 macOS 自动隐藏**：鼠标离开区域 `280ms` 后自动缩回贴边微光细条，采用全局 `GetCursorPos` + 非对称滞回热区彻底杜绝悬停闪烁。
- **三层防丢桌面图标保护**
  - 正常退出恢复、Panic 崩溃钩子恢复，以及 **0% CPU 内核级守护子进程（`--watchdog <pid>`）**——即使被任务管理器或 `Stop-Process -Force` 强杀，也能瞬间唤醒恢复桌面原生图标。
- **完整桌面体验**
  - 原生 Win32 系统托盘与右键菜单、单实例互斥锁唤醒已有窗口、开机自启、定时轮换、统一极简矢量线框图标。

---

## 🏗️ 系统架构

采用 **「非阻塞、多线程消息驱动」** 架构。`egui` 主渲染线程不执行任何阻塞 I/O（视频解码、HTTP 请求、缩略图生成、系统图标提取全部隔离在后台线程），模块间仅通过 `mpsc` 通道与 `AtomicU64` 通信。

```mermaid
flowchart TB
    Main["main.rs 入口\n单实例互斥锁 · Panic 恢复 · --watchdog 分流"]
    UI["src/ui/* 主线程 (eframe / egui)\n壁纸库 · 在线广场 · 设置 · 左侧 Dock"]

    subgraph Workers["后台工作线程 (std::sync::mpsc)"]
        Player["player.rs 视频播放线程\nWin32 宿主窗口 + Media Foundation"]
        Tray["tray.rs 系统托盘线程\nWin32 托盘图标 & 右键菜单"]
        Plaza["plaza.rs 在线请求\nWinHTTP HTTP/2 · 4 并发 · 代际取消"]
        Lib["library.rs / dock.rs 异步任务\n缩略图生成 · 系统图标提取"]
    end

    subgraph Win11["Windows 10 / 11 系统层"]
        WorkerW["Progman / WorkerW\n桌面图标背后渲染层"]
        SPI["SystemParametersInfoW\n静态壁纸 & 工作区 DPI"]
        Shell["Windows Shell API\nIShellItemImageFactory · ShellExecuteW"]
        WinHTTP["WinHTTP\n系统代理 · TLS · HTTP/2"]
    end

    Main --> UI
    UI <-->|"PlayerCommand / PlayerEvent"| Player
    UI <-->|"TrayCommand"| Tray
    UI <-->|"PlazaEvent + AtomicU64"| Plaza
    UI <-->|"mpsc 结果回传"| Lib

    Player --> WorkerW
    UI --> SPI
    Lib --> Shell
    Plaza --> WinHTTP
```

---

## 📁 工程结构

```text
wallpaper-rs/
├── Cargo.toml            # 依赖与 Release 瘦身配置（thin LTO、strip）
├── build.rs              # 调用 windres 嵌入多尺寸应用图标
├── installer.iss         # Inno Setup 6 安装包打包脚本
├── assets/               # app.ico、app.png、app.rc
└── src/
    ├── main.rs           # 入口、单实例锁、Panic 钩子、--watchdog 分流
    ├── config.rs         # 全局常量、枚举、数据模型与 JSON 持久化
    ├── desktop.rs        # WorkerW 定位、多屏枚举、全屏/锁屏检测、单实例锁
    ├── player.rs         # Media Foundation 播放内核、代际隔离、看门狗自愈
    ├── plaza.rs          # WinHTTP HTTP/2 客户端、Bing/Wallhaven 接口、缓存淘汰
    ├── library.rs        # 本地目录递归扫描、720px 缩略图、WebP 转码
    ├── platform/         # 跨平台抽象预留层（后续可接入 macOS / Linux）
    │   └── mod.rs        # DesktopBackend / WallpaperBackend / DockBackend 契约
    ├── dock.rs           # 桌面扫描、图标提取、显隐控制、退出守护进程
    ├── tray.rs           # 原生 Win32 系统托盘图标与右键菜单
    └── ui/
        ├── mod.rs        # 主状态编排、后台事件轮询、顶栏与底栏
        ├── theme.rs      # 深色配色、中文字体、矢量图标与通用控件
        ├── layout.rs     # 自适应卡片网格与 Cover 等比裁剪 UV 计算
        ├── gallery.rs    # 本地壁纸库画廊页面
        ├── plaza.rs      # 在线壁纸广场页面
        ├── settings.rs   # 偏好设置与缓存管理页面
        └── dock.rs       # 左侧 macOS 风格 Dock 视口与整理抽屉
```

---

## 🚀 快速开始

### 方式一：直接安装（推荐）
前往 [Releases](https://github.com/Climber848/wallpaper-rs/releases) 页面下载 `WallpaperRs-Setup-0.2.7.exe` 运行即可，免管理员权限（支持桌面/开始菜单快捷方式与完整卸载）。

| 软件 | 完整离线安装包体积 | 运行时方案 |
| :--- | :--- | :--- |
| **哲风本地壁纸（`wallpaper-rs`）** | **~7.7 MB** | 纯 Rust + 系统 Media Foundation + WinHTTP |
| Lively Wallpaper（完整离线包） | ~200 – 315 MB | .NET + WebView2/CEF + mpv/VLC 等组件 |

### 方式二：从源码编译

**环境要求**
- Windows 10 / 11（x64）
- [Rust](https://rustup.rs/) 工具链（`x86_64-pc-windows-gnu` 配合 MinGW-w64/`windres`，或 `x86_64-pc-windows-msvc` 配合 VS Build Tools）
- 可选：[Inno Setup 6](https://jrsoftware.org/isinfo.php)（用于生成安装包）

```powershell
git clone https://github.com/Climber848/wallpaper-rs.git
cd wallpaper-rs

# 运行全部测试
cargo test --release

# 编译优化后的 Release 可执行文件（约 20 MB，已 strip + thin LTO）
cargo build --release

# 可选：生成 Windows 安装包（约 7.7 MB）
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" installer.iss
```

---

## 💡 工程亮点与踩坑记录

| 难点 / 坑 | 解决方案 |
| :--- | :--- |
| **Win11 24H2/25H2/26H2 `WorkerW` 层级变更** | 同时兼容传统顶层兄弟 `WorkerW` 与新版 `Progman` 子级 `WorkerW`。 |
| **静态壁纸切回视频报错误码 `4`（`0x80070578`）** | `SPI_SETDESKWALLPAPER` 会销毁并重建 `WorkerW`。现改为 `StopVideo` 时销毁宿主窗口，每次播放与巡检前校验 `IsWindow` 及最新 `WorkerW`。 |
| **中文 / 全角括号路径解析失败** | `IMFMediaEngine::SetSource` 对中文 UTF-8 百分号编码兼容性差，保留原始 Unicode 字符仅转义 URI 保留分隔符（`%`、`#`、`?`、空格）。 |
| **自动隐藏侧边栏悬停闪烁** | 改用全局 `GetCursorPos` + 覆盖左侧 `8px` 间隙的非对称滞回热区 + `280ms` 离开防抖。 |
| **强杀进程导致桌面空白** | 启动极轻量 `--watchdog <pid>` 子进程，通过内核 `WaitForSingleObject(INFINITE)` 阻塞等待（0% CPU），任意方式退出均自动恢复原生桌面图标。 |

---

## 📂 数据与缓存目录

所有本地数据均位于 `%APPDATA%\wallpaper-rs\`：

| 路径 | 说明 |
| :--- | :--- |
| `config.json` | 壁纸库索引、置顶图标与全部偏好设置 |
| `thumbs/` | 本地壁纸缩略图缓存（最大边长 `720px`） |
| `wallpapers/` | 静态壁纸转码缓存（如 WebP → PNG） |
| `downloads/` | 在线广场下载的原图 |
| `plaza_thumbs/` | 在线广场预览图缓存（上限 `100 MB` 自动淘汰） |
| `dock_icons/` | 左侧 Dock 提取的 `96×96` 透明系统图标缓存 |
| `icons_hidden.flag` | 原生桌面图标隐藏状态标记（守护恢复用） |
| `crash.log` | 仅在发生 panic 崩溃时生成 |

---

## ❓ 常见问题

- **AV1 / HEVC 编码的 `.mp4` 在其他纯净 Windows 电脑上无法播放？**  
  Media Foundation 依赖系统解码器，在微软商店安装免费的 *AV1 Video Extension* 或 *HEVC 视频扩展* 即可，或优先使用通用 H.264 `.mp4`。
- **隐藏原生桌面图标后如何恢复？**  
  可点击左侧 Dock 顶部的眼睛图标、系统托盘右键菜单，或在 **设置 → 启动与自动化** 中恢复；正常退出或强杀软件也会自动恢复。

---

## 📄 开源协议

本项目基于 [MIT License](LICENSE) 开源。
