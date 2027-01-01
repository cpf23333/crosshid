# crosshid

跨品牌鼠标/键盘统一配置工具：**一个容器 + N 个设备描述文件**。

目标不是"一款软件支持所有品牌"（做不到），而是「**一个框架 + N 个设备描述文件**」：
核心统一，设备支持逐步积累，像 OpenRGB / libratbag 那样长起来。

> **当前状态：Windows 端到端打通。** 雷柏 VT9 PRO V2、狼途 T88 两个品牌的私有 HID
> 通道均已在纯用户态读通、写通（不装官方驱动、不用内核驱动、不反编译）。默认桌面入口
> 已切换到 **NSH 版 `CrossHid.exe`**（源码在 [nsh-gui](./nsh-gui/README.md)）；旧的
> Tauri 版源码已移除（可在历史提交中回溯）。当前还包含原生 Windows 任务栏电量条：
> 支持上/下/左/右四方向任务栏、全局设备别名、能力标签、低电量/满电提醒、静默补发与
> 本地历史续航预计。设备支持由独立仓库的描述文件声明，**容器里不含任何设备知识**。
>
> 贡献/二次开发前请先读 [AGENTS.md](./AGENTS.md)（**授权规则** + 硬性约束 + 验证矩阵 + 已知陷阱）。

---

## 设备库（独立仓库）

