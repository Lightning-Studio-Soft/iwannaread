# S7 on real Windows, part 2: does a fullscreen flip-model game keep
# independent flip with the iced overlay on top (PresentMon), and does
# WDA_EXCLUDEFROMCAPTURE hold against Windows.Graphics.Capture and DXGI desktop
# duplication? See docs/spikes/S7-win32-iced.md, "PresentMon and capture
# exclusion". Started by scripts/presentmon.sh from Linux through
# spikes/win32-overlay/scripts/windows-session.ps1 (programs started over SSH
# have no desktop):
#
#   powershell -File presentmon.ps1 -Run DIR -PresentMon EXE [-Monitor N] [-Seconds S] [-Force]
#
#   -Run         RUN\bin holds iwr-s7-overlay.exe, iwr-s7-capture.exe,
#                iwr-w32-game.exe, iwr-w32-probe.exe and iwr-novel.exe;
#                logs, CSVs, checks and captures go to RUN
#   -PresentMon  the PresentMon console exe (a pinned release, not installed)
#   -Monitor     the monitor (EnumDisplayMonitors index); default: the primary
#   -Seconds     the length of each PresentMon recording (default 10)
#   -Force       run even if someone used the desktop in the last 60 s
#
# This runs on a person's desktop: the test's windows cover one monitor for
# about two minutes, nothing is clicked or captured until they are all that
# shows there, and every injected click goes through `iwr-w32-probe input`,
# which refuses to click anything but the test's own programs. PresentMon
# records only the test's two processes (--process_name), and the capture tool
# writes only crops that `iwr-w32-probe covered` passed.
#
# Writes RUN\checks.txt, RUN\pm-<case>.csv and .log, RUN\capture-*.json,
# RUN\overlay.jsonl, RUN\novel.jsonl, RUN\game-GAME.jsonl, RUN\shots\*.bmp,
# RUN\done.txt.
param([Parameter(Mandatory)][string]$Run, [Parameter(Mandatory)][string]$PresentMon,
      [int]$Monitor = -1, [int]$Seconds = 10, [switch]$Force)
$ErrorActionPreference = 'Continue'
$env:IWR_PROBE_OURS = 'iwr-s7,iwr-novel'
$bin = "$Run\bin"
$probeExe = "$bin\iwr-w32-probe.exe"
$ovExe = "$bin\iwr-s7-overlay.exe"
$capExe = "$bin\iwr-s7-capture.exe"
$ovLog = "$Run\overlay.jsonl"
$checks = "$Run\checks.txt"
New-Item -ItemType Directory -Force "$Run\shots" | Out-Null
Remove-Item -Force -ErrorAction SilentlyContinue $checks, "$Run\done.txt", "$Run\*.jsonl", "$Run\*.csv", "$Run\pm-*.log", "$Run\capture-*.json", "$Run\driver.log", "$Run\ctl.log", "$Run\shots\*"
Set-Content $checks -Value $null

