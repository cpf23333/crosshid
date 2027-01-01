# CrossHid NSH 桌面版（Windows）

CrossHid 的当前默认桌面入口，使用 NSH 实现，复用现有 Rust 引擎 / HID / guard / verify / replay。
NSH 版已完成从原型到默认桌面入口的切换；旧 Tauri 源码已移除（可在历史提交回溯）。

> 说明：本页从「当前状态快照（2026-12-28）」起往下的逐轮开发记录属于历史档案，部分字段名、默认值和界面名称已被后续实现取代（例如 `rows` → `per_line`、「任务栏设备设置」→「设备显示与提醒」、新增的全局别名/能力标签/间距与边距/调色盘等）。当前有效结论以根 [README.md](../README.md) 和 [验证记录](../docs/验证记录.md) 为准。

## 设备库

NSH GUI 不内置设备支持；`device.toml`、设备界面和抓包夹具在独立仓库
[cpf23333/crosshid-devices](https://github.com/cpf23333/crosshid-devices)。
开发时 clone 到 `..\crosshid-devices`，再运行 `pwsh tools\sync-devices.ps1 -DataDir "$env:APPDATA\crosshid"`
把设备包构建到数据目录的 `devices/`；安装版也读取同一数据目录，不携带设备包副本。
当前雷柏设备包在本机实测为 **VT9 PRO V2**（当前通过接收器 `24AE:14A9` 接入）；社区资料也把 `24AE:14A9` 指向 V2，
但不是官方排他保证（接收器/固件/有线连接都可能改变 PID）。VT9 PRO 一代和其他变体尚未验证；
当前设备包只匹配已实测的 `0x14A9`；若需支持其他变体应先在设备库侧抓包验证并新增/适配变体包。

## 当前状态快照（2026-12-28）

- **任务栏电量条 v1（2026-12-28）**：原生 Win32 顶层工具窗口挂靠任务栏，只显示 HID 已连接且能读到 `%` 电量的设备；支持纯文字 / 设备图标+设备名+电量 / compact 图标+电量（省去名称但保留百分比与充电 ⚡）、`max_devices`（默认 4）、排序、方向感知布局与位置锚点；水平任务栏（底部/顶部）按 `per_line` 每行设备数 row-major 排布，垂直任务栏（左/右）按每列设备数使用紧凑堆叠单元（图标在上、电量与充电 ⚡ 在下，必要时退为单列）。旧 `rows` 配置自动迁移到 `per_line`。支持悬浮提示、双击打开主窗口并选中对应设备；水平方向自动避开 TrafficMonitor 等任务栏小组件。配置在 `%APPDATA%\crosshid\taskbar.toml`，设置页「任务栏电量条（Windows）」可修改。实现见 `src/taskbar_strip.rs`。
- **任务栏图标与多行（v2，2026-12-28）**：内置 mouse/keyboard/gamepad/headset/default 五类透明图标；图标优先级为 **用户手动（内置或自定义图片）> 设备包 `[ui.taskbar] icon` > `[device] type`（缺省按 HID usage 尝试推断）> 默认**；设备列表卡片左侧显示当前生效的任务栏图标预览，右侧 `⋮` 直接打开该设备的任务栏图标弹窗，可选择类型或 PNG/JPEG，自定义图片保存时复制并标准化到 `%APPDATA%\crosshid\taskbar-icons\<pack>.png`。新增 `rows`（默认 2，1–3）、`font_family`（任意已安装字体名，默认 `Microsoft YaHei`）、`font_unit`（`pt` 默认 / `px`；pt 按任务栏 DPI 用 `pt*dpi/72` 换算，96 DPI 下 9pt=12px）以及 `font_pt`（默认 9，5–24）、`font_px`（固定像素，默认 12，6–32）配置，按列排布、宽度/高度随内容和行数动态变化；设备包 `DeviceInfo.type` 与 `UiSpec.taskbar` 为可选字段，旧包兼容。
- **主题色（2026-12-28）**：设置页「主题色」支持绿色（默认）、蓝色、橙色、紫色预设和 `#RRGGBB` 自定义色；保存到 `settings.toml` 的 `[ui] accent`，通过 `theme.get`/`theme.save` 即时生效。影响主窗口外壳的选中边框、主按钮、强调文字；同时向设备 HTML 注入 `--xh-accent` / `--xh-accent-soft` / `--xh-on-accent` / `--xh-theme` CSS 变量，T88/Rapoo 的 `style.css` 已改为消费这些变量（opt-in，旧包仍用自身配色）；默认绿色保持与设备列表选中态一致。
- **任务栏外观（2026-12-28）**：`taskbar.toml` 新增 `background`（`auto` 采样任务栏 / `none` 透明 / `#RRGGBB` 自定义）、`name_align` 与 `value_align`（各 `left`/`right`，支持设备名靠左、电量靠右）和 `item_gap`（默认 6px）。透明模式使用 `WS_EX_LAYERED` + `UpdateLayeredWindow` per-pixel alpha；**默认背景为 `none`**（无背景）。设置页任务栏设置修改的是草稿，点击「保存任务栏设置」才持久化并刷新任务栏；设备卡片的图标弹窗仍自动保存。文字使用常规字重的可配置字体家族和字号（默认 Microsoft YaHei 9pt；可切换 pt/px 单位，px 模式可填 6–32px；设置页支持手填字体名或快捷切换微软雅黑 / 微软雅黑 UI / Segoe UI，tooltip 固定 Microsoft YaHei UI 13px）；渲染对齐 TrafficMonitor：ClearType RGB 覆盖率恢复 alpha、双行窗口 32px@96 DPI（每行 16px）、左右/列间 8px、默认标签-数值间距 6px、随 DPI 缩放。定时刷新同时直接重绘分层窗口，避免停在全透明空白状态。
- **设备列表侧栏（2026-12-28）**：默认宽 280px；使用 NSH `ResizablePanelGroup`，可拖动列表与详情间的分隔条在 220–480px 间调节，宽度自动保存到 `settings.toml` 的 `[ui] sidebar_width`。任务栏图标的直接入口为设备卡片右侧 `⋮`（弹窗编辑，无单项下拉菜单）。
- **任务栏诊断（2026-12-28）**：原生任务栏线程写 `%APPDATA%\crosshid\taskbar.log`（512 KiB 轮转 `.1`），按状态变化记录启动、隐藏原因、布局/设备变化、首帧渲染成功、`SetWindowPos` / `UpdateLayeredWindow` 失败与看门狗恢复，不逐秒刷屏。若应为可见但连续 3 秒没有成功分层渲染，1 秒定时器上的看门狗会强制 hide/show + `SetWindowPos` + 重绘（最多每 5 秒一次），并记录结果。日志 I/O 失败不影响任务栏。另有独立线程 `crosshid-taskbar-watchdog` 每秒检查 `WM_TIMER` 心跳：>5 秒无心跳记 WARN（30 秒冷却）并 `PostMessageW(WM_TIMER)` 尝试唤醒；心跳恢复记 INFO。它只读原子量、不阻塞 UI 锁；若任务栏线程彻底卡死，只能留下诊断记录。
- **设置页体验（2026-12-28）**：字体输入旁「选择字体…」打开已安装字体的搜索选择弹窗（GDI 枚举 169 个系统字体；选择只改草稿并实时预览）；任务栏设置未修改时保存按钮置灰、保存中显示「保存中…」；有未保存修改点返回/设置会弹出「放弃未保存的修改？」确认（继续编辑 / 放弃修改并返回，放弃会重新读取磁盘草稿）；新增「打开任务栏日志」按钮（Notepad 打开 `taskbar.log`）。
- **DirectWrite 实验渲染（2026-12-28）**：`taskbar.toml` 新增 `font_render = "gdi" | "dwrite"`（默认 `gdi`），设置页「文字渲染」可切换；`dwrite` 走 `src/dw_text.rs` 的独立 Win32 Direct2D/DirectWrite 实现：IDWriteTextLayout（NO_SNAP|CLIP、垂直居中、单行不换行）→ ID2D1DCRenderTarget（GDI 兼容、预乘 BGRA、96 DPI 目标）→ 逐像素预乘 alpha 合成进任务栏层；失败自动回退 GDI mask。线程内缓存 DWrite/D2D factory、DC render target 与文本格式。已生成 `target/taskbar-dwrite-default.png` / `taskbar-dwrite-grayscale.png` 预览，仍需人眼验收是否设为默认。
- **休眠 last-known（2026-12-28）**：`dim_sleeping`（默认 true）/`stale_grace_secs`（默认 300，0–3600）；无新读数时保留上次电量并 dim，可正常亮度，hover 显示 age（「上次读数 5 分钟前 · 可能休眠或暂无新读数」）；新鲜读数恢复；`last_known` 线程内存缓存，重启清空。设置页「休眠/无新读数」可调。
- **低电量提醒（2026-12-28）**：`low_battery_alert`（默认 true）、`low_battery_threshold`（5–100，默认 20）、`low_battery_followups`（默认 true，10%/5% 跟催）、`low_battery_sound`（默认 false）、`full_charge_alert`（默认 true）、`quiet_fullscreen`（默认 true）、`toast_notifications`（默认 false）；仅 fresh 0–100%、非充电触发一次，比阈值高 >10pp 或充电后重新武装；满电通知需先在充电中看到 <100%，每次充电只触发一次（启动即 100% 不触发），写 WARN `battery alert: full ...`；全屏/忙碌/演示/静默/锁屏时延迟事件，恢复后补日志并响一次；`hide_in_fullscreen`（默认 true）在全屏游戏/忙碌/演示/锁屏时直接隐藏 strip，退出全屏后自动恢复（与提醒静默独立）；设置页可调；每设备阈值/禁用见设备设置。`toast_notifications=true` 时用 Shell_NotifyIconW 托盘气泡发低电量/满电通知（默认关，实际弹出待本地验收）。
- **充电状态（2026-12-28 首版）**：设备包可选 listen `field.unit = "charge"`（0 未知 / 1 未充电 / 2 充电中）；Rapoo V2 加 `capabilities.charging`（status report 去掉 ID 后 offset 6，来自 Halo/BatteryHub 社区解析；真机充电回读待复核）；任务栏值文本追加 ⚡、hover「充电中」，充电时不触发告警并重新武装。
- **诊断报告 & 设备设置（2026-12-28 首版）**：设置页「生成诊断报告」→ `%APPDATA%\crosshid\diagnostics.txt`（app/OS/arch、data_dir、taskbar.toml、设备包/能力/当前值、taskbar.log 最近 32 KiB）并打开 Notepad，无自动上传；「任务栏设备设置」弹窗新增名称、任务栏显示/隐藏、每设备告警阈值、禁用提醒（自动保存），保留图标/自定义图片。
- **历史 / 预计续航（2026-12-28 首版）**：`history_enabled`（默认 true）写 `battery-history.json`，每设备最多每 30 分钟一点（充电切换可 60 秒），保留 30 天、文件上限 2MB（超限丢最旧样本）；hover 在近 24h 有 ≥4 个放电点、跨度 ≥2h、下降 ≥3pp 时仅显示保守「预计还可约 …」，充电/缺口不参与估算；设置页可关闭。未做历史图/12h forecast。
- **last-known 断开区分（2026-12-28）**：采集快照区分 fresh 值与连接状态；`keep_disconnected=false`（默认）时只有仍在连接但暂无新读数的设备保留 last-known，真正断开的设备立即移除；设为 true 可让断开设备也保留到 `stale_grace_secs` 宽限期结束。设置页「已断开」可切换。
- **诊断增强（2026-12-28）**：`diagnostics.txt` 新增 `hidapi scan` 的 HID 接口（VID/PID、interface、bus、usage page/usage、产品名）与各设备 24h/7d/30d 历史点数、ETA、12h forecast 摘要；自动把当前用户 profile 路径替换成 `%USERPROFILE%`、`\Users\<user>`；仍保留设备名/产品名/日志，分享前自行复查。
- **历史数据层（2026-12-28）**：`battery_history::chart_points` 输出指定窗口内按时间排序的样本（充电样本保留并标记）、`forecast_points` 用与 ETA 相同的保守近期趋势按小时外推 12h 并在 0% 停止；hover 图表 UI 尚未实现。

已完成并运行验证：

- NSH Rust host + TSX 主窗口：设备包列表、通用能力控件、设备包 HTML 自定义界面（NSH WebView2 + `dev_*` 桥）。
- 真实引擎桥：读取/listen/状态槽回显、`run_set/run_action/apply_initial`、错误显示；设置页（数据目录、重置、手动应用、重启）。
- 单实例 + 第二次启动重新唤起；关主窗到托盘（隐藏主窗、进程存活）。
- 默认 overlay：**per-pack AppView**（每包独立 VM/HostChannel/透明置顶顶层窗口 + 每包独立 UI 线程）；显示/隐藏、位置持久化/重置、整窗点击穿透切换。
  支持设备包 `ui/overlay.js` 预编译 TSX 自定义 bundle（加载入口 + 示例已验证）。
- 共享 `crosshid::caps::collect_caps`（Tauri/NSH 共用，带 `frame` 字段）；Tauri 也同步修了 read_write 无 frame 的旧 bug。
- release 构建成功；debug/release 内存粗略测量记录在下方。

仍未完成 / 明确缺口：

- **托盘**：根因已确认并修复（workspace 文件被 DSH 标为 Low Integrity；已改为 Medium，见「托盘根因确认」）。NSH `Tray.set` 已实测显示图标，并补上了 Tauri 的 per-pack 动态动作菜单、设置/打开数据目录入口、监听值 tooltip 刷新（见「托盘高级行为补齐」）。
- 设备包 **TSX 自定义 overlay UI** 已有预编译 bundle 加载入口（`<pack>/ui/overlay.js`，见下文“自定义 TSX overlay”），
  但现有设备包（devices/ 里的 T88/Rapoo）本身还没有自带自定义 TSX overlay bundle，默认仍用通用控件；
  `overlay.toml` 的 host API（catalog/state/get/save/action）与布局编辑器已移植（见「CHDL overlay.toml API + 编辑器」）；
  CHDL/wasm 透明 overlay 窗口已实现 Worker 版（NSH AppView + WebView + Blob Web Worker + Canvas + 原生拖动，见「CHDL/wasm 透明 overlay 窗口」）：
  overlay.demo 的 CHDL demo 已实际绘制，隐藏/显示、拖动、interactive/opacity、pointer/action、Worker init 与 frame 超时/重启失败路径已实测；
  真实 T88/Rapoo 没有 `[ui.overlay.regions]`，仅 overlay.demo 有片区声明。
- 设备 HTML：已内联静态资源，并补 `fetch`、`Image.src` 桥；**本轮**给每个设备包分配独立 loopback port，通过 NSH WebView 的
  `html + baseUrl + allowOrigin` 让相对路径 `fetch`、动态 `import()`、`new Worker(相对脚本)` 原生工作（见「设备 HTML 动态模块 / Worker 与 per-pack origin」）。
  仍是主窗口 WebView + shim，不是 Tauri 的独立子 WebView/label 绑定强隔离；不过本轮已加 Rust host 侧 session token→pack 绑定
  （见「设备 HTML 动态模块 / Worker 与 per-pack origin」），伪造/过期 session 会被拒绝、调用方 pack 参数被忽略。
- 真实设备写入：**用户确认真实设备上 T88 的灯效方案、背光亮度可以修改（写入成功）**；本会话点 Rapoo DPI 同值写入时
  `run_set` 返回 code 1（错误提示正常），这是该能力/传输路径的失败，不代表全局写路径不可用。成功写入的 NSH UI 路径仍需按设备再区分确认。
- **可分发打包/安装（本轮新增）**：已实现运行时资源路径解析 + 发布目录 + 便携 zip + NSIS 按用户安装器（无需管理员）；代码签名、自动更新/发布 CI 未做。最终已切换默认入口到 NSH，旧 Tauri 源码已从仓库移除。

历史验证记录（已归档，当前状态以 [当前验证记录](../docs/验证记录.md) 为准）：

- **当前 UI 状态（2026-12-27）**：悬浮窗功能（per-pack AppView 与 CHDL overlay）尚未完成产品设计，
  `ui/App.tsx` 的 `OVERLAYS_ENABLED = false` 已从主窗口、托盘、设置页隐藏全部入口，并停止启动时自动创建 AppView；
  相关 host/UI 代码保留，等设计定稿后再启用。

- 第 17 轮：`cargo test --lib` 60 passed、`cargo test -p crosshid-gui --lib` 7 passed、根/nsh-gui `cargo fmt --check` 通过、
  `nsh-gui` `cargo clippy` 零 warning、NSH debug + release 构建通过。
- 第 19 轮（每包独立 UI 线程重构后）：`nsh-gui` `cargo fmt --check` 通过、`cargo clippy` 零 warning、debug + release 重新构建通过；
  启动冒烟（`overlay-test` 数据目录，两个通用 AppView）：初始 = 主窗口 + T88 + Rapoo；
  点侧栏「显示 / 隐藏 AppView 悬浮窗」→ 只剩主窗口；再点一次 → 两个 AppView 恢复；
  stderr `[appview] 2 个 per-pack AppView 线程已启动` / `rapoo.vt9pro 启动` / `langtu.t88 启动`。


## 可分发打包 / 安装（本轮新增）

- 运行时资源根目录 `runtime_root()`：优先 `CROSSHID_NSH_HOME`；否则 exe 同目录有 `ui/bundle.js`（安装版布局）就用 exe 目录；
  开发时回退 `CARGO_MANIFEST_DIR`（`ui/.nsh/out`、`ui-overlay/.nsh/out`）。
  主窗口/overlay 的 bundle、capabilities、assets 都按这条路径找；AppOptions.icon 安装版找 `icons/icon.ico`，开发版回退仓库图标。
  另外给主窗口和 overlay AppView 设置了 `asset_base`（`assets/`），修复原开发版 `tray.png` 的 `asset:` 图片地址没有基目录的问题。
- 构建脚本：`nsh-gui/tools/build-installer.ps1`（可用 `-NshExe` / `-TargetDir` / `-OutRoot` / `-SkipUiBuild` / `-SkipHostBuild` / `-SkipInstaller`）。
  默认从 PATH 或 `target/nsh-spike/tools/dist/nsh/bin/nsh.exe` 找 NSH CLI；构建 `ui/App.tsx`、`ui-overlay/pack.tsx`（注意 overlay 入口叫 `pack.tsx`）、
  `cargo build --release -p crosshid-nsh --bin CrossHid`（与主库合并的 Cargo workspace，输出到根 `target/release/CrossHid.exe`；装配发布目录时保持 `CrossHid.exe`），再组装发布目录。
- NSIS 脚本：`nsh-gui/tools/installer.nsi`；默认安装到 `%LOCALAPPDATA%\Programs\CrossHid NSH`，按用户安装/卸载（`RequestExecutionLevel user`），
  创建开始菜单快捷方式和卸载注册表项，不携带设备包。便携 zip 也不携带设备包。
- 发布目录布局（`dist/CrossHid-NSH-0.1.0-win-x64/`）：
  `CrossHid.exe`、`ui/{bundle.js,capabilities.json,assets/}`、`ui-overlay/{bundle.js,capabilities.json}`、`icons/icon.ico`、`README.txt`。
- 本轮产物：`dist/CrossHid-NSH-0.1.0-win-x64.zip`、`dist/CrossHid-NSH-Setup-0.1.0.exe`（约 10.9MB installer）。
- 验证（2026-12-27）：
  - 便携目录直接运行：`[appview] 2 个 per-pack AppView 线程已启动`，主窗口 + 2 个 AppView 可见，
    `Shell_NotifyIconGetRect` 找到 tray icon `hwnd=12654194 uID=1 rect=2079,1392,2111,1440`。
  - NSIS `/S /D=<临时目录>` 安装成功（exit 0）；生成 `%APPDATA%\Microsoft\Windows\Start Menu\Programs\CrossHid NSH\CrossHid NSH.lnk`，
    shortcut target 指向安装目录 `CrossHid.exe`，Uninstall 注册表项/`Uninstall.exe` 存在。
  - 从安装目录运行：2 个 AppView + 主窗口可见，tray icon 找到（`hwnd=3146212 uID=1 rect=2079,1392,2111,1440`）。
  - 静默卸载（`Uninstall.exe /S _?=<dir>`）清理了开始菜单 shortcut 和卸载注册表项；测试目录随后手动清理。
  - 注意：`x64` zip 是通过 `Compress-Archive` 生成，文件名带 win-x64；目前只做了 x64。

## 托盘高级行为补齐（本轮新增）

- host 新增 `tray.plan`：直接复用共享的 `crosshid::tray::plan_pack(pi, &loaded.pack)`（与 Tauri tray 相同的数据源），把所有包计划序列化成
  `{id,name,nodes}`；同时按 Tauri `spawn_tray_refresh` 的逻辑拼 `tooltip = "CrossHid · {pack.name} {listen值}{unit}…"`。
  新增 `tray.promoteIcon`（调 `crosshid::win_tray::promote_current_exe()`）；`ui/nsh.json` 的 host 白名单同步加了这两个 handler。
- TSX `refreshTray()`：`host.call("tray.plan")` → 重建 `Tray.set` 菜单：
  - 保留显示主窗口/隐藏到托盘/显示隐藏悬浮窗/切换点击穿透；
  - 每个设备包一个子菜单，节点直接来自 `plan_pack`（支持 choices 子菜单、勾选 ✓、分组子菜单、参数取值）；
  - 设置…（打开主窗并进入设置页）、打开数据目录、退出。
  - `onSelect` 把 `Action::Set` 映射到 `cap.set`、`Action::Frame` 映射到 `cap.action`、`PromoteIcon` 映射到 `tray.promoteIcon`；
    操作后立即再刷新一次，✓ 和 tooltip 会更新。
  - `init()` 后先刷新一次，之后与 `pollListen` 一样每 2 秒 `refreshTray()`（tooltip/状态槽变化可刷新）。
- 实测（2026-12-27）：启动后打开任务栏溢出区，UIA 找到 tray 按钮
  `name=[CrossHid NSH 原型 CrossHid · 狼途 T88 93% · 雷柏 VT9 PRO 45%]`（tooltip 实时值）。
  右键后菜单截图 `target/nsh-spike/tray-menu-dynamic2.png` 显示：显示主窗口/隐藏到托盘/显示隐藏悬浮窗/切换点击穿透/分隔线/
  `狼途 T88 >`、`雷柏 VT9 PRO >`/分隔线/设置…/打开数据目录/分隔线/退出。
  悬停狼途 T88 子菜单截图 `target/nsh-spike/tray-menu-dynamic3.png` 显示：
  `灯效 >`、`✓ 开启灯光`、`关闭灯光`、`背光亮度 >`（plan_pack 生成的动态项与勾选状态）。
- 注意：未实际点击这些设备动作菜单项（避免无故写真实设备）；它们走与主界面相同的 `cap.set`/`cap.action` host handler。
  动态菜单项回调 `onSelect` 本身在 setupTray 的静态项（如显示/隐藏）已有先例，但本轮未逐个点击验证。
- 未做：Tauri `win_tray::promote_current_exe` 的“固定到任务栏”菜单入口目前没有出现在 `plan_pack` 输出里（Tauri GUI 也只补了处理函数，没在菜单中插入），
  如以后需要可直接在 host 计划里加一个 `PromoteIcon` 节点。

## 设置页目录校验补齐（本轮新增）

- host 新增 `settings.scan`：`path` 去空白；空路径拒绝，否则调用共享的 `crosshid::pack::scan_data_dir(raw)`（**只读**，不改 settings/state/files），
  直接返回 `ScanOutcome` JSON（packs、error、devicesDir、stateFile 等）。`ui/nsh.json` 的 host 白名单已加 `settings.scan`。
- TSX 设置页新增「校验」按钮与结果列表：显示找到几个设备包、每个包的 name/id/version/readable、包错误、devices 目录、state.toml 是否存在；
  使用 `settingsScan` signal 渲染多行，✓ 绿色、✗ 红色、说明灰白。
- 实测：以 `overlay-test\data` 启动 → 点击「设置（数据目录）」→ 截图确认新增「校验」按钮 → 点击后显示：
  - ✓ 找到 2 个设备包
  - ✓ 狼途 T88  langtu.t88  v0.5.0  只写
  - ✓ 雷柏 VT9 PRO  rapoo.vt9pro  v0.2.0  可回读
  - 设备包目录 `...\overlay-test\data\devices`
  - 该目录已有 state.toml（沿用，不会被覆盖）
  截图：`target/nsh-spike/scan-result.png`（设置按钮位置截图 `scan-settings.png`）。
- 未测：错误目录/损坏 device.toml 的 UI 展示（逻辑是透传 `scan_data_dir` 的 packs.error/error，Tauri 同源）。

## 设备 HTML 本地资源内联增强（本轮新增）

- `inline_pack_html` 从原来“只认精确的 `style.css` / `app.js` 标签”改为通用本地资源内联（新增直接依赖 `regex = "1"`、`base64 = "0.22"`）：
  - `<link rel="stylesheet" href="...">` → `<style>本地 CSS</style>`；
  - CSS 文件/内联 `<style>` 里的 `url(...)` → 本地图片/字体等 → `data:<mime>;base64,...`；
  - `<script src="...">...</script>` → 内联本地 JS（保留 `type`，转义 `</script>`）；
  - `<img>/<source>/<video>/<audio>` 的本地 `src` → data URI；
  - 远程 http(s)、data:、blob:、asset:、nsh: URL 和缺失文件保持原样；
  - 路径必须经 canonicalize 后仍在 `<pack>/ui` 内，阻止 `../` 越界；单文件内联上限 8 MiB。
- 新增 2 个单元测试（`cargo test -p crosshid-nsh --bin CrossHid` 通过）：
  - `inlines_local_css_js_and_media_assets`：CSS 背景 SVG、PNG、JS 全部内联成 data/内联 script；
  - `refuses_to_inline_assets_outside_the_ui_directory`：`../secret.txt` 不会泄露到 HTML。
- 实测既有 T88 设备界面仍正常渲染（截图 `target/nsh-spike/html-inline-main.png`），启动日志正常，2 个 AppView 正常。
- 当时仍未完整对齐 Tauri：Tauri 用 `crosshid://` 协议提供整个 `ui/` 目录并给独立子 WebView/label 绑定源；NSH 当时还是主窗口内 `<WebView html=...>` 内联，
  动态 `fetch('相对路径')`、`new Image().src`、动态 import 不会自动解析到 data URI。后续已依次补 `fetch` 桥、`Image.src` 桥和
  per-pack loopback `baseUrl` origin（见后文）；仍未改变的是独立子 WebView/label 绑定式隔离。

## 设备 HTML 运行期 fetch 本地资源桥（本轮新增）

- 针对上一轮遗留的“设备页 JS 里 `fetch('相对路径')` 无法解析到内联资源”，新增：
  - host `asset.read`：按 `pack` 找数据目录里的设备包，`path` 经 `resolve_ui_file` 规范化并限制在 `<pack>/ui/` 内，
    读取最多 8 MiB，返回 `{mime,size,base64}`；`ui/nsh.json` host 白名单加 `asset.read`。
  - `WEB_SHIM` 在注入的 JS 里把 `window.fetch` 包成：相对路径（非 scheme、非 `//`、非 `#`）→ `window.nsh.postMessage`
    的 `asset_read` 请求 → host `asset.read` → base64 转 `Uint8Array` → `new Response(...)`；http(s)/data/blob 等走原生 fetch。
  - TSX `onWebMessage` 增加 `asset_read` → `host.call("asset.read", {pack, path})`。
- 实测：构造一个合成设备包 `langtu.assetdemo`，`index.html` 里 `<script src="probe.js">` 执行 `fetch("hello.json")` 并把结果写入页面；
  启动后页面显示 `FETCH_OK {"hello":"world","from":"asset-read"}`，截图 `target/nsh-spike/fetch-test-print.png`。
  （用 PrintWindow 抓取窗口，因为当时 DSH 在前台；stderr 曾确认 `[asset] read langtu.assetdemo/hello.json (39 bytes)`，该调试日志已移除。）
- 当时仍未对齐：动态 `new Image().src`、动态 `import()`/Worker 里的相对资源、以及 Tauri 独立子 WebView/origin 的强隔离；
  随后已补 `Image.src` 桥与 per-pack loopback `baseUrl` origin（见下文「设备 HTML 动态模块 / Worker 与 per-pack origin」）。

## AppView 布局编辑器（本轮新增）

> 这是 **NSH per-pack AppView 的布局编辑器**，不是 Tauri 的 CHDL `overlay.toml` 编辑器；CHDL/wasm 片区仍待后续。

- host 新增：
  - `appview.bounds`：遍历在册 AppView HWND，返回 `{windows:[{pack,name,x,y,w,h}]}`（GetWindowRect 实际值）；
  - `appview.setBounds`：按 `pack` 找 HWND，校验 x/y ∈ -10000..10000、w ∈ 120..4000、h ∈ 80..3000，
    `SetWindowPos(HWND_TOPMOST, x,y,w,h, SWP_NOACTIVATE)`，并把 [x,y,w,h] 写入 `nsh-overlays.json`；
  - `ui/nsh.json` host 白名单加这两个 handler。
- 修复并补全了此前“只恢复位置、不恢复尺寸”的问题：`spawn_appview_overlays` 读取 `nsh-overlays.json` 的宽高（默认 400×220，最小 120×80），
  AppView 创建后按保存的 x/y/w/h SetWindowPos；现在位置和大小都会在重启后恢复。
- TSX 主界面侧栏新增「编辑 AppView 布局」按钮 → 布局视图：
  - 每个包一行卡片，X/Y/W/H 四个 Input，当前值来自 `appview.bounds`；
  - 每包「应用」按钮调 `appview.setBounds`，成功后刷新；
  - 「刷新 / 重置位置 / 返回」；布局状态独立于设置页。
- 实测（2026-12-27）：通过 UIA 找到「编辑 AppView 布局」并 Invoke，PrintWindow 截图 `target/nsh-spike/layout-editor.png`
  显示两个包卡片（T88 1500,600,400×220；Rapoo 1500,840,400×220）。
  用 UIA ValuePattern 把 T88 改成 `1200,500,360,200` → 点「应用」→ `nsh-overlays.json` 写入一致值，实际窗口 GetWindowRect 为
  `1200,500,360×200`（Rapoo 保持 `1500,840,400×220`）。
  重启应用后重新 GetWindowRect：T88 仍为 `1200,500,360×200`，确认位置 + 尺寸恢复都生效。测试后已把 overlay-test 数据目录的 bounds 恢复默认。
- 仍未做：透明度/置顶开关编辑、CHDL `overlay.toml` 的 window/regions/opacity 编辑器和 Tauri overlay 的 CHDL/wasm 渲染窗口。

## CHDL overlay.toml API + 编辑器（本轮新增）

- host 新增与 Tauri overlay 对齐的持久化/目录 API（数据用 JSON camelCase 形状，和 Tauri 前端命令字段一致）：
  - `overlay.catalog`：遍历 supported 设备包的 `ui.overlay.regions`，返回 `{regionId,pack,region,name,wasm,size,actions}`；
  - `overlay.state`：返回每个 catalog region 的 `{regionId,caps}`（复用 `collect_caps`）；
  - `overlay.get`：`crosshid::overlay_layout::load_from(data_dir/overlay.toml)`；无文件返回默认布局；
  - `overlay.save`：反序列化 `layout` → `overlay_layout::validate`（区域存在、rect 在窗口内、尺寸/数量/opacity 等）→ `save_to` 写 `overlay.toml`；
  - `overlay.action`：按 regionId `<pack>::<region>` + actionId 解析 action → `auto`（有 frame/restore 走 action，否则 set）、
    `device::run_action` 或 `device::run_set`；与 Tauri `resolve_action` 的语义一致。
  - `ui/nsh.json` 白名单已加入这 5 个 handler。
- TSX 主界面新增「编辑 CHDL overlay」视图（与 AppView 布局编辑器独立）：
  - 窗口字段：x/y/width/height/opacity + 置顶/交互开关；
  - 片区 catalog 列表（例如 `+ Demo`）可添加实例，自动给 id `rN` 与默认 rect；
  - 每个实例可编辑 X/Y/W/H、删除；
  - 「保存 overlay.toml」「重新读取」「返回」；错误直接用 `overlay.save` 的校验结果填到 overlayMsg。
- 实测（2026-12-27）：用测试数据目录加入 `devices/overlay.demo`（其 device.toml 有 `[ui.overlay.regions.demo]` wasm=demo.wasm size=200×100）；
  启动 → UIA Invoke「编辑 CHDL overlay」→ 截图 `target/nsh-spike/chdl-editor.png`：
  窗口 0/0/420/160/opacity 1、置顶开/交互开、catalog 有 `+ Demo`。
  UIA Invoke `+ Demo` → 再 Invoke「保存 overlay.toml」→ `overlay-chdl-test/data/overlay.toml` 写入：
  `version=1; window=0,0,420,160,topmost=true,interactive=true,opacity=1.0; regions=[{id="r1",pack="overlay.demo",region="demo",rect=[8,8,200,100]}]`。
- 当时仍未做、随后在下一节实现的：**CHDL/wasm 透明悬浮窗渲染**（WebView + Blob Worker + Canvas 端口）与 `overlay.startDrag`；
  因此目前编辑的 `overlay.toml` 还没有 NSH 悬浮窗消费它（仅持久化/校验/API 对齐）。
- 未测：`overlay.action` 的 demo 无 actions，未实际触发；`overlay.state` 也尚未被前端消费。

## CHDL/wasm 透明 overlay 窗口（Worker + 原生拖动版）

- 独立 TSX 外壳 `ui-overlay-chdl/`（nsh.json id `dev.crosshid.nsh.chdl`，含 `"webview": {"hosts": []}`）：
  - `<View style=transparent>` 内嵌 `<WebView html={html()} ...>`，`overlay.html` host 返回完整页面；
  - `window.__TAURI__.core.invoke` shim 把 `overlay_get/catalog/state/action/html/asset` 映射到 NSH host 的
    `overlay.get/catalog/state/action/html` 与 `asset.read`；
  - 顶部叠一个 NSH 原生 `<View desktop={{ windowDrag: true }}>`（高 18px）负责拖动窗口。
- host `overlay.html` 现在嵌入三份源码（`include_str!`）：
  - `shared/chdl.js`（剥掉 `export`，classic script）——页面和 Worker 各自一份；
  - `shared/overlay-worker.js`（去掉 ESM import）——作为 `<script type="text/plain" id="chdl-worker">`；
  - `ui-overlay-chdl/runtime.js`（从 Tauri overlay.js 移植/改写的 classic runtime）+ `shared/overlay.css`。
- `runtime.js` 采用 **Blob Web Worker + 帧超时/重启**：`new Worker(CHDL_WORKER_URL)`（classic）、`init` 直接把 wasm bytes 传过去、
  `state/pointer/tick/resize` 消息；主线程 `setTimeout` 监测 100ms 帧超时 / 3000ms init 宽限，最多重启 1 次，错误画在片区 Canvas 上。
  `encodeEvents`/`WebAssembly.instantiate`/`render` 在 Worker 中执行；主线程只负责 `parse/draw` Canvas2D、pointer 采集和 `overlay.action`。
- 窗口线程：`overlay.toggle` 首次调用 `spawn_chdl_overlay`（AppView 透明、skip_taskbar，标题 `CrossHid CHDL overlay`），之后 ShowWindow 隐藏/显示；
  layout watcher 每 700ms **只在 overlay.toml 文件内容变化时**重新应用 x/y/width/height/topmost/interactive/opacity
  （SetWindowPos / WS_EX_TRANSPARENT / LAYERED / alpha），因此原生拖动不会被每秒重置。主界面有「显示 / 隐藏 CHDL overlay」。
- 实测（2026-12-27，Worker 版）：
  - `overlay-chdl-test/data`（overlay.demo，r1 demo [8,8,200,100]，420×160）；
  - UIA Invoke「显示 / 隐藏 CHDL overlay」→ stderr `[chdl] window started hwnd=...`；桌面截图
    `target/nsh-spike/chdl-worker-screen2.png` 显示透明窗口内画出深色圆角卡片 + **“CHDL demo”**（Worker wasm 的 CHDL 输出），主窗口从透明区透出；
  - 再 Invoke 两次，可见性依次 false → true；拖动测试：鼠标按住顶部 18px 拖动，窗口 rect 从 `0,0,420x160` 变为 `200,100,420x160`，
    1.2s 后仍保持（layout 文件未变，watcher 不重置）。若需要，由 overlay.toml 的 window.x/y 再显式改回。
  - 早期非 Worker 版的截图 `chdl-window-screen2.png` 仅作历史记录；当前实现为 Worker 版。
- 已实测的 Worker 失败/超时路径（2026-12-27）：
  - 原始 `overlay-hang.wasm` 在 `overlay.hang` 测试包里返回 `worker error: guest alloc 失败`（截图 `target/nsh-spike/hang-late.png`）→ Worker error 绘制路径成立；
  - 自建 spin guest（`target/nsh-spike/chdl-hang/`：`alloc` 返回 4096，`render` 死循环）→ 修复后：
    4s 截图 `spinfix-4s.png` 显示 `worker 初始化超时，重启中…`，8s 截图 `spinfix-8s.png` 显示
    `worker 初始化超时（wasm 未响应）`，主进程仍 Responding → 超时终止 Worker、重启一次、最终报错的链路成立；
  - **本轮修复**：`postState()` 原来在每次 state 刷新（refreshState 每 2s）都会重置 3s init 超时，导致挂起 guest 永远不超时。
    现在只有 `hasFrame` 时才 re-arm FRAME_TIMEOUT_MS；init 期间不重置 INIT_TIMEOUT_MS，超时/重启才真正发生。
  - **frame 超时也已实测**（2026-12-27）：自建 `target/nsh-spike/chdl-slow/` guest：第一次 render 正常输出 `SLOW`，之后每次 render 死循环；
    运行后 2s 截图 `slow-2s.png` 仍显示有效的 `SLOW` frame，3s 截图 `slow-3s.png` 显示 `worker 渲染超时（可能死循环）`，
    主进程仍 Responding。证明第一帧成功后、后续 tick render 挂起会被 100ms FRAME_TIMEOUT_MS 捕获 → terminate → 重启一次 → 最终报错。
- 已知限制 / 未实测：
  - **pointer/action 已实测**（2026-12-27）：在 `target/nsh-spike/chdl-pointer/` 构建了一个测试 guest（wasm32-unknown-unknown），
    初始画 `IDLE`，收到 pointer 后记住状态画 `CLICKED` 并每帧输出 `action(7,42)`；合成设备包 `overlay.pointer` 把 action id `7`
    映射到测试 capability `toggle`。点击 overlay 卡片后桌面截图 `target/nsh-spike/pointer-action.png` 显示 `CLICKED`，
    host 日志收到多帧 `[overlay] action overlay.pointer::demo/7=42`（测试后已移除该日志）→ pointer 采集 + Worker 事件 +
    wasm action 解析 + `overlay.action` host 调用链路成功。
    同日修复了两个 action 断点：runtime 守卫改为 `String(x.id)===String(a.id)`（parseActions 的 id 是数字、catalog id 是字符串）；
    host `overlay.action` 的 actionId 同时接受数字/字符串（parseActions 传数字、Rust str_arg 只认字符串）。
    该测试 capability 没有真实设备，不验证实际 HID 写入；真实能力映射仍走 `run_set`/`run_action` 的既有引擎路径。
  - 拖动后的窗口位置不写回 overlay.toml（与 Tauri 拖拽相同：重启会回 layout 文件的位置；需要持久化请在编辑器里改 window.x/y）；
  - 只验证了 overlay.demo，真实 T88/Rapoo 暂无 overlay regions。
  - **interactive / opacity 已实测**：把 overlay.toml 改为 topmost=false、interactive=false、opacity=0.5 后等待 watcher 应用，
    GetWindowLongPtr 得到 `WS_EX_TRANSPARENT` + `WS_EX_LAYERED`，GetLayeredWindowAttributes 得到 alpha=128、flags=2(LWA_ALPHA)；
    桌面截图 `target/nsh-spike/chdl-opacity-test.png` 显示 CHDL demo 卡片半透明、主窗口透出。测试后 overlay.toml 已恢复默认（topmost/interactive=true、opacity=1.0）。
- 可继续：把 `runtime.js` 的 Canvas 绘制字体/DPI 细节与 Tauri 对齐；CHDL 的 init/frame 超时与重启、pointer/action、拖动、opacity/interactive 链路均已实测。

## 设备 HTML 动态 Image 本地资源桥（本轮新增）

- `WEB_SHIM` 抽了 `isLocalUrl` 与 `decodeAsset`（base64 → Uint8Array），`fetch` 复用；
- 给 `HTMLImageElement.prototype.src` 安装 setter：相对路径 `img.src = "pic.png"` / `new Image().src = ...` →
  `invoke("asset_read", {path})` → host `asset.read` → `Blob` + `URL.createObjectURL` → 原生 `src` setter；
  http/data/blob/asset 等 URL 直接走原生 setter；
- 实测：合成设备包 `langtu.assetimg`（`ui/probeimg.js` 执行 `var img = new Image(); img.src = "pic.png"`，`pic.png` 为 4×2 PNG），
  启动后页面显示 **`IMG_OK 4x2`**（截图 `target/nsh-spike/img-bridge.png`，PrintWindow），证明动态 Image 的相对路径资源桥生效。
- 随后又补了 per-pack loopback `baseUrl` origin（见下一节），因此动态 `import()` / `new Worker(相对脚本)` 现在也原生可用；
  仍未对齐 Tauri 的部分是独立子 WebView/label 绑定式的强隔离（当前是主窗口 WebView + 每个 pack 独立 loopback origin + host shim）。

## 设备 HTML 动态模块 / Worker 与 per-pack origin（本轮新增）

- 目标：不再只依赖 `WEB_SHIM` 拦截；给设备页真实的 base URL，让 WebView 原生解析相对路径。
- 新增 `src/device_http.rs`：按 pack 启动独立 `127.0.0.1:<ephemeral port>` loopback HTTP 服务：
  - 只服务该 pack 的 `ui/`（复用 `resolve_ui_file` canonicalize 限制；8 MiB 上限）；GET/HEAD；`inline_mime`；`Cache-Control: no-store` + `nosniff`；
  - 同一 pack 复用端口；不同 pack 不同端口，即不同 origin；每次启动应用重新分配。
- host `pack.html` 现在返回 `{html, origin, baseUrl}`；TSX 新增 `deviceOrigin` / `deviceBaseUrl` 信号：
  - `origin` 未就绪时仍走原 `<WebView html={...}>` 分支；
  - 就绪后使用 `<WebView html={...} baseUrl={deviceBaseUrl()} allowOrigin={deviceOrigin()} ...>`；
  - `ui/nsh.json` 的 `webview` 增加 `"runtimeOrigin": true`（`allowOrigin` 需要它）。
- 实测（2026-12-27）：
  - 合成包 `langtu.assetdyn`：先测静态 ESM `import { label } from "./mod.js"` + `new Worker("./worker.js")`
    （截图 `dyn-test.png`：`MOD_OK | href=http://127.0.0.1:9406/index.html | worker=WORKER_OK origin=...`）；
    随后改成真正的运行时 `import("./mod.js").then(...)`，截图 `target/nsh-spike/dyn-import-test.png` 显示
    `DYN_IMPORT_OK MOD_OK | href=http://127.0.0.1:6592/index.html | worker=WORKER_OK ...`
    → 动态 `import()` 与相对 Worker 都由 HTTP origin 原生加载成功。
  - 两个动态包分别显示 origin `http://127.0.0.1:13999` 与 `http://127.0.0.1:15582`（`origin-pack1.png` / `origin-pack2.png`）
    → 每个 pack 独立 origin，并且可通过设备列表来回切换。
  - 真实设备数据 `overlay-test`：T88 和 Rapoo 的设备 HTML 在新的 HTTP origin 下都能正常显示和切换
    （`http-real-t88.png` / `http-real-rapoo.png`）；`img-test` 的 `IMG_OK 4x2` 动态 Image 桥仍正常。
- 设备页 **host 侧 pack 会话绑定**（本轮新增，面向未知来源设备包的第一步）：
  - `State.device_session: Arc<Mutex<Option<(token, pack_id)>>>`；`pack.html` 为每次页面加载生成随机 token，返回 `session`；
  - `WEB_SHIM` 由 `deviceShimFor(session)` 生成，每次 `invoke` 都带上 `session`；`onWebMessage` 只接受 `req.session === deviceSession()` 的消息，并用 `devicePackage()`（加载时的 pack）而不是 `selected()`；
  - Rust host 的 `device_pack_for_call()` 处理 `caps.get` / `dev.info` / `listen.values` / `dev.get` / `dev.set` / `dev.action` / `dev.reset` / `asset.read`：
    带 `session` 的调用一律由 token 查绑定的 pack，**忽略调用方传来的 `pack` 参数**；无效/过期 token 直接拒绝（`"设备页面会话无效或已过期"`）。
  - 实测：合成测试页即使执行 `invoke("dev_info", { pack: "rapoo.vt9pro" })`，返回的仍是自己的 `langtu.assetdyn`
    （截图 `session-bound-test.png`：`INFO_PACK=langtu.assetdyn`）；直接 `postMessage` 伪造 `session:"forged"` 得到 `FORGED_BLOCKED`；
    动态 import/Worker 与 T88/Rapoo 真实设备 HTML 在该绑定下仍正常（`session-dyn-test.png` / `session-real-rapoo.png`）。
  - 这使旧页面/伪造消息不能把请求路由到新 selected pack；但仍是**应用层 token**，不是 Tauri 式 WebView label 权限系统。
- 尚未达到 Tauri 的点：
  - 不是 `crosshid://` 自定义 scheme；NSH TSX `<WebView>` 当前没有简单的 Rust `WebView::url_scheme` 入口，目前用
    NSH 原生支持的 `baseUrl` + `allowOrigin` + per-pack loopback origin 达到动态加载效果；
  - 仍是主窗口内一个 WebView，不是每包独立子 WebView/label 绑定；host 侧能力已按 session token 绑定 pack，但底层 WebView 仍复用；
  - loopback 服务只监听 `127.0.0.1` 的临时端口、只读对应 pack 的 `ui/`，但**无 token**，不是对任意本机进程的强安全边界；
    个人信任设备包够用；要运行未知来源设备包，下一步应改为真正的自定义 scheme / 独立子 WebView 或给 loopback 加鉴权与更窄的权限边界。
  - **2026-12-29 后续**：loopback 已增加每服务随机 token 路径（无/错 token 返回 404）；同时采用“来源标识 + 首次阻断式信任确认（仅此版本 / 开发模式始终信任）+ 常驻第三方来源条 + 设置页撤销信任”的信任模型，**不削减设备能力**（保证本地设备包开发可用）。强隔离仍未实现，仅作为将来开放不可信第三方商店时的选项；详见当前 [验证记录](../docs/验证记录.md)。
- 新增 `device_http` 的 `percent_decode` 单测；`cargo fmt --check`、`cargo clippy -- -D warnings`、`cargo test -p crosshid-nsh --bin CrossHid` 已通过。

## 主窗口改为官方 TSX `<Window>` 风格（最新一轮）

- **改前**：`mount(App)` 裸根 + host `run_app(AppSource::Bundle, AppOptions{...})` 的隐式首窗口；TSX 里
  `currentWindow().show()`，然后 `win.set({title,closeOnPress:false})`、`win.setBounds({size:{980,680}})`。
  这不是“没有主窗口”（主窗口一直是 host 的顶层 AppView），只是 TSX 声明方式与官方 `examples/tray` 不同。
- **改后**：根组件返回显式 `<Window>`（官方示例风格）：
  ```tsx
  function Root() {
    return <Window id="main" title="CrossHid · NSH 迁移原型"
                   defaultSize={{ width: 980, height: 680 }} closeOnPress={false}>
      <App />
    </Window>;
  }
  mount(Root);
  ```
  App 内的 `currentWindow()` 现在就是显式主窗口；`win.on("closePress", () => win.hide())` 仍保留，标题/尺寸/关闭策略由
  `<Window>` props 声明，删除了 `win.show()`、`win.set(...)`、`win.setBounds(...)`。
- **必须补的权限**：第一次启动报错
  `<Window>: windows of the app's own are not granted by capabilities.windows`。给 `nsh.json` 加回
  `"windows": { "kinds": ["normal"] }` 后正常（之前去掉 windows 能力是因为不再调用 `Window.open`；改用 `<Window>` 后需要它）。
- **实测**：启动后可见窗口：
  - 主窗口 `CrossHid · NSH 迁移原型`，rect `0,0,996,719`（含标题栏/边框）；
  - `CrossHid Overlay · 狼途 T88` (1500,600,1900,820)、`CrossHid Overlay · 雷柏 VT9 PRO` (1500,840,1900,1060)；
  - WM_CLOSE 主窗口后进程仍存活、主窗口 `IsWindowVisible=false`；AppView 启动日志正常。
- **托盘结论**：改成官方 `<Window>` 后 `Shell_NotifyIconGetRect` 仍然找不到图标，所以 **“TSX 是裸根隐式窗口”不是托盘不出现的原因**；
  托盘问题仍待查（可能是 host/打包资源/本机通知区域，见后文托盘调查）。
- **为什么之前不用官方的**：最早是 NSH host/AppView spike，用 `run_app(AppSource::Bundle, AppOptions{size,title,...})`
  直接跑 TSX bundle；因为 `Bundle::source` 没有像 `nsh run`/`nsh package` 那样从 nsh.json/app.json 填入 `main_window`，
  隐式窗口默认不自动 show，所以当时用 `currentWindow().show()` 把它显示出来，并围绕它做了设置/关闭/overlay；
  后续一直沿用。官方示例和 `nsh run`/`nsh package` 的应用则是在 TSX 里声明 `<Window>`。这不是有意要偏离官方，而是走偏了；
  现在已按官方方式收回。`run_app` 仍负责引擎/宿主生命周期，但 TSX 的显式 Window 才是用户看到的主窗口。

## 已跑通

- Rust host：`crosshid-nsh`（src/main.rs）
  - 复用 `crosshid` crate：`pack::discover_dirs_verbose/load/validate`、`listener::spawn_all`、`device::run_set/run_action`、
    `device::read_value/initial_state/remembered_state/remembered_off`、`settings::ensure_dirs`、`state`。
  - `collect_caps`（能力值/choices/min-max/selected/from_initial）已从 Tauri 版抽到共享模块 `crosshid::caps`（详见后文），Tauri/NSH 共用。
  - HostChannel 函数：`packs.list`、`caps.get`、`cap.set`、`cap.action`（vars → u8）、`listen.values`。
  - `run_app(AppSource::Bundle(bundle), AppOptions { host, single_instance:true, size:980x680, .. })` 启动独立 NSH 应用。
- TSX 主窗口：`ui/App.tsx`
  - 侧栏设备包列表、当前包名/只写/可读、通用能力卡片（choices 按钮、listen 大数字、min/max ± 步进、action 执行）。
  - `listen.values` 每 2 秒轮询；选择设备时 `caps.get`。
  - `Tray.set`（显示主窗口/隐藏到托盘/退出）和 `Application.on("secondInstance")` 已写入；**尚未实测托盘/单实例**。
- 实测（`CROSSHID_DATA_DIR=D:\code\crosshid`）：
  - 主窗口正常显示，三个包（狼途 T88、Overlay Demo、雷柏 VT9 PRO）；
  - 狼途 T88：电量 93%、背光亮度 1–5、灯效 20 个 choices（百花争艳高亮）、关闭/开启灯光、静态恒亮等 action 全部渲染；
  - 点侧栏雷柏 VT9 PRO：切换正常，电量 28%（listener 实时值）、DPI 档位 choices（2400 高亮）等；
  - 本会话当时没有点击写入设备；后续用户确认：**真实设备上 T88 的灯效方案、背光亮度可以修改（写入成功）**（写路径复用 `device::run_set/run_action` 的 guard）。
- **设置页**（`settings.get/apply/reset/openDir/app.restart` host 函数 + `App.tsx` 的 `view=settings`）：
  - 点侧栏「设置（数据目录）」可显示当前数据目录、来源、设备包数量、配置文件路径；
  - 检测 `CROSSHID_DATA_DIR` 覆盖并显示警告，环境变量覆盖时「应用」按钮被禁用；
  - 输入框（`<Input>` from `nsh/base`）、应用/恢复默认/打开目录/返回/立即重启按钮；环境变量覆盖时设置页可打开并正确显示
    （旧截图已清理）；
  - **真实重置 + 重启已验证（本轮，隔离环境）**：用独立 `APPDATA`/`LOCALAPPDATA`/临时数据目录启动（不影响用户配置），用 CLI 预设
    `settings.toml data_dir = ...\settings-test\data1` → 设置页显示来源 settings.toml、2 个设备包 → 点「恢复默认」：
    `settings.toml` 的 data_dir 被移除，界面显示新数据目录、来源默认、设备包 0 个、提示“已保存；需要重启才能重新加载…”
    并出现「立即重启」按钮（旧截图已清理）→ 点「立即重启」：旧进程 PID 56228 退出，新进程 PID 54172 启动，
    新窗口显示默认目录 0 个设备包（符合重置结果），无 stderr。
  - **本轮补测：在 UI 输入框输入新路径并点「应用」也已验证**（隔离环境，`APPDATA`/`LOCALAPPDATA` 重定向，无 `CROSSHID_DATA_DIR`）：
    预设 `settings.toml` 指向 `...\settings-test\data1`（2 个包）→ 打开设置页 → 点输入框、Ctrl+A、Ctrl+V 输入
    `...\settings-test\data2` → 点「应用」→ `settings.toml` 变成 `data_dir = '...\data2'`，页面显示来源 settings.toml、
    1 个设备包、提示“已保存；需要重启…”并出现「立即重启」（旧截图已清理）→ 点「立即重启」：
    旧 PID 61364 退出、新 PID 55712 启动；新进程 stderr 显示 `[appview] 1 个 per-pack AppView 悬浮窗运行中`
    （data2 只有狼途 T88 一个包，data1 原先有两个包），确认新数据目录真实生效。
  - 环境变量覆盖时「应用」被禁用的显示已验证。
- **单实例 + 重新唤起**：`AppOptions.single_instance=true`；实测第二实例 1.7s 内 exit code 0，第一实例继续运行。
  - 进一步实测（本轮）：先用 WM_CLOSE 把主窗口隐藏到托盘，再启动第二实例 → 第二实例退出，第一实例主窗口重新可见（rect 保持不变），`Application.on("secondInstance", show/focus)` 生效。
- **悬浮窗位置/大小持久化**（本轮）：`Window.open` overlay 增加 `restoreBounds: true`。
  - 实测：`MoveWindow` 把悬浮窗从 (1500,300) 移到 (1200,500)；停止进程、重新启动后悬浮窗仍在 (1200,500)-(1600,720)。
- **托盘**：`Tray.set` 已写（显示主窗口/隐藏到托盘/退出/显示隐藏悬浮窗）且 `application:true` 能力已声明；**但本轮实测发现通知区域没有出现图标，托盘功能目前在本机不可用（详见后文“托盘调查”）**。`Tray.set` 包在 `effect` 里并显式传了 `ui/tray.png` 图标，仍无图标。
- **真实写路径测试 + 一个逻辑 bug 修复**（本轮新增）：
  - 给 `CapInfo` 增加 `frame: Option<String>`；TSX 的 choices/number 写入改为：
    仅当 `cap.kind` 是 write/read_write **且 `cap.frame` 非空** 时走 `cap.action`（固定帧），否则走 `cap.set`（`run_set`，寄存器型 read_write 如 Rapoo DPI）。
  - 原因：原 Tauri `main.js` 的 `applyChoice`/`applyNumber` 对任何 write/read_write 都调 `do_action`，但在 NSH 里点 Rapoo DPI 2400 返回
    `该能力没有绑定固定帧`（`run_action` 路径）；Rapoo DPI 是 read_write 但无固定帧，应走 `run_set`。Tauri `main.js` 当时还是旧逻辑，已在后文「共享 CapInfo / collect_caps」重构中同步修复。
  - 实测：点 Rapoo DPI 当前值 2400 → host `cap.set` → `device::run_set` 返回 1，界面显示
    `DPI 档位 失败: 写入失败（代码 1）`（旧截图已清理）。即写路径 + 错误提示已走通，但**本次 Rapoo DPI 写入没有成功**
    （设备/传输返回失败，未确认是设备不在可写状态还是连接方式）。用户后续确认 T88 的灯效方案/背光亮度可以修改（成功），因此这是特定能力/传输路径的失败，不是全局写路径不可用。
- **关主窗到托盘**（本轮新增）：`Application.setQuitMode("explicit")`、`win.set({ closeOnPress:false })`、`win.on("closePress", () => win.hide())`；
  实测向主窗口发 WM_CLOSE 后：进程仍存活，主窗口 `IsWindowVisible=false`（隐藏到托盘），悬浮窗不受影响。
  托盘菜单的「退出」是否能在 explicit 模式下真正结束进程尚未点击验证。
- **设备包自带 HTML 界面迁移（本轮新增，NSH WebView + 能力桥）**：
  - 主窗口 TSX 对 `hasUi && uiMode !== "generic"` 的设备包改渲染 `<WebView>`，不再显示通用卡片；`Overlay Demo` 等无 UI 的包仍走通用渲染器。
  - Host 新增 `pack.html`：读取数据目录里该包的 `ui/index.html`、`style.css`、`app.js` 并内联成一个 HTML 字符串（不改设备包文件）。
  - TSX 注入 `WEB_SHIM`，把现有设备 HTML 里的 `window.__TAURI__.core.invoke(cmd, args)` 改为
    `window.nsh.postMessage(...)` → 主窗口 TSX `onMessage` → NSH host 能力函数 → `webRef.postMessage(...)` 回包；设备包 HTML/JS 一行未改。
  - 支持的 `dev_*` 命令与 Tauri 对齐：`dev_caps`、`dev_info`、`dev_listen`、`dev_get`、`dev_set`、`dev_action`、`dev_reset`；
    返回类型也对齐（`dev_get/dev_set` 返回裸数字，不是 `{value}`——一开始返回对象导致 Rapoo 界面显示 `[object Object] DPI`，已修）。
  - `nsh.json` 增加 `webview: { hosts: [] }` + host 函数声明；`nsh-platform-windows` 需启用 `webview` feature（否则显示 “WebView is not available in this build”）。
  - 实测（Windows 11，WebView2 Runtime 已安装）：
    - 狼途 T88 的自定义 HTML 界面完整渲染：灯光开关（开启/关闭/恢复初始）、20 个灯效按钮、连接状态“已连接 USB/2.4G”、电量、4 个能力
      （旧截图已清理）；
    - 雷柏 VT9 PRO 的自定义 HTML 界面完整渲染：电量 28%、DPI 7 个档位、**2400 高亮**、当前 2400 DPI
      （旧截图已清理，修复返回类型后重新截图）；
    - 两款设备之间的切换正常；`dev_caps/dev_info/dev_listen/dev_get` 读取桥已实测。
  - 尚未点击 HTML 里的写入按钮（`dev_set/dev_action/dev_reset` 的写路径与通用渲染器共用同一 host 实现；错误路径已由上一轮通用 UI 验证过）。
  - 注意：HTML 现在嵌在 NSH 主窗口的 **WebView2 子窗口**（不是独立 Tauri child Webview 窗口）；`__TAURI__` shim 只暴露上述命令，host 侧用 TSX 当前选中的包 id，
    但这是迁移试验的桥，权限模型不等同于 Tauri 的按窗口 label 绑定，正式版还需收紧 shim/授权边界。
- **早期通用 TSX `Window.open` overlay（已被 per-pack AppView 取代；本轮已从 App.tsx 删除未调用的 OverlayView/Window.open 代码）**：
  - 主窗口 TSX 内 `Window.open(OverlayView, { id:"overlay", kind:"overlay", transparent:true, pointerEvents:"box-none", defaultSize:400×220, defaultPosition:1500,300, ... })`；
  - `nsh.json` 增加 `windows: { kinds:["overlay"], overlay:true }`；
  - OverlayView 与主窗口共享同一 QuickJS VM 和信号：显示当前选中包的电量/listen、第一个 range 能力（−/+）、第一个 choices 能力（最多 6 个按钮）；
  - 实测：启动时显示狼途 T88（背光亮度 5、灯效按钮，百花争艳高亮）；在主窗口点选雷柏 VT9 PRO 后，
    悬浮窗立刻同步为“雷柏 VT9 PRO · NSH / 28% 电量 / DPI 档位 400..3580，2400 高亮”；
  - 截图：旧截图已清理；
  - 注意：这是**同一 VM 的通用控件悬浮窗**，现已不是默认 overlay（见下）；
  - 实测 `Window.open` 会把隐式主窗口缩回 NSH 默认尺寸；在 `Window.open` 之后 `win.set({title:...}); win.setBounds({size:{width:980,height:680}})` 可恢复标题与大小（若没有 `setBounds` 主窗口会变成小窗口，之前截图/README 的布局问题来自这里）；
  - 主窗口设置页、单实例（上一轮）仍正常；托盘“显示/隐藏悬浮窗”菜单回调尚未点击验证；
  - 悬浮窗上的写入按钮（DPI/灯效）尚未实际点击，以避免真实写设备；与主窗口共用同一套 `applyChoice/applyNumber` host 调用。
- **真实引擎 per-pack AppView 悬浮窗（本轮新增，已接入同一 host 进程）**：
  - 主窗口侧栏新增「每包 AppView 悬浮窗」按钮 → host `appview.start` → 在独立 UI 线程中为每个有能力的设备包创建一个
    **顶层透明 AppView**（`AppView::new(None, AppOptions { transparent:true, skip_taskbar:true, size:400×220, host:channel, ... })`），
    每个 AppView 各自加载 `ui-overlay/.nsh/out/bundle.js`，各自有 **独立 QuickJS VM + 独立 HostChannel**；
  - HostChannel 按包绑定，设备包 id 是 host 闭包里的固定值，overlay TSX 不传 pack id：`ov.info / ov.caps / ov.listen / ov.set / ov.action`；
  - TSX overlay（`ui-overlay/pack.tsx`，与主窗口不同 bundle）显示该包的电量/listen、第一个 range 能力（−/+）、第一个 choices 能力（最多 6 个按钮）；
    `desktop={{ windowDrag:true }}` 拖标题区；写到 `device::run_set/run_action`，`cap.frame` 路由与主窗口一致；
  - 每个 AppView 设置 `WS_EX_NOACTIVATE`，`SetWindowPos(HWND_TOPMOST, 1500, 600 + i×240)`；独立线程跑 Win32 `GetMessageW` 循环；`windows-sys` 已加入 nsh-gui 依赖；
  - 实测：点按钮后 stderr 输出 `[appview] 2 个 per-pack AppView 悬浮窗运行中`，host WS 约 94MB（debug，含主窗口 WebView + 3 个 overlay VM）；
    两个 AppView 分别正确显示：
    - 狼途 T88 · 每包 AppView：背光亮度 5（−/+）、灯效按钮（百花争艳高亮）；
    - 雷柏 VT9 PRO · 每包 AppView：28% 电量、DPI 档位 400..3580、2400 高亮；
    旧截图已清理（只截了两个 per-pack AppView；同时默认通用 overlay 仍在 1500,300）。
  - 状态：**本轮起已成为默认 overlay**（见下）；位置持久化、整窗点击穿透切换已加入（见下），overlay.toml/编辑器尚未接入；
    Overlay Demo 无能力所以没创建 AppView；每包的 TSX 仍是通用控件，不是设备包自定义 TSX UI。
- **默认 overlay 切换为 per-pack AppView（本轮）**：
  - 主 TSX 不再调用 `Window.open`，当时去掉了 `nsh.json` 的 `windows` 能力（host AppView 不受 TSX windows 能力限制）；`init()` 加载设备包后自动调用 `appview.start`。
    （最新一轮改用显式 `<Window>` 后已加回 `"windows": { "kinds": ["normal"] }`，见上。）
  - 主窗口侧栏按钮改为「显示 / 隐藏 AppView 悬浮窗」，托盘菜单「显示 / 隐藏悬浮窗」也改为调用 host `appview.toggle`；
    host 记录每个 AppView 的 hwnd（`Vec<usize>`）和 visible 状态，用 `ShowWindow(SW_SHOWNOACTIVATE/SW_HIDE)` 统一显隐。
  - Host 新增 `appview.toggle / appview.show / appview.hide`；`appview.start` 幂等。
  - 实测（debug）：启动后可见窗口只有主窗口 + 2 个 AppView（`CrossHid Overlay · 狼途 T88` 在 1500,600；`雷柏 VT9 PRO` 在 1500,840），
    **没有** 1500,300 的通用 overlay；点侧栏按钮后只剩主窗口（两个 AppView 隐藏），再点一次两个 AppView 恢复可见；
    stderr `[appview] 2 个 per-pack AppView 悬浮窗运行中`。旧截图已清理（主窗口新按钮）、旧截图已清理（两个 AppView）。
  - 托盘的「显示 / 隐藏悬浮窗」与侧栏按钮调用同一个 `appview.toggle`；托盘图标/菜单实际鼠标点击仍未验证。
  - Release 内存在下一节已按默认两个 AppView 重新测量。
- **per-pack AppView 位置持久化（本轮新增）**：
  - 数据目录新增 `nsh-overlays.json`（不碰 Tauri 的 `overlay.toml`）：
    `{ "version": 1, "windows": { "<pack id>": { "x":..., "y":..., "width":400, "height":220 } } }`；
  - `spawn_appview_overlays` 启动时按包 id 读取保存的 x/y（没有则用默认 `1500, 600+i×240`）；
  - 启动 AppView 后开 `crosshid-bounds` 监控线程，每 700ms 用 `GetWindowRect` 检查各 HWND，发现 rect 变化就写文件（写最后一次稳定位置）；
  - 实测（隔离数据目录 `target/nsh-spike/overlay-test/data`，`CROSSHID_DATA_DIR=...`）：
    1. 首次启动：T88 (1500,600)、Rapoo (1500,840)；
    2. `MoveWindow` 把 T88 移到 (1200,500)，约 3s 后 `nsh-overlays.json` 中 `langtu.t88.x=1200,y=500`，Rapoo 仍 1500,840；
    3. 结束进程再启动：T88 回到 **(1200,500)**，Rapoo 回到 (1500,840)，无 stderr 错误。
  - 说明：这次是通过 Win32 `MoveWindow` 验证位置保存与恢复；TSX 里的 `windowDrag` 标题区拖动本身没有在本轮再次实际拖拽验证（此前 mock 原型验证过 `windowDrag` 可用）。
  - **新增「重置 AppView 位置」（本轮）**：host `appview.resetPositions` 把所有 AppView 用 `SetWindowPos` 放回默认
    `1500, 600+i×240`，并删除 `nsh-overlays.json`（监控线程随后写回默认值）。实测（隔离数据目录）：
    重置前 T88 在 `1212,529`、Rapoo 在 `1500,840` → 点侧栏「重置 AppView 位置」后 T88 回到 `1500,600`、Rapoo `1500,840`，
    `nsh-overlays.json` 更新为默认坐标。
  - 还没有在 UI 里改窗口尺寸/透明度；overlay.toml / overlay 编辑器仍未迁移。
- **per-pack AppView 整窗点击穿透切换（本轮新增）**：
  - Host 新增 `appview.clickThrough.toggle`：对所有 per-pack AppView 的 HWND 读 `GWL_EXSTYLE`，统一加/去
    `WS_EX_LAYERED (0x80000) | WS_EX_TRANSPARENT (0x20)` 位，并 `SetWindowPos(... SWP_FRAMECHANGED)` 让样式立即生效；
  - 主窗口侧栏新增按钮「AppView 点击穿透：开/关」；托盘菜单新增「切换悬浮窗点击穿透」调用同一个 host 函数；状态布尔 `appview_click_through`；
  - 实测（debug，隔离数据目录）：切换前两个 AppView 扩展样式 `0x8200108`；切换后变为 `0x8280128`（多了 0x80020 = LAYERED|TRANSPARENT）；
    再切一次恢复 `0x8200108`；主窗口样式始终是 `0x200108` 不受影响；
  - 说明：本轮验证的是 ex-style 位正确切换+恢复；原型阶段用过同样两个位实测鼠标点击可穿透到下层窗口；这次没有再用下层测试窗口做鼠标穿透实测。
  - 穿透是整窗开/关（不是按内容块)，开启后 AppView 的按钮也不可点；关掉后恢复。

