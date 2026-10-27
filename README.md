# crosshid

跨品牌鼠标/键盘统一配置工具的**可行性验证**与原型工具集。

目标不是"一款软件支持所有品牌"（做不到），而是「**一个框架 + N 个设备描述文件**」：
核心统一，设备支持逐步积累，像 OpenRGB / libratbag 那样长起来。

> **当前状态：可行性验证 Day 1 完成。**
> 雷柏 VT9 PRO 的私有 HID 通道在纯用户态下已实际读通；T88 通道可写可读，
> 但协议不是 QMK/VIA，需要抓包继续。

---

## 快速开始

无需安装任何依赖（纯 Python 标准库 + `ctypes`），需要 Windows + Python 3.10+。

```powershell
# 1. 扫描所有 HID 设备，找出厂商自定义通道
crosshid hidscan

# 2. 对 Feature 通道做只读探测（完全不写设备）
crosshid read --pack devices\rapoo.vt9pro --cap dpi_gear

# 3. 对中断 OUT/IN 通道发命令（会写设备，先 --dry-run）
crosshid action --pack devices\langtu.t88 --cap light_off
```

---

## 目录结构

```
crosshid/
├── docs/
│   ├── 架构设计.md      ★ 已落地的架构：分层、职责、决策、边界、已知缺口
│   ├── 设备描述规范.md  device.toml 怎么写（v0.2：协议完全数据化）
│   ├── 技术方案.md      可行性论证（实现前文档，架构部分已被取代）
│   └── 验证记录.md      全部实测数据、协议解析、踩坑记录
├── devices/             ⚠ 构建产物（已 gitignore）
│                        源码在独立仓库 crosshid-devices，
│                        用 tools/sync-devices.ps1 生成
├── app/                 ★ Rust 容器
│   ├── src/capture.rs     USBPcap 解析、命令/应答成组配对
│   ├── src/wire.rs        token 展开（模式 / 真实帧）+ 校验和
│   ├── src/flow.rs        谓词 / exchange 轮询 / 字段提取
│   ├── src/transport.rs   传输抽象 + 抓包回放实现
│   ├── src/verify.rs      静态校验
│   ├── src/replay.rs      执行引擎 + 回放
│   └── src/checksum.rs    内置校验和算法
├── tools/               逆向工作台（现在只剩抓包）
│   ├── capture_usb.ps1  一键 USB 抓包（需管理员，USBPcap）
│   └── capture_raw.ps1  简化抓包：指定 hub / 时长 / 输出
└── out/                 抓包、备份、构建产物
```

> **Python 工具已在 v0.3 删除。** 它们完成了历史使命——验证"纯用户态配置
> 这些设备"这条路走得通；之后协议知识与安全逻辑全部迁进了
> `app/` 和 `devices/`。抓包分析现在是 `crosshid pcap`，不再依赖 Python。
> 详见 [tools/README.md](./tools/README.md)。

---

## 容器（app/）当前能力

```bash
cd app && cargo build --release     # 1.64 MB 单文件，无运行时依赖
```

| 子命令 | 作用 |
|---|---|
| `hidscan` | 枚举 HID 设备 |
| `read` | 真机读取（HID 传输层） |
| `set` | 真机写入（过 L0-L3 闸门，带备份/回读/回滚） |
| `action` | 固定帧动作（键盘开灯/关灯/亮度） |
| `tray` | 托盘 UI（电量 + 切 DPI + 开关灯） |
| `verify` | 静态校验（离线，不需要硬件） |
| `replay` | 执行引擎 + 抓包回放（离线） |
| `guard-selftest` | 写闸门回归测试 |

**真机实测（本文档写作时的实际输出）：**

```
$ crosshid read --pack devices/rapoo.vt9pro --cap dpi_gear
✓ dpi_gear  发送 06 a5 a4 18 88 08 ...  应答 01 00 00 00 90 01 20 03 ...
    值 dpi_gear = 3

$ crosshid set --pack devices/rapoo.vt9pro --cap dpi_gear --value 1 --yes
    当前 dpi_gear = 3
    L3 差异校验通过：只改动 byte[16]
    写应答 01 00 00 00 ...
    回读 dpi_gear = 1
✓ 写入成功

$ crosshid action --pack devices/langtu.t88 --cap light_off
✓ light_off 执行成功
```

