# AGENTS.md

给在本仓库工作的 AI/人类协作者的速查。**先看 §0（授权），再看「硬性约束」。**

## 0. 需要用户明确授权才能做的事（最高优先级）

**这是流程约束，优先级高于下面任何技术规则。** 下面这些操作，执行前必须先问，
拿到用户明确的"可以 / 去做"才执行；用户没回答、或回答模糊，一律视为不同意。

| 操作 | 包括 |
|---|---|
| **git 提交** | `commit`、`tag`、`--amend`、`--no-verify` |
| **git 推送** | `push`，任何形式（分支、tag、force） |
| **改写历史** | `reset`、`revert`、`rebase`、`merge`、`cherry-pick`、`filter-branch` |
| **改动本机环境** | 运行 `*-setup.exe` / `uninstall.exe`、装软件、写注册表、加开机项、改服务 |
| **动仓库外的文件** | 用户给的原始文档（如 Downloads 里的 `.docx`）、其它项目目录 |

理由（写下来，避免下次又"顺手"）：

> 用户要**先看到功能，再决定留不留**。提交本身不改变代码，但它把"待评审的改动"
> 变成了"历史的一部分"；万一评审后要改，历史就脏了，得反复 amend 或补提交。
> 机器环境同理——静默装一个版本，等于替用户做了"接受这次改动"的决定。

正确顺序：

1. 改代码 → 跑测试 / 真机验证 → **汇报结果和证据**
2. 用户验收
3. 拿到授权后再 `git add` + `commit`（提交信息里写清验证结果）
4. `push` **单独再问一次**（提交通过 ≠ 推送通过）

**不需要授权**的：读代码、`git status` / `git diff` / `git log` / `git show`、
构建、跑测试、跑设备验证、改工作区源码（那本来就是任务）。

拿不准某个操作算不算"改历史 / 改环境"时，**先问**，不要先做了再解释。

## 这是什么

跨品牌鼠标键盘配置工具。核心设计：**容器不含任何设备知识**，设备支持全部由
另一个仓库的 `device.toml` 声明；所有协议行为必须能在抓包上验证。

| 仓库 | 位置 | 内容 |
|---|---|---|
| **容器**（本仓库） | `D:/code/crosshid` | Rust 引擎、NSH GUI（`nsh-gui/`）、CLI、文档 |
| **设备库** | `D:/code/crosshid-devices` | 每个设备的 `device.toml` + `ui/` + `fixtures/` |

本仓库的 `devices/` 是设备库的**构建产物**（已 gitignore），不是源码。

## 硬性约束（违反即为 bug）

1. **容器零设备知识。** 容器代码里出现设备型号、厂商名、VID/PID、报告 ID、
   寄存器地址、字段偏移 —— 都是抽象泄漏。注释里举例可以，**逻辑里不行**。
   自查：`grep -ri "rapoo\|langtu\|雷柏\|狼途\|0x0888" src/ crates/`
   命中必须全是注释。

2. **设备包不能构造原始字节。** 帧只能由 `[wire.*]` token / `[frames.*]` 声明，
   校验和只能按算法名声明。写入必须经 `guard.rs` 的 L0–L3。

3. **设备自带界面必须是独立 Webview，不能用 iframe。** Tauri 的权限按窗口授，
   init script 会注入子 frame，iframe 里的不可信代码能拿到 IPC。

4. **设备界面只能调能力级桥**（`dev_caps` / `dev_listen` / `dev_get` / `dev_set` /
   `dev_action`），目标设备由窗口 label 绑定，调用方无法指定。

5. **改设备包必须跑 verify + replay。** 只跑其中一个不够：verify 验证"帧写得对不对"，
   replay 验证"流程对不对"。

6. **只写设备的"当前状态"必须走状态槽，不要按参数名自己记。** 设备读不到状态时，
   一个字节的默认值就会把另一个参数覆盖掉（T88 调亮度把灯效改成"单点亮"就是这么来的）。
   声明方式：帧上 `memorize = "<槽>"`（关闭帧再加 `off = true`），
   单参数能力加 `fallback_frame`，开灯这类"恢复上次状态"的能力用 `restore = "<槽>"`。
   规则见 `docs/设备描述规范.md` §3.9.2，实现见 `src/device.rs::pick_frame`。
   关/开状态单独存 `<pack>:mem:<slot>:off`，界面通过 `dev_caps` 的
   `value`/`selected`/`fromInitial` 回显，**不要把原始帧字节给前端**。
   没有记忆时的"初始状态"写在设备包 `[initial.<slot>]`（帧 + 参数），
   容器只回显和兜底，**不自动写设备**；重置只能由用户显式触发（`crosshid-cli reset`）。
   **设备必须如实声明 `[device] readable`**：只写设备不得声明 read/read_write 能力
   （`verify` 会拦），界面文案要按它生成（`dev_info`），不能写死"设备只写"。

