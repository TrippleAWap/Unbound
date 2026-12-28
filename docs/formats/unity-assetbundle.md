# Unity AssetBundle (UnityFS + SerializedFile)

The container and object formats OpenVRC parses to load VRChat worlds (`.vrcw`) and avatars
(`.vrca`): the UnityFS archive (header, blocks-info, storage blocks, directory), the
SerializedFile (`CAB-*` node) inside it (header, metadata, type table, TypeTree, object table,
script types, externals), the TypeTree-driven object encoding, and the per-class field layouts the
`unity-assets` crate reads (GameObject, Transform, renderers, Mesh, Texture2D, Material, Shader,
AssetBundle, colliders). Everything here is read-only parsing of content the local user can already
view. Out of scope: VRChat SDK `MonoBehaviour` payloads such as the scene descriptor and spawn points
(not yet documented here; parsed by `crates/unity-format/src/descriptor.rs`); export or re-serialization; the legacy pre-v6
UnityWeb/UnityRaw layout, which the code rejects (narrative in
`docs/protocol/unity-assetbundle.md` §2.6). Research notes, sources and confidence tags for
third-party readers (AssetStudio, UnityPy, AssetRipper) live in `docs/protocol/unity-assetbundle.md`;
this page is the reference spec, written as compiled C++ definitions, with the code as ground truth.

## Conventions

Byte order: **big-endian** for the UnityFS header, the blocks-info blob and the SerializedFile
header; SerializedFile metadata and object data use the endianness given by the header's endian
byte (`0` = little-endian, which is what PC and Android builds use). Exceptions: the LZMA
`dict_size` is little-endian, and Texture2D pixel data is always decoded as little-endian.
Integers are two's complement, widths as stated. `cstring` is NUL-terminated UTF-8 (decoded
lossily). `AlignedString` is `i32 len` + `len` bytes UTF-8 + `align(4)`. `align(N)` pads with
zeros to a multiple of N measured from the start of the enclosing stream: the bundle file for
UnityFS, the SerializedFile node for metadata and object data. Every count is an `i32` checked to
be non-negative and to fit in the remaining bytes before anything is allocated. Unity engine
versions are compared as `(major, minor, patch)` parsed from strings such as `"2022.3.22f1"`;
`"5.x.x"` and `"0.0.0"` do not parse. VRChat ships Unity `2022.3.22f1`, so UnityFS archive version
8 and SerializedFile version 22 are the paths that matter; other branches are documented where the
code handles them.

Notation: every enum and structure below is a `cpp` code block compiled (clang++, C++20) after
[`include/format_prelude.hpp`](include/format_prelude.hpp), which defines the vocabulary. The type
name carries the wire byte order: `be32`/`bei64` for the big-endian UnityFS header, blocks-info and
SerializedFile header; `le32`/`lei32`/`lef32` for SerializedFile metadata and object data, which
really use the header's endian byte — `le*` is shown because PC and Android files are
little-endian, and a big-endian file byte-swaps the same fields. `u8` and byte arrays have no
order. Structs are packed. A member comment starting with a hex offset (`// 0x04`) is checked by
`static_assert(offsetof)`, and `// size: N` on the opening line by `static_assert(sizeof)`.
`VAR(type, name, count-or-condition)` is a variable-size or conditional member, e.g.
`VAR(be64, offset, "version >= 9")` (`version` = the archive or SerializedFile format version);
`ALIGN(4)` is `align(4)`, with its condition in the comment. After the first `VAR`/`ALIGN`
members carry no offset comment and the struct gives wire order only; a fixed position is then
written `at 0x10`. TypeTree-driven asset classes (GameObject, Mesh, Texture2D, Material, …) list
the fields the crate reads, by name, in serialized order, with no offsets. A base class is written
`VAR(Base, base)`. Status: unmarked = confirmed; `[uncertain]` or `TODO` inline. Generic Unity
names are prefixed to stay unique across all pages (`UnityPPtr`, `UnityAABB`,
`UnitySerializedType`).

## Overview

```
UnityFS file
├── BundleHeader                       (BE; align(16) after it when version >= 7)
├── BlocksInfo blob                    (compressed by flags & 0x3F; here, or at EOF if flags & 0x80)
│   ├── hash[16]
│   ├── StorageBlock[block_count]
│   └── DirectoryNode[node_count]      (offset/size into the concatenated uncompressed stream)
├── [align(16) if flags & 0x200 under the new flag rule]
└── data blocks (each compressed by StorageBlock.flags & 0x3F)
        │ concatenated uncompressed stream, sliced by DirectoryNode
        ├── "CAB-<hash>"        SerializedFile (NodeFlags 0x4, or passes the header sanity check)
        │   ├── SerializedFileHeader      (BE)
        │   ├── SerializedFileMetadata    (file endianness from here on)
        │   │   ├── UnitySerializedType[] ── TypeTreeBlob ── TypeTreeNode[] + string buffer
        │   │   ├── ObjectInfo[]
        │   │   ├── ScriptType[]
        │   │   ├── FileIdentifier[]          (externals; UnityPPtr.m_FileID n -> externals[n-1])
        │   │   └── UnitySerializedType[] (ref types)
        │   └── object data at data_offset + ObjectInfo.byte_start
        │         decoded by walking the object's TypeTree -> GameObject, Transform, Mesh, ...
        └── "CAB-<hash>.resS"   raw resource (streamed vertex / pixel data, see StreamingInfo)
```

## Enums

### enum ArchiveFlags
Source: `crates/unity-format/src/bundle.rs:10`.

```cpp
// Flags (bitmask), BundleHeader.flags. Rule gate for bit 0x200:
// `crates/unity-format/src/bundle.rs:47` (LoadOptions::archive_flag_rule can force
// either rule), `crates/unity-format/src/version.rs:41`.
// Bit 0x200 has two meanings. The "new" rule (0x200 = padding, encryption = 0x1400)
// applies when the header's engine revision is >= 2020.3.34, >= 2021.3.2 (2021.x) or
// >= 2022.1.1 (2022.x), any 2023+ version, or when the revision does not parse;
// 2019 and older use the "old" rule (0x200 = encryption).
enum class ArchiveFlags : u32 {
    CompressionTypeMask            = 0x3F,   // `enum CompressionType` of the blocks-info blob only
    BlocksAndDirectoryInfoCombined = 0x40,   // Directory is inside the blocks-info blob. Required: the code rejects archives without it
    BlocksInfoAtTheEnd             = 0x80,   // Blocks-info blob is the last `compressed_blocks_info_size` bytes of the file instead of following the header
    OldWebPluginCompatibility      = 0x100,  // Defined, ignored by the code
    BlockInfoNeedPaddingAtStart    = 0x200,  // New rule: `align(16)` after the blocks-info before the first data block. Old rule: UnityCN encryption, rejected
    UsesAssetBundleEncryption      = 0x1400, // New rule only: UnityCN encryption (`0x400` old bit, `0x1000` new bit); any bit set is rejected with `Error::Encrypted`
};
```

### enum CompressionType
Source: `crates/unity-format/src/compression.rs:7`.

```cpp
// Low 6 bits of a u32/u16 flags field (`flags & 0x3F`): ArchiveFlags for the
// blocks-info blob, StorageBlockFlags for a data block.
// Values 5..63 are rejected with `UnsupportedCompression`.
enum class CompressionType : u8 {
    None  = 0,      // Stored; the first `uncompressed_size` bytes are used
    Lzma  = 1,      // Raw LZMA1 with a 5-byte props header and no size field; see `struct LzmaBlock`
    Lz4   = 2,      // Raw LZ4 block format (not frame); output must be exactly `uncompressed_size`
    Lz4Hc = 3,      // Same decoder as Lz4
    Lzham = 4,      // Removed by Unity; rejected (`UnsupportedCompression(4)`)
};
```

### enum StorageBlockFlags
Source: `crates/unity-format/src/bundle.rs:28`.

```cpp
// Flags (bitmask), StorageBlock.flags.
enum class StorageBlockFlags : u16 {
    CompressionTypeMask = 0x3F,   // `enum CompressionType` of this data block
    Streamed            = 0x40,   // Set on the block of an LZMA bundle, by Unity and by our writer; ignored when reading
};
```

### enum NodeFlags
Source: `crates/unity-format/src/bundle.rs:36`.

```cpp
// Flags (bitmask), DirectoryNode.flags; 0 = plain entry.
// 0x4 is [uncertain]: whether every Unity build sets it is unconfirmed
// (`crates/unity-format/src/loader.rs:65`).
enum class NodeFlags : u32 {
    Directory      = 1,      // Directory entry; ignored by the code
    Deleted        = 2,      // Deleted entry; ignored by the code
    SerializedFile = 4,      // [uncertain] Node is a SerializedFile. The loader also accepts unflagged nodes that pass `is_serialized_file`, and keeps flagged nodes that fail to parse as raw resources
};
```

### enum ClassID
Source: `crates/unity-format/src/serialized.rs:11`.

