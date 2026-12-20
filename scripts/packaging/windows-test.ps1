# The Windows packages on a real Windows, for a throwaway machine (GitHub's windows-2025 runner,
# .github/workflows/windows-package.yml). It installs, starts and removes iwannaread for the
# current user and edits that user's PATH and registry, so it refuses to run anywhere else.
#
#   pwsh scripts/packaging/windows-test.ps1 -Setup NEW.exe -Old OLD.exe -Zip PORTABLE.zip -Out DIR
#
# OLD.exe is the same package under a lower version with one file more, old-only.txt. DIR gets the
# state before, after each step and at the end (files, registry, PATH), and the programs' output.
param(
  [Parameter(Mandatory)][string]$Setup,
  [Parameter(Mandatory)][string]$Old,
  [Parameter(Mandatory)][string]$Zip,
  [Parameter(Mandatory)][string]$Out
)
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
  'windows-test.ps1 installs programs and edits the registry: it only runs on a GitHub-hosted runner'
  exit 2
}
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Out | Out-Null
$Setup, $Old, $Zip, $Out = $Setup, $Old, $Zip, $Out | ForEach-Object { (Resolve-Path $_).Path }
$version = (Split-Path -Leaf $Setup) -replace '^iwannaread-(.*)-x86_64-setup\.exe$', '$1'

$script:checks = 0
$script:failed = @()
# A script block sees the variables of the function that runs it, so the names here must not be
# ones a check reads (a parameter called $text hid the program output the checks compare).
function Check([string]$checkName, [scriptblock]$checkBlock) {
  $script:checks++
  $checkOk = $false
  try { $checkOk = [bool](& $checkBlock) } catch { "     $_" }
  if ($checkOk) { "ok   $checkName" } else { "FAIL $checkName"; $script:failed += $checkName }
}
# Runs a program to its end (a GUI one too) and gives its exit code. Fails after 3 minutes.
function Run([string]$exe, [string]$arguments) {
  $p = if ($arguments) { Start-Process $exe $arguments -PassThru } else { Start-Process $exe -PassThru }
  $null = $p.Handle   # keeps the exit code readable
  if (-not $p.WaitForExit(180000)) { $p.Kill(); throw "$exe $arguments did not end within 3 minutes" }
  $p.ExitCode
}
function Until([int]$seconds, [scriptblock]$what) {
  $end = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $end) { if (& $what) { return $true }; Start-Sleep -Milliseconds 200 }
  $false
}

$app = "$env:LOCALAPPDATA\Programs\iwannaread"
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\com.lightningstudiosoft.iwannaread'
$menu = "$([Environment]::GetFolderPath('Programs'))\iwannaread.lnk"
$desk = "$([Environment]::GetFolderPath('Desktop'))\iwannaread.lnk"
$settings = "$env:APPDATA\iwannaread"
$data = "$env:LOCALAPPDATA\iwannaread"
function UserPath { (Get-Item HKCU:\Environment).GetValue('Path', $null, 'DoNotExpandEnvironmentNames') }
function UserPathKind { if ($null -eq (UserPath)) { 'none' } else { "$((Get-Item HKCU:\Environment).GetValueKind('Path'))" } }
function Uninstalls { Get-ChildItem HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall -ErrorAction SilentlyContinue | ForEach-Object PSChildName | Sort-Object }
function Files([string]$dir) { if (Test-Path $dir) { Get-ChildItem -Recurse -File $dir | ForEach-Object { "$($_.Length) $($_.FullName.Substring($dir.Length + 1))" } } }
function Save([string]$name) {
  $values = if (Test-Path $key) { (Get-ItemProperty $key | Select-Object * -ExcludeProperty PS* | Format-List | Out-String).Trim() } else { 'none' }
  @('## files', (Files $app), '## registry', $values, '## user PATH', "$(UserPathKind): $(UserPath)",
    '## shortcuts', "menu $(Test-Path $menu), desktop $(Test-Path $desk)", '## uninstall entries of this user', (Uninstalls)) |
    Out-File -Encoding utf8 "$Out\$name.txt"
}
# The uninstaller copies itself to TEMP and the first process ends at once: wait for its work.
function Uninstall([string]$dir, [string]$arguments) {
  Run "$dir\uninstall.exe" $arguments | Out-Null
  Until 60 { -not (Test-Path "$dir\uninstall.exe") -and -not (Test-Path $key) }
}