function Log($m) { "$(Get-Date -Format 'HH:mm:ss.fff') $m" | Add-Content "$Run\driver.log" }
function Info($m) { "INFO $m" | Add-Content $checks; Log "INFO $m" }
function Check($name, [scriptblock]$cond) {
  $ok = $false
  try { $ok = [bool](& $cond) } catch { Log "check error: $_" }
  if ($ok) { "PASS $name" | Add-Content $checks; Log "PASS $name" }
  else { "FAIL $name" | Add-Content $checks; Log "FAIL $name" }
}
function Finish($why) {
  Log "finish: $why"
  Get-Process iwr-s7-overlay, iwr-w32-game, iwr-novel, iwr-s7-capture -ErrorAction SilentlyContinue | Stop-Process -Force
  Get-Process | Where-Object { $_.Path -eq $PresentMon } | Stop-Process -Force -ErrorAction SilentlyContinue
  "$why" | Set-Content "$Run\done.txt"
  exit 0
}
function Fatal($m) {
  "FAIL fatal: $m" | Add-Content $checks
  Log "FATAL $m"
  Finish "fatal: $m"
}
function Probe {
  $out = & $probeExe @args 2>> "$Run\probe.err"
  $script:probeExit = $LASTEXITCODE
  if (-not $out) { return $null }
  try { return ($out | Out-String | ConvertFrom-Json) } catch { Log "probe output not JSON: $out"; return $null }
}
function Inject($steps) {
  $r = Probe input $steps
  if ($script:probeExit -ne 0) { Log "input refused or failed: $($r.error)"; Info "input refused: $($r.error)" }
  return $r
}
# GUI programs start as a launcher would: CreateProcess with no show-window flags.
function Spawn($exe, $argString) {
  $psi = New-Object System.Diagnostics.ProcessStartInfo $exe, $argString
  $psi.UseShellExecute = $false
  [System.Diagnostics.Process]::Start($psi)
}
function Ctl {
  $a = ($args | ForEach-Object { "$_" }) -join ' '
  $p = Spawn $ovExe "ctl $a"
  $p.WaitForExit()
  "ctl $a -> $($p.ExitCode)" | Add-Content "$Run\ctl.log"
  return ($p.ExitCode -eq 0)
}
function WaitFor($seconds, $what, [scriptblock]$cond) {
  $end = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $end) {
    $ok = $false
    try { $ok = [bool](& $cond) } catch {}
    if ($ok) { Log "ok: $what"; return $true }
    Start-Sleep -Milliseconds 200
  }
  Log "timeout ($seconds s) waiting for: $what"
  return $false
}
function Lines($file) { if (Test-Path $file) { @(Get-Content $file) } else { @() } }
function Events($file) { @(Lines $file | ForEach-Object { try { $_ | ConvertFrom-Json } catch {} }) }
function Status { Events $ovLog | Where-Object { $_.event -eq 'status' } | Select-Object -Last 1 }
function J($x) { ($x | ForEach-Object { $_ }) -join ',' }
function Near($got, $want, $tol) {
  if ($null -eq $got -or $null -eq $want) { return $false }
  for ($i = 0; $i -lt 3; $i++) { if ([math]::Abs([int]$got[$i] - [int]$want[$i]) -gt $tol) { return $false } }
  return $true
}
function Covered($r) { (Probe covered $r[0] $r[1] $r[2] $r[3]).covered -eq $true }
# Where something else shows (counts of foreign grid points per eighth of the
# rectangle, by rows and by columns; nothing is named).
function WhereForeign($r) {
  $rows = @(); $cols = @()
  for ($i = 0; $i -lt 8; $i++) {
    $rows += (Probe covered $r[0] ($r[1] + [int]($i * $r[3] / 8)) $r[2] ([int]($r[3] / 8))).foreign
    $cols += (Probe covered ($r[0] + [int]($i * $r[2] / 8)) $r[1] ([int]($r[2] / 8)) $r[3]).foreign
  }
  $all = Probe covered $r[0] $r[1] $r[2] $r[3]
  Info "foreign grid points over [$(J $r)]: $($all.foreign) of $($all.points); by eighths top to bottom [$(J $rows)], left to right [$(J $cols)]"
}
function Around($r, $m, $mr) {
  $x = [math]::Max($r[0] - $m, $mr[0]); $y = [math]::Max($r[1] - $m, $mr[1])
  $x2 = [math]::Min($r[0] + $r[2] + $m, $mr[0] + $mr[2]); $y2 = [math]::Min($r[1] + $r[3] + $m, $mr[1] + $mr[3])
  @($x, $y, ($x2 - $x), ($y2 - $y))
}
function Fg { (Probe fg).fg }
function SafeTitle($w) {
  if ($null -eq $w) { return '(none)' }
  if ($w.title -match '^(GAME|iwannaread)') { return $w.title }
  return '(a window that is not the test''s)'
}
function Activate($title, $x, $y) {
  if ((Fg).title -eq $title) { return $true }
  Inject "move $x $y; sleep 300; click; sleep 500" | Out-Null
  return ((Fg).title -eq $title)
}
$GAMEC = @(40, 120, 200)

