# vrc-avatar-mcp

Lightweight, Unity-free VRChat avatar tooling in Rust: import any avatar, render it with
its real shaders (wgpu), edit by hand or via MCP, and build a PC `.vrca` bundle.

**Status:** opens `.unitypackage` avatars and VRM, glTF, FBX and PMX models, edits them in the editor or over MCP, and writes `.vrca`
bundles, applying Modular Avatar and VRCFury components on the way. Uploading to VRChat is built and tested against a fake API, but has not been tried on a
live account. See [PLAN.md](PLAN.md).

## Layout

| Path | What |
|---|---|
| `apps/editor` | Native editor (egui + wgpu), panels docked in workspaces |
| `apps/mcp-server` | MCP server (stdio) |
| `crates/avatar` | Editing session: undoable edits, the saved recipe, build and upload |
| `crates/import` | glTF/VRM/FBX/PMX/.unitypackage import |
| `crates/shaderlab` | ShaderLab parser |
| `crates/shader-compiler` | HLSL → DXBC / SPIR-V |
| `crates/renderer` | wgpu Built-in render pipeline emulation |
| `crates/unity-format` | Unity bundle/SerializedFile read + write |
| `crates/builder` | Avatar → `.vrca` |
| `crates/vrchat-api` | Upload (reverse-engineered SDK flow, PLAN Phase 7) |
| `crates/dotnet-host` | Starts the .NET worker that runs other Unity editor tools on builds |
| `dotnet/` | That worker: C# Unity API shim and tool loader (see its README) |
| `tools/unity-ref` | Dev-only Unity fixture generator (never used by the product) |

## Build

```powershell
cargo check --workspace
```
