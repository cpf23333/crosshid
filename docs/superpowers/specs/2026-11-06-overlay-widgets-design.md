# 悬浮窗与设备包自绘片区 · 设计文档

- 日期：2026-11-06
- 状态：待评审（评审通过后才出实施计划）
- 范围：单 WebView 悬浮窗、设备包 wasm 自绘片区、平台字段预留
- 关联：[架构设计](../../架构设计.md)、[设备描述规范](../../设备描述规范.md)、[AGENTS.md](../../../AGENTS.md)

## 0. 一句话

新增一个**桌面常驻、置顶、透明、无边框**的悬浮窗，整个悬浮窗只用 **1 个 WebView**；每个片区由设备包提供 **纯 wasm 模块**，通过零 import 的 **CHDL 显示列表**把画面交给宿主，宿主管文本/DPI/主题/输入，设备包不提供任何 HTML/JS；布局在主窗口编辑、悬浮窗只读。

## 1. 已确认决策

| # | 决策 |
|---|---|
| 1 | 悬浮窗形态：桌面常驻小组件；主窗口编辑器；悬浮窗只锁布局，片区控件仍可交互 |
| 2 | 悬浮窗只用一个 WebView（主窗口另算；不再为每个包/每个片区开子 Webview） |
| 3 | 设备包自定义内容 = `.wasm`；每包一个 Worker；wasm **零 import** |
| 4 | 渲染契约 = CHDL display list（宿主 Canvas2D 画）；`RAW` 像素逃生口留到 v1.1 |
| 5 | 文本/DPI/主题/字体由宿主负责；v1 不加 `measure_text` import，用 `align + wrap_w` |
| 6 | 交互 = 宿主转发 pointer、包输出 actions、宿主按 manifest 校验后执行能力 |
| 7 | 设备包原有 HTML 配置界面**保持现状**（子 Webview / `add_child` 不变；unstable 只是升级维护风险，不作为本期改动目标） |
| 8 | 跨平台只做**契约预留**：`platforms` + 按 OS 选 transport + 不支持提示；本期只实现 `windows` |
| 9 | 非目标：原生主界面、包自绘整个配置界面、多 WebView、跨 OS/arch 承诺 |

## 2. 架构总览

```
主窗口（HTML/JS，1 个 WebView）
 ├─ 设备列表 / 通用能力面板 / 设备自带界面（现状，子 Webview）
 └─ 新增「悬浮窗编辑器」：片区目录、拖拽/缩放、保存
        │ invoke
┌───────▼──────────────────────────────────────────────┐
│ Tauri 壳（Rust）                                      │
│  ├─ overlay 窗口（1 个 WebView，透明/置顶/无边框）      │
│  ├─ overlay.toml 读写（FileLock）                      │
│  ├─ 片区 → (pack, region) 映射；actions 校验            │
│  └─ 现有引擎：capabilities / listen_values / dev_*      │
└───────┬──────────────────────────────────────────────┘
        │ 1 个 overlay WebView（宿主页面）
┌───────▼──────────────────────────────────────────────┐
│ overlay.html（容器可信页面）                           │
 │  ├─ 每片区一个 <canvas>                              │
 │  ├─ 每片区一个 Worker（宿主脚本）                      │
 │  │    └─ WebAssembly.instantiate(pack.wasm, {})       │
 │  ├─ 解析 CHDL → Canvas2D；转发 pointer/state          │
 │  └─ actions → invoke overlay_action（Rust 校验）      │
└──────────────────────────────────────────────────────┘
```

关键点：**wasm 里没有任何宿主函数可调**（零 import），能力只能通过宿主中继；Worker 没有 `window`/`__TAURI__`，可随时 `terminate()`。

## 3. 数据与契约

### 3.1 用户布局 `<数据目录>/overlay.toml`

```toml
version = 1

[window]
x = 80
y = 80
width = 420
height = 160
topmost = true
interactive = true      # false = 整窗点击穿透（纯展示）
opacity = 1.0

[[region]]
id = "r1"               # 用户侧实例 id，唯一
pack = "rapoo.vt9pro"
region = "dpi"
rect = [12, 12, 180, 72]  # 逻辑像素 x/y/w/h
```

