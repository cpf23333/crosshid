<#
.SYNOPSIS
    一键 USB 抓包 + 自动分析（需要管理员）

.DESCRIPTION
    1. 确保 USBPcap 驱动已启动，并执行 -I 初始化 USB3.0 支持
    2. 探测可用的根集线器；一个都没有就提示重启（USBPcap 是 USB 类过滤器，
       装完后必须重启一次才能挂上）
    3. 显示操作清单并倒计时，然后开始抓包
    4. 抓完自动调用 crosshid pcap 分析

.EXAMPLE
    # 右键 PowerShell -> 以管理员身份运行
    powershell -ExecutionPolicy Bypass -File D:\code\crosshid\tools\capture_usb.ps1
#>
param(
    [int]$Duration = 90,
    [int]$Warmup = 15,
    [string]$OutDir = 'D:\code\crosshid\out',
    [int]$MaxHubs = 4,
    [string]$CrossHid = ''
)

$ErrorActionPreference = 'Continue'
$exe = 'C:\Program Files\USBPcap\USBPcapCMD.exe'
if (-not $CrossHid) {
    foreach ($cand in @(
        (Join-Path $PSScriptRoot '..\target\release\crosshid-cli.exe'),
        (Join-Path $PSScriptRoot '..\target\debug\crosshid-cli.exe')
    )) {
        if (Test-Path $cand) { $CrossHid = (Resolve-Path $cand).Path; break }
    }
}

function Fail($msg, $code = 1) {
    Write-Host ''
    Write-Host "[X] $msg" -ForegroundColor Red
    try { Stop-Transcript | Out-Null } catch {}
    Write-Host ''
    Write-Host '按任意键关闭...' -ForegroundColor DarkGray
    $null = $Host.UI.RawUI.ReadKey('NoEcho,IncludeKeyDown')
    exit $code
}

# ---------------- 管理员检查 ----------------
$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
           ).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    Write-Host '[X] 需要管理员权限。' -ForegroundColor Red
    Write-Host "    右键 PowerShell -> 以管理员身份运行，再执行：" -ForegroundColor Yellow
    Write-Host "    powershell -ExecutionPolicy Bypass -File `"$PSCommandPath`"" -ForegroundColor Gray
    exit 1
}
if (-not (Test-Path $exe)) { Fail "找不到 $exe，请先安装 USBPcap" }

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
try { Start-Transcript -Path (Join-Path $OutDir "capture-$stamp.log") -Force | Out-Null } catch {}

# ---------------- 驱动准备 ----------------
Write-Host '──────────────────────────────────────────────' -ForegroundColor DarkCyan
Write-Host ' 步骤 1/4  准备 USBPcap 驱动' -ForegroundColor Cyan
Write-Host '──────────────────────────────────────────────' -ForegroundColor DarkCyan
try { Start-Service USBPcap -ErrorAction Stop } catch {}
Write-Host ("  驱动状态: " + (Get-Service USBPcap).Status) -ForegroundColor Gray
& $exe -I 2>&1 | ForEach-Object { "  $_" }

# ---------------- 探测根集线器 ----------------
Write-Host ''
Write-Host '──────────────────────────────────────────────' -ForegroundColor DarkCyan
Write-Host ' 步骤 2/4  探测根集线器' -ForegroundColor Cyan
Write-Host '──────────────────────────────────────────────' -ForegroundColor DarkCyan

$hubs = @()
foreach ($i in 1..$MaxHubs) {
    $probeOut = Join-Path $OutDir "probe-$stamp-$i.pcap"
    $probeErr = Join-Path $OutDir "probe-$stamp-$i.err.txt"
    Remove-Item $probeOut, $probeErr -Force -ErrorAction SilentlyContinue
    $p = Start-Process -FilePath $exe -ArgumentList @('-d', "\\.\USBPcap$i", '-o', $probeOut, '-A') `
        -PassThru -RedirectStandardError $probeErr -RedirectStandardOutput 'NUL' -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 1200
    if ($p -and -not $p.HasExited) {
        Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
        $hubs += $i
        Write-Host "  USBPcap$i : 可用" -ForegroundColor Green
    }
    else {
        Write-Host "  USBPcap$i : 不可用" -ForegroundColor DarkGray
    }
    Remove-Item $probeOut, $probeErr -Force -ErrorAction SilentlyContinue
}

if ($hubs.Count -eq 0) {
    Write-Host ''
    Write-Host '  USBPcap 驱动已安装，但还没有创建任何根集线器控制设备。' -ForegroundColor Yellow
    Write-Host '  这是正常现象：USBPcap 是 USB 类的 ClassFilter，装完后' -ForegroundColor Yellow
    Write-Host '  必须重启一次系统，过滤器才会挂到根集线器上。' -ForegroundColor Yellow
    Fail '请重启电脑，然后重新运行本脚本。' 3
}
Write-Host ("  将抓取: " + ($hubs | ForEach-Object { "USBPcap$_" }) -join ', ') -ForegroundColor Gray

