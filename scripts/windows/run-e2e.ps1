# `iwannaread run` end to end on a real Windows desktop: the test visual novel
# (iwr-stimulus) shows Japanese lines, the app captures its window (WGC), reads
# them (OCR) and translates them offline (OPUS-MT) into its overlay. Driven by
# clicks on the game, the app's hotkey, the tray's menu message and
# `iwannaread ctl`, checked with window queries, the app's logs and screen
# captures. Started from Linux by run-e2e.sh through
# spikes/win32-overlay/scripts/windows-session.ps1 (programs started over SSH
# have no desktop):
#
#   powershell -File run-e2e.ps1 -Run DIR [-Monitor N]
#
#   -Run  RUN\bin holds iwannaread.exe, iwannaread.com (the console launcher),
#         iwr-stimulus.exe, iwr-w32-probe.exe,
#         onnxruntime.dll, NotoSansCJK-Regular.ttc and pipeline-vn.txt; logs,
#         checks and captures go to RUN
#   -Monitor  the monitor (EnumDisplayMonitors index) for the game and the clicks;
#         default: the primary one
#
# This runs on a person's desktop, with the same guards as overlay-e2e.ps1: it
# refuses to start if the desktop was used in the last 60 s, nothing is
# clicked or captured until the test's windows are all that shows on the
# monitor, and every injected click or key goes through `iwr-w32-probe input`,
# which refuses anything but the test's own programs (IWR_PROBE_OURS). The
# phone view listens on 127.0.0.1 only (IWR_PHONE_BIND), so no firewall prompt
# opens. The script is ASCII (Windows PowerShell 5.1 reads a BOM-less file as
# the ANSI code page).
#
# Writes RUN\checks.txt (PASS / FAIL / INFO), RUN\driver.log, RUN\pipeline.jsonl,
# RUN\overlay.jsonl, RUN\events.jsonl, RUN\app.log, RUN\game.jsonl,
# RUN\status-*.json, RUN\ctl.log, RUN\shots\NN-*.bmp, RUN\done.txt.
param([Parameter(Mandatory)][string]$Run, [int]$Monitor = -1)
$ErrorActionPreference = 'Continue'
$env:IWR_PROBE_OURS = 'iwannaread,iwr-stimulus'
$bin = "$Run\bin"
$probeExe = "$bin\iwr-w32-probe.exe"
$app = "$bin\iwannaread.exe"
$checks = "$Run\checks.txt"
New-Item -ItemType Directory -Force "$Run\shots" | Out-Null
Remove-Item -Force -ErrorAction SilentlyContinue $checks, "$Run\done.txt", "$Run\*.jsonl", "$Run\*.log", "$Run\status-*.json", "$Run\shots\*", "$Run\tm.sqlite*"
Set-Content $checks -Value $null
$env:IWR_FONT_REGULAR = "$bin\NotoSansCJK-Regular.ttc"
$env:IWR_FONT_BOLD = "$bin\NotoSansCJK-Regular.ttc"
$env:RUST_LOG = 'warn,iwannaread=info,iwr_pipeline=info,iwr_capture=info,iwr_bus=info,iced_layershell=info'
$env:NO_COLOR = '1'
# A native crash (access violation and the like) writes its code, address and
# stack here (crates/app/src/crash_log.rs); with a PDB beside the build, named.
$env:IWR_CRASH_LOG = "$Run\crash.log"
$env:RUST_BACKTRACE = '1'
# The phone view on loopback only (no LAN, no firewall prompt).
$env:IWR_PHONE_BIND = '127.0.0.1:0'
# Settings and data the app saves: put back what was there before.
$cfgDir = "$env:APPDATA\iwannaread"
$dataDir = "$env:LOCALAPPDATA\iwannaread"
$cfgBackup = "$Run\cfg-backup"
Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $cfgBackup
$cfgExisted = Test-Path $cfgDir
if ($cfgExisted) { Copy-Item -Recurse $cfgDir $cfgBackup }
$dataBefore = @(if (Test-Path $dataDir) { (Get-ChildItem -Force $dataDir).Name })

