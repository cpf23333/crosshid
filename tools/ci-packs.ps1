<#
.SYNOPSIS
    离线设备包门禁：固定设备库 commit → 构建（含 fixtures）→ verify + replay。

.DESCRIPTION
    读取仓库根目录 devices.lock：
      * 未指定 -DevicesSrc 时，把 pin 的公开设备库 commit 取到系统临时目录
        （如 %TEMP%\crosshid-ci-devices-src），不放在 Cargo 的 target/ 下，避免被 rust-cache 连工作树一起缓存恢复；
      * 校验工作区干净且 HEAD 等于 lock 的 commit；
      * 用 crosshid build --with-fixtures 构建到临时数据目录；
      * 校验生成的 devices.lock，并对每个包的**全部** pcap 一起跑 verify/replay。

    本地复现：
      pwsh tools/ci-packs.ps1 -DevicesSrc ..\crosshid-devices

    CI 直接运行：
      pwsh tools/ci-packs.ps1
#>
[CmdletBinding()]
param(
    [string]$DevicesSrc = '',
    [string]$DataDir = '',
    [string]$CliPath = '',
    [string]$LockPath = ''
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $root

if (-not $LockPath) { $LockPath = Join-Path $root 'devices.lock' }
if (-not (Test-Path -LiteralPath $LockPath)) { throw "缺少设备库 pin 文件: $LockPath" }
$raw = Get-Content -LiteralPath $LockPath -Raw

function Get-LockString([string]$name) {
    $m = [regex]::Match($raw, "(?m)^$name\s*=\s*`"([^`"]+)`"")
    if (-not $m.Success) { throw "devices.lock 缺少 $name" }
    $m.Groups[1].Value
}

$schemaText = [regex]::Match($raw, '(?m)^schema\s*=\s*(\d+)').Groups[1].Value
if ($schemaText -ne '1') { throw "devices.lock schema 不是 1: '$schemaText'" }
$repository = Get-LockString 'repository'
$commit = Get-LockString 'commit'
$releaseTag = ''
$tagMatch = [regex]::Match($raw, '(?m)^release_tag\s*=\s*"([^"]+)"')
if ($tagMatch.Success) { $releaseTag = $tagMatch.Groups[1].Value }
if ($commit -notmatch '^[0-9a-f]{40}$') { throw "devices.lock commit 不是 40 位 SHA: $commit" }

# 解析 [replay."<pack>"] vars = ["k=v", ...]
$replay = @{}
$current = $null
foreach ($line in ($raw -split "`r?`n")) {
    if ($line -match '^\s*\[replay\."([^"]+)"\]\s*$') {
        $current = $Matches[1]
        $replay[$current] = @()
        continue
    }
    if ($line -match '^\s*\[') {
        $current = $null
        continue
    }
    if ($current -and $line -match '^\s*vars\s*=\s*\[(.*)\]\s*$') {
        $vals = [regex]::Matches($Matches[1], '"([^"]+)"') |
            ForEach-Object { $_.Groups[1].Value }
        $replay[$current] = @($vals)
    }
}
if ($replay.Count -eq 0) { throw 'devices.lock 没有 [replay."<pack>"] 条目' }

if (-not $DevicesSrc) {
    # Keep this checkout outside the Cargo target directory: rust-cache caches
    # target/ and restoring a cached .git working tree can leave untracked build
    # artifacts inside it, failing the clean-worktree gate below.
    $tempParent = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [System.IO.Path]::GetTempPath() }
    $DevicesSrc = Join-Path $tempParent 'crosshid-ci-devices-src'
    if (-not (Test-Path -LiteralPath (Join-Path $DevicesSrc '.git'))) {
        if (Test-Path -LiteralPath $DevicesSrc) {
            throw "缓存目录 $DevicesSrc 已存在但不是 git 仓库；请移除它后重试"
        }
        $parent = Split-Path -Parent $DevicesSrc
        if (-not (Test-Path -LiteralPath $parent)) {
            New-Item -ItemType Directory -Force -Path $parent | Out-Null
        }
        & git clone --no-checkout --filter=blob:none "https://github.com/$repository.git" $DevicesSrc
        if ($LASTEXITCODE -ne 0) { throw "clone 设备库失败: $repository" }
    }
    $url = if ($repository -match '^https?://') { $repository } else { "https://github.com/$repository.git" }
    & git -C $DevicesSrc remote set-url origin $url
    & git -C $DevicesSrc fetch --depth 1 origin $commit
    if ($LASTEXITCODE -ne 0) { throw "fetch 设备库 commit 失败: $commit" }
    & git -C $DevicesSrc checkout --detach --force $commit
    if ($LASTEXITCODE -ne 0) { throw "checkout 设备库 commit 失败: $commit" }
}

$DevicesSrc = [System.IO.Path]::GetFullPath($DevicesSrc)
if (-not (Test-Path -LiteralPath (Join-Path $DevicesSrc '.git'))) {
    throw "DevicesSrc 不是 git 仓库: $DevicesSrc"
}
$head = (& git -C $DevicesSrc rev-parse HEAD).Trim()
if ($LASTEXITCODE -ne 0 -or $head -ne $commit) {
    throw "设备库 HEAD=$head 与 devices.lock commit=$commit 不一致"
}
$dirty = @(& git -C $DevicesSrc status --porcelain)
if ($dirty.Count -gt 0) {
    throw "设备库工作区有未提交/未跟踪改动，不能用门禁验证：`n$($dirty -join "`n")"
}
Write-Host "设备库 pin: $repository @ $commit$(if ($releaseTag) { " ($releaseTag)" })"

if (-not $DataDir) { $DataDir = Join-Path $root 'target\ci-packs-data' }
$DataDir = [System.IO.Path]::GetFullPath($DataDir)
$devicesDir = Join-Path $DataDir 'devices'
if (Test-Path -LiteralPath $devicesDir) {
    Remove-Item -LiteralPath $devicesDir -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $DataDir | Out-Null

Write-Host '== 构建设备包（含 fixtures）'
& cargo run --quiet -p crosshid --bin crosshid-cli -- build --src $DevicesSrc --out $devicesDir --with-fixtures
if ($LASTEXITCODE -ne 0) { throw 'crosshid build 失败' }

if (-not $CliPath) { $CliPath = Join-Path $root 'target\debug\crosshid-cli.exe' }
$CliPath = [System.IO.Path]::GetFullPath($CliPath)
if (-not (Test-Path -LiteralPath $CliPath)) { throw "找不到 crosshid CLI: $CliPath" }

$generatedLock = Join-Path $devicesDir 'devices.lock'
if (-not (Test-Path -LiteralPath $generatedLock)) { throw "构建未生成 $generatedLock" }
$generatedText = Get-Content -LiteralPath $generatedLock -Raw
$generatedCommit = [regex]::Match($generatedText, '(?m)^devices_repo_commit\s*=\s*"([^"]+)"').Groups[1].Value
if ($generatedCommit -ne $commit) {
    throw "构建写入的 devices_repo_commit=$generatedCommit 与 pin commit=$commit 不一致"
}

$env:CROSSHID_DATA_DIR = $DataDir
Write-Host '== 校验生成的 devices.lock'
& $CliPath lock --check --devices $devicesDir
if ($LASTEXITCODE -ne 0) { throw 'crosshid lock --check 失败' }

$builtPacks = @(Get-ChildItem -LiteralPath $devicesDir -Directory |
    Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName 'device.toml') } |
    Select-Object -ExpandProperty Name | Sort-Object)
$expectedPacks = @($replay.Keys | Sort-Object)
$diff = @(Compare-Object -ReferenceObject $expectedPacks -DifferenceObject $builtPacks)
if ($diff.Count -gt 0) {
    throw "构建出的设备包集合与 devices.lock 的 [replay] 不一致`: expected=$($expectedPacks -join ',') built=$($builtPacks -join ',')"
}

foreach ($pack in $expectedPacks) {
    $packDir = Join-Path $devicesDir $pack
    $fixtures = @(Get-ChildItem -LiteralPath (Join-Path $packDir 'fixtures') -Filter '*.pcap' -File -ErrorAction SilentlyContinue | Sort-Object Name)
    if ($fixtures.Count -eq 0) { throw "$pack 没有 pcap fixtures，无法做离线门禁" }
    $fixtureArgs = @()
    foreach ($f in $fixtures) { $fixtureArgs += '--fixture'; $fixtureArgs += $f.FullName }
    $replayArgs = @()
    foreach ($v in $replay[$pack]) { $replayArgs += '--var'; $replayArgs += $v }

    Write-Host "== verify $pack（$($fixtures.Count) 个 fixtures）"
    & $CliPath verify --pack $packDir @fixtureArgs
    if ($LASTEXITCODE -ne 0) { throw "verify 失败: $pack" }

    Write-Host "== replay $pack"
    & $CliPath replay --pack $packDir @fixtureArgs @replayArgs
    if ($LASTEXITCODE -ne 0) { throw "replay 失败: $pack" }
}

Write-Host "OK: 设备库 $commit 的 $($expectedPacks.Count) 个包 verify + replay 全部通过"
