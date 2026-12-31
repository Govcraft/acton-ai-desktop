# Packs the Windows app: an installer, and a .zip that needs no installing.
#
# Usage: packaging/windows/package.ps1 BINARY VERSION NOTICES OUT_DIR
#
#   VERSION  as the tag has it, without the v: 0.1.0 or 0.1.0-rc.1
#   NOTICES  the licenses of the crates in the app, from cargo-about
#
# Needs Inno Setup 6, which GitHub's Windows machines have.
param(
  [Parameter(Mandatory)] [string] $Binary,
  [Parameter(Mandatory)] [string] $Version,
  [Parameter(Mandatory)] [string] $Notices,
  [Parameter(Mandatory)] [string] $Out
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$root = Resolve-Path "$PSScriptRoot/../.."
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Out = Resolve-Path $Out
$name = "acton-ai-desktop-$Version-windows-x86_64"

# Whoever reports a fault goes by what the app says of itself.
$printed = (& (Resolve-Path $Binary) --version | Out-String).Trim()
if ($printed -ne "acton-ai-desktop $Version") { throw "this is not ${Version}: $printed" }

$work = Join-Path ([IO.Path]::GetTempPath()) ([IO.Path]::GetRandomFileName())
$files = "$work/$name"
New-Item -ItemType Directory -Force -Path $files | Out-Null
try {
  Copy-Item $Binary "$files/acton-ai-desktop.exe"
  Copy-Item "$root/README.md" "$files/README.md"
  Copy-Item "$root/LICENSE" "$files/LICENSE.txt"
  Copy-Item "$root/assets/fonts/OFL.txt" "$files/IBM-Plex-OFL.txt"
  Copy-Item $Notices "$files/THIRD-PARTY-LICENSES.txt"

  Compress-Archive -Force -Path $files -DestinationPath "$Out/$name.zip"

  # Windows wants four numbers, so a candidate has those of its release.
  $number = ($Version -replace '-.*$', '') + '.0'
  $iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
  & $iscc /Qp "/DVersion=$Version" "/DNumber=$number" "/DFiles=$files" "/DOut=$Out" "$PSScriptRoot/setup.iss"
} finally {
  Remove-Item -Recurse -Force $work
}
Get-ChildItem $Out
