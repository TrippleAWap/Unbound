# Unbound: Plan

A native Rust tool that imports avatars from any common source, renders them with
their real shaders through wgpu, lets you edit them by hand or through an MCP
server, and writes a VRChat-loadable PC avatar bundle, **without Unity in the
product**.

Status: **building.** See each phase's status notes.

---

## 1. Hard rules

1. **No Unity in the product.** Not hidden, not batch mode, not as a sidecar. Unity may
   only be used on a dev machine to produce *reference fixtures* for tests (see §7).
2. **Native only.** Rust app with wgpu (DX12/Vulkan). No Electron or web UI.
3. **PC (Windows, DX11 target in VRChat) first.** Quest/Android is a later phase and
   must not be blocked by today's design choices (keep the platform as a parameter).
4. **All shaders.** Render the creator's actual shader code; don't hand-port shaders.
5. **All model sources:** glTF/glb, VRM, FBX, PMX, `.unitypackage`, later `.blend`.
6. **Don't lag or crash the dev PC** (8 threads / 32 GB). See §8.
7. **No redistribution** of third-party paid shaders, avatars or SDK binaries. We read
   what the user has locally.

## 2. Architecture

```
apps/editor        native UI (egui on wgpu): viewer, inspector, toggles, PhysBones
apps/mcp-server    MCP server (stdio): same operations as the editor, plus PNG renders
        │
        ▼
crates/avatar          avatar.json recipe: humanoid map, components, expressions, animators
crates/import          glTF/VRM, FBX (ufbx), PMX, .unitypackage (+ Unity YAML, .meta import settings)
crates/shaderlab       ShaderLab parser: properties, passes, render state, keywords, variants
crates/shader-compiler HLSL → DXBC once (d3dcompiler_47); DXBC → SPIR-V for the viewer (vkd3d-shader)
crates/renderer        wgpu Built-in RP emulation: ForwardBase/Add, ShadowCaster, GrabPass, SH probes
crates/unity-format    UnityFS bundles, SerializedFile v22, type trees: read + write
crates/builder         avatar → Unity objects → .vrca bundle (PC)
crates/vrchat-api      upload via the reverse-engineered SDK upload flow (§6 D1), behind an `upload` feature
crates/dotnet-host     launches the .NET worker process and exposes the avatar model over IPC (§9)
dotnet/                C# side: UnityEngine/UnityEditor API shim and the worker
```

One source of truth for shaders: compile each variant **once** with FXC (`d3dcompiler_47`)
to DXBC, the same bytes that ship in the bundle. The viewer gets SPIR-V by translating that
DXBC (vkd3d-shader, LGPL, dynamically linked; or HLSLcc), loaded via wgpu SPIR-V passthrough.
No second HLSL compiler, so the preview shows what ships. This also avoids naga's frontend gaps.

Target engine: VRChat creators build with **Unity 2022.3.22f1** (the player client moved to
Unity 6 in Oct 2026; a Unity 6 SDK is in QA). Every format table (type trees, SerializedFile
version, shader blob layout, keyword encoding) is keyed by Unity version, with a Unity 6 track
planned from the start.

## 3. Phases and exit criteria

Each phase ends with tests passing and a short demo. Fixture-based checks use a pinned
manifest per fixture (camera, lights, resolution, MSAA, background).

### Phase 0: Scaffold (done)
- Workspace, crates, plan, dev rules, resource limits. **Exit:** `cargo check` passes.

### Phase 1: Vertical slice, "does VRChat load our bundle?" (done 2026-12-14)
- `unity-format`: minimal reader + writer (UnityFS LZ4HC, SerializedFile, built-in type trees
  from public dumps).
- Type-tree generator for MonoBehaviours from the user's local VRChat SDK DLLs (Cecil-style,
  following Unity's serialization rules).
