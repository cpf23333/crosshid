# 把「设备库仓库」编译进**数据目录**的 devices/（开发用，含 fixtures）
#
# 设备库是独立 git 仓库（默认同级目录 ..\crosshid-devices）。
# 容器不携带设备包：所有设备包都放在数据目录下
#
#   <数据目录>/devices/<pack-id>/...
#
# 数据目录的确定顺序：-DataDir 参数 → 环境变量 CROSSHID_DATA_DIR → 本仓库根（开发模式）
#
# 开发模式下仓库根就是数据目录，所以设备包落在 <仓库>/devices（已 gitignore）。
# 启动 GUI 时也要用同一个数据目录：
#
#   $env:CROSSHID_DATA_DIR = 'D:\code\crosshid'
#   & "$env:LOCALAPPDATA\Programs\CrossHid NSH\crosshid-nsh.exe"

param(
    [string]$DevicesRepo = '',
    [string]$DataDir = '',
    [switch]$NoFixtures
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$app = $root

if (-not $DevicesRepo) {
    if ($env:CROSSHID_DEVICES_REPO) { $DevicesRepo = $env:CROSSHID_DEVICES_REPO }
    else { $DevicesRepo = Join-Path (Split-Path $root -Parent) 'crosshid-devices' }
}
if (-not (Test-Path $DevicesRepo)) {
    throw "找不到设备库仓库: $DevicesRepo`n可用 -DevicesRepo 或环境变量 CROSSHID_DEVICES_REPO 指定。"
}

if (-not $DataDir) {
    if ($env:CROSSHID_DATA_DIR) { $DataDir = $env:CROSSHID_DATA_DIR }
    else { $DataDir = $root }
}

Write-Host "设备库源码: $DevicesRepo" -ForegroundColor Cyan
Write-Host "数据目录  : $DataDir" -ForegroundColor Cyan

$cli = Join-Path $app 'target\debug\crosshid.exe'
if (-not (Test-Path $cli)) {
    Write-Host '编译 crosshid CLI…' -ForegroundColor Cyan
    Push-Location $app
    & cargo build --quiet -p crosshid --bin crosshid
    if ($LASTEXITCODE -ne 0) { throw 'cargo build 失败' }
    Pop-Location
}

$out = Join-Path $DataDir 'devices'
$buildArgs = @('build', '--src', $DevicesRepo, '--out', $out)
if (-not $NoFixtures) { $buildArgs += '--with-fixtures' }
& $cli @buildArgs
if ($LASTEXITCODE -ne 0) { throw 'crosshid build 失败' }

Write-Host "完成: $out" -ForegroundColor Green
if ($DataDir -ne [Environment]::GetFolderPath('ApplicationData') + '\crosshid') {
    Write-Host ""
    Write-Host "启动 GUI 时指定同一个数据目录：" -ForegroundColor Yellow
    Write-Host "  `$env:CROSSHID_DATA_DIR = '$DataDir'"
    Write-Host "  & `"`$env:LOCALAPPDATA\Programs\CrossHid NSH\crosshid-nsh.exe`""
}