# A PATH with a variable in it and longer than 1,024 characters, as many real ones are.
$long = '%USERPROFILE%\bin;' + ((1000..1100 | ForEach-Object { "C:\folder\$_" }) -join ';')
Set-ItemProperty HKCU:\Environment Path $long -Type ExpandString
$entriesBefore = Uninstalls
Save '0-before'
Check 'nothing of iwannaread is here before' { -not (Test-Path $app) -and -not (Test-Path $key) -and -not (Test-Path $menu) }

'--- the older version, with both choices'
Check 'it installs silently, exit 0' { (Run $Old '/S /DESKTOP=1 /ADDPATH=1') -eq 0 }
Save '1-old-installed'
Check 'its extra file is there' { Test-Path "$app\old-only.txt" }
Check 'the desktop shortcut is there' { Test-Path $desk }
Check 'the folder is at the end of the PATH and nothing is cut' { (UserPath) -ceq "$long;$app" }
Check 'the PATH still expands variables' { (UserPathKind) -eq 'ExpandString' }

'--- the app runs during the upgrade'
$overlay = Start-Process "$app\iwannaread.exe" 'overlay --text upgrade' -PassThru -RedirectStandardError "$Out\overlay.log"
$null = $overlay.Handle
$answers = Until 30 { $overlay.HasExited -or (& { & "$app\iwannaread.com" ctl status *> "$Out\overlay-status.txt"; $LASTEXITCODE -eq 0 }) }
"overlay: answers=$($answers -and -not $overlay.HasExited), exited=$($overlay.HasExited)"
Check 'the app is running' { -not $overlay.HasExited }
Check 'the new version installs over it silently, exit 0' { (Run $Setup '/S') -eq 0 }
Check 'the running app was closed' { $overlay.HasExited }
"the app's exit code: $($overlay.ExitCode) (0: it quit when asked; 1: it was ended)"
Save '2-upgraded'
Check "the old version's extra file is gone" { -not (Test-Path "$app\old-only.txt") }
Check 'both choices were kept' { (Test-Path $desk) -and (UserPath) -ceq "$long;$app" }