```cpp
// UnitySerializedType.class_id; ObjectInfo.class_id. Only the IDs the crate names.
// "Read" = the crate decodes objects of that class; "named" = the constant exists
// but no reader uses it yet.
enum class ClassID : i32 {
    GameObject          = 1,      // Scene node; read (`struct GameObject`)
    Component           = 2,      // Base class; named
    Transform           = 4,      // Hierarchy and local TRS; read (`struct Transform`)
    Material            = 21,     // Read (`struct Material`)
    MeshRenderer        = 23,     // Read (`struct MeshRenderer`)
    Renderer            = 25,     // Base class; named
    Texture             = 27,     // Base class; named
    Texture2D           = 28,     // Read (`struct Texture2D`)
    MeshFilter          = 33,     // Read (`struct MeshFilter`)
    Mesh                = 43,     // Read (`struct Mesh`)
    Shader              = 48,     // Name only (`struct Shader`)
    Rigidbody           = 54,     // Named; not read
    MeshCollider        = 64,     // Read (`struct MeshCollider`)
    BoxCollider         = 65,     // Read (`struct BoxCollider`)
    Cubemap             = 89,     // Named
    Avatar              = 90,     // Named
    Animator            = 95,     // Named
    RenderSettings      = 104,    // Named
    Light               = 108,    // Named
    MonoBehaviour       = 114,    // VRChat SDK components; type tree only. Also selects `script_id` in `struct UnitySerializedType` (v≥16)
    MonoScript          = 115,    // Named
    SphereCollider      = 135,    // Read (`struct SphereCollider`)
    CapsuleCollider     = 136,    // Read (`struct CapsuleCollider`)
    SkinnedMeshRenderer = 137,    // Read (`struct SkinnedMeshRenderer`)
    AssetBundle         = 142,    // Manifest object; read (`struct AssetBundle`)
    CharacterController = 143,    // Named
    PreloadData         = 150,    // Named
    TerrainCollider     = 154,    // Named; heightmaps not read
    LightmapSettings    = 157,    // Named
    RectTransform       = 224,    // Read as `struct Transform`
};
```

### enum MetaFlag
Source: `crates/unity-format/src/typetree.rs:7`.

```cpp
// Flags (bitmask), TypeTreeNode.meta_flag. Other bits are carried but not interpreted.
enum class MetaFlag : i32 {
    AlignBytes = 0x4000, // After reading this node's value, `align(4)`. On an `Array` node (or the `Array` child of a vector/map node) the alignment happens after the whole array
};
```

### enum CommonString
Source: `crates/unity-format/src/typetree.rs:243`.

```cpp
// Unity's built-in string table: a concatenation of NUL-terminated strings; each
// value is the cumulative byte offset (computed at
// `crates/unity-format/src/typetree.rs:356`). Used when bit 31 (0x80000000) of
// TypeTreeNode.type_offset or name_offset is set; the value is `offset & 0x7FFFFFFF`.
// Entries after Hash128 are not carried; an unknown offset yields the placeholder
// name `<common:N>` and a warning. Enumerator names are the string made into an
// identifier (C++ keywords get a trailing `_`, `PPtr<X>` -> `PPtr_X`, spaces -> `_`,
// `Type*` -> `TypePtr`); the exact string is the comment. All 109 confirmed.
enum class CommonString : u32 {
    AABB                        = 0,      // "AABB"
    AnimationClip               = 5,      // "AnimationClip"
    AnimationCurve              = 19,     // "AnimationCurve"
    AnimationState              = 34,     // "AnimationState"
    Array                       = 49,     // "Array"
    Base                        = 55,     // "Base"
    BitField                    = 60,     // "BitField"
    bitset                      = 69,     // "bitset"
    bool_                       = 76,     // "bool"
    char_                       = 81,     // "char"
    ColorRGBA                   = 86,     // "ColorRGBA"
    Component                   = 96,     // "Component"
    data                        = 106,    // "data"
    deque                       = 111,    // "deque"
    double_                     = 117,    // "double"
    dynamic_array               = 124,    // "dynamic_array"
    FastPropertyName            = 138,    // "FastPropertyName"
    first                       = 155,    // "first"
    float_                      = 161,    // "float"
    Font                        = 167,    // "Font"
    GameObject                  = 172,    // "GameObject"
    Generic_Mono                = 183,    // "Generic Mono"
    GradientNEW                 = 196,    // "GradientNEW"
    GUID                        = 208,    // "GUID"
    GUIStyle                    = 213,    // "GUIStyle"
    int_                        = 222,    // "int"
    list                        = 226,    // "list"
    long_long                   = 231,    // "long long"
    map                         = 241,    // "map"
    Matrix4x4f                  = 245,    // "Matrix4x4f"
    MdFour                      = 256,    // "MdFour"
    MonoBehaviour               = 263,    // "MonoBehaviour"
    MonoScript                  = 277,    // "MonoScript"
    m_ByteSize                  = 288,    // "m_ByteSize"
    m_Curve                     = 299,    // "m_Curve"
    m_EditorClassIdentifier     = 307,    // "m_EditorClassIdentifier"
    m_EditorHideFlags           = 331,    // "m_EditorHideFlags"
    m_Enabled                   = 349,    // "m_Enabled"
    m_ExtensionPtr              = 359,    // "m_ExtensionPtr"
    m_GameObject                = 374,    // "m_GameObject"
    m_Index                     = 387,    // "m_Index"
    m_IsArray                   = 395,    // "m_IsArray"
    m_IsStatic                  = 405,    // "m_IsStatic"
    m_MetaFlag                  = 416,    // "m_MetaFlag"
    m_Name                      = 427,    // "m_Name"
    m_ObjectHideFlags           = 434,    // "m_ObjectHideFlags"
    m_PrefabInternal            = 452,    // "m_PrefabInternal"
    m_PrefabParentObject        = 469,    // "m_PrefabParentObject"
    m_Script                    = 490,    // "m_Script"
    m_StaticEditorFlags         = 499,    // "m_StaticEditorFlags"
    m_Type                      = 519,    // "m_Type"
    m_Version                   = 526,    // "m_Version"
    Object                      = 536,    // "Object"
    pair                        = 543,    // "pair"
    PPtr_Component              = 548,    // "PPtr<Component>"
    PPtr_GameObject             = 564,    // "PPtr<GameObject>"
    PPtr_Material               = 581,    // "PPtr<Material>"
    PPtr_MonoBehaviour          = 596,    // "PPtr<MonoBehaviour>"
    PPtr_MonoScript             = 616,    // "PPtr<MonoScript>"
    PPtr_Object                 = 633,    // "PPtr<Object>"
    PPtr_Prefab                 = 646,    // "PPtr<Prefab>"
    PPtr_Sprite                 = 659,    // "PPtr<Sprite>"
    PPtr_TextAsset              = 672,    // "PPtr<TextAsset>"
    PPtr_Texture                = 688,    // "PPtr<Texture>"
    PPtr_Texture2D              = 702,    // "PPtr<Texture2D>"
    PPtr_Transform              = 718,    // "PPtr<Transform>"
    Prefab                      = 734,    // "Prefab"
    Quaternionf                 = 741,    // "Quaternionf"
    Rectf                       = 753,    // "Rectf"
    RectInt                     = 759,    // "RectInt"
    RectOffset                  = 767,    // "RectOffset"
    second                      = 778,    // "second"
    set                         = 785,    // "set"
    short_                      = 789,    // "short"
    size                        = 795,    // "size"
    SInt16                      = 800,    // "SInt16"
    SInt32                      = 807,    // "SInt32"
    SInt64                      = 814,    // "SInt64"
    SInt8                       = 821,    // "SInt8"
    staticvector                = 827,    // "staticvector"
    string                      = 840,    // "string"
    TextAsset                   = 847,    // "TextAsset"
    TextMesh                    = 857,    // "TextMesh"
    Texture                     = 866,    // "Texture"
    Texture2D                   = 874,    // "Texture2D"
    Transform                   = 884,    // "Transform"
    TypelessData                = 894,    // "TypelessData"
    UInt16                      = 907,    // "UInt16"
    UInt32                      = 914,    // "UInt32"
    UInt64                      = 921,    // "UInt64"
    UInt8                       = 928,    // "UInt8"
    unsigned_int                = 934,    // "unsigned int"
    unsigned_long_long          = 947,    // "unsigned long long"
    unsigned_short              = 966,    // "unsigned short"
    vector                      = 981,    // "vector"
    Vector2f                    = 988,    // "Vector2f"
    Vector3f                    = 997,    // "Vector3f"
    Vector4f                    = 1006,   // "Vector4f"
    m_ScriptingClassIdentifier  = 1015,   // "m_ScriptingClassIdentifier"
    Gradient                    = 1042,   // "Gradient"
    TypePtr                     = 1051,   // "Type*"
    int2_storage                = 1057,   // "int2_storage"
    int3_storage                = 1070,   // "int3_storage"
    BoundsInt                   = 1083,   // "BoundsInt"
    m_CorrespondingSourceObject = 1093,   // "m_CorrespondingSourceObject"
    m_PrefabInstance            = 1121,   // "m_PrefabInstance"
    m_PrefabAsset               = 1138,   // "m_PrefabAsset"
    FileSize                    = 1152,   // "FileSize"
    Hash128                     = 1161,   // "Hash128"
};
```

### enum VertexChannel
Source: `crates/unity-format/src/mesh.rs:95`.

```cpp
// Index into VertexData.m_Channels (2018+ 14-channel layout). A mesh with fewer than
// 14 channels (pre-2018 layout) is rejected.
enum class VertexChannel : u8 {
    Vertex       = 0,      // Position; padded to 3 components
    Normal       = 1,      // Padded to 3 components
    Tangent      = 2,      // `w` = 1.0 when `dimension < 4`
    Color        = 3,      // `a` = 1.0 when `dimension < 4`
    TexCoord0    = 4,      // UV set 0
    TexCoord1    = 5,      // UV set 1
    TexCoord2    = 6,      // UV set 2
    TexCoord3    = 7,      // UV set 3
    TexCoord4    = 8,      // UV set 4
    TexCoord5    = 9,      // UV set 5
    TexCoord6    = 10,     // UV set 6
    TexCoord7    = 11,     // UV set 7
    BlendWeight  = 12,     // Up to 4 weights; if fewer weights than indices, the missing one is `max(1 - sum, 0)`; absent → weight[0] = 1
    BlendIndices = 13,     // Up to 4 bone indices into `SkinnedMeshRenderer.m_Bones`
};
```

