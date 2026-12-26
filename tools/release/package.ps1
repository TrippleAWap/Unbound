# Puts a release together from what is built: the folder, its zip (what the editor's updater
# installs) and the .msi.
#   tools/release/package.ps1 -Version 0.0.5 -Vkd3d target/vkd3d -Out target/dist
# Expects target/release/unbound.exe, unbound-mcp.exe and target/release/tools-host (dotnet publish).
param(
    [Parameter(Mandatory)] [string] $Version,
    [Parameter(Mandatory)] [string] $Vkd3d,
    [Parameter(Mandatory)] [string] $Out
)
$ErrorActionPreference = 'Stop'
$repo = Resolve-Path (Join-Path $PSScriptRoot '..\..')
$built = Join-Path $repo 'target\release'
$name = "unbound-$Version-windows-x64"
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = Resolve-Path $Out
$folder = Join-Path $Out $name
if (Test-Path $folder) { Remove-Item -Recurse -Force $folder }
New-Item -ItemType Directory $folder | Out-Null

Copy-Item (Join-Path $built 'unbound.exe'), (Join-Path $built 'unbound-mcp.exe') $folder
Copy-Item (Join-Path $repo 'README.md'), (Join-Path $repo 'CHANGELOG.md') $folder
Copy-Item (Join-Path $Vkd3d 'vkd3d-shader.dll'), (Join-Path $Vkd3d 'vkd3d-*.txt') $folder
$tools = Join-Path $folder 'tools-host'
New-Item -ItemType Directory $tools | Out-Null
# -Exclude only filters what a wildcard path matches.
Get-ChildItem -File (Join-Path $built 'tools-host\*') -Exclude '*.pdb' | Copy-Item -Destination $tools
if (-not (Test-Path (Join-Path $tools 'unbound-tools.exe'))) { throw "the worker isn't in $built\tools-host" }

python -I (Join-Path $PSScriptRoot 'third_party.py') (Join-Path $folder 'THIRD-PARTY.txt')
if ($LASTEXITCODE -ne 0) { throw 'listing the third-party licences failed' }

$zip = Join-Path $Out "$name.zip"
if (Test-Path $zip) { Remove-Item $zip }
# Windows' tar, which the updater unpacks with too.
& "$env:SystemRoot\System32\tar.exe" -a -cf $zip -C $Out $name
if ($LASTEXITCODE -ne 0) { throw 'zipping the release failed' }

& (Join-Path $repo 'tools\installer\build.ps1') -Release $folder -Version $Version -Out (Join-Path $Out "$name.msi")
Get-ChildItem $Out -File | Format-Table Name, Length
