# 哲风本地壁纸（wallpaper-rs）

纯 Rust 原生 Windows 11 桌面动态壁纸与图标整理软件。零外部运行时依赖（无需 Electron / Chromium / mpv / ffmpeg），安装包仅 **~7.7 MB**。

## 核心特性
- **4K 动态视频 & 静态图片壁纸**：基于 Windows 原生 Media Foundation (`IMFMediaEngine`) 硬件解码挂载桌面 `WorkerW`（兼容 Windows 11 24H2 / 25H2 / 26H2），支持无缝循环、静音/音量、倍速、缩放模式（填充 / 适应 / 拉伸）、多屏选择、前台全屏自动暂停与锁屏暂停。
- **稳定性自愈**：`explorer.exe` 重启自愈、切静态壁纸重建 `WorkerW` 自动重建宿主窗口、显示器热插拔/分辨率/DPI 自动重定位、单实例互斥锁唤醒。
- **免费在线壁纸广场**：内置 **Bing 每日壁纸（4K UHD）** 与 **Wallhaven 4K 广场**（原生 WinHTTP + HTTP/2 多路复用 + 并发限流 + 代际取消 + 退避重试 + 100MB 磁盘缓存自动淘汰）。
- **macOS 风格左侧图标整理 Dock**：自动扫描桌面与公共桌面，提取高清透明系统图标，支持悬停放大、搜索、分类筛选、置顶、自动热刷新、鼠标离开 `280ms` 自动缩回（非对称滞回热区防闪烁）、一键隐藏/恢复原生桌面图标。
- **三层防丢桌面图标保护**：正常退出恢复、Panic 崩溃钩子恢复、内核级 `--watchdog <pid>` 守护子进程（0% CPU，防任务管理器强杀）。

## 工程结构
```text
wallpaper-rs/
├── Cargo.toml
├── build.rs              # 调用 windres 嵌入多尺寸应用图标
├── installer.iss         # Inno Setup 6 安装包打包脚本
├── assets/               # app.ico / app.png / app.rc
└── src/
    ├── main.rs           # 入口、单实例锁、Panic 钩子、--watchdog 分流
    ├── config.rs         # 全局常量、数据模型与 JSON 持久化
    ├── desktop.rs        # Win32 WorkerW、多屏枚举、全屏/锁屏检测、单实例锁
    ├── player.rs         # Media Foundation 动态视频播放线程与看门狗
    ├── plaza.rs          # WinHTTP HTTP/2 在线壁纸广场与缓存淘汰
    ├── library.rs        # 本地目录扫描、缩略图缓存、WebP 转码
    ├── dock.rs           # 桌面图标扫描、真实图标提取、显隐控制、守护进程
    ├── tray.rs           # 原生 Win32 系统托盘图标与右键菜单
    └── ui/
        ├── mod.rs        # 主状态编排、后台事件轮询、顶栏与底栏
        ├── theme.rs      # 配色、字体、矢量图标与通用设置控件
        ├── layout.rs     # 自适应卡片网格与 Cover 等比裁剪 UV 计算
        ├── gallery.rs    # 本地壁纸库画廊页面
        ├── plaza.rs      # 在线壁纸广场页面
        ├── settings.rs   # 偏好设置页面
        └── dock.rs       # 左侧 macOS 风格图标整理 Dock 视口
```

## 构建与打包
```powershell
# 编译 Release
cargo build --release

# 运行全部测试
cargo test --release

# 使用 Inno Setup 6 生成安装包
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" installer.iss
```

## 数据目录
运行时配置与缓存存放于 `%APPDATA%\wallpaper-rs\`（`config.json`、`thumbs/`、`wallpapers/`、`downloads/`、`plaza_thumbs/`、`dock_icons/`、`icons_hidden.flag`、`crash.log`）。
