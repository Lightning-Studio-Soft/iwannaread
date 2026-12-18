# Hotkeys and tray on a real Windows desktop (docs/phase3/hotkeys-tray.md). Run
# on the logged-in desktop by spikes/win32-overlay/scripts/windows-session.ps1;
# started from Linux by scripts/windows/hotkeys-tray.sh.
#
#   powershell -File hotkeys-tray.ps1 -Run DIR
#
# DIR\bin holds iwr-w32-game.exe, iwr-w32-probe.exe and win_hotkeys_probe.exe.
# The desktop is a person's: no -Force (it refuses when the desktop was used in
# the last minute), the only input is `iwr-w32-probe input`, which types only
# while one of the test's own windows is in the foreground, and the only windows
# are the test game (a small one) and the notification-area icon.
# Writes DIR\checks.txt (PASS/FAIL/INFO lines) and DIR\done.txt.
param([Parameter(Mandatory)][string]$Run)
$ErrorActionPreference = 'Continue'
$bin = "$Run\bin"
$probeExe = "$bin\iwr-w32-probe.exe"
$checks = "$Run\checks.txt"
$hk = "$Run\hotkeys.jsonl"
$stop = "$Run\stop.txt"
Remove-Item -Force -ErrorAction SilentlyContinue $checks, "$Run\done.txt", "$Run\*.jsonl", $stop, "$Run\driver.log"
Set-Content $checks -Value $null
function Log($m) { "$(Get-Date -Format 'HH:mm:ss.fff') $m" | Add-Content "$Run\driver.log" }
function Info($m) { "INFO $m" | Add-Content $checks; Log "INFO $m" }
function Check($name, [scriptblock]$cond) {
  $ok = $false
  try { $ok = [bool](& $cond) } catch { Log "check error: $_" }
  $(if ($ok) { "PASS $name" } else { "FAIL $name" }) | Add-Content $checks
  Log "$(if ($ok) { 'PASS' } else { 'FAIL' }) $name"
}
function Finish($why) {
  Log "finish: $why"
  New-Item -ItemType File -Force $stop | Out-Null
  Start-Sleep -Seconds 2
  Get-Process iwr-w32-game, win_hotkeys_probe -ErrorAction SilentlyContinue | Stop-Process -Force
  "$why" | Set-Content "$Run\done.txt"
  exit 0
}
function Fatal($m) { "FAIL fatal: $m" | Add-Content $checks; Finish "fatal: $m" }
function Probe {
  $out = & $probeExe @args 2>> "$Run\probe.err"
  $script:probeExit = $LASTEXITCODE
  if (-not $out) { return $null }
  try { return ($out | Out-String | ConvertFrom-Json) } catch { return $null }
}
function Inject($steps) {
  $r = Probe input $steps
  if ($script:probeExit -ne 0) { Info "input refused or failed" }
  return $r
}
function Spawn($exe, $argString, [bool]$noWindow = $false) {
  $psi = New-Object System.Diagnostics.ProcessStartInfo $exe, $argString
  $psi.UseShellExecute = $false
  $psi.CreateNoWindow = $noWindow
  [System.Diagnostics.Process]::Start($psi)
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
# Game key events (WM_KEYDOWN) with this virtual key since line $from.
function GameKeys($vk, $from) { @(Events $gameLog $from | Where-Object { $_.event -eq 'key' -and $_.vk -eq $vk }).Count }
function HkEvents($name) { @(Events $hk | Where-Object { $_.event -eq $name }) }
function Activations($want) { @(Events $hk | Where-Object { $_.event -eq 'activated' -and $_.id -eq $want }) }

$idle = Probe idle
Log "session $((Get-Process -Id $PID).SessionId), idle $($idle.idle_ms) ms"
if ($idle.idle_ms -lt 60000) { Fatal "someone used this desktop $([int]($idle.idle_ms / 1000)) s ago; not starting" }
$os = Get-CimInstance Win32_OperatingSystem
Info "Windows: $($os.Caption) $($os.Version) build $($os.BuildNumber)"
$mons = Probe monitors
$prim = $mons.monitors | Where-Object { $_.primary } | Select-Object -First 1
$wx = $prim.work[0] + 200; $wy = $prim.work[1] + 200

# 1. The test game: a small window. A control press first, with nothing bound.
$gameLog = "$Run\game-GAME.jsonl"
$null = Spawn "$bin\iwr-w32-game.exe" "--log `"$gameLog`" --title GAME --rect $wx,$wy,640,360"
if (-not (WaitFor 30 'game window' { Select-String -Quiet -SimpleMatch 'window_created' $gameLog })) { Fatal 'the game did not start' }
Start-Sleep -Seconds 1
$cx = $wx + 320; $cy = $wy + 180
if ((Probe fg).fg.title -ne 'GAME') { $null = Inject "move $cx $cy; sleep 300; click; sleep 500" }
Check 'the test game is the foreground window' { (Probe fg).fg.title -eq 'GAME' }
if ((Probe fg).fg.title -ne 'GAME') { Fatal 'the game cannot take the foreground; nothing was typed' }

$n0 = (Lines $gameLog).Count
$null = Inject "key ctrl+shift+f13; sleep 400"
Check 'control, nothing registered: the game receives Ctrl+Shift+F13 (WM_KEYDOWN F13)' { (GameKeys 124 ($n0 + 1)) -ge 1 }

# 2. The provider and the tray, in their own process.
$p = Spawn "$bin\win_hotkeys_probe.exe" "`"$hk`" `"$stop`" --max-secs 240" $true
if (-not (WaitFor 60 'the probe is ready' { Select-String -Quiet -SimpleMatch '"event":"ready"' $hk })) { Fatal 'the probe did not become ready' }
$reg = (HkEvents 'registered')[0]
Info "provider: $($reg.provider); bound: $($reg.bound); held: $($reg.held -join '; ')"
Check 'the provider is RegisterHotKey and all three combinations are bound' { $reg.provider -eq 'windows-registerhotkey' -and $reg.held.Count -eq 0 -and $reg.bound -notmatch '""' }
$taken = (HkEvents 'taken')[0]
Info "a second registration of the same combination: $($taken.result); held: $($taken.held -join '; ')"
Check 'a combination that is taken comes back keyless with a plain sentence' { $taken.held.Count -eq 1 -and $taken.held[0] -match 'held by another program' -and $taken.result -match '""' }
Check 'the game is still the foreground window' { (Probe fg).fg.title -eq 'GAME' }

# 3. Injected key combinations, the game in the foreground.
$n1 = (Lines $gameLog).Count
$null = Inject "key ctrl+shift+f13; sleep 500"
Check 'Ctrl+Shift+F13 fires Activated(toggle-arrange) while the game has focus' { @(Activations 'toggle-arrange').Count -eq 1 }
Check 'and the game does not receive the bound combination (no F13 WM_KEYDOWN)' { (GameKeys 124 ($n1 + 1)) -eq 0 }
Info "keys the game did get during that press (Ctrl 17, Shift 16, F13 124): $((Events $gameLog ($n1 + 1) | Where-Object { $_.event -eq 'key' } | ForEach-Object { $_.vk }) -join ',')"

$n2 = (Lines $gameLog).Count
$null = Inject "key f14; sleep 400"
Check 'an unbound key (F14) reaches the game and fires nothing' { (GameKeys 125 ($n2 + 1)) -ge 1 -and @(HkEvents 'activated').Count -eq 1 }

$null = Inject "key ctrl+shift+f15 500; sleep 500"
$hold = @(HkEvents 'activated' | Where-Object { $_.id -like 'hold-peek*' })
Info "hold-peek events: $(($hold | ForEach-Object { "$($_.id)@$([math]::Round($_.t_ns / 1e6))ms" }) -join ' ')"
Check 'a held Ctrl+Shift+F15 fires hold-peek, then hold-peek:released when it is let go (about 500 ms later)' {
  $hold.Count -eq 2 -and $hold[0].id -eq 'hold-peek' -and $hold[1].id -eq 'hold-peek:released' -and
  (($hold[1].t_ns - $hold[0].t_ns) / 1e6) -ge 400 -and (($hold[1].t_ns - $hold[0].t_ns) / 1e6) -le 1500 }

$n3 = (Lines $gameLog).Count
$null = Inject "key ctrl+alt+shift+f16; sleep 500"
Check 'Ctrl+Alt+Shift+F16 fires Activated(snapshot) and the game gets no F16' { @(Activations 'snapshot').Count -eq 1 -and (GameKeys 127 ($n3 + 1)) -eq 0 }
Check 'the game is still the foreground window after all of it' { (Probe fg).fg.title -eq 'GAME' }

# 4. The tray's own checks (the probe posted the shell's click and menu messages).
$added = @(HkEvents 'tray_added')
if ($added.Count -eq 1) {
  Info "tray icon rectangle (Shell_NotifyIconGetRect): $($added[0].icon_rect -join ',')"
  Info "notification-area toolbar buttons before / while: $((HkEvents 'start')[0].tray_buttons_before | ConvertTo-Json -Compress) / $($added[0].tray_buttons | ConvertTo-Json -Compress)"
  Check 'the shell reports a rectangle for the added icon' { $added[0].icon_rect.Count -eq 4 -and $added[0].icon_rect[2] -gt $added[0].icon_rect[0] }
  $r = $added[0].icon_rect
  New-Item -ItemType Directory -Force "$Run\shots" | Out-Null
  $null = Probe capture $r[0] $r[1] ($r[2] - $r[0]) ($r[3] - $r[1]) "$Run\shots\01-icon-present.bmp"
  $acts = @(HkEvents 'tray_action')
  Check 'the tray delivered Activate, Arrange, Settings, Pause (on), Pause (off) and Quit for the click and menu messages' { $acts.Count -eq 6 -and @($acts | Where-Object { -not $_.ok }).Count -eq 0 }
} else { Info "tray: $((HkEvents 'tray_error') | ForEach-Object { $_.error })"; Check 'the tray icon was added' { $false } }

# 5. Shut the probe down: the icon goes, the keys are free again.
New-Item -ItemType File -Force $stop | Out-Null
if (-not (WaitFor 30 'the probe finishes' { Select-String -Quiet -SimpleMatch '"event":"done"' $hk })) { Info 'the probe did not finish' }
$rem = @(HkEvents 'tray_removed')
if ($rem.Count -eq 1) {
  Info "Shell_NotifyIconGetRect for the icon's window and id, before the drop: $($rem[0].shell_before | ConvertTo-Json -Compress); after: $($rem[0].shell_after | ConvertTo-Json -Compress)"
  Check 'the shell answers for the icon while it is up (S_OK) and fails once the icon is dropped' { $rem[0].shell_before.hr -eq 0 -and $rem[0].shell_after.hr -ne 0 }
  if ($added.Count -eq 1) { $r = $added[0].icon_rect; $null = Probe capture $r[0] $r[1] ($r[2] - $r[0]) ($r[3] - $r[1]) "$Run\shots\02-icon-removed.bmp" }
}
$after = (HkEvents 'after_drop')[0]
Check 'after the provider is dropped the three combinations can be bound again (nothing was left registered)' { $after.held.Count -eq 0 -and $after.bound -notmatch '""' }
Check 'no hotkey process is left running' { Start-Sleep -Seconds 1; -not (Get-Process win_hotkeys_probe -ErrorAction SilentlyContinue) }
$n4 = (Lines $gameLog).Count
$null = Inject "key ctrl+shift+f13; sleep 400"
Check 'after the probe exited, the game receives Ctrl+Shift+F13 again' { (GameKeys 124 ($n4 + 1)) -ge 1 }
Finish 'done'
