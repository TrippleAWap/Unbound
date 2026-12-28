# Unbound

VRChat avatar editing without Unity. Unbound opens avatar packages and models, shows them with
their real shaders, lets you edit them by hand or through an AI assistant (MCP), and builds the
`.vrca` bundle VRChat loads. Written in Rust, for Windows and PC avatars.

**[Download the newest release](https://github.com/TrippleAWap/unbound/releases/latest)**

![The editor with an avatar open: its objects on the left, the avatar in the middle](docs/media/editor.png)

An avatar made from a VRM file, turning in the preview while two of its toggles go on and off:

![An avatar turning around while its robot arm and its smile are toggled](docs/media/preview.gif)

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
- **Optimizes** builds for rendering or for size, if you choose one of them in the settings: meshes
  that always show together become one, and blend shapes, shader features and textures that are never
  used are left out. Textures and meshes are changed a little to pack smaller, less than can be seen.
  For rendering, each material gets its own shader, which is the fastest to draw but can make the file
  bigger. For size, materials share shaders. Your project stays as it is.
- **Updates itself** when you say so: it asks GitHub for the newest release at start (you can turn
  that off), and shows what changed before it installs anything.

Toggles take one button, without touching an animator, and the expressions menu works as in VRChat:

![The toggles page: the avatar's parameters, the avatar and its expressions menu](docs/media/toggles.png)

## What to know first

- **Uploading is young.** So far a few avatars were uploaded, from one account. They load in VRChat.
- Only PC avatars. Quest and Unity 6 are not supported.
- Unity's *built-in shaders* for 2022.3.22f1 are needed; Unbound doesn't ship Unity files. If they are
  missing when you open an avatar, one click downloads them from Unity's site (0.5 MB). You can also
  choose a folder that has them in the settings.
- The first time an avatar is opened or built its shaders are compiled, which can take minutes, and
  much longer for avatars with many heavy materials. The results are cached.
- Unity tools run as code on your PC with your rights. Add only folders you trust. They need the
  [.NET 10 runtime](https://dotnet.microsoft.com/download).

## Install it

From the [releases page](https://github.com/TrippleAWap/unbound/releases/latest), get one of:

- **The installer** (`.msi`): double-click it. Unbound opens when it is done and is in the Start menu
  from then on. It installs for you only, without administrator rights, into
  `%LOCALAPPDATA%\Programs\Unbound`. Remove it in Windows' settings under Apps.
- **The zip**: unpack it anywhere and start `unbound.exe`.

Both update themselves the same way.

To let Claude Code edit avatars:

```powershell
claude mcp add unbound -- "$env:LOCALAPPDATA\Programs\Unbound\unbound-mcp.exe"
```

With the zip, use the path of the `unbound-mcp.exe` you unpacked.

### If Windows blocks it

Unbound isn't signed yet: a certificate costs money. So Windows doesn't know who made it, and may
stop the installer, the app or both.

**"Windows protected your PC"** is SmartScreen. Press **More info**, then **Run anyway**.

**"Smart App Control blocked an app that may be unsafe"** has no such button, and Windows
[can't make an exception for one app](https://support.microsoft.com/en-us/windows/smart-app-control-frequently-asked-questions-285ea03d-fa88-4d56-882e-6698afdb7003).
To run Unbound you have to turn Smart App Control off:

1. Open **Windows Security** from the Start menu.
2. Go to **App & browser control**, then **Smart App Control settings**.
3. Choose **Off**, and start Unbound again.

Know what that means before you do it:

- It is off for **every** app, not only for Unbound. Smart App Control stops unknown programs before
  they run, so be more careful with what you download. Your antivirus stays on.
- With recent Windows updates you can turn it back on in the same place, but then it blocks Unbound
  again. On older versions of Windows 11 it can't come back without resetting the PC, so install
  Windows' updates first.
- If you'd rather keep it on, don't use Unbound for now, or build it yourself and sign it with a
  certificate Windows trusts.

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
| `tools/installer` | Makes the `.msi` |
| `tools/unity-ref` | Makes test fixtures with Unity; never part of the product |

The avatar in the pictures is [Seed-san](https://github.com/vrm-c/vrm-specification/tree/master/samples/Seed-san)
by VirtualCast, Inc., posed and with toggles added, used under the
[VRM Public License 1.0](https://vrm.dev/licenses/1.0/).

Unbound is not affiliated with VRChat or Unity.