- Objects: GameObject, Transform, MeshFilter/MeshRenderer (cube), an in-bundle Material with
  no shader (VRChat's `unity_builtin_extra` lacks Default-Material and Standard, so built-in
  shaders can't be referenced; see docs/typetrees.md), `VRCAvatarDescriptor`, generic rig.
- **Exit (met):** `slice-exact` loads in the VRChat PC client. Its type trees, type hashes,
  script IDs and CAB name match a Unity-built reference exactly.

### Phase 2: Import + basic writer
- `import`: glTF/glb + VRM, FBX via ufbx (match Unity's ModelImporter: scale, axes, blendshape
  normals, **fileID assignment**: `internalIDToNameTable`/name hashing), PMX, `.unitypackage`
  (guid folders → YAML; nested prefab variants, PrefabInstance + m_Modifications).
- Writer: SkinnedMeshRenderer, Mesh (skin weights, blendshapes), Texture2D (BC7/DXT5 + mips).
- **Exit:** semantic diff of our bundles vs Unity-built fixtures shows no differences in written
  fields (byte-identical is a stretch goal); round-trips through AssetRipper/UnityPy.

### Phase 3: Shaders (one compile path)
- **Status (2026-12-14):** vertex/fragment passes, including keyword variants
  (`multi_compile`, `shader_feature` per material, fwdbase/fwdadd/shadowcaster/fog/instancing),
  build Shader assets
  identical to Unity's (blob byte for byte; parsed form field for field; whole object byte for
  byte except the editor hash, `gpuProgramID` and LZ4HC bytes). Includes come from Unity's MIT
  built-in shader download (`tools/fetch-builtin-shaders.ps1`). VRChat renders a cube with our
  compiled Ref/Unlit shader and its material color (`build-slice --shader`, 2026-12-14), and
  picks the right keyword variant of Ref/VariantPick (`--keyword _GREEN_ON`: green).
  Surface shaders: own expander reproducing Unity's generated code text for text
  (docs/surface-shaders.md). 15 reference surface shaders (Standard with emission, occlusion,
  normal map, vertex color, `addshadow`, `alpha:fade`, `alphatest`, `vertex:`; Lambert) build
  byte-identical Shader assets. `Fallback` to built-in Legacy shaders (referenced in
  unity_builtin_extra) matches Unity.
  Next: more surface inputs (`screenPos`, `worldNormal`, ...), custom lighting, mode
  combinations, fallbacks/`Dependency` that compile another shader into the bundle,
  UsePass/GrabPass, geometry/tessellation.
- `shaderlab` parser; variant selection (multi_compile × shader_feature actually used);
  variant budget per shader.
- Includes: Unity's published built-in shader source (license check first) rather than
  hand-written UnityCG shims.
- **Surface shaders** (`#pragma surface`): our own expander to vertex/fragment, grown one
  fixture-backed feature at a time (docs/surface-shaders.md).
- FXC → DXBC + reflection → Unity SerializedShader d3d11 blob (bundle); DXBC → SPIR-V (viewer).
- Poiyomi: accept only **pre-locked** materials until Phase 6 can run lock-in.
- **Exit:** for each shader in the fixture set: SSIM ≥ 0.95 at 512² vs Unity reference, both
  in our viewer and when our bundle is loaded in VRChat.

### Phase 4: Renderer + editor + MCP
- `renderer`: Built-in pipeline emulation (ForwardBase/Add, ShadowCaster, GrabPass, SH probes),
  lighting presets. Request adapter limits (uber-shaders exceed default 16 sampled textures).
- Editor (egui on wgpu, same device as `renderer`) and MCP server, with a **single owner process** for a project (the other front end
  connects to it), so the two never edit one project at the same time.
