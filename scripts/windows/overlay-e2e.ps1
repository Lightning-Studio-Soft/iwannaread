# The Win32 overlay backend on a real Windows desktop: `iwannaread overlay`
# over a fullscreen test game, driven by `iwannaread ctl`, checked with window
# queries, pixel probes and screen captures. Started from Linux by
# overlay-e2e.sh through spikes/win32-overlay/scripts/windows-session.ps1
# (programs started over SSH have no desktop):
#
#   powershell -File overlay-e2e.ps1 -Run DIR [-Monitor N] [-Other N]
#
#   -Run      RUN\bin holds iwannaread.exe, iwr-w32-game.exe, iwr-w32-probe.exe
#             and NotoSansCJK-Regular.ttc; logs, checks and captures go to RUN
#   -Monitor  the monitor (EnumDisplayMonitors index) for the main suite;
#             default: the primary
#   -Other    a second monitor for the move checks; default: the first other
#
# This runs on a person's desktop. It refuses to start if the desktop was used
# in the last 60 s, the test's windows cover the monitors while it runs (about
# two minutes), nothing is clicked or captured until they are all that shows
# there, and every injected click goes through `iwr-w32-probe input`, which
# refuses to click anything but the test's own programs (iwr-w32-*, and
# iwannaread through IWR_PROBE_OURS) or to type unless one of them is in the
# foreground. The script is ASCII: Windows PowerShell 5.1 reads a BOM-less
# file as the ANSI code page, so the Japanese strings are built from code points.
#
# Writes RUN\checks.txt (PASS / FAIL / INFO lines), RUN\hit-matrix.tsv,
# RUN\overlay-*.jsonl and .log, RUN\game-*.jsonl, RUN\status-*.json,
# RUN\shots\NN-*.bmp, RUN\done.txt.
param([Parameter(Mandatory)][string]$Run, [int]$Monitor = -1, [int]$Other = -1)
$ErrorActionPreference = 'Continue'
$env:IWR_PROBE_OURS = 'iwannaread'
$bin = "$Run\bin"
$probeExe = "$bin\iwr-w32-probe.exe"
$ovExe = "$bin\iwannaread.exe"
$checks = "$Run\checks.txt"
$matrix = "$Run\hit-matrix.tsv"
New-Item -ItemType Directory -Force "$Run\shots" | Out-Null
Remove-Item -Force -ErrorAction SilentlyContinue $checks, $matrix, "$Run\done.txt", "$Run\*.jsonl", "$Run\*.log", "$Run\status-*.json", "$Run\shots\*"
Set-Content $checks -Value $null
# The overlay's environment: the bundled CJK font, no first-run sheet, no
# global hotkeys, the backend's info logs.
$env:IWR_FONT_REGULAR = "$bin\NotoSansCJK-Regular.ttc"
$env:IWR_NO_SETUP = '1'
$env:IWR_NO_HOTKEYS = '1'
$env:RUST_LOG = 'warn,iwannaread=info,iced_layershell=info'
$env:NO_COLOR = '1'
# Settings the overlay saves: remove them afterwards if this run made them.
$cfgDir = "$env:APPDATA\iwannaread"
$cfgExisted = Test-Path $cfgDir

$JA = -join [char[]](0x96e8, 0x304c, 0x3084, 0x3063, 0x3068, 0x6b62, 0x3093, 0x3060, 0x306d, 0x3002)
$SPK = [string][char]0x8475
$EN = 'The rain has finally stopped.'

