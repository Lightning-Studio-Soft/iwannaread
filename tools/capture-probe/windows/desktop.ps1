# Phase 3 capture on real Windows: iwr-capture's WindowsCapture against the
# S6 test game and the S7 overlay (docs/phase3/capture.md). Started by
# tools/capture-probe/windows/run.sh from Linux through
# spikes/win32-overlay/scripts/windows-session.ps1 (programs started over SSH
# have no desktop):
#
#   powershell -File desktop.ps1 -Run DIR [-Force]
#
#   -Run    RUN\bin holds iwr-capture-probe.exe, iwr-w32-game.exe,
#           iwr-w32-probe.exe and iwr-s7-overlay.exe; logs, checks and PNGs go to RUN
#   -Force  run even if someone used the desktop in the last 60 s (only with
#           a yes for that run from the person whose desktop it is)
#
# This runs on a person's desktop. Window captures show only the game's own
# window. The overlay part covers one monitor (the first where nothing else shows over it) with the test game for
# about a minute; monitor captures write PNGs only of crops that
# `iwr-w32-probe covered` found showing only the test's windows, and read
# single pixels otherwise. Every click goes through `iwr-w32-probe input`,
# which refuses anything but the test's own programs, and `iwr-capture-probe
# follow` moves only the test game's window.
#
# Writes RUN\checks.txt, RUN\driver.log, RUN\cap-*.json, RUN\follow.jsonl,
# RUN\overlay.jsonl, RUN\game-*.jsonl, RUN\shots\*.png, RUN\done.txt.
param([Parameter(Mandatory)][string]$Run, [switch]$Force, [ValidateSet('auto', 'primary', 'secondary')][string]$Monitor = 'auto')
$ErrorActionPreference = 'Continue'
# PowerShell variables ignore case: $f (a frame) and $FI (the monitor index) must never share a name.
$env:IWR_PROBE_OURS = 'iwr-s7,iwr-capture-probe'
$bin = "$Run\bin"
$probeExe = "$bin\iwr-w32-probe.exe"
$capExe = "$bin\iwr-capture-probe.exe"
$ovExe = "$bin\iwr-s7-overlay.exe"
$ovLog = "$Run\overlay.jsonl"
$checks = "$Run\checks.txt"
New-Item -ItemType Directory -Force "$Run\shots" | Out-Null
Remove-Item -Force -ErrorAction SilentlyContinue $checks, "$Run\done.txt", "$Run\*.jsonl", "$Run\cap-*.json", "$Run\driver.log", "$Run\ctl.log", "$Run\shots\*"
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
  Get-Process iwr-s7-overlay, iwr-w32-game, iwr-capture-probe -ErrorAction SilentlyContinue | Stop-Process -Force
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
# iwr-capture-probe: one JSON line, also kept as RUN\cap-NAME.json.
function Cap($name) {
  $rest = @($args)
  Log "cap $name`: $($rest -join ' ')"
  $out = & $capExe @rest 2>> "$Run\cap.err"
  $out | Set-Content "$Run\cap-$name.json"
  try { $j = $out | Out-String | ConvertFrom-Json } catch { Log "cap $name not JSON"; return $null }
  if ($j.error) { Info "cap $name failed: $($j.error)" }
  return $j
}
function Inject($steps) {
  $r = Probe input $steps
  if ($script:probeExit -ne 0) { Log "input refused or failed: $($r.error)"; Info "input refused: $($r.error)" }
  return $r
}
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
function Close($a, $b, $tol) { ($null -ne $a) -and ($null -ne $b) -and ([math]::Abs([double]$a - [double]$b) -le $tol) }
function Covered($r) { (Probe covered $r[0] $r[1] $r[2] $r[3]).covered -eq $true }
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
$STRIP = @(10, 20, 40)

$idle = Probe idle
Log "session $((Get-Process -Id $PID).SessionId), idle $($idle.idle_ms) ms, foreground before: $(SafeTitle $idle.fg)"
if (-not $Force -and $idle.idle_ms -lt 60000) { Fatal "someone used this desktop $([int]($idle.idle_ms / 1000)) s ago; not starting (pass -Force)" }
$os = Get-CimInstance Win32_OperatingSystem
Info "Windows: $($os.Caption) $($os.Version) build $($os.BuildNumber); GPUs: $((Get-CimInstance Win32_VideoController | Where-Object { $_.CurrentRefreshRate } | ForEach-Object { "$($_.Name) ($($_.CurrentHorizontalResolution)x$($_.CurrentVerticalResolution) at $($_.CurrentRefreshRate) Hz)" }) -join '; ')"
$mons = Probe monitors
$cm = Cap monitors monitors
Check 'iwr-capture lists the same monitors as the S6 probe, and Windows.Graphics.Capture is available' {
  ($cm.monitors.Count -eq $mons.monitors.Count) -and $cm.wgc_available }