### enum VertexFormat
Source: `crates/unity-format/src/mesh.rs:107`.

```cpp
// ChannelInfo.format, 2019+ numbering. Component reads use the SerializedFile
// endianness (`crates/unity-format/src/mesh.rs:134`). Other values are rejected as
// malformed. Pre-2019 numbering is not remapped.
enum class VertexFormat : u8 {
    Float   = 0,      // 4 bytes, IEEE f32
    Float16 = 1,      // 2 bytes, IEEE half
    UNorm8  = 2,      // 1 byte, `b / 255`
    SNorm8  = 3,      // 1 byte, `max(b / 127, -1)`
    UNorm16 = 4,      // 2 bytes, `v / 65535`
    SNorm16 = 5,      // 2 bytes, `max(v / 32767, -1)`
    UInt8   = 6,      // 1 byte, integer value as float
    SInt8   = 7,      // 1 byte, integer value as float
    UInt16  = 8,      // 2 bytes, integer value as float
    SInt16  = 9,      // 2 bytes, integer value as float
    UInt32  = 10,     // 4 bytes, integer value as float
    SInt32  = 11,     // 4 bytes, integer value as float
};
```

### enum IndexFormat
Source: `crates/unity-format/src/mesh.rs:12`.

```cpp
// Mesh.m_IndexFormat.
enum class IndexFormat : i32 {
    UInt16 = 0,      // 2-byte indices; also used for any value other than 1
    UInt32 = 1,      // 4-byte indices
};
```

### enum GfxPrimitiveType
Source: `crates/unity-format/src/mesh.rs:31`.

```cpp
// SubMesh.topology.
enum class GfxPrimitiveType : i32 {
    Triangles     = 0,      // Triangle list
    TriangleStrip = 1,      // Converted to a list; degenerate triangles skipped, odd triangles flipped
    Quads         = 2,      // Each quad split into `(0,1,2)` and `(0,2,3)`
    Lines         = 3,      // No triangles; `submesh_triangles` errors
    LineStrip     = 4,      // No triangles
    Points        = 5,      // No triangles
};
```

### enum UVInfoNibble
Source: `crates/unity-format/src/mesh.rs:792`.

```cpp
// Flags (bitmask) on a 4-bit field: `(CompressedMesh.m_UVInfo >> (4 * k)) & 0xF`
// for UV set k in 0..8.
// When m_UVInfo == 0: UV0 is 2 floats per vertex from item 0, and UV1 is 2 floats per
// vertex from item `2 * vertex_count` if `m_UV.m_NumItems >= 4 * vertex_count`.
enum class UVInfoNibble : u8 {
    DimensionMask = 3,      // `dimension = 1 + (nibble & 3)`
    ChannelExists = 4,      // UV set `k` is present in `m_UV`, packed after the previous present sets
};
```

### enum TextureFormat
Source: `crates/unity-format/src/texture.rs:13`.

```cpp
// Texture2D.m_TextureFormat. Subset the crate names or decodes (`decode_texture`,
// `crates/unity-format/src/texture.rs:232`). Any other value, including RGB9e5Float
// (22), PVRTC (30..33) and ATC (35, 36), is rejected with UnsupportedTextureFormat.
// ASTC HDR names (66..71) come from `docs/protocol/unity-assetbundle.md` §6.8; the
// code only maps them to block sizes and runs the LDR ASTC decoder on them.
enum class TextureFormat : i32 {
    Alpha8             = 1,      // 1 B/px → `(255,255,255,a)`
    ARGB4444           = 2,      // 2 B/px LE, nibbles A=12 R=8 G=4 B=0
    RGB24              = 3,      // 3 B/px
    RGBA32             = 4,      // 4 B/px
    ARGB32             = 5,      // 4 B/px, A first
    RGB565             = 7,      // 2 B/px LE, R=15..11 G=10..5 B=4..0
    R16                = 9,      // 2 B/px LE, top byte → R
    DXT1               = 10,     // BC1, 8-byte 4×4 blocks
    DXT3               = 11,     // BC2, 16-byte blocks
    DXT5               = 12,     // BC3, 16-byte blocks
    RGBA4444           = 13,     // 2 B/px LE, nibbles R=12 G=8 B=4 A=0
    BGRA32             = 14,     // 4 B/px
    RHalf              = 15,     // 2 B/px half, clamped to unorm
    RGHalf             = 16,     // 4 B/px
    RGBAHalf           = 17,     // 8 B/px
    RFloat             = 18,     // 4 B/px f32
    RGFloat            = 19,     // 8 B/px
    RGBAFloat          = 20,     // 16 B/px
    BC6H               = 24,     // 16-byte blocks, decoded unsigned
    BC7                = 25,     // 16-byte blocks
    BC4                = 26,     // 8-byte blocks
    BC5                = 27,     // 16-byte blocks
    DXT1Crunched       = 28,     // Crunch; Unity's crunch fork if engine ≥ 2017.3 or unknown, else original crunch
    DXT5Crunched       = 29,     // Crunch; same selection as 28
    ETC_RGB4           = 34,     // ETC1, 8-byte blocks
    EAC_R              = 41,     // 8-byte blocks
    EAC_R_SIGNED       = 42,     // 8-byte blocks
    EAC_RG             = 43,     // 16-byte blocks
    EAC_RG_SIGNED      = 44,     // 16-byte blocks
    ETC2_RGB           = 45,     // 8-byte blocks
    ETC2_RGBA1         = 46,     // 8-byte blocks
    ETC2_RGBA8         = 47,     // 16-byte blocks
    ASTC_RGB_4x4       = 48,     // 16-byte 4×4 blocks
    ASTC_RGB_5x5       = 49,     // 16-byte 5×5 blocks
    ASTC_RGB_6x6       = 50,     // 16-byte 6×6 blocks
    ASTC_RGB_8x8       = 51,     // 16-byte 8×8 blocks
    ASTC_RGB_10x10     = 52,     // 16-byte 10×10 blocks
    ASTC_RGB_12x12     = 53,     // 16-byte 12×12 blocks
    ASTC_RGBA_4x4      = 54,     // 16-byte 4×4 blocks
    ASTC_RGBA_5x5      = 55,     // 16-byte 5×5 blocks
    ASTC_RGBA_6x6      = 56,     // 16-byte 6×6 blocks
    ASTC_RGBA_8x8      = 57,     // 16-byte 8×8 blocks
    ASTC_RGBA_10x10    = 58,     // 16-byte 10×10 blocks
    ASTC_RGBA_12x12    = 59,     // 16-byte 12×12 blocks
    RG16               = 62,     // 2 B/px
    R8                 = 63,     // 1 B/px
    ETC_RGB4Crunched   = 64,     // Always Unity's crunch fork
    ETC2_RGBA8Crunched = 65,     // Always Unity's crunch fork
    ASTC_HDR_4x4       = 66,     // [uncertain] 16-byte 4×4 blocks (decoded as LDR ASTC)
    ASTC_HDR_5x5       = 67,     // [uncertain] 16-byte 5×5 blocks
    ASTC_HDR_6x6       = 68,     // [uncertain] 16-byte 6×6 blocks
    ASTC_HDR_8x8       = 69,     // [uncertain] 16-byte 8×8 blocks
    ASTC_HDR_10x10     = 70,     // [uncertain] 16-byte 10×10 blocks
    ASTC_HDR_12x12     = 71,     // [uncertain] 16-byte 12×12 blocks
    RG32               = 72,     // 4 B/px, high byte of each u16 LE
    RGB48              = 73,     // 6 B/px, high byte of each u16 LE
    RGBA64             = 74,     // 8 B/px, high byte of each u16 LE
};
```

### enum CapsuleDirection
Source: `crates/unity-format/src/colliders.rs:144`.

```cpp
// CapsuleCollider.m_Direction, clamped to 0..2, default 1.
enum class CapsuleDirection : i32 {
    X = 0,      // Capsule axis along local X
    Y = 1,      // Capsule axis along local Y (default when absent)
    Z = 2,      // Capsule axis along local Z
};
```

### enum BuiltinMeshPathID
Source: `crates/unity-format/src/colliders.rs:25`.

```cpp
// m_PathID of a PPtr<Mesh> into the external file `unity default resources`.
// [uncertain] all values: single source (a code comment); no test vector.
enum class BuiltinMeshPathID : i64 {
    Cube     = 10202,  // [uncertain] Built-in cube mesh
    Cylinder = 10206,  // [uncertain] Built-in cylinder mesh
    Sphere   = 10207,  // [uncertain] Built-in sphere mesh
    Capsule  = 10208,  // [uncertain] Built-in capsule mesh
    Plane    = 10209,  // [uncertain] Built-in plane mesh
    Quad     = 10210,  // [uncertain] Built-in quad mesh
};
```

## Structures

### struct BundleHeader
Source: `crates/unity-format/src/bundle.rs:59`.

