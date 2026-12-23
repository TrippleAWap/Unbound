# dotnet (Unity editor tools without Unity)

Runs the real C# of Unity editor tools (Poiyomi's and lilToon's lock-in, NDMF plugins, Avatar
Optimizer) on an avatar as it is built. See PLAN.md §9. Modular Avatar and VRCFury are applied in
Rust before (`avatar::tools`), so their packages are passed over here.

- `UnityShim/`: our own `UnityEngine` and `UnityEditor`, written from the public documentation. No
  Unity code or IL is copied. Objects keep their fields as the YAML they were read from.
- `VrcSdkStandIn/`: the few SDK types that tools need where the user has no VRChat SDK.
- `Worker/`: the process `crates/dotnet-host` starts. It compiles the tools with Roslyn, calls what
  the SDK would call before a build, and returns the files that changed. Everything passes through
  its standard input and output; nothing is written but the compiled tools.

```powershell
dotnet publish dotnet/Worker -c Release -o target/release/tools-host   # beside the editor's exe
cargo test -p dotnet-host -- --include-ignored
```

Rules:
- Only code from folders the user chose in the settings runs, never code that came in an avatar's
  package.
- Code that needs an API the shim lacks is compiled to throw `MissingApiException`, so the rest of a
  tool still works and the build says what failed.
- There is no graphics card here: nothing that blits, reads back or runs compute shaders works.
  `Worker/UnsupportedSettings.cs` turns such parts off where a tool can do without.
