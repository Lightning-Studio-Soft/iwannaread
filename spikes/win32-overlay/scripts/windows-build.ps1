# S6 on real Windows: build the three spike programs natively (MSVC) and copy
# them into RUN\bin, so a rebuild never overwrites a running .exe.
#   powershell -File windows-build.ps1 -Run C:\...\s6-run
param([Parameter(Mandatory)][string]$Run, [string]$Toolchain = '1.99')
$ErrorActionPreference = 'Stop'
$spike = Split-Path -Parent $PSScriptRoot
# The rustup proxies in .cargo\bin are symlinks, which an SSH session may not
# traverse (os error 448), so the toolchain's own binaries are used.
$tc = "$HOME\.rustup\toolchains\$Toolchain-x86_64-pc-windows-msvc\bin"
$env:PATH = "$tc;$env:PATH"
$env:RUSTC = "$tc\rustc.exe"
New-Item -ItemType Directory -Force "$Run\bin" | Out-Null
$log = "$Run\build.log"
cmd /c "`"$tc\cargo.exe`" build -j 8 --manifest-path `"$spike\Cargo.toml`" > `"$log`" 2>&1"
if ($LASTEXITCODE -ne 0) { "build failed (see $log)"; exit 1 }
foreach ($b in 'iwr-w32-overlay', 'iwr-w32-game', 'iwr-w32-probe') {
  Copy-Item -Force "$spike\target\debug\$b.exe" "$Run\bin\$b.exe"
}
Get-FileHash "$Run\bin\*.exe" -Algorithm SHA256 | ForEach-Object { "$($_.Hash.ToLower())  $(Split-Path -Leaf $_.Path)" }
