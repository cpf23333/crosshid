# 悬浮窗与设备包自绘片区 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 在 Tauri 主窗口之外新增一个桌面常驻、透明置顶、单 WebView 的悬浮窗；设备包用纯 wasm + CHDL 显示列表自绘片区，宿主负责渲染/文本/DPI/输入，布局在主窗口编辑并持久化。

**Architecture:** 悬浮窗只有一个 `WebviewWindow`（label `overlay`）；页面内每个片区一个 `<canvas>`，每个片区一个宿主 Worker 实例化包 wasm（零 import）；wasm 返回 display list + actions，主线程 Canvas2D 解析绘制，actions 经 Rust 按“片区→包→能力”校验后走现有写闸门。设备包声明 `[ui.overlay.*]` 与 `platforms`；现有 HTML 配置界面（子 Webview）不变。

**Tech Stack:** Rust 2021、Tauri 2.12.5 + WebView2、原生 JS/Canvas2D、Web Worker、WebAssembly（wasm32-unknown-unknown）、`toml`/`serde`、`FileLock`。不引入前端框架，不新增 JS 运行时依赖。

**Spec:** `docs/superpowers/specs/2026-11-06-overlay-widgets-design.md`

## Global Constraints

- 本期只实现 Windows x64；`platforms` 只填/默认 `["windows"]`，不写 macOS/Linux 适配代码。
- 容器零设备知识：新增代码里不得出现具体设备/厂商/VID/PID/寄存器。
- 设备包只从数据目录读（约束 #7）；不得新增任何“携带副本”的路径。
- 设备包不能构造原始字节；写操作只能走能力桥与 L0–L3 闸门。
- 设备自带 HTML 配置界面继续用独立子 Webview（不用 iframe），本期不改。
- 悬浮窗只允许 1 个 WebView；不得为包/片区新增子 Webview。
- 浮窗 wasm 必须零 import、无 HTML/JS、无 DOM/IPC 访问。
- CHDL 限制：单帧 display list ≤ 256 KiB、命令 ≤ 4096、单条文本 ≤ 512 字符、actions ≤ 32、guest 内存 ≤ 64 MiB、单帧 ≤ 100 ms。
- **AGENTS §0：未经用户明确授权，不执行 `git add/commit/tag/push`。** 每个任务以“跑验证 + 汇报”结束，不提交。
- 所有 Rust 改动必须过 `cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test --lib`。

## Review Focus

最可能伤到真实使用的五类输入/条件（每个都在对应任务里有测试或验收步骤）：

1. **恶意/损坏的 display list**（越界 offset、非法 op、超长文本、坏 UTF-8）→ 必须整帧丢弃并显示片区错误，不能 panic、不能卡死。测试：Task 6。
2. **死循环/超时 wasm** → 单个片区在 100 ms 内被终止并降级为错误占位，主界面与其它片区不受影响。测试：Task 7。
3. **不支持的平台包**（如 `platforms = ["linux"]` 在 Windows 上，或声明了但缺 transport）→ 不启动 listener、不枚举 HID、设备列表置灰并给出原因。测试：Task 3/4。
4. **布局引用了已删除的包/片区/wasm** → 显示占位、不崩溃、编辑器可删除该实例。测试：Task 8/9。
5. **DPI/多显示器变化、点击穿透切换** → 浮窗不漂移、不抢焦点、文字清晰、切换后交互恢复。验收：Task 10 手动清单。

## Prerequisites

- 安装 `wasm32-unknown-unknown` target（`rustup target add wasm32-unknown-unknown`）——属于改动本机工具链，执行前先征得用户同意。
- Node（用于 `node --test` 跑 JS 解析器测试）；用环境里的 Node 即可，不新增 npm 依赖。
- 两个现有设备包（`devices/rapoo.vt9pro`、`devices/langtu.t88`）用于回归。

## File Structure

新增/修改文件与职责：