设备支持（`device.toml`、设备界面、抓包夹具）不在本仓库内，而在独立设备库
[cpf23333/crosshid-devices](https://github.com/cpf23333/crosshid-devices)。
本仓库只包含通用容器/引擎和 GUI；**安装包也不携带设备包**。

### 普通用户：不需要 Git / 命令行 / Rust

1. 运行 `CrossHid-NSH-Setup-x.y.z.exe` 安装并启动。
2. 首次启动若还没有设备包，点击 **安装 / 更新官方设备包**：
   应用会从 [设备库 GitHub Releases](https://github.com/cpf23333/crosshid-devices/releases)
   下载官方目录 `packs-index.json` 和运行时 `crosshid-devices-runtime.zip`，
   校验 SHA256 后只安装到 `<数据目录>\devices\`，然后在同一进程内重新加载设备包（无需重启）。
3. 离线或想安装别人分享的包：在设置页 **设备包 → 导入 ZIP…**，
   选择运行时 ZIP 后，应用会**先解析并校验 ZIP、显示包信息与信任确认**；确认信任范围（仅此版本/开发模式）后才安装到 `<数据目录>\devices\`（替换前备份旧包）并**热重载设备包，进程不重启**。取消导入不会安装也不会重载，staging 会被清理。

设备包只从数据目录读取；安装目录、resources 和 target 中都不会出现第二份副本。
官方源当前只托管在 GitHub Releases。

### 开发者：从源码构建设备包

开发时把设备库 clone 到本仓库的同级目录 `..\crosshid-devices`（或设置 `CROSSHID_DEVICES_REPO`）：

```powershell
git clone https://github.com/cpf23333/crosshid-devices.git ..\crosshid-devices
pwsh tools\sync-devices.ps1 -DataDir "$env:APPDATA\crosshid"
```

`tools\sync-devices.ps1` 会把设备库编译到 `<数据目录>\devices`；运行 GUI 时也要使用同一个数据目录
（默认 `%APPDATA%\crosshid`）。当前雷柏设备包在本机实测为 **VT9 PRO V2**（当前通过接收器 `24AE:14A9` 接入）；
社区资料也把 `24AE:14A9` 指向 VT9 PRO V2，但不是厂商官方排他保证。VT9 PRO 一代和其他变体尚未验证，
不能直接套用 V2 设备包；欢迎拥有对应硬件的社区贡献者在设备库仓库提供抓包和独立变体包（容器不预置型号，也不盲加 PID）。

---

## 快速开始

需要 Rust 工具链（`cargo`）。**不需要 Python，也不需要官方驱动。**

> 第一次 clone 后跑一次（启用本地 git hook：提交查格式、推送查 clippy）：
> `git config core.hooksPath .githooks`

```powershell
# 0. 设备包和数据都放"数据目录"里；开发模式下直接用仓库根（设备包落在 .\devices）
$env:CROSSHID_DATA_DIR = $PWD

# 1. 把设备库仓库编译成 <数据目录>\devices（开发用，含抓包夹具）
pwsh tools\sync-devices.ps1

# 2. 扫描所有 HID 设备，找出厂商自定义通道
cargo run -- hidscan

# 3. 只读探测（完全不写设备）
cargo run -- read --pack devices\rapoo.vt9pro --cap dpi_gear

# 4. 发命令（会写设备；先看清楚要写什么）
cargo run -- action --pack devices\langtu.t88 --cap light_off

# 5. 当前默认桌面入口：NSH 版（构建脚本 → 便携 zip + NSIS 安装包；也可直接装 nsh-gui\dist 里的安装包）
pwsh nsh-gui\tools\build-installer.ps1
```

> 安装版没有"程序目录里的设备包"：设备包、`state.toml`、备份都在数据目录
> （默认 `%APPDATA%\crosshid`）。看当前生效路径：`crosshid-cli settings`。

离线回归（不需要硬件，改代码后必跑）：

```powershell
cargo run -- verify --pack devices\rapoo.vt9pro --fixture devices\rapoo.vt9pro\fixtures\*.pcap
cargo run -- replay --pack devices\rapoo.vt9pro --fixture devices\rapoo.vt9pro\fixtures\*.pcap
cargo run -- guard-selftest
```

---

## 目录结构

```
crosshid/                     ★ 容器仓库（Rust workspace，仓库根即主 crate）
├── src/                      引擎 + CLI（crosshid-cli.exe，控制台程序）
│   ├── capture.rs            USBPcap 解析、命令/应答成组配对
│   ├── pcap.rs               原始抓包转储（头部长度自适应：27 / 28 字节）
│   ├── wire.rs               token 展开（模式 / 真实帧）+ 校验和
│   ├── flow.rs               谓词 / exchange 轮询 / 字段提取
│   ├── transport.rs          传输抽象 + 抓包回放实现
│   ├── hid.rs                真机 HID 传输（Feature / 中断两种调用方式）
│   ├── device.rs             read / set / action / 推送监听
│   ├── guard.rs              写闸门 L0–L3 + 自检
│   ├── verify.rs             静态校验
│   ├── replay.rs             执行引擎 + 回放
│   ├── pack.rs               device.toml 模型与校验
│   ├── build.rs              设备库 → devices/ 构建
│   ├── tray.rs               托盘菜单规划（纯逻辑，可单测）
│   ├── settings.rs           数据目录解析（settings.toml）
│   ├── state.rs              参数记忆 + 状态槽（<数据目录>/state.toml）
│   └── checksum.rs           内置校验和算法
├── nsh-gui/                  ★ 当前默认桌面入口：NSH 版（CrossHid.exe）
│   ├── src/main.rs           NSH host：设备桥、托盘、设置、安装资源
│   ├── ui/                   TSX 主窗口（原版风格 header/sidebar/footer）
│   └── tools/                NSH 构建/NSIS 安装脚本
├── devices/                  ⚠ 设备包（= 数据目录/devices，gitignore）
│                             源码在独立仓库 [crosshid-devices](https://github.com/cpf23333/crosshid-devices)，
│                             用 tools/sync-devices.ps1 生成
├── docs/
│   ├── 架构设计.md           ★ 已落地的架构：分层、职责、决策、边界、已知缺口
│   ├── 设备描述规范.md       device.toml 怎么写（v0.2：协议完全数据化）
│   ├── 容器使用.md           构建、运行、打包、界面与沙箱
│   ├── 技术方案.md           可行性论证（实现前文档，架构部分已被取代）
│   ├── 验证记录.md           当前有效结论、交付验收与未决风险
│   └── archive/验证记录-2026-12.md  历史实测流水与协议解析原始记录
├── tools/                    逆向工作台 + 构建脚本（无 Python）
│   ├── capture_usb.ps1       一键 USB 抓包（需管理员，USBPcap）
│   ├── capture_raw.ps1       简化抓包：指定 hub / 时长 / 输出
│   ├── sync-devices.ps1      设备库 → devices/（含夹具）
│   └── build-installer.ps1   默认入口：委托给 nsh-gui/tools/build-installer.ps1（NSH）
└── out/                      抓包、备份、临时产物
```

> **Python 工具已在 v0.3 删除。** 它们完成了历史使命——验证"纯用户态配置
> 这些设备"这条路走得通；之后协议知识与安全逻辑全部迁进了 Rust 容器和设备包。
> 抓包分析现在是 `crosshid-cli pcap`，不再依赖 Python。
> 详见 [tools/README.md](./tools/README.md)。

---

## 容器当前能力

```bash
cargo build --release                   # CLI：单文件，无运行时依赖
pwsh nsh-gui\tools\build-installer.ps1  # 默认产品入口：NSH 版（与主库同一 Cargo workspace，产物在 nsh-gui\dist）
```

`crosshid-cli.exe` 是**控制台**程序（脚本/终端用）；当前产品入口是 NSH 版的
`CrossHid.exe`（安装目录 `%LOCALAPPDATA%\Programs\CrossHid NSH`，开始菜单「CrossHid NSH」）。
开发构建的 Cargo 目标是 `CrossHid.exe`（`cargo build -p crosshid-nsh --bin CrossHid`，位于根 `target\debug\`）；安装/发布目录同名 `CrossHid.exe`。CLI 目标是 `crosshid-cli.exe`，通过 `-cli` 后缀避免与 GUI 在 Windows 上大小写冲突。
混用 GUI 程序和 CLI 会导致 PowerShell
既拿不到输出也拿不到退出码——原因见 [架构设计 §5.4](./docs/架构设计.md)。

| 子命令 | 作用 |
|---|---|
| `hidscan` | 枚举 HID 设备 |
| `read` | 真机读取（HID 传输层） |
| `set` | 真机写入（过 L0–L3 闸门，带备份/回读/回滚） |
| `action` | 固定帧动作（键盘开灯/关灯/亮度） |
| `tray` | 从 CLI 起托盘（产品形态见 `CrossHid.exe`） |
| `menu` | 只打印托盘菜单会是什么（纯离线、可单测） |
| `verify` | 静态校验（离线，不需要硬件） |
| `replay` | 执行引擎 + 抓包回放（离线） |
| `guard-selftest` | 写闸门回归测试 |
| `pcap` | 解析 USBPcap 抓包（**不需要设备包**，逆向第一步） |
| `build` | 设备库源码 → `devices/`（含 schema 校验） |
| `promote-icon` | 把托盘图标从 Win11 折叠区固定到任务栏 |
| `algos` | 列出内置校验和算法 |

**真机实测（本文档写作时的实际输出）：**

```
$ crosshid-cli read --pack devices/rapoo.vt9pro --cap dpi_gear
✓ dpi_gear  发送 06 a5 a4 18 88 08 ...  应答 01 00 00 00 90 01 20 03 ...
    值 dpi_gear = 3

$ crosshid-cli set --pack devices/rapoo.vt9pro --cap dpi_gear --value 1 --yes
    当前 dpi_gear = 3
    L3 差异校验通过：只改动 byte[16]
    写应答 01 00 00 00 ...
    回读 dpi_gear = 1
✓ 写入成功

$ crosshid-cli action --pack devices/langtu.t88 --cap light_off
✓ light_off 执行成功
```

**离线回归（不需要硬件）：** verify ×2、replay ×2、guard-selftest 全绿。

---

## 托盘工具（产品形态）

当前产品入口是 **NSH 版 `CrossHid.exe`**（源码/构建/安装见 [nsh-gui](./nsh-gui/README.md)）；
旧的 Tauri `crosshid-gui.exe` 源码已从仓库移除。

- **主窗口**：原版风格 header + 左侧设备列表 + 右侧设备面板 + 底部状态栏；设备 HTML 用设备包自己的 `ui/`。
- **任务栏电量条（Windows）**：
  - 原生 Win32 分层窗口挂靠任务栏，支持主任务栏 `Shell_TrayWnd` 和副任务栏 `Shell_SecondaryTrayWnd`；
    设置页「显示任务栏」可多选，在多个任务栏**同时显示多条**电量条，每条独立处理 DPI/方向/全屏/置顶/tooltip。
    支持任务栏在上/下/左/右四边，水平任务栏按「每行设备数」排布，垂直任务栏使用紧凑堆叠单元
    （图标在上、电量与充电 ⚡ 在下）。
  - 显示形式：纯文字 / 图标 + 名称 + 电量 / 图标 + 电量（省空间）；支持每行或每列设备数、最多设备数、
    排序、锚点、偏移和 DPI 感知字体。
  - 每设备图标支持内置类型、设备包自带图标和自定义图片；`⋮` 打开的「设备显示与提醒」弹窗统一管理图标、
    全局设备别名、任务栏显示/隐藏、提醒阈值与静音，并展示由设备包能力通用推导的摘要标签和支持功能。
  - 全局设备别名同时用于设备列表、通用主界面、弹窗、托盘菜单/tooltip、任务栏条、悬浮提示和通知；留空回退设备包名称。
  - 提醒：低电量阈值 5–100%、10%/5% 跟催、提示音、满电通知、可选系统托盘通知；全屏/锁屏/演示模式
    期间延后并在恢复后补发一次。
  - 休眠/断连可保留上次电量并变淡，tooltip 显示上次读取距今多久；支持本地历史记录与预计续航
    （达到至少 2 小时历史后才在 hover 中给出预计）。
  - 排版可调：名称/电量对齐、名称与电量间距、设备间距、行间距、控件四向外边距、与相邻任务栏项间距；
    设置页字段说明默认折叠，数值控件支持默认值提示、单字段 `↺` 重置、分组恢复默认和底部撤销修改。
  - 配置保存在 `%APPDATA%\crosshid\taskbar.toml`：`monitors` 列出要显示的显示器 id（`primary` 或
    `\\.\DISPLAYn`），`monitor_overrides` 表可按显示器 id 覆盖 enabled/style/anchor/offset_x/anchor_gap/
    per_line/max_devices/background/name_align/value_align；设置页提供每个显示器的独立覆盖编辑
    （样式、锚点、背景 auto/none、名称/电量对齐、偏移、相邻间距、每行/列设备数、最多设备；自定义背景色仍写 TOML）。
  - 显示器身份：主任务栏在配置里是 `primary`（跟随 Windows 主显示器角色）；副任务栏用显示器设备名
    `\\.\DISPLAYn`，界面每个覆盖卡片会显示名称和配置 ID。`\\.\DISPLAYn` 在常规拓扑下可复用，但换线/换端口/
    改主屏后可能重排，此时应以界面中的配置 ID 为准。`WM_DISPLAYCHANGE` 或设置页「刷新显示器」会重新枚举任务栏
    并补充线程；新显示器默认未勾选、不会自动显示控件，只有已在 `monitors` 中选中的任务栏才显示。
    提醒与历史记录只由主任务栏条处理一次，避免多条重复；垂直任务栏省去设备名称显示。
- **托盘**：电量、DPI 档位、灯光开关、各设备包动作和监听值 tooltip；设置/打开数据目录入口。
- **设备自带界面**：在 NSH WebView 里加载（设备包 `ui/index.html`），相对资源经每包独立 loopback origin +
  per-server 随机 token 路径 + `baseUrl`/`allowOrigin` 原生加载（不带 token 的请求返回 404）；动态 `import()`、相对 `new Worker()`、`fetch`、动态图片都可用。
- **设置**：右上角「设置」/托盘「设置…」可以改**数据目录**（设备包、状态、备份都在它下面），
  带「校验」（列出现有设备包）和「打开目录」，改完自动重启；设置页同时提供任务栏电量条、托盘和
  设备包信任管理，任务栏设置支持保存、撤销未保存修改、打开日志和生成诊断报告。
- **安全边界**：设备页 host 调用通过 Rust host 的 session token → pack 绑定，忽略调用方传入的 `pack`；
  设备包来源记录在 `%APPDATA%\crosshid\packs-origin.json`（`github` / `zip` / `unknown`），设置页显示来源，
  未记录来源的旧包/手动放置包标为“来源未记录”。选择非官方/未信任设备包前由宿主 UI 弹出阻断式信任确认：
  “仅信任此版本”（内容变化后重新确认）或“开发模式：始终信任此设备包 ID”；信任状态保存在 `%APPDATA%\crosshid\packs-trust.json`，
  已信任的第三方包在设备页顶部常驻醒目来源条，设置页可随时撤销信任。ZIP 导入处明确提示只导入可信来源。
  但仍是主窗口内同一个 WebView + per-pack loopback origin + `WEB_SHIM`，不是 Tauri 的独立子 WebView/label 隔离；
  当前决定**不做按信任分级的设备能力限制**（会卡住开发/自用包），以来源标识 + 首次阻断确认 + 常驻条幅作为信任边界；
  loopback token 只降低本机端口扫描读取面，强隔离仅在将来开放不可信第三方商店时再考虑。
- **悬浮窗**：per-pack AppView / CHDL overlay 尚未产品设计，UI 入口和自动启动已隐藏（`OVERLAYS_ENABLED=false`）。

细节见 [容器使用.md](./docs/容器使用.md) 与 [nsh-gui/README.md](./nsh-gui/README.md)。

---

## 已验证的成果

**雷柏 VT9 PRO 私有协议已在用户态解出**（不装官方驱动、不用内核驱动、不反编译）：

```
$ crosshid-cli read --pack devices/rapoo.vt9pro --cap dpi_gear
  值 dpi_gear = 3

（电量由托盘后台监听，鼠标一动几秒内更新）
```

一条报告同时给出**电量 + 当前 DPI 档位 + X/Y DPI**，不需要任何命令查询。

> A HUB 本身也没有电量页面，只靠托盘的图标显示数字——官方用的就是同一个机制：
> 挂起读请求，等设备主动推送。设备空闲时不推，鼠标一动几秒内就到。

**写入也已打通**——不借官方驱动就能切 DPI，带备份、回读校验和自动回滚：

```
$ crosshid-cli set --pack devices/rapoo.vt9pro --cap dpi_gear --value 1 --yes
    当前 dpi_gear = 3
    L3 差异校验通过：只改动 byte[16]
    备份已写入 out/backup-rapoo.vt9pro-dpi_gear.txt
    写应答 01 00 00 00 ...
    回读 dpi_gear = 1
✓ 写入成功
```

> 写命令比读命令多一个 **2 字节偏移字段**（`A5 A5 <len> <addr> <off_lo> <off_hi> <payload>`）。
> 漏掉它设备会**静默拒绝**——不报错、不回 NAK，状态序列停在 `0x02 → 0x00`。
> 这个坑花了半小时才定位，详见 [历史验证记录 §12](./docs/archive/验证记录-2026-12.md)。

协议全文见 [历史验证记录 §11-§12](./docs/archive/验证记录-2026-12.md)。

**狼途 T88 键盘也解出来了**（换品牌验证方法论可复用性）：

```
$ crosshid-cli action --pack devices/langtu.t88 --cap light_off
✓ light_off 执行成功

$ crosshid-cli action --pack devices/langtu.t88 --cap light_on
✓ light_on 执行成功         # 开灯 = 恢复上次的灯效与亮度

$ crosshid-cli action --pack devices/langtu.t88 --cap light_effect --var effect=7
✓ light_effect 执行成功     # 灯效 7 = 动态呼吸

$ crosshid-cli action --pack devices/langtu.t88 --cap brightness --var level=3
✓ brightness 执行成功       # 只改亮度，灯效保持
```

> 键盘是**只写设备**：读不到当前灯效，所以"现在是什么状态"由程序记在
> 状态槽里（`langtu.t88:mem:light`）。这解决了两个实测 bug：一调亮度就把灯效
> 改成默认值、以及关灯后没法开回来。机制见 [设备描述规范 §3.9.2](./docs/设备描述规范.md)。

T88 协议和雷柏**完全没有相似之处**（32 字节 + `sum & 0xFF` 校验和 + `aa 55` 魔数，
必须用同步句柄；雷柏是 33 字节无校验、必须用 OVERLAPPED），
但逆向方法一模一样，耗时从 2.5 小时降到 **10 分钟**。详见 [历史验证记录 §13](./docs/archive/验证记录-2026-12.md)。

---

## Day 1 关键发现

| # | 发现 | 意义 |
|---|---|---|
| 1 | T88 接收器**借用 Apple 的 VID/PID**（`05AC:024F`） | 设备识别不能只看 VID/PID，会误伤真 Apple 键盘 |
| 2 | 雷柏配置通道 = **Feature Report `0x08`，33 字节**，读回 `CFG1` 魔数 | 明文、无挑战应答，逆向难度显著低于预期 |
| 3 | T88 的 `0xFF60/0x61` 描述符**逐字节照抄 QMK**，但**不是 VIA 协议** | "支持 VIA 就能白嫖现成工具"的捷径被证伪 |
| 4 | Windows 用户态**拿不到** Report Descriptor（IOCTL 全部 `ERROR_INVALID_FUNCTION`） | 必须用 `HidP_GetValueCaps` 重建，已实现 |

详见 [历史验证记录](./docs/archive/验证记录-2026-12.md)。

---

## 设计原则

1. **默认只读。** 读不写设备；写操作必须显式 `--yes`，并过 L0–L3 闸门、先备份、
   写完回读校验、失败自动回滚。
2. **禁止暴力枚举命令字。** 向未知 Report ID 发随机负载是变砖的常见原因。
3. **区分"不支持"和"打不开"。** 前者是设备没能力，后者是驱动占用。
4. **能声明就不写代码。** 协议全部写在设备包的 `device.toml` 里，容器里没有设备知识。
5. **每个结论都要能被抓包复现。** verify → replay → 真机，跳过任何一步都不算验证过。
6. **不碰固件。** 永不做刷写。

## 明确不做

- ❌ 固件升级 / 刷写
- ❌ 输入注入式宏（游戏反作弊会判定违规）
- ❌ 内核驱动（除非个别设备确实只在驱动层暴露通道）
- ❌ 账号、云同步、遥测

---

## 参考项目

[OpenRGB](https://openrgb.org/) · [libratbag](https://github.com/libratbag/libratbag) ·
[Solaar](https://github.com/pwr-Solaar/Solaar) · [OpenLogi](https://github.com/AprilNEA/OpenLogi) ·
[OpenRazer](https://github.com/openrazer/openrazer)
