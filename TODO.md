# TODO

按优先级排，做完就勾掉并写进 `docs/验证记录.md`。
设计约束见 [AGENTS.md](./AGENTS.md)，架构与缺口清单见 [架构设计 §8](./docs/架构设计.md)。

> **当前阶段的主题：把"数据目录"这条线做完整。**
> 第一步（外部数据目录 + 去掉内嵌设备包）与第二步（设置界面）都已完成，
> 剩下的见 P0 尾部两项与 P2 技术债。

---

## N1 · 任务栏电量条后续（2026-12-28，已提交并推送 `dc9e5a3`）

> 当前主线已完成：设备卡片左侧图标预览 + 右侧 `⋮` 弹窗、可拖拽设备列表侧栏、
> 可配置字体 / 字号（pt/px）、默认无背景、ClearType alpha、TrafficMonitor 风格双行 32px、
> 设置页显式「保存任务栏设置」。以下为后续待办，远程无真实设备时先做「离线可做」。

### 离线可做（远程优先）

- [x] **补齐离线自动化测试**（2026-12-28）：`TaskbarConfig` 默认值 / 归一化 / 背景别名 / 字体家族、
      DPI / 字号换算（96/120/144/192）与 32px 双行/三行/大字号 clamp、图标优先级（custom 缺失回退）、
      四种对齐边界的 GDI 布局、零/单/多设备可见性与命中、看门狗时机、日志 512 KiB 轮转；
      `cargo test --bin crosshid-nsh` 17 个测试全绿（含下方看门狗失败注入）。
- [x] **任务栏诊断日志与看门狗**（2026-12-28）：`%APPDATA%\crosshid\taskbar.log` 状态变化日志、
      `UpdateLayeredWindow` / `GetPixel` / `SetWindowPos` 失败记录、3 秒无成功渲染触发 hide/show + 重绘、
      5 秒冷却；已用真实 release 冒烟（当前设备休眠时记录 started + hidden:no-battery，无刷新/渲染错误）。
- [x] **看门狗失败注入恢复实测（离线，2026-12-28）**：测试内仅允许 `#[cfg(test)]` 注入
      `UpdateLayeredWindow` 一次失败；在真实离屏 layered HWND 上调用渲染，确认连续失败计数=1 后
      `watchdog_tick` 触发一次恢复（hide/show + SetWindowPos + 立即重绘），第二次渲染成功、
      failures 归零、`last_render_ok_ms` 刷新、`watchdog_recoveries=1`；`ui.shown` 留给下一 refresh tick。
- [x] **外部心跳看门狗（2026-12-28）**：独立线程 `crosshid-taskbar-watchdog` 每秒读
      `TASKBAR_HEARTBEAT_MS`（`WM_TIMER` 更新）；>5 秒无心跳记 WARN（30 秒冷却）并
      `PostMessageW(WM_TIMER)` 尝试唤醒丢失的定时器，恢复后记 INFO；纯状态机测试验证
      warn/冷却/再次 warn/Recovered。不阻塞 UI 锁。
- [x] **假设备完整显示链路集成测试**（2026-12-28）：最小假 `DevicePack` + 假 values 的
      `collect_devices_with`（无值、单设备、多设备、排序、上限、单位非 `%`、断开过滤）；
      测试用离屏 layered HWND 走 `refresh_with_devices` → 无电量隐藏 → 单设备 shown/首帧日志 →
      三设备宽度增长/状态变化 → 仅百分比变化不重复状态日志 → 全隐藏 → 重新出现；
      nsh-gui 当时 19 个测试全绿（后继字体枚举测试后共 20 个）。
- [x] **设置页体验**（2026-12-28）：已安装字体搜索弹窗（GDI 枚举 + 实时预览，选择只改草稿）、
      「打开任务栏日志」按钮、保存中/无修改置灰状态、未保存离开确认（继续编辑/放弃并恢复磁盘草稿）；
      UIA 实测字体列表 169 个、预览文字、改草稿→返回出现确认→放弃后磁盘配置保持不变。
- [ ] **验证任务栏重建状态切换（需本地交互桌面）**：Explorer 重启、任务栏重建、显示/隐藏切换。
- [ ] **真实设备唤醒后复核显示日志**：确认 `taskbar.log` 出现 `strip shown ...` 与
      `first layered frame rendered ...`。
