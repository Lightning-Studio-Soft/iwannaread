# S7 on real Windows: the iced DirectComposition overlay's checks on the
# logged-in desktop (DWM, display affinity, activation rules, mixed DPI).
# See docs/spikes/S7-win32-iced.md. Started by scripts/windows.sh from Linux
# through spikes/win32-overlay/scripts/windows-session.ps1 (programs started
# over SSH have no desktop):
#
#   powershell -File windows.ps1 -Run DIR [-Monitor N] [-Other N] [-Force]
#
#   -Run      RUN\bin holds iwr-s7-overlay.exe, iwr-w32-game.exe and
#             iwr-w32-probe.exe; logs, checks and captures go to RUN
#   -Monitor  the monitor (EnumDisplayMonitors index) for the main suite;
#             default: the primary
#   -Other    a second monitor for the move and mixed-DPI checks; default:
#             the first other one
#   -Force    run even if someone used the desktop in the last 60 s
#
# This runs on a person's desktop. The test's windows cover the monitors while
# it runs (about two minutes), nothing is clicked or captured until they are
# all that shows there, and every injected click goes through
# `iwr-w32-probe input`, which refuses to click anything but the test's own
# programs (iwr-w32-*, and iwr-s7-* through IWR_PROBE_OURS) or to type unless
# one of them is in the foreground.
#
# Writes RUN\checks.txt (PASS / FAIL / INFO lines), RUN\hit-matrix.tsv,
# RUN\overlay.jsonl, RUN\game-*.jsonl, RUN\shots\NN-*.bmp, RUN\done.txt.
param([Parameter(Mandatory)][string]$Run, [int]$Monitor = -1, [int]$Other = -1, [switch]$Force)
$ErrorActionPreference = 'Continue'
$env:IWR_PROBE_OURS = 'iwr-s7,iwr-novel'
$bin = "$Run\bin"
$probeExe = "$bin\iwr-w32-probe.exe"
$ovExe = "$bin\iwr-s7-overlay.exe"
$ovLog = "$Run\overlay.jsonl"
$checks = "$Run\checks.txt"
$matrix = "$Run\hit-matrix.tsv"
New-Item -ItemType Directory -Force "$Run\shots" | Out-Null
Remove-Item -Force -ErrorAction SilentlyContinue $checks, $matrix, "$Run\done.txt", "$Run\*.jsonl", "$Run\driver.log", "$Run\ctl.log", "$Run\shots\*"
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
  Get-Process iwr-s7-overlay, iwr-w32-game, iwr-novel -ErrorAction SilentlyContinue | Stop-Process -Force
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
# GUI programs start as a launcher would: CreateProcess with no show-window
# flags (Start-Process asks for SW_SHOWNORMAL).
function Spawn($exe, $argString) {
  $psi = New-Object System.Diagnostics.ProcessStartInfo $exe, $argString
  $psi.UseShellExecute = $false
  [System.Diagnostics.Process]::Start($psi)
}
function Ctl {
  $a = ($args | ForEach-Object { if ("$_" -match '\s') { "`"$_`"" } else { "$_" } }) -join ' '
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
function Status { Events $ovLog | Where-Object { $_.event -eq 'status' } | Select-Object -Last 1 }
function Counts {
  $h = @{}
  [regex]::Matches((Status).counts, '(\w+): (\d+)') | ForEach-Object { $h[$_.Groups[1].Value] = [int]$_.Groups[2].Value }
  $h
}
function J($x) { ($x | ForEach-Object { $_ }) -join ',' }
function Near($got, $want, $tol) {
  if ($null -eq $got -or $null -eq $want) { return $false }
  for ($i = 0; $i -lt 3; $i++) { if ([math]::Abs([int]$got[$i] - [int]$want[$i]) -gt $tol) { return $false } }
  return $true
}
function Pixel($pt) { (Probe pixels "$($pt[0]),$($pt[1])").pixels[0] }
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
# A rectangle with a margin, clipped to the monitor.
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
function NClick($file) { @(Select-String -SimpleMatch '"event":"click"' $file -ErrorAction SilentlyContinue).Count }
# ClickCase LABEL POINT EXPECT: the pointer rests 0.5 s, WindowFromPoint is
# recorded, then one click; who logged it decides.
function ClickCase($label, $pt, $expect) {
  $x = $pt[0]; $y = $pt[1]
  $g0 = NClick $script:gameLog; $o0 = NClick $ovLog
  Inject "move $x $y; sleep 250; move $($x + 1) $y; sleep 250" | Out-Null
  $w = Probe point ($x + 1) $y
  $wfp = if ($w.window) { SafeTitle $w.window } else { 'null' }
  Inject 'click' | Out-Null
  Start-Sleep -Milliseconds 600
  $dg = (NClick $script:gameLog) - $g0; $do = (NClick $ovLog) - $o0
  $got = if ($dg -eq 1 -and $do -eq 0) { 'game' } elseif ($do -eq 1 -and $dg -eq 0) { 'overlay' } elseif ($dg -eq 0 -and $do -eq 0) { 'none' } else { "mixed(game=$dg,overlay=$do)" }
  $res = if ($got -eq $expect) { 'ok' } else { 'differs' }
  "$($script:phase)`t$label`t$x,$y`t$expect`t$got`t$wfp`t$res" | Add-Content $matrix
  Log "click $($script:phase)/$label ($x,$y): expected $expect, got $got, WindowFromPoint=$wfp"
}
function Cell($ph, $c, $k) {
  foreach ($l in (Lines $matrix)) { $f = $l -split "`t"; if ($f[0] -eq $ph -and $f[1] -eq $c) { return $f[$k] } }
  return $null
}
function CaseOk($ph, $c) { (Cell $ph $c 6) -eq 'ok' }
function GameLostFocus($file, $from) {
  @(Events $file $from | Where-Object {
      ($_.event -eq 'foreground' -and $_.self -eq $false) -or ($_.event -eq 'activate' -and $_.state -eq 'inactive') -or
      $_.event -eq 'killfocus' -or ($_.event -eq 'ncactivate' -and $_.active -eq $false) -or
      ($_.event -eq 'activateapp' -and $_.active -eq $false) }).Count -gt 0
}
function TypedSince($file, $from) { (@(Events $file $from | Where-Object { $_.event -eq 'char' } | ForEach-Object { [string]$_.ch }) -join '') }
function FgSelfOnInput($file, $from) {
  $e = @(Events $file $from | Where-Object { $_.event -in 'click', 'key' })
  ($e.Count -gt 0) -and (@($e | Where-Object { -not $_.fg_self }).Count -eq 0)
}
function Activate($title, $x, $y) {
  if ((Fg).title -eq $title) { return $true }
  Inject "move $x $y; sleep 300; click; sleep 500" | Out-Null
  return ((Fg).title -eq $title)
}
$GAMEC = @(40, 120, 200)

# ---------------------------------------------------------------------------
$idle = Probe idle
Log "session $((Get-Process -Id $PID).SessionId), idle $($idle.idle_ms) ms, foreground before: $(SafeTitle $idle.fg)"
if (-not $Force -and $idle.idle_ms -lt 60000) { Fatal "someone used this desktop $([int]($idle.idle_ms / 1000)) s ago; not starting (pass -Force)" }
$os = Get-CimInstance Win32_OperatingSystem
Info "Windows: $($os.Caption) $($os.Version) build $($os.BuildNumber); GPUs: $((Get-CimInstance Win32_VideoController | ForEach-Object { $_.Name }) -join '; ')"
$mons = ProbeTo "$Run\monitors.json" monitors
$n = 0; foreach ($m in $mons.monitors) { Info "monitor $n`: $($m.device) rect [$(J $m.rect)] dpi $($m.dpi[0]) primary $($m.primary)"; $n++ }
if ($Monitor -lt 0) { for ($i = 0; $i -lt $mons.monitors.Count; $i++) { if ($mons.monitors[$i].primary) { $Monitor = $i } } }
if ($Other -lt 0) { for ($i = 0; $i -lt $mons.monitors.Count; $i++) { if ($i -ne $Monitor) { $Other = $i; break } } }
$M = $mons.monitors[$Monitor]
$MR = $M.rect
Info "main suite on monitor $Monitor ($($M.device), $($M.dpi[0]) DPI); second monitor $Other"

# 1. The game: a borderless monitor-sized WS_POPUP in a known colour.
$script:gameLog = "$Run\game-GAME.jsonl"
if (-not (StartGame GAME @('--fullscreen', '--monitor', $Monitor))) { Fatal 'the game did not start' }
Start-Sleep 1
$cx = $MR[0] + [int]($MR[2] / 2); $cy = $MR[1] + [int]($MR[3] / 3)
if (-not (WaitFor 5 'the game covers the test monitor' { Covered $M.work })) {
  Fatal "a window that is not the test's covers monitor $Monitor; nothing was clicked or captured"
}
Check 'the game is the foreground window (after a click on it if it could not take it)' { Activate GAME $cx $cy }

# 2. The overlay, display affinity off so that GDI captures show what DWM composes.
$g_mark = (LineCount $script:gameLog) + 1
$script:overlayProc = Spawn $ovExe "run --log `"$ovLog`" --monitor $Monitor --affinity none"
if (-not (WaitFor 60 'overlay status' { Select-String -Quiet -SimpleMatch '"why":"start"' $ovLog })) {
  $err = Events $ovLog | Where-Object { $_.event -in 'fatal', 'render_error' } | Select-Object -First 1
  Fatal "the overlay did not start: $($err.error)"
}
Start-Sleep 1
$park = @(($MR[0] + $MR[2] - 40), ($MR[1] + 40))
Inject "move $($park[0]) $($park[1])" | Out-Null
Start-Sleep 0.5
$s = Status
$wc = Events $ovLog | Where-Object { $_.event -eq 'window_created' } | Select-Object -First 1
Info "GPU: $($wc.gpu | ConvertTo-Json -Compress); init $($wc.gpu_init_ms) ms; SetLayeredWindowAttributes ok $($wc.layered_attributes_ok)"
Check 'wgpu runs on DX12 with a DirectComposition swap chain (DxgiFromVisual) and premultiplied alpha' {
  ($wc.gpu.backend -eq 'Dx12') -and ($wc.gpu.swapchain -eq 'DxgiFromVisual') -and ($wc.gpu.alpha_mode -eq 'PreMultiplied') }
Check 'overlay extended styles: NOACTIVATE TOOLWINDOW TOPMOST NOREDIRECTIONBITMAP, plus LAYERED TRANSPARENT for click-through' {
  ($s.ex_style -join ',') -eq 'LAYERED,TRANSPARENT,TOPMOST,NOACTIVATE,TOOLWINDOW,NOREDIRECTIONBITMAP' }
Check 'overlay style is WS_POPUP|WS_VISIBLE|WS_CLIPSIBLINGS (0x94000000)' { $s.style -eq '0x94000000' }
Check 'SetLayeredWindowAttributes(255, LWA_ALPHA) succeeds on the no-redirection-bitmap window' { $wc.layered_attributes_ok }
Check 'the overlay covers its monitor (one surface per output)' { (J $s.window_rect) -eq (J $MR) }
Check 'the overlay runs Per-Monitor V2 DPI aware (thread awareness 2)' {
  $e = Events $ovLog | Where-Object { $_.event -eq 'start' } | Select-Object -First 1
  $e.set_ok -and $e.thread_awareness -eq 2 }
Check "iced lays the panel out at the monitor's DPI ($($M.dpi[0])): height round(170 x scale)" {
  ($s.dpi -eq $M.dpi[0]) -and ($s.dpi_for_window -eq $M.dpi[0]) -and ($s.panel[3] -eq [int][math]::Round(170 * $M.dpi[0] / 96.0)) }
Check 'iced rendered a frame the size of the monitor, without errors' {
  ($s.last_render.size[0] -eq $MR[2]) -and ($s.last_render.size[1] -eq $MR[3]) -and ((Counts).render_errors -eq 0) }
Info "first render: $($s.last_render | ConvertTo-Json -Compress)"
Check 'the Reading-mode input window covers only the grip and has no redirection bitmap' {
  (@($s.inputs).Count -eq 1) -and ((J $s.inputs[0].rect) -eq (J $s.grip)) -and (($s.inputs[0].ex_style -join ',') -eq 'TOPMOST,NOACTIVATE,TOOLWINDOW,NOREDIRECTIONBITMAP') }
Check 'starting the overlay did not move the foreground, activation or focus' { -not (GameLostFocus $script:gameLog $g_mark) }

# 3. Per-pixel alpha, by pixel probes on DWM's composed picture.
$P = $s.points
$E = $s.expected
Shot 01-reading (Around $s.panel 40 $MR)
Shot 02-block (Around $s.block 40 $MR)
$p_tr = (Pixel $P.transparent).bitblt; $p_bg = (Pixel $P.panel_bg).bitblt; $p_gr = (Pixel $P.grip).bitblt; $p_bl = (Pixel $P.block_bg).bitblt
Info "DWM-composed pixels (affinity none): transparent [$(J $p_tr)], panel background [$(J $p_bg)] (linear-light blend [$(J $E.panel_bg)], sRGB-space blend [$(J $E.panel_bg_gamma)]), grip [$(J $p_gr)], block background [$(J $p_bl)] (linear [$(J $E.block_bg)], sRGB-space [$(J $E.block_bg_gamma)])"
Check 'per-pixel alpha: where iced drew nothing (alpha 0) the game shows exactly (40,120,200)' { Near $p_tr $GAMEC 0 }
Check 'per-pixel alpha: the opaque grip is exactly its colour (234,138,20 +-1)' { Near $p_gr @(234, 138, 20) 1 }
Check 'per-pixel alpha: the panel background (alpha 180) is the premultiplied blend over the game (+-3)' { (Near $p_bg $E.panel_bg 3) -or (Near $p_bg $E.panel_bg_gamma 3) }
Check 'per-pixel alpha: the in-place block (alpha 235) is the premultiplied blend over the game (+-3)' { (Near $p_bl $E.block_bg 3) -or (Near $p_bl $E.block_bg_gamma 3) }
Info "blend model that matches: panel $(if (Near $p_bg $E.panel_bg 3) { 'linear-light (sRGB view)' } elseif (Near $p_bg $E.panel_bg_gamma 3) { 'sRGB-space' } else { 'neither' })"

# 4. WDA_EXCLUDEFROMCAPTURE.
$a_mark = (LineCount $ovLog) + 1
Ctl affinity exclude | Out-Null
Start-Sleep 0.5
$e = Events $ovLog $a_mark | Where-Object { $_.event -eq 'affinity' } | Select-Object -Last 1
Check 'SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE) succeeds on the DirectComposition window and reads back 0x11' { $e.set_ok -and $e.get_value -eq 17 }
Check 'the input window takes the same affinity (0x11)' { (@($e.inputs).Count -gt 0) -and (@($e.inputs | Where-Object { -not $_.set_ok -or $_.get_value -ne 17 }).Count -eq 0) }
$px = Probe pixels "$(J $P.panel_bg)" "$(J $P.grip)" "$(J $P.block_bg)"
Info "GDI capture with exclusion: panel bg $(J $px.pixels[0].bitblt) / CAPTUREBLT $(J $px.pixels[0].captureblt); grip $(J $px.pixels[1].bitblt); block $(J $px.pixels[2].bitblt)"
Check 'with WDA_EXCLUDEFROMCAPTURE a GDI capture (BitBlt, with and without CAPTUREBLT) shows only the game at the panel, the grip and the block' {
  (Near $px.pixels[0].bitblt $GAMEC 0) -and (Near $px.pixels[0].captureblt $GAMEC 0) -and (Near $px.pixels[1].bitblt $GAMEC 0) -and
  (Near $px.pixels[1].captureblt $GAMEC 0) -and (Near $px.pixels[2].bitblt $GAMEC 0) -and (Near $px.pixels[2].captureblt $GAMEC 0) }
Shot 03-excluded (Around $s.panel 40 $MR)
Ctl affinity none | Out-Null
Start-Sleep 0.5
Check 'with affinity back to none the capture shows the panel again' { (Near (Pixel $P.grip).bitblt @(234, 138, 20) 1) }

# 5. Reading mode: click-through except the grip.
"phase`tcase`tpoint`texpected`tgot`tWindowFromPoint`tresult" | Set-Content $matrix
$script:phase = 'reading'
ClickCase panel-body $P.panel_body game
ClickCase transparent $P.transparent game
ClickCase block $P.block_body game
ClickCase grip $P.grip overlay
foreach ($c in 'panel-body', 'transparent', 'block', 'grip') { Check "Reading mode: a click on the $c reaches the $(Cell reading $c 3)" { CaseOk reading $c } }
Check 'Reading mode: WindowFromPoint is the game at the panel body and the input window at the grip' {
  ((Cell reading panel-body 5) -eq 'GAME') -and ((Cell reading grip 5) -eq 'iwannaread-overlay-input') }

# 6. Arrange mode: the panel takes the pointer and drags.
$script:phase = 'arrange'
Ctl arrange | Out-Null
Start-Sleep 0.3
$s = Status
Check 'Arrange mode: the input window covers the panel' { (@($s.inputs).Count -eq 1) -and ((J $s.inputs[0].rect) -eq (J $s.panel)) }
Inject "move $($park[0]) $($park[1])" | Out-Null
Start-Sleep 0.3
Shot 04-arrange (Around $s.panel 40 $MR)
$pa = (Pixel $P.panel_bg).bitblt
Info "Arrange mode, the input window without a redirection bitmap over the panel: panel background [$(J $pa)] (Reading mode: [$(J $p_bg)])"
Check 'Arrange mode: the input window (no redirection bitmap, no content) is invisible: the panel background is unchanged' { Near $pa $p_bg 0 }
# S6's input window for comparison: layered at constant alpha 1/255.
Ctl inputs layered | Out-Null
Start-Sleep 0.3
$pl = (Pixel $P.panel_bg).bitblt
Info "the same with S6's layered alpha-1/255 input window: panel background [$(J $pl)]"
if (-not (Near $pa $p_bg 0) -and (Near $pl $p_bg 1)) { Info 'keeping the layered input windows for the rest of the run' } else { Ctl inputs noredirect | Out-Null }
ClickCase panel-body $P.panel_body overlay
ClickCase transparent $P.transparent game
ClickCase block $P.block_body game
foreach ($c in 'panel-body', 'transparent', 'block') { Check "Arrange mode: a click on the $c reaches the $(Cell arrange $c 3)" { CaseOk arrange $c } }
$sc = $s.dpi / 96.0
$bx = $P.panel_body[0] - [int](200 * $sc); $by = $P.panel_body[1]
$steps = "move $bx $by; sleep 300; move $($bx + 1) $by; sleep 300; down; sleep 200"
foreach ($dy in 20, 50, 80, 120, 160, 190, 200) { $steps += "; move $($bx + 1) $($by - [int]($dy * $sc)); sleep 50" }
Inject ($steps + '; sleep 200; up; sleep 500') | Out-Null
$d = Events $ovLog | Where-Object { $_.event -eq 'drag_end' } | Select-Object -Last 1
Check 'Arrange mode: a drag moved the panel 200 logical px up, redrawn by iced as it moved' {
  ($d.panel[1] -eq ($s.panel[1] - [int](200 * $sc))) -and ($d.moves -gt 3) }
Inject "move $($park[0]) $($park[1])" | Out-Null
Start-Sleep 0.3
$s2 = Status
# The panel's old and new places together.
$u = @($s.panel[0], $s2.panel[1], $s.panel[2], ($s.panel[1] + $s.panel[3] - $s2.panel[1]))
Shot 05-arrange-dragged (Around $u 40 $MR)
Ctl panel ($s.panel[0] - $MR[0]) ($s.panel[1] - $MR[1]) $s.panel[2] $s.panel[3] | Out-Null
Ctl read | Out-Null

# 7. Mode toggles and re-shows never move focus.
$script:phase = 'toggles'
$t_mark = (LineCount $script:gameLog) + 1
$fgOk = 0; $fgN = 0; $hiddenOk = 0; $shownOk = 0
for ($i = 1; $i -le 3; $i++) {
  foreach ($verb in 'arrange', 'read', 'toggle', 'toggle', 'hide', 'show') {
    Ctl $verb | Out-Null
    Start-Sleep -Milliseconds 300
    $fgN++; if ((Fg).title -eq 'GAME') { $fgOk++ }
    if ($verb -eq 'hide' -and (Near (Pixel $P.grip).bitblt $GAMEC 0)) { $hiddenOk++ }
    if ($verb -eq 'show' -and (Near (Pixel $P.grip).bitblt @(234, 138, 20) 1)) { $shownOk++ }
  }
}
# A re-show in Arrange mode too, then back to Reading.
Ctl arrange | Out-Null; Ctl hide | Out-Null; Ctl show | Out-Null
$fgN++; if ((Fg).title -eq 'GAME') { $fgOk++ }
$sA = Status
Check 'a re-show in Arrange mode brings back the panel-sized input window' { (@($sA.inputs).Count -eq 1) -and ((J $sA.inputs[0].rect) -eq (J $sA.panel)) }
Ctl read | Out-Null
Check "the game stayed the foreground window after each of $fgN toggles, hides and shows" { $fgOk -eq $fgN }
Check 'hide removes the overlay from the screen (the game shows at the grip, 3 of 3)' { $hiddenOk -eq 3 }
Check 'show brings it back without a redraw (the grip is drawn again, 3 of 3)' { $shownOk -eq 3 }
ClickCase grip-after-reshow $P.grip overlay
ClickCase panel-body-after-reshow $P.panel_body game
Check 'after the re-shows Reading mode still takes the grip and lets the panel body through' { (CaseOk toggles grip-after-reshow) -and (CaseOk toggles panel-body-after-reshow) }
$k_mark = (LineCount $script:gameLog) + 1
Inject "move $($P.panel_body[0]) $($P.panel_body[1]); sleep 300; type s7win" | Out-Null
Start-Sleep 1
Check 'keys typed with the pointer over the overlay reach the game' { (TypedSince $script:gameLog $k_mark) -eq 's7win' }
Check 'the game never lost foreground, activation or focus during the toggles, re-shows, clicks and keys' { -not (GameLostFocus $script:gameLog $g_mark) }
Ctl status | Out-Null
Start-Sleep 0.3
$cnt = Counts
Info "overlay counters: $((Status).counts)"
Check 'the overlay was never activated, focused or sent a key (activate, setfocus, keydown = 0)' { $cnt.activate -eq 0 -and $cnt.setfocus -eq 0 -and $cnt.keydown -eq 0 }
Check 'WM_MOUSEACTIVATE was answered MA_NOACTIVATE on the overlay''s clicks' { $cnt.mouseactivate -gt 0 }
Check 'every game click and key logged GetForegroundWindow() == the game' { FgSelfOnInput $script:gameLog $g_mark }

# 8. The second monitor (mixed DPI here): the same HWND moves there and back.
$O = $mons.monitors[$Other]
$OR = $O.rect
if ($null -ne $O -and (StartGame GAME-M1 @('--fullscreen', '--monitor', $Other)) -and (WaitFor 5 'GAME-M1 covers the second monitor' { Covered $O.work })) {
  Start-Sleep 1
  Activate GAME-M1 ($OR[0] + [int]($OR[2] / 2)) ($OR[1] + [int]($OR[3] / 3)) | Out-Null
  $script:gameLog = "$Run\game-GAME-M1.jsonl"
  $m1_mark = (LineCount $script:gameLog) + 1
  $m_mark = (LineCount $ovLog) + 1
  Ctl monitor $Other | Out-Null
  Start-Sleep 1
  $s = Status
  $mv = Events $ovLog $m_mark | Where-Object { $_.event -eq 'monitor' } | Select-Object -Last 1
  $dpic = @(Events $ovLog $m_mark | Where-Object { $_.event -eq 'dpichanged' })
  Info "after ctl monitor $Other`: window [$(J $s.window_rect)], dpi $($s.dpi), GetDpiForWindow $($s.dpi_for_window), panel [$(J $s.panel)], render $($s.last_render | ConvertTo-Json -Compress), WM_DPICHANGED: $(($dpic | ForEach-Object { "$($_.dpi) applied $($_.applied)" }) -join '; ')"
  Check "ctl monitor $Other moves the same HWND to $($O.device)" { (J $s.window_rect) -eq (J $OR) }
  if ($O.dpi[0] -ne $M.dpi[0]) {
    Check "moving to the $($O.dpi[0]) DPI monitor sends WM_DPICHANGED with that DPI, and the overlay applies it" {
      (@($dpic | Where-Object { $_.dpi -eq $O.dpi[0] }).Count -gt 0) -and ($mv.dpi_from_wm_dpichanged -eq $O.dpi[0]) }
  }
  Check "iced re-lays out at $($O.dpi[0]) DPI (panel height round(170 x scale)) into a swap chain resized to the monitor" {
    ($s.dpi -eq $O.dpi[0]) -and ($s.dpi_for_window -eq $O.dpi[0]) -and ($s.panel[3] -eq [int][math]::Round(170 * $O.dpi[0] / 96.0)) -and
    ($s.last_render.size[0] -eq $OR[2]) -and ($s.last_render.size[1] -eq $OR[3]) -and ($s.last_render.scale -eq ($O.dpi[0] / 96.0)) }
  $P2 = $s.points; $E2 = $s.expected
  Inject "move $($OR[0] + $OR[2] - 40) $($OR[1] + 40)" | Out-Null
  Start-Sleep 0.4
  Shot 06-second-monitor (Around $s.panel 40 $OR)
  $q = Probe pixels "$(J $P2.transparent)" "$(J $P2.panel_bg)" "$(J $P2.grip)"
  Info "second monitor pixels: transparent $(J $q.pixels[0].bitblt), panel bg $(J $q.pixels[1].bitblt), grip $(J $q.pixels[2].bitblt)"
  Check 'second monitor: per-pixel alpha holds (game exact through alpha 0, grip exact, panel blend +-3)' {
    (Near $q.pixels[0].bitblt $GAMEC 0) -and (Near $q.pixels[2].bitblt @(234, 138, 20) 1) -and
    ((Near $q.pixels[1].bitblt $E2.panel_bg 3) -or (Near $q.pixels[1].bitblt $E2.panel_bg_gamma 3)) }
  $script:phase = 'second-monitor'
  ClickCase panel-body $P2.panel_body game
  ClickCase grip $P2.grip overlay
  foreach ($c in 'panel-body', 'grip') { Check "second monitor, Reading mode: a click on the $c reaches the $(Cell second-monitor $c 3)" { CaseOk second-monitor $c } }
  Check 'second monitor: the game there kept the foreground' { -not (GameLostFocus $script:gameLog $m1_mark) }
  $m_mark = (LineCount $ovLog) + 1
  Ctl monitor $M.device | Out-Null
  Start-Sleep 1
  $s = Status
  $mv = Events $ovLog $m_mark | Where-Object { $_.event -eq 'monitor' } | Select-Object -Last 1
  Check "ctl monitor $($M.device) (by device name) moves it back: WM_DPICHANGED $($M.dpi[0]) applied, iced redrawn at the first monitor's size" {
    ((J $s.window_rect) -eq (J $MR)) -and ($s.dpi -eq $M.dpi[0]) -and ($s.last_render.size[0] -eq $MR[2]) -and
    (($O.dpi[0] -eq $M.dpi[0]) -or ($mv.dpi_from_wm_dpichanged -eq $M.dpi[0])) }
  $script:gameLog = "$Run\game-GAME.jsonl"
  Activate GAME $cx $cy | Out-Null
  Start-Sleep 0.3
  Inject "move $($park[0]) $($park[1])" | Out-Null
  Start-Sleep 0.3
  Shot 07-back-on-first (Around $s.panel 40 $MR)
  Check 'back on the first monitor the panel is drawn as before (grip exact)' { Near (Pixel $s.points.grip).bitblt @(234, 138, 20) 1 }
} else { Info "GAME-M1 did not start, or a window that is not the test's covers monitor ${Other}: second-monitor checks skipped (nothing clicked there)" }

# 9. Over a real game window of ours: the novel mini game (iced, winit, a
# flip-model swap chain), borderless fullscreen. A click on the panel body
# must reach it.
$nlog = "$Run\novel.jsonl"
Remove-Item -Force -ErrorAction SilentlyContinue $nlog
$novel = Spawn "$bin\iwr-novel.exe" "--fullscreen --title GAME-novel --cps 60 --log `"$nlog`""
if ((WaitFor 30 'the novel window' { (Probe windows).windows | Where-Object { $_.window.title -eq 'GAME-novel' } }) -and (WaitFor 8 'the novel covers the test monitor' { Covered $M.work })) {
  Start-Sleep 2
  Activate GAME-novel $cx $cy | Out-Null
  Start-Sleep 1
  $s = Status
  $n0 = @(Events $nlog | Where-Object { $_.event -eq 'input' -and $_.kind -eq 'click' }).Count
  $script:phase = 'novel'
  $x = $s.points.panel_body[0]; $y = $s.points.panel_body[1]
  Inject "move $x $y; sleep 300; move $($x + 1) $y; sleep 300" | Out-Null
  $w = Probe point ($x + 1) $y
  $o0 = NClick $ovLog
  Inject 'click; sleep 800' | Out-Null
  $n1 = @(Events $nlog | Where-Object { $_.event -eq 'input' -and $_.kind -eq 'click' }).Count
  Info "novel: WindowFromPoint at the panel body: $(SafeTitle $w.window); novel clicks logged $n0 -> $n1; overlay clicks $(NClick $ovLog) (was $o0)"
  Check 'a Reading-mode click on the panel body reaches the novel mini game below (its log has the click; the overlay has none)' { ($n1 -eq $n0 + 1) -and ((NClick $ovLog) -eq $o0) }
  Check 'the novel stayed the foreground window' { (Fg).title -eq 'GAME-novel' }
  Inject "move $($park[0]) $($park[1])" | Out-Null
  Start-Sleep 1.5
  Shot 08-over-novel (Around $s.panel 300 $MR)
  Stop-Process -Id $novel.Id -Force -ErrorAction SilentlyContinue
  Start-Sleep 1
} else {
  Info "the novel did not open, or a window that is not the test's covers the monitor: novel checks skipped"
  if ($novel) { Stop-Process -Id $novel.Id -Force -ErrorAction SilentlyContinue }
}

# 10. The product default: excluded from capture.
$script:gameLog = "$Run\game-GAME.jsonl"
Ctl affinity exclude | Out-Null
Start-Sleep 0.3
$s = Status
Check 'finally excluded from capture again (reads 0x11; a capture at the grip shows the game)' { ($s.affinity.value -eq 17) -and (Near (Pixel $s.points.grip).bitblt $GAMEC 0) }
Ctl status | Out-Null
Start-Sleep 0.3
$cnt = Counts
Check 'over the whole run the overlay was never activated, focused or sent a key' { $cnt.activate -eq 0 -and $cnt.setfocus -eq 0 -and $cnt.keydown -eq 0 }
Check 'no render errors over the whole run' { $cnt.render_errors -eq 0 }
Info "final counters: $((Status).counts)"

# 11. Quit.
Activate GAME $cx $cy | Out-Null
Ctl quit | Out-Null
Start-Sleep 1.5
Check 'after the overlay quits the game is the foreground window' { (Fg).title -eq 'GAME' }
Check 'the overlay process exited after quit' { $script:overlayProc.HasExited }
Finish 'done'
