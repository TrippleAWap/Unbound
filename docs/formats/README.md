# Binary format reference

The canonical spec for every enum, structure and byte layout OpenVRC reads or
writes, written as **C++ definitions**: `enum class` for enums, packed `struct`s
whose member comments start with the byte offset, wire byte order in the type
name (`be32`, `le16`), and `VAR(...)` for variable-size members. The vocabulary
is [`include/format_prelude.hpp`](include/format_prelude.hpp). The blocks are
real C++ — the checker compiles them and turns every offset/size comment into a
`static_assert` — so you can paste them into ImHex, IDA, Ghidra or 010 Editor.

Each page follows one fixed layout (Conventions → Overview → Enums → Structures
→ Worked example → Implementation map → Open questions), so any value is one
grep away:

```sh
rg '^### enum '   docs/formats      # every enum
rg '^### struct ' docs/formats      # every structure
```

`docs/protocol/` keeps the narrative, the investigation history and the dated
captures these pages are distilled from. When a page here and a note there
disagree, this page is meant to be right; if it isn't, fix it here and cite the
new source.

## Pages, bottom of the stack up

| Page | Covers | Implemented in |
|------|--------|----------------|
| [`photon-transport.md`](photon-transport.md) | eNet-style reliable UDP: datagram header, commands, fragmentation, Init handshake, encryption envelope | `crates/photon-transport`, `crates/photon-realtime/src/encryption.rs` |
| [`photon-serialization.md`](photon-serialization.md) | Protocol16 and Protocol18 value encodings, type codes, custom types | `crates/photon-proto` |
| [`photon-messages.md`](photon-messages.md) | OperationRequest / OperationResponse / Event bodies, every Photon code enum, per-operation parameter sets | `crates/photon-proto`, `crates/photon-realtime` |
| [`vrchat-events.md`](vrchat-events.md) | VRChat event codes and their payloads, moderation, player properties | `crates/vrc-net` |
| [`vrchat-movement.md`](vrchat-movement.md) | Movement, IK and avatar-parameter bit packing | `crates/vrc-net/src/movement.rs` |
| [`unity-assetbundle.md`](unity-assetbundle.md) | UnityFS bundles, SerializedFile, TypeTree, the asset classes the renderer loads | `crates/unity-format` |
| [`unity-shader.md`](unity-shader.md) | Shader platform blob (d3d11 programs, parameters, bind channels), the DXBC pieces we read, Unity's d3d11 compile recipe | `crates/shader-compiler` |

## Status tags

Unmarked = confirmed (matches a capture, a test vector or the tested
implementation). Anything else is marked inline in the comment: `[uncertain]`
(inferred, single source, or sources disagree — with the reason) or `TODO`
(unknown — with what is missing). VRChat values that changed over time are
split into a current type and a `…Hist2021` type.

## Adding or changing an entry

Follow `.claude/skills/document-binary-format/SKILL.md`, then run:

```sh
python scripts/check_format_docs.py
```

It checks section order and that every cited `Source: path:line` exists, then
compiles all pages as one translation unit with `clang++ -std=c++20`, including
a `static_assert` for every documented offset and size. Errors point at the
markdown line.

EasyAntiCheat/EOS internals are out of scope for these pages; see
`docs/protocol/vrchat-eac.md`.