7. **设备包只从数据目录读，不要新增任何"携带副本"的路径。** 数据目录默认
   `%APPDATA%\crosshid`，可用 `CROSSHID_DATA_DIR` / `settings.toml` 改（见
   `src/settings.rs`）。**禁止**再把设备包拷进 `nsh-gui` 发布资源、安装目录、
   `target/` 或"exe 同级 devices/"——副本一多，就一定会出现"改了 device.toml
   界面没变，因为读到的是另一份"。要看当前生效路径：`crosshid-cli settings`。

## 常用命令

```bash
# 编译
cargo build                     # CLI（控制台程序）+ 引擎库
pwsh nsh-gui/tools/build-installer.ps1  # 默认 GUI：NSH 版（与主库合并 Cargo workspace；产物 nsh-gui/dist）

# 同步设备库 → <数据目录>/devices（开发用，含抓包夹具）
# 开发模式下数据目录 = 仓库根，所以落在 ./devices
pwsh tools/sync-devices.ps1

# 开发时跑 GUI：必须让它看到同一个数据目录
#   $env:CROSSHID_DATA_DIR = 'D:\code\crosshid'
# 数据目录：查看 / 校验 / 修改（设备包、状态、备份都在它下面）
crosshid-cli settings
crosshid-cli settings --scan [目录]
crosshid-cli settings --data-dir <路径>
# 多设备包目录（工作区）
crosshid-cli settings --add-devices-dir <根> / --remove-devices-dir <根>
# 把设备包声明的初始状态发给设备（显式操作，不会自动执行）
crosshid-cli reset --pack devices/langtu.t88 --slot light
# 回滚（先不加 --yes 预览）与设备包一致性校验
crosshid-cli restore --pack devices/rapoo.vt9pro --cap dpi_gear
crosshid-cli lock --check --devices devices
# 三模：按传输过滤 / 看设备当前以什么传输连着
crosshid-cli hidscan --bus bluetooth
# 表格型能力（按键映射等）
crosshid-cli table --pack devices/xxx --cap keymap
crosshid-cli table --pack devices/xxx --cap keymap --row 2 --set action=16 --yes

# 全量离线回归（不需要硬件）
crosshid-cli verify --pack devices/rapoo.vt9pro --fixture devices/rapoo.vt9pro/fixtures/*.pcap
crosshid-cli verify --pack devices/langtu.t88  --fixture devices/langtu.t88/fixtures/*.pcap
crosshid-cli replay --pack devices/rapoo.vt9pro --fixture devices/rapoo.vt9pro/fixtures/*.pcap
crosshid-cli replay --pack devices/langtu.t88  --fixture devices/langtu.t88/fixtures/*.pcap --var effect=6 --var level=3
crosshid-cli guard-selftest

# 真机
crosshid-cli read   --pack devices/rapoo.vt9pro --cap dpi_gear
crosshid-cli action --pack devices/langtu.t88  --cap light_effect --var effect=7

# 打包（Windows NSIS；根目录脚本委托给 nsh-gui/tools/build-installer.ps1）
pwsh tools/build-installer.ps1
```

> `crosshid-cli.exe` 是**控制台**程序；当前 GUI 程序的 Cargo 目标是 `CrossHid`（`cargo build -p crosshid-nsh --bin CrossHid`，产物 `target/debug/CrossHid.exe`），安装/分发目录里同名 `CrossHid.exe`（双击入口）。CLI 目标名带 `-cli` 后缀，避免在 Windows 大小写不敏感文件系统上与 GUI 的 `CrossHid.exe` 冲突。
> 合并后的 workspace 默认只构建 CLI；GUI 用 `cargo test -p crosshid-nsh --bin CrossHid` / `cargo clippy -p crosshid-nsh --all-targets -- -D warnings`。
> 不要把 CLI 编成 GUI 子系统——PowerShell 不会等待 GUI 程序，输出和退出码全丢。

## 验证矩阵：改了什么，必须跑什么

| 改动 | 必须验证 |
|---|---|
| 设备包（`device.toml` / `ui/`） | `verify` + `replay` + 真机 `read`/`action` |
| 引擎（`src/wire.rs` `flow.rs` `checksum.rs`） | 两个设备的 `verify` + `replay` 全绿 |
| 传输层（`src/hid.rs` `transport.rs`） | 真机读写（离线测试**测不到**传输问题） |
| 写闸门（`src/guard.rs`） | `guard-selftest` 9/9 + 真机写入 |
| 状态槽 / 记忆逻辑（`device.rs` `state.rs`） | `cargo test --lib`（27 个用例）+ 真机每一步对照 `state.toml` |
| 代码质量 | `cargo clippy --all-targets -- -D warnings`（当前零 warning）|
| 数据目录 / 打包（`settings.rs` `nsh-gui/tools/*.ps1`） | `crosshid-cli settings` 三个路径正确 + 构建后 `nsh-gui/dist/` 里**不应出现** `devices/` |
| GUI（`nsh-gui/`） | 启动冒烟 + 设备界面嵌入 + 截图确认（`PrintWindow`） |
| 打包配置 | 重新构建安装包并**实际安装**验证目录结构 |

**传输层 bug 只有真机能暴露。** 历史上轮询节奏、接口选择、前缀剥离三个 bug
在 verify/replay 全绿时依然存在。

