# Signs Windows programs as "Lightning Studio LLC" with Microsoft's Artifact Signing, on a Windows
# PC, and checks every signature. scripts/windows/sign.sh copies the files there and runs this over
# SSH (docs/phase3/windows-package.md "Signing"):
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File sign.ps1 -Metadata FILE -Folder DIR
#   powershell -NoProfile -ExecutionPolicy Bypass -File sign.ps1 -Metadata FILE -Check
#   powershell -NoProfile -ExecutionPolicy Bypass -File sign.ps1 -Renew DONE_FILE
#
#   -Folder  signs every file in DIR, in place. One with a valid signature is left as it is
#            (Microsoft's DLLs); one with a broken signature is refused.
#   -Check   signs a scratch program and throws it away: whether the tools, the sign-in and the
#            account work, before a long build.
#   -Renew   asks Azure for a new token and writes how that went to DONE_FILE. A token lasts about
#            an hour, and Windows renews it only in the desktop session, not over SSH, so sign.sh
#            runs this there.
#
# There is no key or password: Microsoft keeps the key and signs for whoever is signed in with
# `az login` and has the role "Artifact Signing Certificate Profile Signer". FILE says which account
# and profile. A certificate lasts three days; the timestamp keeps the signature good after that.
# Exit codes: 0 done, 1 failed, 3 no token for signing.
param(
  [string]$Metadata,
  [string]$Folder,
  [switch]$Check,
  [string]$Renew
)
$ErrorActionPreference = 'Stop'
$publisher = 'Lightning Studio LLC'
$scope = 'https://codesigning.azure.net/.default'

# A native tool's output as text, its exit code in $LASTEXITCODE (Windows PowerShell turns stderr
# into errors that 'Stop' would end the script on).
function Invoke-Tool([scriptblock]$Command) {
  $ErrorActionPreference = 'Continue'
  & $Command 2>&1 | ForEach-Object { "$_" }
}

function Find-AzureCli {
  $az = "$env:ProgramW6432\Microsoft SDKs\Azure\CLI2\wbin"
  if (-not (Test-Path "$az\az.cmd")) { throw 'no Azure CLI: winget install -e --id Microsoft.AzureCLI' }
  $env:Path = "$az;$env:Path" # SignTool's library starts `az` for its token too
}

# SignTool and Microsoft's client library for it.
function Get-SigningTools {
  $signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
    Where-Object { $_.Directory.Parent.Name -match '^10\.0\.\d+\.\d+$' } |
    Sort-Object { [version]$_.Directory.Parent.Name } -Descending | Select-Object -First 1
  # The library doesn't work with SDK 20348's.
  if (-not $signtool -or ([version]$signtool.Directory.Parent.Name).Build -lt 22621) {
    throw 'no SignTool of Windows SDK 22621 or newer (its "Signing Tools")'
  }
  $library = @(
    "$env:LOCALAPPDATA\Microsoft\MicrosoftArtifactSigningClientTools",
    "$env:ProgramW6432\Microsoft Artifact Signing Client Tools\bin\x64"
  ) | ForEach-Object { Join-Path $_ 'Azure.CodeSigning.Dlib.dll' } | Where-Object { Test-Path $_ } | Select-Object -First 1
  if (-not $library) { throw 'no Azure.CodeSigning.Dlib.dll: winget install -e --id Microsoft.Azure.ArtifactSigningClientTools' }
  if (-not (Test-Path "$env:ProgramW6432\dotnet\shared\Microsoft.NETCore.App\8.*")) { throw 'no x64 .NET 8 runtime' }
  return @{ SignTool = $signtool.FullName; Library = $library }
}

function Set-Signatures([string[]]$Files) {
  $tools = Get-SigningTools
  $unsigned = @()
  foreach ($file in $Files) {
    $signature = Get-AuthenticodeSignature -LiteralPath $file
    if ($signature.Status -eq 'NotSigned') { $unsigned += $file }
    elseif ($signature.Status -eq 'Valid') {
      "as it is: $(Split-Path $file -Leaf) ($($signature.SignerCertificate.GetNameInfo('SimpleName', $false)))"
    } else { throw "$(Split-Path $file -Leaf) has a signature Windows does not accept: $($signature.Status)" }
  }

  # Microsoft's service or its clock can miss a request: three tries.
  $left = $unsigned
  for ($try = 1; $left -and $try -le 3; $try++) {
    if ($try -gt 1) { Start-Sleep -Seconds 10 }
    $said = Invoke-Tool {
      & $tools.SignTool sign /fd SHA256 /tr http://timestamp.acs.microsoft.com /td SHA256 `
        /d 'iwannaread' /du https://github.com/Lightning-Studio-Soft/iwannaread `
        /dlib $tools.Library /dmdf $Metadata $left
    }
    $code = $LASTEXITCODE
    $left = @($left | Where-Object { (Get-AuthenticodeSignature -LiteralPath $_).Status -eq 'NotSigned' })
    if ($code -ne 0 -and $left) {
      "try $($try): SignTool ended with $code"
      $said | Where-Object { $_ -match 'Error|Status:|0x[0-9a-fA-F]{8}' } | Select-Object -First 8 | ForEach-Object { "  $_" }
    }
  }
  if ($left) { throw "not signed: $(($left | Split-Path -Leaf) -join ', '). A 403 is the wrong Azure account or a missing role." }

  foreach ($file in $unsigned) {
    $name = Split-Path $file -Leaf
    $signature = Get-AuthenticodeSignature -LiteralPath $file
    if ($signature.Status -ne 'Valid') { throw "Windows does not accept the signature of $($name): $($signature.Status)" }
    $signer = $signature.SignerCertificate.GetNameInfo('SimpleName', $false)
    if ($signer -cne $publisher) { throw "$name is signed by $signer, not by $publisher" }
    if (-not $signature.TimeStamperCertificate) { throw "$name has no timestamp: its signature would end in three days" }
    $null = Invoke-Tool { & $tools.SignTool verify /pa /all $file }
    if ($LASTEXITCODE -ne 0) { throw "signtool verify refuses $name" }
    "signed: $name ($signer)"
  }
}

$scratch = $null
try {
  Find-AzureCli
  $null = Invoke-Tool { az account get-access-token --scope $scope --output none --only-show-errors }
  $token = $LASTEXITCODE
  if ($Renew) {
    "token: exit $token" | Set-Content -Encoding ASCII $Renew
    exit $token
  }
  if ($token -ne 0) { 'signing: no token from Azure'; exit 3 }
  if (-not $Metadata -or -not (Test-Path -LiteralPath $Metadata)) { throw 'no -Metadata file' }
  if ($Check) {
    $scratch = Join-Path $env:TEMP "iwannaread-sign-check-$([guid]::NewGuid().ToString('N')).dll"
    Add-Type -TypeDefinition 'public static class IwannareadSigningCheck {}' -OutputAssembly $scratch
    $files = @($scratch)
  } elseif ($Folder) {
    $files = @(Get-ChildItem -File -LiteralPath $Folder | ForEach-Object FullName)
  } else { throw 'which files? -Folder, or -Check' }
  if (-not $files) { throw "no files in $Folder" }
  Set-Signatures $files
  exit 0
} catch {
  "signing: $($_.Exception.Message)"
  if ($Renew) { "failed: $($_.Exception.Message)" | Set-Content -Encoding ASCII $Renew }
  exit 1
} finally {
  if ($scratch) { Remove-Item -Force $scratch -ErrorAction SilentlyContinue }
}