- [x] **DirectWrite / Direct2D 实验版（2026-12-28）**：`font_render = "gdi" | "dwrite"`（默认 gdi）+
      设置页「文字渲染」切换；独立 `src/dw_text.rs` 用 IDWriteTextLayout（NO_SNAP|CLIP、垂直居中、单行）
      → ID2D1DCRenderTarget（GDI 兼容、预乘 BGRA）→ 预乘 alpha 合成，失败自动回退 GDI；线程内缓存资源；
      单测与预览 `target/taskbar-dwrite-*.png`，nsh-gui 24 tests 全绿。
- [ ] **DirectWrite 目测验收 / 默认选择**：需本地桌面看实际任务栏效果，再决定是否把 `font_render` 默认改为 dwrite。
- [x] **安装包实际安装冒烟**（2026-12-28，用户授权）：新版 `CrossHid-NSH-Setup-0.1.0.exe`
      静默安装 exit 0 到 `%LOCALAPPDATA%\Programs\CrossHid NSH`；安装 exe 哈希与 dist 一致，
      UI bundle/capabilities 与 dist 一致（含 taskbar.fonts/openLog）；安装目录无 `devices/`，
      真实数据目录设备包保留；从安装目录启动 PID 40032，主窗口 CrossHid，taskbar.log 记录
      started + hidden:no-battery（休眠）。未卸载，已留在安装版运行。
- [x] **全离线回归 + CI（2026-12-28）**：root fmt、clippy all-targets、cargo test --lib 60 passed、
      guard-selftest 9/9、lock --check 通过；nsh-gui 24 tests、clippy all-targets、fmt 通过；
      `.github/workflows/ci.yml` 新增 `nsh-gui` job（windows-latest：fmt / clippy / cargo test --bin crosshid-nsh）。
- [ ] **设备库 verify/replay 基线对齐**：本地 `crosshid-devices@17c7f75` 的设备包与旧 fixtures 不匹配，
      verify/replay 8 组中 7 组失败（未修改设备库；属既有基线问题），需要设备库侧更新夹具/包后再作为回归门。

### 需本地桌面或真实环境

- [ ] **验收当前版本**：确认 Microsoft YaHei 10px 观感、无背景、保存按钮，并最终决定默认字号单位与数值。
- [ ] **DPI / 多环境验证**：100/125/150/200% DPI、深/浅主题、任务栏位置、1–3 行布局、长设备名。

### 已确认

- [x] **T88 电量间歇显示 `—`**（2026-12-28）：键盘进入休眠导致，属于正常行为而非读取 bug；
      休眠时只显示仍能读到电量的设备，全部无读数时任务栏条隐藏，唤醒后恢复。

---

## 参考项目借鉴候选（2026-12-28 调研，尚未排期）

> 参考仓库仅 clone 到未跟踪的 `target/research/` 用于阅读：
> HaloBattery（MIT，`f5363aa`）、BatteryHub / Wireless-Device-Battery-Monitor（GPL-3.0-or-later，`8b2e98c`）。
> 另有原版 BatteryHub：krisgfx9 / Wireless-Device-Battery-Monitor（C++/Win32，GPL-3.0-or-later，`c46ba83`）。
> GPL 项目只借思路/交互/协议事实，不复制代码；MIT 项目如复用代码需保留版权与许可声明。

- [x] **休眠设备保留上次电量宽限期（2026-12-28 首版）**：`taskbar.toml` `dim_sleeping=true`、`stale_grace_secs=300`（0–3600）；
      新鲜值优先，无新读数时保留上次值并 dim（可关），hover 显示上次读数 age/可能休眠；读回新鲜值立即恢复；超过宽限期移除；
      `last_known` 线程内存缓存，重启清空；测试覆盖 quiet/恢复/边界过期。独立「保留断开设备」仍为未实现候选。
- [x] **充电状态与充电视觉（2026-12-28 首版）**：设备包新增可选 listen 能力 `field.unit="charge"`（0未知/1未充电/2充电中）；
      Rapoo V2 加 `capabilities.charging`（status offset 6）。容器按 unit 读取，不写死设备；任务栏值文本追加 ⚡，hover 写「充电中」，
      充电时重新武装低电量提醒且不触发；真实充电回读仍待真机复核。