# One PresentMon recording of the test's two processes only. No console window
# (it would cover the game and itself force composition).
function PM($case) {
  $csv = "$Run\pm-$case.csv"
  $before = @{ fg = (SafeTitle (Fg)); covered = (Covered $M.work) }
  $a = "--process_name iwr-novel.exe --process_name iwr-s7-overlay.exe --output_file `"$csv`" --timed $Seconds --terminate_after_timed " +
       "--no_console_stats --no_track_input --v1_metrics --session_name iwr-presentmon --stop_existing_session"
  $psi = New-Object System.Diagnostics.ProcessStartInfo $PresentMon, $a
  $psi.UseShellExecute = $false
  $psi.CreateNoWindow = $true
  $psi.RedirectStandardOutput = $true
  $psi.RedirectStandardError = $true
  Log "PresentMon $case`: $a"
  $p = [System.Diagnostics.Process]::Start($psi)
  $errTask = $p.StandardError.ReadToEndAsync()
  $out = $p.StandardOutput.ReadToEnd()
  if (-not $p.WaitForExit(($Seconds + 30) * 1000)) { $p.Kill(); Log "PresentMon $case did not exit; killed" }
  "exit $($p.ExitCode)`n--- stdout`n$out`n--- stderr`n$($errTask.Result)" | Set-Content "$Run\pm-$case.log"
  $rows = @(); if (Test-Path $csv) { $rows = @(Import-Csv $csv) }
  $nrows = @($rows | Where-Object { $_.Application -eq 'iwr-novel.exe' })
  $modes = ($nrows | Group-Object PresentMode | ForEach-Object { "$($_.Name) x$($_.Count)" }) -join '; '
  $after = @{ fg = (SafeTitle (Fg)); covered = (Covered $M.work) }
  Info "PresentMon $case`: exit $($p.ExitCode), $($rows.Count) rows, novel $($nrows.Count): $modes; foreground before/after: $($before.fg) / $($after.fg); covered before/after: $($before.covered) / $($after.covered)"
  return $nrows
}

# ---------------------------------------------------------------------------
$idle = Probe idle
Log "session $((Get-Process -Id $PID).SessionId), idle $($idle.idle_ms) ms, foreground before: $(SafeTitle $idle.fg)"
if (-not $Force -and $idle.idle_ms -lt 60000) { Fatal "someone used this desktop $([int]($idle.idle_ms / 1000)) s ago; not starting (pass -Force)" }
if (-not (Test-Path $PresentMon)) { Fatal "no PresentMon at $PresentMon" }
$os = Get-CimInstance Win32_OperatingSystem
Info "Windows: $($os.Caption) $($os.Version) build $($os.BuildNumber); GPUs: $((Get-CimInstance Win32_VideoController | Where-Object { $_.CurrentRefreshRate } | ForEach-Object { "$($_.Name) ($($_.CurrentHorizontalResolution)x$($_.CurrentVerticalResolution) at $($_.CurrentRefreshRate) Hz)" }) -join '; ')"
$mons = Probe monitors
if ($Monitor -lt 0) { for ($i = 0; $i -lt $mons.monitors.Count; $i++) { if ($mons.monitors[$i].primary) { $Monitor = $i } } }
$M = $mons.monitors[$Monitor]
$MR = $M.rect
Info "monitor $Monitor`: $($M.device) rect [$(J $MR)] dpi $($M.dpi[0])"
$cx = $MR[0] + [int]($MR[2] / 2); $cy = $MR[1] + [int]($MR[3] / 3)
$park = @(($MR[0] + $MR[2] - 40), ($MR[1] + 40))