| 文件 | 职责 |
|---|---|
| `crates/chdl/Cargo.toml`、`src/lib.rs` | guest 端 CHDL SDK（编码器 / events / 常量） |
| `crates/chdl/include/chdl.h` | C ABI 头（其它语言接入） |
| `crates/chdl/examples/demo.rs` | 最小 wasm 示例（PoC / 手工验证用） |
| `crates/chdl/tests/encode.rs` | SDK 编码测试 |
| `src/platform.rs` | 当前 OS、`platforms` 解析、transport 选择、支持判定 |
| `src/overlay_spec.rs` | `[ui.overlay.*]` 数据模型与校验 |
| `src/overlay_layout.rs` | `overlay.toml` 布局读写（FileLock） |
| `src/pack.rs` | `DeviceInfo.platforms`、`UiSpec.overlay`、`validate` 接入 |
| `src/device.rs`、`hid.rs`、`verify.rs`、`replay.rs`、`listener.rs`、`tray.rs` | 去掉写死的 `windows`，按当前 OS 选择/过滤 |
| `crates/gui/src/overlay.rs` | 浮窗窗口、片区注册表、asset/action/state 命令 |
| `crates/gui/src/sandbox.rs` | `asset_bytes()` 路径校验 |
| `crates/gui/src/lib.rs` | 命令注册、AppState、关窗到托盘 |
| `crates/gui/ui/overlay.html/.css/.js` | 浮窗宿主页面 |
| `crates/gui/ui/overlay-worker.js` | Worker 协议 / wasm 实例化 |
| `crates/gui/ui/chdl.js` | display list 解析 + Canvas2D 绘制 |
| `crates/gui/ui/chdl.test.mjs` | Node 测试（解析器 / events / 限制） |
| `crates/gui/ui/index.html`、`main.js`、`style.css` | 主窗口「悬浮窗」编辑器 |
| `crates/gui/tauri.conf.json` | CSP（wasm/worker/frame-src） |
| `docs/架构设计.md`、`设备描述规范.md`、`容器使用.md`、`验证记录.md` | 文档与实测记录 |

---

### Task 1: CHDL guest SDK + C 头

**Files:**
- Create: `crates/chdl/Cargo.toml`, `crates/chdl/src/lib.rs`, `crates/chdl/include/chdl.h`, `crates/chdl/tests/encode.rs`, `crates/chdl/examples/demo.rs`
- Modify: `Cargo.toml`（workspace members 加 `"crates/chdl"`）

**Interfaces:**
- `chdl::Builder::new(w: f32, h: f32)`；链式 `rect/circle/arc/line/text/clip_push/clip_pop`；`text(x, y, size, color, align, wrap_w, s: &str)`；`action(id: u32, value: i64)`；`finish(self) -> Vec<u8>`。
- `chdl::{MAGIC, VERSION, OP_*}`；`chdl::Align { Left, Center, Right }`。
- `chdl::encode_events(&Events) -> Vec<u8>`；`Events { now_ms: u32, w: f32, h: f32, dpr: f32, state: Vec<u8>, pointer: Vec<Pointer> }`；`Pointer { kind: u32, x: f32, y: f32, button: u32, wheel: f32 }`。
- `chdl::write_header(mem: &mut [u8], dl_ptr: u32, dl_len: u32, actions_ptr: u32, actions_len: u32)`（写 5×u32 output header）。

- [ ] **Step 1: 写失败测试 `crates/chdl/tests/encode.rs`**

```rust
#[test]
fn encodes_rect_and_text_offsets() {
    let buf = chdl::Builder::new(180.0, 96.0)
        .rect(0.0, 0.0, 180.0, 96.0, 8.0, 0x11223344)
        .text(8.0, 20.0, 14.0, 0xffffffff, chdl::Align::Left, 0.0, "DPI")
        .finish();
    assert_eq!(&buf[0..4], b"CHDL");
    assert_eq!(u16::from_le_bytes([buf[4], buf[5]]), 1);
}
```

- [ ] **Step 2: 跑测试确认失败**

Run: `cargo test -p crosshid-chdl --test encode -v`
Expected: 编译失败（crate 尚不存在）。

- [ ] **Step 3: 实现 SDK 与 `chdl.h`**

按 spec §4.2 的 op 与字段顺序编码；字符串写独立 UTF-8 区，命令里存 offset/len；header 为 `magic u32 / version u16 / flags u16 / cmd_count u32 / str_bytes u32 / cmd_offset u32 / str_offset u32`。`chdl.h` 只声明常量与 guest 导出原型，不包含实现。

- [ ] **Step 4: 跑测试确认通过**

Run: `cargo test -p crosshid-chdl --test encode -v`
Expected: PASS。再跑 `cargo test -p crosshid-chdl`、`cargo fmt --all -- --check`、`cargo clippy -p crosshid-chdl --tests -- -D warnings`。

- [ ] **Step 5: 检查点（不提交）**

