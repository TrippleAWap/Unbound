# unity-ref (dev only)

Generates reference fixtures (bundles, Avatar assets, shader blobs, screenshots) from Unity
so tests can diff our output against it. **Never invoked by product code or `cargo test`.**

Run rules (enforced by `run-ref.ps1`):
- `-batchmode -nographics -quit`, one Unity instance at a time
- BelowNormal process priority, memory cap (job object), hard timeout
- Output goes to `fixtures/` (large files gitignored)

## Usage

`run-ref.ps1` does all of the above (job-object memory cap `-MemoryCapMB`, default 8192):

```powershell
# Reference cube avatar (RefCube.Build); -Shader puts that shader on the cube via a material.
./run-ref.ps1 -Unity <Unity.exe> -SdkBase <com.vrchat.base> -SdkAvatars <com.vrchat.avatars> `
  -ProjectDir <scratch project> -Out <dir> [-Shader 'Ref/Unlit' -Name ref-unlit]

# -Keywords enables keywords on the material, so shader_feature variants using them get built.
./run-ref.ps1 ... -Shader 'Ref/Keywords' -Name ref-keywords -Keywords '_FEAT_ON LOCF'

# What Unity feeds its shader compiler (preprocessed source per pass/stage/variant, platform
# defines): RefShaderDump.Dump.
./run-ref.ps1 ... -Shader 'Ref/Unlit' -Name dump-unlit -Method RefShaderDump.Dump
# Avatar reference (RefAvatar.Capture): imports a .unitypackage (extracted by the script, since
# AssetDatabase.ImportPackage is async in batchmode), renders the prefab in a fixed scene
# (rest-front.png, rest-face.png, clip-<i>-<k>.png at 0, 1/3, 2/3 of each clip) and writes
# humanoid.json: HumanPoseHandler ground truth (random, per-muscle and body poses) that
# `cargo run -p renderer --example humanoid_check` compares our humanoid solver against.
# Clips are sampled like the Animation window (AnimationMode; SampleAnimationClip ignores
# humanoid curves in the editor). Also writes materials.json (each renderer's materials and the
# shader Unity resolved, e.g. Hidden/InternalErrorShader for a missing one) and, for -Textures,
# tex-<name>.png: the texture as imported. It also shoots point-front.png and spot-front.png (one
# extra pixel light each) and shadow-front.png / shadow-face.png (soft directional shadows), with
# their setup in lights.json, and samples the clips through a PlayableGraph with foot IK off and
# on (humanoid.json "clips_ik"). -Graphics drops -nographics so the cameras can render.
./run-ref.ps1 ... -Method RefAvatar.Capture -Graphics -Package <pkg> -Prefab 'Assets/.../X.prefab' `
  -Clips 'Assets/a.anim;Assets/b.anim' [-Textures 'Assets/t.png'] -Out <dir>
```

```powershell
# How Unity compiles clip curves (RefClipRules.Run): clip-rules.json (dense/streamed/constant
# per synthetic clip), clip-samples.json (runtime values through a PlayableGraph) and
# clip-weighted.json + clip-weighted.unity3d (weighted-tangent curves: editor Evaluate, runtime
# values and the compiled clips; read the bundle with
# `cargo run -p unity-format --example inspect -- <bundle> --values 74 --all`), and
# clip-weighted/*.anim (each of those clips as the editor saved it).
./run-ref.ps1 ... -Method RefClipRules.Run -Out <dir>
```

`fixtures/unity-ref/clip-weighted/` holds four of those clips with their runtime samples as
`<clip>.tsv` (the raw floats from clip-weighted.json, one row per sample: t, editor Evaluate of
c.x, then the runtime c.x, c.y, d.x, e.x, r.xyzw), which `crates/import/tests/clip_compile.rs`
plays. Point `CLIP_COMPILE_DIR` at a full `<dir>/clip-weighted` (after converting its samples
the same way) to check all twelve.

```powershell
# How Unity binds curves (RefClipBindings.Run): clips on blend shapes, m_IsActive, m_Enabled,
# material properties, material swaps (object-reference curves), muscles and the humanoid
# root, Animator parameters and script fields (Assets/RefScripts/RefScriptTarget.cs), built into clip-bindings.unity3d, plus clip-bindings/*.anim as the editor saved them.
./run-ref.ps1 ... -Method RefClipBindings.Run -Out <dir>
```

`fixtures/unity-ref/clip-bindings/` holds those clips and the bundle (as `compiled.unity3d`);
`crates/import/tests/clip_build.rs` compiles them and compares every field with Unity's.

```powershell
# AnimatorControllers (RefControllers.Run): layers (override/additive, synced, masks), nested
# state machines with entry/exit/AnyState transitions, 1D/2D/direct blend trees, VRC state
# behaviours and an empty controller, built into controllers.unity3d, plus each
# .controller/.anim/.mask with its .meta.
./run-ref.ps1 ... -Method RefControllers.Run -Out <dir>
```

`fixtures/unity-ref/controllers/` holds those assets and the bundle (as `compiled.unity3d`);
`crates/import/tests/controller_build.rs` compiles each controller and compares every field
of the `ControllerConstant` (including `m_ControllerSize`) with Unity's.

```powershell
# What a user's Unity tools make of an avatar (RefTools.Build): runs the SDK's preprocess hooks
# on the prefab and writes <dir>/<name>.txt, one line per component. RefTools.Describe writes the
# same for a package as it is: run it on what our worker made and diff the two files.
# -Tools: unpacked packages, joined with ';'. Avatar Optimizer needs -Graphics.
./run-ref.ps1 ... -Method RefTools.Build -Graphics -Package <pkg> -Prefab 'Assets/Bot.prefab' `
  -Tools '<ndmf>;<modular avatar>' -Name <name> -Out <dir>
```

VRCFury only runs in a project that has a `Packages/com.vrcfury.temp/package.json`. Leave it out of
`-Tools` for a Modular Avatar run: a source checkout's version 0.0.0 stops Modular Avatar's build.
Delete the `__Generated` folder Unity writes into the ndmf package before running our worker on it.

Compare our renders with a capture (SSIM per shot, side-by-side `cmp-*.png`) and our humanoid
solver with its poses (per-bone rotation and hips position error):

```powershell
cargo run --release -p renderer --example reference -- <pkg> <prefab> <builtin_shaders dir> <capture dir> <out dir>
cargo run --release -p renderer --example humanoid_check -- <pkg> <prefab> <capture dir>/humanoid.json
```

Both switch the project to StandaloneWindows64 and linear color space, as VRChat projects use.
Reference shaders live in `template/Assets/RefShaders/`.
