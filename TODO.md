# TODO

按优先级排，**只保留未完成事项**。已完成内容见 [验证记录](./docs/验证记录.md) 与 git 历史，不再在这里逐条勾选。

设计约束见 [AGENTS.md](./AGENTS.md)，架构与缺口清单见 [架构设计 §8](./docs/架构设计.md)。

---

## 任务栏电量条（未结项）

### 需要本地桌面 / 真实设备

- [ ] **ETA tooltip 实机确认**：等待累计 ≥2h 的电量历史后，确认 hover 显示预计续航文案。
- [ ] **真机剩余项**：T88「恢复初始（静态恒亮）」实际点击、托盘设备动作逐项点击、物理热插拔，以及唤醒后的 `strip shown` / `first layered frame rendered` 日志复核。

### 后续功能候选（未排期）

- [ ] **多显示器后续验收**：已支持多选任务栏同时显示（主+副屏实测同时显示、不同 DPI）、界面每显示器覆盖编辑（style/anchor/background auto-none/name_align/value_align/offset_x/anchor_gap/per_line/max_devices）、`WM_DISPLAYCHANGE` 与「刷新显示器」按钮；仍需实机验证热插拔事件和「刷新显示器」按钮、新显示器默认不进显示列表的行为、副任务栏上 tooltip/点击置顶/全屏/Explorer 重建、垂直任务栏验收；硬件级显示器身份（换端口后 ID 变化）尚未解决。
- [ ] **自由拖动 / 每显示器位置记忆 / 托盘回退**：当前只有 anchor/offset 与空间不足时的 compact 缩窄；无拖动、多屏记忆或托盘图标回退。
- [ ] **历史图表 / hover 卡片 UI**：数据层已有 `chart_points`（24h/7d/30d）、`forecast_points` 和报告摘要，但还没有图表、hover 卡片。
- [ ] **其余样式与相同类型区分**：Classic/Pixel 风格、Bar/Ring/Tray、两个同类设备自动取 3 字母 caption。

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

## P3 · 发布 / 工程化

- [ ] 安装包代码签名（现在双击会弹 SmartScreen）
- [ ] `crosshid restore`：从 `<数据目录>/backup/` 一键回滚
- [ ] macOS / Linux 实测（`[transport.linux]` 全是 `unverified`）
- [ ] 安装包体积优化

## P4 · 设备覆盖

- **社区贡献征集**：VT9 PRO 一代/4K 及其他变体、其他品牌/型号的设备包适配需要对应硬件抓包与真机验证，欢迎拥有设备的社区贡献者在独立设备库仓库提交抓包与 `device.toml`；容器侧不预置型号，也不盲加 PID。
- [ ] **T88 补齐未描述的帧**：抓包里还有 184 条命令帧没被任何声明覆盖；离线结构分析见 [T88 未解析帧离线分析](./docs/T88未解析帧离线分析.md)（160 条为 `10 1c`/`12 1c` 的 20 页×7 槽按键表候选，另有 `07 10`/`0b 1c`/`10 10` 待确认）。写入语义、层切换/持久化需真机验证后再入设备包。
- [ ] T88 未知字节：`byte10` / `byte13` 含义未确认（`byte13=03` 疑似速度）
- [ ] Rapoo 能力扩展：回报率、按键映射、灯效（目前只有 DPI/电量/监听）
- [ ] 第三个设备（换品牌再验证方法论）
- [ ] **手柄**：等 T88 按键帧解出、`table` 原语拿到真机验证后，先选一款有 HID 配置面的（Switch Pro / 8BitDo）验证；XInput 纯输入设备（无配置面）不需要支持。

## P5 · 蓝牙（三模）——待实测与后续

> 传输维度的**代码已就位**（`[match] bus` / `[transport.*] buses` / `hidscan --bus` / 设备界面连接提示），但“蓝牙下能不能配置、怎么配”取决于设备事实。下面按顺序做，**前两项没有结果之前不要改 schema**。

- [ ] **① 实测 BT 下的 HID 枚举**（需把设备切到蓝牙）
  ```powershell
  crosshid hidscan --bus bluetooth
  ```
  记录：VID/PID 是否变化、product string、暴露哪些 collection（是否还有 0xFF60/0xFF59、usage 0x61）、interface_number 与端点是否与 USB 相同。结果决定 `[match] bus` 和 `[transport.windows] buses` 怎么写；PID 若变了，`pid = [...]` 要加一项。
- [ ] **② 判定 BT 下配置通道是否存在**
  - 能打开厂商 collection：试 `crosshid read --cap …` / `action`，能通就补 BT 实测记录；
  - 打不到：设备包声明 `buses = ["usb"]`，界面明确提示"蓝牙模式不支持配置，请切到 2.4G/有线"；
  - 配置只在 **BLE GATT 自定义服务**里（不在 HID report）：当前 hidapi 路径打不到，需要 BLE GATT 客户端（如 btleplug）——属于新传输实现，**先探测再决定，别提前引依赖**。
- [ ] **③ 按传输区分 transport 参数（条件触发）**
  若同一设备 USB 与 BT 的 `frame_len` / `report_id` / `recv_mode` / 接口号不同，单份 `[transport.windows]` 就不够，需要扩展为 `[transport.windows.usb]` / `[transport.windows.bluetooth]`。涉及 `hid::open`、`verify`/`replay` 选 frame_len、`hidscan` 展示——**先有 ① 的实测数据再动 schema**。
- [ ] **④ 切换传输后的状态记忆**
  现在状态槽按 pack id 记。需实测：切到 BT 改一个值、切回 USB 后是否复位？若两种模式状态独立，要考虑 `mem:<pack>:<bus>:…` 或按"设备实例"记录，否则会出现"回显与真实设备不一致"（就是 §30/§33 修过的那类问题）。
- [ ] **⑤ BT 的抓包与验证链**
  - Linux：`btmon` / btsnoop → 新增 `crosshid btlog` 解析器，`verify`/`replay` 才能覆盖 BT；
  - Windows：没有公开的 BLE 抓包，只能"真机读写 + 文档标注"；
  - 结论：BT 的离线验证主要能在 Linux 侧做，README 里要写清楚这个限制。
- [ ] **⑥ UI 与文档**：设备列表/设置页也显示连接方式（设备界面已有）；文档补"三模设备的配置通道常见限制"（很多厂商只在 2.4G/有线暴露私有通道）。

---

## P6 · 文档

- [ ] README 补截图（托盘菜单、设备界面各一张）
- [ ] 设备库仓库 README 补 v0.4 状态槽说明
- [ ] 「加新设备」最小模板（含 `memorize` 示例）