汇报测试输出；等用户授权后再提交。

---

### Task 2: 行走骨架 + 资源测量门（吸收 Phase 0）

> spec 的 Phase 0 PoC 与首个纵向切片合并，避免写两遍再扔；若测量不达标，只回退本任务新增的 `overlay` 文件。

**Files:**
- Create: `crates/gui/src/overlay.rs`, `crates/gui/ui/overlay.html`, `crates/gui/ui/overlay.css`, `crates/gui/ui/overlay.js`, `crates/gui/ui/overlay-worker.js`
- Modify: `crates/gui/src/lib.rs`, `crates/gui/tauri.conf.json`, `.gitignore`

**Interfaces:**
- `pub fn toggle(app: &tauri::AppHandle, visible: bool) -> Result<(), String>`；窗口 label `"overlay"`；`CROSSHID_DEBUG_OVERLAY=1` 启动时自动显示。
- 页面：一个 `<canvas>`，Worker 从 `overlay-demo.wasm` 实例化 guest，调用 `render` 并把结果画成矩形。

- [ ] **Step 1: 构建 demo wasm**

Run: `cargo build -p crosshid-chdl --example demo --target wasm32-unknown-unknown`
把产物复制为 `crates/gui/ui/overlay-demo.wasm`（加入 `.gitignore`，仅本地验证用）。
Expected: 文件存在且 `< 100KB`。

- [ ] **Step 2: 建浮窗窗口**

在 `overlay.rs` 用 `WebviewWindowBuilder::new(app, "overlay", WebviewUrl::App("overlay.html".into()))`，设置 `transparent(true)`、`always_on_top(true)`、`decorations(false)`、`skip_taskbar(true)`、`shadow(false)`、`visible(false)`；尺寸 420×160；`CROSSHID_DEBUG_OVERLAY` 时 `show()`。同时把 `tauri.conf.json` 的 CSP 先加上 `script-src 'self' 'wasm-unsafe-eval'`（Task 10 再补 `worker-src`/`frame-src`）。

- [ ] **Step 3: 页面 + Worker 画一帧**

`overlay.js` 创建 canvas，`new Worker("overlay-worker.js")`；worker `WebAssembly.instantiate(bytes, {})` 后调用 `render(0,0)`，把 output 转成矩形画到 canvas；透明背景、无动画循环。

- [ ] **Step 4: 手工验证并记录资源**

启动：`$env:CROSSHID_DATA_DIR='D:\code\crosshid'; cargo run -p crosshid-gui`，截图确认透明/置顶/可拖动（拖动可用窗口 drag region 或临时 `data-tauri-drag-region`）。
记录到 `docs/验证记录.md` 新小节：主窗口单独、+浮窗（1 片区）的内存、空闲 CPU（60 s）、首帧/启动时间（各 3 次取中位数）。

- [ ] **Step 5: 决策门**

把 4 个数字贴给用户；若额外内存 > 150 MB 或空闲 CPU 明显或启动 +> 1 s，暂停后续任务、讨论是否继续。达标则继续。

---

### Task 3: 平台契约（engine）

**Files:**
- Create: `src/platform.rs`
- Modify: `src/pack.rs`（`DeviceInfo.platforms`、`validate`、`ScanOutcome`）、`src/lib.rs`（`pub mod platform;`）、`src/main.rs`（`settings --scan` 输出）、`crates/gui/src/lib.rs`（`PackInfo` 字段 + `packs()`）、`crates/gui/ui/main.js`（置灰提示）
- Test: `src/platform.rs` 内 `#[cfg(test)]`、`src/pack.rs` 测试

**Interfaces:**
- `pub fn current_os() -> &'static str`（`windows` / `linux` / `macos`）。
- `pub fn effective_platforms(pack: &DevicePack) -> Vec<String>`（空 = `["windows"]`）。
- `pub fn transport_for(pack: &DevicePack, os: &str) -> Result<&Transport, String>`；`pub fn transport(pack: &DevicePack) -> Result<&Transport, String>`（按当前 OS，内部调 `transport_for`）。
- `pub fn supported_here(pack: &DevicePack) -> bool`。
- `pub fn unsupported_reason(pack: &DevicePack) -> Option<String>`（如 `"只支持 Windows"`）。
- `DeviceInfo { ..., #[serde(default)] pub platforms: Vec<String> }`。
- `PackInfo { ..., platforms: Vec<String>, supported_here: bool, unsupported_reason: Option<String> }`。

