# WallpaperSlider_Rust

基于 [ShufflePaper](https://github.com/jcsm/ShufflePaper) 的理念，使用 **纯原生 Win32 + Rust**（无 Node.js、无 WebView2、无 OpenGL/GPU 上下文）重构的极致轻量化 Windows 壁纸轮播工具。
性能表现: 常驻内存1M左右
<img width="1252" height="113" alt="Argus_2026-12-23_15-50-56" src="https://github.com/user-attachments/assets/a4d1f166-3253-474b-9400-5fd08872ed68" />

主界面
<img width="1002" height="1086" alt="WallpaperSlider_2026-12-23_15-50-14" src="https://github.com/user-attachments/assets/957cb63c-60d4-429e-9407-26a5eac069bb" />




## 核心特性

- **极致轻量（目标内存 < 10 MB，后台空载 CPU ≈ 0%）**
  - 移除 `eframe`/`egui` GPU 渲染引擎和 `tray-icon` 抽象层，直接使用原生 Win32 GUI（Common Controls v6 + Per-Monitor DPI v2）与原生 `Shell_NotifyIconW` 系统托盘。
  - **事件驱动调度**：后台线程基于 `Condvar` 精确休眠到下一次切换时间点（暂停或未配置目录时零唤醒）。
  - 关闭主窗口最小化到托盘后自动停止 UI 倒计时定时器，并调用 `SetProcessWorkingSetSize` 回收工作集内存。
- **可靠的系统托盘交互**
  - **左键双击**托盘图标直接打开并聚焦主界面。
  - **右键菜单**基于同步 `TrackPopupMenu(..., TPM_RETURNCMD)`，在主窗口隐藏或显示状态下均 100% 响应：
    - 顶部实时显示各屏幕当前壁纸文件名；
    - 下一张 / 上一张 / 暂停或继续轮播；
    - 子菜单一键切换「壁纸显示方式」与「情景模式」；
    - 打开主界面 / 退出。
  - 支持 `TaskbarCreated` 消息，资源管理器重启后自动恢复托盘图标。
- **双屏 / 三屏 / 多屏不同壁纸**
  - 主枚举使用 Windows `IDesktopWallpaper` COM 接口；当驱动或系统导致 `GetMonitorRECT` / `GetMonitorDevicePathCount` 异常时，自动通过 `EnumDisplayMonitors` + `GetMonitorInfoW` + `EnumDisplayDevicesW` 回退识别全部活动显示器，并在日志中输出完整诊断信息。
  - **第三方桌面/Shell 兼容（多屏跨区合成引擎，兼容 [rustyfiles](https://github.com/gelenmedya/rustyfiles)）**：当第三方桌面替代了 `explorer.exe`（或 `rustyfiles` 启用 Shell 模式读取全局壁纸并按显示器裁剪时），自动将各屏幕壁纸按所选显示方式与真实虚拟桌面坐标 `(m.left - min_x, m.top - min_y)`（支持负坐标、不同分辨率、2/3/N 屏）合成为单张虚拟桌面 BMP（原子写入并交替使用 `composite_a.bmp` / `composite_b.bmp`），以 **`Span` 跨区模式（`WallpaperStyle=22`、`TileWallpaper=0`）** 写入注册表、同步 `IDesktopWallpaper` COM 并发送 `WM_SETTINGCHANGE (0x14)` 通知，与 Windows Explorer 和 `rustyfiles` 的 `Position::Span` 算法 1:1 对齐。也可在界面中手动勾选 **「第三方桌面兼容模式 (合成多屏大图)」** 强制启用。
  - 支持 **独立模式（每屏不同壁纸）** 与 **同步模式（所有屏幕相同壁纸）**。
  - 支持为每台显示器单独设置 **独立壁纸目录**（留空则回退到主目录或情景目录）。
  - 支持对单个屏幕单独「换一张」或「定位」文件。
- **显示当前壁纸名称**
  - 主界面按显示器卡片实时显示当前使用的壁纸文件名。
  - 托盘悬停 tooltip 与右键菜单顶部实时同步各屏幕当前壁纸名称。
- **壁纸显示方式设置**
  - 支持 Windows 全部 6 种显示方式，切换立即生效：
    - `填充 (Fill)`、`适应 (Fit)`、`拉伸 (Stretch)`、`平铺 (Tile)`、`居中 (Center)`、`跨区 (Span)`。
- **继承自 ShufflePaper 的功能**
  - 随机不重复（洗牌袋算法）与顺序轮播。
  - 轮播间隔支持 1 分钟～24 小时预设及自定义分钟数（1～10080）。
  - 多屏快照式「上一张 / 下一张」撤销与重做（最多 50 组）。
  - 支持 `jpg`、`jpeg`、`png`、`bmp`、`webp` 及 `svg`（`resvg 0.45` 按显示器分辨率渲染并缓存为 PNG）。
  - 可选扫描子文件夹、全屏应用自动暂停、情景规则（工作 / 个人时段目录切换）、开机自启动、单实例保护及滚动日志。

## 路径说明

- **配置文件**：`%APPDATA%\WallpaperSlider\settings.json`
- **日志文件**：`%LOCALAPPDATA%\WallpaperSlider\logs\wallpaperslider.log`
- **SVG 缓存**：`%LOCALAPPDATA%\WallpaperSlider\svg_cache\`

## 构建方式

在 Windows（需安装 Rust 与 Visual Studio Build Tools）下运行：

```powershell
cargo test --lib
cargo build --release
```

产物位于 `target\release\wallpaper-slider.exe`。

重新生成应用图标可执行：

```powershell
cargo run --example gen_icon
```

## 许可

请参阅仓库根目录下的 [LICENSE](LICENSE)。