- **Exit:** fixture avatars render at SSIM ≥ 0.95; MCP `render_preview` matches editor output.
- **Status (2026-12-15):** offscreen renderer works on a real avatar package (locked Poiyomi,
  28 materials): DXBC via wgpu DX12 passthrough, CPU skinning + blend shapes, flat SH
  ambient, ForwardBase plus ForwardAdd (up to 4 point/spot lights), screen-space directional
  shadows (ShadowCaster passes; Unity's own `Internal-ScreenSpaceShadows` collector compiled
  like any shader, drawn over the quad and rays `ComputeScreenSpaceShadowMap` builds, with its
  `SHADOWS_SPLIT_SPHERES`/`SINGLE_CASCADE` keywords; point-filtered camera depth as
  `RenderDepthTexture` sets it), GrabPass, camera depth texture. The camera
  renders as Unity's does on D3D: into a flipped render texture, HDR (`Rgba16Float`) at the
  quality level's MSAA (2×) and blitted to 8-bit sRGB (without HDR: the target's MSAA, 8-bit).
  Texture import follows the 2022.3 importer: `alphaIsTransparency` dilation is its jump
  flood (`AlphaDilateImageWithConfig`), normal maps use its (1, y, y, x) layout, mips are a
  float Box chain averaged in linear space (`ComputeNextMipLevel`); texels then match Unity's
  imported BC7 within its encoding error (mean ≤ 0.5/255 at mip 0). Anisotropic filtering is
  forced as at Ultra. Bone world matrices are bit-exact with Unity's. Geometry and
  tessellation passes run on D3D11; wgpu's D3D12 and Vulkan skip them (no such stages in
  passthrough). Animation: generic
  curves, humanoid muscles, foot IK and animator controllers, checked against Unity's
  HumanPoseHandler. Clips compile as the editor's `GenerateMuscleClip` compiles them (read
  from the 2022.3.22f1 editor with its shipped `unity_x64.pdb`): curves with weighted keys
  become `ConvertToHermiteCurve` (frames strictly between `trunc(t·rate + 0.5)` of the keys,
  joined by secants, stepped tangents kept; no weighted segment gives an empty curve, which
  is dropped), then each curve is stored constant / dense (low quality only, by Unity's
  size and spacing test) / streamed on its own, dense ones on one grid over the clip's
  range (`GetRange`: all curves, PPtr keys + 1/rate, events). Playback time maps through
  the playable's `ToFloatRoundUp(t / length)` and `ComputeClipTime`. The editor's float →
  Vector3/Quaternion `CombineCurve` (which splits curves at each other's keys) is already
  applied in saved `.anim` YAML. Against the runtime on the clip-weighted fixtures
  (`crates/import/tests/clip_compile.rs`): positions, scales and constants bit-exact,
  quaternions within 2 ULP of the Transform's (its normalization not found yet).
  Curve segments are Unity's
  `CalculateCacheData` cubic in Horner form (what `AnimationCurve.Evaluate`, the streamed
  clip builder and the dense sampler share): bit-exact with the editor's
  `AnimationCurve.Evaluate` on all 2064 fixture samples, and dense playback exact.
  Weighted tangents evaluate through Unity's `BezierInterpolate`/`BezierExtractU` (Cardano
  via the CRT's logf/exp/atan2f/cosf; editor values exact but for 1-ULP libm misses, which
  the compiled clips sample around without showing at runtime). Muscles → rotations are Mecanim's
  `FromAxes`/`ToAxes` for every axes `m_Type` (0 tangents, 1 ZY-roll, 2 roll-ZY, 3 Euler),
  with its polynomial half-angle tangent and edge-case limit scaling. Measured in f64 (the
  old f32 metric bottomed out at 0.056°), every pose group matches Unity within 0.0004°,
  mean ≈ 0.00002°, bone-local rotations everywhere. The body frame and center of mass
  are Mecanim's own (`HumanComputeOrientation`, `HumanComputeBoneMassCenter`, read from the
  2022.3.22f1 player with its shipped PDB): unnormalized cross-product columns through
  Mecanim's matrix→quaternion, per-bone mass points (including its left forearm quirk);
  set/random/body poses match with 0.00 mm hips error. Clip root
  settings follow Mecanim's `EvaluateRootMotion`/`LoopX` (bake flags, "based upon"
  original/start/feet, `m_Level`, `m_OrientationOffsetY`; checked against that code run in
  an emulator for every flag combination): clip hips 0.00 mm.
  Foot IK is Mecanim's `FullBodySolve` leg path (`Skeleton2BoneAdjustLength`,
  `Skeleton2BoneIK` with its knee reset and acos/sin/cos polynomials, `ReachGoalRotation` →
  `HumanFixEndDoF`, then `TwistSolve`; each checked against the player code in an emulator):
  IK poses within 0.0004°. Avatar-masked SSIM vs Unity (`reference` example) at
  rest: 0.987 (front) / 0.999 (face); with Unity's own imported texels 0.994 / 0.999 and
  95% / 97% of avatar pixels bit-exact; shadow shots 0.985 / 0.993; clip shots 0.986–0.989.
  Left open because the differences are not visible: BC7/DXT encoding (Unity's encoder;
  against Unity's texels our render differs by 0.3/255 on average, 99% of pixels within
  5/255), Unity's skinning arithmetic (ULP-level vertices; posed shots score as the rest
  pose), the runtime's quaternion normalization (≤ 2 ULP), the shadow map's own matrices and
  bias (stable fit, near-plane offset not traced), discrete (int/bool) float bindings
  compiling as Unity's integer curves.