**离线回归（不需要硬件）：** verify ×2、replay ×2、guard-selftest 全绿。

---

## 已验证的成果

**雷柏 VT9 PRO 私有协议已在用户态解出**（不装官方驱动、不用内核驱动、不反编译）：

```
$ crosshid read --pack devices/rapoo.vt9pro --cap dpi_gear
  值 dpi_gear = 3

（电量由托盘后台监听，鼠标一动几秒内更新）
```

一条报告同时给出**电量 + 当前 DPI 档位 + X/Y DPI**，不需要任何命令查询。

> A HUB 本身也没有电量页面，只靠托盘的图标显示数字——官方用的就是同一个机制：
> 挂起读请求，等设备主动推送。设备空闲时不推，鼠标一动几秒内就到。

**写入也已打通**——不借官方驱动就能切 DPI，带备份、回读校验和自动回滚：

```
$ crosshid set --pack devices/rapoo.vt9pro --cap dpi_gear --value 1 --yes
    当前 dpi_gear = 3
    L3 差异校验通过：只改动 byte[16]
    备份已写入 out/backup-rapoo.vt9pro-dpi_gear.txt
    写应答 01 00 00 00 ...
    回读 dpi_gear = 1
✓ 写入成功
```

> 写命令比读命令多一个 **2 字节偏移字段**（`A5 A5 <len> <addr> <off_lo> <off_hi> <payload>`）。
> 漏掉它设备会**静默拒绝**——不报错、不回 NAK，状态序列停在 `0x02 → 0x00`。
> 这个坑花了半小时才定位，详见 [验证记录 §12](./docs/验证记录.md)。

协议全文见 [验证记录 §11-§12](./docs/验证记录.md)。

**狼途 T88 键盘也解出来了**（换品牌验证方法论可复用性）：

```
$ crosshid action --pack devices/langtu.t88 --cap light_off
✓ light_off 执行成功

$ crosshid action --pack devices/langtu.t88 --cap light_effect --var effect=7
✓ light_effect 执行成功     # 灯效 7 = 动态呼吸

$ crosshid action --pack devices/langtu.t88 --cap brightness --var level=3
✓ brightness 执行成功       # 只改亮度，灯效保持
```

T88 协议和雷柏**完全没有相似之处**（32 字节 + `sum & 0xFF` 校验和 + `aa 55` 魔数，
必须用同步句柄；雷柏是 33 字节无校验、必须用 OVERLAPPED），
但逆向方法一模一样，耗时从 2.5 小时降到 **10 分钟**。详见 [验证记录 §13](./docs/验证记录.md)。

---

## Day 1 关键发现

| # | 发现 | 意义 |
|---|---|---|
| 1 | T88 接收器**借用 Apple 的 VID/PID**（`05AC:024F`） | 设备识别不能只看 VID/PID，会误伤真 Apple 键盘 |
| 2 | 雷柏配置通道 = **Feature Report `0x08`，33 字节**，读回 `CFG1` 魔数 | 明文、无挑战应答，逆向难度显著低于预期 |
| 3 | T88 的 `0xFF60/0x61` 描述符**逐字节照抄 QMK**，但**不是 VIA 协议** | "支持 VIA 就能白嫖现成工具"的捷径被证伪 |
| 4 | Windows 用户态**拿不到** Report Descriptor（IOCTL 全部 `ERROR_INVALID_FUNCTION`） | 必须用 `HidP_GetValueCaps` 重建，已实现 |

详见 [验证记录](./docs/验证记录.md)。

---

## 设计原则

1. **默认只读。** 任何写操作前先 `--dry-run`，写后回读校验。
2. **禁止暴力枚举命令字。** 向未知 Report ID 发随机负载是变砖的常见原因。
3. **区分"不支持"和"打不开"。** 前者是设备没能力，后者是驱动占用。
4. **能声明就不写代码。** 80% 的设备应该用 YAML 描述文件覆盖。
5. **不碰固件。** 永不做刷写。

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
