# WallpaperSlider_Rust

基于 [ShufflePaper](https://github.com/jcsm/ShufflePaper) 的理念，使用 **纯 Rust**（无 Node.js、无 WebView2）重构的轻量化 Windows 壁纸轮播工具，原生支持 **双屏 / 三屏 / 多屏独立不同壁纸**、**当前壁纸名称显示** 以及 **壁纸显示方式设置**。

## 核心特性

- **纯 Rust 轻量化架构**
  - 使用 `eframe` / `egui` 原生 GUI + Windows 原生 `IDesktopWallpaper` COM 接口 + 原生系统托盘（`tray-icon`）与原生文件夹选择框（`rfd`）。
  - 无需安装 Node.js 或 WebView2 运行时，编译产物为单一 `.exe`。
- **双屏 / 三屏 / 多屏不同壁纸**
  - 支持 **独立模式（每屏不同壁纸）** 与 **同步模式（所有屏幕相同壁纸）**。
  - 通过 Windows `IDesktopWallpaper` COM 接口精准枚举每台活动显示器（自动过滤未连接显示器），独立设置壁纸。
  - 支持为每一台显示器单独指定 **独立壁纸目录**（留空则自动回退到主目录或当前情景目录）。
  - 独立模式下同一轮优先为不同屏幕分配不重复的壁纸。
  - 支持对单个屏幕单独点击「换一张」或「定位文件」。
- **显示当前壁纸名称**
  - 主界面按显示器逐一显示当前正在使用的壁纸文件名（悬停可查看完整路径）。
  - 系统托盘右键菜单顶部实时显示各屏幕当前壁纸名称，托盘提示也会同步更新。
- **壁纸显示方式设置**
  - 支持 Windows 全部 6 种显示方式，切换后立即生效：
    - `填充 (Fill)`
    - `适应 (Fit)`
    - `拉伸 (Stretch)`
    - `平铺 (Tile)`
    - `居中 (Center)`
    - `跨区 (Span)`（单张宽幅壁纸横跨多屏）
  - 主界面和系统托盘右键菜单均可随时切换。
- **继承自 ShufflePaper 的实用功能**
  - 随机不重复（洗牌袋算法，全部展示一遍前不重复）与顺序轮播。
  - 轮播间隔支持 1 分钟至 24 小时预设及自定义分钟数（1~10080 分钟）。
  - 多屏快照式「上一张 / 下一张」撤销与重做历史（最多 50 组）。
  - 支持 `jpg`、`jpeg`、`png`、`bmp`、`webp` 及 `svg`（自动按目标显示器分辨率渲染并缓存为 PNG）。
  - 可选递归扫描子文件夹。
  - 全屏应用自动暂停（游戏 / 视频 / 演示模式，基于 `SHQueryUserNotificationState`）。
  - 情景规则（工作 / 个人时段自动切换目录，支持强制覆盖）。
  - Windows 开机自启动（注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`）。
  - 关闭窗口自动最小化到系统托盘，单实例运行保护。
  - 持久化滚动日志：`%LOCALAPPDATA%\WallpaperSlider\logs\wallpaperslider.log`。

## 配置文件与日志路径

- **配置文件**：`%APPDATA%\WallpaperSlider\settings.json`
- **日志文件**：`%LOCALAPPDATA%\WallpaperSlider\logs\wallpaperslider.log`
- **SVG 缓存**：`%LOCALAPPDATA%\WallpaperSlider\svg_cache\`

## 构建方式

### 在 Windows 上构建（推荐）

需要安装 Rust 工具链（`stable-x86_64-pc-windows-msvc`）及 Visual Studio Build Tools：

```powershell
# 运行单元测试
cargo test --lib

# 构建发布版单文件 exe
cargo build --release
```

编译产物位于 `target\release\wallpaper-slider.exe`。

### 通过 GitHub Actions 自动构建

推送到 `main` 分支或手动触发 `Build Windows Release` workflow，即可在 Actions Artifacts 中下载 `wallpaper-slider.exe`。

## 许可

请参阅仓库根目录下的 [LICENSE](LICENSE)。