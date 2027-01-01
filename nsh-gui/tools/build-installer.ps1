# 构建 CrossHid NSH 的 Windows 发布产物：便携目录 + zip + NSIS 安装程序。
# 不携带设备包：设备包仍由用户数据目录（%APPDATA%\crosshid\devices 等）提供。
param(
    [string]$NshExe = '',
    [string]$TargetDir = '',
    [string]$OutRoot = '',
    [switch]$SkipUiBuild,
    [switch]$SkipHostBuild,
    [switch]$SkipInstaller
)

$ErrorActionPreference = 'Stop'
$here = Split-Path $PSScriptRoot -Parent
$repo = Split-Path $here -Parent
$ws = Join-Path $repo 'target\nsh-spike'

if (-not $NshExe) {
    $cmd = Get-Command nsh -ErrorAction SilentlyContinue
    if ($cmd) { $NshExe = $cmd.Source }
    else {
        $candidate = Join-Path $ws 'tools\dist\nsh\bin\nsh.exe'
        if (Test-Path $candidate) { $NshExe = $candidate }
    }
}
if (-not $NshExe -or -not (Test-Path $NshExe)) {
    throw '找不到 nsh.exe：请放进 PATH，或用 -NshExe 指定。'
}
if (-not $TargetDir) {
    $TargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repo 'target' }
}
if (-not $OutRoot) { $OutRoot = Join-Path $here 'dist' }
$OutRoot = [IO.Path]::GetFullPath($OutRoot)
New-Item -ItemType Directory -Force -Path $OutRoot | Out-Null

$version = '0.1.0'
$m = [regex]::Match((Get-Content (Join-Path $here 'Cargo.toml') -Raw), '(?m)^version\s*=\s*"([^"]+)"')
if ($m.Success) { $version = $m.Groups[1].Value }

if (-not $SkipUiBuild) {
    Write-Host '== 1/4 构建 TSX bundles ==' -ForegroundColor Cyan
    Push-Location (Join-Path $here 'ui')
    try { & $NshExe build App.tsx --release; if ($LASTEXITCODE -ne 0) { throw 'nsh build ui/App.tsx 失败' } } finally { Pop-Location }
    Push-Location (Join-Path $here 'ui-overlay')
    try { & $NshExe build pack.tsx --release; if ($LASTEXITCODE -ne 0) { throw 'nsh build ui-overlay/pack.tsx 失败' } } finally { Pop-Location }
    Push-Location (Join-Path $here 'ui-overlay-chdl')
    try { & $NshExe build pack.tsx --release; if ($LASTEXITCODE -ne 0) { throw 'nsh build ui-overlay-chdl/pack.tsx 失败' } } finally { Pop-Location }
}

$exe = Join-Path $TargetDir 'release\CrossHid.exe'
if (-not $SkipHostBuild) {
    Write-Host '== 2/4 构建 Rust host (release) ==' -ForegroundColor Cyan
    $oldTarget = $env:CARGO_PROFILE_DEV_DEBUG
    $oldRustFlags = $env:RUSTFLAGS
    $env:CARGO_TARGET_DIR = $TargetDir
    $env:CARGO_PROFILE_DEV_DEBUG = '0'
    # Clean Windows 10/11 does not ship the Visual C++ redistributable DLLs
    # (vcruntime140/vcruntime140_1). Statically link the MSVC C runtime into
    # CrossHid so the per-user installer works on a clean machine without
    # requiring an administrator-run VC_redist.exe prerequisite.
    if ($oldRustFlags -and $oldRustFlags -notmatch 'crt-static') {
        $env:RUSTFLAGS = "$oldRustFlags -C target-feature=+crt-static"
    } elseif (-not $oldRustFlags) {
        $env:RUSTFLAGS = '-C target-feature=+crt-static'
    }
    Push-Location $repo
    try {
        cargo build --release -p crosshid-nsh --bin CrossHid
        if ($LASTEXITCODE -ne 0) { throw 'cargo build --release -p crosshid-nsh --bin CrossHid 失败' }
    } finally { Pop-Location }
    $env:CARGO_PROFILE_DEV_DEBUG = $oldTarget
    $env:RUSTFLAGS = $oldRustFlags
}
if (-not (Test-Path $exe)) { throw "找不到 release host：$exe" }