```cpp
// Big-endian. 0x32 bytes for "UnityFS", "5.x.x", "2022.3.22f1"; test vector
// `crates/unity-format/src/bundle.rs:501`.
struct BundleHeader {
    VAR(cstring, signature);   // "UnityFS". "UnityWeb"/"UnityRaw" are accepted only at version >= 6 and add `pad`; anything else -> UnsupportedSignature
    be32  version;             // archive format version: 6, 7, 8 (2022.3), 9. < 6 rejected; > 9 parsed with v9 rules and a warning
    VAR(cstring, unity_version);  // player version, usually "5.x.x"; not interpreted
    VAR(cstring, unity_revision); // engine revision, e.g. "2022.3.22f1"; selects the ArchiveFlags rule and the 2019.4.15 alignment quirk
    bei64 size;                // declared bundle size; informational, not checked
    be32  compressed_blocks_info_size;   // bytes of the blocks-info blob in the file
    be32  uncompressed_blocks_info_size; // decompressed size; must be <= LoadOptions::max_decompressed_size
    be32  flags;               // enum ArchiveFlags; must include 0x40; encryption bits rejected
    VAR(u8, pad, "present only if signature != \"UnityFS\"");
    ALIGN(16);                 // if version >= 7, or engine revision is 2019.x and >= 2019.4.15 (UnityPy quirk for v6 files)
    VAR(u8, blocks_info, compressed_blocks_info_size, "here unless flags & 0x80 (then the file's last bytes)"); // compressed struct BlocksInfo
    ALIGN(16);                 // if the new flag rule applies and flags & 0x200
    VAR(u8, data_blocks);      // StorageBlock payloads back to back, in table order
};
```

### struct LzmaBlock
Source: `crates/unity-format/src/compression.rs:76`.

```cpp
// Little-endian (deviates from the BE container). 5 + var bytes.
// Unity puts all data of an LZMA bundle into one such block, however large it is, with
// StorageBlock.flags 0x41 and ArchiveFlags 0x43. We read any number of blocks, but VRChat refuses
// uploads that have more than one (the same avatar was refused as two and accepted as one).
struct LzmaBlock {
    u8   props;      // 0x00 lc + 9 * (lp + 5 * pb); must be < 225
    le32 dict_size;  // 0x01 little-endian; the decoder memory limit is max(out_len, 4096)
    VAR(u8, stream, "to the end of the block"); // raw LZMA1 stream. No 8-byte size field: the output length is the block's uncompressed_size and must match exactly
};
```

### struct BlocksInfo
Source: `crates/unity-format/src/bundle.rs:358`.

```cpp
// Big-endian; the decompressed blocks-info blob.
struct BlocksInfo {
    u8    uncompressed_data_hash[16]; // 0x00 read and ignored
    bei32 block_count;                // 0x10
    VAR(StorageBlock, blocks, block_count);  // 10 bytes each (version < 9) or 18 (version >= 9)
    bei32 node_count;
    VAR(DirectoryNode, nodes, node_count);   // each node must lie inside the uncompressed stream, and node sizes may not sum to more than the stream (overlap guard)
};
```

### struct StorageBlock
Source: `crates/unity-format/src/bundle.rs:80`.

```cpp
// Big-endian. 10 bytes (archive version < 9) or 18 bytes (>= 9).
struct StorageBlock {
    be32 uncompressed_size; // 0x00 contribution to the concatenated stream
    be32 compressed_size;   // 0x04 bytes in the file; block must end within the file
    be16 flags;             // 0x08 enum StorageBlockFlags
    VAR(be64, offset, "version >= 9"); // read and ignored; blocks are assumed contiguous from the data start
};
```

### struct DirectoryNode
Source: `crates/unity-format/src/bundle.rs:91`.

```cpp
// Big-endian. 20 bytes + cstring.
struct DirectoryNode {
    bei64 offset; // 0x00 into the concatenated uncompressed block stream; negative rejected
    bei64 size;   // 0x08 negative rejected
    be32  flags;  // 0x10 enum NodeFlags
    VAR(cstring, path); // e.g. "CAB-<hash>", "CAB-<hash>.resS"
};
```

### struct SerializedFileHeader
Source: `crates/unity-format/src/serialized.rs:47`.

```cpp
// Big-endian. 16 bytes (v < 9), 20 bytes (v 9..21), 48 bytes (v >= 22); test vector
// `crates/unity-format/src/serialized.rs:599`. `version` below = this header's version.
// Sanity check used to tell a SerializedFile from a raw resource (is_serialized_file,
// `crates/unity-format/src/serialized.rs:168`): length >= 16; version (BE at 8) in
// 1..=40; for v >= 22, metadata_size = u32 at 0x14 and file_size = u64 at 0x18 (needs
// >= 0x20 bytes); otherwise u32s at 0 and 4; then metadata_size >= 13, file_size >= 29,
// and file_size equals the node length.
struct SerializedFileHeader {
    be32 metadata_size; // 0x00 v >= 22: 0, superseded by the u32 at 0x14
    be32 file_size;     // 0x04 v >= 22: 0, superseded by the u64 at 0x18
    be32 version;       // 0x08 format generation; 22 for 2022.3. 0 or > 40 rejected; 23..40 parsed with v22 rules and a warning
    be32 data_offset;   // 0x0C v >= 22: 0, superseded by the u64 at 0x20. Must be <= file length
    VAR(u8, endian, "version >= 9");      // at 0x10. 0 = little-endian, non-zero = big-endian; applies to metadata and object data. v < 9: this byte is instead at file_size - metadata_size, and metadata follows it there
    VAR(u8, reserved, 3, "version >= 9"); // at 0x11
    VAR(be32, metadata_size_v22, "version >= 22"); // at 0x14 (field name metadata_size)
    VAR(be64, file_size_v22, "version >= 22");     // at 0x18 (field name file_size)
    VAR(be64, data_offset_v22, "version >= 22");   // at 0x20 (field name data_offset); absolute offset of object data within this file
    VAR(be64, unknown, "version >= 22");           // at 0x28; ignored
};
```

### struct SerializedFileMetadata
Source: `crates/unity-format/src/serialized.rs:243`.

```cpp
// File endianness (le* shown; see Conventions). `version` = SerializedFileHeader.version.
struct SerializedFileMetadata {
    VAR(cstring, unity_version, "version >= 7");  // e.g. "2022.3.22f1"
    VAR(lei32, target_platform, "version >= 8");  // BuildTarget (19 = StandaloneWindows64 in the test builder); not interpreted
    VAR(u8, enable_type_tree, "version >= 13");   // non-zero = true; older files assume true
    lei32 type_count;
    VAR(UnitySerializedType, types, type_count);  // is_ref_type = false
    VAR(lei32, big_id_enabled, "7 <= version < 14");
    lei32 object_count;
    VAR(ObjectInfo, objects, object_count);
    VAR(lei32, script_count, "version >= 11");
    VAR(ScriptType, script_types, script_count, "version >= 11");
    lei32 externals_count;
    VAR(FileIdentifier, externals, externals_count);
    VAR(lei32, ref_type_count, "version >= 20");
    VAR(UnitySerializedType, ref_types, ref_type_count, "version >= 20"); // is_ref_type = true
    VAR(cstring, user_information, "version >= 5");
};
```

### struct UnitySerializedType
Source: `crates/unity-format/src/serialized.rs:62`.

```cpp
// File endianness. Unity's SerializedType (prefixed to keep C++ names unique).
struct UnitySerializedType {
    lei32 class_id;   // 0x00 enum ClassID; negative for script types in v < 16
    VAR(u8, is_stripped, "version >= 16");
    VAR(lei16, script_type_index, "version >= 17"); // -1 = none
    VAR(u8, script_id, 16, "version >= 13 && ((ref type && script_type_index >= 0) || (version < 16 && class_id < 0) || (version >= 16 && class_id == 114))");
    VAR(u8, old_type_hash, 16, "version >= 13");
    VAR(TypeTreeBlob, type_tree, "enable_type_tree"); // struct TypeTreeBlob if version >= 12 or version == 10, else struct LegacyTypeTreeNode (recursive). v >= 23 is parsed as v22 (Open questions)
    VAR(cstring, class_name, "enable_type_tree && version >= 21 && ref type");
    VAR(cstring, namespace_, "same condition as class_name"); // field name `namespace`
    VAR(cstring, assembly_name, "same condition as class_name");
    VAR(lei32, dependency_count, "enable_type_tree && version >= 21 && !ref type");
    VAR(lei32, type_dependencies, dependency_count, "same condition as dependency_count");
};
```

### struct ObjectInfo
Source: `crates/unity-format/src/serialized.rs:87`.

```cpp
// File endianness. 24 bytes after alignment for v22; variable across versions.
// Lookup by path_id returns the first entry with that ID.
struct ObjectInfo {
    ALIGN(4);  // if version >= 14 and big_id_enabled == 0
    VAR(lei64, path_id, "i64 if big_id_enabled != 0 or version >= 14; i32 if version < 14");
    VAR(lei64, byte_start, "i64 if version >= 22 (negative rejected), else u32"); // relative to data_offset; data_offset + byte_start + byte_size must be <= file length
    le32  byte_size;
    lei32 type_id;  // v >= 16: index into `types` (out of range -> error), and class_id comes from that type. v < 16: the type is found by matching UnitySerializedType.class_id == type_id (negative for scripts)
    VAR(le16, class_id, "version < 16");
    VAR(le16, is_destroyed, "version < 11");           // ignored
    VAR(lei16, script_type_index, "11 <= version < 17"); // ignored
    VAR(u8, stripped, "version == 15 || version == 16"); // ignored
};
```

### struct ScriptType
Source: `crates/unity-format/src/serialized.rs:104`.