# ---------------- 操作清单 ----------------
Clear-Host
Write-Host '================================================================' -ForegroundColor DarkCyan
Write-Host '  USB 抓包 - 雷柏 VT9 PRO / 狼途 T88' -ForegroundColor White
Write-Host '================================================================' -ForegroundColor DarkCyan
Write-Host ''
Write-Host "  抓取 $Duration 秒。现在先把两个官方软件打开并确认识别到设备：" -ForegroundColor White
Write-Host ''
Write-Host '    1.  A HUB.exe         C:\Program Files\A HUB' -ForegroundColor Gray
Write-Host '    2.  DeviceDriver.exe  C:\Program Files (x86)\T88 Driver' -ForegroundColor Gray
Write-Host ''
Write-Host '  抓包开始后按这个节奏操作：' -ForegroundColor White
Write-Host ''
Write-Host '    00-15s   A HUB -> 点进「电量」页面，停住' -ForegroundColor Gray
Write-Host '    15-30s   A HUB -> DPI 依次设成 800 / 1600 / 3200' -ForegroundColor Gray
Write-Host '    30-45s   切到 T88 Driver -> 进入它的连接/电量页面' -ForegroundColor Gray
Write-Host '    45-60s   T88 -> 亮度调高再调低' -ForegroundColor Gray
Write-Host '    60-75s   T88 -> 换一个灯效' -ForegroundColor Gray
Write-Host '    75-90s   手离开，保持基线' -ForegroundColor Gray
Write-Host ''
Write-Host '  ⚠ 期间不要拔插设备、不要关软件' -ForegroundColor Red
Write-Host ''

for ($t = $Warmup; $t -gt 0; $t--) {
    Write-Host ("`r  准备中... {0,2} 秒" -f $t) -NoNewline -ForegroundColor DarkYellow
    Start-Sleep -Seconds 1
}
Write-Host ''

# ---------------- 抓包 ----------------
Write-Host ''
Write-Host '──────────────────────────────────────────────' -ForegroundColor DarkCyan
Write-Host ' 步骤 3/4  抓包中' -ForegroundColor Cyan
Write-Host '──────────────────────────────────────────────' -ForegroundColor DarkCyan

$procs = @()
$files = @()
foreach ($i in $hubs) {
    $out = Join-Path $OutDir "usb-hub$i-$stamp.pcap"
    $p = Start-Process -FilePath $exe `
        -ArgumentList @('-d', "\\.\USBPcap$i", '-o', $out, '-A', '-b', '8388608', '--inject-descriptors') `
        -PassThru -WindowStyle Hidden -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 400
    if ($p -and -not $p.HasExited) {
        $procs += $p
        $files += $out
    }
}

if ($procs.Count -eq 0) { Fail '抓包进程没能启动。' 4 }

$host.UI.RawUI.WindowTitle = 'USB 抓包中'
for ($elapsed = 0; $elapsed -lt $Duration; $elapsed++) {
    $left = $Duration - $elapsed
    $filled = [int](($elapsed / $Duration) * 36)
    $bar = ('#' * $filled).PadRight(36, '-')
    $phase = if ($elapsed -lt 15) { 'A HUB 电量页' }
             elseif ($elapsed -lt 30) { 'A HUB 改 DPI' }
             elseif ($elapsed -lt 45) { 'T88 连接页' }
             elseif ($elapsed -lt 60) { 'T88 亮度' }
             elseif ($elapsed -lt 75) { 'T88 灯效' }
             else { '保持基线' }
    Write-Host ("`r  [{0}] {1,3}s  ← {2,-14}" -f $bar, $left, $phase) -NoNewline -ForegroundColor Cyan
    Start-Sleep -Seconds 1
}
Write-Host ''

foreach ($p in $procs) { if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue } }
Start-Sleep -Seconds 3
$host.UI.RawUI.WindowTitle = 'USB 抓包完成'

Write-Host ''
Write-Host '──────────────────────────────────────────────' -ForegroundColor DarkCyan
Write-Host ' 步骤 4/4  结果' -ForegroundColor Cyan
Write-Host '──────────────────────────────────────────────' -ForegroundColor DarkCyan
$captured = @()
foreach ($f in $files) {
    if (Test-Path $f) {
        $kb = [math]::Round((Get-Item $f).Length / 1KB, 1)
        Write-Host ("  {0,-40} {1,9} KB" -f (Split-Path $f -Leaf), $kb) -ForegroundColor Green
        if ($kb -gt 1) { $captured += $f }
    }
}
if ($captured.Count -eq 0) {
    Fail '抓包文件都是空的。可能没有 USB 流量，或驱动仍未正常工作。' 5
}

Write-Host ''
Write-Host '  ── 初步分析 ──' -ForegroundColor White
if ($CrossHid -and (Test-Path $CrossHid)) {
    foreach ($f in $captured) {
        Write-Host ''
        Write-Host "  >> $(Split-Path $f -Leaf)" -ForegroundColor Magenta
        & $CrossHid pcap --file $f --limit 30 2>&1 | ForEach-Object { "  $_" }
    }
}
else {
    Write-Host "  没找到 crosshid-cli.exe，跳过自动分析。" -ForegroundColor DarkYellow
    Write-Host "  手动执行: crosshid pcap --file <pcap 文件>" -ForegroundColor Gray
}

Write-Host ''
try { Stop-Transcript | Out-Null } catch {}
Write-Host ' 完成。请回到对话里告诉我，我来做深入分析。' -ForegroundColor White
Write-Host '按任意键关闭...' -ForegroundColor DarkGray
$null = $Host.UI.RawUI.ReadKey('NoEcho,IncludeKeyDown')

