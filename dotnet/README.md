# dotnet (Unity editor tools without Unity)

Runs the real C# of Unity editor tools (Poiyomi's and lilToon's lock-in, NDMF plugins, Avatar
Optimizer, Modular Avatar, VRCFury) on an avatar as it is built. See PLAN.md §9.

Modular Avatar and VRCFury components are applied in Rust (`avatar::tools`) unless their packages
are in the user's tool folders. Then the real, unmodified package runs here, with all its features,
and the Rust version stands in only if it fails (the build says so).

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
- Blits, read-backs and textures go to the renderer in the Rust process. Compute shaders don't work.

To see what happened, set `UNBOUND_TOOLS_LOG` to a file: the worker writes its log and the tools'
messages there. What was left out of a tool because the shim lacks it is listed beside the compiled
tool in the cache (`<assembly>-<key>.txt`).

```powershell
# What the tools make of an avatar, without building it:
cargo run --release -p avatar --example apply_tools -- <pkg> <prefab path> <built-in shaders> <out package> <tool folder>...

# The Modular Avatar and VRCFury tests against the real packages instead of ours:
$env:UNBOUND_TEST_TOOLS = "<ndmf>;<com.vrchat.base>;<com.vrchat.avatars>;<modular-avatar>;<com.vrcfury.vrcfury>"
cargo test -p avatar --test tools -- --test-threads=1
```