## Release 构建 / 运行时内存（默认 per-pack AppView 重测，本轮）

- 在默认 overlay 换成 per-pack AppView 后重新 `cargo build --release`（增量 3.7s）并重测，同一场景（T88 自定义 HTML WebView2 + 2 个 per-pack AppView；等待 14s 取样一次）：

  | 项 | WorkingSet | Private |
  |---|---|---:|---:|
  | host `CrossHid.exe`（1 个） | 74.7 MB | 85.7 MB |
  | 新起的 `msedgewebview2.exe`（6 个） | 324.6 MB | 153.8 MB |
  | **合计（7 个进程）** | **399.3 MB** | **239.5 MB** |

  相对之前“Tauri 基线 ~456MB WS / 8 进程”：WorkingSet 约低 12%；相对上一轮“单个通用 TSX overlay”的 release 测量：
  host WS 61.3 → 74.7MB、total WS 385.9 → 399.3MB（per-pack AppView 的独立 VM/HostChannel 增加了约 13MB host、总 Private +17MB）。
  stderr 确认 `[appview] 2 个 per-pack AppView 悬浮窗运行中`。
- 同样只能粗略比较（Tauri 基线非同一时刻重测；WorkingSet 含共享页；单次取样）；未测 CPU/FPS/输入延迟/冷启动/长期内存。

