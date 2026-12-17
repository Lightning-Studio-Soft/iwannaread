# The mini games on a real Windows desktop: each game runs in autoplay (no
# input is injected at all), its window is captured only where the test's own
# windows are all that shows, and its log says what it put on screen.
#
# It must run in the logged-in user's session (programs started over SSH have
# no desktop): start it with spikes/win32-overlay/scripts/windows-session.ps1.
# The PC is a person's desktop (agent-notes/machines.md "Windows test machine"): it does
# not start if the desktop was used in the last minute (-Force overrides), and
# each game runs about half a minute.
#
#   powershell -File windows-desktop.ps1 -Bin DIR -Probe iwr-w32-probe.exe -Run OUT [-Force]
#
# Writes OUT\checks.txt (PASS / FAIL / INFO lines), OUT\<game>.jsonl (the game's
# log), OUT\<game>-NN.bmp captures, and OUT\done.txt at the end.
param([Parameter(Mandatory)][string]$Bin, [Parameter(Mandatory)][string]$Probe,
      [Parameter(Mandatory)][string]$Run, [switch]$Force)
$ErrorActionPreference = 'Continue'
# The probe counts only its own programs as the test's; the games are too.
$env:IWR_PROBE_OURS = 'iwr-novel,iwr-rhythm'
New-Item -ItemType Directory -Force $Run | Out-Null
$checks = "$Run\checks.txt"
Set-Content $checks -Value $null
function Info($m) { "INFO $m" | Add-Content $checks }
function Check($name, [scriptblock]$cond) {
  $ok = $false
  try { $ok = [bool](& $cond) } catch {}
  if ($ok) { "PASS $name" | Add-Content $checks } else { "FAIL $name" | Add-Content $checks }
}
function ProbeJson { $o = & $Probe @args 2>$null; try { $o | Out-String | ConvertFrom-Json } catch { $null } }
function Finish($why) { "$why" | Set-Content "$Run\done.txt"; exit 0 }

$idle = ProbeJson idle
if (-not $Force -and $idle.idle_ms -lt 60000) {
  "FAIL fatal: someone used this desktop $([int]($idle.idle_ms / 1000)) s ago; not starting (pass -Force)" | Add-Content $checks
  Finish 'fatal'
}
$os = Get-CimInstance Win32_OperatingSystem
Info "Windows: $($os.Caption) build $($os.BuildNumber)"

# The window with this title: its rect from the probe's z-order list (physical
# pixels), shrunk by 12 px all round to stay off DWM's invisible borders.
function GameRect($title) {
  $w = ProbeJson windows
  foreach ($x in $w.windows) {
    if ($x.window.title -eq $title) {
      $r = $x.rect
      return @(($r[0] + 12), ($r[1] + 12), ($r[2] - 24), ($r[3] - 24))
    }
  }
  return $null
}

$games = @(
  @{ name = 'novel'; exe = 'iwr-novel.exe'; title = 'iwr-novel-windows';
     args = '--autoplay --tour --speed 2 --cps 40' },
  @{ name = 'rhythm'; exe = 'iwr-rhythm.exe'; title = 'iwr-rhythm-windows';
     args = '--autoplay --song 1' }
)
foreach ($g in $games) {
  $log = "$Run\$($g.name).jsonl"
  Remove-Item -Force -ErrorAction SilentlyContinue $log
  $argString = "$($g.args) --title $($g.title) --size 1280x800 --log `"$log`""
  $psi = New-Object System.Diagnostics.ProcessStartInfo "$Bin\$($g.exe)", $argString
  $psi.UseShellExecute = $false
  $proc = [System.Diagnostics.Process]::Start($psi)
  $shots = 0
  foreach ($t in 6, 14, 24) {
    while (((Get-Date) - $proc.StartTime).TotalSeconds -lt $t -and -not $proc.HasExited) { Start-Sleep -Milliseconds 250 }
    if ($proc.HasExited) { break }
    $r = GameRect $g.title
    if ($null -eq $r) { Info "$($g.name) at $t s: no window titled $($g.title)"; continue }
    $cov = ProbeJson covered $r[0] $r[1] $r[2] $r[3]
    if ($cov.covered -eq $true) {
      $null = ProbeJson capture $r[0] $r[1] $r[2] $r[3] "$Run\$($g.name)-$t.bmp"
      $shots++
    } else {
      Info "$($g.name) at $t s: capture skipped, a window that is not the test's shows over it ($($cov.foreign) of $($cov.points) points)"
    }
  }
  Check "$($g.name): the window opened and the game ran 24 s" { -not $proc.HasExited }
  if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -Force }
  Start-Sleep 1
  $events = @(Get-Content $log -ErrorAction SilentlyContinue | ForEach-Object { try { $_ | ConvertFrom-Json } catch {} })
  $shown = @($events | Where-Object { $_.event -eq 'text_shown' -or $_.event -eq 'text_complete' })
  $screens = @($events | Where-Object { $_.event -eq 'screen' } | ForEach-Object { $_.screen } | Select-Object -Unique)
  Info "$($g.name): $($events.Count) log events, $($shown.Count) texts shown, screens: $($screens -join ', '), $shots captures"
  Check "$($g.name): it logged texts it put on screen, with their reference English" {
    ($shown.Count -gt 5) -and (@($shown | Where-Object { $_.en }).Count -gt 0) }
  Check "$($g.name): its log is stamped on QueryPerformanceCounter (the shared clock)" {
    @($events | Where-Object { $_.mono_ns -gt 0 }).Count -eq $events.Count }
}
Finish 'done'