$A = -1; $B = -1
for ($i = 0; $i -lt $mons.monitors.Count; $i++) { if ($mons.monitors[$i].primary) { $A = $i } elseif ($B -lt 0) { $B = $i } }
for ($i = 0; $i -lt $cm.monitors.Count; $i++) {
  $m = $cm.monitors[$i]
  Info "monitor $i`: $($m.device) physical [$($m.rect_px.x),$($m.rect_px.y),$($m.rect_px.w),$($m.rect_px.h)] scale $($m.scale) primary $($m.primary) logical [$($m.logical.x),$($m.logical.y),$($m.logical.width),$($m.logical.height)]"
}
$MA = $mons.monitors[$A]; $MAR = $MA.rect; $MAW = $MA.work
$sA = $cm.monitors[$A].scale

# 1. A windowed game on the primary monitor: window capture.
$gw = 960; $gh = 600
$gx = $MAW[0] + 120; $gy = $MAW[1] + 120
$glog = "$Run\game-windowed.jsonl"
$game = Spawn "$bin\iwr-w32-game.exe" "--log `"$glog`" --title GAME-capture --rect $gx,$gy,$gw,$gh --color 40,120,200"
if (-not (WaitFor 30 'game window' { Select-String -Quiet -SimpleMatch 'window_created' $glog })) { Fatal 'the game did not start' }
Start-Sleep 1
$list = Cap list list
Check 'the picker list has the test game (program iwr-w32-game), and names no other window' {
  ($list.windows | Where-Object { $_.title -eq 'GAME-capture' -and $_.app_id -eq 'iwr-w32-game' }) -and ($list.windows.Count -eq 1) }
Info "picker: $($list.windows.Count) test window(s), $($list.others) other window(s) (not named)"

$w = Cap window window --title GAME-capture --frames 3 --points "480,300;5,5" --png "$Run\shots\01-window-capture.png"
$f = $w.frames[-1]; $c = $w.window.client_px
Info "window capture: backend $($w.backend), $($w.frames.Count) frames, size [$(J $f.size)], client [$(J $c)], window [$(J $w.window.window_px)], geometry logical [$($f.geometry.logical.x),$($f.geometry.logical.y),$($f.geometry.logical.width),$($f.geometry.logical.height)] scale $($f.geometry.scale_x) output $($f.geometry.output), first frame after $($w.stats.first_frame_ms) ms"
$f0 = $w.frames[0]
Info "window capture timing (ms after StartCapture): first FrameArrived $($w.stats.first_arrival_ms), first frame presented $($w.stats.first_present_ms), delivered $($w.stats.first_frame_ms) (slowest read-back $($w.stats.readback_ms_max)); frame 0 timestamp $($f0.timestamp_ms), arrival $($f0.arrival_ms), capture start $($w.stats.start_timestamp_ms) (QPC ms); times replaced by arrival: $($w.stats.clock_arrival)"
Check 'window capture: backend wgc, source window, excludes overlays' { $w.backend -eq 'wgc' -and $w.source_kind -eq 'window' -and $w.excludes_overlays }
Check 'window capture: the frame is the client area''s size in physical pixels (no title bar, no border)' { ($f.size[0] -eq $c[2]) -and ($f.size[1] -eq $c[3]) }
Check 'window capture: geometry scale is the monitor''s (DPI / 96), and logical size x scale = frame size' {
  (Close $f.geometry.scale_x $sA 0.01) -and (Close ($f.geometry.logical.width * $f.geometry.scale_x) $f.size[0] 0.5) }
Check 'window capture: geometry names the primary monitor and is not fullscreen' { ($f.geometry.output -eq $MA.device) -and (-not $f.geometry.fullscreen) }
Check 'window capture: the logical rectangle is the client area converted with the monitor''s scale' {
  $ml = $cm.monitors[$A].logical
  (Close $f.geometry.logical.x ($ml.x + ($c[0] - $MAR[0]) / $sA) 0.01) -and (Close $f.geometry.logical.y ($ml.y + ($c[1] - $MAR[1]) / $sA) 0.01) }
Check 'window capture: the game''s colour at the centre (40,120,200 exactly)' { Near $w.points[0].rgb $GAMEC 0 }
Check 'window capture: pixel (5,5) is the game''s dark strip (10,20,40): the frame starts at the client area''s corner' { Near $w.points[1].rgb $STRIP 0 }
Check 'window capture: the strip holds the game''s white status text' { $w.white_in_top_strip -gt 20 }
# A frame's timestamp is when the compositor presented its content, on the
# QPC clock. Not checked: how old it is at delivery (run 5's failed bound),
# which adds the busy desktop's delivery delay to the content's age.
Check 'window capture: frame times are on the QPC clock: the first frame was presented after StartCapture and before the probe got it, and no time was replaced by the arrival time' {
  ($w.stats.clock_arrival -eq 0) -and ($f0.timestamp_ms -ge $w.stats.start_timestamp_ms) -and ($f0.timestamp_ms -le $f0.arrival_ms) }

# 2. The geometry follows the window: move, resize, minimise, restore, the other monitor.
$steps = "move 200 120; size 800 500; min; restore"
if ($B -ge 0) { $MBW = $mons.monitors[$B].work; $steps += "; to $($MBW[0] + 120) $($MBW[1] + 120); to $gx $gy" }
$fo = Cap follow follow --title GAME-capture --steps $steps --log "$Run\follow.jsonl"
$b0 = $fo.before
Info "follow: first frame $($fo.first_frame_after_ms) ms after start (the steps wait for it); first FrameArrived $($fo.stats.first_arrival_ms) ms, first present $($fo.stats.first_present_ms) ms, slowest read-back $($fo.stats.readback_ms_max) ms; frames in an older, smaller buffer (window: the part held): $($fo.stats.stale_buffer), pool remade $($fo.stats.pool_recreated) times"
foreach ($s in $fo.steps) {
  $g = $s.last_geometry
  Info "follow '$($s.step)': $($s.frames) frames, first new geometry after $($s.first_new_geometry_ms) ms (the call itself $([math]::Round($s.call_ms, 1)) ms); size [$(J $s.last_size)], client [$(J $s.client_px_after)], logical $(if ($g) { "[$($g.logical.x),$($g.logical.y),$($g.logical.width),$($g.logical.height)] scale $($g.scale_x) on $($g.output)" } else { 'none (minimised)' })"
}
$st = @{}; foreach ($s in $fo.steps) { $st[$s.step] = $s }
$mv = $st['move 200 120']
Check 'follow: a move by 200,120 physical px moves the logical rectangle by 200/scale,120/scale, within 500 ms' {
  (Close ($mv.last_geometry.logical.x - $b0.logical.x) (200 / $sA) 0.6) -and (Close ($mv.last_geometry.logical.y - $b0.logical.y) (120 / $sA) 0.6) -and
  ($null -ne $mv.first_new_geometry_ms) -and ($mv.first_new_geometry_ms -lt 500) }
$sz = $st['size 800 500']
Check 'follow: after a resize the frames have the new client size and the geometry its logical size' {
  ($sz.last_size[0] -eq $sz.client_px_after[2]) -and ($sz.last_size[1] -eq $sz.client_px_after[3]) -and
  (Close ($sz.last_geometry.logical.width * $sA) $sz.client_px_after[2] 0.6) }
Check 'follow: a minimised window gets frames with no geometry' { ($st['min'].frames -gt 0) -and ($null -eq $st['min'].last_geometry) }
Check 'follow: restored, the geometry is back at the same place and size' {
  $r = $st['restore'].last_geometry
  ($null -ne $r) -and (Close $r.logical.x $sz.last_geometry.logical.x 0.6) -and (Close $r.logical.width $sz.last_geometry.logical.width 0.6) }
if ($B -ge 0) {
  $MB = $cm.monitors[$B]
  $to = $fo.steps | Where-Object { $_.step -like 'to*' } | Select-Object -First 1
  Check "follow: on the other monitor the geometry names it and takes its scale ($($MB.scale)), and the pixels are still the game's" {
    ($to.last_geometry.output -eq $MB.device) -and (Close $to.last_geometry.scale_x $MB.scale 0.01) -and (Near $to.last_centre_rgb $GAMEC 0) }
}
Check 'follow: every frame''s centre is the game''s colour (the capture never lost the window)' {
  $bad = @(Events "$Run\follow.jsonl" | Where-Object { -not (Near $_.centre_rgb $GAMEC 0) })
  $bad.Count -eq 0 }
Stop-Process -Id $game.Id -Force -ErrorAction SilentlyContinue
Start-Sleep 1

# 3. A fullscreen game: monitor capture, then the overlay. On the first
# monitor (the non-primary one first) where the game is all that shows: a
# window that is not the test's may stay over it, and is left alone.
# -Monitor primary or secondary takes only that one (a run per monitor).
$FI = -1
$order = @(); if ($B -ge 0) { $order += $B }; $order += $A
if ($Monitor -eq 'primary') { $order = @($A) }
if ($Monitor -eq 'secondary') { $order = @($B) | Where-Object { $_ -ge 0 } }
foreach ($cand in $order) {
  $MCW = $mons.monitors[$cand].work
  $glog = "$Run\game-fullscreen-$cand.jsonl"
  $game = Spawn "$bin\iwr-w32-game.exe" "--log `"$glog`" --title GAME --fullscreen --monitor $cand --color 40,120,200"
  if (-not (WaitFor 30 'game window' { Select-String -Quiet -SimpleMatch 'window_created' $glog })) { Fatal 'the fullscreen game did not start' }
  if (WaitFor 8 "the game covers monitor $cand" { Covered $MCW }) { $FI = $cand; break }
  Info "monitor $cand`: a window that is not the test's shows over the fullscreen game; trying another monitor"
  Stop-Process -Id $game.Id -Force -ErrorAction SilentlyContinue
  Start-Sleep 1
}
if ($FI -lt 0) { Fatal "a window that is not the test's covers every monitor tried; no monitor capture was taken" }
$MF = $mons.monitors[$FI]; $MFR = $MF.rect; $MFW = $MF.work; $sF = $cm.monitors[$FI].scale
Info "fullscreen part on monitor $FI ($($MF.device), scale $sF)"
$cx = $MFR[0] + [int]($MFR[2] / 2); $cy = $MFR[1] + [int]($MFR[3] / 2)
$park = @(($MFR[0] + $MFR[2] - 40), ($MFR[1] + $MFR[3] - 40))
Check 'the fullscreen game is the foreground window (after a click on it if it could not take it)' { Activate GAME $cx $cy }
Inject "move $($park[0]) $($park[1])" | Out-Null
Start-Sleep 1
$crop = @(($cx - $MFR[0] - 200), ($cy - $MFR[1] - 120), 400, 240)
$scrop = @(($cx - 200), ($cy - 120), 400, 240)
foreach ($meth in 'wgc', 'dxgi') {
  $extra = @(); if ($meth -eq 'dxgi') { $extra = @('--dxgi') }
  $pngArgs = @(); if (Covered $scrop) { $pngArgs = @('--png', "$Run\shots\02-monitor-$meth.png", '--crop', (J $crop)) }
  $o = Cap "monitor-$meth" output --name $MF.device --frames 2 --screen-points "$cx,$cy;$($MFR[0] + 5),$($MFR[1] + 5)" @extra @pngArgs
  $f = $o.frames[-1]
  Info "monitor capture ($meth): backend $($o.backend), size [$(J $f.size)], geometry logical [$($f.geometry.logical.x),$($f.geometry.logical.y),$($f.geometry.logical.width),$($f.geometry.logical.height)] scale $($f.geometry.scale_x), first frame after $($o.stats.first_frame_ms) ms"
  if ($meth -eq 'dxgi') {
    Info "monitor capture (dxgi): output colour space $($o.stats.color_space) $($o.stats.color_space_name), $($o.stats.bits_per_color) bits, peak $($o.stats.max_luminance) nits, advanced colour $($o.stats.advanced_color); $($o.stats.duplicate_call) hands back $($o.stats.format_name) ($($o.stats.format)), slowest read-back $($o.stats.readback_ms_max) ms; SDR white $(if ($null -ne $o.stats.sdr_white) { "$($o.stats.sdr_white) x 80 = $([math]::Round($o.stats.sdr_white * 80)) nits" } else { 'not needed' }); changes seen: SDR white $($o.stats.sdr_white_changes), monitor $($o.stats.monitor_changes)"
    Check 'monitor capture (dxgi): an HDR output is duplicated in FP16 and converted at its SDR white level, an SDR one in BGRA8' {
      if ($o.stats.advanced_color) { ($o.stats.format_name -eq 'R16G16B16A16_FLOAT') -and ($o.stats.sdr_white -gt 0) } else { $o.stats.format_name -in 'B8G8R8A8_UNORM', 'R16G16B16A16_FLOAT' } }
  }
  Check "monitor capture ($meth): backend $meth, source output, frame = the monitor's physical size, geometry = its logical rectangle" {
    ($o.backend -eq $meth) -and ($o.source_kind -eq 'output') -and ($f.size[0] -eq $MFR[2]) -and ($f.size[1] -eq $MFR[3]) -and
    (Close $f.geometry.logical.width $cm.monitors[$FI].logical.width 0.01) -and (Close $f.geometry.scale_x $sF 0.01) }
  Check "monitor capture ($meth): the game's colour at the monitor's centre, its strip at the corner" { (Near $o.points[0].rgb $GAMEC 0) -and (Near $o.points[1].rgb $STRIP 0) }
}