## 上一轮 Release 构建 / 运行时内存（通用 overlay，历史）

- `cargo build --release` 成功（3 个 target 首次 release 编译约 2m55s，产物 `CrossHid.exe` 42.8MB；历史独立 workspace 记录，合并后产物在根 `target/release/`）。
- 场景：`CROSSHID_DATA_DIR=D:\code\crosshid`，启动后默认选中狼途 T88（**带自定义 HTML 界面，NSH WebView2 已加载**）+ 通用悬浮窗；等待 14s 后取样一次。
- 进程级（WorkingSet 含可共享页，不能简单当作物理内存总和）：

  | 项 | WorkingSet | Private |
  |---|---|---:|---:|
  | host `CrossHid.exe`（1 个） | 61.3 MB | 69.1 MB |
  | 本次新起的 `msedgewebview2.exe`（6 个） | 324.6 MB | 153.4 MB |
  | **合计（7 个进程）** | **385.9 MB** | **222.6 MB** |

  WebView2 子进程包括 browser、gpu、network/storage utility、renderer、crashpad。
- 对比（**之前会话测得的 Tauri 基线，本轮没有在同一时刻重测**）：Tauri 约 456MB WS / 8 进程；带 overlay 约 514MB WS / 9 进程。
  NSH release 的 WorkingSet 合计比该 Tauri 基线低约 15%，Private 合计 222.6MB；但 **WebView2 占了大头**，且 Tauri 基线不是同一场景/同一时间重测，
  不能当作严格 benchmark。若设备包不带 HTML UI、不加载 WebView2，host 自身约几十 MB（此前 debug host 实测 ~66–72MB WS）。