- [ ] **Step 1: 写失败测试**

```rust
#[test]
fn platforms_default_to_windows() {
    let p: DevicePack = toml::from_str(PACK_MINIMAL).unwrap();
    assert_eq!(platform::effective_platforms(&p), vec!["windows"]);
}

#[test]
fn declared_platform_requires_transport() {
    let p = pack_with_platforms(&["windows", "macos"]);
    assert!(platform::transport_for(&p, "macos").is_err());
}
```

（`pack_with_platforms` 构造带 `[transport.windows]` 的最小包；测试放 `src/platform.rs`。）

- [ ] **Step 2: 跑失败**

Run: `cargo test --lib platform -v`
Expected: 编译失败（模块/函数不存在）。

- [ ] **Step 3: 实现 `platform.rs`，并把 `pack::validate` 改成逐平台校验**

`validate` 对 `effective_platforms` 每个 OS 检查 `[transport.<os>]` 的 `frame_len`/`recv_mode`/`status`；错误文案带 OS 名。原来“缺少 `[transport.windows]`”的测试保持不变（默认平台仍是 windows）。

- [ ] **Step 4: 跑测试**

Run: `cargo test --lib -v`、`cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings`
Expected: 全部 PASS。

- [ ] **Step 5: 界面与 CLI 提示**

`PackInfo` 增加 `platforms` / `supported_here` / `unsupported_reason`；`main.js` 对不支持的设备置灰并显示原因（点击不打开界面）；`crosshid settings --scan` 输出 platforms。手工验证：临时把测试包写成 `platforms = ["linux"]`，列表置灰、点击不打开界面。

- [ ] **Step 6: 检查点（不提交）**

---

### Task 4: 按 OS 选择 transport + 过滤不支持的包

**Files:**
- Modify: `src/device.rs`、`src/hid.rs`、`src/verify.rs`、`src/replay.rs`、`src/listener.rs`、`src/tray.rs`
- Test: `src/platform.rs` 内新增选择测试

**Interfaces:**
- 所有 `pack.transport.get("windows")` 改为 `platform::transport(pack)`（返回 `Result<&Transport, String>`）；`device.rs` 中 `match` 分支改为 `let Ok(t) = ... else { return Err(...) }`。
- `listener::spawn_all` 只对 `platform::supported_here(pack)` 的包起线程。
- `tray::plan_pack` 对不支持的包返回空菜单。

- [ ] **Step 1: 写失败测试**

```rust
#[test]
fn transport_follows_current_os() {
    let p: DevicePack = toml::from_str(&PACK_PLATFORMS).unwrap();
    let t = platform::transport(&p).expect("当前 OS 应有 transport");
    assert!(t.frame_len.is_some());
}

#[test]
fn listener_skips_unsupported_pack() {
    // 用 platforms = ["linux"] 的包在 windows 上断言 supported_here == false
    assert!(!platform::supported_here(&pack_with(&["linux"])));
}
```

- [ ] **Step 2: 跑失败并改调用点**

Run: `cargo test --lib platform -v`；Expected: FAIL。逐个替换 13 处 `transport.get("windows")`。

- [ ] **Step 3: 过滤验证**

临时把测试包写成 `platforms = ["linux"]`，确认：设备列表/托盘菜单不出现、不启动 listener、`verify` 对该包在当前 OS 报“不支持”而不是尝试枚举设备。

- [ ] **Step 4: 回归两个设备包**

Run:
```
cargo run -- build --src D:\code\crosshid-devices --out devices
cargo run -- verify --pack devices\rapoo.vt9pro --fixture devices\rapoo.vt9pro\fixtures\*.pcap
cargo run -- verify --pack devices\langtu.t88 --fixture devices\langtu.t88\fixtures\*.pcap
cargo run -- replay --pack devices\rapoo.vt9pro --fixture devices\rapoo.vt9pro\fixtures\*.pcap
cargo run -- replay --pack devices\langtu.t88 --fixture devices\langtu.t88\fixtures\*.pcap --var effect=6 --var level=3
```
Expected: 全部绿。

- [ ] **Step 5: 跑全量单元测试/格式/clippy**

Run: `cargo test --lib -v` 等。Expected: PASS。

- [ ] **Step 6: 检查点（不提交）**

---

### Task 5: 设备包 overlay 声明契约