```cpp
// File endianness. 8 bytes (v < 14) or 12+ bytes (v >= 14).
struct ScriptType {
    lei32 local_serialized_file_index; // 0x00 0 = this file, n = externals[n-1]
    ALIGN(4);                          // if version >= 14
    VAR(lei64, local_identifier_in_file, "i32 if version < 14, else i64");
};
```

### struct FileIdentifier
Source: `crates/unity-format/src/serialized.rs:113`.

```cpp
// File endianness.
struct FileIdentifier {
    VAR(cstring, temp_empty, "version >= 6"); // usually ""
    VAR(u8, guid, 16, "version >= 5");
    VAR(lei32, kind, "version >= 5");         // not interpreted (docs/protocol lists 0 NonAsset, 1 DeprecatedCached, 2 SerializedAsset, 3 MetaAsset)
    VAR(cstring, path);                       // e.g. "archive:/CAB-<hash>/CAB-<hash>". Resolved by basename, case-insensitive, against the bundle's SerializedFile nodes
};
```

### struct TypeTreeBlob
Source: `crates/unity-format/src/typetree.rs:103`.

```cpp
// File endianness. 8 + node_count * (24 or 32) + string_buffer_size bytes.
// Used for SerializedFile v10 and v >= 12.
struct TypeTreeBlob {
    lei32 node_count;         // 0x00
    lei32 string_buffer_size; // 0x04
    VAR(TypeTreeNode, nodes, node_count); // pre-order flattening; 24 bytes each, 32 if version >= 19. Root must be level 0, no other level-0 node, and a level may grow by at most 1 per node
    VAR(u8, string_buffer, string_buffer_size); // NUL-terminated local strings
};
```

### struct TypeTreeNode
Source: `crates/unity-format/src/typetree.rs:11`.

```cpp
// File endianness. 24 bytes (v < 19) or 32 bytes (v >= 19).
struct TypeTreeNode {
    le16  version;     // 0x00 node version
    u8    level;       // 0x02 depth; 0 = root
    u8    type_flags;  // 0x03 not used (bit 0 believed IsArray; arrays are detected by the type name `Array`)
    le32  type_offset; // 0x04 type name. Bit 31 set: enum CommonString offset `value & 0x7FFFFFFF`; clear: offset into string_buffer
    le32  name_offset; // 0x08 field name; same encoding as type_offset
    lei32 byte_size;   // 0x0C fixed size, -1 if variable
    lei32 index;       // 0x10 node index
    lei32 meta_flag;   // 0x14 enum MetaFlag
    VAR(le64, ref_type_hash, "version >= 19"); // at 0x18
};
```

### struct LegacyTypeTreeNode
Source: `crates/unity-format/src/typetree.rs:181`.

```cpp
// File endianness. Variable, recursive. Used for SerializedFile v < 10 and v == 11.
struct LegacyTypeTreeNode {
    VAR(cstring, type_name);
    VAR(cstring, name);
    lei32 byte_size;
    VAR(lei32, variable_count, "version == 2"); // ignored
    VAR(lei32, index, "version != 3");
    lei32 type_flags;
    lei32 version;
    VAR(lei32, meta_flag, "version != 3");
    lei32 child_count;
    VAR(LegacyTypeTreeNode, children, child_count); // depth limit 64
};
```

### TypeTree object encoding

An object's bytes (`data_offset + byte_start`, `byte_size` long) are read by walking its type's
TypeTree from the root (`crates/unity-format/src/value.rs:179`). Leaf nodes are primitives chosen
by type name; a node whose first child is named `Array` is a vector (`struct TypeTreeArray`); a
`map` node is `struct TypeTreeMap`; any other node with children is a class whose fields are read
in order; an unknown leaf with `byte_size > 0` is read as `byte_size` raw bytes. After any node
with `meta_flag & 0x4000` the stream is aligned to 4. A consumed size different from `byte_size`
only logs a warning. Limits: array length ≤ 2^26, depth ≤ 128.

| TypeTree type name | Read |
|---|---|
| `SInt8` / `UInt8` | i8 / u8 |
| `char` | u8 if the node's `byte_size` is 1, else u16 |
| `short`, `SInt16` | i16 |
| `UInt16`, `unsigned short` | u16 |
| `int`, `SInt32` | i32 |
| `UInt32`, `unsigned int`, `Type*` | u32 |
| `long long`, `SInt64` | i64 |
| `UInt64`, `unsigned long long`, `FileSize` | u64 |
| `float` / `double` | f32 / f64 |
| `bool` | u8, non-zero = true |
| `string` | `struct AlignedString` (children skipped) |
| `TypelessData` | `i32 size` + `size` bytes (children skipped) |

### struct AlignedString
Source: `crates/unity-format/src/reader.rs:184`.

```cpp
// File endianness. 4 + len + padding bytes.
struct AlignedString {
    lei32 len;              // 0x00
    VAR(u8, data, len);     // UTF-8, decoded lossily
    ALIGN(4);               // always applied, regardless of meta_flag
};
```

### struct TypeTreeArray
Source: `crates/unity-format/src/value.rs:315`.

```cpp
// File endianness.
struct TypeTreeArray {
    lei32 size;  // 0x00 child `size` of the `Array` node. Checked against the minimum element size before allocating
    VAR(Element, data, size); // child `data` subtree, repeated. If the element is a childless UInt8/SInt8, read as one byte slice
    ALIGN(4);    // if the `Array` node or its parent vector node has meta_flag & 0x4000
};
```

### struct TypeTreeMap
Source: `crates/unity-format/src/value.rs:221`.

```cpp
// File endianness.
struct TypeTreeMap {
    lei32 size;  // 0x00 node path `map` -> `Array` -> (`size`, `pair`)
    VAR(Pair, entries, size); // each entry: `first` subtree then `second` subtree of the `pair` node
    ALIGN(4);    // if the `map` node or its `Array` child has meta_flag & 0x4000
};
```

### struct UnityPPtr
Source: `crates/unity-format/src/classes.rs:11`.

```cpp
// File endianness. Unity's PPtr<T>. 12 bytes for v >= 14 (m_PathID is i32 before v14).
struct UnityPPtr { // size: 12
    lei32 m_FileID; // 0x00 0 = this file; n = externals[n-1], resolved by basename
    lei64 m_PathID; // 0x04 0 = null reference
};
```

### struct UnityAABB
Source: `crates/unity-format/src/classes.rs:111`.

```cpp
// File endianness. Unity's AABB.
struct UnityAABB { // size: 24
    lef32 m_Center[3]; // 0x00 x, y, z; default 0 if absent
    lef32 m_Extent[3]; // 0x0C half-size; default 0 if absent
};
```

### struct GameObject
Source: `crates/unity-format/src/classes.rs:130`.

```cpp
// Class 1. TypeTree-driven: for this and the following class structs the crate reads
// fields by name through the TypeTree, not at fixed positions, so they carry no
// offsets; the order shown is the 2022.3 order from `docs/protocol/unity-assetbundle.md`
// §6 where known. Only fields the crate reads are listed. File endianness.
struct GameObject {
    VAR(ComponentPair, m_Component, count); // required. Each entry's `component` UnityPPtr (5.5+), or `second` of the legacy `pair { first: classID, second }`
    le32 m_Layer;                // default 0
    VAR(AlignedString, m_Name);
    le16 m_Tag;                  // default 0
    u8   m_IsActive;             // bool; default true
};
```

### struct Transform
Source: `crates/unity-format/src/classes.rs:173`.

```cpp
// Class 4, and RectTransform (224) through the same reader. TypeTree-driven.
// Unity space: left-handed, Y-up.
struct Transform {
    UnityPPtr m_GameObject;       // required
    lef32     m_LocalRotation[4]; // required; quaternion x, y, z, w
    lef32     m_LocalPosition[3]; // required
    lef32     m_LocalScale[3];    // required
    VAR(UnityPPtr, m_Children, count); // empty if absent
    UnityPPtr m_Father;           // null for roots; null if absent
};
```

### struct MeshFilter
Source: `crates/unity-format/src/classes.rs:208`.

```cpp
// Class 33. TypeTree-driven.
struct MeshFilter {
    VAR(UnityPPtr, m_GameObject); // required
    VAR(UnityPPtr, m_Mesh);       // required
};
```

### struct Renderer
Source: `crates/unity-format/src/classes.rs:227`.

```cpp
// Shared base of MeshRenderer (23) and SkinnedMeshRenderer (137). TypeTree-driven.
struct Renderer {
    UnityPPtr m_GameObject; // required
    u8        m_Enabled;    // bool; default true
    VAR(UnityPPtr, m_Materials, count); // material i applies to submesh i
    struct {
        le16 firstSubMesh;  // default 0
        le16 subMeshCount;  // 0 = not statically batched
    } m_StaticBatchInfo;
    UnityPPtr m_StaticBatchRoot;
    lei16     m_SortingOrder; // default 0
};
```

### struct MeshRenderer
Source: `crates/unity-format/src/classes.rs:261`.

```cpp
// Class 23. TypeTree-driven; base fields are struct Renderer.
struct MeshRenderer {
    VAR(Renderer, base);  // struct Renderer fields first
    UnityPPtr m_AdditionalVertexStreams; // kept only if non-null
};
```

### struct SkinnedMeshRenderer
Source: `crates/unity-format/src/classes.rs:280`.