- 未测：CPU、FPS、拖拽/输入延迟、冷启动时间、多显示器、多 overlay、长期内存。

## 运行

需要 Rust + VS Build Tools；NSH 运行时依赖已由 host 构建（nsh-platform-windows 0.11.1）。

```powershell
cd D:\code\crosshid\nsh-gui
$env:CARGO_TARGET_DIR='D:\code\crosshid\target\nsh-spike\host-spike\target'  # 复用已编译 NSH 依赖（可选）
$env:CARGO_PROFILE_DEV_DEBUG='0'
$env:CROSSHID_DATA_DIR='D:\code\crosshid'   # 开发数据目录（仓库根 devices/）
cargo run
```

`ui/.nsh/out/bundle.js`、`capabilities.json` 已预构建，直接跑 host 不需要 NSH CLI。
改 UI 需要 NSH 0.11.1 CLI：

```powershell
cd D:\code\crosshid\nsh-gui\ui
nsh build App.tsx --release
```

## 共享 CapInfo / collect_caps（本轮重构）

- 新增根 crate 模块 `src/caps.rs`（`crosshid::caps`）：
  - `CapInfo` / `Choice` 与 `collect_caps(pack: &DevicePack, dir: &str, values: &listener::Values) -> Vec<CapInfo>`；
  - 字段新增 `frame: Option<String>`（能力绑定的固定帧名，无 frame 的 read_write 如寄存器型 DPI 应走 `run_set`）；
  - 逻辑从 Tauri `crates/gui/src/lib.rs` 原样抽出（值域、状态槽记忆、initial 回显、selected/fromInitial）。