**Files:**
- Create: `src/overlay_spec.rs`
- Modify: `src/pack.rs`（`UiSpec.overlay`、`validate` 调用）、`src/lib.rs`
- Test: `src/overlay_spec.rs` 内 `#[cfg(test)]`、`src/pack.rs` 测试

**Interfaces:**
- `OverlaySpec { regions: BTreeMap<String, OverlayRegion> }`。
- `OverlayRegion { name: String, wasm: String, size: Option<[u32; 2]>, actions: BTreeMap<String, OverlayAction> }`。
- `OverlayAction { cap: String, mode: String, param: Option<String> }`（`mode ∈ auto/set/action`）。
- `pub fn validate(pack: &DevicePack) -> Vec<String>`；`pack::validate` 在末尾调用它。

- [ ] **Step 1: 写失败测试**

```rust
#[test]
fn rejects_unknown_action_cap() {
    let p = pack_with_overlay(r#"
[ui.overlay.regions.dpi]
name = "DPI"
wasm = "overlay/dpi.wasm"
[ui.overlay.regions.dpi.actions.set]
cap = "nope"
"#);
    let errs = validate(&p);
    assert!(errs.iter().any(|e| e.contains("nope")), "{errs:?}");
}
```

- [ ] **Step 2: 跑失败**

Run: `cargo test --lib overlay_spec -v`；Expected: 编译失败。

- [ ] **Step 3: 实现解析与校验**

规则：region id `[a-z0-9_-]+`；`wasm` 相对路径、不含 `..`、以 `.wasm` 结尾；`size` 在 16–1024；action cap 必须存在且 kind ≠ listen；`mode` 合法；`param` 若给出必须在该能力帧参数里。

- [ ] **Step 4: 跑测试**

Run: `cargo test --lib -v` 等。Expected: PASS。

- [ ] **Step 5: 检查点（不提交）**

---

### Task 6: JS CHDL 解析 + Canvas2D 渲染

**Files:**
- Create: `crates/gui/ui/chdl.js`, `crates/gui/ui/chdl.test.mjs`

**Interfaces:**
- `chdl.parse(u8: Uint8Array, limits?) -> { commands, actions }`（非法输入 throw `ChdlError`）。
- `chdl.draw(ctx, commands, theme)`；`chdl.LIMITS`。
- `chdl.encodeEvents(...)`（Task 7 使用）。

- [ ] **Step 1: 写 Node 失败测试**

```js
import test from "node:test";
import assert from "node:assert/strict";
import { parse } from "./chdl.js";

test("rejects bad magic", () => {
  const buf = new Uint8Array(48);
  assert.throws(() => parse(buf), /magic|CHDL/i);
});
```

再加：非法 version、未知 op、offset 越界、坏 UTF-8、actions 解码、命令数超限。

- [ ] **Step 2: 跑失败**

Run: `node --test crates/gui/ui/chdl.test.mjs`
Expected: FAIL（模块不存在）。

- [ ] **Step 3: 实现解析与绘制**

严格边界检查；TEXT 的 `align`/`wrap_w` 用 `ctx.measureText` 处理；`CLIP_PUSH/POP` 映射 `ctx.save/clip/restore`；draw 不修改传入命令数组。

- [ ] **Step 4: 跑测试**

Run: `node --test crates/gui/ui/chdl.test.mjs`
Expected: PASS（所有用例）。

- [ ] **Step 5: 检查点（不提交）**

---

### Task 7: Worker 协议 + wasm 实例化 + 超时

**Files:**
- Modify: `crates/gui/ui/overlay-worker.js`, `crates/gui/ui/overlay.js`
- Modify: `crates/gui/ui/chdl.test.mjs`（events 编解码测试）
- Create: `crates/chdl/examples/hang.rs`（死循环示例，验证 terminate）

**Interfaces:**
- Worker 消息：`init {wasm, w, h, dpr, theme}` / `state {bytes}` / `pointer {kind,x,y,button,wheel}` / `tick {now_ms}` / `frame {dl, actions}` / `error {message}`。
- 主线程每帧 100 ms 超时；`terminate()` + 重建一次；之后显示错误占位。

- [ ] **Step 1: 写 events 编解码失败测试**

```js
import test from "node:test";
import assert from "node:assert/strict";
import * as chdl from "./chdl.js";

test("events round-trip", () => {
  const buf = chdl.encodeEvents({ now_ms: 1, w: 180, h: 96, dpr: 2, state: new Uint8Array([1]), pointer: [] });
  assert.equal(buf[0], 1);
});
```

