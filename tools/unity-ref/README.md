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
# -Graphics drops -nographics so the cameras can render.
./run-ref.ps1 ... -Method RefAvatar.Capture -Graphics -Package <pkg> -Prefab 'Assets/.../X.prefab' `
  -Clips 'Assets/a.anim;Assets/b.anim' -Out <dir>
```

Both switch the project to StandaloneWindows64 and linear color space, as VRChat projects use.
Reference shaders live in `template/Assets/RefShaders/`.
