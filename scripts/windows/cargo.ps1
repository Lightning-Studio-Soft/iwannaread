# Native Windows (MSVC) cargo runs, on the Windows PC (agent-notes/machines.md
# "Windows test machine"). scripts/windows/sync.sh copies the tree to ~/iwannaread-test
# and runs this there over SSH:
#
#   powershell -File cargo.ps1 build                 every workspace target
#   powershell -File cargo.ps1 -step test -rest "ARGS"   cargo test --no-fail-fast ARGS
#   powershell -File cargo.ps1 -step run -rest "ARGS"    cargo ARGS
#
# Output goes to .cache\win-<step>.log (UTF-8) in the tree, ending "exit N".
# The rustup proxies in .cargo\bin are symlinks, which an SSH session may not
# traverse ("untrusted mount point", os error 448), so the toolchain's own
# binaries are called directly. ONNX Runtime comes from Microsoft's NuGet
# package, version 1.27.1 as in the dev shell, unpacked under .cache\ort.
# The cargo arguments come as one string: PowerShell would read `-p` as one of
# its own (ambiguous) parameters and drop `--`.
param([string]$step = 'build', [string]$rest = '')
$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
Set-Location $repo
$tc = if ($env:IWR_TC) { $env:IWR_TC } else { '1.99' }
$tcdir = "$HOME\.rustup\toolchains\$tc-x86_64-pc-windows-msvc\bin"
if (-not (Test-Path "$tcdir\cargo.exe")) { "no Rust $tc toolchain: rustup toolchain install $tc --profile minimal"; exit 1 }
$ortdir = "$repo\.cache\ort"
$ort = "$ortdir\pkg\runtimes\win-x64\native"
if (-not (Test-Path "$ort\onnxruntime.lib")) {
  New-Item -ItemType Directory -Force $ortdir | Out-Null
  $pkg = "$ortdir\microsoft.ml.onnxruntime.1.27.1.nupkg"
  curl.exe -sSL -o $pkg https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.27.1/microsoft.ml.onnxruntime.1.27.1.nupkg
  $sha = (Get-FileHash $pkg -Algorithm SHA256).Hash
  if ($sha -ne '9359E46EBA4482DED00E678C98F22B68F51BB411D7934F5516D64050EDFA3383') { "ONNX Runtime package sha256 mismatch: $sha"; exit 1 }
  New-Item -ItemType Directory -Force "$ortdir\pkg" | Out-Null
  tar -xf $pkg -C "$ortdir\pkg"
}
$env:ORT_LIB_LOCATION = $ort
$env:ORT_PREFER_DYNAMIC_LINK = '1'
$env:PATH = "$tcdir;$ort;$env:PATH"
$env:RUSTC = "$tcdir\rustc.exe"
$env:RUSTDOC = "$tcdir\rustdoc.exe"
$env:CARGO_TERM_COLOR = 'never'
# The PC is a desktop someone uses (other apps open, memory tight): at
# most 8 build jobs and 4 test threads (lanes machine-rules, "The PC").
$env:CARGO_BUILD_JOBS = '8'
$env:RUST_TEST_THREADS = '4'
New-Item -ItemType Directory -Force "$repo\.cache" | Out-Null
$log = "$repo\.cache\win-$step.log"
$cargoArgs = switch ($step) {
  'build' { "build --workspace --all-targets --keep-going" }
  'test'  { "test --no-fail-fast $rest" }
  default { "$rest" }
}
cmd /c "`"$tcdir\cargo.exe`" $cargoArgs > `"$log`" 2>&1"
$rc = $LASTEXITCODE
"exit $rc" | Add-Content $log
"exit $rc"
