# S6 on real Windows: run a PowerShell script on the logged-in desktop.
# Programs started over SSH live in session 0, which has no desktop, so the
# script is started by a one-shot scheduled task that runs interactively (/IT)
# in the user's session, through wscript so no console window appears. Waits
# until the script writes DONE_FILE (or TIMEOUT seconds), then removes the task.
#   powershell -File windows-session.ps1 -Script X.ps1 -Done DONE_FILE [-Timeout S] [-ScriptArgs '...']
param([Parameter(Mandatory)][string]$Script, [Parameter(Mandatory)][string]$Done,
      [int]$Timeout = 900, [string]$ScriptArgs = '')
$ErrorActionPreference = 'Stop'
Remove-Item -Force -ErrorAction SilentlyContinue $Done
$dir = Split-Path -Parent $Done
New-Item -ItemType Directory -Force $dir | Out-Null
$vbs = Join-Path $dir 'launch.vbs'
$cmd = 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "' + $Script + '" ' + $ScriptArgs
# A VBScript string literal doubles its quotes.
$lit = $cmd -replace '"', '""'
'CreateObject("WScript.Shell").Run "' + $lit + '", 0, False' | Set-Content -Encoding ASCII $vbs
$task = "iwr-s6-session"
schtasks /create /tn $task /tr "wscript.exe //B //Nologo `"$vbs`"" /sc once /st 23:59 /it /f | Out-Null
schtasks /run /tn $task | Out-Null
$end = (Get-Date).AddSeconds($Timeout)
while (-not (Test-Path $Done) -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 500 }
schtasks /delete /tn $task /f | Out-Null
if (Test-Path $Done) { Get-Content $Done; exit 0 }
"timeout after $Timeout s waiting for $Done"
exit 1
