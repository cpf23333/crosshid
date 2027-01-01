# tools/ —— 逆向工作台（已精简）

## 这里还剩什么

| 文件 | 作用 |
|---|---|
| `capture_usb.ps1` | 一键抓 USB 流量（USBPcap，需管理员） |
| `capture_raw.ps1` | 简化版抓包，指定 hub / 时长 / 输出文件 |
| `sync-devices.ps1` | 从设备库仓库编译设备包到本仓库 `devices/`（开发用） |
| `build-installer.ps1` | 默认入口的一键构建：委托给 `nsh-gui/tools/build-installer.ps1`（NSH 版） |

抓包是**唯一还没进容器**的能力：它依赖 USBPcap 驱动和管理员权限，
放在容器里没有意义。

## Python 工具去哪了

v0.3 之前这里有一整套 Python 逆向工具（`hidscan.py` / `probe_*.py` /
`analyze_pcap.py` / `rapoo_*.py` / `t88_query.py` / `write_guard.py`）。
它们完成了历史使命——**验证"纯用户态能不能配置这些设备"这条路走得通**——
之后协议知识与安全逻辑全部迁移进了 仓库根 和 `devices/`：

| 原 Python 工具 | 现在的对应物 |
|---|---|
| `analyze_pcap.py` | `crosshid-cli pcap --file <抓包>` |
| `rapoo_query.py` / `rapoo_write.py` | `devices/rapoo.vt9pro/device.toml` + `crosshid-cli read/set` |
| `t88_query.py` | `devices/langtu.t88/device.toml` + `crosshid-cli action` |
| `write_guard.py` | `src/guard.rs`（L0-L3 + 9 个回归用例） |
| `hidscan.py`（枚举部分） | `crosshid-cli hidscan` |

## 加一个新设备的流程

```powershell
# 1. 抓包（管理员）
powershell -ExecutionPolicy Bypass -File capture_raw.ps1 -Duration 60 -Hub 2 -Out new-device.pcap

# 2. 看厂商驱动发了什么帧（不需要设备包）
crosshid-cli pcap --file new-device.pcap --limit 40

# 3. 写设备包
#    devices-repo/<vendor>.<model>/device.toml

# 4. 校验 + 回归
crosshid-cli verify --pack <设备包> --fixture new-device.pcap
crosshid-cli replay --pack <设备包> --fixture new-device.pcap --var ...=...

# 5. 真机验证
crosshid-cli read   --pack <设备包> --cap <能力>
crosshid-cli action --pack <设备包> --cap <能力>

# 6. 编译进运行时目录
crosshid-cli build --src <devices 源码仓库> --out <运行时 devices>
```

## 注意

`crosshid-cli hidscan` 目前只列 `vid/pid/接口/usage_page/usage/名称`，
**不重建 Report ID 与字段布局**。如果要支持"连厂商驱动都没有"的设备，
需要把这项能力补进容器（原 `hidscan.py` 的 `HidP_GetValueCaps` 部分）。