- Tauri `crates/gui/src/lib.rs`：
  - 删除本地 `CapInfo` / `Choice` 与 150 行 `collect_caps` 实现，改为 `pub use crosshid::caps::CapInfo` + 一个薄 wrapper 调 `crosshid::caps::collect_caps`；
  - `crates/gui/src/overlay.rs` 继续通过 `crate::CapInfo` 使用同一类型。
- NSH `nsh-gui/src/main.rs`：同样删除本地 `CapInfo`/`Choice`/`collect_caps` 实现，改为调共享模块；nsh-gui 编译无 warning。
- **顺带修了 Tauri 旧 bug**：`crates/gui/ui/main.js` 的 `applyChoice`/`applyNumber` 现在也检查 `cap.frame`，
  只有固定帧能力才走 `do_action`；无 frame 的 read_write（Rapoo DPI）走 `set_value` (`run_set`)。
  这与 NSH 迁移版上一轮修的逻辑一致，Tauri 版此前点 Rapoo DPI 会撞到 `该能力没有绑定固定帧`。
- 验证：
  - 根 crate：`cargo test --lib` → **60 passed**（需把 `TEMP`/`TMP` 指向可写目录；原系统 temp 下测试的 filelock/settings 临时目录报 PermissionDenied，是环境权限问题，重定向后可写目录后全绿）；
  - Tauri：`cargo test -p crosshid-gui --lib` → **7 passed**；
  - NSH：`cargo build` 干净通过；启动冒烟正常，两个 AppView 仍加载并显示真实数据（T88 AppView 电量 94%、背光亮度 3、灯效按钮）。