- [x] **低电量提醒（2026-12-28 首版）**：全局阈值 5–40 默认 20，支持 10%/5% 跟催；仅 fresh 0–100%、非充电时触发一次，
      比阈值高 >10pp 或充电后重新武装；缺失/休眠不重复触发；触发写 WARN `battery alert:`，可选 `MessageBeep` 声音（默认关）；
      每设备可改阈值/禁用提醒。**满电通知已加（2026-12-28）**：`full_charge_alert=true` 默认开；同一充电周期需先看到充电中
      低于 100%，首次到 100% 写 `battery alert: full ...`（可选同一声音）；已在 100% 开始充电不触发、未拔电不重复、换周期重置。
      **全屏静默首版（2026-12-28）**：`quiet_fullscreen=true` 时用 `SHQueryUserNotificationState` 判定全屏/忙碌/演示/静默/锁屏，
      事件暂存（去重）不写日志不响铃，状态恢复后补写日志并最多响一次。未做：Windows Toast。
- [x] **一键诊断报告（2026-12-28 首版）**：设置页「生成诊断报告」调用 `taskbar.diagnostics`，写 `%APPDATA%\crosshid\diagnostics.txt`
      并打开 Notepad；含 app/OS/arch、data_dir、taskbar.toml、设备包列表/能力/当前值、taskbar.log 最近 32 KiB。
      未做：HID 接口/集合枚举与自动脱敏（报告含本地路径注意复查），无自动上传。
- [x] **任务栏空间不足隐藏（2026-12-28 首版）**：使用已有 `left_limit` 避让后，检查 strip 必须完整落在任务栏内
      （左右各 4px 边距，`taskbar_room_ok` 纯函数测试边界/副屏坐标）；放不下时 `ShowWindow(SW_HIDE)` + `hidden:no-room` WARN 日志，
      不越界覆盖其它控件；窗口稍后变宽/设备减少时下次 refresh 自动恢复。后来增加自动缩窄：原样式放不下先尝试 `compact` 仅图标布局，
      仍放不下才隐藏；未做：自由拖动/多显示器记忆/托盘回退。
- [x] **设备卡菜单增强（2026-12-28 首版）**：图标弹窗扩展为「任务栏设备设置」：自定义名称（≤40 字，任务栏名称/短名同步）、
      任务栏显示/隐藏、每设备告警阈值（留空全局）、允许/禁用提醒；自动保存，仍保留图标与自定义图片；不做删除设备。
- [x] **历史/预计续航首版（2026-12-28）**：`history_enabled=true` 时写 `battery-history.json`；每设备最多每 30 分钟采样
      （充电状态切换可 60s），30 天保留，超过 2MB 丢最旧点；hover 仅在近 24h 有 ≥4 点、≥2h、下降 ≥3pp 时给保守「预计还可约 X」，
      充电点不计入趋势/缺口不插值。测试 4 个。未做：24h/7d/30d 图、hover 卡片、forecast、退出/异常清理细节。
- [x] **Compact 仅图标样式 / 自动缩窄（2026-12-28 首版）**：`style="compact"` 只画任务栏图标（无名称/电量文字），hover 仍有完整信息；
      设置页「显示形式」可显式选；原样式空间不足时先自动尝试 compact（`ui.config.style` 临时用于渲染，磁盘配置不变，
      状态日志含 style），仍放不下才 hidden:no-room；测试覆盖 compact 更窄与配置归一化。
- [ ] **其余样式与相同类型区分**（P3）：Classic/Pixel 风格、Bar/Ring/Tray、两个同类设备自动取 3 字母 caption 尚未实现。
- [ ] **VT9 PRO 一代/4K 支持**（设备库侧，待硬件）：BatteryHub `DEVICES.md` 记录 1K `24AE:185A`、4K `24AE:1601`、`24AE:1211` 未明；
      V2 的 `24AE:14A9` 仅是本机实测组合，其他变体需抓包/真机后独立适配，不能把 PID 盲加到 V2 包。

> 明确不借鉴：Now Playing / App volumes / Mic mute / 快捷键 / HeadsetControl / 闲置蓝牙手柄断开 /
> 未知设备协议猜测。它们超出 CrossHid「设备配置 + 电量」范围，且“猜未知设备协议”会违背容器零设备知识边界。

---

## P0-N · NSH 版替换 Tauri（剩余项）