- [ ] **Step 2: 实现 Worker 协议**

`WebAssembly.instantiate(bytes, {})`；把 events 写进 guest `alloc` 出来的内存；调用 `render`；读 5×u32 header；`postMessage` transfer 输出。

- [ ] **Step 3: 超时与重建**

主线程对每个 `render` 请求起 100 ms 定时器；超时 `terminate()`，重建 Worker 一次；死循环示例必须被终止且主线程不卡。

- [ ] **Step 4: 手工验证**

用 `hang.wasm` 跑一次，确认 UI 无冻结、错误占位出现；再用 demo wasm 确认正常帧。

- [ ] **Step 5: 检查点（不提交）**

---

### Task 8: 浮窗运行时命令（catalog/asset/action/state）

**Files:**
- Modify: `crates/gui/src/overlay.rs`、`crates/gui/src/lib.rs`、`crates/gui/src/sandbox.rs`
- Test: `crates/gui/src/sandbox.rs` 内测试、`overlay.rs` 内测试

**Interfaces:**
- 命令：`overlay_catalog()` / `overlay_get()` / `overlay_toggle(visible)` / `overlay_set_interactive(bool)` / `overlay_asset(pack, path) -> tauri::ipc::Response` / `overlay_state()` / `overlay_action(region_id, action_id, value)`（`overlay_save` 在 Task 9 实现；本任务 `overlay_get` 返回默认布局）。
- `sandbox::asset_bytes(packs, pack_id, rel) -> Result<Vec<u8>, String>`（canonicalize 在 `ui/` 下，≤ 2 MiB）。
- `overlay::resolve_action(region, action_id) -> Option<ActionPlan>`；`ActionPlan { mode, cap, param }`。

- [ ] **Step 1: 写失败测试（路径与 action 映射）**

```rust
#[test]
fn rejects_traversal() {
    let packs = vec![("test.pack".into(), tmp_pack_dir())];
    assert!(sandbox::asset_bytes(&packs, "test.pack", "../device.toml").is_err());
}

#[test]
fn auto_mode_prefers_action_when_param_present() {
    let plan = resolve_action(&region_with_param("level"), "set").unwrap();
    assert_eq!(plan.mode, "action");
    assert_eq!(plan.param.as_deref(), Some("level"));
}
```

- [ ] **Step 2: 实现命令与注册**

`overlay_catalog` 只列出 `supported_here` 且声明了 overlay 的包；`overlay_action` 先查片区→包映射，再按 mode 调 `device::run_set` 或 `device::run_action`；`device-*` 调用一律拒绝。
- 生命周期：主窗口 `CloseRequested` → `prevent_close()` + `hide()` 到托盘；托盘「退出」才 `exit`；浮窗窗口不参与“最后一个窗口退出”的判断。

- [ ] **Step 3: 页面接入**

`overlay.js` 用 `invoke("overlay_catalog")` 生成 canvas，用 `overlay_asset` 取 wasm，`overlay_state` 取能力值，Worker 渲染；actions 回调 `overlay_action`。

- [ ] **Step 4: 跑测试 + 手工验证**

Run: `cargo test -p crosshid-gui -v`（新测试）、`cargo test --lib -v`。
手工：准备 `devices/overlay.demo/`（`devices/` 已 gitignore）：`device.toml` 加 `[ui.overlay.regions.demo]`（`wasm = "overlay/demo.wasm"`），把 `overlay-demo.wasm` 放 `ui/overlay/demo.wasm`；确认渲染、DPI 切换、`overlay_action` 能改设备值（真机或 dry-run）。

- [ ] **Step 5: 检查点（不提交）**

---

### Task 9: 布局持久化 + 主窗口编辑器

**Files:**
- Create: `src/overlay_layout.rs`
- Modify: `crates/gui/src/overlay.rs`、`crates/gui/ui/index.html`、`crates/gui/ui/main.js`、`crates/gui/ui/style.css`
- Test: `src/overlay_layout.rs` 内 `#[cfg(test)]`

**Interfaces:**
- `OverlayLayout { version, window: WindowCfg, regions: Vec<RegionInstance> }`（实现 `Default`）；`WindowCfg { x,y,w,h,topmost,interactive,opacity }`；`RegionInstance { id, pack, region, rect: [f64;4] }`。
- `load_from(path) -> Result<OverlayLayout, String>`（缺失返回 default）；`save_to(path, &layout)`（FileLock + 临时文件 rename）；`validate(&layout, catalog) -> Vec<String>`。
- 本任务新增命令 `overlay_save(layout)`；`overlay_get` 改为返回持久化结果。

