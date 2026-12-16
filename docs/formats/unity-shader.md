# Unity shader platform blob (2022.3, d3d11)

The compiled-program storage of a Unity 2022.3 `Shader` object (class 48) for the d3d11
platform: `Shader.compressedBlob` holds, per platform, LZ4-compressed segments; a decompressed
segment is the **platform blob** documented here. It is an entry table of compiled programs
(one per stage and keyword variant) and per-variant parameter records. The blob indices are
referenced from the `SerializedShader` parsed form (`m_PlayerSubPrograms[].m_BlobIndex`,
`m_ParameterBlobIndices`), which is TypeTree data (its layout is the Shader tree in the type
dump); the rules Unity follows to fill it from a `.shader` file are in *Parsed form* below.
Also documented: the DXBC container pieces `shader-compiler` reads (chunk table, signatures,
STAT, RDEF), and how Unity produces the stored DXBC. Out of scope: other graphics APIs and the
LZ4 framing (plain LZ4 block, see `unity-assetbundle.md`; Unity compresses shader blobs with
LZ4HC level 9, which `lz4_flex` does not produce, so our compressed bytes differ).

### Parsed form

`crates/builder/src/shader.rs` reproduces Unity's `m_ParsedForm` for the seven reference
shaders field for field (one of them is Unity's own generated code for the Ref/Surface surface
shader), and the whole Shader object byte for byte once Unity's editor hash,
`gpuProgramID` and LZ4HC bytes are put in (`crates/builder/tests/shader_fixtures.rs`). Rules:

- Properties: type per `enum ShaderPropertyType`; recognised flag attributes become
  `enum ShaderPropertyFlags` bits and are dropped from `m_Attributes`; other attributes keep
  their text (`Enum(UnityEngine.Rendering.CullMode)`). `m_DefValue` = default (Float/Int),
  `[default, min, max, 0]` (Range), 4 values (Color/Vector), the int's bits (Integer).
  Non-texture `m_DefTexture` = `("", 1)`.
- Tags are maps sorted by byte order. Keys `LightMode`, `Queue`, `IgnoreProjector`,
  `ForceNoShadowCasting` are uppercased; `LightMode`'s value is uppercased; the values of
  `IgnoreProjector`, `ForceNoShadowCasting` and `DisableBatching` are lowercased; other tags
  are kept as written. Each pass's `m_State.m_Tags` = subshader tags + pass tags; the pass's
  own `m_Tags` stays empty. A pass using `multi_compile_fwdbase`,
  `multi_compile_fwdadd_fullshadows` or `multi_compile_shadowcaster` without the `noshadow`
  option also gets `SHADOWSUPPORT=true` (Ref/KeywordsMix: also without a ShadowCaster pass in
  the subshader; Ref/SurfaceAlpha: not with `noshadow`).
- Passes with `LightMode=Meta` are stripped, but their keywords still enter `m_KeywordNames`
  (Ref/Surface: `EDITOR_VISUALIZATION`). The pass name goes to `m_State.m_Name`.
- `m_State`: defaults are blend One/Zero, colMask 15, zClip 1, zTest 4 (LEqual), zWrite 1,
  culling 2 (Back), stencil comp 8 (Always), masks 255. Subshader commands apply first, then
  the pass's. `[_Prop]` arguments store `name=_Prop, val=0`. `Blend`/`BlendOp` without an
  alpha part copy the color part. `Blend N …`/`ColorMask m N` set `rtBlendN` and
  `rtSeparateBlend`. `Stencil { Comp/Pass/Fail/ZFail }` fill `stencilOp`; the `…Front`/`…Back`
  forms fill `stencilOpFront`/`stencilOpBack`.
- `m_ShaderRequirements` by `#pragma target`: 2.5 → 33, 3.0 → 227, 3.5/4.0 → 4075,
  4.5/5.0 → 1101803. Variants with `SHADOWS_SCREEN` or `SHADOWS_SOFT` are compiled at
  target 3.0 or higher, and `STEREO_INSTANCING_ON` variants at 3.5 or higher (`SHADER_TARGET`
  35, requirements 4075; Ref/SurfaceNoTarget's `#if SHADER_TARGET >= 30` interpolators show
  it).
- `Fallback "<name>"`: `m_ParsedForm.m_FallbackName` = the name as written; the top-level
  `m_Dependencies` = PPtrs to the fallback shader and its own fallback chain. Unity resolves
  the name to the exact shader name or `Legacy Shaders/<name>`; a Legacy shader stays in
  `Resources/unity_builtin_extra` (Ref/FallbackDiffuse: `[(1, 7), (1, 6)]`, Diffuse →
  VertexLit, with unity_builtin_extra listed before unity default resources in the
  externals). The chain's keywords that the shader lacks are appended to `m_KeywordNames`
  as global keywords, in an order that is not the fallback's own (see Open questions). Path
  IDs, chains and keywords: `crates/builder/src/builtin_shaders/table.rs`. `Fallback Off`
  sets `m_DisableNoSubshadersMessage` (Ref/FallbackOff). A non-Legacy fallback (Standard, a project shader) and
  `Dependency "<name>" = "<shader>"` make Unity compile that shader into the bundle as
  another Shader object (Ref/FallbackStandard, Ref/FallbackCustom: `m_ParsedForm.
  m_Dependencies = [{from, to}]`); not supported yet.
