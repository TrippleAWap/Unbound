# dotnet (Unity editor-tool compatibility layer)

Runs real Unity editor C# tools (Modular Avatar, NDMF plugins, VRCFury, lilToon/Poiyomi
editor logic) without Unity. See PLAN.md §9.

Planned projects:
- `UnityShim/`: our own API-compatible `UnityEngine.*` / `UnityEditor.*` assemblies,
  talking to the Rust avatar model over IPC from a separate worker process. No Unity code or IL is copied.
- `Bridge/`: P/Invoke bindings to the Rust ABI (`crates/dotnet-host`).
- `NdmfHost/`: runs NDMF build phases.
