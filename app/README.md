# CrossHid 容器

跨品牌鼠标键盘配置工具。**容器不含任何设备知识**——设备支持全部由
`devices/<id>/device.toml` 描述，详见 [设备描述规范](../docs/设备描述规范.md)。

## 当前状态

| 组件 | 状态 |
|---|---|
| CLI：`verify` / `replay` / `read` / `set` / `action` / `hidscan` / `tray` | ✅ |
| 设备包解析 + schema 校验 | ✅ |
| USBPcap 解析（命令/应答成组配对） | ✅ |
| 帧构造（emission tokens）+ 校验和算法表 | ✅ |
| 通用执行引擎（send → recv 轮询 → extract） | ✅ |
| **HID 传输层（hidapi，三平台）** | ✅ 真机验证 |
| **写操作闸门 L0-L3**（备份/回读/回滚） | ✅ 真机验证 |
| **托盘 UI**（电量 + 切 DPI + 开关灯） | ✅ |
| 设备自带 HTML 界面（沙箱 iframe） | ⏳ 规范已定义，未实现 |

## 构建与运行

工作区结构（`app/` 是 workspace）：

```
app/
├── src/                 crosshid 库 + CLI 二进制（crates 前的遗留路径，后续可迁到 crates/core）
├── crates/gui/          Tauri 图形界面（crosshid-gui）
│   ├── src/lib.rs       命令 + 托盘
│   └── ui/              前端（原生 HTML/JS，无框架）
└── Cargo.toml           workspace
```

```bash
cd app
cargo build --release              # CLI + 托盘：crosshid.exe（约 4.5 MB）
cargo build -p crosshid-gui --release   # 图形界面：crosshid-gui.exe（约 15 MB，需 WebView2）
```

| 二进制 | 用途 | 体积 |
|---|---|---|
| `crosshid` | CLI 工具链 + 托盘（无窗口） | 4.5 MB |
| `crosshid-gui` | 图形界面 + 托盘（Tauri/WebView2）**← 产品入口** | 10 MB |

### 打包安装

```powershell
pwsh ..\tools\build-installer.ps1
# 产物: app\target\release\bundle\nsis\CrossHid_0.1.0_x64-setup.exe（约 2.4 MB）
```

> `crates/gui/resources/` 是**生成目录**（已在 .gitignore 里忽略），只提交 `.gitkeep` 占位——
> `cargo build` 会校验该路径存在，所以占位文件必须留着。

安装到 `%LOCALAPPDATA%\crosshid`（当前用户，无需管理员），包含：
`crosshid-gui.exe`（入口）、`bin\crosshid.exe`（CLI）、`devices\`（设备包与界面）。
用户状态写到 `%APPDATA%\crosshid\state.toml`。

### 图形界面

* 左侧设备列表自动发现 `devices/`，右侧控件**由能力声明自动生成**
  （`labels`→下拉框、`range`→滑杆、固定帧→按钮）
* 电量等 `listen` 能力每 2 秒刷新
* 托盘与窗口共用同一份菜单计划，层级永远一致
* 设备包若带 `ui/index.html`，选中时**右侧面板直接换成该设备的界面**
  （子 Webview，独立 label 做鉴权，不是 iframe 也不是独立窗口）
* 设备包可用 `[ui] mode = "generic"` 声明"忽略自带界面，保持统一外观"

### 设备界面沙箱

| 边界 | 做法 |
|---|---|
| 资源 | 自定义协议只映射该设备自己的 `ui/`，拒绝路径穿越 |
| 视图 | 右侧面板内的子 Webview（label `device-<n>`） |
| 命令 | 设备窗口只能调 `dev_caps/dev_get/dev_set/dev_action`，且目标由窗口绑定 |
| 内容 | 下发 CSP，禁止联网 |

自检方法见 `crates/gui/testdata/README.md`。

**已有真实设备界面**：`devices/langtu.t88/ui/`（灯效色板 + 亮度 + 电量），
界面完全由设备包声明渲染，可当作写新界面的范例。

**双击 `crosshid.exe` = 托盘**（无参数时默认行为），不会弹黑框。
带子命令从终端启动则是 CLI，输出依附父控制台。

| 构建 | 双击 | 用途 |
|---|---|---|
| `cargo build`（debug） | 无黑框，直接进托盘 | 开发 |
| `cargo build --release` | 无黑框，直接进托盘 | 日常使用 / 交付 |

想看托盘日志：设环境变量 `CROSSHID_DEBUG=1` 再启动，会附带控制台输出。

> Windows 11 默认把新托盘图标折叠进 `^` 溢出区。程序**不会**自动改动这个设置
> （那是替用户做决定）。想固定到任务栏，右键图标选「固定到任务栏」，
> 或执行 `crosshid promote-icon`。

> 交付形态：把 `devices/` 放在 exe 同级目录。
> 程序也会从 exe 所在目录向上最多 5 层查找 `devices/`，方便开发时直接跑 `target/release/` 里的产物。

```bash
# 枚举 HID 设备
crosshid hidscan --page 0xFF00

# 真机读取（HID 传输层）
crosshid read --pack ../devices/rapoo.vt9pro --cap dpi_gear

# 真机写入（过 L0-L3 闸门，带备份/回读/回滚）
crosshid set  --pack ../devices/rapoo.vt9pro --cap dpi_gear --value 1 --yes

# 固定帧动作（键盘灯）
crosshid action --pack ../devices/langtu.t88 --cap light_off
crosshid action --pack ../devices/langtu.t88 --cap brightness --var level=5