- 备注：`CapInfo` 的 camelCase JSON 现在多一个 `frame` 字段；Tauri 前端已使用，NSH TSX 已使用。

## 自定义 TSX overlay（本轮新增）

- 设备包可以在数据目录自己的 `ui/overlay.js` 放一个**预编译的 NSH TSX overlay bundle**：
  - host 启动 per-pack AppView 时优先读 `ui/overlay.js`，没有就退回通用 `ui-overlay` bundle；
  - 可选 `ui/overlay.capabilities.json` 声明该 bundle 的权限；没有就沿用通用 overlay 的 capabilities（`ov.info/ov.caps/ov.listen/ov.set/ov.action`）；
  - 自定义 bundle 同样按包隔离 HostChannel（host 闭包固定包 id），可用 `ov.*` 读真实能力/发写入。
- 示例源码：`ui-overlay-custom/pack.tsx`（静态示例，显示 “自定义 TSX overlay · CUSTOM OK”，用已知可用颜色/组件）；
  用 NSH CLI `nsh build pack.tsx --release` 构建后，把 `.nsh/out/bundle.js` 复制为测试包的 `ui/overlay.js` 即可。
- **重要修复（线程模型）**：原先一个 UI 线程里串行加载多个 AppView 的 bundle；实测在同一个线程里第二个 AppView 加载不同的自定义 bundle
  时窗口会保持透明（第一个 custom 可以，第二个 custom 不行）。现在改成 **每个设备包一个独立 UI 线程**（`crosshid-appview-{i}`），
  每个线程只创建一个 AppView 并跑自己的 Win32 消息循环；每包 VM/HostChannel 仍独立；`appview_hwnds` 记录 `(pack id, hwnd, index)`，
  显隐/点击穿透/位置监控/重置都按三元组处理。