- `m_NameIndices` (sorted map) numbers the names of the stage's common parameters in first-use
  order: vertex then fragment; per stage textures, all cbuffer names, each cbuffer's vectors
  then matrices, then cbuffer bindings. Non-common parameters get no name. A cbuffer in every
  variant but without a common variable is not listed (only its binding may be).

### Keywords and variants

`crates/builder/src/shader_keywords.rs` enumerates a pass's variants as Unity does for a
d3d11 player build of a VR project (fixtures Ref/Keywords, Ref/KeywordsMix, Standard):

- `m_KeywordNames` starts with the four stereo keywords. Every shader declares them, and d3d11
  compiles (none), `STEREO_INSTANCING_ON` (0) and `UNITY_SINGLE_PASS_STEREO` (1). Then come
  keywords in first-seen order: pass by pass, vertex stage then fragment stage, sets in
  processing order. `m_KeywordFlags` is 1 for `_local` keywords, else 0.
- Processing order of a stage's sets: stage-specific sets (`_vertex`, `_fragment`, any kind),
  then global `multi_compile` (including `multi_compile_fog`/`_instancing`), then
  `shader_feature` and `_local` sets, then built-in lighting sets (`multi_compile_fwdbase`,
  ...). Within each group, declaration order applies. [uncertain] the grouping fits all three
  fixtures; it is not proven.
- `m_SerializedKeywordStateMask` of a stage lists every keyword that the stage's sets declare,
  ascending. This includes stripped ones and `shader_feature` keywords no material uses.
- Variant order (first = outermost):
  - Outer: the user `multi_compile` sets.
  - Inner block: the built-in lighting sets, then one dimension of `shader_feature`
    combinations ordered [material combinations..., default]. The inner block is counted from
    the all-default state and wraps back to it. With a lighting set this rotates the order
    (Ref/KeywordsMix); without one it gives default then material.
  - Innermost: stereo.
  - A material combination takes, per `shader_feature` set, the keyword the material enables,
    else the set's first one (`_` = none). Ref/KeywordsMix `shader_feature SFC SFD` compiles
    `SFC` everywhere.
- `m_KeywordIndices` are ascending indices. The blob's `ShaderProgramEntry.keywords` are the
  same keywords sorted by byte value (`_` after uppercase letters).
- Built-in sets after Unity's default build stripping (no lightmaps, fog or instancing in
  use):
  - `multi_compile_fog` and `_instancing` declare their keywords but compile only the none
    variant; `_instancing` sets `m_HasInstancingVariant`.
  - `multi_compile_fwdbase` keeps `DIRECTIONAL` × {`LIGHTPROBE_SH`} × {`SHADOWS_SCREEN`}, plus
    × {`VERTEXLIGHT_ON`} in the vertex stage only.
  - `multi_compile_fwdadd_fullshadows` keeps 13 fixed combinations.
  - `multi_compile_fwdadd`, and `multi_compile_fwdadd_fullshadows noshadow`, declare `POINT
    DIRECTIONAL SPOT POINT_COOKIE DIRECTIONAL_COOKIE` and keep each alone, in that order
    (Ref/SurfaceLambert, Ref/SurfaceAlpha).
  - `multi_compile_fwdbasealpha noshadow` declares `DIRECTIONAL LIGHTPROBE_SH
    DYNAMICLIGHTMAP_ON LIGHTMAP_ON LIGHTMAP_SHADOW_MIXING DIRLIGHTMAP_COMBINED` (+
    `VERTEXLIGHT_ON` in the vertex stage) and keeps `DIRECTIONAL`, `DIRECTIONAL LIGHTPROBE_SH`
    (+ `DIRECTIONAL LIGHTPROBE_SH VERTEXLIGHT_ON` in the vertex stage) (Ref/SurfaceAlpha).
  - `multi_compile_shadowcaster` keeps `SHADOWS_DEPTH` and `SHADOWS_CUBE`.
  - `multi_compile_prepassfinal` keeps {none, `LIGHTPROBE_SH`} × {none, `UNITY_HDR_ON`},
    `LIGHTPROBE_SH` innermost.
- `#pragma skip_variants K...` removes the keywords from the stage (state mask included) and
  every variant using them; skipping `INSTANCING_ON` clears `m_HasInstancingVariant`.