> NSH 版主窗口、托盘、设备 HTML、AppView、CHDL overlay 和安装包主体已完成；
> 已完成项与验证证据见 [nsh-gui/README.md](./nsh-gui/README.md)。
> 这是个人项目：发布级工程化不作为阻塞项，下面只列真正还没收尾的部分。

### 切换默认入口前

- [x] **最终安装包实装回归**（2026-12-27）：当前安装包静默安装/启动/卸载/重装通过；
      安装版主窗与 T88/Rapoo 设备 HTML 正常，无设备包副本，无悬浮窗自动弹出。
- [x] **T88 / Rapoo 真机核心回归**（2026-12-27）：T88 电池 listen、灯效单高亮、亮度 4→3 写入恢复；
      Rapoo 电量/DPI 回读、DPI 4→5→4 写入恢复；Rapoo 同值写入 `code 1` 已确认是共享写闸门 L3 的
      「无操作写」拒绝，不是 NSH 迁移回归（见 `docs/验证记录.md`）。
- [ ] **真机剩余项**：T88「恢复初始（静态恒亮）」按钮实际点击、托盘设备动作逐项点击、物理热插拔。
- [x] **切换默认入口并移除旧 Tauri 代码**（2026-12-27）：README 快速开始/产品入口改为 NSH；`tools/build-installer.ps1` 委托给
      `nsh-gui/tools/build-installer.ps1`；`crates/gui/` 与 Tauri 安装脚本已删除（历史提交 `987d8c9` 可回溯）；
      NSH 需要的 CHDL JS/CSS 与图标已迁到 `nsh-gui/shared/`、`nsh-gui/icons/`。
- [x] **本地归档 NSH 改动**（2026-12-27）：已提交 checkpoint `987d8c9`
      （`feat(nsh): migrate NSH GUI prototype with delivery and device UI parity`）；未 push。

### 非阻塞增强（当前个人使用可以先不做）

- [ ] **悬浮窗重新上架前需要产品设计**：per-pack AppView / CHDL overlay 的形态、内容和交互尚未规划设计；
      当前已用 `OVERLAYS_ENABLED = false` 隐藏主窗口、托盘、设置页入口，并停止自动创建 AppView（host/UI 代码保留）。
- [x] **设备 HTML 动态 `import()` / `new Worker(相对脚本)`**（已完成 2026-12-27）：
      通过 NSH `html + baseUrl + allowOrigin` + 每包独立 127.0.0.1 loopback origin 原生加载；
      合成模块/Worker 测试、T88/Rapoo 真实 UI 与来回切换均已验证（见 nsh-gui/README.md「设备 HTML 动态模块 / Worker 与 per-pack origin」）。
- [x] **设备页 host 侧 pack 会话绑定（安全第一步，2026-12-27）**：
      `pack.html` 生成随机 session token；shim 每次 invoke 携带；Rust host 的 `caps.get` / `dev.*` / `listen.values` / `asset.read`
      用 token→pack 解析目标，忽略调用方 `pack` 参数；无效/过期 session 拒绝，TSX 侧也校验当前 token。
      验证：请求 `dev_info` 时伪造 `pack: rapoo.vt9pro` 仍返回自己的 `langtu.assetdyn`；伪造 session 得到 `FORGED_BLOCKED`；
      动态 import/Worker 与 T88/Rapoo 真实设备 HTML 仍正常（见 nsh-gui/README.md、`target/nsh-spike/session-bound-test.png`）。
- [ ] **未知来源设备包的强隔离（尚未完成）**：
      已补每包独立 loopback origin（不同端口）+ WebView `allowOrigin` + host 侧 session token→pack 绑定；
      但仍复用主窗口同一个 WebView，不是每包独立子 WebView/label 绑定；loopback 服务无 token、对任意本机进程不是强安全边界；
      `WEB_SHIM` 仍是应用层适配。若正式支持不可信第三方设备包，下一步做 Rust 原生 `url_scheme`（`crosshid-device://<pack>/`）
      / 独立子 WebView、更窄的权限面和 loopback 鉴权；在此之前只适合自己信任的设备包。
- [ ] **CHDL overlay 真实设备覆盖（按需）**：目前只在 `overlay.demo` 验证过；
      真实设备包若要使用 CHDL，需要在设备库声明 `[ui.overlay.regions]` 后再做真机验证。
- [ ] **发布工程（个人项目暂缓）**：代码签名、自动更新、GitHub Actions/自动发布。

---

## P0 · 设置界面（主体已完成，剩两项）

