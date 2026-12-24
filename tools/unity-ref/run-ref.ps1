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
    [int] $TimeoutSec = 1800,
    [int] $MemoryCapMB = 8192,                    # job-object cap on Unity and its children
    [string] $Shader = '',                        # optional REF_SHADER, e.g. 'Ref/Unlit'
    [string] $Name = 'ref-cube',                  # output file prefix (REF_NAME)
    [string] $Keywords = '',                      # optional REF_KEYWORDS enabled on the material
    [string] $Shaders = '',                       # REF_SHADERS for -Method RefCube.BuildAll
    [string] $Package = '',                       # REF_PACKAGE: .unitypackage to import (RefAvatar)
    [string] $Prefab = '',                        # REF_PREFAB: prefab path in the package (RefAvatar)
    [string] $Clips = '',                         # REF_CLIPS: ';'-separated clip paths (RefAvatar)
    [string] $Textures = '',                      # REF_TEXTURES: ';'-separated texture paths to dump as imported (RefAvatar)
    [string] $Tools = '',                         # ';'-separated unpacked packages to add, e.g. NDMF (RefTools)
    [switch] $Skin,                               # REF_SKIN: dump skinned vertex buffers and bone matrices (RefAvatar)
    [switch] $RawTextures,                        # REF_RAW_TEXTURES: dump imported texel data (RefAvatar)
    [string] $Hide = '',                          # REF_HIDE: ';'-separated renderer names to disable (RefAvatar)
    [string] $Only = '',                          # REF_ONLY: ';'-separated renderer names, the only ones drawn (RefAvatar)
    [switch] $NoHdr,                              # REF_NO_HDR: camera.allowHDR = false (RefAvatar)
    [switch] $Sweep,                              # REF_SWEEP: muscle-pair grids instead of random poses (RefAvatar.Humanoid)
    [switch] $Graphics                            # keep a GPU device (screenshots); default -nographics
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
foreach ($tool in $Tools -split ';' | Where-Object { $_ }) {
    $deps[(Get-Content -Raw (Join-Path $tool 'package.json') | ConvertFrom-Json).name] = & $uri $tool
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
$env:REF_SHADER = $Shader
$env:REF_NAME = $Name
$env:REF_KEYWORDS = $Keywords
$env:REF_SHADERS = $Shaders
$env:REF_PACKAGE = $Package
$env:REF_PREFAB = $Prefab
$env:REF_CLIPS = $Clips
$env:REF_TEXTURES = $Textures
$env:REF_HIDE = $Hide
$env:REF_ONLY = $Only
$env:REF_NO_HDR = if ($NoHdr) { '1' } else { '' }
$env:REF_SWEEP = if ($Sweep) { '1' } else { '' }
$env:REF_SKIN = if ($Skin) { '1' } else { '' }
$env:REF_RAW_TEXTURES = if ($RawTextures) { '1' } else { '' }
$log = Join-Path $Out "$Name-unity.log"

# Job object: caps committed memory of Unity and every child (shader compilers, etc.) and
# kills them all if this script dies.
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class RefJob {
    [StructLayout(LayoutKind.Sequential)] struct BASIC { public long a, b; public uint LimitFlags; public UIntPtr c, d; public uint e; public UIntPtr f; public uint g, h; }
    [StructLayout(LayoutKind.Sequential)] struct IO { public ulong a, b, c, d, e, f; }
    [StructLayout(LayoutKind.Sequential)] struct EXT { public BASIC Basic; public IO Io; public UIntPtr ProcessMemoryLimit, JobMemoryLimit, PeakProcess, PeakJob; }
    [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr CreateJobObject(IntPtr a, string n);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool SetInformationJobObject(IntPtr j, int c, ref EXT i, uint l);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool AssignProcessToJobObject(IntPtr j, IntPtr p);
    public static IntPtr Cap(IntPtr process, long bytes) {
        IntPtr job = CreateJobObject(IntPtr.Zero, null);
        var i = new EXT();
        i.Basic.LimitFlags = 0x200 | 0x2000; // JOB_MEMORY | KILL_ON_JOB_CLOSE
        i.JobMemoryLimit = new UIntPtr((ulong)bytes);
        if (!SetInformationJobObject(job, 9, ref i, (uint)Marshal.SizeOf(typeof(EXT)))) throw new System.ComponentModel.Win32Exception();
        if (!AssignProcessToJobObject(job, process)) throw new System.ComponentModel.Win32Exception();
        return job;
    }
}
'@

# Unpack the .unitypackage into the project (Unity's own package import is asynchronous in
# batchmode and runs after -executeMethod). Each entry is <guid>/{asset, asset.meta, pathname}.
# Skipped when the prefab is already there, so a rerun doesn't reimport everything.
if ($Package -and -not ($Prefab -and (Test-Path -LiteralPath (Join-Path $ProjectDir $Prefab)))) {
    $unpack = Join-Path $ProjectDir 'Temp\refpkg'
    if (Test-Path $unpack) { Remove-Item -Recurse -Force $unpack }
    New-Item -ItemType Directory -Force $unpack | Out-Null
    tar -xzf $Package -C $unpack
    if ($LASTEXITCODE -ne 0) { throw "tar failed on $Package" }
    foreach ($d in Get-ChildItem -Directory $unpack) {
        $pn = Join-Path $d.FullName 'pathname'
        if (-not (Test-Path $pn)) { continue }
        $rel = (Get-Content -LiteralPath $pn -TotalCount 1).Trim()
        # What NDMF generates is in its package; packages here are the user's own folders.
        if ($rel.StartsWith('Packages/')) { $rel = 'Assets/' + $rel }
        if (-not $rel.StartsWith('Assets/') -or $rel.Contains('..')) { continue }
        $dst = Join-Path $ProjectDir $rel
        $asset = Join-Path $d.FullName 'asset'
        if (Test-Path -LiteralPath $asset) {
            New-Item -ItemType Directory -Force (Split-Path $dst) | Out-Null
            Copy-Item -LiteralPath $asset $dst -Force
        } else {
            New-Item -ItemType Directory -Force $dst | Out-Null
        }
        $meta = Join-Path $d.FullName 'asset.meta'
        if (Test-Path -LiteralPath $meta) { Copy-Item -LiteralPath $meta "$dst.meta" -Force }
    }
    Remove-Item -Recurse -Force $unpack
}

$unityArgs = @('-batchmode', '-quit', '-buildTarget', 'Win64',
    '-projectPath', "`"$ProjectDir`"", '-executeMethod', $Method, '-logFile', "`"$log`"")
if (-not $Graphics) { $unityArgs = @('-nographics') + $unityArgs }

$p = Start-Process -FilePath $Unity -PassThru -ArgumentList $unityArgs
$job = [RefJob]::Cap($p.Handle, [long]$MemoryCapMB * 1MB)
$p.PriorityClass = 'BelowNormal'
if (-not $p.WaitForExit($TimeoutSec * 1000)) {
    $p.Kill()
    throw "Unity timed out after $TimeoutSec s; see $log"
}
"Unity exit code $($p.ExitCode); log: $log"
exit $p.ExitCode