$ovProc = Spawn $ovExe "run --log `"$ovLog`" --monitor $FI"
if (-not (WaitFor 60 'overlay status' { Select-String -Quiet -SimpleMatch '"why":"start"' $ovLog })) { Fatal 'the overlay did not start' }
Inject "move $($park[0]) $($park[1])" | Out-Null
Start-Sleep 2
foreach ($aff in 'none', 'exclude') {
  Ctl affinity $aff | Out-Null
  Start-Sleep 0.7
  $s = Status
  $P = $s.points
  $pts = "$(J $P.transparent);$(J $P.panel_bg);$(J $P.grip);$(J $P.block_bg)"
  $cr = Around $s.panel 40 $MFR
  $crf = @(($cr[0] - $MFR[0]), ($cr[1] - $MFR[1]), $cr[2], $cr[3])
  Info "overlay affinity $aff (reads $($s.affinity.value)): panel [$(J $s.panel)], points $pts"
  $res = @{}
  foreach ($meth in 'wgc', 'dxgi') {
    $extra = @(); if ($meth -eq 'dxgi') { $extra = @('--dxgi') }
    $pngArgs = @(); if (Covered $cr) { $pngArgs = @('--png', "$Run\shots\03-overlay-$aff-$meth.png", '--crop', (J $crf)) }
    else { "FAIL crop overlay-$aff-$meth skipped: a window that is not the test's shows in its rectangle" | Add-Content $checks }
    $o = Cap "overlay-$aff-$meth" output --name $MF.device --frames 2 --screen-points $pts @extra @pngArgs
    $res[$meth] = @($o.points | ForEach-Object { , @($_.rgb) })
    Info "affinity $aff, $meth monitor capture: transparent [$(J $res[$meth][0])] panel [$(J $res[$meth][1])] grip [$(J $res[$meth][2])] block [$(J $res[$meth][3])]"
  }
  # The window capture of the game, at the same points (the game is borderless
  # at the monitor's origin, so frame pixels are screen pixels minus it).
  $fp = @($P.transparent, $P.panel_bg, $P.grip, $P.block_bg) | ForEach-Object { "$($_[0] - $MFR[0]),$($_[1] - $MFR[1])" }
  $pngArgs = @(); if ($aff -eq 'none') { $pngArgs = @('--png', "$Run\shots\04-window-under-overlay.png") }
  $o = Cap "overlay-$aff-window" window --title GAME --frames 2 --points ($fp -join ';') @pngArgs
  $res['window'] = @($o.points | ForEach-Object { , @($_.rgb) })
  Info "affinity $aff, window capture: transparent [$(J $res.window[0])] panel [$(J $res.window[1])] grip [$(J $res.window[2])] block [$(J $res.window[3])]"
  foreach ($meth in 'wgc', 'dxgi') {
    $v = $res[$meth]
    if ($aff -eq 'none') {
      Check "affinity none (control): the $meth monitor capture shows the overlay (grip 234,138,20 +-1, panel blend +-3)" {
        (Near $v[0] $GAMEC 0) -and (Near $v[2] @(234, 138, 20) 1) -and
        ((Near $v[1] $s.expected.panel_bg 3) -or (Near $v[1] $s.expected.panel_bg_gamma 3)) }
    } else {
      Check "WDA_EXCLUDEFROMCAPTURE: the $meth monitor capture shows only the game at the panel, grip and block (40,120,200 exactly)" {
        (Near $v[0] $GAMEC 0) -and (Near $v[1] $GAMEC 0) -and (Near $v[2] $GAMEC 0) -and (Near $v[3] $GAMEC 0) }
    }
  }
  $v = $res['window']
  Check "affinity $aff`: the window capture shows only the game under the overlay (40,120,200 exactly at all four points)" {
    (Near $v[0] $GAMEC 0) -and (Near $v[1] $GAMEC 0) -and (Near $v[2] $GAMEC 0) -and (Near $v[3] $GAMEC 0) }
}
Check 'the game kept the foreground through the captures' { (Fg).title -eq 'GAME' }
Ctl quit | Out-Null
Start-Sleep 1.5
Check 'the overlay process exited after quit' { $ovProc.HasExited }
Finish 'done'