- 实测（隔离数据目录 `target/nsh-spike/overlay-custom-test`）：
  - T88 无 `ui/overlay.js` → 通用控件 AppView（电量 3%、背光亮度 3、灯效按钮）；
  - Rapoo 有自定义 `ui/overlay.js`（静态 CUSTOM OK 示例）→ 显示 “自定义 TSX overlay · CUSTOM OK / 设备包提供” 的紫/蓝边框卡片；
  - stderr：`[appview] 2 个 per-pack AppView 线程已启动`、`[appview] 使用设备包自定义 overlay: ...rapoo.vt9pro`、两包各自 `启动`；
  - 截图：旧截图已清理（上为 T88 通用 AppView，下为 Rapoo 自定义 bundle）。
- 注意：现有真实设备包（devices/ 内的 T88/Rapoo）没有 `ui/overlay.js`，所以默认仍显示通用 per-pack AppView；
  自定义 bundle 需要设备包作者提供/预编译；目前示例是静态卡片，自定义 bundle 里调用 `ov.*` 的完整动态控制尚未在真实包上实测。

## 托盘根因确认（2026-12-27 晚）：workspace 文件是 Low Integrity

**结论：NSH 的 Windows tray 没有坏；是我们的 workspace 文件继承了 DSH 沙箱的 Low Mandatory Level。**
低完整性进程向 Medium Integrity 的 Explorer 发窗口消息会被 UIPI 拒绝，`Shell_NotifyIconW(NIM_ADD)` 因此返回失败（错误 5 / access denied）。
之前官方示例、旧版本、原生探针、tray-icon crate 都在 `D:\code\crosshid\target\...` 下运行，全部继承了 Low 标签；这是共同的真正变量。

证据：

- `icacls D:\code\crosshid`、`icacls ...\target` 以及构建出的 `CrossHid.exe` / `tray_probe.exe` / `tools\dist\nsh\runtime\windows\nsh-windows-host.exe`
  都显示 `Mandatory Label\Low Mandatory Level:(I)(OI)(CI)(NW)` 或 `:(I)(NW)`；
  `C:\Program Files\PowerShell\7\pwsh.exe` 没有 Low 标签（Medium）。
- 同一段 C# `Shell_NotifyIconW` 代码：
  - 在 `pwsh.exe` 进程里（Medium）→ `addOk=True, addErr=0, verOk=True`；
  - 单独编译成 `tray_cs_exe.exe` 放在 `target`（Low）→ `add=False err=5`；
  - 把原来的 Rust `tray_probe.exe` 原样复制到 `%LOCALAPPDATA%\CrossHidNshTest\`（不再带 Low 标签）→
    `add=1 last=0`、`version=1`。**同一二进制，只是文件不再 Low，就成功。**
- 把官方 NSH 的 `nsh-windows-host.exe` + 官方 tray bundle 复制到同样 Medium 路径运行：
  Focus 窗口出现，`Shell_NotifyIconGetRect` 找到 tray icon，rect = `1995,1255,2035,1295`。
- 恢复 TSX 的官方 `Tray.set` 写法（不用 Rust fallback），重新 build 后把 `CrossHid.exe` 复制到该 Medium 路径运行：
  主窗口 + 两个 AppView 正常，**tray icon rect 同样找到**（hidden NshWindow hwnd=5707534，uID=1）。
- 此前把 exe 复制到普通目录并没有测试过；一直是在 Low workspace 下跑，所以把 DSH 沙箱标签误判为 NSH bug。

影响与处理：

- 这是**开发/测试路径的环境问题**，不是安装包逻辑问题；正常安装到 `%LOCALAPPDATA%\Programs` / Program Files（Medium）不会有这个标签。
- 当前会话虽然已是 `danger-full-access`，之前 `workspace-write` 时给 workspace 加的 Low 标签**不会自动移除**。
- 最简单的验证方法：把构建产物复制到 workspace 外一个普通目录（如 `%LOCALAPPDATA%\CrossHidNshTest`）再运行；不要直接用 `D:\code\crosshid\target\...` 下的 exe 测 tray。
- 用户明确授权后，已执行 `icacls "D:\code\crosshid" /setintegritylevel "(OI)(CI)M"`：
  根目录变为 `Mandatory Label\Medium Mandatory Level:(OI)(CI)(NW)`，其子项（包括 `target\...\CrossHid.exe`、
  `tools\dist\nsh\runtime\windows\nsh-windows-host.exe`、`nsh-gui\ui\App.tsx`）继承为 Medium，原有 Low 标签消失。
  修复后：
  - 原 `target\...\tray_cs_exe.exe` 直接运行 → `add=True err=0 ver=True hr=0x00000000 rect=2079,1392,2111,1440`；
  - **直接用原路径的 `target\debug\CrossHid.exe`**（NSH `Tray.set`）运行 → 找到 tray icon
    `title=[CrossHid · NSH 迁移原型] hwnd=9113430 uID=1 rect=2079,1392,2111,1440`。
  现在 workspace 内开发也不需要复制到其它目录了。
- 修复前的临时 Medium 副本目录 `%LOCALAPPDATA%\CrossHidNshTest` 已删除。
- 试过又删除的 Rust Win32 fallback（`host_tray.rs`）已移除，TSX 恢复 NSH `Tray.set`，没有留下依赖；Rust 自建托盘不再必要。

## 托盘调查（环境验证后的调查记录，已被上面的根因确认 supersede）

> 以下保留了出错时的推断、旧版本对照和独立模型复核记录；最终结论见上一节。

### 2026-12-27 环境验证（Explorer 重启 + 官方示例对照）

- 已重启 Explorer（PID 23040 → 23964）。重启后先用一个**带真实 WinForms 消息循环**的 .NET `NotifyIcon` 测试
  （`CrossHid PWTray2`）→ 任务栏溢出区 UIA 能找到该按钮；说明重启后的环境可以接受新的 `Shell_NotifyIcon` 注册。
  （更早那个不带消息泵的 .NET 测试没有出现图标，不能作为环境结论。）
- 下载官方 `examples/tray`（GitHub main 的 `App.tsx/nsh.json/tray.svg`）并原样 `nsh run App.tsx --target windows`：
  - `Focus` 窗口出现、nsh-windows-host 正常运行；
  - 但 `Shell_NotifyIconGetRect` 遍历该进程全部 HWND 无结果，打开溢出区 UIA 也没有 `Focus` 图标。
  - 即：**官方原生 NSH 托盘示例在本机同样不出现 tray icon**。
- 我们的 NSH 应用（官方 `<Window>` 风格 + `Tray.set` + `tray.png`）同样没有图标。
- 为了排除 `Tray.set` 本身，还试了（均已删除，不在源码里）：
  - `AppOptions.icon` 指向 `crates/gui/icons/icon.ico` → 仍无图标；
  - 原生 Win32 fallback（`Shell_NotifyIconW`，按 tray-icon crate 的隐藏窗口样式、OLE、延后到消息循环内 NIM_ADD）
    → `NIM_ADD` 仍返回 0；
  - `tray-icon` 0.26.1 最小探针（主线程 + 消息循环；延迟到 loop 内 build）→ 仍无图标。
- 结论：**不是我们的主窗口写法或 Tray.set 用法**；官方示例在本机也失败，而 .NET NotifyIcon 成功。
  更像 NSH 0.11.1 的 Windows tray 实现与本机 Windows 11 构建/会话的兼容问题，或 NSH 进程缺少 .NET 进程具有的某个条件。
  目前没有查到对应“Windows 托盘完全无法出现”的 issue（#5302 是已修复的 NIM_MODIFY 后不更新问题）。下一步应把上述最小复现报给 NSH 上游、
  或在另一台 Windows 机器/打包版 `nsh package` 的示例上复测；托盘功能暂不能算完成。
- 这些实验代码都没保留；当前源码仍只有 TSX 的 `Tray.set`（按官方文档用法），未改成不可用的 fallback。

### Win10 22H2 虚拟机对照（本轮完成）

- VM：Hyper-V `新建虚拟机`，WinRM 可读 `DESKTOP-GELC3BE`，`Microsoft Windows NT 10.0.19045.0`（Windows 10 22H2）。
- 连接方式：VM 上执行 `Enable-PSRemoting -SkipNetworkProfileCheck -Force`；宿主用 pywinrm 0.5.0 + NTLM 连
  `http://172.23.41.65:5985/wsman`（用户 `admin`）。宿主自带 `pwsh Invoke-Command` 因客户端 TrustedHosts 限制无法直接连，pywinrm 绕开了这个客户端限制。