- **Editor and MCP server (2026-12-21):** both run on `crates/avatar`'s `Session`: edits are
  operations with undo, written into the package's own YAML in memory (so preview, `.vrca` and
  exported package all show them) and saved as a recipe beside the package
  (`<package>.unbound.json`). The editor's panels dock in tab groups inside named workspaces,
  and any section of the inspector can be dragged out to a panel of its own
  (`apps/editor/src/dock.rs`, own code instead of `egui_dock`). Instead of a single owner
  process, whoever saves or sees the file change merges: the edits both started from, then
  theirs and mine (`crates/avatar/src/recipe.rs`). The editor watches the file, the server
  looks before every tool call.
- **Render backends (2026-12-15):** like openvrc, the preview has selectable backends over one
  API-free core (`renderer::scene` prepares passes, layouts and frames; `scene/dx11.rs` and
  `scene/dx12.rs` record them). D3D11 (native, `windows` crate) binds the compiled DXBC at
  its own registers, as VRChat's D3D11 player does; D3D12 is wgpu with DXBC passthrough and
  register patching. `BackendKind::Auto` tries D3D11 then D3D12; `UNBOUND_BACKEND=dx11|dx12`
  selects one for examples and tests, the editor has a Settings row. D3D11 output is
  byte-identical to D3D12 with and without shadows (draft view: 98 bytes differ, HLSL vs
  WGSL). On the dev GTX 1650 at 1100x660 a shadowed frame takes 6.4 ms GPU wait on D3D11
  vs 217 ms on D3D12; scene build 2.3 s vs 3.5 s. Vulkan (2026-12-16): wgpu's Vulkan backend
  with the DXBC translated to SPIR-V by vkd3d-shader 1.19 (built from Wine's release source
  by `tools/vkd3d/build.sh`, loaded at runtime; stages linked by semantic with its varying
  map). Same frames as D3D11 within driver differences (mean 0.1/255, under 1.5% of pixels
  off by more than 2/255, at texture detail and edges); shadowed frame 8.3 ms CPU + 6 ms GPU
  wait; the first scene build pays the driver's pipeline compile (27 s, then 2.4 s cached).

### Phase 5: Avatar
- Humanoid `Avatar` (AvatarConstant), validated vs ≥ 10 rigs.
- **Compiled animator data:** AnimatorController `ControllerConstant` (hashed names) and
  AnimationClip muscle clips (CRC-hashed binding paths). As hard as AvatarConstant; same
  fixture-corpus approach.
