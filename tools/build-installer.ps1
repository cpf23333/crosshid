# 默认产品入口：NSH 版（CrossHid NSH）。
# 旧 Tauri 版代码与安装脚本已移除（历史提交 987d8c9 可回溯）。
$ErrorActionPreference = 'Stop'
& (Join-Path $PSScriptRoot '..\nsh-gui\tools\build-installer.ps1') @args
exit $LASTEXITCODE
