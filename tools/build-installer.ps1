# 一键构建安装包（Windows NSIS）
#
# 注意：安装包**不携带设备包**。
# 设备包是外部资源，放在数据目录下（默认 %APPDATA%\crosshid\devices），
# 用 tools\sync-devices.ps1 从设备库仓库构建过去。
#
# 步骤：
#   1. 编译 release CLI 并复制进 crates/gui/resources/bin（随安装包分发，CI/开发者可用）
#   2. npx tauri build 产出安装包
#
# 产物：crates/gui/target/release/bundle/nsis/*.exe

param(
    [switch]$SkipInstaller   # 只准备资源，不打包
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent          # 容器仓库根
$app = $root
$gui = Join-Path $app 'crates\gui'

Write-Host '== 1/2 编译 release CLI 并复制进 resources\bin ==' -ForegroundColor Cyan
Push-Location $app
& cargo build --quiet --release -p crosshid --bin crosshid
if ($LASTEXITCODE -ne 0) { throw 'cargo build --release 失败' }
Pop-Location

$binDir = Join-Path $gui 'resources\bin'
New-Item -ItemType Directory -Force -Path $binDir | Out-Null
Copy-Item (Join-Path $app 'target\release\crosshid.exe') $binDir -Force

if ($SkipInstaller) {
    Write-Host "完成：$binDir" -ForegroundColor Green
    exit 0
}

Write-Host '== 2/2 打包安装程序 ==' -ForegroundColor Cyan
Push-Location $gui
& npx --yes '@tauri-apps/cli@2' build
$code = $LASTEXITCODE
Pop-Location
if ($code -ne 0) { throw 'tauri build 失败' }

$nsis = Join-Path $gui 'target\release\bundle\nsis'
if (Test-Path $nsis) {
    Get-ChildItem $nsis -Filter *.exe | ForEach-Object {
        Write-Host ("安装包: {0}  ({1:N1} MB)" -f $_.FullName, ($_.Length / 1MB)) -ForegroundColor Green
    }
}