Write-Host "== 3/4 组装发布目录 (v$version) ==" -ForegroundColor Cyan
$stage = Join-Path $OutRoot "CrossHid-NSH-$version-win-x64"
if (Test-Path $stage) {
    $resolved = [IO.Path]::GetFullPath($stage)
    if (-not $resolved.StartsWith($OutRoot, [StringComparison]::OrdinalIgnoreCase)) { throw '拒绝清理 OutRoot 之外的目录' }
    Remove-Item -LiteralPath $resolved -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $stage | Out-Null
Copy-Item $exe (Join-Path $stage 'CrossHid.exe') -Force
foreach ($area in 'ui', 'ui-overlay', 'ui-overlay-chdl') {
    $out = Join-Path $here "$area\.nsh\out"
    $dst = Join-Path $stage $area
    New-Item -ItemType Directory -Force -Path $dst | Out-Null
    foreach ($f in 'bundle.js', 'capabilities.json') {
        $src = Join-Path $out $f
        if (-not (Test-Path $src)) { throw "缺少构建产物：$src" }
        Copy-Item $src (Join-Path $dst $f) -Force
    }
    if (Test-Path (Join-Path $out 'assets')) {
        Copy-Item (Join-Path $out 'assets') (Join-Path $dst 'assets') -Recurse -Force
    }
}
New-Item -ItemType Directory -Force -Path (Join-Path $stage 'icons') | Out-Null
$icon = Join-Path $here 'icons\icon.ico'
if (-not (Test-Path $icon)) { throw "找不到图标：$icon" }
Copy-Item $icon (Join-Path $stage 'icons\icon.ico') -Force

# 发布目录自带一份简短说明（不放设备包，避免和用户数据目录竞争）。
@'
CrossHid NSH
============
- CrossHid.exe       主程序（Rust host + TSX UI）
- ui/                主窗口 bundle 与 capabilities
- ui-overlay/        通用 per-pack AppView bundle
- icons/icon.ico     窗口/托盘图标

设备包不随程序分发：请把设备包放到 CrossHid 数据目录的 devices/ 下
（默认 %APPDATA%\crosshid），或用 CROSSHID_DATA_DIR 指定数据目录。
'@ | Set-Content (Join-Path $stage 'README.txt') -Encoding UTF8

$zip = Join-Path $OutRoot "CrossHid-NSH-$version-win-x64.zip"
if (Test-Path $zip) { Remove-Item -LiteralPath $zip -Force }
Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip -CompressionLevel Optimal
Write-Host "便携 zip: $zip" -ForegroundColor Green

if (-not $SkipInstaller) {
    Write-Host '== 4/4 生成 NSIS 安装程序 ==' -ForegroundColor Cyan
    $makensis = Get-Command makensis -ErrorAction SilentlyContinue
    $makensisPath = if ($makensis) { $makensis.Source } else { 'C:\Program Files (x86)\NSIS\Bin\makensis.exe' }
    if (-not (Test-Path $makensisPath)) { throw '找不到 makensis.exe（NSIS）' }
    $installer = Join-Path $OutRoot "CrossHid-NSH-Setup-$version.exe"
    if (Test-Path $installer) { Remove-Item -LiteralPath $installer -Force }
    & $makensisPath "/DAPP_SRC=$stage" "/DOUT_FILE=$installer" "/DAPP_VERSION=$version" (Join-Path $PSScriptRoot 'installer.nsi')
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path $installer)) { throw 'makensis 失败' }
    Write-Host "安装程序: $installer" -ForegroundColor Green
}

Write-Host "完成：$stage" -ForegroundColor Green
