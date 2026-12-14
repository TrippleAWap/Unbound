// Shared vocabulary for the C++ definitions in docs/formats/*.md.
//
// Every ```cpp block in those pages is compiled after this header by
// scripts/check_format_docs.py (clang++ -std=c++20 -fsyntax-only), so the
// definitions are real, checkable C++ — not pseudo-code.
//
// Rules the pages follow:
//   * Structs are byte-packed (no implicit padding). Explicit padding is a
//     named member (`u8 pad[3];`) or `ALIGN(4)`.
//   * The type name carries the wire byte order: be32 = big-endian u32 on the
//     wire, le32 = little-endian. Plain u8/i8 have no order. In memory these are
//     ordinary integers; the alias is documentation.
//   * A member comment that starts with a hex offset (`// 0x04 ...`) is
//     turned into static_assert(offsetof(...) == 0x04) by the linter.
//     `struct X { // size: 12` becomes static_assert(sizeof(X) == 12).
//   * Anything whose size depends on data is written with VAR(...). VAR emits
//     no member, so a struct containing VAR describes wire ORDER, and members
//     after the first VAR carry no offset comment.
#pragma once
#include <cstddef>
#include <cstdint>

#pragma pack(push, 1)

using u8 = std::uint8_t;
using u16 = std::uint16_t;
using u32 = std::uint32_t;
using u64 = std::uint64_t;
using i8 = std::int8_t;
using i16 = std::int16_t;
using i32 = std::int32_t;
using i64 = std::int64_t;
using f32 = float;
using f64 = double;
using f16 = std::uint16_t; // IEEE 754 binary16, stored as raw bits

// Wire byte order is part of the type name.
using be16 = u16; using be32 = u32; using be64 = u64;
using le16 = u16; using le32 = u32; using le64 = u64;
using bei16 = i16; using bei32 = i32; using bei64 = i64;
using lei16 = i16; using lei32 = i32; using lei64 = i64;
using bef32 = f32; using bef64 = f64;
using lef32 = f32; using lef64 = f64;

// Variable-size primitives. Only ever used inside VAR(...).
struct varint;        // unsigned LEB128-style varint
struct zigzag_varint; // zigzag-encoded signed varint
struct cstring;       // NUL-terminated byte string
struct utf8;          // UTF-8 bytes, length given separately

// VAR(type, name, count-or-condition...) — a variable-size or conditional
// member, documented in place. Examples:
//   VAR(u8, payload, length - 12);
//   VAR(varint, count);
//   VAR(Entry, entries, count);
//   VAR(be32, crc, "present if crc_enabled");
#define VAR(...) static_assert(true, "")
// ALIGN(n) — reader skips to the next multiple of n from the stream start.
#define ALIGN(n) static_assert((n) > 0, "")
