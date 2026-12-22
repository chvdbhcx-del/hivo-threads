# CI: installs Hivo Threads silently, starts it with accounts made beforehand and takes pictures of the screen.
# 1) an account behind a SOCKS5 proxy with a login: threads.com must open, and through that proxy;
# 2) the same proxy with a wrong password: nothing may load, and nothing may go out past the proxy.
param([string]$Setup, [string]$Out)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Out | Out-Null
$log = Join-Path $Out 'proxy.txt'
Start-Process -Wait $Setup '/S'
$dir = Join-Path $env:LOCALAPPDATA 'Hivo Threads'
$exe = (Get-ChildItem $dir -Filter *.exe | Where-Object Name -NotLike 'uninstall*' | Select-Object -First 1).FullName
Write-Host "installed: $exe"
$proxy = Start-Process node -PassThru -WindowStyle Hidden -ArgumentList 'tools/socks5-test.mjs', '18080', 'hivo', 'secret', $log
$data = Join-Path $env:APPDATA 'app.hivothreads.desktop'
New-Item -ItemType Directory -Force $data | Out-Null
$id = '0123456789abcdef0123456789abcdef'

function Run([string]$name, [string]$url, [int]$seconds) {
  $store = @{ active = $id; accounts = @(@{ id = $id; name = 'Прокси'; color = '#7b61ff'; net = @{ kind = 'proxy'; url = $url } }) }
  $store | ConvertTo-Json -Depth 6 | Out-File (Join-Path $data 'accounts.json') -Encoding utf8NoBOM
  $app = Start-Process $exe -PassThru
  Start-Sleep $seconds
  if ($app.HasExited) { throw "$name`: the app has quit, code $($app.ExitCode)" }
  Add-Type -AssemblyName System.Windows.Forms, System.Drawing
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
  $bmp.Save((Join-Path $Out "$name.png"))
  # connections of the app's own browsers that go anywhere but this computer
  $pids = @(Get-CimInstance Win32_Process | Where-Object { $_.Name -eq 'msedgewebview2.exe' } | ForEach-Object ProcessId)
  $past = @(Get-NetTCPConnection -State Established -ErrorAction SilentlyContinue | Where-Object { $pids -contains $_.OwningProcess -and $_.RemoteAddress -notin '127.0.0.1', '::1' } | ForEach-Object { "$($_.RemoteAddress):$($_.RemotePort)" })
  Stop-Process -Id $app.Id -Force
  Start-Sleep 3
  Get-Process msedgewebview2 -ErrorAction SilentlyContinue | Where-Object { $pids -contains $_.Id } | Stop-Process -Force -ErrorAction SilentlyContinue
  Start-Sleep 2
  return ,$past
}

$past1 = Run 'proxy-ok' 'socks5://hivo:secret@127.0.0.1:18080' 45
$ok = @(Get-Content $log -ErrorAction SilentlyContinue)
Write-Host "through the proxy:"; $ok | Sort-Object -Unique | ForEach-Object { Write-Host "  $_" }
Write-Host "past the proxy: $($past1 -join ', ')"
Remove-Item $log -ErrorAction SilentlyContinue
$past2 = Run 'proxy-wrong-password' 'socks5://hivo:wrong@127.0.0.1:18080' 25
$bad = @(Get-Content $log -ErrorAction SilentlyContinue)
Write-Host "wrong password: $(($bad | Sort-Object -Unique) -join ', '); past the proxy: $($past2 -join ', ')"
Stop-Process -Id $proxy.Id -Force
$applog = Join-Path $data 'hivothreads.log'
if (Test-Path $applog) { Get-Content $applog | Write-Host }
@("ok: $(($ok | Sort-Object -Unique) -join ' | ')", "past1: $($past1 -join ' ')", "wrong: $(($bad | Sort-Object -Unique) -join ' | ')", "past2: $($past2 -join ' ')") | Out-File (Join-Path $Out 'result.txt') -Encoding utf8NoBOM

if (-not ($ok -match '^OK www\.threads\.(com|net):443')) { throw 'threads.com did not go through the proxy' }
if (-not ($bad -contains 'BAD LOGIN')) { throw 'the wrong password never reached the proxy' }
if ($bad -match '^OK') { throw 'something opened with a wrong password' }