- [x] **设置页**：主窗口「设置」+ 托盘「设置…」；数据目录输入框、来源显示
- [x] **校验**：只读扫描目录，列出包名/id/版本与错误（`pack::scan_data_dir`，CLI 也可用）
- [x] **打开目录 / 恢复默认 / 应用**
- [x] **改目录时迁移状态**：复制旧 `state.toml` 到新目录并保留原文件（3 个单测）
- [x] **应用后自动重启**（托盘菜单与监听线程要按新目录重建，不做热重载）
- [x] **首次使用引导**：没有设备包时状态栏直接给出应放置的目录
- [x] 设置写入加锁（`filelock.rs`，状态/配置写入都加锁，3 个单测）
- [x] 便携模式（`portable = true` → 数据目录在 exe 同级 `data/`；路径解析单测）

## P1 · 待真机确认（T88 灯光修复，代码已完成）

- [x] 缺「开启灯光」→ 新增 `light_on`（`restore = "light"`）
- [x] 调亮度会改灯效 → 状态槽记忆，只改亮度字节
- [x] **人眼确认**（2026-10-28 用户实机确认：灯光方案正常）：
  - [x] 静态恒亮下调亮度 → 仍是稳定白光，不变成"单点亮"
  - [x] 动态呼吸下调亮度 → 仍是呼吸，不换灯效
  - [x] 关闭灯光 → 开启灯光 → 回到关灯前的灯效
