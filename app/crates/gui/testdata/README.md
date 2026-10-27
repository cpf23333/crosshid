# 沙箱测试数据

`sandbox-pack/` 是一个**假设备包**，用来验证设备界面的沙箱边界
（见 `docs/验证记录.md` §23）。它不匹配任何真实硬件。

## 怎么跑

```powershell
# 1. 临时拷进 devices/
Copy-Item -Recurse app\crates\gui\testdata\sandbox-pack devices\demo.sandbox

# 2. 启动 GUI，自动打开这个包的设备界面
$env:CROSSHID_DEBUG_OPEN_DEVICE = "demo.sandbox"
app\target\debug\crosshid-gui.exe

# 3. 页面会列出 6 项自检：正常操作成功、越权操作全部被拒绝
# 4. 看完把 devices\demo.sandbox 删掉
Remove-Item -Recurse devices\demo.sandbox
```

## 自检项

| 项 | 期望 |
|---|---|
| `dev_caps` 读自己的能力 | 成功 |
| `set_value` 调主窗口命令 | 被拒绝 |
| `get_value` 读别的设备 | 被拒绝 |
| `packs` 列所有设备 | 返回 0 个 |
| 协议路径穿越 `../../..` | 非 200 |
| 读别的包目录 | 非 200 |