- 布局是**用户配置**，不是设备包内容；设备包卸载/缺失时显示占位，不崩溃。
- 写盘复用 `FileLock`（[filelock.rs](../../../src/filelock.rs)），与 `state.toml` 同风格。
- 板块数量上限：默认 ≤ 8；单个片区 ≤ 1024×1024。

### 3.2 设备包声明 `[ui.overlay.*]`

```toml
[ui.overlay.regions.dpi]
name = "DPI 档位"
wasm = "overlay/dpi.wasm"    # 相对 ui/，由 build 整目录复制
size = [180, 96]             # 推荐尺寸
[ui.overlay.regions.dpi.actions.set]
cap = "dpi_gear"             # 只能引用本包能力
mode = "auto"                # auto = 有 param/frame 走 action，否则 set
param = "level"              # 可选；不写则用能力自身的 param
```

校验（新代码，`pack::validate` 扩展）：

- `wasm` 路径必须在 `ui/` 下、文件存在、≤ 2 MiB；
- `size` 在 16–1024 之间；
- `actions.*.cap` 必须存在于本包能力表，且 kind 不是 `listen`；
- `actions.*.mode ∈ {auto, set, action}`；`param` 若给出，必须出现在该能力的帧参数里；
- region id 只允许 `[a-z0-9_-]+`。

构建：`crosshid build` 已整目录复制 `ui/`（[build.rs](../../../src/build.rs)），无需改构建逻辑；`sandbox.rs` 的 `mime_of` 建议同时补 `application/wasm`（为将来直链预留）。

### 3.3 新增 Rust 命令（草案）

| 命令 | 作用 |
|---|---|
| `overlay_catalog()` | 所有包声明的片区 + 能力 + 支持平台 |
| `overlay_get()` | 当前布局 + 窗口状态 |
| `overlay_save(layout)` | 校验后写 `overlay.toml` |
| `overlay_toggle(visible)` / `overlay_set_interactive(bool)` | 显隐 / 点击穿透 |
| `overlay_asset(pack, path) -> bytes` | 读 `ui/` 下文件（路径校验，`tauri::ipc::Response` 原始字节） |
| `overlay_state()` | 所有片区需要的能力当前值（含 listen） |
| `overlay_action(region_id, action_id, value)` | 按片区→包→cap 校验后执行 |

`overlay_asset` 用原始字节响应，避免给 `crosshid://` 加 CORS；路径校验复用 `sandbox::serve` 的规则（拒绝 `..`、规范化后仍在 `ui/` 下）。

## 4. CHDL v1（Canvas Host Display List）

### 4.1 内存模型

宿主把 events blob 写进 guest 内存 → 调 `render` → 读回 output blob。**guest 不 import 任何宿主函数。**

guest 导出：

```
memory                         (wasm 线性内存)
alloc(size: u32) -> u32
render(events_ptr: u32, events_len: u32) -> u32   // 返回 output header 指针
```

output header（guest 内存，5 × u32）：

```
status, dl_ptr, dl_len, actions_ptr, actions_len
```

### 4.2 命令集

| op | 名称 | 载荷 |
|---|---|---|
| 0x01 | RECT | x, y, w, h, radius, color(u32 RGBA) |
| 0x02 | CIRCLE | cx, cy, r, color |
| 0x03 | ARC | cx, cy, r, start_deg, sweep_deg, width, color |
| 0x04 | LINE | x1, y1, x2, y2, width, color |
| 0x05 | TEXT | x, y, size, color, flags(u16), str_off, str_len, wrap_w |
| 0x06 | CLIP_PUSH | x, y, w, h |
| 0x07 | CLIP_POP | — |
| 0x08 | RAW | x, y, w, h, ptr, len（v1.1 预留，v1 不实现） |

- TEXT flags：align(0/1/2 = left/center/right)、baseline、wrap 开关；字符串 UTF-8，放独立字符串区，命令里存 offset/len；`wrap_w > 0` 时宿主按宽度换行（CJK 逐字断）。
- 坐标逻辑像素；宿主按 DPR 缩放。颜色 RGBA u32。
- 输出末尾是 actions：`[{action_id: u32, value: i64}]`。

### 4.3 限制（宿主强制）