- [x] **设置页「校验」「应用」实机点击确认**（用户 2026-10-28 确认正常）
- [x] **重新安装并验证新版本**：安装包现在**不含设备包**，装完需要
      `pwsh tools\sync-devices.ps1 -DataDir "$env:APPDATA\crosshid"`
      或手动把设备包放进 `%APPDATA%\crosshid\devices\`

---

## P2 · 技术债 / 已知缺陷

| # | 事项 | 位置 | 备注 |
|---|---|---|---|
| 1 | `state.toml` 无写锁，多实例并发会互相覆盖 | `src/state.rs` | CLI 与 GUI 同时操作才中招 |
| 2 | 状态槽可能与真实状态不符（用户在官方驱动里改过） | `src/device.rs` | 加 `crosshid forget <pack>` 重置入口 |
| 3 | ~~`[safety]` 未接线~~ | `src/device.rs` | 已接线；L0-L2 不可关，关闭项会警告 |
| 4 | `run_set` 假设读应答有 4 字节状态头 | `src/device.rs::run_set` | 缺口 #2，设备包应声明 `read_prefix_len` |
| 5 | 没有"看清楚要发什么"的手段 | `src/main.rs` | `action` 加 `--print-frame` |
| 6 | ~~托盘菜单不显示当前状态~~ | `src/tray.rs` | 已用状态槽记忆打 ✓（`crosshid menu` 可断言） |
| 7 | ~~覆盖率只警告~~ | `src/verify.rs` | 已加 `--strict`（覆盖率不足即失败） |
| 8 | ~~replay 缺参数提示~~ | `src/replay.rs` | 已列出抓包里该参数出现过的值 |
| 9 | ~~数据目录只能一个~~ | `src/settings.rs` | 已支持 `extra_devices_dirs`（`settings --add-devices-dir`） |
| 10 | 安装版首次启动没有可直接点的入口 | `crates/gui` | 归到 P0 首次启动引导 |
| 11 | ~~单实例保护~~（已实现 2026-11-07） | `crates/gui` | 命名互斥量 `Local\CrossHid.SingleInstance`，第二个进程在 Tauri/WebView2 初始化前退出，并用 `FindWindowW` + `ShowWindow` 唤起已有主窗；实测第二实例 133 ms 退出、第一实例保持运行 |

---

## P3 · 发布 / 工程化

- [ ] 安装包代码签名（现在双击会弹 SmartScreen）
- [ ] GitHub Actions：`fmt --check` / `clippy` / `test` / 两个包 `verify`+`replay`（全离线）
- [ ] `devices.lock`：容器版本 ↔ 设备库 commit 固定
- [ ] `crosshid restore`：从 `<数据目录>/backup/` 一键回滚
- [ ] macOS / Linux 实测（`[transport.linux]` 全是 `unverified`）
- [ ] 安装包体积优化（GUI 10 MB，其中 WebView2 需要用户机器已装）

---

## P4 · 设备覆盖

- [ ] **T88 补齐未描述的帧**：抓包里还有 184 条命令帧没被任何声明覆盖
      （`07 10 …` / `0b 1c …` / `10 10 …` 开头），可能是按键映射、回报率、宏
- [ ] T88 未知字节：`byte10` / `byte13` 含义未确认（`byte13=03` 疑似速度）
- [ ] Rapoo 能力扩展：回报率、按键映射、灯效（目前只有 DPI/电量/监听）
- [ ] 第三个设备（换品牌再验证方法论）
- [ ] **手柄**：等 T88 按键帧解出、`table` 原语拿到真机验证后，先选一款有 HID 配置面的
      （Switch Pro / 8BitDo）验证；XInput 纯输入设备（无配置面）不需要支持

---

## P5 · 蓝牙（三模）——待实测与后续

> 传输维度的**代码已就位**（`[match] bus` / `[transport.*] buses` / `hidscan --bus` /
> 设备界面连接提示），但"蓝牙下能不能配置、怎么配"取决于设备事实。
> 下面按顺序做，**前两项没有结果之前不要改 schema**。

- [ ] **① 实测 BT 下的 HID 枚举**（需把设备切到蓝牙）
  ```powershell
  crosshid hidscan --bus bluetooth
  ```
  记录：VID/PID 是否变化、product string、暴露哪些 collection（是否还有 0xFF60/0xFF59、
  usage 0x61）、interface_number 与端点是否与 USB 相同。
  结果决定 `[match] bus` 和 `[transport.windows] buses` 怎么写；PID 若变了，`pid = [...]` 要加一项。
- [ ] **② 判定 BT 下配置通道是否存在**
  - 能打开厂商 collection：试 `crosshid read --cap …` / `action`，能通就补 BT 实测记录；
  - 打不到：设备包声明 `buses = ["usb"]`，界面明确提示"蓝牙模式不支持配置，请切到 2.4G/有线"；
  - 配置只在 **BLE GATT 自定义服务**里（不在 HID report）：当前 hidapi 路径打不到，
    需要 BLE GATT 客户端（如 btleplug）——属于新传输实现，**先探测再决定，别提前引依赖**。
- [ ] **③ 按传输区分 transport 参数（条件触发）**
  若同一设备 USB 与 BT 的 `frame_len` / `report_id` / `recv_mode` / 接口号不同，
  单份 `[transport.windows]` 就不够，需要扩展为 `[transport.windows.usb]` /
  `[transport.windows.bluetooth]`。涉及 `hid::open`、`verify`/`replay` 选 frame_len、
  `hidscan` 展示——**先有 ① 的实测数据再动 schema**。
- [ ] **④ 切换传输后的状态记忆**
  现在状态槽按 pack id 记。需实测：切到 BT 改一个值、切回 USB 后是否复位？
  若两种模式状态独立，要考虑 `mem:<pack>:<bus>:…` 或按"设备实例"记录，
  否则会出现"回显与真实设备不一致"（就是 §30/§33 修过的那类问题）。
- [ ] **⑤ BT 的抓包与验证链**
  - Linux：`btmon` / btsnoop → 新增 `crosshid btlog` 解析器，`verify`/`replay` 才能覆盖 BT；
  - Windows：没有公开的 BLE 抓包，只能"真机读写 + 文档标注"；
  - 结论：BT 的离线验证主要能在 Linux 侧做，README 里要写清楚这个限制。
- [ ] **⑥ UI 与文档**：设备列表/设置页也显示连接方式（设备界面已有）；
      文档补"三模设备的配置通道常见限制"（很多厂商只在 2.4G/有线暴露私有通道）。

---

## P6 · 文档

- [x] `AGENTS.md`（授权规则 / 约束 / 验证矩阵 / 陷阱）
- [x] 状态槽机制：规范 §3.9.2 + 架构 §3.6 + 验证记录 §30
- [x] 数据目录模型：架构 §9.1/§9.2/§9.5 + 容器使用 + README
- [ ] README 补截图（托盘菜单、设备界面各一张）
- [ ] 设备库仓库 README 补 v0.4 状态槽说明
- [ ] 「加新设备」最小模板（含 `memorize` 示例）

---

## 已完成（近期）

- [x] **三模支持（传输维度）**：`hidapi` 的 `BusType` → `[match] bus` / `[transport.*] buses`；
  `hidscan --bus`、打开设备时的传输过滤与明确报错；设备界面显示"已连接·USB/2.4G"
  或"蓝牙（该模式不支持配置）"
- [x] **表格型能力（table）**：schema（item_len/count/columns）、L0/L3 自动推导、
  整表回读比对、`crosshid table` 读/改；10 个新单测
- [x] **代码风格基线**：`rustfmt.toml`（max_width=100 默认风格）+ 一次性 `cargo fmt --all`
      （20 文件）；CI 加 `cargo fmt --all -- --check`；本地 `.githooks`（pre-commit 查格式、
      pre-push 查 clippy）；`git config core.hooksPath .githooks` 已启用

- [x] **真机补齐**：Rapoo `restore --yes` 回滚闭环、`[safety]` 关闭后的跳过行为、
      T88 菜单 ✓ 标记、安装版 smoke（验证记录 §38）

- [x] **D1 `[safety]` 接线**：`safety_flags` 控制备份/回读/回滚；关闭时 set 与 verify 都告警；
      L0-L2 不变量不受影响（4 个单测）
- [x] **D2 `crosshid restore`**：解析备份载荷（`parse_backup` + 4 单测），
      走 L1/L2 + 可选回读比对；`--yes` 才写
- [x] **D3 `devices.lock`**：`build` 写入设备库 commit + 包版本/哈希；
      `crosshid lock --check` 检出被手改的包（实测篡改可检出）

- [x] **离线工程化**：clippy 零 warning（10 项 lint 修完）、`.github/workflows/ci.yml`、
      `verify --strict`、`replay` 缺参数时列出可用值
- [x] **并发安全**：`filelock.rs`（原子创建 + 超时 + 陈旧锁抢占）；state/settings 写入加锁
- [x] **便携模式**：`portable = true` → 数据目录在 exe 同级 `data/`，优先级 单测覆盖
- [x] **托盘状态标记**：菜单用状态槽记忆打 ✓（灯效/亮度/开关）
- [x] **多设备包目录**：`settings --add-devices-dir`，发现逻辑合并去重

- [x] **`readable` 落到应用与校验收**：只写设备禁止声明读能力（`verify` 拦截）；
      设备界面改用 `dev_info` 生成文案；扫描/设置页校验列表标注 只写/可回读

- [x] **设备包初始状态**：`[initial.<slot>]`（帧 + 参数 + schema 校验）；
      界面三态回显（上次设置 / 设备包默认值 / 未设置）；
      显式重置入口 `crosshid reset --slot` + 界面「恢复初始」

- [x] **设备界面状态回显**：`dev_caps` 暴露 `value`/`selected`；关灯时灯效磁贴压暗；
      新增 `mem:<slot>:off` 标志（修用户报告的"打开后配置全空"）

- [x] **设置界面落地**：主窗口/托盘入口、数据目录校验与迁移、自动重启
- [x] **安装版验证**：安装包不含设备包，设备包构建到 `%APPDATA%\crosshid\devices`，
      安装版与开发版看到同一份数据目录（2 个设备包）
- [x] 主窗口命令改用 `tauri::Webview`：设备子 Webview 存在时 `WebviewWindow` 注入会报
      "current webview is not a WebviewWindow"（见验证记录 §32）


- [x] **数据目录重构**：`settings.rs`（`CROSSHID_DATA_DIR` / `settings.toml` / 默认
      `%APPDATA%\crosshid`）；设备包、`state.toml`、备份统一放 `<数据目录>`；
      `crosshid settings` 子命令；GUI 只从数据目录读包
- [x] **去掉内嵌设备包**：`tauri.conf.json` 不再打包 devices；`build-installer.ps1`
      不再生成 `resources/devices`；删掉 `target/<profile>/devices` 副本来源；
      设备包发现不再扫描 exe 同级/向上 5 层
- [x] 状态槽机制：`frames.*.memorize/off`、`capabilities.*.restore/fallback_frame`、
      `params.*.default`；`cargo test --lib` 10 例
- [x] T88 v0.4.0：开灯 / 静态恒亮参数化 / 关灯不覆盖记忆；界面把「灯光开关」放到最上面
- [x] 托盘去掉"没选过灯效就不给亮度入口"的拦截；界面滑杆改走 `do_action`
- [x] 文档：AGENTS.md、架构 §5.4/§5.5、README 修复