Ground truth: Unity 2022.3.22f1 builds of `tools/unity-ref/template/Assets/RefShaders/*.shader`
(fixtures `fixtures/unity-ref/shaders/*.d3d11.blob`), plus Unity's own Standard shader from the
reference cube bundle. Every entry of the fixtures decodes and re-encodes byte for byte
(`crates/shader-compiler/tests/unity_fixtures.rs`). Older layouts (parameters inline in program
entries, pre-2021.2) come from uTinyRipper's `ShaderSubProgram.cs`
(https://github.com/mafaca/UtinyRipper) and are not used here.

## Conventions

Little-endian throughout. Integers are two's complement. `AlignedString` = `i32 len` + `len`
bytes UTF-8 + zero padding to a multiple of 4 (measured from the entry start; every entry
starts 4-aligned). `ByteArray` is the same with raw bytes. Counts are `i32`. Offsets in the
entry table are from the start of the blob. DXBC offsets are from the start of the container
(chunk table) or of the chunk's data (inside RDEF and signatures).

How Unity makes the stored DXBC (reproduced byte for byte, checksum included, by
`crates/shader-compiler/src/unity.rs`): for `CGPROGRAM`, source = `#include "HLSLSupport.cginc"`,
`#include "UnityShaderVariables.cginc"`, `#include "UnityShaderUtilities.cginc"`, then the
program (CGINCLUDE text first). Defines: the graphics-tier set (`UNITY_ENABLE_REFLECTION_BUFFERS`,
`UNITY_USE_DITHER_MASK_FOR_ALPHABLENDED_SHADOWS`, `UNITY_PBS_USE_BRDF1`,
`UNITY_SPECCUBE_BOX_PROJECTION`, `UNITY_SPECCUBE_BLENDING`, `UNITY_ENABLE_DETAIL_NORMALMAP`,
`SHADER_API_DESKTOP`, `UNITY_LIGHT_PROBE_PROXY_VOLUME`, `UNITY_LIGHTMAP_FULL_HDR`; plus
`UNITY_COLORSPACE_GAMMA` in gamma projects), `SHADER_API_D3D11`, `UNITY_VERSION=202203`,
`SHADER_TARGET=<target×10>`, `SHADER_STAGE_<STAGE>`, `UNITY_PASS_<LIGHTMODE>` for passes with a
LightMode tag (FORWARDBASE, FORWARDADD, DEFERRED, SHADOWCASTER, META, PREPASSBASE, PREPASSFINAL;
the generated code never defines it itself), and the variant's keywords. For a pass with
keyword sets, the source starts with `static const int <K> = 0;` for each keyword the stage
declares that is off in the variant (keyword-index order, stereo keywords never), then for the
platform keywords that are off (`UNITY_NO_DXT5nm` ... `UNITY_UNIFIED_SHADER_PRECISION_MODEL`,
`crates/shader-compiler/src/unity.rs`). These unused constants change FXC's output: without
them one Ref/Surface variant reassociates an add. FXC
(`D3DCompile`, profile `vs_4_0`/`ps_4_0` below target 4.5) with only
`D3DCOMPILE_ENABLE_BACKWARDS_COMPATIBILITY`, then `D3DStripShader(0xF)`, which leaves ISGN, OSGN
and SHDR/SHEX. Windows' `d3dcompiler_47.dll` 10.0.26100 gives the same bytes as the 10.0.18362
copy Unity ships.

## Overview

```
Shader.compressedBlob[platform][segment]  --LZ4-->  platform blob
├── i32 entry_count
├── ShaderBlobEntryRef[entry_count]          (offset, length, segment)
└── entries, back to back
    ├── ShaderProgramEntry   compiled program of one stage + keyword set
    │   ├── header: version, ShaderGpuProgramType, stats, keywords
    │   ├── ByteArray code = D3D11ProgramHeader + DXBC (ISGN, OSGN, SHDR|SHEX)
    │   └── bind channels (vertex inputs)
    └── ShaderParamEntry     parameters of one variant that are not common to all variants
        ├── ShaderParamGroup[]   "" (globals) first, then one per cbuffer
        └── ShaderBindingParam[] textures, cbuffer bindings, buffers, UAVs, samplers
```

## Enums

### enum ShaderGpuProgramType
Source: `crates/shader-compiler/src/blob.rs:9`.

```cpp
enum class ShaderGpuProgramType : i32 {
    DX11VertexSM40   = 15, // vs_4_0 (targets below 4.5)
    DX11VertexSM50   = 16, // vs_5_0
    DX11PixelSM40    = 17, // ps_4_0
    DX11PixelSM50    = 18, // ps_5_0
    DX11GeometrySM40 = 19, // [uncertain] from AssetRipper's enum, not seen in a fixture
    DX11GeometrySM50 = 20, // [uncertain] as above
    DX11HullSM50     = 21, // [uncertain] as above
    DX11DomainSM50   = 22, // [uncertain] as above
};
```

### enum ShaderParamType
Source: `crates/shader-compiler/src/blob.rs:56`.

```cpp
enum class ShaderParamType : i32 {
    Float = 0, // float and half (FXC reflects half as float with backwards compatibility)
    Int   = 1, // int and uint (seen: _Count in Ref/Inputs, uint _Bits in Ref/Stats)
    Bool  = 2, // [uncertain] from uTinyRipper's ShaderParamType
    Half  = 3, // [uncertain] as above
    Short = 4, // [uncertain] as above
    UInt  = 5, // [uncertain] as above; Unity writes uint globals as Int
};
```

### enum ShaderBindingKind
Source: `crates/shader-compiler/src/blob.rs:101`.

```cpp
enum class ShaderBindingKind : i32 {
    Texture        = 0, // followed by texture_extra
    ConstantBuffer = 1, // index = cbuffer register (b#)
    Buffer         = 2, // [uncertain] from uTinyRipper, not seen in a fixture
    UAV            = 3, // [uncertain] as above
    Sampler        = 4, // inline sampler state: name "", index = s# register, extra = InlineSamplerState (Ref/InlineSampler)
};
```

### enum ShaderChannel
Source: `crates/shader-compiler/src/blob.rs:42`.

Bind-channel source, one bit each in `source_map`. Seen in Ref/Inputs (every semantic read).

```cpp
enum class ShaderChannel : u32 {
    Vertex    = 0,  // POSITION
    Normal    = 1,  // NORMAL
    Tangent   = 2,  // TANGENT
    Color     = 3,  // COLOR
    TexCoord0 = 4,  // TEXCOORD0; TEXCOORDn = 4 + n up to TEXCOORD7 = 11
};
```

### enum ShaderVertexComponent
Source: `crates/shader-compiler/src/blob.rs:42`.

Bind-channel target. Seen in Ref/Inputs; differs from AssetRipper's `VertexComponent` (which has
Color = 1, Normal = 2).

