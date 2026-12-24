# Unbound

VRChat avatar editing without Unity. Unbound opens avatar packages and models, shows them with
their real shaders, lets you edit them by hand or through an AI assistant (MCP), and builds the
`.vrca` bundle VRChat loads. Written in Rust, for Windows and PC avatars.

## What it does

- **Opens** `.unitypackage` avatars, and makes avatars from VRM, glTF, FBX and PMX models.
- **Previews** them with the shaders they ship with (Poiyomi, lilToon and so on), compiled as in
  a build, with toggles, animations and the expressions menu working.
- **Edits** objects, components, materials, parameters, menus and toggles, with undo. Edits are
  saved beside the package; the package itself never changes.
- **Applies** Modular Avatar and VRCFury components without Unity, in the preview and in builds.
- **Runs your Unity tools** (Avatar Optimizer, NDMF plugins, Poiyomi and lilToon lock-in, or the
  real Modular Avatar and VRCFury) if you add their folders in the settings.
- **Builds** `.vrca` bundles, and can upload them.
- **Optimizes** builds if you turn it on in the settings: meshes that always show together become
  one, and blend shapes, shader features and textures that are never used are left out. It is made
  not to change how the avatar looks. Your project stays as it is.
- **Updates itself** when you say so: it asks GitHub for the newest release at start (you can turn
  that off), and shows what changed before it installs anything.

## What to know first

- **Uploading has not been tried on a live VRChat account**, and no built avatar has been loaded in
  VRChat yet. The upload is tested against a stand-in for VRChat's API only.
- Only PC avatars. Quest and Unity 6 are not supported.
- Unity's *built-in shaders* download for 2022.3.22f1 is needed; Unbound doesn't ship Unity files.
  Choose its folder in the settings.
- The first time an avatar is opened or built its shaders are compiled, which can take minutes, and
  much longer for avatars with many heavy materials. The results are cached.
- Unity tools run as code on your PC with your rights. Add only folders you trust. They need the
  [.NET 10 runtime](https://dotnet.microsoft.com/download).

## Use it

Get the zip from the releases page, unpack it and start `unbound.exe`. To let Claude Code edit avatars:

```powershell
claude mcp add unbound -- C:\path\to\unbound-mcp.exe
```

## Build it

Needs Rust (the version in `rust-toolchain.toml`) and, for the Unity tools, the .NET 10 SDK.

```powershell
cargo run --release -p editor
cargo build --release -p mcp-server
dotnet publish dotnet/Worker -c Release -o target/release/tools-host
```

`CLAUDE.md` has the commands for tests and for faster development builds, and `PLAN.md` the design.

## Layout

| Path | What |
|---|---|
| `apps/editor` | The desktop app (egui + wgpu) |
| `apps/mcp-server` | The MCP server (stdio) |
| `crates/avatar` | Editing: undoable edits, the saved recipe, build and upload |
| `crates/import` | Reads packages and models |
| `crates/shaderlab` | ShaderLab parser |
| `crates/shader-compiler` | HLSL to DXBC and SPIR-V |
| `crates/renderer` | Unity's Built-in render pipeline on Direct3D 11, Direct3D 12 and Vulkan |
| `crates/unity-format` | Unity bundles and serialized files, read and written |
| `crates/builder` | Avatar to `.vrca` |
| `crates/vrchat-api` | Upload |
| `crates/dotnet-host` | Starts the .NET worker that runs Unity tools |
| `dotnet/` | That worker (see its README) |
| `tools/unity-ref` | Makes test fixtures with Unity; never part of the product |

Unbound is not affiliated with VRChat or Unity.
