# Dev helper: downloads Unity's built-in shader source (MIT, from Unity's CDN) for the target
# Unity version into fixtures/large/, for shader-compiler tests. The product fetches the same
# archive itself; nothing from it is committed.
param(
    [string] $Version = '2022.3.22f1',
    [string] $Changeset = '887be4894c44'
)
$ErrorActionPreference = 'Stop'
$dest = Join-Path $PSScriptRoot "..\fixtures\large\builtin_shaders-$Version"
if (Test-Path (Join-Path $dest 'CGIncludes\UnityCG.cginc')) { "already present: $dest"; return }
$tmp = Join-Path ([IO.Path]::GetTempPath()) "builtin_shaders-$Version"
New-Item -ItemType Directory -Force $tmp | Out-Null
$zip = Join-Path $tmp 'outer.zip'
Invoke-WebRequest -UseBasicParsing -UserAgent 'vrc-avatar-mcp/0.0.1 (dev tooling)' `
    -Uri "https://download.unity3d.com/download_unity/$Changeset/builtin_shaders-$Version.zip" -OutFile $zip
Expand-Archive -Force $zip (Join-Path $tmp 'outer')
New-Item -ItemType Directory -Force $dest | Out-Null
Expand-Archive -Force (Join-Path $tmp 'outer\build\BuiltinShaders\builtin_shaders.zip') $dest
Remove-Item -Recurse -Force $tmp
"wrote $dest"
