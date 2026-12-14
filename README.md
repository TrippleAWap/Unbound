# vrc-avatar-mcp

Lightweight, Unity-free VRChat avatar tooling in Rust: import any avatar, render it with
its real shaders (wgpu), edit by hand or via MCP, and build a PC `.vrca` bundle.

**Status:** planning/scaffold. See [PLAN.md](PLAN.md).

## Layout

| Path | What |
|---|---|
| `apps/editor` | Native editor (egui + wgpu) |
| `apps/mcp-server` | MCP server (stdio) |
| `crates/avatar` | Avatar recipe model (`avatar.json`) |
| `crates/import` | glTF/VRM/FBX/PMX/.unitypackage import |
| `crates/shaderlab` | ShaderLab parser |
| `crates/shader-compiler` | HLSL → DXBC / SPIR-V |
| `crates/renderer` | wgpu Built-in render pipeline emulation |
| `crates/unity-format` | Unity bundle/SerializedFile read + write |
| `crates/builder` | Avatar → `.vrca` |
| `crates/vrchat-api` | Upload (reverse-engineered SDK flow, PLAN Phase 7) |
| `crates/dotnet-host` | Launches the .NET worker for Unity editor tools (IPC) |
| `dotnet/` | C# Unity API shim + bridge (PLAN §9) |
| `tools/unity-ref` | Dev-only Unity fixture generator (never used by the product) |

## Build

```powershell
cargo check --workspace
```
