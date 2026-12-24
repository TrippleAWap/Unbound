# Makes the .msi of a release from its unpacked folder (the one that goes into the zip):
#   tools/installer/build.ps1 -Release <folder> -Version 0.0.3 -Out unbound-0.0.3-windows-x64.msi
# Gets WiX 5 (MS-RL) into target/ the first time. Later versions ask for a fee.
param(
    [Parameter(Mandatory)] [string] $Release,
    [Parameter(Mandatory)] [string] $Version,
    [Parameter(Mandatory)] [string] $Out
)
$ErrorActionPreference = 'Stop'
$repo = Resolve-Path (Join-Path $PSScriptRoot '..\..')
$Release = Resolve-Path $Release
if (-not (Test-Path (Join-Path $Release 'THIRD-PARTY.txt'))) {
    throw "$Release is not a release: without THIRD-PARTY.txt Unbound won't update itself"
}
$wix = Join-Path $repo 'target\wix\wix.exe'
if (-not (Test-Path $wix)) {
    dotnet tool install --tool-path (Split-Path $wix) wix --version 5.0.2
    if ($LASTEXITCODE -ne 0) { throw 'installing WiX failed' }
}
& $wix build (Join-Path $PSScriptRoot 'unbound.wxs') -arch x64 -pdbtype none -o $Out `
    -d "Version=$Version" -d "Release=$Release" -d "Icon=$(Join-Path $repo 'apps\editor\assets\unbound.ico')"
if ($LASTEXITCODE -ne 0) { throw 'building the installer failed' }