```cpp
// Class 137. TypeTree-driven; base fields are struct Renderer.
struct SkinnedMeshRenderer {
    VAR(Renderer, base);  // struct Renderer fields first
    lei32     m_Quality;             // default 0
    u8        m_UpdateWhenOffscreen; // bool; default false
    UnityPPtr m_Mesh;                // required
    VAR(UnityPPtr, m_Bones, count);  // parallel to Mesh.m_BindPose
    VAR(lef32, m_BlendShapeWeights, count); // 0..100 per blend-shape channel
    UnityPPtr m_RootBone;            // kept only if non-null
    UnityAABB m_AABB;
};
```

### struct SubMesh
Source: `crates/unity-format/src/mesh.rs:400`.

```cpp
// File endianness. Fields read by name; offsets from
// `docs/protocol/unity-assetbundle.md` §6.7.
struct SubMesh { // size: 48
    le32      firstByte;   // 0x00 required. Byte offset into the index buffer
    le32      indexCount;  // 0x04 required
    lei32     topology;    // 0x08 enum GfxPrimitiveType; default 0
    le32      baseVertex;  // 0x0C added to indices only if the caller asks (Open questions)
    le32      firstVertex; // 0x10
    le32      vertexCount; // 0x14
    UnityAABB localAABB;   // 0x18
};
```

### struct Mesh
Source: `crates/unity-format/src/mesh.rs:279`.

```cpp
// Class 43. TypeTree-driven. File endianness.
struct Mesh {
    VAR(AlignedString, m_Name);
    VAR(SubMesh, m_SubMeshes, count);
    VAR(BlendShapeData, m_Shapes);
    VAR(lef32, m_BindPose, "count * 16"); // each a Matrix4x4f object with exactly 16 float fields, kept in serialized order
    VAR(le32, m_BoneNameHashes, count);
    le32 m_RootBoneNameHash;
    VAR(le32, m_VariableBoneCountWeights_m_Data, count); // field m_VariableBoneCountWeights.m_Data. TODO encoding unknown; a non-empty array is logged and ignored
    u8    m_MeshCompression; // non-zero -> decode m_CompressedMesh. It is also decoded when no positions came from m_VertexData and m_CompressedMesh.m_Vertices.m_NumItems > 0
    lei32 m_IndexFormat;     // enum IndexFormat
    VAR(u8, m_IndexBuffer, len); // raw indices in file endianness; submesh i uses [firstByte / indexSize, + indexCount)
    VAR(VertexData, m_VertexData);
    VAR(CompressedMesh, m_CompressedMesh);
    UnityAABB m_LocalAABB;
    VAR(StreamingInfo, m_StreamData); // used when m_VertexData.m_DataSize is empty: vertex bytes come from the resource node
};
```

### struct VertexData
Source: `crates/unity-format/src/mesh.rs:573`.

```cpp
// TypeTree-driven. File endianness.
// Stream layout (stream_layout, `crates/unity-format/src/mesh.rs:551`): streams are not
// serialized. stream_count = max(channel.stream) + 1; stream s has
// stride_s = sum(sizeof(format) * dimension) over its channels with dimension > 0;
// stream 0 starts at 0 and offset_{s+1} = align16(offset_s + vertex_count * stride_s).
// Component d of vertex v in a channel is at
// offset_stream + channel.offset + stride * v + sizeof(format) * d. The last byte of
// every used channel must lie inside the data.
struct VertexData {
    le32 m_VertexCount;                    // required; 0 = no vertex data
    VAR(ChannelInfo, m_Channels, count);   // required; must be >= 14 entries, indexed by enum VertexChannel
    VAR(u8, m_DataSize, len);              // interleaved vertex streams; empty when streamed via Mesh.m_StreamData
};
```

### struct ChannelInfo
Source: `crates/unity-format/src/mesh.rs:83`.

```cpp
// Bytes only (no byte order).
struct ChannelInfo { // size: 4
    u8 stream;    // 0x00 stream index
    u8 offset;    // 0x01 byte offset within one vertex of that stream
    u8 format;    // 0x02 enum VertexFormat
    u8 dimension; // 0x03 component count = low 4 bits; 0 = channel absent
};
```

### struct BlendShapeData
Source: `crates/unity-format/src/mesh.rs:431`.

```cpp
// TypeTree-driven. File endianness.
struct BlendShapeData {
    VAR(BlendShapeVertex, vertices, count);
    VAR(MeshBlendShape, shapes, count);           // frames
    VAR(MeshBlendShapeChannel, channels, count);
    VAR(lef32, fullWeights, count);               // frame weights indexed by frameIndex
};
```

### struct BlendShapeVertex
Source: `crates/unity-format/src/mesh.rs:179`.

```cpp
// File endianness.
struct BlendShapeVertex { // size: 40
    lef32 vertex[3];  // 0x00 position delta
    lef32 normal[3];  // 0x0C normal delta
    lef32 tangent[3]; // 0x18 tangent delta
    le32  index;      // 0x24 target vertex
};
```

### struct MeshBlendShape
Source: `crates/unity-format/src/mesh.rs:192`.

```cpp
// File endianness. 12 bytes including align(4).
struct MeshBlendShape { // size: 12
    le32 firstVertex; // 0x00 first entry in BlendShapeData.vertices
    le32 vertexCount; // 0x04
    u8   hasNormals;  // 0x08 bool
    u8   hasTangents; // 0x09 bool
    u8   pad[2];      // 0x0A align(4)
};
```

### struct MeshBlendShapeChannel
Source: `crates/unity-format/src/mesh.rs:205`.

```cpp
// File endianness.
struct MeshBlendShapeChannel {
    VAR(AlignedString, name);
    le32  nameHash;   // CRC of the name
    lei32 frameIndex; // first frame in shapes / fullWeights
    lei32 frameCount;
};
```

### struct CompressedMesh
Source: `crates/unity-format/src/mesh.rs:780`.

```cpp
// TypeTree-driven. File endianness. Decoded when Mesh.m_MeshCompression != 0 (or as a
// fallback, see struct Mesh). Field order from `docs/protocol/unity-assetbundle.md`
// §6.7.3 (5.0+ layout).
struct CompressedMesh {
    VAR(PackedFloatVector, m_Vertices);    // vertex_count = m_NumItems / 3; 3 floats per vertex
    VAR(PackedFloatVector, m_UV);          // split by m_UVInfo (enum UVInfoNibble)
    VAR(PackedFloatVector, m_Normals);     // (x, y) pairs; z = sqrt(1 - x^2 - y^2), or normalise (x, y, 0) if negative
    VAR(PackedFloatVector, m_Tangents);    // (x, y) pairs, z reconstructed as for normals
    VAR(PackedIntVector, m_Weights);       // weight w / 31; a vertex ends when the running sum reaches 31, or after 3 weights (4th = (31 - sum) / 31, with one extra bone index)
    VAR(PackedIntVector, m_NormalSigns);   // 0 -> negate normal z
    VAR(PackedIntVector, m_TangentSigns);  // [2i] 0 -> negate z; [2i+1] > 0 -> w = 1, else -1
    VAR(PackedFloatVector, m_FloatColors); // RGBA, 4 floats per vertex
    VAR(PackedIntVector, m_BoneIndices);   // consumed in step with m_Weights
    VAR(PackedIntVector, m_Triangles);     // index buffer. If m_IndexFormat is UInt32 and m_NumItems / 2 == sum(indexCount), m_Data is read as raw u32 LE (AssetStudioMod #147 special case)
    le32 m_UVInfo;                         // enum UVInfoNibble per UV set
};
```

### struct PackedFloatVector
Source: `crates/unity-format/src/mesh.rs:662`.

```cpp
// File endianness.
struct PackedFloatVector {
    le32  m_NumItems; // 0x00
    lef32 m_Range;    // 0x04
    lef32 m_Start;    // 0x08
    lei32 len;        // 0x0C
    VAR(u8, m_Data, len); // items of m_BitSize bits, LSB-first across bytes; must hold (start + count) * bits bits
    ALIGN(4);
    u8 m_BitSize;     // 0..=32, else error. value = item * m_Range / (2^bits - 1) + m_Start; bits = 0 -> every value is m_Start (count capped at 2^24)
    ALIGN(4);
};
```

### struct PackedIntVector
Source: `crates/unity-format/src/mesh.rs:701`.

```cpp
// File endianness.
struct PackedIntVector {
    le32  m_NumItems; // 0x00
    lei32 len;        // 0x04
    VAR(u8, m_Data, len); // LSB-first bit packing, as struct PackedFloatVector
    ALIGN(4);
    u8 m_BitSize;     // 0..=32; 0 -> all items are 0
    ALIGN(4);
};
```

### struct StreamingInfo
Source: `crates/unity-format/src/classes.rs:438`.

```cpp
// File endianness.
struct StreamingInfo {
    le64 offset; // 0x00 byte offset within the resource node
    le32 size;   // 0x08 byte count; offset + size must lie in the node
    VAR(AlignedString, path); // e.g. "archive:/CAB-x/CAB-x.resS"; empty = not streamed. Matched by basename, case-insensitive, also trying the .resS, .resource and .assets.resS variants
};
```

### struct GLTextureSettings
Source: `crates/unity-format/src/texture.rs:129`.

```cpp
// File endianness. Fields read by name; offsets from
// `docs/protocol/unity-assetbundle.md` §6.8.
struct GLTextureSettings { // size: 24
    lei32 m_FilterMode; // 0x00 default 1
    lei32 m_Aniso;      // 0x04 default 1
    lef32 m_MipBias;    // 0x08 default 0
    lei32 m_WrapU;      // 0x0C default 0
    lei32 m_WrapV;      // 0x10 default 0
    lei32 m_WrapW;      // 0x14 default 0
};
```

### struct Texture2D
Source: `crates/unity-format/src/texture.rs:88`.

