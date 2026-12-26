# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Status

Building (the user said "build"). **PLAN.md is the source of truth**: read it before any work. Done so far: bundle writer + shader compile path (Phases 1–3 slices), `.unitypackage`/YAML import, avatars made from VRM, glTF, FBX and PMX files, and a preview renderer that draws real avatars with their compiled shaders (Unity's forward path: ForwardBase, ForwardAdd point/spot lights, screen-space directional shadows, GrabPass) and plays generic and humanoid clips (with foot IK). Geometry and tessellation stages run on the D3D11 backend only (wgpu has no such stages): D3D12 and Vulkan skip those passes with a warning. The editor (`apps/editor`, docked panels in workspaces) and the MCP server (`apps/mcp-server`) edit avatars through `crates/avatar`'s `Session`, build `.vrca` bundles (audio included) and upload them (`avatar::upload`). **No live upload has been made**: tests use `vrchat_api::fake`; never upload to the user's account without being asked to. Builds apply Modular Avatar and VRCFury components (`avatar::tools`). Builds also run the user's Unity tools (lock-in, NDMF, Avatar Optimizer, and the real Modular Avatar and VRCFury when present) in a .NET worker (`dotnet/README.md`); previews do too when asked (a setting in the editor, `unity_tools` in the MCP server's `render_avatar`). `avatar::tools::optimize` makes builds smaller and cheaper to draw when asked (`BuildOptions::optimize`); check changes to it with `cargo run --profile fast -p avatar --example optimize -- <pkg> <prefab> <out dir>`, which must report 0 differing pictures. Not yet: Unity 6, Quest.

## Hard rules (PLAN §1)

- **No Unity in the product**: not hidden, batchmode, or sidecar. Unity is allowed only in `tools/unity-ref/` to generate test fixtures, and never from `cargo test`.
- Native Rust only (wgpu UI; renderer backends D3D11/D3D12/Vulkan; no web/Electron UI). PC (VRChat DX11) first; keep the target platform a parameter so Quest/Android can follow.
- Render the creator's actual shader code (ShaderLab/HLSL compiled per variant); don't hand-port shaders.
- Don't redistribute third-party shaders, avatars, or VRChat SDK binaries. Read the user's local copies.
- **Keep the dev PC responsive** (8 threads / 32 GB): don't raise `jobs` in `.cargo/config.toml`, keep GPU tests behind `--features gpu-tests`, run Unity fixture jobs one at a time at low priority with timeouts.

## Commands

`cargo` may not be on PATH on this machine (rustup's `.cargo\bin` is missing). If so, prefix the pinned toolchain (`rust-toolchain.toml`: 1.99.0; the old `stable` there is 1.92, too old for egui) in PowerShell:

```powershell
$env:PATH = "$env:USERPROFILE\.rustup\toolchains\1.99.0-x86_64-pc-windows-msvc\bin;$env:PATH"
```

```powershell
cargo check --workspace
cargo fmt --all --check
cargo clippy --workspace -- -D warnings
cargo test --workspace
cargo test -p <crate> <test_name>           # single test
cargo test --workspace --features gpu-tests -- --test-threads=1   # GPU tests (once they exist)
cargo build --profile fast -p mcp-server   # optimized and incremental: 10-20 s after an edit, release takes minutes (output in target/fast)
```

Preview a `.unitypackage` avatar (Windows; first run compiles shaders with FXC, minutes for locked Poiyomi; cached in `target/shader-cache`, whose `variants/` per-variant cache the bundle builder shares; variants, like all heavy work (`builder::work`), run on all but two hardware threads at below-normal priority, `UNBOUND_SHADER_JOBS=n` overrides):

```powershell
cargo run --release -p renderer --example render_avatar -- <pkg> <prefab path> fixtures/large/builtin_shaders-2022.3.22f1 <out dir>
cargo run --release -p renderer --example animate -- <pkg> <prefab path> fixtures/large/builtin_shaders-2022.3.22f1 <out dir> [clip filter...]
```

Run the editor and the MCP server (edits are saved beside the package as `<package>.unbound.json`, and both pick up and merge what the other saved; the package itself never changes):

```powershell
cargo run --release -p editor -- <pkg> --page scene --select <object>   # UNBOUND_SHOT=<png> saves a frame and exits
cargo build --release -p mcp-server
claude mcp add unbound -- <repo>\target\release\unbound-mcp.exe
```

Releases: `CHANGELOG.md` has a section per version, which is also the release's text on GitHub (the editor shows it before updating; it draws only headings, `-` lists and `**bold**`). The editor's updater (`apps/editor/src/update.rs`) takes the asset that ends in `-windows-x64.zip` and expects one folder in it, with `THIRD-PARTY.txt`. `tools/installer/build.ps1` makes the `.msi` from that same folder. To release: set the version in `Cargo.toml`, rename `## Unreleased` to it, commit, and push the tag `v<version>`; `.github/workflows/release.yml` builds and publishes (`tools/release/package.ps1` makes the folder, its `THIRD-PARTY.txt`, the zip and the `.msi`).

Check against Unity (dev only): `tools/unity-ref/run-ref.ps1 -Method RefAvatar.Capture -Graphics ...` captures reference shots and `humanoid.json` (see `tools/unity-ref/README.md`); then the `reference` example scores our renders with SSIM (writes `cmp-*.png`: Unity | ours | diff) and `humanoid_check` reports humanoid pose error per bone.

## Architecture

Cargo workspace: `crates/*` (libraries) and `apps/*` (binaries: `editor`, `mcp-server`).

Data flow: `import` (glTF/VRM/FBX/PMX/.unitypackage) → `avatar` (the `avatar.json` recipe: humanoid map, VRChat components, expressions, animators) → `builder` → `unity-format` (UnityFS bundle + SerializedFile writer) → `.vrca`. The editor and the MCP server are two front ends over the same operations.

Shaders: `shaderlab` parses ShaderLab (properties, passes, render state, keywords) → `shader-compiler` compiles each variant once: HLSL → DXBC via Windows' `d3dcompiler_47.dll` (shipped in the bundle), and `renderer` runs that same DXBC, emulating Unity's Built-in forward path. The renderer has selectable backends (`renderer::backend::BackendKind`, env `UNBOUND_BACKEND=dx11|dx12|vulkan`, also honored by the editor; Auto = D3D11 then D3D12) over an API-free core (`scene.rs` + `scene/layout.rs`): native D3D11 (`scene/dx11.rs`, binds DXBC at its own registers, the default) and wgpu (`scene/dx12.rs`) on D3D12 (DXBC passthrough; `shader_compiler::patch` renumbers registers to wgpu's binding model) or Vulkan (the same DXBC translated to SPIR-V by Wine's vkd3d-shader, loaded at runtime from `vkd3d-shader.dll`; build it with `tools/vkd3d/build.sh`, which ships next to the exe with its LGPL license files). New render features go in the core plus every backend. Never add a second HLSL compiler path; the preview must show what ships.

Target Unity version is data, not code: format tables are keyed by version (2022.3.22f1 now, Unity 6 track planned). Phase 1 is a vertical slice proving VRChat loads our bundle; that gates everything else.

Modular Avatar and VRCFury: `avatar::tools` applies their serialized components in Rust to a copy of the avatar (`avatar::bundle::apply_tools` calls it). A package that is in the user's tool folders runs itself in the worker instead, and ours stands in if it fails; `UNBOUND_TEST_TOOLS=<folders>` holds the real packages to the tests of ours. VRCFury's license is not open source: work from its serialized format, never copy its code. Other Unity editor tools (NDMF plugins, lilToon/Poiyomi lock-in; `avatar::external`): run their real C# in a separate .NET worker process (`crates/dotnet-host` launches it; IPC to Rust) against our own API-compatible `UnityEngine`/`UnityEditor` shim assemblies in `dotnet/` (PLAN §9). While tools run, the C# object graph is authoritative and is serialized back to the Rust model afterwards. Never copy Unity code or IL into the shim.

`vrchat-api` implements upload by reverse-engineering the SDK upload flow (PLAN §6 D1, Phase 7); develop against a test account, keep credentials in the OS credential store. UI is egui on wgpu (no GPUI); on D3D12 the viewport shares the renderer's device, on other backends it uploads read-back pixels.

## Conventions

- Add a dependency only in the phase that needs it.
- Commits: `<area>: <Imperative summary>`, e.g. `unity-format: Add UnityFS header reader`.