# 0. The solid test game first, borderless on the monitor: it raises itself and
# takes the foreground from a guarded click, so the novel opens over our own
# window. It stays below the novel, and the captures in step 6 use it.
$script:gameLog = "$Run\game-GAME.jsonl"
$game = Spawn "$bin\iwr-w32-game.exe" "--log `"$($script:gameLog)`" --title GAME --fullscreen --monitor $Monitor"
if (-not (WaitFor 30 'game window' { Select-String -Quiet -SimpleMatch 'window_created' $script:gameLog })) { Fatal 'the game did not start' }
if (-not (WaitFor 5 'the game covers the test monitor' { Covered $M.work })) { WhereForeign $M.work; Fatal "a window that is not the test's covers monitor $Monitor; nothing was clicked or recorded" }
Start-Sleep 1
Check 'the solid game is the foreground window (after a click on it if it could not take it)' { Activate GAME $cx $cy }

# 1. The novel mini game, borderless fullscreen, autoplay (no input needed),
# on wgpu DX12: a DXGI flip-model swap chain (FLIP_DISCARD, Fifo).
$nlog = "$Run\novel.jsonl"
$env:WGPU_BACKEND = 'dx12'
# winit opens the window on the primary monitor and scales a logical position
# by that monitor's DPI; --fullscreen then fills the monitor the window is on.
$pdpi = ($mons.monitors | Where-Object { $_.primary } | Select-Object -First 1).dpi[0]
$npos = "$([int](($MR[0] + $MR[2] / 4) * 96 / $pdpi)),$([int](($MR[1] + $MR[3] / 4) * 96 / $pdpi))"
Info "the novel opens at logical $npos (primary monitor DPI $pdpi), to fill monitor $Monitor"
$novel = Spawn "$bin\iwr-novel.exe" "--fullscreen --position $npos --autoplay --title GAME-novel --log `"$nlog`""
Remove-Item Env:WGPU_BACKEND
if (-not (WaitFor 30 'the novel window' { (Probe windows).windows | Where-Object { $_.window.title -eq 'GAME-novel' } })) { Fatal 'the novel did not open' }
if (-not (WaitFor 8 'the novel covers the test monitor' { Covered $M.work })) { WhereForeign $M.work; Fatal "a window that is not the test's covers monitor $Monitor; nothing was clicked or recorded" }
$novelOn = WaitFor 8 'the novel fills the monitor, on top' {
    $w = (Probe windows).windows | Where-Object { $_.window.title -eq 'GAME-novel' } | Select-Object -First 1
    ((J $w.rect) -eq (J $MR)) -and ((Probe point $cx $cy).window.title -eq 'GAME-novel') }
Check 'the novel fills the test monitor and is the window under its centre' { $novelOn }
if (-not $novelOn) {
  $w = (Probe windows).windows | Where-Object { $_.window.title -eq 'GAME-novel' } | Select-Object -First 1
  Fatal "the novel is at [$(J $w.rect)], not on the test monitor; nothing was recorded"
}
Start-Sleep 1
Check 'the novel is the foreground window (after a click on it if it could not take it)' { Activate GAME-novel $cx $cy }
Inject "move $($park[0]) $($park[1])" | Out-Null
Start-Sleep 3

# 2. The game alone.
$r = PM alone
Check 'PresentMon recorded the novel alone' { $r.Count -gt 0 }