- [ ] **Step 1: 写失败测试**

```rust
#[test]
fn round_trips_layout() {
    let dir = temp_dir();
    let path = dir.join("overlay.toml");
    let layout = OverlayLayout::default();
    save_to(&path, &layout).unwrap();
    assert_eq!(load_from(&path).unwrap().version, layout.version);
}
```

再加：缺失文件返回默认、未知片区拒绝、rect 超界拒绝、FileLock 下并发写不损坏。

- [ ] **Step 2: 跑失败并实现**

`save_to` 用 `FileLock::acquire(&path, 500ms)`；写临时文件后 rename；`load_from` 校验版本。

- [ ] **Step 3: 主窗口编辑器**

`index.html` 加「悬浮窗」页签；`main.js` 调 `overlay_catalog` 列片区、pointer 事件拖拽/缩放、删除、保存（`overlay_save`）；编辑时浮窗实时刷新；不支持的包不显示。

- [ ] **Step 4: 跑测试 + 手工验证**

Run: `cargo test --lib overlay_layout -v`；`cargo build`。
手工：拖 2 个片区、保存、重启后恢复；删包后显示占位。

- [ ] **Step 5: 检查点（不提交）**

---

### Task 10: 安全加固 + 文档 + 全量验证

**Files:**
- Modify: `crates/gui/ui/chdl.js`（limits）、`overlay.js`、`overlay-worker.js`、`crates/gui/tauri.conf.json`、`crates/gui/src/overlay.rs`
- Modify: `docs/架构设计.md`、`docs/设备描述规范.md`、`docs/容器使用.md`、`docs/验证记录.md`

- [ ] **Step 1: CSP 与限制收口**

`tauri.conf.json` 的 CSP 改为 `default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; frame-src 'none'`；在 `chdl.js` 落实 256 KiB/4096/512/32 限制；wasm 文件 > 2 MiB 拒绝。

- [ ] **Step 2: 文档**

- `docs/设备描述规范.md`：新增 `[device].platforms` 与 `[ui.overlay.*]` 小节、示例、校验规则；
- `docs/架构设计.md` §9：悬浮窗层、单 WebView、CHDL、Worker、安全边界；
- `docs/容器使用.md`：如何启停浮窗、编辑布局、日志；
- `docs/验证记录.md`：Task 2 资源数字、透明/DPI/点击穿透实测结论。

- [ ] **Step 3: 跑完整验证矩阵**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo build
cargo test --lib
cargo test -p crosshid-chdl
cargo test -p crosshid-gui
node --test crates/gui/ui/chdl.test.mjs
crosshid build --src D:\code\crosshid-devices --out devices
crosshid verify --pack devices\rapoo.vt9pro --fixture devices\rapoo.vt9pro\fixtures\*.pcap
crosshid verify --pack devices\langtu.t88 --fixture devices\langtu.t88\fixtures\*.pcap
crosshid replay --pack devices\rapoo.vt9pro --fixture devices\rapoo.vt9pro\fixtures\*.pcap
crosshid replay --pack devices\langtu.t88 --fixture devices\langtu.t88\fixtures\*.pcap --var effect=6 --var level=3
```

- [ ] **Step 4: GUI 手工清单 + 截图**

逐项截图/记录：透明置顶、拖动、点击穿透切换、2 片区与 8 片区、DPI 125%/150%/多显示器、死循环 wasm 降级、删包占位、不支持平台包置灰、关主窗到托盘、托盘退出。

- [ ] **Step 5: 汇报，不提交**

把结果和遗留风险汇报给用户；**等授权后再 `git add/commit`**（AGENTS §0）。

---

## Execution Notes

- 每个任务结束跑一次 `cargo fmt --all -- --check` 和 `cargo clippy --all-targets -- -D warnings`；GUI 任务额外跑启动冒烟。
- 任务 2 的资源数字是后续所有工作的前提；不达标先停下来讨论，不要继续堆 UI。
- 任何设备包改动（含测试包）都要跑 `verify` + `replay`（AGENTS 约束 #5）。
- 阶段 2（RAW 逃生口、字体/图片、包自绘配置界面）不在本计划内。
