# 一键构建安装包（Windows NSIS）
#
# 步骤：
#   1. 编译 crosshid CLI（用来把设备库编译成运行时目录）
#   2. crosshid build 生成 app/crates/gui/resources/devices（不含 fixtures）
#   3. npx tauri build 产出安装包
#
# 产物：app/crates/gui/target/release/bundle/nsis/*.exe

param(
    [switch]$SkipInstaller   # 只生成资源目录，不打包
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent          # 容器仓库根

# 设备库是独立 git 仓库
$devicesRepo = $env:CROSSHID_DEVICES_REPO
if (-not $devicesRepo) { $devicesRepo = Join-Path (Split-Path $root -Parent) 'crosshid-devices' }
if (-not (Test-Path $devicesRepo)) { throw "找不到设备库仓库: $devicesRepo（用 CROSSHID_DEVICES_REPO 指定）" }
$app = Join-Path $root 'app'
$gui = Join-Path $app 'crates\gui'
$resources = Join-Path $gui 'resources\devices'

Write-Host '== 1/3 编译 crosshid CLI ==' -ForegroundColor Cyan
Push-Location $app
& cargo build --quiet -p crosshid --bin crosshid
if ($LASTEXITCODE -ne 0) { throw 'cargo build 失败' }
Pop-Location

Write-Host '== 2/3 生成设备资源（不含 fixtures）==' -ForegroundColor Cyan
$cli = Join-Path $app 'target\debug\crosshid.exe'
& $cli build --src $devicesRepo --out $resources
if ($LASTEXITCODE -ne 0) { throw 'crosshid build 失败' }

# CLI 也打进安装包（开发者/CI 可用 bin\crosshid.exe）
Write-Host '     编译 release CLI 并复制进 resources\bin' -ForegroundColor Cyan
Push-Location $app
& cargo build --quiet --release -p crosshid --bin crosshid
if ($LASTEXITCODE -ne 0) { throw 'cargo build --release 失败' }
Pop-Location
$binDir = Join-Path $gui 'resources\bin'
New-Item -ItemType Directory -Force -Path $binDir | Out-Null
Copy-Item (Join-Path $app 'target\release\crosshid.exe') $binDir -Force

if ($SkipInstaller) {
    Write-Host "完成：$resources" -ForegroundColor Green
    exit 0
}

Write-Host '== 3/3 打包安装程序 ==' -ForegroundColor Cyan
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