- VRChat components to the SDK's field layout: PhysBones, Contacts, constraints, expressions.
- Performance rank estimate (PC limits).
- **Exit:** in VRChat: visemes, eye look, toggles and PhysBones work on the fixture avatars.
- Status (2026-12-16): an Avatar stored as a native `.asset` (VRCFury/exported avatars) and
  AvatarMasks are packed as stored; on Manuka they match Unity's bundle except `m_TOS` entry
  order (a hash map; lookups don't depend on it). Not yet: Avatars that are FBX importer
  sub-assets (most rigs: needs our own AvatarConstant).
- Bundle contents (2026-12-22): audio clips (WAV, OGG, MP3, FLAC; stored as Vorbis,
  ADPCM or PCM), AudioSource, Light, ParticleSystem, cubemaps, PSD/JPG/TGA and other textures, Unity's
  built-in meshes and materials, and shader passes with geometry and tessellation stages are
  packed. Unity 6000.0.67f1 (VRChat's player version) loads Manuka's bundle with every clip's
  sound and no unsupported shader. Uploads use LZMA, for which `unity_assets::lzma` looks for
  repetitions on many threads and writes one ordinary stream; `examples/timings.rs` of `avatar`
  times this and all else that opening and building do. Fixed-function passes
  (written out as programs) and HDR/EXR textures are packed too. The sprites that particle
  systems in Sprites mode use are packed from the texture's sprite settings.
- Clips (2026-12-16): `import::clip_build` compiles AnimationClips to the player form
  (streamed/dense/constant data, bindings, humanoid delta pose and start/stop roots) and
  matches Unity's bundles bit for bit on the `clip-weighted` and `clip-bindings` fixtures,
  except `m_AverageSpeed`/`m_AverageAngularSpeed` (a few ULP off: Unity's swing-twist and
  clip-setting paths aren't replayed; VRChat playback doesn't read them). All 1950 of
  Manuka's clips compile. Packs compile clips (`PackageSource`) and point script bindings at
  the bundle's MonoScript for SDK DLL scripts; bindings to a `.cs` script outside the package
  (246 of Manuka's, constraint `GlobalWeight`/`m_Enabled` via an unknown GUID) lose their
  script. Clips are reached through AnimatorControllers; Unity's Manuka reference build holds
  no clips or controllers to diff against.
- Controllers (2026-12-16): `import::controller_build` compiles an AnimatorController's
  `ControllerConstant` (layers, flattened state machines with selector transitions, blend
  trees with the freeform 2D precompute, values, masks, behaviour ranges) and `m_TOS`, and
  computes `m_ControllerSize` from Unity's in-memory blob layout. It matches Unity on all 8
  `controllers` fixtures field for field except `m_TOS` order (a hash map). All 11 of
  Manuka's controllers compile (about 1 s for the largest). Packs compile them too
  (`PackageSource`), which brings in their clips and state behaviours: Manuka packs 9
  controllers, 1776 clips and 998 MonoBehaviours. Not yet: synced layers' behaviour overrides.

### Phase 6: Editor-only tools (.NET compat layer, §9)
- Status (2026-12-22): took the fallback of §5. `avatar::tools` reads Modular Avatar's and
  VRCFury's serialized components and applies them in Rust to a copy of the avatar before every
  build and upload; EditorOnly objects are left out too. What isn't supported is skipped with a
  note (`NOT_HANDLED` in `tools/modular.rs` and `tools/fury.rs`). Two made-up avatars built this
  way play as expected in Unity 6000.0.67f1; no real outfit has been compared with what the tools
  themselves build. The previews show the avatar with its tools applied, as built.
- Status (2026-12-23): the .NET worker (§9) runs Poiyomi's and lilToon's lock-in, NDMF and Avatar
  Optimizer (Trace And Optimize) on builds. Locked materials and an optimised
  Manuka render like the originals. Blits and read-backs go to the renderer, so Avatar Optimizer's
  texture packing, Merge Material and Merge Toon Lit work; compute shaders don't.
- Status (2026-12-23, later): the real Modular Avatar and VRCFury run in the worker when their
  packages are in the user's tool folders, and pass the tests of our own versions
  (`UNBOUND_TEST_TOOLS`). Previews can run the tools as well.
- Status (2026-12-24): compared with Unity 6000.0.67f1 on the avatars of those tests (`RefTools`,
  `tools/unity-ref`): hierarchy, components, animators, menus and parameters are the same for Modular
  Avatar alone and with Avatar Optimizer; VRCFury's differ in its debug components, a missing
  `PipelineManager` and names that carry a random number or the Unity version.
- Status (2026-12-24, later): our own optimizer (`avatar::tools::optimize`, `BuildOptions::optimize`,
  off by default) runs after the tools: merges skinned meshes that are always shown together, drops
  unseen meshes and unused blend shapes, compiles material values that nothing animates into copies
  of the shaders (`shader_compiler::constants`), and leaves out textures no compiled program reads
  (`builder::unread`). `examples/optimize.rs` draws an avatar before and after in every state.
  Not yet: animations, see-through meshes, and a check in Unity.
  It also makes the bundle itself smaller (`builder::shrink`, `PackOptions::shrink`): blocks of
  compressed textures become or reuse the steps of blocks before them where the bits that saves are
  worth the change, opaque BC3 becomes BC1, normals, UVs and blend shapes are rounded, and textures
  and meshes that are the same are kept once. `examples/bundle_size.rs` says how much smaller and
  how different each texture is, and draws the avatar with both. Not yet: a check in Unity.
- Status (2026-12-28): what to optimize for is a choice (`OptimizeFor`), because a copy of lilToon has
  1 to 2 MB before compression and one for each material made an avatar bigger than it was. For
  rendering, each material still gets a copy with all its values. For size, those that used the same
  shader share a copy with the values they have in common, and the packer asks which textures each of
  them doesn't read (`PackOptions::own_shaders`). Materials that only animations show get copies too
  (`optimize::materials`), so the originals leave the file. An avatar optimized with 0.0.5's steps
  works in VRChat. Not yet: a check there of one for size.
- NDMF host → Modular Avatar → Avatar Optimizer → lilToon/Poiyomi lock-in → VRCFury.
- **Exit:** a named list of N booth avatars (§6, still open) builds without manual fixes and passes
  the Phase 5 in-VRChat checks.

### Phase 7: Upload
- Reverse-engineer the VRChat SDK upload flow from the user's local SDK (login + 2FA, avatar
  record create/update, file + version records, signature/delta files, chunked upload,
  finalize). Capture with a proxy on a test account; document in `docs/upload-protocol.md`.
- Credentials via the OS credential store; never logged.
- Status (2026-12-28): `avatar::upload` builds and uploads from the editor's Upload panel and
  the server's `upload_avatar` tool, both only after an explicit confirmation. The tests use a
  fake API (`vrchat_api::fake`). Two avatars uploaded with 0.0.5 load in VRChat. With Optimize on
  one of them was refused, until its LZMA data was in one block: then it loads too.
  Not yet: another user loading one, so the exit is open.
- **Exit:** a Phase 5 avatar uploads to a test account and loads for another user.

### Phase 8: Later
- Unity 6 SDK track, if not already forced earlier.
- Quest/Android: ASTC textures, mobile shader fallbacks, stricter perf limits.
- `.blend` import; geometry/tessellation shader emulation via compute on wgpu's backends.

## 4. MCP server tools

The list and its schemas are in `apps/mcp-server/src/schema.rs`: opening, saving and exporting a
package, listing and inspecting, edits to objects, materials, blend shapes, components,
parameters, menus and toggles with undo and redo, `render_avatar`, `avatar_performance`,
`build_avatar` and `upload_avatar` (which sends nothing until called with `confirm`). Missing:
humanoid mapping and visemes.

## 5. Key risks

| Risk | Mitigation |
|---|---|
| Unity's SerializedShader / d3d11 blob layout is undocumented | Start from AssetRipper/UnityPy readers; validate with dev-only Unity fixtures |
| Humanoid AvatarConstant math is undocumented | Fixture corpus (≥ 10 rigs), diff field-by-field |
| VRChat Unity version moves | Unity version + type trees are data, not code; one table per version |
| VRChat rejects/blocks non-SDK bundles | Phase 1 vertical slice answers it before other work |
| Unity 6 SDK lands mid-project | Version-keyed format tables; Unity 6 track |
| Compiled animator/clip data undocumented | Fixture corpus, field-by-field diff (Phase 5) |
| Surface shaders need Unity's closed generator | Own expander, fixture-checked text for text (Phase 3) |
| Account action from non-SDK builds/uploads | Accepted by user (§6 D5); develop against a test account |
| Upload protocol changes on VRChat's side | Protocol documented + integration test against test account |
| DXBC→SPIR-V translation gaps | vkd3d-shader primary, HLSLcc fallback; SPIR-V passthrough avoids naga |
| Geometry/tessellation shaders | D3D11 runs them; compute emulation later for wgpu's backends |
| Editor-only C# tooling (MA, VRCFury, lock-in) | Modular Avatar and VRCFury: rewritten in Rust (`avatar::tools`). The rest: .NET via our Unity API shim (§9) |

## 6. Decisions

Decided 2026-12-13:

| # | Topic | Decision |
|---|---|---|
| D1 | Upload | **In scope.** Reverse-engineer the SDK's upload flow (Phase 7). "Build .vrca locally" is the fallback if it can't be made to work. |
| D2 | First priority | Vertical slice first (Phase 1: does VRChat load our bundle?). |
| D3 | Unity version | 2022.3.22f1 now. Unity 6 is later (Phase 8); format tables stay version-keyed. |
| D4 | UI | **egui on wgpu** (`egui-wgpu`), sharing the renderer's wgpu device. No GPUI. Why: lightest wgpu-native UI, draws only on input (0% CPU idle), sub-ms UI cost so the 3D viewport gets the GPU, viewport embeds as a plain wgpu texture, our own docking for editor panels. Precedent: Rerun's viewer (egui + wgpu). Rejected: iced (heavier retained/Elm model, awkward custom 3D views), Slint (wgpu path less mature; licensing), Xilem (immature). |
| D5 | Legal review | Deferred by the user (creative/personal use). Account risk on upload is accepted by the user. |

Still open:
- **Reference avatar list:** name the N booth avatars for Phase 3–6 exit criteria.

## 7. Unity for tests only (dev machine)

- Lives in `tools/unity-ref/`, never linked or invoked by product code.
- Produces fixtures once; fixtures are committed (small) or cached in `fixtures/` (large, gitignored).
- Bundle/Avatar/animator fixtures: `-batchmode -nographics -quit`.
- **Render fixtures: `-batchmode -quit` without `-nographics`** (no graphics device means no
  rendering).
- One instance at a time, BelowNormal priority, memory cap via job object, hard timeout.
  Normal `cargo test` never runs Unity.

## 8. Keep the PC responsive

- `.cargo/config.toml`: `jobs = 4` (half of 8 threads). Dev profile keeps debug info small.
- Tests: GPU tests behind `--features gpu-tests`, run single-threaded, offscreen ≤ 512².
- Editor: redraw on demand (no busy loop), vsync on, frame cap when unfocused.
- Shader variant compiles: bounded worker pool (≤ 4), per-shader variant budget, on-disk cache
  keyed by source hash. BC7 encoding uses a fast ISPC-class encoder in the same pool.
- `jobs = 4` doesn't cap linker/rustc memory; fine at 32 GB, revisit if linking spikes.
- Long jobs (Unity fixtures, big imports) run at BelowNormal priority with timeouts.
- .NET runs in a child process only when a project uses editor tools; it exits after the build.

## 9. .NET compat layer for Unity editor tools

Goal: run the real C# of Modular Avatar, NDMF plugins, VRCFury, lilToon/Poiyomi editor
scripts, so we inherit that ecosystem instead of rewriting it.
Used only for tools `avatar::tools` doesn't cover (Phase 6 status). `dotnet/README.md` describes what
was built; it differs from the plan below in that the worker is plain `dotnet unbound-tools.dll`
(no hostfxr embedding), and gets the avatar's files over a pipe once instead of calling back per object.

- **Process model:** a separate `dotnet-worker` child process (IPC to the Rust side), because
  CoreCLR can't be unloaded, has no per-plugin memory limits, and a StackOverflow kills its
  process. OS job object enforces memory/CPU/time limits; a crash fails only that tool.
- **Runtime:** .NET 8+ CoreCLR hosted via hostfxr (`netcorehost` crate) in the worker.
  ~70 MB on disk, MIT, redistributable. Unity uses Mono/.NET Standard 2.1; most editor
  code runs on CoreCLR. Mono embedding is the fallback if we hit gaps.
- **Shim assemblies:** our own `UnityEngine.CoreModule`, `UnityEngine.AnimationModule`,
  `UnityEditor` etc., with matching assembly/type names, so prebuilt DLLs bind to them.
  Implemented from the public API docs; no Unity code or IL copied. Objects
  calls cross to Rust over IPC (`crates/dotnet-host`).
- **Serializer (own work item):** while tools run, the **C# object graph is authoritative**.
  Needs a Unity-compatible serializer in the shim: prefab YAML → real C# instances,
  `[SerializeReference]`, `[FormerlySerializedAs]`, `ISerializationCallbackReceiver`,
  SerializedObject/Property over those objects, and writing results back to the Rust model.
- **Source packages** (`.cs` in `.unitypackage`/VPM): compiled with Roslyn against the shim,
  honoring `.asmdef` references and `#define`s Unity would set (UNITY_2022_3, UNITY_EDITOR, VRC_SDK_VRCSDK3…).
- **API surface:** grow on demand. Record each tool's actually-used APIs (scan its IL),
  implement those first. Expected core: Object/GameObject/Transform/Component, Mesh,
  Material/Shader properties, AnimatorController (UnityEditor.Animations), AnimationClip,
  AssetDatabase (in-memory), SerializedObject/SerializedProperty, EditorUtility, Undo (no-op).
- **VRChat SDK:** load the user's local SDK assemblies (from VCC), not redistributed;
  invoke `IVRCSDKPreprocessAvatarCallback` the way the SDK build does.
- **Failure handling:** a failing tool gives a clear error and the option to build without it.
- **Risks:** editor UI code (IMGUI/UIElements) referenced at load time → stub the types;
  reflection into Unity internals (some tools do it) → per-tool patches; API surface size.
