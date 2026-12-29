# TODO

按优先级排，**只保留未完成事项**。已完成内容见 `docs/验证记录.md` 与 git 历史，不再在这里逐条勾选。

设计约束见 [AGENTS.md](./AGENTS.md)，架构与缺口清单见 [架构设计 §8](./docs/架构设计.md)。

---

## 任务栏电量条（未结项）

### 需要本地桌面 / 真实设备

- [ ] **验证任务栏重建状态切换（需本地交互桌面）**：Explorer 重启、任务栏重建、显示/隐藏切换。
- [ ] **真实设备唤醒后复核显示日志**：确认 `taskbar.log` 出现 `strip shown ...` 与
      `first layered frame rendered ...`。
- [ ] **DirectWrite 目测验收 / 默认选择**：需本地桌面看实际任务栏效果，再决定是否把 `font_render` 默认改为 dwrite。
- [ ] **验收当前版本**：确认 Microsoft YaHei 10px 观感、无背景、保存按钮，并最终决定默认字号单位与数值。
- [ ] **原生 tooltip 实机验收（comctl32 v6）**：确认休眠/陈旧读数、预计续航、充电中提示由 Windows 原生 v6 tooltip 显示；普通连接、低电量不弹；确认整条 tool rect 时 tooltip 锚在任务栏条上方、不再盖住条内文字或相邻 TrafficMonitor 控件；全屏隐藏/Explorer 重启后无残留；检查浅色/深色主题与多显示器/高 DPI 下外观。
- [ ] **T88 充电状态读取**：当前 T88 设备包只有心跳电量（`offset=3`），充电时原始心跳 `20 01 00 64 00...85` 其余字段全为 0，未发现充电标志；用户观察官方驱动界面似乎也不显示充电状态，可能设备不提供该字段，优先级低；仍需抓官方驱动/充放电切换时的状态帧确认，不能凭猜测写偏移。
- [ ] **DPI / 多环境验证**：100/125/150/200% DPI、深/浅主题、任务栏位置、1–3 行布局、长设备名。
- [ ] **真实充电状态回读**：Rapoo V2 的 charging 字段来自社区解析，需接电复核。
- [ ] **真实全屏切换**：确认全屏/游戏/演示/锁屏时提醒延迟、恢复后只补发一次。
- [ ] **系统通知实机验收**：`toast_notifications=true` 时低电量/满电托盘气泡实际弹出（Windows 通知权限/焦点助手/勿扰影响）；当前默认关，代码与文案单测已完成。
- [ ] **真机剩余项**：T88「恢复初始（静态恒亮）」按钮实际点击、托盘设备动作逐项点击、物理热插拔。

### 设备库 / 回归基线

- [ ] **VT9 PRO 一代/4K 支持**（设备库侧，待硬件）：BatteryHub `DEVICES.md` 记录 1K `24AE:185A`、4K `24AE:1601`、
      `24AE:1211` 未明；V2 的 `24AE:14A9` 仅是本机实测组合，其他变体需抓包/真机后独立适配，不能把 PID 盲加到 V2 包。

### 参考项目借鉴候选（未排期）

> 参考仓库仅 clone 到未跟踪的 `target/research/` 用于阅读：HaloBattery（MIT）、BatteryHub（GPL-3.0-or-later）。
> GPL 项目只借思路/交互/协议事实，不复制代码；MIT 项目如复用代码需保留版权与许可声明。

- [ ] **自由拖动 / 多显示器位置记忆 / 托盘回退**：当前只有 anchor/offset 与空间不足隐藏、compact 缩窄；无拖动、多屏记忆或托盘图标回退。
- [ ] **历史图表 / hover 卡片 UI**：数据层已有 `chart_points`（24h/7d/30d 窗口）、`forecast_points`（12h 线性外推/触零停止）和报告摘要，但还没有图表、hover 卡片。
- [ ] **其余样式与相同类型区分**（P3）：Classic/Pixel 风格、Bar/Ring/Tray、两个同类设备自动取 3 字母 caption 尚未实现。

> 明确不借鉴：Now Playing / App volumes / Mic mute / 快捷键 / HeadsetControl / 闲置蓝牙手柄断开 /
> 未知设备协议猜测。它们超出 CrossHid「设备配置 + 电量」范围，且“猜未知设备协议”会违背容器零设备知识边界。

---

## NSH 桌面版剩余项

- [ ] **悬浮窗重新上架前需要产品设计**：per-pack AppView / CHDL overlay 的形态、内容和交互尚未规划设计；
      当前已用 `OVERLAYS_ENABLED = false` 隐藏主窗口、托盘、设置页入口，并停止自动创建 AppView（host/UI 代码保留）。
- [ ] **未知来源设备包的强隔离（当前不需要；仅在将来开放不可信第三方商店时再做）**：
      已补每包独立 loopback origin（不同端口）+ WebView `allowOrigin` + host 侧 session token→pack 绑定；
      2026-12-29 完成信任模型（不削减设备能力）：loopback 每服务随机 token 路径（无/错 token 404）、
      来源记录 `<数据目录>\packs-origin.json`、首次选择非官方/未信任包时阻断式信任确认（仅此版本或开发模式始终信任）、
      `<数据目录>\packs-trust.json`、设备页常驻第三方来源条、设置页撤销信任。
      仍复用主窗口同一个 WebView，不是每包独立子 WebView/label 绑定；`WEB_SHIM` 仍是应用层适配。
      当前只接受可信来源的警告/确认模型；只有将来开放不可信第三方包商店时才考虑 Rust 原生 `url_scheme`
      （`crosshid-device://<pack>/`）/ 独立子 WebView、更窄权限面或包签名审核。
- [ ] **CHDL overlay 真实设备覆盖（按需）**：目前只在 `overlay.demo` 验证过；
      真实设备包若要使用 CHDL，需要在设备库声明 `[ui.overlay.regions]` 后再做真机验证。
- [ ] **发布工程（个人项目暂缓）**：代码签名、自动更新、GitHub Actions/自动发布。

---

## P2 · 技术债 / 已知缺陷

当前无未完成的 P2 项。已完成的 state 写锁、`crosshid forget`、`action --print-frame`、
设备包可声明的 `read_prefix_len` 见 [验证记录](./docs/验证记录.md)。

---

## P3 · 发布 / 工程化

- [ ] 安装包代码签名（现在双击会弹 SmartScreen）
- [ ] `crosshid restore`：从 `<数据目录>/backup/` 一键回滚
- [ ] macOS / Linux 实测（`[transport.linux]` 全是 `unverified`）
- [ ] 安装包体积优化

---

## P4 · 设备覆盖

- [ ] **T88 补齐未描述的帧**：抓包里还有 184 条命令帧没被任何声明覆盖；离线结构分析见 [T88 未解析帧离线分析](./docs/T88未解析帧离线分析.md)（160 条为 `10 1c`/`12 1c` 的 20 页×7 槽按键表候选，另有 `07 10`/`0b 1c`/`10 10`/`12 10` 待确认）。写入语义、层切换/持久化需真机验证后再入设备包。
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

- [ ] README 补截图（托盘菜单、设备界面各一张）
- [ ] 设备库仓库 README 补 v0.4 状态槽说明
- [ ] 「加新设备」最小模板（含 `memorize` 示例）
