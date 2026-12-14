# Dev-only: build a reference fixture with real Unity (see README.md for the rules).
# Copies template/ into a throwaway project dir outside the repo, points it at local
# VRChat SDK package folders, runs one batchmode Unity at BelowNormal priority with a timeout.
param(
    [Parameter(Mandatory)] [string] $Unity,       # path to Unity.exe (2022.3.22f1)
    [Parameter(Mandatory)] [string] $SdkBase,     # unpacked com.vrchat.base folder
    [Parameter(Mandatory)] [string] $SdkAvatars,  # unpacked com.vrchat.avatars folder
    [Parameter(Mandatory)] [string] $ProjectDir,  # scratch project dir (created)
    [string] $Out = (Join-Path $PSScriptRoot '..\..\fixtures\large\ref-cube'),
    [string] $Method = 'RefCube.Build',
    [int] $TimeoutSec = 1800
)
$ErrorActionPreference = 'Stop'

if (Get-Process Unity -ErrorAction SilentlyContinue) { throw 'Another Unity instance is running; one at a time.' }

New-Item -ItemType Directory -Force $ProjectDir | Out-Null
Copy-Item -Recurse -Force (Join-Path $PSScriptRoot 'template\*') $ProjectDir
New-Item -ItemType Directory -Force (Join-Path $ProjectDir 'Packages') | Out-Null
$uri = { param($p) 'file:' + ((Resolve-Path $p).Path -replace '\\', '/') }
# Full manifest: without it a new project gets Unity's default template packages
# (2d.sprite 1.0.0 etc.), which fail to compile and cost minutes.
$deps = [ordered]@{
    'com.vrchat.base'    = & $uri $SdkBase
    'com.vrchat.avatars' = & $uri $SdkAvatars
    'com.unity.test-framework' = '1.1.33'  # SDK base has NUnit tests in its editor assembly
}
foreach ($m in 'ai', 'androidjni', 'animation', 'assetbundle', 'audio', 'cloth', 'director', 'imageconversion', 'imgui',
    'jsonserialize', 'particlesystem', 'physics', 'physics2d', 'screencapture', 'terrain', 'terrainphysics',
    'tilemap', 'ui', 'uielements', 'umbra', 'unitywebrequest', 'unitywebrequestassetbundle',
    'unitywebrequestaudio', 'unitywebrequesttexture', 'unitywebrequestwww', 'vehicles', 'video', 'vr', 'wind', 'xr') {
    $deps["com.unity.modules.$m"] = '1.0.0'
}
$json = @{ dependencies = $deps } | ConvertTo-Json
[IO.File]::WriteAllText((Join-Path $ProjectDir 'Packages\manifest.json'), $json)  # no BOM

$Out = [IO.Path]::GetFullPath($Out)
New-Item -ItemType Directory -Force $Out | Out-Null
$env:REF_OUT = $Out
$log = Join-Path $Out 'unity.log'

$p = Start-Process -FilePath $Unity -PassThru -ArgumentList @(
    '-batchmode', '-nographics', '-quit', '-buildTarget', 'Win64',
    '-projectPath', "`"$ProjectDir`"", '-executeMethod', $Method, '-logFile', "`"$log`"")
$p.PriorityClass = 'BelowNormal'
if (-not $p.WaitForExit($TimeoutSec * 1000)) {
    $p.Kill()
    throw "Unity timed out after $TimeoutSec s; see $log"
}
"Unity exit code $($p.ExitCode); log: $log"
exit $p.ExitCode