function Log($m) { "$(Get-Date -Format 'HH:mm:ss.fff') $m" | Add-Content "$Run\driver.log" }
function Info($m) { "INFO $m" | Add-Content $checks; Log "INFO $m" }
function Check($name, [scriptblock]$cond) {
  $ok = $false
  try { $ok = [bool](& $cond) } catch { Log "check error: $_" }
  if ($ok) { "PASS $name" | Add-Content $checks; Log "PASS $name" }
  else { "FAIL $name" | Add-Content $checks; Log "FAIL $name" }
}
function StopOurs { Get-Process iwannaread, iwr-w32-game -ErrorAction SilentlyContinue | Stop-Process -Force }
function Finish($why) {
  Log "finish: $why"
  StopOurs
  Start-Sleep -Milliseconds 500
  if (-not $cfgExisted -and (Test-Path $cfgDir)) { Remove-Item -Recurse -Force $cfgDir; Log 'removed the settings this run made' }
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
# One argument for CommandLineToArgvW (the strings here hold no backslashes).
function Q($a) { $s = "$a"; if ($s -match '[\s"]' -or $s -eq '') { '"' + ($s -replace '"', '\"') + '"' } else { $s } }
# `iwannaread ctl ARGS`: its stdout (UTF-8), logged with the exit code.
function Ctl {
  $line = ($args | ForEach-Object { Q $_ }) -join ' '
  $psi = New-Object System.Diagnostics.ProcessStartInfo $ovExe, "ctl $line"
  $psi.UseShellExecute = $false
  $psi.CreateNoWindow = $true
  $psi.RedirectStandardOutput = $true
  $psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8
  $p = [System.Diagnostics.Process]::Start($psi)
  $o = $p.StandardOutput.ReadToEnd()
  $p.WaitForExit()
  $script:ctlExit = $p.ExitCode
  $short = if ($args[0] -eq 'status') { '(status)' } else { $o.Trim() }
  "ctl $line -> $($p.ExitCode) $short" | Add-Content -Encoding UTF8 "$Run\ctl.log"
  return $o
}
$script:statusN = 0
function Status {
  $o = Ctl status
  if ($script:ctlExit -ne 0 -or -not $o) { return $null }
  $script:statusN++
  $o | Set-Content -Encoding UTF8 ("$Run\status-{0:d2}.json" -f $script:statusN)
  try { return ($o | ConvertFrom-Json) } catch { return $null }
}
function WaitFor($seconds, $what, [scriptblock]$cond) {
  $end = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $end) {
    $ok = $false
    try { $ok = [bool](& $cond) } catch {}
    if ($ok) { Log "ok: $what"; return $true }
    Start-Sleep -Milliseconds 250
  }
  Log "timeout ($seconds s) waiting for: $what"
  return $false
}
function Lines($file) { if (Test-Path $file) { @(Get-Content -Encoding UTF8 $file) } else { @() } }
function Events($file, $from = 1) {
  $l = Lines $file
  if ($l.Count -lt $from) { return @() }
  @($l[($from - 1)..($l.Count - 1)] | ForEach-Object { try { $_ | ConvertFrom-Json } catch {} })
}
function LineCount($file) { (Lines $file).Count }
function Count($file, $event) { @(Select-String -SimpleMatch "`"event`":`"$event`"" $file -ErrorAction SilentlyContinue).Count }
$games = @{}
function StartGame($title, [string[]]$extra) {
  $log = "$Run\game-$title.jsonl"
  $argl = @('--log', "`"$log`"", '--title', $title) + $extra
  $games[$title] = Spawn "$bin\iwr-w32-game.exe" ($argl -join ' ')
  return (WaitFor 30 "game $title window" { Select-String -Quiet -SimpleMatch 'window_created' $log })
}
# The overlay: stderr (tracing) to RUN\overlay-NAME.log, events to .jsonl.
function StartOverlay($name, [string[]]$extra) {
  $log = "$Run\overlay-$name.jsonl"
  $err = "$Run\overlay-$name.log"
  $script:ovLog = $log
  $cmdline = "/d /c `"`"$ovExe`" overlay --log `"$log`" $($extra -join ' ') 2> `"$err`"`""
  $script:overlayProc = Spawn "$env:ComSpec" $cmdline
  return (WaitFor 60 "overlay $name answers ctl status" { $null -ne (Status) })
}
# A log line without ANSI colours.
function Plain($l) { $l -replace "$([char]27)\[[0-9;]*m", '' }
function J($x) { ($x | ForEach-Object { $_ }) -join ',' }
function Near($got, $want, $tol) {
  if ($null -eq $got -or $null -eq $want) { return $false }
  for ($i = 0; $i -lt 3; $i++) { if ([math]::Abs([int]$got[$i] - [int]$want[$i]) -gt $tol) { return $false } }
  return $true
}
function Luma($c) { 0.299 * $c[0] + 0.587 * $c[1] + 0.114 * $c[2] }
function Pixel($pt) { (Probe pixels "$([int]$pt[0]),$([int]$pt[1])").pixels[0] }
function Covered($r) { (Probe covered $r[0] $r[1] $r[2] $r[3]).covered -eq $true }
function Shot($name, $r) {
  if (-not (Covered $r)) {
    "FAIL screen capture $name skipped: a window that is not the test's shows in its rectangle" | Add-Content $checks
    Log "capture $name skipped: not covered by the test's windows"
    return
  }
  $null = Probe capture $r[0] $r[1] $r[2] $r[3] "$Run\shots\$name.bmp"
  Log "screen capture $name [$(J $r)]"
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

# Logical (the app's global logical pixels) to physical (the probe's), on the
# overlay's output: the backend gives each output its monitor's rect divided by
# the smallest scale for the origin and by its own scale for the size.
function OutRect($s, $id) { foreach ($o in $s.outputs) { if ($o[0] -eq $id) { return $o[1] } }; return $null }
function MonOf($id) { foreach ($m in $mons.monitors) { if ($m.device -eq $id) { return $m } }; return $null }
function Phys($s, $lx, $ly) {
  $o = OutRect $s $s.output; $m = MonOf $s.output
  $k = $m.dpi[0] / 96.0
  @([int][math]::Round($m.rect[0] + ($lx - $o.x) * $k), [int][math]::Round($m.rect[1] + ($ly - $o.y) * $k))
}
function PhysRect($s, $r) {
  $a = Phys $s $r.x $r.y; $b = Phys $s ($r.x + $r.width) ($r.y + $r.height)
  @($a[0], $a[1], ($b[0] - $a[0]), ($b[1] - $a[1]))
}
function Mid($s, $r) { Phys $s ($r.x + $r.width / 2) ($r.y + $r.height / 2) }
# The grip: the Reading-mode input region, which is in surface-local logical
# pixels (the surface covers its output).
function Grip($s) { $o = OutRect $s $s.output; $r = $s.input_region[0]; Phys $s ($o.x + $r.x + $r.width / 2) ($o.y + $r.y + $r.height / 2) }

$script:gameLog = "$Run\game-GAME.jsonl"
function OvPresses { (Status).pointer_presses }
# ClickCase LABEL POINT EXPECT: the pointer rests 0.5 s, WindowFromPoint is
# recorded, then one click; who saw it decides (the game logs "click", the
# overlay counts pointer presses).
function ClickCase($label, $pt, $expect) {
  $x = $pt[0]; $y = $pt[1]
  $g0 = Count $script:gameLog click; $o0 = OvPresses
  Inject "move $x $y; sleep 250; move $($x + 1) $y; sleep 250" | Out-Null
  $w = Probe point ($x + 1) $y
  $wfp = if ($w.window) { SafeTitle $w.window } else { 'null' }
  Inject 'click' | Out-Null
  Start-Sleep -Milliseconds 600
  $dg = (Count $script:gameLog click) - $g0; $do = (OvPresses) - $o0
  $got = if ($dg -eq 1 -and $do -eq 0) { 'game' } elseif ($do -ge 1 -and $dg -eq 0) { 'overlay' } elseif ($dg -eq 0 -and $do -eq 0) { 'none' } else { "mixed(game=$dg,overlay=$do)" }
  $res = if ($got -eq $expect) { 'ok' } else { 'differs' }
  "$($script:phase)`t$label`t$x,$y`t$expect`t$got`t$wfp`t$res" | Add-Content $matrix
  Log "click $($script:phase)/$label ($x,$y): expected $expect, got $got, WindowFromPoint=$wfp"
  return ($res -eq 'ok')
}
function GameLostFocus($file, $from) {
  @(Events $file $from | Where-Object {
      ($_.event -eq 'foreground' -and $_.self -eq $false) -or ($_.event -eq 'activate' -and $_.state -eq 'inactive') -or
      $_.event -eq 'killfocus' -or ($_.event -eq 'ncactivate' -and $_.active -eq $false) -or
      ($_.event -eq 'activateapp' -and $_.active -eq $false) }).Count -gt 0
}
function TypedSince($file, $from) { (@(Events $file $from | Where-Object { $_.event -eq 'char' } | ForEach-Object { [string]$_.ch }) -join '') }
function Activate($title, $x, $y) {
  if ((Fg).title -eq $title) { return $true }
  Inject "move $x $y; sleep 300; click; sleep 500" | Out-Null
  return ((Fg).title -eq $title)
}
# Windows' own shell classes, recorded by name. Any other program's window is
# written 'app': its class would name a program installed on the PC.
$SHELL_CLASSES = '^(Shell_TrayWnd|Shell_SecondaryTrayWnd|ThumbnailDeviceHelperWnd|Progman|WorkerW|Windows\.UI\.Core\.CoreWindow|ApplicationFrameWindow|NotifyIconOverflowWindow|TopLevelWindowForOverflowXamlIsland|XamlExplorerHostIslandWindow|tooltips_class32|#32768|Xaml_WindowedPopupClass|Shell_InputSwitchTopLevelWindow)$'
function ForeignName($w) {
  $c = [string]$w.window.class
  $n = if ($c -match $SHELL_CLASSES) { "foreign $c" } else { 'foreign app' }
  if ($w.cloaked) { $n += ' (cloaked)' }
  $n
}
function Overlaps($a, $b) { ($a[0] -lt $b[0] + $b[2]) -and ($b[0] -lt $a[0] + $a[2]) -and ($a[1] -lt $b[1] + $b[3]) -and ($b[1] -lt $a[1] + $a[3]) }
# The z-order (top first): the test's windows by title, and every other
# visible window above the overlay as 'foreign <class>' (never its title).
# Other programs' windows below the overlay are left out.
function Order {
  $out = @(); $seen = $false
  foreach ($w in (Probe windows).windows) {
    $t = [string]$w.window.title
    if ($t -match '^(GAME|iwannaread)') { $out += $t; if ($t -eq 'iwannaread-overlay') { $seen = $true }; continue }
    if (-not $seen) { $out += (ForeignName $w) }
  }
  $out
}
# Other programs' windows above the overlay that a person could see over it:
# not cloaked, not empty, overlapping it. Each as 'foreign <class> at x,y wxh'.
function Covering {
  $ws = @((Probe windows).windows)
  $ov = $ws | Where-Object { $_.window.title -eq 'iwannaread-overlay' } | Select-Object -First 1
  if (-not $ov) { return @('no overlay window') }
  $out = @()
  foreach ($w in $ws) {
    if ($w -eq $ov) { break }
    if ([string]$w.window.title -match '^(GAME|iwannaread)') { continue }
    $r = @($w.rect)
    if ($w.cloaked -or $r[2] -le 0 -or $r[3] -le 0 -or -not (Overlaps $r @($ov.rect))) { continue }
    $out += "$(ForeignName $w) at $($r[0]),$($r[1]) $($r[2])x$($r[3])"
  }
  $out
}
function Above($a, $b) {
  $o = Order; $ia = [array]::IndexOf($o, $a); $ib = [array]::IndexOf($o, $b)
  ($ia -ge 0) -and ($ib -ge 0) -and ($ia -lt $ib)
}
$GAMEC = @(40, 120, 200)

# ---------------------------------------------------------------------------
$idle = Probe idle
Log "session $((Get-Process -Id $PID).SessionId), idle $($idle.idle_ms) ms, foreground before: $(SafeTitle $idle.fg)"
if ($idle.idle_ms -lt 60000) { Fatal "someone used this desktop $([int]($idle.idle_ms / 1000)) s ago; not starting" }
if (Get-Process iwannaread -ErrorAction SilentlyContinue) { Fatal 'an iwannaread is already running here; not starting' }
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
if (-not (StartGame GAME @('--fullscreen', '--monitor', $Monitor))) { Fatal 'the game did not start' }
Start-Sleep 1
$cx = $MR[0] + [int]($MR[2] / 2); $cy = $MR[1] + [int]($MR[3] / 6)
if (-not (WaitFor 5 'the game covers the test monitor' { Covered $M.work })) {
  Fatal "a window that is not the test's covers monitor $Monitor; nothing was clicked or captured"
}
Check 'the game is the foreground window (after a click on it if it could not take it)' { Activate GAME $cx $cy }
$park = @(($MR[0] + $MR[2] - 40), ($MR[1] + 40))
Inject "move $($park[0]) $($park[1])" | Out-Null
Shot 00-game-only @($MR[0], $MR[1], [int]($MR[2] / 2), [int]($MR[3] / 2))

# 2. The overlay on the game's monitor, visible to captures for the evidence
# (IWR_WIN32_SHOW_IN_CAPTURE; section 9 runs the product default).
$g_mark = (LineCount $script:gameLog) + 1
$env:IWR_WIN32_SHOW_IN_CAPTURE = '1'
if (-not (StartOverlay visible @('--output', $M.device))) { Fatal 'the overlay did not answer ctl status within 60 s' }
Remove-Item Env:\IWR_WIN32_SHOW_IN_CAPTURE
# ctl answers before the surface is configured: wait for its size.
WaitFor 20 'the overlay surface is configured' { $t = Status; $t.output -and $t.surface.width -gt 0 } | Out-Null
$s = Status
Info "status: backend $($s.backend), output $($s.output), outputs $(($s.outputs | ForEach-Object { "$($_[0]) [$($_[1].x),$($_[1].y) $($_[1].width)x$($_[1].height)]" }) -join '; '), surface $($s.surface.width)x$($s.surface.height), mode $($s.mode)"
Check 'the overlay runs on the win32 backend' { $s.backend -eq 'win32' }
Check "the overlay opens on the game's monitor ($($M.device))" { $s.output -eq $M.device }
Check "every monitor is an output (outputs = $($mons.monitors.Count))" { @($s.outputs).Count -eq $mons.monitors.Count }
$ol = OutRect $s $M.device
Check 'the surface covers its output (logical size = monitor pixels / scale)' {
  ([math]::Abs($s.surface.width - $MR[2] / ($M.dpi[0] / 96.0)) -le 1) -and ([math]::Abs($s.surface.height - $MR[3] / ($M.dpi[0] / 96.0)) -le 1) }
Check 'starts in Reading mode' { $s.mode -eq 'reading' }
$opened = Select-String -SimpleMatch 'win32 window opened' "$Run\overlay-visible.log" | Select-Object -First 1
Info "backend: $(Plain $opened.Line)"
Check 'the overlay loaded the bundled CJK font (no "IWR_FONT_REGULAR ... falling back to system fonts" warning)' {
  (Test-Path $env:IWR_FONT_REGULAR) -and -not (Select-String -Quiet -SimpleMatch 'IWR_FONT_REGULAR is not set' "$Run\overlay-visible.log") }

# 3. The text: the pipeline's dialogue box, a streamed line, done.
$sx = [int]($ol.x + $ol.width * 0.05); $sy = [int]($ol.y + $ol.height * 0.70)
Ctl source-rect $sx $sy ([int]($ol.width * 0.9)) ([int]($ol.height * 0.25)) | Out-Null
# The original line under the translation, so the bar shows Japanese text too.
Ctl setting show-original below | Out-Null
Ctl line 7 $JA $SPK | Out-Null
foreach ($w in 'The ', 'rain ', 'has ', 'finally ', 'stopped.') { Ctl delta 7 $w | Out-Null }
Ctl done 7 | Out-Null
Start-Sleep 1
$s = Status
Check 'the streamed line is the translation, complete' { ($s.text -eq $EN) -and ($s.complete -eq $true) }
$P = PhysRect $s $s.panel
Info "panel logical [$($s.panel.x),$($s.panel.y) $($s.panel.width)x$($s.panel.height)] physical [$(J $P)]; input region $(($s.input_region | ForEach-Object { "[$($_.x),$($_.y) $($_.width)x$($_.height)]" }) -join ' ')"
Check 'Reading mode: the input region is only the grip (one 24x24 rect at the top of the panel)' {
  (@($s.input_region).Count -eq 1) -and ([math]::Round($s.input_region[0].width) -eq 24) -and ([math]::Round($s.input_region[0].height) -eq 24) }
Inject "move $($park[0]) $($park[1])" | Out-Null
Start-Sleep 0.5
Shot 01-line-ja-en (Around $P 60 $MR)
# Text pixels: the panel holds near-white (text) and dark (backplate) pixels.
$cap = Probe pixels "$($P[0] + 4),$($P[1] + [int]($P[3] / 2))" "$($P[0] + $P[2] + 20),$($P[1] + [int]($P[3] / 2))"
Info "pixels: panel edge $(J $cap.pixels[0].bitblt), beside the panel $(J $cap.pixels[1].bitblt)"
Check 'the game shows beside the panel exactly (40,120,200): the transparent surface does not paint over it' { Near $cap.pixels[1].bitblt $GAMEC 0 }
Check 'the panel backplate is drawn (darker than the game next to it)' { (Luma $cap.pixels[0].bitblt) -lt ((Luma $GAMEC) - 25) }

# 3b. The theme's colours reach the screen as they are. iced's default
# (web-colors) pipelines write sRGB-encoded values, so the surface must not be
# an sRGB format: that encoded them a second time and every dark colour came
# out light (Midnight's plate 8,10,15 as about 50,57,70). At opacity 1 the
# bar's backplate is opaque, so its pixel is the theme's plate colour.
$PLATE = @(8, 10, 15)    # Midnight: plate (0.03, 0.04, 0.06) as 8-bit
$SHEETBG = @(15, 17, 23) # Midnight: background 0x0f1117
$COLTOL = 6              # rounding of the 8-bit conversions plus the compositor's own
Ctl setting opacity 1 | Out-Null
Start-Sleep 1
Inject "move $($park[0]) $($park[1])" | Out-Null
Start-Sleep 0.5
$cx0 = $P[0] + 4
$cp = Probe pixels "$cx0,$($P[1] + [int]($P[3] / 2))" "$cx0,$($P[1] + [int]($P[3] / 4))" "$($P[0] + [int]($P[2] / 4)),$($P[1] + 4)" "$($P[0] + $P[2] - 8),$($P[1] + [int]($P[3] / 2))"
# The top edge a quarter along: the grip is in the middle.
Info "bar backplate at opacity 1 (left middle, left upper, top, right middle): $(($cp.pixels | ForEach-Object { J $_.bitblt }) -join ' | '); theme plate $(J $PLATE)"
Shot 01b-subtitle-opaque (Around $P 60 $MR)
Check "colours: the subtitle bar's backplate is the theme's plate colour ($(J $PLATE), within $COLTOL; an sRGB surface format gives about 50,57,70)" { Near $cp.pixels[0].bitblt $PLATE $COLTOL }
Check 'colours: the backplate is the same colour at the top edge of the bar' { Near $cp.pixels[2].bitblt $PLATE $COLTOL }
Ctl setting opacity 0.55 | Out-Null
Start-Sleep 0.5

# 4. In place: an area over the game with two translated blocks.
$ax = [int]($ol.x + $ol.width * 0.15); $ay = [int]($ol.y + $ol.height * 0.15)
$aw = [int]($ol.width * 0.5); $ah = [int]($ol.height * 0.3)
Ctl area $ax $ay $aw $ah in-place | Out-Null
$b1 = "{`"x`":$($ax + 20),`"y`":$($ay + 20),`"width`":$($aw - 40),`"height`":60}"
$b2 = "{`"x`":$($ax + 20),`"y`":$($ay + 120),`"width`":$($aw - 40),`"height`":60}"
$json = "{`"cmd`":`"blocks`",`"generation`":1,`"blocks`":[{`"rect`":$b1,`"text`":`"$EN`",`"fill`":[0.06,0.04,0.12,1],`"color`":[1,1,1,1],`"align`":`"center`"},{`"rect`":$b2,`"text`":`"$SPK`: $JA`",`"fill`":[0.06,0.04,0.12,1],`"color`":[1,1,1,1],`"align`":`"center`"}]}"
Ctl json $json | Out-Null
Start-Sleep 1
$s = Status
Info "display $($s.display); blocks $(($s.blocks | ForEach-Object { "[$([int]$_.rect.x),$([int]$_.rect.y) $([int]$_.rect.width)x$([int]$_.rect.height) fits $($_.fits)]" }) -join ' ')"
Check 'in place: the overlay shows the area in place (display in_place)' { $s.display -eq 'in_place' }
Check 'in place: two blocks drawn at their rects, both fit' { (@($s.blocks).Count -eq 2) -and (@($s.blocks | Where-Object { -not $_.fits }).Count -eq 0) }
$AR = PhysRect $s ([pscustomobject]@{ x = $ax; y = $ay; width = $aw; height = $ah })
Shot 02-in-place-blocks (Around $AR 20 $MR)
$bp = Probe pixels "$(J (Phys $s ($ax + 24) ($ay + 24)))" "$(J (Phys $s ($ax + 24) ($ay + 124)))"
Info "in-place block pixels: $(J $bp.pixels[0].bitblt), $(J $bp.pixels[1].bitblt)"
Check 'in place: the blocks are filled over the game (darker than the game: the fill hides the original)' {
  ((Luma $bp.pixels[0].bitblt) -lt ((Luma $GAMEC) - 25)) -and ((Luma $bp.pixels[1].bitblt) -lt ((Luma $GAMEC) - 25)) }
Ctl clear-area | Out-Null
Ctl display subtitle | Out-Null
Start-Sleep 0.5

# 5. Reading mode: click-through except the grip; keys reach the game.
"phase`tcase`tpoint`texpected`tgot`tWindowFromPoint`tresult" | Set-Content $matrix
$s = Status
$P = PhysRect $s $s.panel
$grip = Grip $s
$body = Phys $s ($s.panel.x + $s.panel.width * 0.25) ($s.panel.y + $s.panel.height * 0.6)
$clear = Phys $s ($s.panel.x + $s.panel.width / 2) ($s.panel.y - 80)
$script:phase = 'reading'
Check 'Reading mode: a click on the panel body reaches the game' { ClickCase panel-body $body game }
Check 'Reading mode: a click on the transparent surface reaches the game' { ClickCase transparent $clear game }
$k_mark = (LineCount $script:gameLog) + 1
Inject "move $($body[0]) $($body[1]); sleep 300; type iwr" | Out-Null
Start-Sleep 1
Check 'keys typed with the pointer over the panel reach the game' { (TypedSince $script:gameLog $k_mark) -eq 'iwr' }
$wg = Probe point $grip[0] $grip[1]
Info "WindowFromPoint at the grip: $(SafeTitle $wg.window) (class $($wg.window.class))"
Check 'Reading mode: the window at the grip is the overlay''s input window' { $wg.window.title -match '^iwannaread' }

# 6. Topmost over the fullscreen game: above it from the start, and still
# above it after a click activates the game again (a foreground change, after
# which the backend raises its windows and checks the z-order). A second game
# activated after the overlay is not tried here: a game started from the
# session task opens under the foreground app (Windows' foreground lock), and
# closing the first game hands the monitor to whatever app comes forward on a
# desktop in use (docs/phase3/win32-backend.md "Not checked yet").
Check 'from the overlay''s start to here the game never lost foreground, activation or focus' { -not (GameLostFocus $script:gameLog $g_mark) }
Info "z-order: $((Order) -join ' > ')"
Check 'the overlay is above the fullscreen game in the z-order' { Above 'iwannaread-overlay' 'GAME' }
Activate GAME $cx $cy | Out-Null
Inject "move $cx $cy; sleep 200; click; sleep 800" | Out-Null
Info "z-order after the game was clicked: $((Order) -join ' > ')"
Check 'after a click activates the game again the overlay is still above it' { Above 'iwannaread-overlay' 'GAME' }
Check 'the input window is above the game too' { Above 'iwannaread-input' 'GAME' }
$cov = @(Covering)
Info "windows of other programs a person could see above the overlay: $(if ($cov.Count) { $cov -join '; ' } else { 'none' })"
Check 'no window of another program that a person could see is above the overlay' { $cov.Count -eq 0 }
Inject "move $($park[0]) $($park[1])" | Out-Null
Start-Sleep 0.3
Shot 03-over-the-game-after-a-click (Around $P 60 $MR)
$g_mark = (LineCount $script:gameLog) + 1

# 7. Arrange: a real click on the grip enters Arrange; drag the panel.
$script:phase = 'arrange'
$s = Status
$grip = Grip $s
Check 'a click on the grip enters Arrange and is not seen by the game' { ClickCase grip $grip overlay }
Start-Sleep 0.4
$s = Status
Check 'Arrange mode: the mode is arrange and the input region covers the surface' {
  ($s.mode -eq 'arrange') -and (@($s.input_region | Where-Object { [math]::Abs($_.width - $s.surface.width) -le 1 }).Count -ge 1) }
Info "toolbar: $(if ($s.toolbar) { "[$([int]$s.toolbar.x),$([int]$s.toolbar.y) $([int]$s.toolbar.width)x$([int]$s.toolbar.height)]" } else { 'none' })"
Inject "move $($park[0]) $($park[1])" | Out-Null
Start-Sleep 0.4
$P = PhysRect $s $s.panel
Shot 04-arrange (Around $P 160 $MR)
$k = $M.dpi[0] / 96.0
$p0 = $s.panel
$from = Phys $s ($p0.x + $p0.width / 2) ($p0.y + $p0.height / 2)
$steps = "move $($from[0]) $($from[1]); sleep 300; move $($from[0] + 1) $($from[1]); sleep 200; down; sleep 200"
foreach ($f in 0.1, 0.25, 0.4, 0.55, 0.7, 0.85, 1.0) { $steps += "; move $($from[0] + 1 + [int](180 * $k * $f)) $($from[1] - [int](120 * $k * $f)); sleep 60" }
$gp0 = Count $script:gameLog click
Inject ($steps + '; sleep 200; up; sleep 600') | Out-Null
$s = Status
Info "panel after the drag: [$($s.panel.x),$($s.panel.y)] (was [$($p0.x),$($p0.y)])"
Check 'Arrange mode: a drag moves the panel by (+180, -120) logical px (+-10)' {
  ([math]::Abs($s.panel.x - ($p0.x + 180)) -le 10) -and ([math]::Abs($s.panel.y - ($p0.y - 120)) -le 10) }
Check 'the drag was not seen by the game' { (Count $script:gameLog click) -eq $gp0 }
Inject "move $($park[0]) $($park[1])" | Out-Null
Start-Sleep 0.4
$P = PhysRect $s $s.panel
Shot 05-arrange-dragged (Around $P 160 $MR)
Ctl read | Out-Null
Start-Sleep 0.4
Check 'back in Reading mode the input region is only the grip again' { $t = Status; ($t.mode -eq 'reading') -and (@($t.input_region).Count -eq 1) }

# 8. Hide and show: hold-to-peek hides every translation and brings the same
# text back; mode toggles; the game keeps the foreground throughout.
$s = Status
$P = PhysRect $s $s.panel
$edge = @(($P[0] + 4), ($P[1] + [int]($P[3] / 2)))
$before = (Pixel $edge).bitblt
$hidOk = 0; $backOk = 0; $fgOk = 0; $fgN = 0
for ($i = 1; $i -le 3; $i++) {
  Ctl peek on | Out-Null; Start-Sleep -Milliseconds 500
  if (Near (Pixel $edge).bitblt $GAMEC 0) { $hidOk++ }
  $fgN++; if ((Fg).title -eq 'GAME') { $fgOk++ }
  if ($i -eq 1) { Shot 06-hidden (Around $P 60 $MR) }
  Ctl peek off | Out-Null; Start-Sleep -Milliseconds 500
  if (Near (Pixel $edge).bitblt $before 2) { $backOk++ }
  $fgN++; if ((Fg).title -eq 'GAME') { $fgOk++ }
  foreach ($v in 'toggle', 'toggle', 'arrange', 'read') { Ctl $v | Out-Null; Start-Sleep -Milliseconds 300; $fgN++; if ((Fg).title -eq 'GAME') { $fgOk++ } }
}
$s = Status
Check 'peek on hides the bar (the game shows at the panel, 3 of 3)' { $hidOk -eq 3 }
Check 'peek off brings the bar back as it was (same pixel +-2, 3 of 3)' { $backOk -eq 3 }
Check 'the text is unchanged after hide and show' { ($s.text -eq $EN) -and $s.complete }
Shot 07-shown-again (Around $P 60 $MR)
Check "the game stayed the foreground window after each of $fgN hides, shows and mode changes" { $fgOk -eq $fgN }
Check 'the game never lost foreground, activation or focus since section 6 (Arrange, hide and show)' { -not (GameLostFocus $script:gameLog $g_mark) }
Check 'the overlay never got a key' { $s.key_presses -eq 0 }

# 8b. The settings sheet, the one surface that takes keys: opening it leaves
# the game in front; a click on it takes the foreground; keys typed then go to
# it, not the game; Escape closes it and the backend hands the foreground back
# to the game.
$k_mark = (LineCount $script:gameLog) + 1
Ctl settings | Out-Null
$sheet = $null
WaitFor 5 'the settings sheet is on screen' { $script:sheet = @((Probe windows).windows | Where-Object { $_.window.title -eq 'iwannaread-settings' }) | Select-Object -First 1; $null -ne $script:sheet } | Out-Null
Check 'ctl settings opens the settings sheet' { $null -ne $sheet }
if ($sheet) {
  $SR = @($sheet.rect)
  Info "settings sheet at $($SR -join ',') (physical); z-order: $((Order) -join ' > ')"
  Start-Sleep 0.5
  Check 'opening the sheet does not take the foreground: the game is still in front' { (Fg).title -eq 'GAME' }
  Check 'the game kept its focus while the sheet opened' { -not (GameLostFocus $script:gameLog $k_mark) }
  $sx = $SR[0] + [int]($SR[2] / 2); $sy = $SR[1] + 14
  Inject "move $sx $sy; sleep 300; click; sleep 600" | Out-Null
  Check 'a click on the sheet makes it the foreground window' { (Fg).title -eq 'iwannaread-settings' }
  Shot 08b-settings-sheet (Around $SR 60 $MR)
  $sp = Probe pixels "$($SR[0] + 8),$($SR[1] + [int]($SR[3] / 2))" "$($SR[0] + 8),$($SR[1] + [int]($SR[3] * 0.75))" "$($SR[0] + [int]($SR[2] / 2)),$($SR[1] + $SR[3] - 8)" "$($SR[0] + $SR[2] - 8),$($SR[1] + [int]($SR[3] / 2))"
  Info "settings sheet background (left middle, left lower, bottom middle, right middle): $(($sp.pixels | ForEach-Object { J $_.bitblt }) -join ' | '); theme background $(J $SHEETBG)"
  Check "colours: the settings sheet's background is the theme's ($(J $SHEETBG), within $COLTOL; an sRGB surface format gives about 70,73,84)" { Near $sp.pixels[0].bitblt $SHEETBG $COLTOL }
  $t_mark = (LineCount $script:gameLog) + 1
  Inject "type iwr; sleep 300" | Out-Null
  Check 'keys typed while the sheet is in front do not reach the game' { (TypedSince $script:gameLog $t_mark) -eq '' }
  $l_mark = (LineCount "$Run\overlay-visible.log") + 1
  Inject "escape; sleep 800" | Out-Null
  Check 'Escape closes the sheet' { -not @((Probe windows).windows | Where-Object { $_.window.title -eq 'iwannaread-settings' }) }
  $hb = @(Lines "$Run\overlay-visible.log" | Select-Object -Skip ($l_mark - 1) | ForEach-Object { Plain $_ } | Where-Object { $_ -match 'foreground handed back' })
  Info "backend: $($hb -join ' | ')"
  Check 'closing the sheet hands the foreground back to the game' { ((Fg).title -eq 'GAME') -and (@($hb | Where-Object { $_ -match 'ok=true' }).Count -eq 1) }
  Inject "move $($park[0]) $($park[1])" | Out-Null
}
$s = Status
Check 'the overlay surface got no key while the sheet was open' { $s.key_presses -eq 0 }
$g_mark = (LineCount $script:gameLog) + 1

# 9. The other monitor (another DPI here): the bar placed there moves the
# overlay to that monitor (the app opens its surface there and closes the old
# one), laid out at that monitor's scale; then it comes back.
$O = $mons.monitors[$Other]
if ($null -ne $O -and (StartGame GAME-M2 @('--fullscreen', '--monitor', $Other)) -and (WaitFor 5 'GAME-M2 covers the other monitor' { Covered $O.work })) {
  $OR = $O.rect
  Start-Sleep 1
  Activate GAME-M2 ($OR[0] + [int]($OR[2] / 2)) ($OR[1] + [int]($OR[3] / 6)) | Out-Null
  $s0 = Status
  $P1 = PhysRect $s0 $s0.panel
  $oo = OutRect $s0 $O.device
  $l_mark = (LineCount "$Run\overlay-visible.log") + 1
  Ctl game-rect $oo.x $oo.y $oo.width $oo.height | Out-Null
  Ctl move ([int]($oo.x + ($oo.width - $s0.panel.width) / 2)) ([int]($oo.y + $oo.height * 0.7)) | Out-Null
  WaitFor 10 "the overlay surface is on $($O.device)" { $t = Status; ($t.output -eq $O.device) -and ($t.surface.width -gt 0) } | Out-Null
  Start-Sleep 0.5
  $s = Status
  $bl = @(Lines "$Run\overlay-visible.log" | Select-Object -Skip ($l_mark - 1) | ForEach-Object { Plain $_ } | Where-Object { $_ -match 'WM_DPICHANGED|placed again|window opened|window closed' })
  Info "after ctl move onto $($O.device): output $($s.output), surface $($s.surface.width)x$($s.surface.height); backend: $($bl -join ' | ')"
  Check "the bar placed on $($O.device) moves the overlay there" { $s.output -eq $O.device }
  Check "on $($O.device) the surface is that monitor's logical size ($($OR[2])x$($OR[3]) px at $($O.dpi[0]) DPI)" {
    ([math]::Abs($s.surface.width - $OR[2] / ($O.dpi[0] / 96.0)) -le 1) -and ([math]::Abs($s.surface.height - $OR[3] / ($O.dpi[0] / 96.0)) -le 1) }
  $k2 = ($O.dpi[0] / 96.0).ToString([Globalization.CultureInfo]::InvariantCulture)
  Check "the backend opened the window on $($O.device) at scale $k2" {
    @($bl | Where-Object { $_ -match 'window opened' -and ($_ -match 'scale=([0-9.]+)') -and ([math]::Abs([double]::Parse($Matches[1], [Globalization.CultureInfo]::InvariantCulture) - $O.dpi[0] / 96.0) -lt 0.001) -and $_.Contains($O.device.Replace('\', '\\')) }).Count -gt 0 }
  $script:gameLog = "$Run\game-GAME-M2.jsonl"
  $P2 = PhysRect $s $s.panel
  Info "panel physical: [$(J $P1)] on $($M.device), [$(J $P2)] on $($O.device)"
  Check "the bar is laid out again at $($O.dpi[0]) DPI: its physical height follows the scale ($($P1[3]) px at $($M.dpi[0]) DPI, $($P2[3]) px here)" {
    [math]::Abs($P2[3] - $s.panel.height * $O.dpi[0] / 96.0) -le 2 }
  Inject "move $($OR[0] + $OR[2] - 40) $($OR[1] + 40)" | Out-Null
  Start-Sleep 0.5
  Shot 08-other-monitor (Around $P2 60 $OR)
  $q = Probe pixels "$($P2[0] + $P2[2] + 20),$($P2[1] + [int]($P2[3] / 2))"
  Check 'other monitor: the game shows beside the panel exactly' { Near $q.pixels[0].bitblt $GAMEC 0 }
  $script:phase = 'other-monitor'
  $body2 = Phys $s ($s.panel.x + $s.panel.width * 0.25) ($s.panel.y + $s.panel.height * 0.6)
  Check 'other monitor, Reading mode: a click on the panel body reaches the game there' { ClickCase panel-body $body2 game }
  Check 'other monitor, Reading mode: a click on the grip reaches the overlay' { ClickCase grip (Grip $s) overlay }
  Check 'other monitor: the game there kept the foreground' { (Fg).title -eq 'GAME-M2' }
  Ctl read | Out-Null
  $ml = OutRect $s $M.device
  Ctl game-rect $ml.x $ml.y $ml.width $ml.height | Out-Null
  Ctl move ([int]$s0.panel.x) ([int]$s0.panel.y) | Out-Null
  WaitFor 10 "the overlay surface is back on $($M.device)" { $t = Status; ($t.output -eq $M.device) -and ($t.surface.width -gt 0) } | Out-Null
  Start-Sleep 0.5
  $s = Status
  Check "back on $($M.device): the surface is that monitor's logical size again and the bar its old physical size" {
    ($s.output -eq $M.device) -and ([math]::Abs($s.surface.width - $MR[2] / ($M.dpi[0] / 96.0)) -le 1) -and ([math]::Abs((PhysRect $s $s.panel)[3] - $P1[3]) -le 2) }
  $script:gameLog = "$Run\game-GAME.jsonl"
  Stop-Process -Id $games['GAME-M2'].Id -Force -ErrorAction SilentlyContinue
  Start-Sleep 0.5
  Activate GAME $cx $cy | Out-Null
  Inject "move $($park[0]) $($park[1])" | Out-Null
  Start-Sleep 0.5
  Shot 09-back-on-first (Around (PhysRect $s $s.panel) 60 $MR)
} else { Info "GAME-M2 did not start, or a window that is not the test's covers monitor ${Other}: the monitor checks skipped (nothing clicked there)" }
$s = Status
Check 'over the run the overlay never got a key' { $s.key_presses -eq 0 }
Ctl quit | Out-Null
Start-Sleep 1.5
Check 'the overlay exited after ctl quit' { -not (Get-Process iwannaread -ErrorAction SilentlyContinue) }
# The backend's z-order check logs a covering window once (with its class)
# and backs off while raising does not help.
$zl = @(Lines "$Run\overlay-visible.log" | ForEach-Object { Plain $_ } | Where-Object { $_ -match 'z-order check' })
Info "z-order check lines in the overlay's log: $($zl.Count)$(if ($zl.Count) { ': ' + (@($zl | ForEach-Object { ($_ -replace '^.*z-order check: ', '') }) -join ' | ') })"
Check 'the z-order check never counted a cloaked shell helper window as covering the overlay' { @($zl | Where-Object { $_ -match 'ThumbnailDeviceHelperWnd' }).Count -eq 0 }
Check 'the z-order check logged at most two lines per covering window' {
  $zl.Count -le 2 * [math]::Max(1, @($zl | ForEach-Object { if ($_ -match 'covered_by="?(0x[0-9a-f]+)') { $Matches[1] } } | Sort-Object -Unique).Count) }

# 10. The product default: excluded from screen capture.
Activate GAME $cx $cy | Out-Null
$g_mark = (LineCount "$Run\game-GAME.jsonl") + 1
if (StartOverlay excluded @('--output', $M.device)) {
  Ctl line 8 $JA $SPK | Out-Null
  Ctl delta 8 $EN | Out-Null
  Ctl done 8 | Out-Null
  Start-Sleep 1
  $s = Status
  $P = PhysRect $s $s.panel
  $opened = @(Select-String -SimpleMatch 'win32 window opened' "$Run\overlay-excluded.log" | ForEach-Object { Plain $_.Line })
  Info "backend: $($opened -join ' | ')"
  Check 'every window reports affinity WDA_EXCLUDEFROMCAPTURE (17)' { ($opened.Count -gt 0) -and (@($opened | Where-Object { $_ -notmatch 'affinity=Some\(17\)' }).Count -eq 0) }
  $grip = Grip $s
  $px = Probe pixels "$($P[0] + 4),$($P[1] + [int]($P[3] / 2))" "$(J (Mid $s $s.panel))" "$(J $grip)"
  Info "GDI pixels with exclusion: panel edge $(J $px.pixels[0].bitblt)/$(J $px.pixels[0].captureblt), panel middle $(J $px.pixels[1].bitblt)/$(J $px.pixels[1].captureblt), grip $(J $px.pixels[2].bitblt)/$(J $px.pixels[2].captureblt)"
  Check 'a GDI capture (BitBlt, with and without CAPTUREBLT) shows only the game at the panel and the grip' {
    @(0, 1, 2 | Where-Object { -not ((Near $px.pixels[$_].bitblt $GAMEC 0) -and (Near $px.pixels[$_].captureblt $GAMEC 0)) }).Count -eq 0 }
  $wg = Probe point $grip[0] $grip[1]
  Check 'the excluded overlay is still on screen: the window at the grip is its input window' { $wg.window.title -match '^iwannaread' }
  Shot 10-excluded (Around $P 60 $MR)
  Ctl quit | Out-Null
  Start-Sleep 1.5
} else { Check 'the overlay started a second time, excluded from capture' { $false } }
Check 'after the overlay quits the game is the foreground window' { (Fg).title -eq 'GAME' }
Check 'while the excluded overlay ran the game never lost foreground, activation or focus' { -not (GameLostFocus "$Run\game-GAME.jsonl" $g_mark) }
Finish 'done'