```cpp
enum class ShaderVertexComponent : u32 {
    Vertex    = 0,  // POSITION
    Normal    = 1,  // NORMAL
    Tangent   = 2,  // TANGENT
    Color     = 3,  // COLOR
    Unknown4  = 4,  // TODO never seen as a target
    TexCoord0 = 5,  // TEXCOORD0; TEXCOORDn = 5 + n up to TEXCOORD7 = 12
};
```

### enum ShaderPropertyType
Source: `crates/builder/src/shader.rs:71`.

`m_Props[].m_Type` in the parsed form (Ref/State fixture).

```cpp
enum class ShaderPropertyType : i32 {
    Color   = 0,
    Vector  = 1,
    Float   = 2, // also the legacy `Int` property
    Range   = 3,
    Texture = 4,
    Int     = 5, // `Integer` property; default stored as the int's bit pattern
};
```

### enum ShaderPropertyFlags
Source: `crates/builder/src/shader.rs:71`.

`m_Props[].m_Flags`, from attributes (Ref/State fixture).

```cpp
enum class ShaderPropertyFlags : i32 {
    HideInInspector          = 0x001,
    PerRendererData          = 0x002,
    NoScaleOffset            = 0x004,
    Normal                   = 0x008,
    HDR                      = 0x010,
    Gamma                    = 0x020,
    NonModifiableTextureData = 0x040,
    MainTexture              = 0x080,
    MainColor                = 0x100,
};
```

## Structures

### struct ShaderBlobEntryRef
Source: `crates/shader-compiler/src/blob.rs:376`.

```cpp
struct ShaderBlobEntryRef { // size: 12
    lei32 offset;  // 0x00  from blob start
    lei32 length;  // 0x04
    lei32 segment; // 0x08  0 in every fixture; other values are rejected
};

struct ShaderPlatformBlob {
    lei32 entry_count;                                   // 0x00
    VAR(ShaderBlobEntryRef, entries, entry_count);
    VAR(u8, entry_data, "entries back to back, in table order");
};
```

### struct ShaderAlignedString
Source: `crates/shader-compiler/src/blob.rs:177`.

```cpp
struct ShaderAlignedString {
    lei32 length;                 // 0x00
    VAR(u8, utf8, length);
    ALIGN(4);
};
```

### struct D3D11ProgramHeader
Source: `crates/shader-compiler/src/blob.rs:39`.

The first 38 bytes of a d3d11 program's `code`; the DXBC follows. The first 6 bytes match
uTinyRipper's `DXDataHeader` (where the first byte was 1); the 32 extra bytes are new.

```cpp
struct D3D11ProgramHeader { // size: 38
    u8 format;            // 0x00  2 in 2022.3
    u8 textures;          // 0x01  RDEF texture bindings (Ref/Stats pass 3 fragment: 3)
    u8 constant_buffers;  // 0x02  cbuffer bindings (Ref/Unlit vertex: 2, single-pass-stereo: 3)
    u8 samplers;          // 0x03  RDEF sampler bindings, paired with a texture or not
    u8 uavs;              // 0x04
    u8 gs_input_primitive;// 0x05  0 outside geometry shaders
    u8 extra[32];         // 0x06  TODO all zero in every fixture; meaning unknown
};
```

### struct ShaderBindChannel
Source: `crates/shader-compiler/src/blob.rs:42`.

