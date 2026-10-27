# 把「设备库仓库」编译进本仓库的 devices/（开发用，含 fixtures）
#
# 设备库是独立 git 仓库（默认同级目录 ..\crosshid-devices），
# 本仓库的 devices/ 只是它的**构建产物**，已在 .gitignore 里忽略。

param(
    [string]$DevicesRepo = '',
    [switch]$NoFixtures
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$app = Join-Path $root 'app'

if (-not $DevicesRepo) {
    if ($env:CROSSHID_DEVICES_REPO) { $DevicesRepo = $env:CROSSHID_DEVICES_REPO }
    else { $DevicesRepo = Join-Path (Split-Path $root -Parent) 'crosshid-devices' }
}
if (-not (Test-Path $DevicesRepo)) {
    throw "找不到设备库仓库: $DevicesRepo`n可用 -DevicesRepo 或环境变量 CROSSHID_DEVICES_REPO 指定。"
}

Write-Host "设备库源码: $DevicesRepo" -ForegroundColor Cyan
$cli = Join-Path $app 'target\debug\crosshid.exe'
if (-not (Test-Path $cli)) {
    Write-Host '编译 crosshid CLI…' -ForegroundColor Cyan
    Push-Location $app
    & cargo build --quiet -p crosshid --bin crosshid
    if ($LASTEXITCODE -ne 0) { throw 'cargo build 失败' }
    Pop-Location
}

$out = Join-Path $root 'devices'
$args = @('build', '--src', $DevicesRepo, '--out', $out)
if (-not $NoFixtures) { $args += '--with-fixtures' }
& $cli @args
if ($LASTEXITCODE -ne 0) { throw 'crosshid build 失败' }
Write-Host "完成: $out" -ForegroundColor Green