- 文件传输：宿主在 172.23.32.1 起临时 HTTP 服务（VM 能访问）；VM 下载官方 `examples/tray` 预编译 bundle
  (`bundle.nshc` / `app.json` / `assets/tray.svg`) + `nsh-windows-host.exe`（0.11.1，80MB）。VM 原本缺
  VC runtime（host 退出码 `0xC0000135`），把宿主 System32 的 `vcruntime140*.dll` / `msvcp140*.dll` 等 app-local 放到
  `C:\nsh-tray\` 后 host 正常启动。
- **重要**：通过 WinRM 直接 Start-Process 的 host 运行在 WinRM/非交互会话，主窗口 `IsWindowVisible=false`，不能代表桌面会话；
  因此改用计划任务 `CrossHidTrayInteractive`（`Interactive` + `Highest`，admin）在 **VM 的交互式 Session 1** 启动
  `interactive_test.ps1`：结果 host `pid=8400 session=1 mainTitle=[Focus]`，`NshWindow title=[Focus]` 可见；
  但 `Shell_NotifyIconGetRect` 遍历该进程全部窗口（uID 1..6）仍**找不到任何 TRAY 图标**。
  VM 控制台截图也显示 Focus 窗口和黑色控制台窗口；任务栏溢出/托盘图标没有出现。
- 结论：**官方 NSH 0.11.1 Tray 示例在干净的 Windows 10 22H2（交互式管理员会话）上同样不产生托盘图标**，
  与 Win11 宿主机现象一致 → 不是本机 Explorer 环境、不是我们的 `<Window>`/`Tray.set` 写法；
  初判像 NSH 0.11.1 Windows tray 的上游 bug。主机 Win11 上 .NET NotifyIcon 可正常显示，说明不是所有 Win32 托盘都坏。
  （**后经 OpenCode 独立模型复核，证据还不足以定论，见下方「OpenCode 独立模型复核」**。）
- 测试期间在 VM 建的 `C:\nsh-tray`、计划任务已清理；宿主临时 HTTP 服务已停；pywinrm 等测试工具仅在 `target/` 下。
- 下一步：先按独立模型建议补 `NIM_ADD`/`GetLastError` 可观测性和正对照；证据足够后再按最小复现给 NSH 提 issue。
  在拿到诊断结果前，不能把 NSH tray 功能简单归为“已被上游 bug 阻塞”。

### GitHub 检查 + 旧版本 NSH 对照

- 用 `gh search issues/prs --repo longbridge/nsh` 搜索 tray / tray icon / Tray.set / Shell_NotifyIcon / Windows 等关键词：
  - **没有找到“Windows 托盘图标完全不出现”的 issue/PR**；
  - 只有相关的 [#5302](https://github.com/longbridge/nsh/issues/5302)（0.8.1：`NIM_MODIFY` 失败一次后 tray 图标不再更新，已关闭）；
  - 其他相关 PR：#5303（修复上述 NIM_MODIFY）、#5118/#7203（菜单打开期间更新）、#1010（app/window 图标回退）；
  - 当时 open 的 tray 相关只有 Linux PR #7502。
- 又下载 NSH 旧版本 release，用其 `nsh.exe run App.tsx --target windows` 跑**同一个官方 examples/tray**（Win11 宿主）：
  - **v0.10.1**（2026-12-18）：Focus 窗口出现，`Shell_NotifyIconGetRect` 遍历 host 全部窗口 uID 1..6 → 无托盘图标；
  - **v0.8.1**（2026-12-04）：Focus 窗口出现（`nsh 0.8.1 (98b97b1)`），`Shell_NotifyIconGetRect` 无结果；
    打开任务栏溢出区 UIA 列表也**没有 Focus** 图标；
  - v0.11.0 与 v0.11.1 的 `tray.rs` 内容完全相同（Compare-Object 0 diff）；0.10.1 的差异主要是菜单刷新（#7203 相关），NIM_ADD/窗口样式逻辑没有本质变化。
- 结论：**不是“只有最新版 0.11.1 有问题”**；在本次环境里 0.8.1 / 0.10.1 / 0.11.1 的官方 tray 示例都不出图标。
  可能是长期存在的问题（或只在 `nsh run` / 非打包 host 上表现；#5302 报告者当时能看到图标，说明打包/环境因素可能不同）。
  仍没有查到相同的 GitHub issue；但独立模型复核认为现有证据还不足以断定是 NSH 上游 bug，见下一节。

### OpenCode 独立模型复核（2026-12-27）

让 OpenCode 的 3 个模型独立只读复核（prompt 在 `target/nsh-spike/opencode-verify-prompt.txt`，原始日志
`target/nsh-spike/opencode-{gpt,claude,gemini}.log`）：

- **GPT (`opencode-go/gpt-6-luna`)**：同意“不是我们 `Tray.set` 用法”，官方示例失败足以剥离开我们的代码；
  但反对直接写成“已证实 NSH 上游 bug”。指出 PR #988 曾记录 Windows 11 VM 托盘正常；建议加日志记录
  `SetTray` 是否到达、实际 HWND、`NIM_ADD`/`NIM_MODIFY`/`NIM_SETVERSION` 返回值，并在同一会话对照 `nsh run` 与打包版。
  未找到相同的 GitHub issue。
- **Claude (`opencode-go/claude-haiku-5-5`)**：结论更保守——现有证据不足。指出多个漏洞：原生 Win32 / tray-icon 探针也失败，
  不能说明 NSH 独有；.NET 对照的 PWTray2 与失败的无消息泵测试需分清；Win10 VM 没有正对照；`Shell_NotifyIconGetRect` 没有正对照；
  `HKCU\Control Panel\NotifyIconSettings` 有 CrossHid/.NET 条目但没有 `nsh-windows-host`，说明 NSH 的图标可能未被 Explorer 登记。
  NSH 0.11.1 的 `place()` 失败无日志，因此目前只能确定“NIM_ADD 没有生效”，不能确定原因或直接提上游 bug。
  建议记录返回值/GetLastError、做隐藏窗口后重新 `Tray.set` 的时机实验、在 VM 上加 .NET 正对照并测试 `nsh package`。
- **Gemini (`opencode-go/gemini-4-argon`)**：没到最终总结就用完 OpenCode Go 5 小时限额；但它实际跑了两个只读探针：
  1. 新 C# 原生 `Shell_NotifyIconW` 探针（可见 STATIC 窗口 + `SetCurrentProcessExplicitAppUserModelID`，cbSize 976，
     NIF_MESSAGE|NIF_ICON|NIF_TIP|NIF_SHOWTIP，uID 1，随后 NIM_SETVERSION=4）→ `addOk=True`，`Shell_NotifyIconGetRect`
     成功 (rect 2111,1392,2143,1440)，`delOk=True`；
  2. 直接启动 `nsh-windows-host.exe --bundle bundle.js ... --app-id com.example.focus --name Focus` → Focus 可见，
     遍历进程全部窗口（含消息窗口）uID 0..3 均无 tray rect。
  这反驳了“本机环境禁止原生 Shell_NotifyIcon”的简单说法，把问题进一步收窄到 NSH host/注册路径/条件，但其最终判断未完成。

**修正：** 目前可以说“官方 NSH host 在本机 Win10/Win11 确实没有登记托盘图标，且不是我们独有 Tray.set 写法”；
不能说“已确定是 NSH 上游 bug”。在提 issue 前还需要 `NIM_ADD`/`GetLastError` 等可观测性和 VM/.NET 正对照、打包版对照。
- 测试结束后已停止旧版本 NSH 进程；release 压缩包仅在 `target/nsh-spike/old-0.8.1`、`old-0.10.1` 下。

### 第三方 NSH 应用对照（2026-12-27）

- GitHub 搜索（`gh search repos` / `gh search code '"nsh/desktop"'` 等）找到公开的 NSH 第三方应用：
  `Ackites/NTV`、`ryujane/Ferrix`、`jixoai/nsh-solid-glass`、`thabetrighi/nsh-business`、`longbridge/nsh-longbridge-ai` 等；
  其中没找到可确认使用 NSH `Tray.set` 的第三方应用（公开代码里 `nsh/desktop` 的搜索主要只命中官方仓库和用的不是桌面 tray 的 FluxDown）。
- 在本机 Win11 实跑（release 便携版，解压到 `target/nsh-spike/thirdparty/`，用 Python Popen 启动以避开 Start-Process 的挂起）：
  - **NTV 1.3.0**（`Ackites/NTV`，README 标注 NSH 0.10.0 stable，TSX + nshm）：
    进程 pid 58064，session 1，Responding=True，窗口标题 NTV，截图显示首页电影列表/分类卡片正常加载。
    拉取 v1.3.0 源码（850 个文件）全仓 grep `Tray` / `Tray.set` / `托盘` / `notifyicon` → **0 命中**，它没有使用 NSH Tray API。
  - **Ferrix 0.1.5**（`ryujane/Ferrix`，README 说是 NSH mixed mode 的 Redis 桌面客户端）：
    进程 pid 76504，session 1，Responding=True，出现可见的 `NshWindow` 和完整连接中心 UI；
    但顶部出现 `操作失败，请检查配置并重试 (STORE_IO)` 提示（未配置 Redis/存储路径相关），只能算 UI 启动冒烟通过，不能算全功能正常。
- 两者都说明 **NSH 原生 Windows 窗口/UI/事件循环在本机是能正常工作的**；但它们都没有使用 NSH 的 Tray API，因此不能直接证明或否定 tray 问题。
  完整截图：`target/nsh-spike/thirdparty/ntv-running.png`、`target/nsh-spike/thirdparty/ferrix-running.png`。

## 原始托盘调查（Explorer 重启前）

- 先前一直只验证了侧栏按钮调用 `appview.toggle`，没有实际确认托盘图标存在。本轮用 Win32
  `Shell_NotifyIconGetRect` 遍历本进程所有 HWND（uID=1）检查：**没有任何托盘图标注册**（返回 `E_FAIL`）。
- 现象/复现：
  - 打开 Windows 任务栏溢出区并枚举 UIA：有 uTools、火绒、蓝牙等图标，没有 CrossHid/NSH 图标；
  - 把 `Tray.set` 包进 `effect(() => setupTray())`、并显式传 `icon: tray.png` 后仍无图标；
  - 为排除 `Tray.set` 在最早渲染阶段被丢：启动完成后再调用一次 `Tray.set`，仍无图标；
  - 建了最小独立 NSH 应用（`target/nsh-spike/tray-test`，`nsh run app.tsx --target windows`，同样 `application:true` +
    `Tray.set` 两菜单项）→ 用 `Shell_NotifyIconGetRect` 查询 `nsh-windows-host.exe` 的所有 HWND，仍无图标；
  - 又试了 Rust 直接 `Shell_NotifyIconW(NIM_ADD)`（自建隐藏窗口，`LoadIconW` 返回有效 hIcon 0x1002b，cbSize=976）→
    `Shell_NotifyIconW` 返回 0（失败）。该 fallback 没有保留（已删除），以免多一条无效路径/错误日志。
- **补充（本轮）：环境对照**：用 `System.Windows.Forms.NotifyIcon`（.NET 自己调 `Shell_NotifyIcon`，与 NSH/Rust 无关）建一个
  `CrossHid PWTrayTest` 托盘图标，等 5s 后打开任务栏溢出区枚举 UIA，同样没有出现该图标（只匹配到页面上文字“CrossHid”，不在任务栏区域）。
  因此更像是**本机通知区域/Explorer 当前不接受新的 Shell_NotifyIcon 注册**（或该后台测试进程没有可用的通知区域环境），而不是 NSH tray 独有 bug；
  但出于环境安全没有去重启 Explorer 验证。结论仍是：**本机不能声称托盘可用**。
- `Tray.set` 代码仍在（menus：显示主窗口 / 隐藏到托盘 / 显示隐藏悬浮窗 / 切换悬浮窗点击穿透 / 退出），
  需要换环境或重启 Explorer 后才能验证。UI 侧的“关主窗到托盘”（WM_CLOSE → 主窗隐藏、进程存活）仍是独立验证过的，不依赖托盘图标。
- README 之前“托盘未点击验证”的说法现在应理解为：**实测没有图标，托盘功能未工作**；侧栏同名按钮已验证。

## 尚未迁移 / 已知缺口

- 设备包自带 HTML 界面（ui/index.html）已通过 **NSH WebView + dev_* 桥**迁移（见上）；未来可再改成设备包 TSX 自定义 UI / per-pack AppView。
  本地静态资源已支持通用内联（CSS/JS/图片/字体，见「设备 HTML 本地资源内联增强」）；普通 JS `fetch('相对路径')` 已通过 `asset.read` 桥（见上）；
动态 `new Image().src` 已通过 `asset.read` 桥（见上）；`import()`/相对 Worker 已通过 per-pack loopback `baseUrl` origin 工作（见上）；
  仍未对齐 Tauri 的仅是独立子 WebView/label 绑定式强隔离。
- 悬浮窗：默认已切换成**真实引擎 per-pack AppView**（每包独立 VM/HostChannel；见上），旧的共享 VM `Window.open` overlay 不再调用；
  尚未接入设备包自定义 TSX UI、overlay.toml 布局/编辑器（AppView 位置持久化、整窗点击穿透已加，见上）。
  两个默认 AppView 都是**通用控件**（电量/listen、第一个 range、第一个 choices），不是各设备包定制的专属界面。
- 托盘 per-pack 动态动作菜单、设置/打开数据目录入口、监听值 tooltip 刷新已补齐（见上）；设置页 `settings.scan` 校验已补齐（见上）；
  AppView 布局编辑器（位置/尺寸编辑 + 持久化）已补齐（见上）；CHDL overlay 的 catalog/state/get/save/action API 与 `overlay.toml` 编辑器已移植（见上）；
  CHDL/wasm 透明 overlay 窗口已实现 Worker 版并实测 demo 绘制、隐藏/显示、原生拖动、interactive/opacity、pointer/action、Worker 超时失败路径（见上）；
  NSIS per-user 安装器 + 便携 zip + 运行时资源路径已实现并验证（见上）；代码签名、自动更新/发布 CI 未做；默认入口仍是 Tauri。
  release 性能对比已有粗略记录（见上）。
- ~~`collect_caps` 从 Tauri lib.rs 复制~~ → 已抽到 `crosshid::caps` 共用，见上文。
- 主窗口标题/大小：`Window.open` 之后调用 `win.set({title})` + `win.setBounds({size:{width:980,height:680}})` 恢复；
  如果只 `set(title)` 不 `setBounds` 会缩成 NSH 默认小窗（已实测）。
- 默认数据目录/`settings` 逻辑沿用引擎；`CROSSHID_DATA_DIR` 仅开发用。

本目录是试验分支，尚未提交 git。