```cpp
struct ShaderBindChannel { // size: 8
    ShaderChannel source;         // 0x00
    ShaderVertexComponent target; // 0x04
};
```

### struct ShaderProgramEntry
Source: `crates/shader-compiler/src/blob.rs:270`.

```cpp
struct ShaderProgramEntry {
    lei32 version;                   // 0x00  202012090
    ShaderGpuProgramType type;       // 0x04
    lei32 stats_alu;                 // 0x08  STAT float + int + uint instructions
    lei32 stats_tex;                 // 0x0C  STAT TextureNormalInstructions (sample only)
    lei32 stats_flow;                // 0x10  STAT static + dynamic flow control - 1 (the ret)
    lei32 stats_temp_registers;      // 0x14  STAT TempRegisterCount
    lei32 keyword_count;             // 0x18
    VAR(ShaderAlignedString, keywords, keyword_count);
    lei32 code_length;
    VAR(u8, code, code_length);      // D3D11ProgramHeader + DXBC
    ALIGN(4);
    lei32 source_map;                // bit per ShaderChannel declared in ISGN (vertex only)
    lei32 channel_count;
    VAR(ShaderBindChannel, channels, channel_count); // inputs the shader reads (ISGN rw mask != 0)
};
```

### struct ShaderNumericParam
Source: `crates/shader-compiler/src/blob.rs:51`.

```cpp
struct ShaderNumericParam {
    ShaderAlignedString name;
    VAR(ShaderParamType, type);
    VAR(lei32, rows);          // 4 for float4x4, 1 for vectors and scalars
    VAR(lei32, columns);       // 4 for float4, 1 for scalars
    VAR(lei32, is_matrix);     // 1 = matrix
    VAR(lei32, array_size);    // 0 = not an array
    VAR(lei32, offset);        // byte offset in the cbuffer
};
```

### struct ShaderStructParam
Source: `crates/shader-compiler/src/blob.rs:70`.

```cpp
struct ShaderStructParam { // TODO not seen in a fixture; layout from uTinyRipper
    ShaderAlignedString name;
    VAR(lei32, offset);
    VAR(lei32, array_size);
    VAR(lei32, struct_size);
    VAR(lei32, member_count);
    VAR(ShaderNumericParam, members, member_count);
};
```

### struct ShaderParamGroup
Source: `crates/shader-compiler/src/blob.rs:85`.

```cpp
struct ShaderParamGroup {
    ShaderAlignedString name;   // "" for the first group, then cbuffer names
    VAR(lei32, used_size);      // cbuffer byte size (0 for the first group)
    VAR(lei32, param_count);
    VAR(ShaderNumericParam, params, param_count);   // only params not in m_CommonParameters
    VAR(lei32, struct_count);
    VAR(ShaderStructParam, structs, struct_count);
};
```

### struct ShaderBindingParam
Source: `crates/shader-compiler/src/blob.rs:98`.

```cpp
struct ShaderBindingParam {
    ShaderAlignedString name;
    VAR(ShaderBindingKind, kind);
    VAR(lei32, index);          // register
    VAR(lei32, extra);          // texture: register of the sampler named like it or "sampler"+name, else -1; sampler: InlineSamplerState; others 0
    VAR(le32, texture_extra, "kind == Texture: (TextureDimension << 1) | multisampled; 2D 4, 3D 6, Cube 8, 2DArray 10");
};
```

### struct InlineSamplerState
Source: `crates/shader-compiler/src/entries.rs:168`.

