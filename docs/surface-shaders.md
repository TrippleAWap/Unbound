# Surface shaders

`shaderlab::surface::expand` (`crates/shaderlab/src/surface.rs`) replaces each `CGPROGRAM`
block that has `#pragma surface` with the vertex/fragment passes Unity 2022.3's surface shader
generator writes, text for text. The builder expands before parsing, so a surface shader then
takes the normal compile path, and its Shader asset matches Unity's byte for byte. Anything the
fixtures don't cover is refused with an error, never guessed.

## How the expansion is built

Unity's own expansion of each reference shader in
`tools/unity-ref/template/Assets/RefShaders/RefSurface*.shader` is checked in as
`fixtures/unity-ref/shaders/ref-surface*.generated.shader` (the inspector's "Show generated
code" output, written by `RefShaderDump.DumpAllSurface` / `RefCube.Build`).

- **Pass bodies** come from templates in `crates/shaderlab/src/surface/<model>/<pass><mode>.txt`.
  They are cut from those fixtures by `tools/surface-templates/extract.py` (its docstring lists
  which fixture gives which file). `<model>` is the lighting model (`standard`, `lambert`).
  `<mode>` is empty, `_normal` (`surf` writes `o.Normal`), `_alpha` (`alpha:fade`) or
  `_cutout` (`alphatest:<prop>`). Non-texcoord `Input` members (vertex color, `worldPos`,
  `viewDir`) use `@COLOR…@`/`@INPUT…@` placeholders, only in the plain Standard set.
  Placeholders:

  | Placeholder | Filled with |
  | --- | --- |
  | `@LINE@` | line of `CGPROGRAM` − 2 |
  | `@SNIPPET@` | the program text, each `#pragma` commented out as `//#pragma` |
  | `@SURF@` | the surface function name |
  | `@PACKS@`, `@TEXST@`, `@XFORM@`, `@SURFIN@` | texcoord interpolators, `_ST` vectors, `TRANSFORM_TEX` lines and unpacking for the pass's texcoords |
  | `@UVINIT@` | `surfIN.uv<Tex>.x = 1.0;` for every `Input` texcoord |
  | `@R<n>@` | interpolator register: number of packs + n |
  | `@EMISSION@` | `c.rgb += o.Emission;` when `surf` writes Emission (forward base only) |
  | `@PACKS1@` | as `@PACKS@`, from TEXCOORD1 (shadow caster; `V2F_SHADOW_CASTER` takes 0) |
  | `@CUTOFF@` | the `alphatest:` property |
  | `@COLORDECL@`, `@COLORVERT@` | vertex color interpolator and its copy in the vertex shader |
  | `@INPUTINIT@` | `surfIN.<member>.x = 1.0;` for every non-texcoord `Input` member |
  | `@INPUTIN@` | the members this pass reads: computed `viewDir` (per pass), then copies in declaration order |

- **Pass list:** forward base, forward add, deferred, shadow caster (`addshadow` only), meta.
  `alpha:fade` drops deferred, adds `ZWrite Off ColorMask RGB` at subshader level and alpha
  blend states, switches the light sets to `multi_compile_fwdbasealpha noshadow` and
  `… noshadow`, and defines `_ALPHABLEND_ON 1` in the forward passes. Without
  `fullforwardshadows` the forward add pass uses `multi_compile_fwdadd`. Each pass has one body
  per instancing variant (forward add: only the non-instanced one).
- **Analysis comment** ahead of each body: per-pixel normal and tangent-to-world = `surf` writes
  Normal; emission = writes Emission; view direction for lighting = Standard; "reads from
  normal" = deferred without a per-pixel normal.
- **Texcoords per pass:** a small dependency analysis of `surf` (straight-line assignments
  through local variables) gives, for each output field, the `Input` texcoords it reads. Forward
  and deferred passes read all of them, meta only those feeding Albedo and Emission, an opaque
  shadow caster none; forward add ignores Emission; `alphatest` makes every pass read Alpha.
  Texcoords are packed two per `float4` in `Input` order.
- **`alphatest:<prop>`** adds `ColorMask RGB` to both forward passes and a `clip` after `surf`
  in every pass (`_cutout` templates). **`vertex:<f>`** adds `<f> (v);` after
  `UNITY_INITIALIZE_VERTEX_OUTPUT_STEREO(o);` and a `// vertex modifier` analysis line.

A deferred pass reading `viewDir` loses the `DIRLIGHTMAP_OFF` guards around its view
direction interpolator.

Not yet: `Input` screen position/`worldNormal`/`worldRefl`/`facing`, custom lighting models,
`vertex:` with an `Input` output, `finalcolor:`, `decal:`, combinations of the modes.

## Compile-side rules found with surface fixtures

- Variants with `STEREO_INSTANCING_ON` compile at target 3.5 (`SHADER_TARGET` 35): visible
  in Ref/SurfaceNoTarget, whose `#if SHADER_TARGET >= 30` interpolators appear only there.
- `UNITY_PASS_<LIGHTMODE>` is defined per pass, and passes with keyword sets get the
  off-keyword `static const int` preamble (docs/formats/unity-shader.md).

## Adding a feature

1. Write a reference shader that differs from `RefSurface.shader` in one feature.
2. Run `run-ref.ps1 -Method RefShaderDump.DumpAllSurface` (generated code) and
   `-Method RefCube.BuildAll -Shaders ...` (built Shader objects); copy the outputs to
   `fixtures/unity-ref/shaders`.
3. Diff the generated code against an existing fixture. Extract new templates with
   `extract.py` if the bodies differ, and teach `surface.rs` the rest.
4. Add the shader to `crates/shaderlab/tests/surface.rs` (text) and
   `crates/builder/tests/shader_fixtures.rs` (compiled asset).