| 项 | 上限 |
|---|---|
| 单帧 display list | 256 KiB |
| 命令数 | 4096 |
| 单条文本 | 512 字符 |
| actions | 32 |
| guest 内存 | 64 MiB（超限终止） |
| 单帧执行 | 100 ms（超时 `terminate()` Worker） |

解析器必须做完整边界校验（offset/len/UTF-8/op 码/坐标有限性），任何非法输入丢弃整帧并标记片区错误，不允许 panic。

### 4.4 包 SDK 形态（语言无关）

原则：**ABI 即契约，SDK 只是糖**。借鉴"单一 canonical ABI + 薄绑定"的结构（业界多语言 UI 库的常见做法；只借鉴思路，不引用 BUI 代码——其许可证为 GPL，且核心是未审计的 LLM 生成 C）。

- **`chdl.h`（C ABI）**：只定义 guest 导出（`memory` / `alloc` / `render`）、output header、命令编码、events blob 布局、`version` / `status`；宿主只认 ABI，不认语言。
- **Rust SDK（首选）**：`chdl` crate 提供 `Builder`（命令 / 字符串表 / actions）、events 解析、`export_guest!` 宏；示例包不直接手写二进制。
- **其它语言**：C/C++/Zig/AssemblyScript/TinyGo 等能编译到 `wasm32` 的语言，按 `chdl.h` 实现三个导出即可；容器不提供宿主侧绑定（宿主只有 Rust）。
- **版本与错误**：ABI 头带 `version`；output header 带 `status`；宿主拒绝未知版本，非零 status 显示为片区错误；SDK 与 ABI 同版本发布。
- **所有权规则（写进 ABI 文档）**：host 用 `alloc` 申请 events 缓冲并写入；guest 在 `render` 内分配 output 缓冲，至少存活到 host 读完本帧；guest 不得跨帧持有 host 指针；字符串一律 UTF-8 + offset/len。
- **不搬运**：不移植 BUI 的控件树 / 交互模型，也不做 tkinter/Qt/HTML 语法适配层；SDK 只负责"事件进、显示列表出"。

## 5. Worker 协议

宿主脚本 `overlay-worker.js`（可信，随 App 打包）：

| 消息 | 方向 | 内容 |
|---|---|---|
| `init` | 主→Worker | wasm 字节、片区尺寸、DPR、主题 token |
| `state` | 主→Worker | 能力值（JSON 或二进制） |
| `pointer` | 主→Worker | 类型（down/up/move/leave/wheel）、逻辑坐标、按钮 |
| `tick` | 主→Worker | now_ms（按需，默认 100 ms） |
| `frame` | Worker→主 | display list + actions（transferable） |
| `error` | Worker→主 | 解析/执行错误摘要 |

- Worker 用 `WebAssembly.instantiate(bytes, {})` 实例化（零 import）。
- 每帧由宿主驱动；无 frame 时按需重绘。
- 超时/内存超限：`terminate()` + 重建 Worker（最多 1 次，之后显示错误占位）。
- Worker 拿不到 `__TAURI__`/DOM；host 只通过 `overlay_asset` 提供 wasm 字节。

CSP 需加：`script-src 'self' 'wasm-unsafe-eval'`、`worker-src 'self'`、`frame-src 'none'`（`tauri.conf.json` 与 `sandbox.rs` 的设备 CSP 分开处理）。

## 6. 宿主渲染

- 每个片区一个 `<canvas>`；`canvas.width = rect.w * dpr`，CSS 尺寸为逻辑尺寸；窗口移动/DPI 变化重建。
- 文本：`fillText` + 系统字体栈（`"Microsoft YaHei UI", sans-serif`）；主题 token 由宿主下发。
- 指针：`pointerdown/move/up/leave/wheel` 捕获，坐标换算成片区逻辑坐标后发给该 Worker。
- actions：主线程按 `region_id → (pack, action_id → cap/param/mode)` 查表校验，再调用现有 `device::run_set` / `run_action`；**包不能指定别的包**。
- 状态刷新：复用现有 `listen` 监听表，每 2 s 把相关值推给 Worker；写后回读/记忆语义沿用 `CapInfo`（`value`/`selected`/`fromInitial`）。
- `interactive = false` 时整窗 `set_ignore_cursor_events(true)`；编辑器中可临时切换。

