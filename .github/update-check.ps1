# CI: installs an older release, starts it, presses «Установить» on the rail and in the dialog as a person would
# (UI Automation), and waits until the app has replaced itself with the newest release and is running again.
param([string]$Setup, [int]$From, [int]$To)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$A = [System.Windows.Automation.AutomationElement]
Start-Process -Wait $Setup '/S'
$dir = Join-Path $env:LOCALAPPDATA 'Hivo Threads'
$exe = (Get-ChildItem $dir -Filter *.exe | Where-Object Name -NotLike 'uninstall*' | Select-Object -First 1).FullName
$before = (Get-FileHash $exe).Hash
$data = Join-Path $env:APPDATA 'app.hivothreads.desktop'
New-Item -ItemType Directory -Force $data | Out-Null
$id = '0123456789abcdef0123456789abcdef'
@{ active = $id; accounts = @(@{ id = $id; name = 'Обновление'; color = '#7b61ff' }) } | ConvertTo-Json -Depth 6 | Out-File (Join-Path $data 'accounts.json') -Encoding utf8NoBOM
$app = Start-Process $exe -PassThru
Write-Host "started $exe, process $($app.Id)"

function Names {
  $c = New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)
  $w = $A::RootElement.FindAll('Children', [System.Windows.Automation.Condition]::TrueCondition) | Where-Object { $_.Current.ProcessId -eq $app.Id }
  @($w | ForEach-Object { $_.FindAll('Descendants', $c) } | ForEach-Object { $_ })
}
function Press([scriptblock]$match, [int]$seconds) {
  $end = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $end) {
    $b = @(Names | Where-Object { & $match $_.Current.Name }) | Select-Object -First 1
    if ($b) {
      Write-Host "press: $($b.Current.Name)"
      $b.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
      return
    }
    Start-Sleep 2
  }
  Write-Host "buttons: $((Names | ForEach-Object { $_.Current.Name }) -join ' | ')"
  throw "no button to press: $match"
}
Press { param($n) $n -like 'Установить обновление *' } 120
Press { param($n) $n -eq 'Установить' } 30

$end = (Get-Date).AddSeconds(180)
$done = $false
while ((Get-Date) -lt $end) {
  Start-Sleep 3
  $now = Get-Process | Where-Object { $_.Path -eq $exe -and $_.Id -ne $app.Id }
  if ($now -and (Get-Process -Id $app.Id -ErrorAction SilentlyContinue) -eq $null -and (Get-FileHash $exe).Hash -ne $before) { $done = $true; break }
}
if (-not $done) {
  Write-Host "buttons: $((Names | ForEach-Object { $_.Current.Name }) -join ' | ')"
  throw 'the app did not replace itself and start again'
}
Start-Sleep 10
if (-not (Get-Process | Where-Object { $_.Path -eq $exe })) { throw 'the new version has quit' }
if ((Get-Content (Join-Path $data 'accounts.json') -Raw) -notmatch $id) { throw 'the account is gone' }
Write-Host "::notice::updated from build $From to build $To; the app runs again and the account is kept"