**replay 的 `--var` 必须用抓包里真实出现过的值**：帧参数一旦参数化，任何组合都会
被拿去和抓包逐字节比对。T88 现在是 `--var effect=6 --var level=3`（抓包里
`static_white` 只有 level=3）；用 `level=5` 会失败，这不是 bug。

## 已知陷阱（都踩过）

| 现象 | 原因 |
|---|---|
| 只解析出几十条 pcap 记录 | 遇到 `incl<28` 的短记录 `break` 了，应 `continue` |
| 设备一直回"处理中" | 轮询太密，设备需要 ~10ms；要按 timeout 分摊并 sleep |
| 提示"设备无应答" | T88 低功耗时**只回心跳**；发送失败后先发心跳唤醒再重试 |
| `current webview is not a WebviewWindow` | 子 Webview 的命令参数类型是 `tauri::Webview` |
| 创建 Webview 卡死 | 同步命令跑在主线程，`add_child` 要回主线程 → 必须 `async` |
| `Window labels must only include...` | label 不允许 `.`；设备包 id 是 `vendor.model`，用序号 + 映射表 |
| 状态文件写不生效 | 多实例并发读改写；`state.toml` 无锁 |
| `cargo build` 报资源路径不存在 | `crates/gui/resources/` 被 gitignore，需保留 `.gitkeep` 占位 |
| PowerShell 跑命令没输出 | 二进制被编成 GUI 子系统 |
| `git add` 报 `'app/' does not have a commit` | 子目录里有嵌套 `.git` |
| 调亮度把灯效改了 / 一调就变"单点亮" | 同帧另一参数被默认值覆盖；该帧没声明 `memorize`，或能力没声明 `fallback_frame` |
| 改了 `device.toml` 但界面没变 | 程序用的是**另一个数据目录**（`CROSSHID_DATA_DIR` / `settings.toml` / 旧副本）。先跑 `crosshid-cli settings` 看生效路径 |
| 安装版提示"没有找到设备包" | 安装包不带设备包；把包构建到 `<数据目录>\devices`（`sync-devices.ps1 -DataDir`） |

## 关键不变量：USBPcap 与设备协议

- **USBPcap 包头 27 字节**（`packed`），**控制传输 28 字节**（多 1 字节 `stage`）。
  永远读记录开头的 `headerLen`，不要硬编码。
- 抓包里有 `incl=27` 的短记录，跳过而不是中断。
- T88 灯光帧的 `byte3` 是**灯效编号**（驱动列表顺序，1–20），不是寄存器号。

## 加新设备/新能力

见 `docs/架构设计.md` §6 与 `docs/设备描述规范.md`。要点：

1. 抓包（`tools/capture_raw.ps1`，需管理员 + USBPcap）
2. `crosshid-cli pcap --file <抓包>` 看清厂商驱动发了什么（**不需要设备包**）
3. 在设备库仓库写 `device.toml`，放进 `fixtures/`
4. `verify` → `replay` → 真机 `read`/`action`
5. 需要自定义界面再写 `ui/`（跑在沙箱子 Webview）

## 文档地图

| 文档 | 什么时候看 |
|---|---|
| `docs/架构设计.md` | 改代码前：分层、决策、边界、已知缺口 |
| `docs/设备描述规范.md` | 写/改设备包：每个字段的含义与用法 |
| `docs/验证记录.md` | 当前有效结论、干净环境验收结果与未决风险 |
| `docs/archive/验证记录-2026-12.md` | 早期原始实测流水、协议解析与历史踩坑（含已过时结论） |
| `docs/容器使用.md` | 构建、运行、打包、界面与沙箱 |
| `docs/技术方案.md` | 可行性论证（历史文档，架构部分已被取代）|

## 代码风格与本地 hook

* 格式基线：仓库根 `rustfmt.toml`（`max_width = 100`，默认风格）；
  `cargo fmt --all -- --check` 必须通过。
* 本地 hook（`.githooks/`，启用：`git config core.hooksPath .githooks`）：
  * `pre-commit`：`cargo fmt --all -- --check`（只检查，**绝不自动改写文件**）
  * `pre-push`：`cargo clippy --all-targets -- -D warnings`
* **hook 失败要修，禁止 `--no-verify` 绕过**（这条和 §0 的授权规则一致：
  `--no-verify` 属于需要授权的 git 操作）。

## 提交前检查

- [ ] `cargo fmt --all -- --check` 通过
- [ ] `cargo clippy --all-targets -- -D warnings` 通过（零 warning 基线）
- [ ] `cargo build` 通过（无新 warning 更佳）
- [ ] 按验证矩阵跑完对应回归，并在提交信息里写结果
- [ ] 没有把 `devices/`、`target/`、`out/`、生成资源提交进去
- [ ] 新增的当前结论/验收写进 `docs/验证记录.md`（保持精简）；详细调试流水、已推翻假设放 `docs/archive/验证记录-2026-12.md`，不要把临时 PID/“未提交”状态堆进主记录
- [ ] 改了架构或约定，同步更新 `docs/架构设计.md` / 规范
