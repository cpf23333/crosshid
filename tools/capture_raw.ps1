param(
    [int]$Duration = 180,
    [int]$Hub = 2,
    [string]$Out = 'D:\code\crosshid\out\usb-capture.pcap'
)
$exe = 'C:\Program Files\USBPcap\USBPcapCMD.exe'
try { Start-Service USBPcap -ErrorAction Stop } catch {}
Remove-Item $Out -Force -ErrorAction SilentlyContinue
$p = Start-Process -FilePath $exe `
    -ArgumentList @('-d', "\\.\USBPcap$Hub", '-o', $Out, '-A', '-b', '4096', '--inject-descriptors') `
    -PassThru -WindowStyle Hidden
Start-Sleep -Milliseconds 800
if ($p.HasExited) { "capture failed code=$($p.ExitCode)"; exit 1 }
"capturing ${Duration}s -> $Out"
$sw = [Diagnostics.Stopwatch]::StartNew()
while ($sw.Elapsed.TotalSeconds -lt $Duration) { Start-Sleep -Seconds 20 }
Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
Start-Sleep -Seconds 2
$sz = if (Test-Path $Out) { (Get-Item $Out).Length } else { 0 }
"done size=$([math]::Round($sz/1KB,1)) KB"