## 7. 安全

- **不可信代码边界 = Worker + wasm 零 import**：无 DOM、无 Tauri IPC、无文件/网络；跨片区内存独立。
- 宿主只执行 manifest 声明过的 action；值仍走设备层校验/闸门（L0–L3）。
- 不把原始帧字节交给前端/包（沿用现有约束）。
- 设备包不再提供浮窗 HTML/JS；若某包仍需要富交互配置界面，继续用现有 `ui/index.html` 子 Webview（label 鉴权不变）。
- 资源：wasm 字节 ≤ 2 MiB、guest 内存 ≤ 64 MiB、单帧 100 ms；Worker 可终止。
- 防御纵深：`frame-src 'none'`；`overlay_asset` 路径校验；布局文件只从数据目录读（约束 #7）。

## 8. 平台预留（本期只实现 Windows）

### 8.1 契约

```toml
[device]
platforms = ["windows"]        # 缺省 = ["windows"]，兼容现有包
```

- 校验：`platforms` 每个值都必须有对应的 `[transport.<os>]`；至少一个；未知 OS 名报错。
- 现有包不加字段也合法（等价于只支持 Windows），**不需要改设备包**。
- 将来加 macOS/Linux：`platforms = ["windows","macos"]` + `[transport.macos]`；契约不变。

### 8.2 运行时

- 新增 `pack::current_os()`（`windows` / `linux` / `macos`）与 `pack::transport_for_os()`；`device.rs` 不再写死 `windows`。
- `pack::supported_here(pack)`：当前 OS 在 `platforms` 且对应 transport 存在。
- 加载：`listener::spawn_all` 只对 `supported_here` 的包起线程（避免在不支持的 OS 上抢设备）。
- 数据：`PackInfo` 增加 `platforms: Vec<String>`、`supported_here: bool`、`unsupported_reason: Option<String>`。
- 界面：设备列表对不支持的包置灰并提示"该设备包只支持 Windows"；点击不打开界面；托盘菜单排除这些包。
- CLI：`crosshid settings --scan` / `packs` 输出 platforms 与当前 OS 支持情况。

### 8.3 非目标

- 本期不写 macOS/Linux 适配代码，不建多平台 CI；
- 不承诺跨 OS/arch；但契约保持平台无关（包只有 wasm，没有原生库）。

## 9. 生命周期与托盘

- 主窗口关闭 = **隐藏到托盘**（新增行为；当前没有 `CloseRequested` 处理，需要补）；托盘「退出」才真正退出。
- 悬浮窗独立于主窗口：主窗口隐藏后仍显示；悬浮窗显隐由主窗口/托盘菜单控制。
- 悬浮窗懒创建（首次启用时才建）；窗口位置从 `overlay.toml` 恢复并做显示器边界钳制；多显示器/DPI 变化重算。
- 程序退出时关闭 Worker/窗口；不把悬浮窗当作"必须关闭的最后一个窗口"。

## 10. 验证矩阵

| 改动 | 验证 |
|---|---|
| 新增 CHDL 解析器/limits | 单元测试（越界/非法 op/超长/超时） |
| `platforms` + transport 选择 | `cargo test --lib`（新增用例）；现有两个包 `crosshid build` 通过（缺省 windows 不回归） |
| 设备协议无改动 | 仍跑 `verify` + `replay`（两个包）确认 schema 改动不影响解析 |
| GUI | 启动冒烟 + 截图：透明置顶、拖动、点击穿透、Worker 渲染、action 落盘/回读 |
| 代码质量 | `cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings`、`cargo build` |
| 文档 | 设备描述规范补 `platforms`/`[ui.overlay]`；架构设计补 §9 浮窗；验证记录记实测数据 |

## 11. 分阶段

- **Phase 0（PoC，throwaway，2–3 天）**：env 开关起透明置顶窗；一个 canvas + 一个 Worker + 一个最小的 Rust wasm 画矩形/文字；先记录**主窗口单独**的基线，再量 +浮窗后的内存 / idle CPU / 启动 / 透明度 / 点击穿透 / Worker 崩溃恢复，作为"是否值得走原生方案 B"的判据。PoC 代码不进产品路径。
- **Phase 1（MVP）**：`platforms` 契约 + 悬浮窗 + 片区布局 + CHDL v1 + Worker + actions + 编辑器 + 持久化 + 安全限制 + 文档。
- **Phase 2（可选）**：`RAW` 逃生口、字体/图片资源、主题包、更多 op。