# 托盘
crosshid tray --pack ../devices/rapoo.vt9pro --pack ../devices/langtu.t88

# 离线校验（不需要硬件）
crosshid verify --pack ../devices/rapoo.vt9pro --fixture ../devices/rapoo.vt9pro/fixtures/*.pcap
crosshid replay --pack ../devices/rapoo.vt9pro --fixture ../devices/rapoo.vt9pro/fixtures/*.pcap
crosshid guard-selftest
```

### cargo 镜像

`.cargo/config.toml` 把索引换成了 **sparse 稀疏索引**（rsproxy）。
若沿用全局 git 索引（清华镜像），首次解析依赖要克隆整棵索引树，会卡几分钟；
换 sparse 后约 **3 秒**。

## 托盘

**容器里没有任何设备名。** 菜单完全由设备包生成：

```
状态 雷柏 VT9 PRO 57%
─────────────
雷柏 VT9 PRO   ▸ DPI 档位  ▸ 400 / 800 / 1200 / 1600 / 2400 / 3580 / 40000
狼途 T88       ▸ 开灯（静态恒亮） / 关灯 / 背光亮度 ▸ 1..5
─────────────
退出
```

生成规则：

| 设备包里的声明 | 菜单里的表现 |
|---|---|
| 能力带 `labels` | 生成档位子菜单，每档一项 |
| 能力带 `frame`（无参数） | 生成单个菜单项 |
| 能力带 `frame` + params.range | 按 range 展开成多档 |
| `kind = "listen"` 且 `field.unit = "%"` | 作为托盘图标与提示的数据源 |

加设备只需 `--pack` 多传一个目录；加能力只需改 TOML。

```bash
crosshid tray --pack ../devices/rapoo.vt9pro --pack ../devices/langtu.t88
```

> Windows 11 默认把新托盘图标放进溢出区（`︿`），可在任务栏设置里拖出来。

## 监听通道（listen 能力）

「值从哪来」也被建模了，容器不需要知道是哪个设备：

```toml
[channels.status]            # 设备主动推
mode = "push"
frame_includes_report_id = true

[channels.heartbeat]         # 需要主动问
mode = "poll"
flow = "heartbeat"
interval_hint_s = 15
```

容器为每个 `kind = "listen"` 的能力起一个后台线程，按 `mode` 取数：

* `push` → 挂着 `read_timeout`，设备一有动作就推上来
* `poll` → 定时跑一次 flow（发帧 → 收应答 → 提取字段）

实测：雷柏 `battery=57`（push，和官方软件一致）、T88 `battery=100`（poll 心跳）。

## 引擎的两个关键设计

### 1. 应答成组绑定到命令，不是全局队列

官方驱动的一次请求，应答可能有多帧（雷柏先回 `0x02` 处理中、再回 `0x01` 完成）。
**踩过的坑**：第一版放全局队列，结果读 DPI 列表却拿到 CFG1 配置块的应答，
而且因为"状态字节是 0x01"这个宽松谓词直接通过了——**假通过**。

### 2. `send` 用搜索匹配，不用顺序匹配

引擎按能力顺序执行，抓包按官方时序，两者顺序不同。所以 `send` 在剩余命令组里
搜索完全相同的帧：找到 = 字节正确；找不到 = 真的不一致。

## 三项目标：真机验证过的能力

| 操作 | 结果 |
|---|---|
| 读雷柏 DPI 档位 | ✅ `dpi_gear = 3`（1600 DPI） |
| 写雷柏 DPI 档位 | ✅ 3→1（800 DPI），回读一致，已复原 |
| 键盘关灯 / 开灯 / 亮度 5 | ✅ 全部 ACK |

## 踩坑记录（写代码时别重犯）

| 坑 | 现象 | 根因 |
|---|---|---|
| pcap 解析提前中断 | 只解析出 49 条记录（实际 54170） | `incl=27` 的短记录触发 `break`，后面全丢。应 `continue` |
| 帧模式 0 匹配 | write/read 都匹配不上 | 比较用"载荷体"，模式按含报告 ID 的长度补齐 |
| 全局 cargo git 索引 | 拉依赖卡几分钟 | 换 sparse 索引 |
| **轮询太密** | 设备永远回 `0x02`（处理中） | 64 次紧循环只用了几毫秒，设备需要 ~10ms。要按 timeout 分摊并 sleep |
| **接口开错** | T88 写入无应答 | `0xFF60` 和 `0xFF59` 的 usage 都是 `0x61`，必须再按接口号（MI）过滤 |
| **误剥前缀** | T88 应答首字节被吃掉 | hidapi 中断读已剥掉报告 ID（返回 32 而非 33），只有长度多 1 时才该剥 |
| **GET_REPORT 没填 ID** | 雷柏无应答 | 控制管道读必须在缓冲区首字节填报告 ID |

后三个都是"真机才暴露"的问题：**离线 replay 全绿，一上真机就挂**。
这也说明回放测试不能替代真机验证。

## 关于 USBPcap 包头长度

| 说法 | 正确性 |
|---|---|
| 26 字节 | ❌ 网上流传的错误说法 |
| **27 字节** | ✅ `USBPCAP_BUFFER_PACKET_HEADER` 本体，packed 无填充 |
| **28 字节** | ✅ 仅控制传输：27 + 1 字节 `stage` |

实测（14 万+ 记录）：`INTERRUPT=27`、`BULK=27`、`CONTROL=28`。
**永远读记录开头的 `headerLen`，不要硬编码。**