```cpp
// Class 28 (2022.2+ layout). TypeTree-driven. File endianness; pixel data is always
// decoded little-endian. Only mip 0 is decoded, to RGBA8 with Unity's bottom-up row order.
struct Texture2D {
    VAR(AlignedString, m_Name);
    lei32 m_Width;              // required; 0..=65536 (decoder: 1..=16384)
    lei32 m_Height;             // required; same bounds
    le32  m_CompleteImageSize;  // all mips
    lei32 m_TextureFormat;      // required; enum TextureFormat
    lei32 m_MipCount;           // default 1
    u8    m_IsReadable;         // bool; default false
    lei32 m_ImageCount;         // default 1
    lei32 m_TextureDimension;   // default 2
    GLTextureSettings m_TextureSettings;
    lei32 m_LightmapFormat;     // default 0
    lei32 m_ColorSpace;         // default 1; stored value, not interpreted
    VAR(u8, image_data, len);   // TypeTree field name "image data" (contains a space). Inline pixels; empty when streamed
    VAR(StreamingInfo, m_StreamData); // pixel source when `image data` is empty
};
```

### struct UnityTexEnv
Source: `crates/unity-format/src/classes.rs:322`.

```cpp
// File endianness.
struct UnityTexEnv { // size: 28
    UnityPPtr m_Texture;   // 0x00
    lef32     m_Scale[2];  // 0x0C default (1, 1)
    lef32     m_Offset[2]; // 0x14 default (0, 0)
};
```

### struct UnityPropertySheet
Source: `crates/unity-format/src/classes.rs:383`.

```cpp
// TypeTree-driven. File endianness. Each member is a struct TypeTreeMap (or an array
// of pair { first, second }, see struct Material).
struct UnityPropertySheet {
    VAR(TypeTreeMap, m_TexEnvs); // name -> struct UnityTexEnv; entries without a valid m_Texture dropped
    VAR(TypeTreeMap, m_Ints);    // name -> i32 (2021+)
    VAR(TypeTreeMap, m_Floats);  // name -> f32
    VAR(TypeTreeMap, m_Colors);  // name -> ColorRGBA { r, g, b, a } f32
};
```

### struct Material
Source: `crates/unity-format/src/classes.rs:375`.

```cpp
// Class 21 (2021.2.18+ layout). TypeTree-driven. File endianness. Property maps accept
// either a `map` or an array of `pair { first, second }`; keys are a string (2017+) or
// `FastPropertyName { name }`.
struct Material {
    VAR(AlignedString, m_Name);
    UnityPPtr m_Shader;                         // required
    VAR(AlignedString, m_ValidKeywords, count); // enabled keywords. If empty, the legacy m_ShaderKeywords string is split on whitespace instead
    VAR(AlignedString, m_InvalidKeywords, count);
    lei32 m_CustomRenderQueue;                  // default -1 = shader default
    VAR(TypeTreeMap, stringTagMap);             // string -> string
    VAR(UnityPropertySheet, m_SavedProperties);
};
```

### struct Shader
Source: `crates/unity-format/src/classes.rs:427`.

```cpp
// [uncertain] Class 48. TypeTree-driven. Only the name is read, to choose a
// substitute shader.
struct Shader {
    VAR(AlignedString, m_ParsedForm.m_Name); // [uncertain] tried first (5.5+ SerializedShader); path unconfirmed on a real bundle
    VAR(AlignedString, m_Name);              // fallback; empty names are treated as absent
};
```

### struct AssetInfo
Source: `crates/unity-format/src/classes.rs:462`.

```cpp
// File endianness.
struct AssetInfo { // size: 20
    lei32     preloadIndex; // 0x00 start in AssetBundle.m_PreloadTable
    lei32     preloadSize;  // 0x04 entry count; out-of-range slices yield nothing
    UnityPPtr asset;        // 0x08 required
};
```

### struct AssetBundle
Source: `crates/unity-format/src/classes.rs:504`.

```cpp
// Class 142, the bundle's manifest object. TypeTree-driven. File endianness.
struct AssetBundle {
    VAR(AlignedString, m_Name);
    VAR(UnityPPtr, m_PreloadTable, count);
    VAR(TypeTreeMap, m_Container); // asset path -> struct AssetInfo
    AssetInfo m_MainAsset;
    le32      m_RuntimeCompatibility;
    VAR(AlignedString, m_AssetBundleName);
    VAR(AlignedString, m_Dependencies, count);
    u8        m_IsStreamedSceneAssetBundle; // bool; true for world (scene) bundles
};
```

### struct Collider
Source: `crates/unity-format/src/colliders.rs:177`.

```cpp
// Fields common to BoxCollider (65), SphereCollider (135), CapsuleCollider (136) and
// MeshCollider (64). TypeTree-driven. File endianness.
struct Collider { // TypeTree-driven, order of the read fields
    VAR(UnityPPtr, m_GameObject); // collider skipped if it does not resolve to a scene node
    u8   m_Enabled;       // bool; default true
    u8   m_IsTrigger;     // bool; default false
    le32 m_ExcludeLayers; // BitField.m_Bits (or a bare integer); 0 if absent (Unity 2022+)
    le32 m_IncludeLayers; // same encoding as m_ExcludeLayers
};
```

### struct BoxCollider
Source: `crates/unity-format/src/colliders.rs:134`.

```cpp
// Class 65. Base fields are struct Collider.
struct BoxCollider {
    VAR(Collider, base);  // struct Collider fields first
    lef32 m_Size[3];   // required; full extents, finite
    lef32 m_Center[3]; // default 0
};
```

### struct SphereCollider
Source: `crates/unity-format/src/colliders.rs:137`.

```cpp
// Class 135. Base fields are struct Collider.
struct SphereCollider {
    VAR(Collider, base);  // struct Collider fields first
    lef32 m_Radius;    // required, finite
    lef32 m_Center[3]; // default 0
};
```

### struct CapsuleCollider
Source: `crates/unity-format/src/colliders.rs:140`.

```cpp
// Class 136. Base fields are struct Collider.
struct CapsuleCollider {
    VAR(Collider, base);  // struct Collider fields first
    lef32 m_Radius;    // required
    lef32 m_Height;    // required; total height including both caps
    lei32 m_Direction; // enum CapsuleDirection
    lef32 m_Center[3]; // default 0
};
```

### struct MeshCollider
Source: `crates/unity-format/src/colliders.rs:146`.

```cpp
// Class 64. Base fields are struct Collider.
struct MeshCollider {
    VAR(Collider, base);  // struct Collider fields first
    UnityPPtr m_Mesh;   // required. Resolved in the bundle; else, if the external is `unity default resources`, an enum BuiltinMeshPathID; else missing
    u8        m_Convex; // bool; default false
};
```

## Worked example

**1. UnityFS header** — the `spec_8_header_vector` test vector
(`crates/unity-format/src/bundle.rs:501`, also `docs/protocol/unity-assetbundle.md` §8). Size and
blocks-info sizes are placeholders; the test checks the field decode and the 0x32 → 0x40
alignment.

```
Offset  Bytes                                  Field
000000  55 6E 69 74 79 46 53 00                signature = "UnityFS"
000008  00 00 00 08                            version = 8
00000C  35 2E 78 2E 78 00                      unity_version = "5.x.x"
000012  32 30 32 32 2E 33 2E 32 32 66 31 00    unity_revision = "2022.3.22f1"
00001E  00 00 00 00 00 00 10 00                size = 0x1000
000026  00 00 00 5B                            compressed_blocks_info_size = 0x5B
00002A  00 00 00 99                            uncompressed_blocks_info_size = 0x99
00002E  00 00 02 43                            flags = 0x243 = Lz4Hc (3) | 0x40 Combined | 0x200 PadAtStart
000032  00 .. 00                               align(16) because version >= 7 -> blocks-info at 0x40
```

**2. Complete uncompressed bundle header + blocks-info** — the bundle built by
`test_build::build` in the `overlapping_nodes_rejected` test (`crates/unity-format/src/bundle.rs:593`)
before it is patched: nodes `("CAB-a", flags 4, 100 bytes)` and `("CAB-b", flags 0, 100 bytes)`,
`Comp::None`, one block, info not at end, no padding. Bytes regenerated from the builder's layout;
the test asserts node B's `offset` (100) at 0x7C.

```
Offset  Bytes                                            Field
000000  55 6E 69 74 79 46 53 00                          signature = "UnityFS"
000008  00 00 00 08                                      version = 8
00000C  35 2E 78 2E 78 00                                unity_version = "5.x.x"
000012  32 30 32 32 2E 33 2E 32 32 66 31 00              unity_revision = "2022.3.22f1"
00001E  00 00 00 00 00 00 00 00                          size = 0 (builder does not fill it)
000026  00 00 00 56                                      compressed_blocks_info_size = 0x56
00002A  00 00 00 56                                      uncompressed_blocks_info_size = 0x56
00002E  00 00 00 40                                      flags = 0x40 (None, Combined)
000032  00 .. 00                                         align(16)
        -- BlocksInfo (stored, 0x56 bytes) --
000040  00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00  uncompressed_data_hash (ignored)
000050  00 00 00 01                                      block_count = 1
000054  00 00 00 C8                                      blocks[0].uncompressed_size = 200
000058  00 00 00 C8                                      blocks[0].compressed_size = 200
00005C  00 00                                            blocks[0].flags = 0 (None)
00005E  00 00 00 02                                      node_count = 2
000062  00 00 00 00 00 00 00 00                          nodes[0].offset = 0
00006A  00 00 00 00 00 00 00 64                          nodes[0].size = 100
000072  00 00 00 04                                      nodes[0].flags = 4 (SerializedFile)
000076  43 41 42 2D 61 00                                nodes[0].path = "CAB-a"
00007C  00 00 00 00 00 00 00 64                          nodes[1].offset = 100
000084  00 00 00 00 00 00 00 64                          nodes[1].size = 100
00008C  00 00 00 00                                      nodes[1].flags = 0
000090  43 41 42 2D 62 00                                nodes[1].path = "CAB-b"
000096  ..                                               data block 0 (200 bytes): CAB-a then CAB-b
```

