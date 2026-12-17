# S6 on real Windows: the Win32 overlay prototype's checks on a real desktop,
# with DWM, real display affinity, real activation rules and mixed DPI. The
# Windows counterpart of inner.sh (which runs under Wine); see
# docs/spikes/S6-win32-windows.md.
#
# It must run in the logged-in user's session (windows-session.ps1 starts it),
# because programs started over SSH have no desktop. Started by
# scripts/windows.sh from Linux:
#
#   powershell -File windows.ps1 -Run DIR [-Monitor N] [-Other N] [-Force]
#
#   -Run      RUN\bin holds the three .exe files (windows-build.ps1); logs,
#             checks and screen captures go to RUN
#   -Monitor  the monitor (EnumDisplayMonitors index) for the main suite;
#             default: the primary
#   -Other    a second monitor for the move and mixed-DPI checks; default:
#             the first other one
#   -Force    run even if someone used the desktop in the last 60 s
#
# This runs on a person's desktop. The test's windows cover the monitors while
# it runs, and every injected click goes through `iwr-w32-probe input`, which
# refuses to click anything but the spike's own windows or type unless one of
# them is in the foreground.
#
# Writes RUN\checks.txt: one "PASS name", "FAIL name" or "INFO text" per line,
# and RUN\done.txt at the end. Checks named "windows: ..." assert where Windows
# differs from what Wine did (docs/spikes/S6-win32.md).
param([Parameter(Mandatory)][string]$Run, [int]$Monitor = -1, [int]$Other = -1, [switch]$Force)
$ErrorActionPreference = 'Continue'
$bin = "$Run\bin"
$probeExe = "$bin\iwr-w32-probe.exe"
$checks = "$Run\checks.txt"
$matrix = "$Run\hit-matrix.tsv"
New-Item -ItemType Directory -Force "$Run\shots" | Out-Null
Remove-Item -Force -ErrorAction SilentlyContinue $checks, $matrix, "$Run\done.txt", "$Run\*.jsonl", "$Run\driver.log", "$Run\ctl.log"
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
  Get-Process iwr-w32-overlay, iwr-w32-game -ErrorAction SilentlyContinue | Stop-Process -Force
  "$why" | Set-Content "$Run\done.txt"
  exit 0
}
function Fatal($m) {
  "FAIL fatal: $m" | Add-Content $checks
  Log "FATAL $m"
  Finish "fatal: $m"
}