A sampler that matches no texture (`sampler<Tex>` or the texture's own name) is an inline sampler
state: its name, split at `_` and read case-insensitively, gives the state. Words: `point`,
`linear`, `trilinear` (filter); `repeat`, `clamp`, `mirror`, `mirroronce` (all axes), or with a
`u`/`v`/`w` suffix for one axis (`clampU_mirrorV`); `compare`; `aniso2/4/8/16`. Other words are
ignored (`sampler_LTCGI_trilinear_clamp_sampler` is trilinear clamp). The name itself is not
stored anywhere. The same value is `m_Samplers[].sampler` in the parsed form's
`m_CommonParameters` (with `bindPoint` = register). Seen in Ref/InlineSampler: point_clamp 84,
linear_repeat 1, trilinear_clamp 86, point_repeat 0, linear_clampU_mirrorV 37,
trilinear_mirroronce_aniso8 1790, linear_clamp_compare 341. Bits numbered from the LSB.

```cpp
struct InlineSamplerState { // size: 4
    u32 filter     : 2;  // bits 0..1    0 point, 1 linear, 2 trilinear
    u32 wrap_u     : 2;  // bits 2..3    0 repeat, 1 clamp, 2 mirror, 3 mirroronce
    u32 wrap_v     : 2;  // bits 4..5    as wrap_u
    u32 wrap_w     : 2;  // bits 6..7    as wrap_u
    u32 compare    : 1;  // bit 8        comparison sampler
    u32 aniso_log2 : 4;  // bits 9..12   log2(anisoN), 0 without; [uncertain] field width, only aniso8 seen
    u32 unused     : 19; // bits 13..31  zero in every fixture
};
```

### struct ShaderParamEntry
Source: `crates/shader-compiler/src/blob.rs:270`.

The parameters of one variant that are not common to every variant of the stage (common ones
live in the parsed form's `m_CommonParameters`). Every cbuffer the variant binds gets a group
(RDEF cbuffer order), even with no params left. A parameter or binding is common when every
variant of the stage has an identical one.

Order, reproduced byte for byte for the three reference shaders (`blob_matches_unity`): a
group's params are the variant's used scalar/vector variables, then its matrices, each list in
offset order with the common ones removed by **swap-remove** (walk the list; a common element is
replaced by the current last one, which is checked next). Bindings are the textures, then the
cbuffer bindings, then the inline samplers (Ref/InlineSampler, where only samplers are left),
each in register order with the same swap-remove. Standard's
`UnityLighting [unity_SHAb, unity_SHAr, unity_SHAg]` and Ref/Inputs' single-pass-stereo
`[UnityStereoEyeIndex, UnityStereoGlobals]` show the effect.

Entry order: for each pass, for each stage, every variant's parameter entry, then every
variant's program entry. An entry identical to an earlier one anywhere in the blob is not
written again; the earlier index is reused. Seen: Ref/Unlit's three fragment variants all point
at entry 6, Ref/Stats' passes 2–5 reuse pass 1's vertex programs, and Standard's
ShadowCaster pass reuses ForwardBase's vertex parameter entries.

```cpp
struct ShaderParamEntry {
    lei32 version;                // 0x00  202012090
    lei32 group_count;            // 0x04  a small count; program entries have a program type here
    VAR(ShaderParamGroup, groups, group_count);
    VAR(lei32, binding_count);
    VAR(ShaderBindingParam, bindings, binding_count); // only bindings not in m_CommonParameters
};
```

### struct DxbcHeader
Source: `crates/shader-compiler/src/dxbc.rs:35`.

```cpp
struct DxbcHeader { // size: 32
    u8    magic[4];     // 0x00  "DXBC"
    u8    checksum[16]; // 0x04  computed by FXC/D3DStripShader
    le32 one;          // 0x14  1
    le32 total_size;   // 0x18  whole container
    le32 chunk_count;  // 0x1C
};

struct DxbcContainer {
    DxbcHeader header;                              // 0x00
    VAR(le32, chunk_offsets, header.chunk_count);  // from container start
};

struct DxbcChunk {
    u8    fourcc[4];   // 0x00  ISGN, OSGN, SHDR, SHEX, RDEF, STAT, ...
    le32 size;        // 0x04  data bytes after this header
    VAR(u8, data, size);
};
```

### struct DxbcSignatureElement
Source: `crates/shader-compiler/src/dxbc.rs:122`.

```cpp
struct DxbcSignatureElement { // size: 24
    le32 name_offset;     // 0x00  from chunk data start
    le32 semantic_index;  // 0x04
    le32 system_value;    // 0x08  D3D_NAME
    le32 component_type;  // 0x0C  D3D_REGISTER_COMPONENT_TYPE
    le32 register_index;  // 0x10
    u8    mask;            // 0x14
    u8    rw_mask;         // 0x15  inputs: components read
    u8    pad[2];          // 0x16
};

struct DxbcSignature {
    le32 count;          // 0x00
    le32 eight;          // 0x04  8
    VAR(DxbcSignatureElement, elements, count);
};
```

### struct DxbcStat
Source: `crates/shader-compiler/src/dxbc.rs:87`.

The STAT chunk of the unstripped DXBC: `D3D11_SHADER_DESC` counters, one `le32` each. Only the
words Unity's program stats use are named; field names follow `D3D11_SHADER_DESC`.

```cpp
struct DxbcStat {
    le32 instruction_count;        // 0x00
    le32 temp_register_count;      // 0x04  -> stats_temp_registers
    le32 def_count;                // 0x08
    le32 dcl_count;                // 0x0C
    le32 float_instruction_count;  // 0x10  -> stats_alu
    le32 int_instruction_count;    // 0x14  -> stats_alu
    le32 uint_instruction_count;   // 0x18  -> stats_alu
    le32 static_flow_control_count;  // 0x1C  includes the final ret -> stats_flow
    le32 dynamic_flow_control_count; // 0x20  -> stats_flow
    le32 macro_instruction_count;  // 0x24
    le32 temp_array_count;         // 0x28
    le32 array_instruction_count;  // 0x2C
    le32 cut_instruction_count;    // 0x30
    le32 emit_instruction_count;   // 0x34
    le32 texture_normal_instructions; // 0x38  -> stats_tex
    le32 texture_load_instructions;   // 0x3C  not in stats_tex (Ref/Stats pass 3)
    le32 texture_comp_instructions;   // 0x40  not in stats_tex
    le32 texture_bias_instructions;   // 0x44  not in stats_tex
    le32 texture_gradient_instructions; // 0x48  not in stats_tex
    le32 mov_instruction_count;    // 0x4C  not in stats_alu
    le32 movc_instruction_count;   // 0x50  not in stats_alu
    le32 conversion_instruction_count; // 0x54  not in stats_alu
    VAR(le32, rest, "to chunk end; unused");
};
```

### struct DxbcRdefHeader
Source: `crates/shader-compiler/src/dxbc.rs:287`.

```cpp
struct DxbcRdefHeader { // size: 28
    le32 cbuffer_count;   // 0x00
    le32 cbuffer_offset;  // 0x04
    le32 binding_count;   // 0x08
    le32 binding_offset;  // 0x0C
    u8    minor;           // 0x10
    u8    major;           // 0x11
    le16 program_type;    // 0x12  0xFFFF pixel, 0xFFFE vertex
    le32 flags;           // 0x14
    le32 creator_offset;  // 0x18
};

struct DxbcRdefBinding { // size: 32
    le32 name_offset;  // 0x00
    le32 input_type;   // 0x04  0 cbuffer, 1 tbuffer, 2 texture, 3 sampler
    le32 return_type;  // 0x08
    le32 dimension;    // 0x0C
    le32 num_samples;  // 0x10
    le32 bind_point;   // 0x14
    le32 bind_count;   // 0x18
    le32 flags;        // 0x1C
};

struct DxbcRdefCbuffer { // size: 24
    le32 name_offset;      // 0x00
    le32 variable_count;   // 0x04
    le32 variable_offset;  // 0x08
    le32 size;             // 0x0C
    le32 flags;            // 0x10
    le32 kind;             // 0x14
};

struct DxbcRdefVariable { // size: 24
    le32 name_offset;     // 0x00
    le32 start_offset;    // 0x04
    le32 size;            // 0x08
    le32 flags;           // 0x0C  0x2 = used
    le32 type_offset;     // 0x10
    le32 default_offset;  // 0x14
};

struct DxbcRdefVariable50 { // size: 40
    DxbcRdefVariable base;  // 0x00
    le32 start_texture;    // 0x18
    le32 texture_size;     // 0x1C
    le32 start_sampler;    // 0x20
    le32 sampler_size;     // 0x24
};

struct DxbcRdefType { // size: 16
    le16 var_class;      // 0x00  0 scalar, 1 vector, 2 matrix rows, 3 matrix columns, 5 struct
    le16 var_type;       // 0x02  1 bool, 2 int, 3 float, 19 uint
    le16 rows;           // 0x04
    le16 columns;        // 0x06
    le16 elements;       // 0x08
    le16 member_count;   // 0x0A
    le32 member_offset;  // 0x0C  -> member_count × (name_offset, type_offset, offset)
};
```

## Worked example

`fixtures/unity-ref/shaders/ref-unlit.d3d11.blob` (Ref/Unlit, 3648 bytes, 10 entries). Start of
the entry table:

```
0000  0a 00 00 00                                     entry_count = 10
0004  7c 00 00 00 a4 00 00 00 00 00 00 00             entry 0: offset 0x7c, 164 bytes (vertex params, no keywords)
0010  20 01 00 00 b0 00 00 00 00 00 00 00             entry 1: offset 0x120, 176 bytes
0004 + 12*n ...                                       entries 2..9
```

Entry 6, the fragment parameter entry shared by all three fragment variants (52 bytes at 0xac0):

```
0ac0  ba 75 0a 0c        version 202012090
0ac4  02 00 00 00        group_count 2
0ac8  00 00 00 00        group 0 name "" (length 0)
0acc  00 00 00 00        used_size 0
0ad0  00 00 00 00        param_count 0
0ad4  00 00 00 00        struct_count 0
0ad8  08 00 00 00 24 47 6c 6f 62 61 6c 73   group 1 name "$Globals"
0ae4  30 00 00 00        used_size 48
0ae8  00 00 00 00        param_count 0 (_Color is in m_CommonParameters)
0aec  00 00 00 00        struct_count 0
0af0  00 00 00 00        binding_count 0
```

Entry 7, the fragment program without keywords (264 bytes at 0xaf4), up to the DXBC:

```
0af4  ba 75 0a 0c        version 202012090
0af8  11 00 00 00        type 17 = DX11PixelSM40
0afc  00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00   stats alu 0, tex 0, flow 0, temp 0
0b0c  00 00 00 00        keyword_count 0
0b10  de 00 00 00        code_length 222 = 38 + 184 bytes DXBC
0b14  02 00 01 00 00 00  D3D11ProgramHeader: format 2, 0 textures, 1 cbuffer, 0 samplers, 0 uavs, prim 0
0b1a  00 × 32            extra
0b3a  44 58 42 43 ...    "DXBC" (184 bytes; ISGN, OSGN, SHDR)
      .. 2 bytes padding to 0x0bf4
0bf4  00 00 00 00        source_map 0 (fragment)
0bf8  00 00 00 00        channel_count 0
```

## Implementation map

| Type | Code |
|------|------|
| `ShaderPlatformBlob`, `ShaderBlobEntryRef` | `crates/shader-compiler/src/blob.rs:359` (encode), `:376` (decode) |
| `ShaderProgramEntry`, `D3D11ProgramHeader`, `ShaderBindChannel` | `crates/shader-compiler/src/blob.rs:207` (encode), `:270` (decode) |
| `ShaderParamEntry` and its parts | `crates/shader-compiler/src/blob.rs:207`, `:270` |
| `DxbcHeader`, `DxbcChunk` | `crates/shader-compiler/src/dxbc.rs:35` |
| `DxbcSignature` | `crates/shader-compiler/src/dxbc.rs:122` |
| `DxbcStat` | `crates/shader-compiler/src/dxbc.rs:87`, indices `:141` |
| `DxbcRdef*` | `crates/shader-compiler/src/dxbc.rs:287` |
| Stats, resource counts, bind channels | `crates/shader-compiler/src/entries.rs:56`, `:83` |
| Parameters, common split, swap-remove | `crates/shader-compiler/src/entries.rs:243`, `:350`, `:402`, `:419` |
| `InlineSamplerState` | `crates/shader-compiler/src/entries.rs:168` |
| Entry order and dedup | `crates/shader-compiler/src/entries.rs:468` |
| Unity's compile recipe | `crates/shader-compiler/src/unity.rs:1` |
| `ShaderPropertyType`, `ShaderPropertyFlags` | `crates/builder/src/shader.rs:65` |
| Parsed form: tags, requirements, state | `crates/builder/src/shader.rs:114`, `:49`, `:255` |
| Parsed form: common parameters, name indices | `crates/builder/src/shader.rs:379` |
| Keyword table, set order, built-in sets | `crates/builder/src/shader_keywords.rs:109`, `:195` |
| Variant enumeration, state masks | `crates/builder/src/shader_keywords.rs:293`, `:403` |
| Keyword-raised target, `SHADOWSUPPORT` | `crates/builder/src/shader_keywords.rs:496`, `:512` |
| Whole Shader object | `crates/builder/src/shader.rs:607` |

## Open questions

- [uncertain] Order of the keywords a Legacy fallback adds: Ref/FallbackDiffuse has the fog
  keywords before `INSTANCING_ON` and `SHADOWS_DEPTH SHADOWS_CUBE` before `POINT`, unlike
  Legacy Diffuse's own table; presumably the editor's global keyword order. The builder uses
  the observed order and refuses keywords outside it (`FALLBACK_KEYWORD_ORDER`,
  `crates/builder/src/shader.rs`).
- `D3D11ProgramHeader.extra`: 32 bytes, zero in every fixture program.
- Program stats: derived from five Ref/Stats passes and Ref/Unlit/Inputs; untested with geometry/hull/domain programs.
- Struct cbuffer variables, bool globals, buffers and UAVs: no fixture yet; `entries.rs` refuses them.
- Inline samplers: whether Unity accepts a name with only a filter or only a wrap word, and
  what it defaults the other to (`entries.rs` refuses such names, like names with no state
  words); the aniso field width; where non-common samplers go when textures or cbuffer bindings
  are also left in a variant's record.
- The off-keyword preamble's platform list comes from one dump (linear, Tier1); whether it
  varies with graphics settings, and whether `UNITY_COLORSPACE_GAMMA` leaves it in gamma
  projects, is unconfirmed.
- `ShaderVertexComponent` 4 never seen; geometry/hull/domain program types and Buffer/UAV
  bindings are from third-party enums, not fixtures.
- Whether `segment` is ever non-zero (large shaders split into several LZ4 segments?).
- `m_IsPartialCB` in the parsed form was true for every common cbuffer seen.
- `m_EditorDataHash` (Hash128 per platform) and `m_State.gpuProgramID` (rising per pass within
  an editor session) are not reproduced: we write an MD4 of the pass source and 24 bits of it.
  MD5/MD4/SpookyHash of the .shader text, the program text and Unity's preprocessed variants
  did not match the editor hash.
- `stageCounts` is `[2]` in every fixture (vertex + fragment only); meaning unconfirmed.
- Requirements for target 4.6 and for geometry/tessellation programs.
- Keywords: no fixture yet has several materials (the order of their combinations), a set
  that is both stage-specific and `_local`, `dynamic_branch`, built-in set options
  other than `noshadow` (`nolightmap`, ...), `multi_compile_fwdbasealpha` without `noshadow`,
  `_prepassfinal`/`_particles` alone, or a stand-alone `multi_compile_fwdadd_fullshadows` (we
  assume the order of the keywords it declares). Why `fwdbasealpha noshadow` has no vertex
  `DIRECTIONAL VERTEXLIGHT_ON` variant is unknown. Whether
  keywords other than `SHADOWS_SCREEN`/`SHADOWS_SOFT` raise the target is also unknown.