**3. SerializedFile v22 header + metadata start** — the `spec_8_serialized_header_vector` test
vector (`crates/unity-format/src/serialized.rs:599`). The test parses it and checks every field
below.

```
Offset  Bytes                                  Field
000000  00 00 00 00                            metadata_size (legacy) = 0
000004  00 00 00 00                            file_size (legacy) = 0
000008  00 00 00 16                            version = 22
00000C  00 00 00 00                            data_offset (legacy) = 0
000010  00                                     endian = 0 -> little-endian metadata
000011  00 00 00                               reserved
000014  00 00 12 34                            metadata_size = 0x1234
000018  00 00 00 00 00 01 00 00                file_size = 0x10000
000020  00 00 00 00 00 00 20 00                data_offset = 0x2000
000028  00 00 00 00 00 00 00 00                unknown
        -- SerializedFileMetadata (LE) --
000030  32 30 32 32 2E 33 2E 32 32 66 31 00    unity_version = "2022.3.22f1"
00003C  13 00 00 00                            target_platform = 19
000040  01                                     enable_type_tree = true
000041  00 00 00 00                            type_count = 0
000045  00 00 00 00                            object_count = 0
000049  00 00 00 00                            script_count = 0
00004D  00 00 00 00                            externals_count = 0
000051  00 00 00 00                            ref_type_count = 0
000055  00                                     user_information = ""
```

Verified with `cargo test -p unity-assets --lib -- spec_8 overlapping_nodes_rejected` (3 passed).

## Implementation map

| Item | Code |
|---|---|
| `enum ArchiveFlags` | `crates/unity-format/src/bundle.rs:10` (rule `:47`, gate `crates/unity-format/src/version.rs:41`) |
| `enum CompressionType`, `struct LzmaBlock` | `crates/unity-format/src/compression.rs:7`, `:76` |
| `enum StorageBlockFlags`, `enum NodeFlags` | `crates/unity-format/src/bundle.rs:28`, `:36` |
| `struct BundleHeader` (parse) | `crates/unity-format/src/bundle.rs:59` (`:128`) |
| `struct BlocksInfo`, `StorageBlock`, `DirectoryNode` | `crates/unity-format/src/bundle.rs:358`, `:80`, `:91` |
| Synthetic UnityFS builder | `crates/unity-format/src/bundle.rs:421` |
| `struct SerializedFileHeader`, metadata | `crates/unity-format/src/serialized.rs:47`, `:192` |
| `is_serialized_file` sanity check | `crates/unity-format/src/serialized.rs:168` |
| `struct UnitySerializedType` | `crates/unity-format/src/serialized.rs:62` (`:448`) |
| `struct ObjectInfo`, `ScriptType`, `FileIdentifier` | `crates/unity-format/src/serialized.rs:87`, `:104`, `:113` |
| `enum ClassID` | `crates/unity-format/src/serialized.rs:11` |
| Synthetic SerializedFile builder | `crates/unity-format/src/serialized.rs:519` |
| `struct TypeTreeBlob`, `TypeTreeNode`, `LegacyTypeTreeNode` | `crates/unity-format/src/typetree.rs:103`, `:11`, `:181` |
| `enum MetaFlag`, `enum CommonString` | `crates/unity-format/src/typetree.rs:7`, `:243` |
| TypeTree value reader, `TypeTreeArray`, `TypeTreeMap` | `crates/unity-format/src/value.rs:179`, `:315`, `:221` |
| `struct AlignedString` | `crates/unity-format/src/reader.rs:184` |
| `struct UnityPPtr`, `UnityAABB` | `crates/unity-format/src/classes.rs:11`, `:111` |
| PPtr resolution, resource lookup | `crates/unity-format/src/loader.rs:156`, `:118` |
| `struct GameObject`, `Transform`, `MeshFilter` | `crates/unity-format/src/classes.rs:130`, `:173`, `:208` |
| `struct Renderer`, `MeshRenderer`, `SkinnedMeshRenderer` | `crates/unity-format/src/classes.rs:227`, `:261`, `:280` |
| `struct Material`, `UnityPropertySheet`, `UnityTexEnv` | `crates/unity-format/src/classes.rs:375`, `:383`, `:322` |
| `struct Shader` | `crates/unity-format/src/classes.rs:427` |
| `struct StreamingInfo`, `AssetBundle`, `AssetInfo` | `crates/unity-format/src/classes.rs:438`, `:504`, `:462` |
| `struct Mesh`, `SubMesh` | `crates/unity-format/src/mesh.rs:279`, `:400` |
| `enum IndexFormat`, `GfxPrimitiveType` | `crates/unity-format/src/mesh.rs:12`, `:31` |
| `enum VertexChannel`, `VertexFormat`, `struct ChannelInfo`, `VertexData` | `crates/unity-format/src/mesh.rs:95`, `:107`, `:83`, `:573` |
| Stream layout | `crates/unity-format/src/mesh.rs:551` |
| Blend shapes | `crates/unity-format/src/mesh.rs:431` |
| `struct CompressedMesh`, `PackedFloatVector`, `PackedIntVector`, `enum UVInfoNibble` | `crates/unity-format/src/mesh.rs:780`, `:662`, `:701`, `:792` |
| `enum TextureFormat`, `struct Texture2D`, decoder | `crates/unity-format/src/texture.rs:13`, `:88`, `:232` |
| Colliders, `enum CapsuleDirection`, `enum BuiltinMeshPathID` | `crates/unity-format/src/colliders.rs:131`, `:144`, `:25` |

## Open questions

- `TODO` Real (non-synthetic) test vectors: every worked example is synthetic. A captured
  `.vrca`/`.vrcw` (or a locally built 2022.3.22f1 cube bundle) is needed to confirm the full path,
  including LZ4/LZMA blocks, type trees and class layouts.
- `[uncertain]` `NodeFlags` `0x4`: whether every Unity build sets it. The loader falls back to the
  header sanity check (`crates/unity-format/src/loader.rs:65`).
- `[uncertain]` Code vs doc: `docs/protocol/unity-assetbundle.md` §3.4 says that for v < 16
  `typeID` "equals classID". The code resolves the type by matching `type_id` (negative for script
  types) rather than the u16 `class_id` field (`crates/unity-format/src/serialized.rs:303`),
  following AssetStudio; covered by the `v15_script_object_resolves_type_by_type_id` test.
- `TODO` SerializedFile v ≥ 23: `docs/protocol` §3.3 says these use a different
  `TypeTreeNodeInfoHandler`; the code parses 23..40 with v22 rules and only warns
  (`crates/unity-format/src/serialized.rs:198`). Not reached by VRChat (v22).
- `TODO` UnityFS archive version 9: the per-block `u64 offset` is read but ignored; blocks are
  assumed contiguous (`crates/unity-format/src/bundle.rs:369`). Versions > 9 are parsed as v9.
- `[uncertain]` Code vs doc: `docs/protocol` §4.1 says `char` is 2 bytes (AssetStudio); the code
  reads 1 byte when the node's `byte_size` is 1 (`crates/unity-format/src/value.rs:196`).
- `[uncertain]` Possible bug: the CompressedMesh `m_Triangles` raw-u32 special case always decodes
  little-endian (`crates/unity-format/src/mesh.rs:906`), while every other index path honours the
  file endianness. Harmless for PC/Android (LE) files.
- `[uncertain]` Under the old flag rule only `0x200` is treated as encryption; `0x400`/`0x1000` are
  not checked (`crates/unity-format/src/bundle.rs:180`).
- `TODO` Common-string table: entries after `Hash128` (offset 1161) are not carried; unknown
  offsets become `<common:N>` (`crates/unity-format/src/typetree.rs:223`). Pin the 2022.3 list.
- `TODO` Whether `SubMesh.baseVertex` must be added to indices; left to the caller
  (`crates/unity-format/src/mesh.rs:360`).
- `TODO` `m_VariableBoneCountWeights` encoding; logged and ignored
  (`crates/unity-format/src/mesh.rs:307`).
- `TODO` Pre-2018 vertex channel layouts (< 14 channels) and pre-2019 `VertexFormat` numbering are
  not mapped (`crates/unity-format/src/mesh.rs:582`).
- `[uncertain]` Shader name path `m_ParsedForm.m_Name` unconfirmed on a real bundle
  (`crates/unity-format/src/classes.rs:428`).
- `[uncertain]` ASTC HDR formats 66..71 are run through the LDR ASTC decoder.
- `TODO` RGB9e5Float, PVRTC and ATC textures are not decoded (`crates/unity-format/src/texture.rs:333`).
- `TODO` Hard-coded (no type tree) class layouts are not implemented; objects without a type tree
  fail with `NoTypeTree` (`crates/unity-format/src/serialized.rs:429`). Whether VRChat bundles
  always carry type trees is unconfirmed.
- `[uncertain]` `enum BuiltinMeshPathID` values come from a single code comment.
- `TODO` `TerrainCollider` (154) and `Rigidbody` (54) are not read.