# The probe prints one JSON line.
function Probe {
  $out = & $probeExe @args 2>> "$Run\probe.err"
  $script:probeExit = $LASTEXITCODE
  if (-not $out) { return $null }
  try { return ($out | Out-String | ConvertFrom-Json) } catch { Log "probe output not JSON: $out"; return $null }
}
function ProbeTo($file) {
  $out = & $probeExe @args 2>> "$Run\probe.err"
  $out | Set-Content $file
  try { return ($out | Out-String | ConvertFrom-Json) } catch { return $null }
}
function Inject($steps) {
  $r = Probe input $steps
  if ($script:probeExit -ne 0) { Log "input refused or failed: $($r.error)"; Info "input refused: $($r.error)" }
  return $r
}
# The overlay and the game are GUI programs, started as a launcher would:
# CreateProcess with no show-window flags (Start-Process would ask for
# SW_SHOWNORMAL, which applies to a program's first ShowWindow).
function Spawn($exe, $argString) {
  $psi = New-Object System.Diagnostics.ProcessStartInfo $exe, $argString
  $psi.UseShellExecute = $false
  [System.Diagnostics.Process]::Start($psi)
}
function Ctl {
  $a = ($args | ForEach-Object { if ("$_" -match '\s') { "`"$_`"" } else { "$_" } }) -join ' '
  $p = Spawn "$bin\iwr-w32-overlay.exe" "ctl $a"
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
function Events($file, $from = 1) {
  $l = Lines $file
  if ($l.Count -lt $from) { return @() }
  @($l[($from - 1)..($l.Count - 1)] | ForEach-Object { try { $_ | ConvertFrom-Json } catch {} })
}
function LineCount($file) { (Lines $file).Count }
$games = @{}
function StartGame($title, [string[]]$extra) {
  $log = "$Run\game-$title.jsonl"
  $argl = @('--log', "`"$log`"", '--title', $title) + $extra
  $games[$title] = Spawn "$bin\iwr-w32-game.exe" ($argl -join ' ')
  return (WaitFor 30 "game $title window" { Select-String -Quiet -SimpleMatch 'window_created' $log })
}
function KillGame($title) { if ($games[$title]) { Stop-Process -Id $games[$title].Id -Force -ErrorAction SilentlyContinue } }
function StartOverlay([string[]]$a) {
  $argl = @('run', '--log', "`"$Run\overlay.jsonl`"") + $a
  $script:overlayProc = Spawn "$bin\iwr-w32-overlay.exe" ($argl -join ' ')
  return (WaitFor 30 'overlay status' { Select-String -Quiet -SimpleMatch '"why":"start"' "$Run\overlay.jsonl" })
}
function Status { Events "$Run\overlay.jsonl" | Where-Object { $_.event -eq 'status' } | Select-Object -Last 1 }
function Counts { # "Counts { activate: 0, ... }" (Rust Debug) -> hashtable
  $h = @{}
  [regex]::Matches((Status).counts, '(\w+): (\d+)') | ForEach-Object { $h[$_.Groups[1].Value] = [int]$_.Groups[2].Value }
  $h
}
function J($x) { ($x | ForEach-Object { $_ }) -join ',' }
function Near($got, $want, $tol) {
  if ($null -eq $got) { return $false }
  for ($i = 0; $i -lt 3; $i++) { if ([math]::Abs([int]$got[$i] - [int]$want[$i]) -gt $tol) { return $false } }
  return $true
}
# GDI screen pixels (BitBlt from the screen DC; DWM's composed picture).
function Pixel($x, $y) { (Probe pixels "$x,$y").pixels[0] }
# The panel with room above it (where the drag goes), in screen pixels.
function PanelRegion {
  $sc = (Status).dpi / 96.0
  @(($px - 40), ($py - [int](300 * $sc)), ($pw + 80), ($ph + [int](340 * $sc)))
}
# A capture is taken only where the test's own windows are all that shows:
# the person's windows must never end up in a screenshot.
function Covered($r) { (Probe covered $r[0] $r[1] $r[2] $r[3]).covered -eq $true }
function Shot($name, $r) {
  if (-not (Covered $r)) {
    "FAIL screen capture $name skipped: a window that is not the test's shows in its rectangle" | Add-Content $checks
    Log "capture $name skipped: not covered by the test's windows"
    return
  }
  $null = Probe capture $r[0] $r[1] $r[2] $r[3] "$Run\shots\$name.bmp"
  Log "screen capture $name"
}
function Fg { (Probe fg).fg }
# A window's title if it is one of the test's, else a placeholder: the logs
# never name the person's own windows.
function SafeTitle($w) {
  if ($null -eq $w) { return '(none)' }
  if ($w.title -match '^(GAME|iwannaread)') { return $w.title }
  return '(a window that is not the test''s)'
}
function ZPos($w, $title) { $i = 0; foreach ($x in $w.windows) { if ($x.window.title -eq $title) { return $i }; $i++ }; return -1 }
function Above($w, $a, $b) { $ia = ZPos $w $a; $ib = ZPos $w $b; ($ia -ge 0) -and ($ib -ge 0) -and ($ia -lt $ib) }
function NClick($file) { @(Select-String -SimpleMatch '"event":"click"' $file -ErrorAction SilentlyContinue).Count }

# Panel geometry in screen coordinates, from the overlay's latest status.
function Geometry {
  $s = Status
  $script:mon_x = $s.monitor.rect[0]; $script:mon_y = $s.monitor.rect[1]
  $p = $s.panel; $g = $s.grip_rect
  $script:px = $p[0] + $mon_x; $script:py = $p[1] + $mon_y; $script:pw = $p[2]; $script:ph = $p[3]
  $script:gx = $g[0] + $mon_x; $script:gy = $g[1] + $mon_y; $script:gw = $g[2]; $script:gh = $g[3]
  $script:body_x = $px + [int]($pw / 2); $script:body_y = $py + $ph - [int]($ph / 4)
  $script:grip_x = $gx + [int]($gw / 2); $script:grip_y = $gy + [int]($gh / 2)
  $script:bg_x = $px + 15; $script:bg_y = $py + $ph - 12
  $sc = $s.dpi / 96.0
  $script:away_x = $px + [int]($pw / 2); $script:away_y = $py - [int](250 * $sc)
  Log "geometry: panel $px,$py ${pw}x$ph grip $gx,$gy ${gw}x$gh body $body_x,$body_y bg $bg_x,$bg_y away $away_x,$away_y dpi $($s.dpi)"
}

# click_case LABEL X Y EXPECT [race]: as inner.sh. The pointer rests 0.5 s
# first and WindowFromPoint is recorded; "race" jumps there from the
# transparent area and clicks at once, 3 times.
function ClickCase($label, $x, $y, $expect, $mode = 'hover') {
  $g0 = NClick $script:gameLog; $o0 = NClick "$Run\overlay.jsonl"; $n = 1; $wfp = '-'
  if ($mode -eq 'race') {
    $n = 3
    Inject ((1..3 | ForEach-Object { "move $away_x $away_y; sleep 400; move $x $y; click; sleep 400" }) -join '; ') | Out-Null
  } else {
    Inject "move $x $y; sleep 250; move $($x + 1) $y; sleep 250" | Out-Null
    $w = Probe point ($x + 1) $y
    $wfp = if ($w.window) { SafeTitle $w.window } else { 'null' }
    Inject 'click' | Out-Null
  }
  Start-Sleep -Milliseconds 600
  $dg = (NClick $script:gameLog) - $g0; $do = (NClick "$Run\overlay.jsonl") - $o0
  $got = if ($dg -eq $n -and $do -eq 0) { 'game' } elseif ($do -eq $n -and $dg -eq 0) { 'overlay' } elseif ($dg -eq 0 -and $do -eq 0) { 'none' } else { "mixed(game=$dg,overlay=$do)" }
  $res = if ($got -eq $expect) { 'ok' } else { 'differs' }
  "$($script:hit)`t$label`t$x,$y`t$expect`t$got`t$wfp`t$res" | Add-Content $matrix
  Log "click $($script:hit)/$label ($x,$y): expected $expect, got $got, WindowFromPoint=$wfp"
}
function Cell($h, $c, $k) {
  foreach ($l in (Lines $matrix)) { $f = $l -split "`t"; if ($f[0] -eq $h -and $f[1] -eq $c) { return $f[$k] } }
  return $null
}
function CaseOk($h, $c) { (Cell $h $c 6) -eq 'ok' }

# Focus, from a game's own log after line FROM.
function GameLostFocus($file, $from) {
  @(Events $file $from | Where-Object {
      ($_.event -eq 'foreground' -and $_.self -eq $false) -or ($_.event -eq 'activate' -and $_.state -eq 'inactive') -or
      $_.event -eq 'killfocus' -or ($_.event -eq 'ncactivate' -and $_.active -eq $false) -or
      ($_.event -eq 'activateapp' -and $_.active -eq $false) }).Count -gt 0
}
function NeverToOverlay($file) {
  @(Events $file | Where-Object { $_.event -in 'foreground', 'activate', 'killfocus' } | ForEach-Object {
      $o = if ($_.fg) { $_.fg } elseif ($_.other) { $_.other } elseif ($_.to) { $_.to } else { $null }
      if ($o) { $o.title } } | Where-Object { $_ -like 'iwannaread*' }).Count -eq 0
}
function TypedSince($file, $from) { (@(Events $file $from | Where-Object { $_.event -eq 'char' } | ForEach-Object { [string]$_.ch }) -join '') }
function FgSelfOnInput($file, $from) {
  $e = @(Events $file $from | Where-Object { $_.event -in 'click', 'key' })
  ($e.Count -gt 0) -and (@($e | Where-Object { -not $_.fg_self }).Count -eq 0)
}
# Make a game the foreground window: a program started from a scheduled task
# may not take the foreground itself, but a click on its window gives it.
function Activate($title, $x, $y) {
  if ((Fg).title -eq $title) { return $true }
  Inject "move $x $y; sleep 300; click; sleep 500" | Out-Null
  return ((Fg).title -eq $title)
}

# ---------------------------------------------------------------------------
$idle = Probe idle
Log "session $((Get-Process -Id $PID).SessionId), idle $($idle.idle_ms) ms, foreground before: $(SafeTitle $idle.fg)"
if (-not $Force -and $idle.idle_ms -lt 60000) { Fatal "someone used this desktop $([int]($idle.idle_ms / 1000)) s ago; not starting (pass -Force)" }
$os = Get-CimInstance Win32_OperatingSystem
Info "Windows: $($os.Caption) $($os.Version) build $($os.BuildNumber); GPUs: $((Get-CimInstance Win32_VideoController | ForEach-Object { $_.Name }) -join '; ')"
$mons = ProbeTo "$Run\monitors.json" monitors
Check 'the probe runs Per-Monitor V2 DPI aware' { $mons.per_monitor_v2 }
$n = 0; foreach ($m in $mons.monitors) { Info "monitor $n`: $($m.device) rect [$(J $m.rect)] work [$(J $m.work)] dpi $($m.dpi[0]) primary $($m.primary)"; $n++ }
if ($Monitor -lt 0) { for ($i = 0; $i -lt $mons.monitors.Count; $i++) { if ($mons.monitors[$i].primary) { $Monitor = $i } } }
if ($Other -lt 0) { for ($i = 0; $i -lt $mons.monitors.Count; $i++) { if ($i -ne $Monitor) { $Other = $i; break } } }
$M = $mons.monitors[$Monitor]
$MR = $M.rect
Info "main suite on monitor $Monitor ($($M.device), $($M.dpi[0]) DPI); second monitor $Other"

# 1. The game: a borderless WS_POPUP covering the monitor.
$script:gameLog = "$Run\game-GAME.jsonl"
if (-not (StartGame GAME @('--fullscreen', '--monitor', $Monitor))) { Fatal 'the game did not start' }
Start-Sleep 1
$cx = $MR[0] + [int]($MR[2] / 2); $cy = $MR[1] + [int]($MR[3] / 3)
$fgFirst = Fg
Info "right after start the foreground window is: $(SafeTitle $fgFirst) (a program started from a scheduled task may not take the foreground)"
$gameEv = Events $script:gameLog | Where-Object { $_.event -eq 'window_created' } | Select-Object -First 1
Info "the game's SetForegroundWindow: $($gameEv.set_foreground); raised to the top without activation: $($gameEv.raised)"
# Nothing is clicked or captured unless the test's windows are what shows on
# the monitor (its work area: the taskbar may stay above a game it does not
# treat as fullscreen).
$WR = $M.work
if (-not (WaitFor 5 'the game covers the test monitor' { Covered $WR })) {
  Fatal "a window that is not the test's covers monitor $Monitor; nothing was clicked or captured"
}
Check 'the game is the foreground window (after a click on it if it could not take it)' { Activate GAME $cx $cy }
Check 'the game is a borderless monitor-sized WS_POPUP' {
  $e = Events $script:gameLog | Where-Object { $_.event -eq 'window_created' } | Select-Object -First 1
  ((J $e.rect) -eq (J $MR)) -and $e.fullscreen }

# 2. The overlay: Reading mode, the grip as input region, the split strategy.
# Display affinity starts off, so that GDI captures show what DWM composes.
$g_mark = (LineCount $script:gameLog) + 1
if (-not (StartOverlay @('--monitor', $Monitor, '--hit', 'split', '--affinity', 'none', '--reassert', 'none'))) { Fatal 'the overlay did not start' }
Start-Sleep 1.5
Geometry
$park_x = $MR[0] + $MR[2] - 40; $park_y = $MR[1] + 40
Inject "move $park_x $park_y" | Out-Null
Start-Sleep 0.5
$s = Status
Check 'overlay extended styles: LAYERED TRANSPARENT TOPMOST NOACTIVATE TOOLWINDOW' { ($s.ex_style -join ',') -eq 'LAYERED,TRANSPARENT,TOPMOST,NOACTIVATE,TOOLWINDOW' }
Check 'overlay style is WS_POPUP|WS_VISIBLE|WS_CLIPSIBLINGS (0x94000000)' { $s.style -eq '0x94000000' }
Check 'the overlay covers its monitor (one surface per output)' { (J $s.window_rect) -eq (J $MR) }
Check 'the overlay runs Per-Monitor V2 DPI aware (thread awareness 2)' {
  $e = Events "$Run\overlay.jsonl" | Where-Object { $_.event -eq 'start' } | Select-Object -First 1
  $e.set_ok -and $e.thread_awareness -eq 2 }
Check "the overlay uses the monitor's DPI ($($M.dpi[0])) and scales the panel (height round(170 x scale))" {
  ($s.dpi -eq $M.dpi[0]) -and ($s.dpi_for_window -eq $M.dpi[0]) -and ($s.panel[3] -eq [int][math]::Round(170 * $M.dpi[0] / 96.0)) }
Shot 01-reading (PanelRegion)
$p_out = (Pixel $away_x $away_y).bitblt
$p_bg = (Pixel $bg_x $bg_y).bitblt
$p_grip = (Pixel ($gx + 2) ($gy + 2)).bitblt
Info "DWM-composed (GDI capture, affinity none): transparent area [$(J $p_out)], panel background [$(J $p_bg)] (expected 20,43,73), grip [$(J $p_grip)] (expected 234,138,20)"
Check 'per-pixel alpha under DWM: the game shows unchanged through the transparent area (40,120,200)' { Near $p_out @(40, 120, 200) 0 }
Check 'per-pixel alpha under DWM: the panel background is the alpha-180 blend over the game (20,43,73 +-3)' { Near $p_bg @(20, 43, 73) 3 }
Check 'per-pixel alpha under DWM: the grip is the alpha-230 blend (234,138,20 +-3)' { Near $p_grip @(234, 138, 20) 3 }
$w = ProbeTo "$Run\windows-start.json" windows
Check 'Win32 z-order: the overlay is above the game' { Above $w 'iwannaread-overlay' 'GAME' }
Check 'starting the overlay did not move the foreground, activation or focus' { -not (GameLostFocus $script:gameLog $g_mark) }

# 3. Display affinity, for real (a stub under Wine).
$a_mark = (LineCount "$Run\overlay.jsonl") + 1
Ctl affinity exclude | Out-Null
Start-Sleep 0.5
$e = Events "$Run\overlay.jsonl" $a_mark | Where-Object { $_.event -eq 'affinity' } | Select-Object -Last 1
Info "SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE): set_ok $($e.set_ok), last_error $($e.last_error), GetWindowDisplayAffinity $($e.get_value)"
Check 'windows: SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE) succeeds and reads back 0x11' { $e.set_ok -and $e.get_value -eq 17 }
Check 'windows: the grip''s input window takes the same affinity (0x11)' {
  (@($e.inputs).Count -gt 0) -and (@($e.inputs | Where-Object { -not $_.set_ok -or $_.get_value -ne 17 }).Count -eq 0) }
$px1 = Probe pixels "$bg_x,$bg_y" "$grip_x,$grip_y"
Info "GDI capture with WDA_EXCLUDEFROMCAPTURE: panel background $(J $px1.pixels[0].bitblt) / CAPTUREBLT $(J $px1.pixels[0].captureblt); grip $(J $px1.pixels[1].bitblt) / CAPTUREBLT $(J $px1.pixels[1].captureblt) (an input window without the affinity shows as 40,120,199: alpha 1/255)"
Check 'windows: a GDI capture (BitBlt, with and without CAPTUREBLT) does not contain the excluded overlay: the game shows exactly at the panel and the grip' {
  (Near $px1.pixels[0].bitblt @(40, 120, 200) 0) -and (Near $px1.pixels[0].captureblt @(40, 120, 200) 0) -and
  (Near $px1.pixels[1].bitblt @(40, 120, 200) 0) -and (Near $px1.pixels[1].captureblt @(40, 120, 200) 0) }
Shot 02-excluded (PanelRegion)
$a_mark = (LineCount "$Run\overlay.jsonl") + 1
Ctl affinity monitor | Out-Null
Start-Sleep 0.5
$e = Events "$Run\overlay.jsonl" $a_mark | Where-Object { $_.event -eq 'affinity' } | Select-Object -Last 1
$px2 = Probe pixels "$bg_x,$bg_y" "$away_x,$away_y"
Info "WDA_MONITOR: set_ok $($e.set_ok), reads back $($e.get_value); GDI capture: panel background $(J $px2.pixels[0].bitblt), transparent area $(J $px2.pixels[1].bitblt)"
# Microsoft documents WDA_MONITOR (what WDA_EXCLUDEFROMCAPTURE falls back to
# before Windows 10 2004) as "no content" in captures, black for a normal window.
Check 'windows: WDA_MONITOR succeeds and reads back 1' { $e.set_ok -and $e.get_value -eq 1 }
Check 'windows: with WDA_MONITOR the layered overlay is missing from a GDI capture too (the game shows at the panel; no black box)' {
  (Near $px2.pixels[0].bitblt @(40, 120, 200) 0) -and (Near $px2.pixels[1].bitblt @(40, 120, 200) 0) }
Ctl affinity none | Out-Null
Start-Sleep 0.5
Check 'with affinity back to none, a GDI capture shows the blend again' { Near (Pixel $bg_x $bg_y).bitblt @(20, 43, 73) 3 }

# 4. The input region: five hit-testing strategies, in Reading (grip) and Arrange (panel).
"strategy`tcase`tpoint`texpected`tgot`tWindowFromPoint`tresult" | Set-Content $matrix
$g_mark = (LineCount $script:gameLog) + 1
foreach ($h in 'alpha', 'nchittest', 'poll', 'llhook', 'split') {
  $script:hit = $h
  if (-not ((Ctl hit $h) -and (Ctl read))) { Fatal "ctl hit $h" }
  ClickCase reading-panel-body $body_x $body_y game
  ClickCase reading-transparent $away_x $away_y game
  ClickCase reading-grip $grip_x $grip_y overlay
  ClickCase reading-grip-race $grip_x $grip_y overlay race
  ClickCase reading-body-race $body_x $body_y game race
  Ctl arrange | Out-Null
  ClickCase arrange-panel $body_x $body_y overlay
  ClickCase arrange-outside $away_x $away_y game
  # Drag the panel up by its body (200 logical px), then put it back.
  $sc = (Status).dpi / 96.0
  $dx = $body_x - [int](200 * $sc)
  $steps = "move $dx $body_y; sleep 300; move $($dx + 1) $body_y; sleep 300; down; sleep 200"
  foreach ($dy in 20, 50, 80, 120, 160, 190, 200) { $steps += "; move $($dx + 1) $($body_y - [int]($dy * $sc)); sleep 50" }
  Inject ($steps + '; sleep 200; up; sleep 500') | Out-Null
  $d = Events "$Run\overlay.jsonl" | Where-Object { $_.event -eq 'drag_end' } | Select-Object -Last 1
  $d | ConvertTo-Json -Compress | Set-Content "$Run\drag-$h.json"
  if ($h -eq 'split') { Inject "move $park_x $park_y" | Out-Null; Start-Sleep 0.3; Shot 03-arrange-dragged (PanelRegion) }
  Ctl panel ($px - $mon_x) ($py - $mon_y) $pw $ph | Out-Null
  Ctl read | Out-Null
  Inject "move $park_x $park_y" | Out-Null
}
foreach ($c in 'reading-panel-body', 'reading-transparent', 'reading-grip', 'reading-grip-race', 'reading-body-race', 'arrange-panel', 'arrange-outside') {
  Check "split: $c reaches the $(Cell split $c 3)" { CaseOk split $c }
}
Check 'split: WindowFromPoint is the input window at the grip and the game at the panel body' {
  ((Cell split reading-grip 5) -eq 'iwannaread-overlay-input') -and ((Cell split reading-panel-body 5) -eq 'GAME') }
foreach ($h in 'poll', 'llhook') {
  Check "$h`: every click after the pointer rested reaches the right window (5 cases)" {
    (CaseOk $h reading-panel-body) -and (CaseOk $h reading-transparent) -and (CaseOk $h reading-grip) -and (CaseOk $h arrange-panel) -and (CaseOk $h arrange-outside) }
  Info "$h`: clicks right after jumping onto the grip went to: $(Cell $h reading-grip-race 4) (under Wine: the game, a race)"
}
Info "alpha: Reading panel body -> $(Cell alpha reading-panel-body 4); transparent -> $(Cell alpha reading-transparent 4); Arrange outside -> $(Cell alpha arrange-outside 4)"
Info "nchittest: Reading panel body -> $(Cell nchittest reading-panel-body 4) (under Wine: none; Windows documents HTTRANSPARENT as same-thread only)"
foreach ($h in 'alpha', 'nchittest', 'poll', 'llhook', 'split') {
  Check "$h`: an Arrange-mode drag moved the panel 200 logical px up" {
    $d = Get-Content "$Run\drag-$h.json" | ConvertFrom-Json
    $d.panel[1] -eq ($py - $mon_y - [int](200 * (Status).dpi / 96.0)) }
}
$ok = 0; $sum = ''
foreach ($h in 'alpha', 'nchittest', 'poll', 'llhook', 'split') {
  $k = @((Lines $matrix) | Where-Object { ($_ -split "`t")[0] -eq $h -and ($_ -split "`t")[6] -eq 'ok' }).Count
  $sum += "$h $k/7; "
}
Info "API requirement met, per strategy (7 cases): $sum"
$ib = @(Events "$Run\overlay.jsonl" | Where-Object { $_.event -eq 'input_window' })
Info "owned input windows created below their owner, per creation: $(($ib | ForEach-Object { $_.created_below_owner }) -join ',')"
Check 'after an explicit SetWindowPos(HWND_TOPMOST), every input window is above the visual surface' {
  ($ib.Count -gt 0) -and (@($ib | Where-Object { $_.below_owner_after_raise -ne $false }).Count -eq 0) }

# 5. Focus never moved, and keys reach the game.
$script:hit = 'split'
Ctl arrange | Out-Null
ClickCase arrange-panel-before-typing $body_x $body_y overlay
$k_mark = (LineCount $script:gameLog) + 1
Inject "move $away_x $away_y; sleep 300; type s6win" | Out-Null
Start-Sleep 1
Check 'keys typed right after clicking the overlay reach the game' { (TypedSince $script:gameLog $k_mark) -eq 's6win' }
$k_mark = (LineCount $script:gameLog) + 1
Inject "move $body_x $body_y; sleep 300; type over" | Out-Null
Start-Sleep 1
Check 'windows: keys typed with the pointer over the overlay go to the foreground game (under Wine with no window manager they were dropped)' { (TypedSince $script:gameLog $k_mark) -eq 'over' }
Ctl read | Out-Null
Ctl status | Out-Null
Start-Sleep 0.3
Check 'the game never lost foreground, activation or focus during all clicks, drags and keys' { -not (GameLostFocus $script:gameLog $g_mark) }
$cnt = Counts
Check 'the overlay was never activated, focused or sent a key (activate, setfocus, keydown = 0)' { $cnt.activate -eq 0 -and $cnt.setfocus -eq 0 -and $cnt.keydown -eq 0 }
Check 'WM_MOUSEACTIVATE was answered MA_NOACTIVATE on the overlay''s clicks' { $cnt.mouseactivate -gt 0 }
Check 'every game click and key logged GetForegroundWindow() == the game' { FgSelfOnInput $script:gameLog $g_mark }
Info "overlay counters: $((Status).counts)"

# 6. Topmost.
$w = ProbeTo "$Run\windows-after-clicks.json" windows
Check 'after all those game clicks the overlay is still above the game (Win32 z-order)' { Above $w 'iwannaread-overlay' 'GAME' }
Check 'and on screen: the panel background pixel is still the blend' { Near (Pixel $bg_x $bg_y).bitblt @(20, 43, 73) 3 }
Ctl reassert none | Out-Null
StartGame GAME2 @('--fullscreen', '--monitor', $Monitor, '--topmost', '--color', '200,60,40') | Out-Null
Start-Sleep 1.5
Activate GAME2 $cx $cy | Out-Null
Start-Sleep 0.5
$w = ProbeTo "$Run\windows-topmost-game.json" windows
Check 'a later WS_EX_TOPMOST game that activates goes above the overlay (same band)' { Above $w 'GAME2' 'iwannaread-overlay' }
$p = (Pixel $bg_x $bg_y).bitblt
Info "with the topmost game above, the screen shows [$(J $p)] at the panel (the game's red is 200,60,40)"
Check 'windows: and the screen agrees (DWM composes the Win32 z-order): red at the panel' { Near $p @(200, 60, 40) 0 }
KillGame GAME2
Start-Sleep 2
Check 'when that game exits, the foreground does not go to the overlay' { -not ((Fg).title -like 'iwannaread*') }
Ctl reassert event | Out-Null
$w_mark = (LineCount "$Run\overlay.jsonl") + 1
StartGame GAME2b @('--fullscreen', '--monitor', $Monitor, '--topmost', '--color', '200,60,40') | Out-Null
Start-Sleep 0.3
Activate GAME2b $cx $cy | Out-Null
Start-Sleep 1.5
$w = ProbeTo "$Run\windows-event-only.json" windows
Check 'SetWinEventHook(EVENT_SYSTEM_FOREGROUND) fires when the topmost game activates' {
  @(Events "$Run\overlay.jsonl" $w_mark | Where-Object { $_.event -eq 'winevent_foreground' -and $_.hwnd.title -eq 'GAME2b' }).Count -gt 0 }
Info "event-only re-assertion, 1.5 s later: overlay $(if (Above $w 'iwannaread-overlay' 'GAME2b') { 'above' } else { 'below' }) GAME2b"
KillGame GAME2b
Start-Sleep 1.5
Ctl reassert both | Out-Null
$w_mark = (LineCount "$Run\overlay.jsonl") + 1
StartGame GAME2c @('--fullscreen', '--monitor', $Monitor, '--topmost', '--color', '200,60,40') | Out-Null
Start-Sleep 0.3
Activate GAME2c $cx $cy | Out-Null
Start-Sleep 1.5
$w = ProbeTo "$Run\windows-reasserted.json" windows
Check 'event + 250 ms z-order check: the overlay is back above the topmost game (Win32 z-order)' { Above $w 'iwannaread-overlay' 'GAME2c' }
Check 'and the grip''s input window is above the topmost game too' { Above $w 'iwannaread-overlay-input' 'GAME2c' }
$pr = Probe point $grip_x $grip_y
Check 'WindowFromPoint at the grip agrees: the overlay''s input window' { $pr.window.title -eq 'iwannaread-overlay-input' }
Info "raises after GAME2c started: $((Events "$Run\overlay.jsonl" $w_mark | Where-Object { $_.event -eq 'raise' } | ForEach-Object { $_.why }) -join ' | ')"
Inject "move $park_x $park_y" | Out-Null
Start-Sleep 0.3
Shot 04-reasserted-over-topmost-game (PanelRegion)
$p = (Pixel $bg_x $bg_y).bitblt
Info "after the re-assertion the screen shows [$(J $p)] at the panel (the blend over the red game is 67,26,26)"
Check 'windows: the screen follows the re-raise (DWM; under Wine the X stacking did not): the panel blends over the red game (67,26,26 +-3)' { Near $p @(67, 26, 26) 3 }
KillGame GAME2c
Start-Sleep 1.5
Info "foreground after the topmost games exited: $(SafeTitle (Fg))"

# 7. Is the MA_NOACTIVATE answer needed? Let DefWindowProc answer
# WM_MOUSEACTIVATE and click the overlay: Microsoft documents WS_EX_NOACTIVATE
# as enough on its own (under Wine one click activated the overlay).
Check 'a click on the game makes it the foreground window again' { Activate GAME $cx $cy }
Check 'up to here, no foreground change or activation in the game''s log went to an overlay window' { NeverToOverlay $script:gameLog }
$f_mark = (LineCount $script:gameLog) + 1
$o_mark = (LineCount "$Run\overlay.jsonl") + 1
Ctl mouseactivate default | Out-Null
Ctl arrange | Out-Null
$script:hit = 'split-defwindowproc'
ClickCase arrange-panel $body_x $body_y overlay
$fgd = ProbeTo "$Run\fg-defwindowproc.json" fg
$local = @(Events "$Run\overlay.jsonl" $o_mark | Where-Object { $_.event -in 'overlay_activate', 'overlay_setfocus', 'overlay_ncactivate' } | ForEach-Object { "$($_.event)($($_.via))" })
Info "with DefWindowProc answering WM_MOUSEACTIVATE, after a click on the panel the foreground is: $(SafeTitle $fgd.fg); the overlay got: $($local -join ', ')"
Check 'windows: with DefWindowProc answering WM_MOUSEACTIVATE, WS_EX_NOACTIVATE alone keeps the game the foreground window (under Wine the overlay took it)' {
  (-not ($fgd.fg.title -like 'iwannaread*')) -and (-not (GameLostFocus $script:gameLog $f_mark)) }
Check 'windows: but the clicked input window is still activated within its own thread (WM_ACTIVATE and WM_SETFOCUS), so MA_NOACTIVATE is still needed' {
  ($local -contains 'overlay_activate(input-window)') -and ($local -contains 'overlay_setfocus(input-window)') }
Ctl mouseactivate noactivate | Out-Null
Ctl read | Out-Null
Ctl status | Out-Null
Start-Sleep 0.3
$cntAfterExperiment = Counts

# 8. A second monitor (mixed DPI here): move the same window there and back.
$O = $mons.monitors[$Other]
$OR = $O.rect
$ocx = $OR[0] + [int]($OR[2] / 2); $ocy = $OR[1] + [int]($OR[3] / 3)
if ((StartGame GAME-M1 @('--fullscreen', '--monitor', $Other)) -and (WaitFor 5 'GAME-M1 covers the second monitor' { Covered $O.work })) {
  Start-Sleep 1
  Activate GAME-M1 $ocx $ocy | Out-Null
  $script:gameLog = "$Run\game-GAME-M1.jsonl"
  $m_mark = (LineCount "$Run\overlay.jsonl") + 1
  Ctl monitor $Other | Out-Null
  Start-Sleep 1
  Geometry
  $s2 = Status
  $dpic = @(Events "$Run\overlay.jsonl" $m_mark | Where-Object { $_.event -eq 'dpichanged' })
  Info "after ctl monitor $Other`: window [$(J $s2.window_rect)], dpi $($s2.dpi), GetDpiForWindow $($s2.dpi_for_window), panel [$(J $s2.panel)], WM_DPICHANGED: $(($dpic | ForEach-Object { "$($_.dpi) suggested [$(J $_.suggested)]" }) -join '; ')"
  Check "ctl monitor $Other moves the same HWND to $($O.device) (window rect = that monitor)" { (J $s2.window_rect) -eq (J $OR) }
  if ($O.dpi[0] -ne $M.dpi[0]) {
    Check "windows: moving to a $($O.dpi[0]) DPI monitor sends WM_DPICHANGED with that DPI (mixed DPI; Wine has one DPI)" { @($dpic | Where-Object { $_.dpi -eq $O.dpi[0] }).Count -gt 0 }
  }
  Check "the overlay now uses $($O.dpi[0]) DPI and the panel is re-laid out for it (height round(170 x scale))" {
    ($s2.dpi -eq $O.dpi[0]) -and ($s2.dpi_for_window -eq $O.dpi[0]) -and ($s2.panel[3] -eq [int][math]::Round(170 * $O.dpi[0] / 96.0)) }
  Inject "move $($OR[0] + $OR[2] - 40) $($OR[1] + 40)" | Out-Null
  Start-Sleep 0.4
  Shot 05-second-monitor (PanelRegion)
  Check 'the panel is drawn on the second monitor, blended over its game (20,43,73 +-3)' { Near (Pixel $bg_x $bg_y).bitblt @(20, 43, 73) 3 }
  $script:hit = 'second-monitor'
  ClickCase reading-panel-body $body_x $body_y game
  ClickCase reading-grip $grip_x $grip_y overlay
  Ctl arrange | Out-Null
  ClickCase arrange-panel $body_x $body_y overlay
  ClickCase arrange-outside $away_x $away_y game
  Ctl read | Out-Null
  foreach ($c in 'reading-panel-body', 'reading-grip', 'arrange-panel', 'arrange-outside') {
    Check "second monitor, split: $c reaches the $(Cell second-monitor $c 3)" { CaseOk second-monitor $c }
  }
  $m_mark = (LineCount "$Run\overlay.jsonl") + 1
  Ctl monitor $M.device | Out-Null
  Start-Sleep 1
  $s3 = Status
  Check "ctl monitor $($M.device) (by device name) moves it back, at $($M.dpi[0]) DPI again" {
    ((J $s3.window_rect) -eq (J $MR)) -and ($s3.dpi -eq $M.dpi[0]) -and ($s3.panel[3] -eq [int][math]::Round(170 * $M.dpi[0] / 96.0)) }
  Check 'no foreground change or activation in either game''s log went to an overlay window' { (NeverToOverlay "$Run\game-GAME.jsonl") -and (NeverToOverlay "$Run\game-GAME-M1.jsonl") }
  Ctl status | Out-Null
  Start-Sleep 0.3
  $cnt = Counts
  Check 'with MA_NOACTIVATE back on, the overlay was not activated, focused or sent a key on the second monitor or the way back' {
    $cnt.activate -eq $cntAfterExperiment.activate -and $cnt.setfocus -eq $cntAfterExperiment.setfocus -and $cnt.keydown -eq 0 }
} else { Info "GAME-M1 did not start, or a window that is not the test's covers monitor ${Other}: second-monitor checks skipped (nothing clicked there)" }

# 9. Quit.
$script:gameLog = "$Run\game-GAME.jsonl"
Activate GAME $cx $cy | Out-Null
Ctl quit | Out-Null
Start-Sleep 1.5
Check 'after a click on the game and the overlay quitting, the game is the foreground window' { (Fg).title -eq 'GAME' }
Check 'the overlay process exited after quit' { $script:overlayProc.HasExited }
Finish 'done'