## 12. 风险与开放问题

- Worker + 自定义协议 + CSP 的组合需要 PoC 实测（`wasm-unsafe-eval`、`worker-src`、wasm 字节传递）。
- 文本换行/测量：v1 宿主按 `wrap_w` 换行；复杂排版留给包（多行 TEXT）。
- action 的值语义：包算出 value，宿主按 cap 的 range/labels 校验；非法值拒绝并回传错误提示。
- Worker 重建策略、相邻片区重叠、多显示器 DPI 切换、点击穿透与交互切换的焦点行为。
- 悬浮窗常驻后的托盘/开机自启/单实例行为需一起定（本期只做"关窗到托盘"）。
- 资源：浮窗额外开销（1 个 WebView2 渲染进程 + Worker）未实测；先量基线再定阈值，不为"省资源"提前重构。

## 13. 备选评估：包自绘整个配置界面（本期不做）

- **Tauri 里嵌 Rust 自绘**：Tauri 没有"在窗口里自绘"的官方 API。`WebviewWindow` 整块是 webview；裸 `Window` 要拿 HWND 用 wgpu 画，鼠标/键盘/DPI/透明/IME 都得自己接（raw-window-handle + Win32 子类化），属于 DIY，不建议。
- **真正可行的"包自绘配置界面"**：主窗口右栏放 `<canvas>`，复用同一套 CHDL + Worker，不嵌原生、也不用 `add_child`。
- **但** 配置界面需要：文本输入/IME、滚动/长列表（键位表）、焦点/键盘、无障碍、下拉/菜单；CHDL v1 只有显示 + 指针，扩展成小型 UI 工具包成本高，包作者负担也大。现有两个设备的 HTML 配置界面已经能用。
- **结论**：Phase 1 保留 HTML 配置界面；若将来要做，单独立项（CHDL v2 + 输入/滚动/IME + 可访问性），不要和悬浮窗混在一起。

## 14. UI 框架备选记录（2026-11）

### BUI（[ppmpreetham/BUI](https://github.com/ppmpreetham/BUI)）

- **是什么**：把 Blender 的控件树/布局/输入/绘制抽成 C 库（core/kit），提供 Python/Rust/JS/C/C++/Dear ImGui 绑定；CPU 软件光栅（脏区渲染）+ GPU（D3D11 / OpenGL 3.3）；宣称比 GPUI 快约 2 倍。
- **不采用**，原因：
  1. **许可证**：仓库 GPL-3.0，README 又写 GPL-2.0-or-later，二者不一致；Blender 衍生代码强传染，闭源分发不可行。
  2. **中文不可用**：README 自述只有 Blender 自带 Inter 字体、无逐字回退、无 IME、无无障碍——中文界面和输入直接不可用。
  3. **质量风险**：2026-08 创建；PyPI 自述核心为 LLM 生成的 C 移植，无独立安全审计。
  4. **平台**：GPU 只有 D3D11 / GL 3.3，没有 Metal（macOS 仅 CPU）；Linux/macOS 未实测。
  5. **不是插件沙箱**：多语言 bindings 面向可信开发者；设备包是不可信代码，不能直接跑 BUI，也不解决"包提供 UI"的隔离问题；且 BUI 原生绘制，不能嵌进 Tauri WebView。
- **结论**：列为观察对象。若将来重写原生壳、且放弃 GPL/中文输入约束，再评估；可借鉴其"脏区渲染 / CPU 回退 / 低 idle"的设计。

## 15. 变更记录

| 日期 | 变更 |
|---|---|
| 2026-11-06 | 初稿：确认单 WebView + wasm CHDL + Worker + platforms 预留 + 配置界面保持 HTML |
| 2026-11-07 | 增加 BUI 备选评估记录（不采用） |
| 2026-11-07 | 补充 §4.4 包 SDK 形态（C 头 + Rust SDK + 薄绑定原则） |