function Log($m) { "$(Get-Date -Format 'HH:mm:ss.fff') $m" | Add-Content "$Run\driver.log" }
function Info($m) { "INFO $m" | Add-Content $checks; Log "INFO $m" }
function Check($name, [scriptblock]$cond) {
  $ok = $false
  try { $ok = [bool](& $cond) } catch { Log "check error: $_" }
  if ($ok) { "PASS $name" | Add-Content $checks; Log "PASS $name" }
  else { "FAIL $name" | Add-Content $checks; Log "FAIL $name" }
}
# llama-server too: the start refuses when one runs, so any one is the test's.
function StopOurs { Get-Process iwannaread, iwr-stimulus, llama-server -ErrorAction SilentlyContinue | Stop-Process -Force }
# The first-start part's own models, server and data (part 12).
$fresh = "$(Split-Path $Run)\win-fresh"
$fm = "$fresh\models"; $fl = "$fresh\llama"
# Local AI's model (Hy-MT3 1.8B, about 1.1 GB) is kept between runs here, so a
# rerun does not fetch it again; the OCR and OPUS-MT models and llama.cpp's
# server still download from empty folders every run.
$hfCache = "$(Split-Path $Run)\win-models-cache\hf"
function Finish($why) {
  Log "finish: $why"
  StopOurs
  Start-Sleep -Milliseconds 800
  if ((Test-Path "$fm\hf") -and -not (Test-Path $hfCache)) {
    New-Item -ItemType Directory -Force (Split-Path $hfCache) | Out-Null
    Move-Item "$fm\hf" $hfCache; Log 'kept the Local AI model for the next run'
  }
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $cfgDir
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $fresh
  if ($cfgExisted) { Copy-Item -Recurse $cfgBackup $cfgDir; Log 'put the settings back' } else { Log 'removed the settings this run made' }
  # The app's own logs (llama-server's output among them), before they go.
  foreach ($f in @(Get-ChildItem -File "$dataDir\logs" -ErrorAction SilentlyContinue)) {
    if ($dataBefore -notcontains 'logs') { Copy-Item $f.FullName "$Run\data-$($f.BaseName).log" }
  }
  if (Test-Path $dataDir) {
    foreach ($e in (Get-ChildItem -Force $dataDir)) {
      if ($dataBefore -notcontains $e.Name) { Remove-Item -Recurse -Force $e.FullName; Log "removed $($e.Name) from the data folder (made by this run)" }
    }
  }
  "$why" | Set-Content "$Run\done.txt"
  exit 0
}
function Fatal($m) { "FAIL fatal: $m" | Add-Content $checks; Log "FATAL $m"; Finish "fatal: $m" }
function Probe {
  $out = & $probeExe @args 2>> "$Run\probe.err"
  $script:probeExit = $LASTEXITCODE
  if (-not $out) { return $null }
  try { return ($out | Out-String | ConvertFrom-Json) } catch { Log "probe output not JSON: $out"; return $null }
}
function Inject($steps) {
  $r = Probe input $steps
  if ($script:probeExit -ne 0) { Info "input refused: $($r.error)" }
  return $r
}
function Spawn($exe, $argString) {
  $psi = New-Object System.Diagnostics.ProcessStartInfo $exe, $argString
  $psi.UseShellExecute = $false
  [System.Diagnostics.Process]::Start($psi)
}
function Q($a) { $s = "$a"; if ($s -match '[\s"]' -or $s -eq '') { '"' + ($s -replace '"', '\"') + '"' } else { $s } }
function Ctl {
  $line = ($args | ForEach-Object { Q $_ }) -join ' '
  $psi = New-Object System.Diagnostics.ProcessStartInfo $app, "ctl $line"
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
function J($x) { ($x | ForEach-Object { $_ }) -join ',' }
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
function Fg { (Probe fg).fg }
function SafeTitle($w) {
  if ($null -eq $w) { return '(none)' }
  if ($w.title -match '^(GAME|iwannaread)') { return $w.title }
  return '(a window that is not the test''s)'
}
function Load {
  $cpu = (Get-CimInstance Win32_Processor | Measure-Object -Property LoadPercentage -Average).Average
  $os = Get-CimInstance Win32_OperatingSystem
  $q = try { [int](Get-Counter '\System\Processor Queue Length' -ErrorAction Stop).CounterSamples[0].CookedValue } catch { -1 }
  "cpu $cpu%, processor queue $q, free memory $([int]($os.FreePhysicalMemory / 1024)) MB"
}
# Logical (the app's) to physical (the probe's) on output $id.
function OutRect($s, $id) { foreach ($o in $s.outputs) { if ($o[0] -eq $id) { return $o[1] } }; return $null }
function MonOf($id) { foreach ($m in $mons.monitors) { if ($m.device -eq $id) { return $m } }; return $null }
function Phys($s, $id, $lx, $ly) {
  $o = OutRect $s $id; $m = MonOf $id
  $k = $m.dpi[0] / 96.0
  @([int][math]::Round($m.rect[0] + ($lx - $o.x) * $k), [int][math]::Round($m.rect[1] + ($ly - $o.y) * $k))
}
function PhysRect($s, $id, $r) {
  $a = Phys $s $id $r.x $r.y; $b = Phys $s $id ($r.x + $r.width) ($r.y + $r.height)
  @($a[0], $a[1], ($b[0] - $a[0]), ($b[1] - $a[1]))
}
function Inside($r, $o, $tol) {
  ($r.x -ge $o.x - $tol) -and ($r.y -ge $o.y - $tol) -and ($r.x + $r.width -le $o.x + $o.width + $tol) -and ($r.y + $r.height -le $o.y + $o.height + $tol)
}
$gameLog = "$Run\game.jsonl"
$plog = "$Run\pipeline.jsonl"
$olog = "$Run\overlay.jsonl"
function GameLostFocus($from) { @(Events $gameLog $from | Where-Object { $_.event -eq 'focus' -and $_.focused -eq $false }).Count -gt 0 }
function Translations { Count $plog translation }
# One click on the game at $pt; returns whether its line advanced and a new
# translation came (when $expect).
function Advance($pt, $expect) {
  $n0 = Count $gameLog line_shown; $t0 = Translations
  Inject "move $($pt[0]) $($pt[1]); sleep 200; click; sleep 300" | Out-Null
  $adv = WaitFor 10 'the game shows its next line' { (Count $gameLog line_shown) -gt $n0 }
  if (-not $expect) { return $adv }
  $tr = WaitFor 60 'a new translation' { (Translations) -gt $t0 }
  Start-Sleep -Milliseconds 700
  return ($adv -and $tr)
}

# PostMessageW's wParam is a UIntPtr: build it with [UIntPtr]::new(n). PowerShell
# 5.1 cannot cast an Int32 to UIntPtr ([UIntPtr]2 throws), and a call with such a
# cast never posts anything.
Add-Type -Namespace Iwr -Name W -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string cls, string title);
[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
[DllImport("user32.dll", SetLastError = true)] public static extern bool PostMessageW(IntPtr h, uint msg, UIntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string cls, string title);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessageW(IntPtr h, uint msg, IntPtr w, string l);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
[StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
[StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
[DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int attr, out RECT r, int size);
[DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
public delegate bool EnumProc(IntPtr h, IntPtr l);
[DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr p, EnumProc f, IntPtr l);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassNameW(IntPtr h, System.Text.StringBuilder s, int n);
// A dialog's window rectangle, its client area's top and its file list's
// rectangle, in physical pixels (the probe's coordinates): "x y w h top l t r b".
public static string DialogRects(IntPtr dlg) {
  IntPtr old = SetThreadDpiAwarenessContext(new IntPtr(-4));
  try {
    // The visible frame: GetWindowRect adds invisible resize borders.
    RECT w;
    if (DwmGetWindowAttribute(dlg, 9, out w, Marshal.SizeOf(typeof(RECT))) != 0) GetWindowRect(dlg, out w);
    POINT c = new POINT(); ClientToScreen(dlg, ref c);
    IntPtr list = IntPtr.Zero;
    EnumProc f = (h, l) => {
      var sb = new System.Text.StringBuilder(64); GetClassNameW(h, sb, 64);
      if (sb.ToString() == "SHELLDLL_DefView" && IsWindowVisible(h)) { list = h; return false; }
      return true;
    };
    EnumChildWindows(dlg, f, IntPtr.Zero);
    GC.KeepAlive(f);
    if (list == IntPtr.Zero) return "";
    RECT v; GetWindowRect(list, out v);
    return string.Format("{0} {1} {2} {3} {4} {5} {6} {7} {8}", w.L, w.T, w.R - w.L, w.B - w.T, c.Y, v.L, v.T, v.R, v.B);
  } finally { if (old != IntPtr.Zero) SetThreadDpiAwarenessContext(old); }
}
// Visible top-level windows that belong to process `pid`.
public static int VisibleOf(uint pid) {
  int n = 0; IntPtr h = IntPtr.Zero;
  while ((h = FindWindowExW(IntPtr.Zero, h, null, null)) != IntPtr.Zero) {
    uint p = 0; GetWindowThreadProcessId(h, out p);
    if (p == pid && IsWindowVisible(h)) n++;
  }
  return n;
}
public static int CountTop(string cls) {
  int n = 0; IntPtr h = IntPtr.Zero;
  while ((h = FindWindowExW(IntPtr.Zero, h, cls, null)) != IntPtr.Zero) { if (IsWindowVisible(h)) n++; }
  return n;
}
'@
# Console windows on the desktop: the classic console host's and Windows
# Terminal's.
function ConsoleWindows { [Iwr.W]::CountTop('ConsoleWindowClass') + [Iwr.W]::CountTop('CASCADIA_HOSTING_WINDOW_CLASS') }
# Console hosts started for these processes (a console program gets one as
# its child, even when Windows Terminal then shows it). Call it inside @():
# PowerShell 5.1 gives one CimInstance no Count.
function ConsoleHosts($pids) {
  @(Get-CimInstance Win32_Process | Where-Object { ($pids -contains $_.ParentProcessId) -and ($_.Name -in 'conhost.exe', 'OpenConsole.exe') })
}
# The native Open dialog the app shows for "Choose a model file".
function Chooser { [Iwr.W]::FindWindowW('#32770', 'Choose a model file') }
function ChooserPid($h) { [uint32]$p = 0; if ($h -ne [IntPtr]::Zero) { [void][Iwr.W]::GetWindowThreadProcessId($h, [ref]$p) }; $p }
# A capture of the Open dialog alone. What can show a person's names and
# folders is greyed out on Linux from SHOT.grey.txt (run-e2e.sh): the address
# bar, search box and toolbar (between the title bar and the file list) and the
# navigation pane (Quick access, This PC: left of the file list).
function DialogShot($name, $h) {
  $q = [Iwr.W]::DialogRects($h)
  Log "dialog rects ${name}: $q"
  if (-not $q) { "FAIL screen capture $name skipped: the dialog's file list was not found, so nothing could be greyed out" | Add-Content $checks; return }
  $x, $y, $w, $hh, $top, $l, $t, $r, $b = @($q -split ' ' | ForEach-Object { [int]$_ })
  @("$(0) $($top - $y) $w $($t - $top)", "0 $($t - $y) $($l - $x) $($b - $t)") | Set-Content -Encoding ASCII "$Run\shots\$name.grey.txt"
  Shot $name @($x, $y, $w, $hh)
}
# Scrolls the open Settings sheet down with the mouse wheel until the widget
# $field of ctl status's settings_fields shows, with its bottom at least
# $margin logical pixels above the sheet's (room for a line that appears above
# it). Each status measures again, so its answer is one status late: ask twice.
function Rj($r) { if ($r) { "[$([int]$r.x),$([int]$r.y) $([int]$r.width)x$([int]$r.height)]" } else { '(none)' } }
function ScrollSettingsTo($field, $margin = 0, $tries = 40) {
  for ($i = 0; $i -le $tries; $i++) {
    $null = Status; Start-Sleep -Milliseconds 300
    $s = Status
    if (-not $s -or -not $s.settings_rect) { Log "settings: no sheet to scroll to $field"; return $false }
    $r = $s.settings_rect; $f = $s.settings_fields.$field
    if ($f -and $f.height -ge 8 -and (Inside $f $r 1) -and ($f.y + $f.height -le $r.y + $r.height - $margin)) {
      Log "settings: $field shows at $(Rj $f) in the sheet $(Rj $r) after $i wheel steps"; return $true
    }
    if ($i -eq $tries) { break }
    $q = Phys $s $M.device ($r.x + $r.width / 2) ($r.y + $r.height * 0.6)
    Inject "move $($q[0]) $($q[1]); sleep 100; wheel -1; sleep 250" | Out-Null
  }
  Log "settings: $field did not show after $tries wheel steps (last: $(Rj $f))"
  return $false
}
# Types a path into the dialog's file name box and presses Open (WM_COMMAND IDOK).
function ChooserOpen($h, $path) {
  $e = [Iwr.W]::FindWindowExW($h, [IntPtr]::Zero, 'ComboBoxEx32', [NullString]::Value)
  if ($e -ne [IntPtr]::Zero) { $e = [Iwr.W]::FindWindowExW($e, [IntPtr]::Zero, 'ComboBox', [NullString]::Value) }
  if ($e -ne [IntPtr]::Zero) { $e = [Iwr.W]::FindWindowExW($e, [IntPtr]::Zero, 'Edit', [NullString]::Value) }
  if ($e -eq [IntPtr]::Zero) { Log 'no file name box in the dialog'; return $false }
  [void][Iwr.W]::SendMessageW($e, 0x000C, [IntPtr]::Zero, $path)
  [void][Iwr.W]::PostMessageW($h, 0x0111, [UIntPtr]::new(1), [IntPtr]::Zero)
  return $true
}

# ---------------------------------------------------------------------------
$idle = Probe idle
Log "session $((Get-Process -Id $PID).SessionId), idle $($idle.idle_ms) ms, foreground before: $(SafeTitle $idle.fg)"
if ($idle.idle_ms -lt 60000) { Fatal "someone used this desktop $([int]($idle.idle_ms / 1000)) s ago; not starting" }
if (Get-Process iwannaread, llama-server -ErrorAction SilentlyContinue) { Fatal 'an iwannaread or llama-server already runs here; not starting' }
$os = Get-CimInstance Win32_OperatingSystem
Info "Windows: $($os.Caption) $($os.Version) build $($os.BuildNumber); CPU: $((Get-CimInstance Win32_Processor | Select-Object -First 1).Name); GPUs: $((Get-CimInstance Win32_VideoController | ForEach-Object { $_.Name }) -join '; ')"
Info "load at the start: $(Load)"
Info "settings folder existed before: $cfgExisted; data folder held: $($dataBefore -join ', ')"
$mons = Probe monitors
$mons | ConvertTo-Json -Depth 6 -Compress | Set-Content "$Run\monitors.json"
if ($Monitor -lt 0) { for ($i = 0; $i -lt $mons.monitors.Count; $i++) { if ($mons.monitors[$i].primary) { $Monitor = $i } } }
$M = $mons.monitors[$Monitor]; $MR = $M.rect
$PM = $mons.monitors | Where-Object { $_.primary } | Select-Object -First 1
Info "monitor: $($M.device) rect [$(J $MR)] dpi $($M.dpi[0]) (primary: $($M.primary); $($mons.monitors.Count) monitors)"

# 1. The game: iwr-stimulus over the whole monitor, the VN script. Its --fullscreen
# always takes the primary monitor; on another one it is a borderless window
# placed there (never shown on the primary), its position in the primary's
# logical pixels.
$where = if ($M.primary) { "--fullscreen" } else {
  $ps = $PM.dpi[0] / 96.0; $ms = $M.dpi[0] / 96.0; $inv = [Globalization.CultureInfo]::InvariantCulture
  "--at " + ($MR[0] / $ps).ToString($inv) + "," + ($MR[1] / $ps).ToString($inv) + " --size " + ($MR[2] / $ms).ToString($inv) + "x" + ($MR[3] / $ms).ToString($inv)
}
$g = Spawn "$bin\iwr-stimulus.exe" "$where --cjk-font --title GAME-VN --script `"$bin\pipeline-vn.txt`" --log `"$gameLog`""
if (-not (WaitFor 60 'the game shows its first line' { (Count $gameLog line_shown) -ge 1 })) { Fatal 'the game did not start' }
Start-Sleep 2
if (-not (WaitFor 10 'the game covers the monitor' { Covered $MR })) { Fatal "a window that is not the test's covers the monitor; nothing was clicked or captured" }
$cx = $MR[0] + [int]($MR[2] / 2); $cy = $MR[1] + [int]($MR[3] * 0.35)
if ((Fg).title -ne 'GAME-VN') { Inject "move $cx $cy; sleep 300; click; sleep 500" | Out-Null; Start-Sleep 1 }
Check 'the game is the foreground window' { (Fg).title -eq 'GAME-VN' }
$park = @(($MR[0] + $MR[2] - 40), ($MR[1] + 40))
Inject "move $($park[0]) $($park[1])" | Out-Null
Shot 00-game-only @($MR[0], $MR[1], $MR[2], $MR[3])

# 2. iwannaread run: the game's window by title, OPUS-MT, its own translation
# memory; tray and hotkeys on (the defaults), the first-run sheet off.
$g_mark = (LineCount $gameLog) + 1
$env:IWR_NO_SETUP = '1'
$env:IWR_DEBUG_EVENTS = "file:$Run\events.jsonl"
# The screen captures below are GDI captures of the desktop: let them see the
# overlay (the window capture of the game never includes it anyway).
$env:IWR_WIN32_SHOW_IN_CAPTURE = '1'
$t_start = Get-Date
$cmdline = "/d /c `"`"$app`" run --window GAME-VN --translator opus-mt --tm `"$Run\tm.sqlite`" --max-fps 30 --log `"$plog`" --overlay-log `"$olog`" 2> `"$Run\app.log`"`""
$shell = Spawn "$env:ComSpec" $cmdline
Remove-Item Env:\IWR_NO_SETUP, Env:\IWR_DEBUG_EVENTS, Env:\IWR_WIN32_SHOW_IN_CAPTURE
if (-not (WaitFor 90 'the app answers ctl status' { $null -ne (Status) })) { Fatal 'iwannaread run did not answer ctl status within 90 s' }
$proc = Get-Process iwannaread -ErrorAction SilentlyContinue | Select-Object -First 1
# The 4-core laptop proxy (AGENTS.md rule 10): the app on 4 logical processors.
try { $proc.ProcessorAffinity = [IntPtr]0xF; Info "app pinned to logical processors 0-3" } catch { Info "could not pin the app: $_" }
Info "app pid $($proc.Id); ctl answered $([int]((Get-Date) - $t_start).TotalMilliseconds) ms after the start"
if (-not (WaitFor 60 'capture started' { (Count $plog capture_started) -ge 1 })) { Info 'capture_started never logged' }
$cap = @(Events $plog | Where-Object { $_.event -eq 'capture_started' }) | Select-Object -First 1
Info "capture_started: $($cap | ConvertTo-Json -Compress -Depth 5)"
Check 'the pipeline captures the game window with Windows.Graphics.Capture (source window)' { $cap.source -eq 'window' -and $cap.backend -match 'wgc' }
Check 'the capture excludes the overlay (excludes_overlays true: WDA_EXCLUDEFROMCAPTURE)' { $cap.excludes_overlays -eq $true }
Check 'the picked window is the game (GAME-VN)' { $cap.window.title -eq 'GAME-VN' }
if (-not (WaitFor 120 'the first translation' { (Translations) -ge 1 })) { Info 'no first translation within 120 s' }
Start-Sleep 1.5
$s = Status
$tr = @(Events $plog | Where-Object { $_.event -eq 'translation' }) | Select-Object -First 1
$lf = @(Events $plog | Where-Object { $_.event -eq 'line_found' }) | Select-Object -First 1
Info "first line read: $($lf.text) / translated: $($tr.text) (by $($tr.translator))"
Check 'the first line on screen is read (line_found has text; run-e2e.sh checks that it is Japanese)' { $lf.text.Length -ge 5 }
Check 'and translated offline by OPUS-MT into English' { ($tr.translator -match 'opus') -and ($tr.text -match '[A-Za-z]{3,}') }
Check 'the overlay shows that translation' { $s.text -eq $tr.text -or $s.text -like "*$($tr.text)*" }
Check 'the overlay runs on the win32 backend, on the game''s monitor' { $s.backend -eq 'win32' -and $s.output -eq $M.device }
$O = OutRect $s $M.device
Info "status: mode $($s.mode), display $($s.display), anchor $($s.anchor), game $($s.game), panel [$($s.panel.x),$($s.panel.y) $($s.panel.width)x$($s.panel.height)], output [$($O.x),$($O.y) $($O.width)x$($O.height)]"
Check 'the translation panel is over the game (inside its monitor, which the fullscreen game covers)' { Inside $s.panel $O 1 }
Check 'the profile follows the picked game (status.game is set)' { -not [string]::IsNullOrEmpty($s.game) }
$P = PhysRect $s $M.device $s.panel
Shot 01-first-line @($MR[0], $MR[1], $MR[2], $MR[3])

# 3. New lines: clicks on the game advance it (they are the game's, not the
# overlay's); each new line is read and translated.
$o0 = $s.pointer_presses
$advOk = 0; $lines = 4
for ($i = 1; $i -le $lines; $i++) {
  if (Advance @($cx, $cy) $true) { $advOk++ }
  if ($i -eq 1) { Shot 02-second-line @($MR[0], $MR[1], $MR[2], $MR[3]) }
}
Check "each of $lines clicks on the game showed a new line that was translated ($advOk of $lines)" { $advOk -eq $lines }
# One click right on the translation (not its grip): Reading mode lets it through.
$s = Status
$P = PhysRect $s $M.device $s.panel
$pm = @(($P[0] + [int]($P[2] * 0.3)), ($P[1] + [int]($P[3] * 0.6)))
$w = Probe point $pm[0] $pm[1]
Info "window under the translation's middle: $(SafeTitle $w.window)"
Check 'a click on the translation goes through to the game (it advanced)' { Advance $pm $true }
$s = Status
Check 'the overlay received none of these clicks (pointer presses unchanged)' { $s.pointer_presses -eq $o0 }
Check 'the game stayed the foreground window' { (Fg).title -eq 'GAME-VN' }
Check 'the game never lost focus while the app ran and read lines' { -not (GameLostFocus $g_mark) }
Inject "move $($park[0]) $($park[1])" | Out-Null
Start-Sleep 0.5
Shot 03-after-clicks @($MR[0], $MR[1], $MR[2], $MR[3])

# 4. The hotkey: Alt+Shift+A (the default toggle-arrange) with the game focused.
$hk = @(Select-String -SimpleMatch 'hotkey' "$Run\app.log" | ForEach-Object { $_.Line }) -join ' | '
Info "app log, hotkeys: $hk"
Inject 'key alt+shift+a 120' | Out-Null
$arr = WaitFor 5 'Arrange after the hotkey' { (Status).mode -eq 'arrange' }
Check 'the hotkey Alt+Shift+A switches the overlay to Arrange' { $arr }
Shot 04-arrange-by-hotkey @($MR[0], $MR[1], $MR[2], $MR[3])
if ((Fg).title -eq 'GAME-VN') { Inject 'key alt+shift+a 120' | Out-Null }
Check 'and again back to Reading' { WaitFor 5 'Reading after the hotkey' { (Status).mode -eq 'reading' } }

# A sheet opened by a command from another process does not get the keyboard:
# Windows gives the foreground only to the program the user last gave input
# to. A user's click on the sheet does; then Escape closes it.
function CloseSheet($what) {
  $s = Status
  if (-not $s.settings_rect) { Check "$what has a rectangle in ctl status" { $false }; return }
  $q = Phys $s $M.device ($s.settings_rect.x + 10) ($s.settings_rect.y + 10)
  Info "$what [$([int]$s.settings_rect.x),$([int]$s.settings_rect.y) $([int]$s.settings_rect.width)x$([int]$s.settings_rect.height)]; foreground before a click on it: $(SafeTitle (Fg))"
  Inject "move $($q[0]) $($q[1]); sleep 200; click; sleep 400" | Out-Null
  Check "a click on $what gives it the keyboard (it is the foreground window)" { (Fg).title -match '^iwannaread' }
  Inject 'key esc 60' | Out-Null
  Check "Escape closes $what" { WaitFor 5 "$what closed" { (Status).settings_open -eq $false } }
  Start-Sleep 0.8
  Info "foreground after $what closed: $(SafeTitle (Fg))"
}

# 5. The tray: the menu's Settings item, as the shell sends it (WM_COMMAND to
# the icon's window, which belongs to the app; the taskbar itself is not ours
# to click). [NullString]: PowerShell passes $null to a string parameter as "".
$tw = [Iwr.W]::FindWindowW('iwannaread-tray', [NullString]::Value)
[uint32]$tpid = 0
if ($tw -ne [IntPtr]::Zero) { [void][Iwr.W]::GetWindowThreadProcessId($tw, [ref]$tpid) }
Info "tray window: found $($tw -ne [IntPtr]::Zero), its process $tpid, the app $($proc.Id)"
Check 'the tray icon''s window exists and belongs to the app' { ($tw -ne [IntPtr]::Zero) -and ($tpid -eq $proc.Id) }
if ($tw -ne [IntPtr]::Zero -and $tpid -eq $proc.Id) {
  $posted = [Iwr.W]::PostMessageW($tw, 0x0111, [UIntPtr]::new(2), [IntPtr]::Zero)
  $err = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
  Info "WM_COMMAND 2 posted to the tray window: $posted (last error $err)"
}
Check 'the tray menu''s Settings opens the Settings sheet' { WaitFor 10 'Settings open' { (Status).settings_open -eq $true } }
Info "app log, tray: $(@(Select-String -SimpleMatch 'tray' "$Run\app.log" | ForEach-Object { $_.Line }) -join ' | ')"
Start-Sleep 1.5
if ((Status).settings_open) {
  Shot 05-settings-from-tray @($MR[0], $MR[1], $MR[2], $MR[3])
  # Settings' "Choose a model file" (ctl setting local-choose is the button):
  # the system's Open dialog, above the sheet, then Cancel.
  Ctl setting local-choose x | Out-Null
  $opened = WaitFor 15 'the file chooser' { (Chooser) -ne [IntPtr]::Zero }
  $dlg = Chooser
  Check 'Choose a model file opens the system''s Open dialog, a window of the app' { $opened -and (ChooserPid $dlg) -eq $proc.Id }
  if ($opened) {
    # No capture here: the dialog opens in the real models folder. Part 12's
    # capture shows it in the test's own folder.
    Start-Sleep 1.5
    [void][Iwr.W]::PostMessageW($dlg, 0x0111, [UIntPtr]::new(2), [IntPtr]::Zero)
    Check 'Cancel closes the dialog' { WaitFor 10 'the chooser closed' { (Chooser) -eq [IntPtr]::Zero } }
    # A dialog left open holds the foreground and spoils every later step.
    if ((Chooser) -ne [IntPtr]::Zero) { [void][Iwr.W]::PostMessageW((Chooser), 0x0010, [UIntPtr]::Zero, [IntPtr]::Zero); Start-Sleep 1 }
    Check 'after Cancel the app answers and no model was chosen' { (Status).settings_open -and (Count $olog local_ai_choice) -eq 0 }
  }
  CloseSheet 'the Settings sheet'
}

# 6. The first-run setup sheet, opened again by ctl.
Ctl setup | Out-Null
Check 'ctl setup opens the setup sheet (setup_step set)' { WaitFor 10 'setup open' { $t = Status; $t.settings_open -and $t.setup_step } }
Start-Sleep 1.5
Info "setup step: $((Status).setup_step)"
Shot 06-setup @($MR[0], $MR[1], $MR[2], $MR[3])
CloseSheet 'the setup sheet'
# Back to the game for the rest (a click on it, which it takes as "next line").
# Its line is translated before the next step: one still being translated when
# the pause below comes would be counted as a line translated while paused.
if ((Fg).title -ne 'GAME-VN') { Advance @($cx, $cy) $true | Out-Null }
Check 'the game is the foreground window again' { (Fg).title -eq 'GAME-VN' }

# 7. The area picker: ctl select, a click on the dialogue's text line (the
# picker offers detected text blocks, not the whole box), then
# its action bar's "Translate here" (in place), as scripts/e2e/area.sh does.
Ctl select | Out-Null
$pick = WaitFor 10 'the picker is open' { (Status).picking -eq $true }
Check 'ctl select opens the area picker' { $pick }
$dx = $MR[0] + [int]($MR[2] * 0.2); $dy = $MR[1] + [int]($MR[3] * 0.76)
Inject "move $dx $dy; sleep 150; move $($dx + 2) $($dy + 1); sleep 400" | Out-Null
Start-Sleep 0.5
Shot 07-picker @($MR[0], $MR[1], $MR[2], $MR[3])
Inject 'click; sleep 500' | Out-Null
$s = Status
Info "picker selection after a click on the dialogue box: $($s.selection | ConvertTo-Json -Compress); bar $($s.picker_bar | ConvertTo-Json -Compress)"
Check 'a click on the dialogue box selects the box the picker found there' { $s.selection -and $s.picker_bar }
$picked = $false
if ($s.picker_bar) {
  Shot 07b-picker-selected @($MR[0], $MR[1], $MR[2], $MR[3])
  $b = Phys $s $M.device ($s.picker_bar.x + 40) ($s.picker_bar.y + 23)
  Inject "move $($b[0]) $($b[1]); sleep 200; click; sleep 800" | Out-Null
  $picked = WaitFor 10 'the picker closed with an area' { $t = Status; (-not $t.picking) -and $t.area }
}
$s = Status
Info "after Translate here: picking $($s.picking), area $($s.area | ConvertTo-Json -Compress), display $($s.display)"
Check '"Translate here" sets the area and shows it in place' { $picked -and $s.display -eq 'in_place' }
if ($s.picking) { Ctl clear-area | Out-Null }
if ($picked) {
  $bl = WaitFor 60 'blocks in place' { $t = Status; @($t.blocks | Where-Object { $_.text }).Count -ge 1 }
  Start-Sleep 1
  $s = Status
  Info "in place: blocks $(($s.blocks | ForEach-Object { "[$([int]$_.rect.x),$([int]$_.rect.y) $([int]$_.rect.width)x$([int]$_.rect.height)] $($_.text)" }) -join ' ')"
  Check 'in place: the translated blocks lie over the game''s text (inside the picked area)' { $bl -and (@($s.blocks | Where-Object { -not (Inside $_.rect $s.area 8) }).Count -eq 0) }
  Inject "move $($park[0]) $($park[1])" | Out-Null
  Start-Sleep 0.5
  Shot 08-in-place @($MR[0], $MR[1], $MR[2], $MR[3])
  # The game minimised for a while with the area in place. The desktop shows
  # meanwhile: nothing is clicked or captured until the game is back.
  $gw = [Iwr.W]::FindWindowW([NullString]::Value, 'GAME-VN')
  $area0 = (Status).area | ConvertTo-Json -Compress
  [void][Iwr.W]::ShowWindow($gw, 6)
  $away = WaitFor 8 'the minimised message' { (Status).unplaced -match 'minimised, hidden or closed' }
  $s = Status
  Info "game minimised: $($s.unplaced)"
  Check 'a minimised game: the bar says so, in plain words' { $away -and $s.badge -eq $s.unplaced -and -not $s.area }
  [void][Iwr.W]::ShowWindow($gw, 9)
  Check 'the game restored: the message goes, and the area is back in its place' { WaitFor 8 'the game placed again' { $t = Status; (-not $t.unplaced) -and (-not $t.badge) -and $t.display -eq 'in_place' -and ($t.area | ConvertTo-Json -Compress) -eq $area0 } }
  # Windows decides who gets the foreground then: with a person's programs open
  # on another monitor it can stay with them. The overlay must never have it,
  # and a click on the game brings it back in front (the probe refuses a click
  # that would land on another program's window; the taskbar may show over the
  # game's lower edge until then).
  $back = WaitFor 5 'the game in the foreground' { (Fg).title -eq 'GAME-VN' }
  $fgw = Fg
  Info "after the restore the foreground is: $(SafeTitle $fgw) (the game's again within 5 s: $back)"
  Check 'the game restored: the overlay did not take the foreground' { $fgw.title -notmatch '^iwannaread' }
  Check 'and the next line is translated' { Advance @($cx, $cy) $true }
  Ctl clear-area | Out-Null
  Ctl display subtitle | Out-Null
  Start-Sleep 1
}
# Its line is translated before the next step: one still being translated when
# the pause below comes would be counted as a line translated while paused.
if ((Fg).title -ne 'GAME-VN') { Advance @($cx, $cy) $true | Out-Null }
Check 'the picker and the in-place step left the game the foreground window' { (Fg).title -eq 'GAME-VN' }

# 8. The phone view (loopback only).
Ctl setting phone on | Out-Null
$ph = WaitFor 10 'the phone view' { (Status).phone_url }
$s = Status
$url = "$($s.phone_url)"
Info "phone view url (host part not recorded): $($url -replace '^https?://[^/]+', 'http://HOST')"
$page = $null
if ($url) {
  $u = [Uri]$url
  try { $page = Invoke-WebRequest -UseBasicParsing -TimeoutSec 10 ("http://127.0.0.1:$($u.Port)$($u.PathAndQuery)") } catch { Info "phone view fetch: $_" }
}
Check 'the phone view serves its page on loopback (HTTP 200, HTML)' { $page -and $page.StatusCode -eq 200 -and $page.Content -match '<html' }
Ctl setting phone off | Out-Null
Check 'and stops when turned off' { WaitFor 5 'phone off' { -not (Status).phone_url } }

# 9. ctl verbs: pause (a new line is not read), resume, toggle, peek, status.
Ctl pause | Out-Null
Start-Sleep 0.3
$t0 = Translations
Check 'ctl pause: status says paused' { (Status).paused -eq $true }
Advance @($cx, $cy) $false | Out-Null
Start-Sleep 3
Check 'while paused a new line is not translated' { (Translations) -eq $t0 }
Ctl resume | Out-Null
Check 'ctl resume: the waiting line is translated' { WaitFor 60 'translation after resume' { (Translations) -gt $t0 } }
Ctl toggle | Out-Null
Check 'ctl toggle: Arrange' { WaitFor 5 'arrange' { (Status).mode -eq 'arrange' } }
Ctl toggle | Out-Null
Check 'ctl toggle: Reading again' { WaitFor 5 'reading' { (Status).mode -eq 'reading' } }
Ctl peek on | Out-Null
Check 'ctl peek on hides the translation' { WaitFor 5 'peeking' { (Status).peeking -eq $true } }
Ctl peek off | Out-Null
Check 'ctl peek off shows it again' { WaitFor 5 'not peeking' { (Status).peeking -eq $false } }
Info "load at the end: $(Load)"
$s = Status
Check 'over the run the overlay never got a key or a click' { $s.key_presses -eq 0 -and $s.pointer_presses -eq $o0 }

# 9b. Read on press (Raw Input, crates/bus/src/winpress.rs): Enter in the game
# reads the line it brings, and the game still gets the key; then a click.
function Trig($from) { @(Events $plog | Where-Object { $_.event -eq 'trigger' -and $_.from -eq $from }).Count }
$p0 = (LineCount $plog) + 1
Ctl setting read-on presses | Out-Null
$null = WaitFor 30 'the press watcher' { @(Events $plog $p0 | Where-Object { $_.event -eq 'press_watch' }).Count -ge 1 }
$w0 = Events $plog $p0 | Where-Object { $_.event -eq 'press_watch' } | Select-Object -Last 1
Info "press watch: $($w0 | ConvertTo-Json -Compress)"
Check 'read on press: the pipeline watches presses with Raw Input' { $w0 -and $w0.watching -eq $true -and $w0.backend -eq 'windows-rawinput' }
Start-Sleep 3
if ((Fg).title -ne 'GAME-VN') { Advance @($cx, $cy) $false | Out-Null; Start-Sleep 3 }
$n0 = Count $gameLog line_shown; $t0 = Translations; $k0 = Trig 'key'
Inject 'key enter 60' | Out-Null
Check 'Enter in the game: the game shows its next line (the key still reached it)' { WaitFor 10 'the next line' { (Count $gameLog line_shown) -gt $n0 } }
Check 'and the app reads that line on the press (a trigger from a key, then its translation)' { (WaitFor 30 'a key trigger' { (Trig 'key') -gt $k0 }) -and (WaitFor 60 'its translation' { (Translations) -gt $t0 }) }
Start-Sleep 2
$c0 = Trig 'click'
Check 'a click in the game reads the next line too (a trigger from a click)' { (Advance @($cx, $cy) $true) -and (Trig 'click') -gt $c0 }
Info "triggers: key $(Trig 'key'), click $(Trig 'click')"
Ctl setting read-on changes | Out-Null
Inject "move $($park[0]) $($park[1])" | Out-Null

# 9c. The console launcher (crates/cli): iwannaread.com beside iwannaread.exe.
# Typed as `iwannaread` at a prompt, cmd and PowerShell pick .com before .exe
# (PATHEXT); it runs the GUI exe, waits for it and gives its exit code. Run in
# a classic console like a person's prompt, with the app still running so
# `ctl status` answers; the screen goes to console-launcher.txt.
$com = "$bin\iwannaread.com"
$bytes = [IO.File]::ReadAllBytes($com)
$csub = [BitConverter]::ToUInt16($bytes, [BitConverter]::ToInt32($bytes, 0x3C) + 0x5C)
$bytes = $null
Info "PE subsystem of iwannaread.com: $csub (2 = Windows GUI, 3 = console)"
Check 'iwannaread.com is a console program (PE subsystem 3)' { $csub -eq 3 }
$lc = "$Run\console-launcher.ps1"
@'
param([string]$Bin, [string]$Out)
$env:PATH = "$Bin;$env:PATH"
"resolved: $((Get-Command iwannaread).Name)"
iwannaread --version
"ps version exit $LASTEXITCODE"
iwannaread probe
"ps probe exit $LASTEXITCODE"
iwannaread ctl status
"ps status exit $LASTEXITCODE"
iwannaread ctl no-such-verb
"ps bad verb exit $LASTEXITCODE"
cmd /d /v:on /c "iwannaread --version & echo cmd version errorlevel !ERRORLEVEL!"
cmd /d /v:on /c "iwannaread ctl status & echo cmd status errorlevel !ERRORLEVEL!"
cmd /d /v:on /c "iwannaread ctl no-such-verb & echo cmd bad verb errorlevel !ERRORLEVEL!"
# Control: the GUI exe itself. PowerShell does not wait for it and leaves
# $LASTEXITCODE as it was.
$global:LASTEXITCODE = 77
& "$Bin\iwannaread.exe" ctl no-such-verb
"ps gui exe exit $LASTEXITCODE"
Start-Sleep 2
$raw = $Host.UI.RawUI
$y = $raw.CursorPosition.Y; $w = $raw.BufferSize.Width
$cells = $raw.GetBufferContents((New-Object System.Management.Automation.Host.Rectangle 0, 0, ($w - 1), $y))
$lines = for ($r = 0; $r -le $y; $r++) { -join (0..($w - 1) | ForEach-Object { $cells[$r, $_].Character }) }
$lines | ForEach-Object { $_.TrimEnd() } | Set-Content -Encoding UTF8 $Out
'@ | Set-Content -Encoding ASCII $lc
$lt = "$Run\console-launcher.txt"
Remove-Item -Force -ErrorAction SilentlyContinue $lt
$c0l = ConsoleWindows
$term = Start-Process conhost.exe -ArgumentList "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$lc`" -Bin `"$bin`" -Out `"$lt`"" -WindowStyle Minimized -PassThru
$null = WaitFor 90 'the launcher check wrote its screen' { Test-Path $lt }
$null = $term.WaitForExit(15000)
$ll = @(Lines $lt)
function At($pat) { for ($k = 0; $k -lt $ll.Count; $k++) { if ($ll[$k] -match $pat) { return $k } }; return -1 }
Info "launcher console: $($ll.Count) lines; $((@($ll | Where-Object { $_ -match 'exit|errorlevel|resolved' })) -join ' | ')"
Check 'typed as iwannaread, PowerShell runs iwannaread.com (PATHEXT picks .com)' { (At '^resolved: iwannaread\.com$') -ge 0 }
Check 'iwannaread.com --version prints, is waited for, and sets $LASTEXITCODE 0' { $v = At 'iwannaread \d'; $v -ge 0 -and $v -lt (At '^ps version exit 0$') }
Check 'iwannaread.com probe prints its JSON, is waited for, and sets $LASTEXITCODE 0' { $v = At '"backend"'; $v -ge 0 -and $v -lt (At '^ps probe exit 0$') }
Check 'iwannaread.com ctl status prints the reply, is waited for, and sets $LASTEXITCODE 0' { $v = At '"mode":'; $v -ge 0 -and $v -lt (At '^ps status exit 0$') }
Check 'iwannaread.com ctl with a bad verb prints the usage and sets $LASTEXITCODE 2' { $v = At '^usage:'; $v -ge 0 -and $v -lt (At '^ps bad verb exit 2$') }
Check 'in cmd, iwannaread --version and ctl status give %ERRORLEVEL% 0' { (At '^cmd version errorlevel 0$') -ge 0 -and (At '^cmd status errorlevel 0$') -ge 0 }
Check 'in cmd, iwannaread ctl with a bad verb gives %ERRORLEVEL% 2' { (At '^cmd bad verb errorlevel 2$') -ge 0 }
Info "control, the GUI exe typed with its path: $(($ll | Where-Object { $_ -match '^ps gui exe exit' }) -join ' ') (77 = PowerShell did not wait and set no exit code)"
Check 'the launcher left no iwannaread process but the running app' { @(Get-Process iwannaread -ErrorAction SilentlyContinue).Count -eq 1 }

# 10. Quit: nothing left running.
Ctl quit | Out-Null
$gone = WaitFor 15 'the app exited' { -not (Get-Process iwannaread -ErrorAction SilentlyContinue) }
Check 'ctl quit ends the app within 15 s' { $gone }
Check 'no llama-server and no iwannaread process is left' { -not (Get-Process iwannaread, llama-server -ErrorAction SilentlyContinue) }
Check 'the tray icon''s window is gone' { [Iwr.W]::FindWindowW('iwannaread-tray', [NullString]::Value) -eq [IntPtr]::Zero }
Check 'after the app quit the game is the foreground window' { (Fg).title -eq 'GAME-VN' }
$errs = @(Select-String -Pattern ' ERROR |panicked' "$Run\app.log" | ForEach-Object { $_.Line })
Info "app log: $((Lines "$Run\app.log").Count) lines, $($errs.Count) ERROR or panic lines"
Check 'the app logged no panic' { -not (Select-String -Quiet -SimpleMatch 'panicked' "$Run\app.log") }

# 11. The exe is a Windows GUI program, so a start from Explorer opens no
# console window; started from a terminal it still prints there.
$bytes = [IO.File]::ReadAllBytes($app)
$sub = [BitConverter]::ToUInt16($bytes, [BitConverter]::ToInt32($bytes, 0x3C) + 0x5C)
$bytes = $null
Info "PE subsystem of iwannaread.exe: $sub (2 = Windows GUI, 3 = console)"
Check 'iwannaread.exe is a Windows GUI program (PE subsystem 2)' { $sub -eq 2 }
# Control: a console program started the way Explorer starts programs
# (ShellExecute) gets a console host, which the check below would see.
$ctrl = Start-Process cmd.exe -ArgumentList '/d /c ping -n 4 127.0.0.1 >nul' -WindowStyle Minimized -PassThru
Start-Sleep 1.5
$ch = @(ConsoleHosts @($ctrl.Id))
Info "control: cmd.exe started with ShellExecute has $($ch.Count) console host(s)"
Check 'control: the console check sees the console a console program gets' { $ch.Count -ge 1 }
$null = $ctrl.WaitForExit(15000)
# From a terminal: PowerShell in a classic console runs --version (PowerShell
# does not wait for a GUI program) and `cmd /c ... probe`, then copies its
# screen to console.txt.
$cc = "$Run\console-check.ps1"
@'
param([string]$App, [string]$Out)
& $App --version
Start-Sleep 2
cmd /d /c $App probe
Start-Sleep 2
$raw = $Host.UI.RawUI
$y = $raw.CursorPosition.Y; $w = $raw.BufferSize.Width
$cells = $raw.GetBufferContents((New-Object System.Management.Automation.Host.Rectangle 0, 0, ($w - 1), $y))
$lines = for ($r = 0; $r -le $y; $r++) { -join (0..($w - 1) | ForEach-Object { $cells[$r, $_].Character }) }
$lines | ForEach-Object { $_.TrimEnd() } | Set-Content -Encoding UTF8 $Out
'@ | Set-Content -Encoding ASCII $cc
$ct = "$Run\console.txt"
$term = Start-Process conhost.exe -ArgumentList "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$cc`" -App `"$app`" -Out `"$ct`"" -WindowStyle Minimized -PassThru
$null = WaitFor 60 'the terminal check wrote its screen' { Test-Path $ct }
$null = $term.WaitForExit(15000)
$txt = (Lines $ct) -join "`n"
Check 'started from a terminal (PowerShell in a console), --version prints there' { $txt -match 'iwannaread \d' }
Check 'and probe, through cmd /c, prints its JSON there' { $txt -match '"backend"' }

# 12. A first start the way Explorer starts it (ShellExecute, no terminal), with
# an empty models folder and no llama.cpp server: the models download in a
# child process under the notice overlay, with no console window anywhere.
# Then Settings, Local AI, "Run by iwannaread" with the smallest recommended
# model (Hy-MT3 1.8B, made for the processor): the model and the server download,
# Local AI reaches Ready and translates a line.
New-Item -ItemType Directory -Force $fm, $fl | Out-Null
$env:IWR_MODELS_DIR = $fm; $env:IWR_LLAMA_DIR = $fl
# llama.cpp's server download held to 4 MB/s (about 10 s for its 39 MB): at
# full speed it takes about a second, too short to see Settings show it.
$env:IWR_LLAMA_DOWNLOAD_PACE = '4000000'
$env:IWR_NO_SETUP = '1'; $env:IWR_NO_TRAY = '1'; $env:IWR_NO_HOTKEYS = '1'; $env:IWR_WIN32_SHOW_IN_CAPTURE = '1'
$plog2 = "$Run\pipeline-fresh.jsonl"; $olog2 = "$Run\overlay-fresh.jsonl"
$c0 = ConsoleWindows
$t_fresh = Get-Date
$fp = Start-Process -FilePath $app -ArgumentList "run --window GAME-VN --translator opus-mt --tm `"$fresh\tm.sqlite`" --log `"$plog2`" --overlay-log `"$olog2`"" -PassThru
Remove-Item Env:\IWR_NO_SETUP, Env:\IWR_NO_TRAY, Env:\IWR_NO_HOTKEYS, Env:\IWR_WIN32_SHOW_IN_CAPTURE
$seen = @{}; $hosts = 0; $most = 0; $noticeShot = $false; $up = $false; $noticePid = [uint32]0
$end = (Get-Date).AddSeconds(900)
while ((Get-Date) -lt $end) {
  $ps = @(Get-CimInstance Win32_Process -Filter "Name='iwannaread.exe'")
  $most = [math]::Max($most, $ps.Count)
  $dl = $false; $notice = $false
  foreach ($q in $ps) {
    $c = "$($q.CommandLine)"
    $kind = if ($c -match ' download-models') { 'download-models' } elseif ($c -match ' overlay ') { 'notice overlay' } elseif ($c -match ' run ') { 'run' } else { 'ctl' }
    $seen[$kind] = $true
    if ($kind -eq 'download-models') { $dl = $true }
    if ($kind -eq 'notice overlay') { $notice = $true; $noticePid = [uint32]$q.ProcessId }
  }
  $hosts += @(ConsoleHosts @($ps | ForEach-Object { $_.ProcessId })).Count
  # The download takes seconds: capture the notice as soon as it shows its text
  # in a window. It answers ctl before its window opens (the GPU's start takes
  # seconds on some PCs), so wait for the window and give it a moment to draw.
  if ($notice -and -not $noticeShot -and [Iwr.W]::VisibleOf($noticePid) -gt 0) {
    $ns = Status
    if ($ns -and "$($ns.text)" -match 'ownload') {
      # Only the test's monitor is covered for captures: a notice on another
      # monitor is recorded by its status alone.
      if ("$($ns.output)" -eq "$($M.device)") {
        Start-Sleep -Milliseconds 1200
        Shot 09-download-notice @($MR[0], $MR[1], $MR[2], $MR[3])
      }
      $noticeShot = $true
      Info "the notice overlay's text: $($ns.text); on $($ns.output) (the test's monitor: $($M.device)), panel $(J $ns.panel)"
    }
  }
  # The notice overlay answers ctl too: wait for it to go and for `run`'s own log.
  if (-not $dl -and -not $notice -and $seen['download-models'] -and (Test-Path $plog2) -and $null -ne (Status)) { $up = $true; break }
  if ($fp.HasExited) { break }
  Start-Sleep 1
}
Info "fresh start: answered $up after $([int]((Get-Date) - $t_fresh).TotalSeconds) s; processes seen: $($seen.Keys -join ', '); at most $most iwannaread processes; console hosts seen $hosts; console windows $c0 before, $(ConsoleWindows) after"
Info "models downloaded: $((Get-ChildItem -Directory $fm -ErrorAction SilentlyContinue).Name -join ', ')"
Check 'from an empty models folder the first start downloaded the OCR and OPUS-MT models' { @(Get-ChildItem -Directory $fm).Count -ge 3 }
Check 'the download ran as a download-models child beside the notice overlay' { $seen['download-models'] -and $seen['notice overlay'] }
Check 'started as Explorer starts it, neither the app nor its children opened a console' { $up -and $hosts -eq 0 -and (ConsoleWindows) -le $c0 }
Check 'the freshly started app translates the game''s line' { WaitFor 90 'a translation' { (Count $plog2 translation) -ge 1 } }
$fproc = Get-Process -Id $fp.Id -ErrorAction SilentlyContinue
if ($fproc) { try { $fproc.ProcessorAffinity = [IntPtr]0xF } catch {} }

Ctl settings | Out-Null
Ctl setting engine local-ai | Out-Null
Ctl setting local-way managed | Out-Null
# Settings scrolled to Local AI's line, so the shot during the server's
# download shows its progress there (the line appears above these buttons).
$scrolled = ScrollSettingsTo 'local_buttons' 160
Info "Settings scrolled to Local AI's buttons before the download: $scrolled"
# The model from an earlier run, when kept: the download verifies it and stops.
if (Test-Path $hfCache) { Move-Item $hfCache "$fm\hf"; Info 'Local AI model: kept from an earlier run (the download verifies its SHA-256 and does not fetch it again)' } else { Info 'Local AI model: not kept from an earlier run, downloading it' }
Ctl setting local-get hy-mt3-1.8b | Out-Null
$phases = New-Object System.Collections.Generic.List[string]
$prog = $null; $dlLine = $null; $engineShot = $false; $ready = $false; $la = $null; $lineShown = $null
$end = (Get-Date).AddSeconds(2100)
$silentSince = $null
while ((Get-Date) -lt $end) {
  $s = Status
  # An app that has gone, or stopped answering for a minute, will not get there.
  if ($fp.HasExited) { Info "the fresh app exited during Local AI's start, exit code $($fp.ExitCode)"; break }
  if ($null -eq $s) {
    if (-not $silentSince) { $silentSince = Get-Date; Log 'the fresh app does not answer ctl status' }
    elseif (((Get-Date) - $silentSince).TotalSeconds -gt 60) { Info "the fresh app stopped answering ctl status for 60 s during Local AI's start (still running: $(-not $fp.HasExited))"; break }
    Start-Sleep 2; continue
  }
  $silentSince = $null
  $la = $s.local_ai
  if ($la) {
    if ($phases.Count -eq 0 -or $phases[$phases.Count - 1] -ne $la.phase) { $phases.Add("$($la.phase)"); Log "local ai: $($la | ConvertTo-Json -Compress)" }
    if ($la.engine_progress) { $prog = $la.engine_progress }
    if ($la.engine_download) {
      $dlLine = $la.engine_download
      if (-not $engineShot -and $prog -and $prog[0] -gt 0) {
        # Settings' Local AI line in view and saying the download's progress
        # (`settings_line`, what the sheet draws): only then the shot, and the
        # check that Settings shows the progress. Asked again after the shot.
        $f = $s.settings_fields.local_line
        if (-not ($f -and $s.settings_rect -and (Inside $f $s.settings_rect 1))) { $null = ScrollSettingsTo 'local_line' 0 6; $s = Status }
        $f = $s.settings_fields.local_line
        if ($s -and $s.local_ai.settings_line -match 'Downloading llama.cpp' -and $f -and $s.settings_rect -and (Inside $f $s.settings_rect 1)) {
          $before = $s.local_ai.settings_line
          Shot 10-engine-download @($MR[0], $MR[1], $MR[2], $MR[3]); $engineShot = $true
          $after = (Status).local_ai.settings_line
          $lineShown = "at $(Rj $f) in the sheet $(Rj $s.settings_rect); Settings' line before the shot: $before; after it: $after"
        }
      }
    }
    if ($la.phase -eq 'ready') { $ready = $true; break }
    if ($la.phase -eq 'failed') { break }
  }
  # Often while Local AI starts, so the server's download (a few seconds) is seen.
  if (-not $engineShot -and $la -and $la.phase -eq 'starting') { Start-Sleep -Milliseconds 150 } else { Start-Sleep 2 }
}
Info "local ai phases: $($phases -join ' > '); server download $(J $prog) bytes; line: $dlLine; last: $($la | ConvertTo-Json -Compress)"
Info "load after Local AI: $(Load)"
Check 'Local AI downloads llama.cpp''s server, with its progress in ctl status' { $prog -and $prog[0] -gt 0 -and $dlLine -match 'Downloading llama.cpp' }
Info "Settings' Local AI line during the server's download: $(if ($lineShown) { $lineShown } else { 'never in view' })"
Check 'Settings shows the download''s progress: its Local AI line says it, in view, when shot 10 is taken' { [bool]$lineShown }
Check 'Local AI reaches Ready with the smallest recommended model' { $ready }
$srv = @(Get-CimInstance Win32_Process -Filter "Name='llama-server.exe'")
Info "llama-server: $($srv.Count) process(es), parent $(J ($srv | ForEach-Object { $_.ParentProcessId })), the app $($fp.Id)"
# A console program started with CREATE_NO_WINDOW still gets a console host,
# one without a window: what matters is that no console window shows.
$srvHosts = @(ConsoleHosts @($srv | ForEach-Object { $_.ProcessId }))
$hostWins = 0; foreach ($hh in $srvHosts) { $hostWins += [Iwr.W]::VisibleOf([uint32]$hh.ProcessId) }
Info "llama-server's console hosts: $($srvHosts.Count), their visible windows: $hostWins; console windows on the desktop: $c0 before the fresh start, $(ConsoleWindows) now"
Check 'llama-server runs as a child of the app with no console window' { $srv.Count -ge 1 -and ($srv | Where-Object { $_.ParentProcessId -eq $fp.Id }) -and $hostWins -eq 0 -and (ConsoleWindows) -le $c0 }
if ($ready) {
  # One line through Local AI: a click advances the game, the app reads it.
  $t0 = Count $plog2 translation
  Inject "move $cx $cy; sleep 200; click; sleep 300" | Out-Null
  $byLocal = { @(Events $plog2 | Where-Object { $_.event -eq 'translation' } | Select-Object -Skip $t0 | Where-Object { $_.translator -ne 'opus-mt' -and -not $_.fallback }) }
  # @(): one PSCustomObject has no Count in PowerShell 5.1.
  $got = WaitFor 180 'a Local AI translation' { @(& $byLocal).Count -ge 1 }
  $lt = @(& $byLocal | Select-Object -First 1)
  if ($lt.Count -gt 0) { Info "Local AI translation: translator $($lt[0].translator), $([int]$lt[0].timing.total_ms) ms: $($lt[0].raw)" }
  Check 'Local AI translates the game''s next line (not OPUS-MT, no fallback)' { $got }
  Start-Sleep 1.5
  Shot 11-local-ai-ready @($MR[0], $MR[1], $MR[2], $MR[3])
}
# The file chooser again, this time pointed at the downloaded model.
$gguf = (Get-ChildItem -Recurse -File -Filter *.gguf $fm -ErrorAction SilentlyContinue | Select-Object -First 1).FullName
Info "downloaded model file: $(if ($gguf) { $gguf.Substring($fresh.Length) } else { '(none)' })"
if ((Status).settings_open -ne $true) { Ctl settings | Out-Null; Start-Sleep 1 }
Ctl setting local-choose x | Out-Null
$opened = WaitFor 15 'the file chooser' { (Chooser) -ne [IntPtr]::Zero }
$dlg = Chooser
$c1 = Count $olog2 local_ai_choice
if ($opened -and $gguf) {
  Start-Sleep 1
  # It opens in the models folder, here the test's own (IWR_MODELS_DIR).
  DialogShot 12-file-chooser-local-ai $dlg
  $null = ChooserOpen $dlg $gguf
} elseif ($opened) {
  # Nothing to choose: close the dialog so the quit below is not blocked.
  [void][Iwr.W]::PostMessageW($dlg, 0x0111, [UIntPtr]::new(2), [IntPtr]::Zero)
}
Check 'the Open dialog takes a typed path: the downloaded model becomes the Local AI model' {
  (WaitFor 10 'the chooser closed' { (Chooser) -eq [IntPtr]::Zero }) -and
  (WaitFor 10 'a local_ai_choice' { (Count $olog2 local_ai_choice) -gt $c1 }) -and
  ((Events $olog2 | Where-Object { $_.event -eq 'local_ai_choice' } | Select-Object -Last 1).model -eq $gguf)
}
Check 'and Local AI is Ready on it' { WaitFor 120 'ready again' { $t = (Status).local_ai; $t.phase -eq 'ready' -and $t.model -eq [IO.Path]::GetFileNameWithoutExtension($gguf) } }
Ctl quit | Out-Null
$gone = WaitFor 20 'the fresh app exited' { -not (Get-Process iwannaread -ErrorAction SilentlyContinue) }
Check 'ctl quit ends the fresh app, and no llama-server is left' { $gone -and (WaitFor 10 'no llama-server' { -not (Get-Process llama-server -ErrorAction SilentlyContinue) }) }
Remove-Item Env:\IWR_MODELS_DIR, Env:\IWR_LLAMA_DIR
Finish 'done'