'--- what is installed'
$p = Get-ItemProperty $key
Check "Apps & features: iwannaread $version by Lightning Studio LLC" { $p.DisplayName -ceq 'iwannaread' -and $p.DisplayVersion -ceq $version -and $p.Publisher -ceq 'Lightning Studio LLC' }
Check 'its folder, icon and uninstall commands exist' { $p.InstallLocation -eq $app -and (Test-Path $p.DisplayIcon) -and $p.UninstallString -eq "`"$app\uninstall.exe`"" -and $p.QuietUninstallString -eq "`"$app\uninstall.exe`" /S" }
Check 'its size is within 10% of the files' { $kb = (Get-ChildItem -Recurse -File $app | Measure-Object Length -Sum).Sum / 1KB; [math]::Abs($p.EstimatedSize - $kb) -lt $kb / 10 }
Check 'nothing was written for all users' { -not (Test-Path 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\com.lightningstudiosoft.iwannaread') }
$shell = New-Object -ComObject WScript.Shell
Check 'the Start menu entry starts iwannaread-start.exe' { $shell.CreateShortcut($menu).TargetPath -eq "$app\iwannaread-start.exe" }
foreach ($f in 'iwannaread.exe', 'iwannaread.com', 'iwannaread-start.exe') {
  $v = (Get-Item "$app\$f").VersionInfo
  Check "${f}: version $version, publisher and product are in the file" { $v.ProductVersion -ceq $version -and $v.CompanyName -ceq 'Lightning Studio LLC' -and $v.ProductName -ceq 'iwannaread' -and $v.OriginalFilename -ceq $f }
}
$v = (Get-Item $Setup).VersionInfo
Check 'the setup program names its version and publisher' { $v.ProductVersion.Trim() -ceq $version -and $v.CompanyName.Trim() -ceq 'Lightning Studio LLC' }
Add-Type -AssemblyName System.Drawing
Check 'the exe carries the blue icon' {
  $b = [Drawing.Icon]::ExtractAssociatedIcon("$app\iwannaread.exe").ToBitmap()
  $b.Save("$Out\icon.png")
  $c = $b.GetPixel(4, 16)
  $c.B -gt 180 -and $c.R -lt 90
}
Check 'no Microsoft runtime DLL is in the package' { -not (Get-ChildItem -Recurse $app -Include 'vcruntime*', 'msvcp*', 'ucrtbase*') }
# The programs must not need Microsoft's runtime themselves (windows.sh build): PE import names are plain text.
foreach ($f in 'iwannaread.exe', 'iwannaread.com', 'iwannaread-start.exe', 'uninstall.exe') {
  Check "$f does not import the Visual C++ runtime" { [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes("$app\$f")) -notmatch '(?i)(vcruntime140|msvcp140)[_0-9]*\.dll' }
}

'--- the commands, found through the new PATH'
$env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User')
Check 'typed as iwannaread, it is iwannaread.com of the installed folder' { (Get-Command iwannaread).Source -eq "$app\iwannaread.com" }
$text = iwannaread --version; $code = $LASTEXITCODE; $text | Out-File "$Out\version.txt"
Check "iwannaread --version prints $version, exit 0" { $code -eq 0 -and "$text" -match [regex]::Escape($version) }
$text = iwannaread probe; $code = $LASTEXITCODE; $text | Out-File "$Out\probe.txt"
Check 'iwannaread probe prints the Win32 backend, exit 0' { $code -eq 0 -and ($text | Out-String | ConvertFrom-Json).implemented }
$null = iwannaread --credits; Check 'iwannaread --credits, exit 0' { $LASTEXITCODE -eq 0 }

'--- uninstall, keeping the settings'
New-Item -ItemType Directory -Force $settings, "$data\models" | Out-Null
'x' | Out-File "$settings\config.toml"; 'x' | Out-File "$data\models\m.onnx"; 'mine' | Out-File "$app\mine.txt"
Check 'the quiet uninstall finishes' { Uninstall $app '/S' }
Save '3-uninstalled'
Check "only the user's own file is left in the folder" { @(Files $app).Count -eq 1 -and (Test-Path "$app\mine.txt") }
Check 'the shortcuts are gone' { -not (Test-Path $menu) -and -not (Test-Path $desk) }
Check 'the PATH is exactly what it was, and still expands' { (UserPath) -ceq $long -and (UserPathKind) -eq 'ExpandString' }
Check "the user's uninstall entries are what they were" { "$(Uninstalls)" -ceq "$entriesBefore" }
Check 'settings and models are kept' { (Test-Path "$settings\config.toml") -and (Test-Path "$data\models\m.onnx") }
Remove-Item -Recurse $app

'--- install again, then uninstall with everything'
cmdkey /generic:openrouter.iwannaread /user:openrouter /pass:not-a-key | Out-Null
cmdkey /generic:other.example /user:someone /pass:not-a-key | Out-Null
Check 'it installs on a clean folder, exit 0' { (Run $Setup '/S') -eq 0 }
Check 'no desktop shortcut and no PATH entry unless asked' { -not (Test-Path $desk) -and (UserPath) -ceq $long }
Check 'uninstall with /REMOVEDATA finishes' { Uninstall $app '/S /REMOVEDATA' }
Check 'the folder, the settings and the models are gone' { Until 20 { -not (Test-Path $app) -and -not (Test-Path $settings) -and -not (Test-Path $data) } }
$keys = cmdkey /list | Out-String
Check "the saved key is gone, another program's is not" { $keys -notmatch 'openrouter\.iwannaread' -and $keys -match 'other\.example' }
cmdkey /delete:other.example | Out-Null
Save '4-removed'

'--- the portable folder'
$portable = "$env:RUNNER_TEMP\portable folder"
Expand-Archive $Zip $portable
$dir = (Get-ChildItem $portable).FullName
Check 'the zip has one folder at its top, with the programs' { @($dir).Count -eq 1 -and (Test-Path "$dir\iwannaread-start.exe") }
$text = & "$dir\iwannaread.com" --version
Check 'it runs from there, exit 0' { $LASTEXITCODE -eq 0 -and "$text" -match [regex]::Escape($version) }
Check 'it left nothing in the registry' { -not (Test-Path $key) }

"$($script:checks - $script:failed.Count) of $($script:checks) checks passed"
if ($script:failed) { $script:failed | ForEach-Object { "::error::$_" }; exit 1 }