# 3. The overlay on top, Reading mode, excluded from capture (the product's default).
$ovProc = Spawn $ovExe "run --log `"$ovLog`" --monitor $Monitor"
if (-not (WaitFor 60 'overlay status' { Select-String -Quiet -SimpleMatch '"why":"start"' $ovLog })) { Fatal 'the overlay did not start' }
Inject "move $($park[0]) $($park[1])" | Out-Null
Start-Sleep 2
$s = Status
Info "overlay: window [$(J $s.window_rect)], panel [$(J $s.panel)], affinity $($s.affinity.value), mode $($s.mode)"
Check 'the novel kept the foreground when the overlay started' { (Fg).title -eq 'GAME-novel' }
$r = PM reading
Check 'PresentMon recorded the novel under the Reading-mode overlay' { $r.Count -gt 0 }

# 4. Arrange mode: the panel-sized input window (no redirection bitmap) appears.
Ctl arrange | Out-Null
Start-Sleep 2
$r = PM arrange
Check 'PresentMon recorded the novel under the Arrange-mode overlay' { $r.Count -gt 0 }

# 5. For comparison: the overlay hidden, then shown again in Reading mode with
# display affinity off (does the affinity change the composition?).
Ctl hide | Out-Null
Start-Sleep 2
$r = PM hidden
Ctl show | Out-Null
Ctl read | Out-Null
Ctl affinity none | Out-Null
Start-Sleep 2
$r = PM reading-affinity-none
Check 'the novel kept the foreground through the PresentMon cases' { (Fg).title -eq 'GAME-novel' }
Ctl status | Out-Null
Start-Sleep 0.3
Info "overlay counters after the PresentMon cases: $((Status).counts)"
Stop-Process -Id $novel.Id -Force -ErrorAction SilentlyContinue
Start-Sleep 1

# 6. Capture exclusion over the solid test game (exact colours): GDI, WGC and
# DXGI desktop duplication, with the overlay not excluded and then excluded.
Activate GAME $cx $cy | Out-Null
Inject "move $($park[0]) $($park[1])" | Out-Null
Start-Sleep 1
foreach ($aff in 'none', 'exclude') {
  Ctl affinity $aff | Out-Null
  Start-Sleep 0.7
  $s = Status
  $P = $s.points
  $pts = @((J $P.transparent), (J $P.panel_bg), (J $P.grip), (J $P.block_bg))
  $crop = Around $s.panel 40 $MR
  $gdi = Probe pixels @pts
  $res = @{ gdi = @($gdi.pixels | ForEach-Object { , @($_.bitblt) }) }
  Info "affinity $aff (reads $($s.affinity.value)): GDI transparent [$(J $res.gdi[0])] panel [$(J $res.gdi[1])] grip [$(J $res.gdi[2])] block [$(J $res.gdi[3])]; expected panel [$(J $s.expected.panel_bg)]"
  foreach ($meth in 'wgc', 'dxgi') {
    $cargs = @($meth, $Monitor) + $pts
    if (Covered $crop) { $cargs += @('--crop', $crop[0], $crop[1], $crop[2], $crop[3], "$Run\shots\$meth-$aff.bmp") }
    else { "FAIL capture crop $meth-$aff skipped: a window that is not the test's shows in its rectangle" | Add-Content $checks }
    $out = & $capExe @cargs 2>> "$Run\capture.err"
    $out | Set-Content "$Run\capture-$meth-$aff.json"
    $c = $null; try { $c = $out | Out-String | ConvertFrom-Json } catch {}
    if ($null -eq $c -or $c.error) { Info "$meth capture failed: $($c.error)"; $res[$meth] = $null; continue }
    $res[$meth] = @($c.pixels | ForEach-Object { , @($_.rgb) })
    Info "affinity $aff`: $meth transparent [$(J $res[$meth][0])] panel [$(J $res[$meth][1])] grip [$(J $res[$meth][2])] block [$(J $res[$meth][3])] ($($c.first_frame_ms) ms to the first frame)"
  }
  foreach ($meth in 'gdi', 'wgc', 'dxgi') {
    $v = $res[$meth]
    if ($aff -eq 'none') {
      Check "affinity none: $meth sees the overlay (game exact through alpha 0, grip 234,138,20 +-1, panel blend +-3)" {
        ($null -ne $v) -and (Near $v[0] $GAMEC 0) -and (Near $v[2] @(234, 138, 20) 1) -and
        ((Near $v[1] $s.expected.panel_bg 3) -or (Near $v[1] $s.expected.panel_bg_gamma 3)) }
    } else {
      Check "WDA_EXCLUDEFROMCAPTURE: $meth shows only the game at the panel, the grip and the block (40,120,200 exactly)" {
        ($null -ne $v) -and (Near $v[0] $GAMEC 0) -and (Near $v[1] $GAMEC 0) -and (Near $v[2] $GAMEC 0) -and (Near $v[3] $GAMEC 0) }
    }
  }
}
Check 'the game kept the foreground through the captures' { (Fg).title -eq 'GAME' }

# 7. Quit.
Ctl quit | Out-Null
Start-Sleep 1.5
Check 'the overlay process exited after quit' { $ovProc.HasExited }
Finish 'done'
