#!/usr/bin/env bash
# Builds vkd3d-shader (Wine's DXBC -> SPIR-V translator, LGPL-2.1+) as one Windows DLL for the
# renderer's Vulkan backend, which loads it at runtime (crates/renderer/src/scene/vk/vkd3d.rs).
# Only libvkd3d-shader is built: no libvkd3d, utils or tools.
#
# usage: tools/vkd3d/build.sh <vkd3d-1.19.tar.xz> <dir with win_flex.exe and win_bison.exe>
#        [out dir, default target/vkd3d]
#
# Needs: MinGW-w64 gcc on PATH (or $CC), the Vulkan SDK ($VULKAN_SDK, for the SPIR-V headers).
# Get the tarball from https://dl.winehq.org/vkd3d/source/ and flex/bison from
# https://github.com/lexxmark/winflexbison/releases (portable zip).
set -euo pipefail

VERSION=1.19
SHA256=034613605baab8ba84674f8d272cf22b5e86bc6bc03fc5728ef9bce07308baa6

tarball=${1:?tarball}
flexbison=${2:?flex/bison dir}
out=${3:-target/vkd3d}
cc=${CC:-gcc}
sdk=${VULKAN_SDK:?set VULKAN_SDK}

echo "$SHA256  $tarball" | sha256sum -c - >/dev/null || {
    echo "checksum mismatch for $tarball (want vkd3d-$VERSION)" >&2
    exit 1
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tar --force-local -xJf "$tarball" -C "$work"
src=$work/vkd3d-$VERSION
sh=$src/libs/vkd3d-shader

# The HLSL front end and preprocessor parsers (the tarball ships their grammars only).
for p in hlsl preproc; do
    "$flexbison/win_flex.exe" --wincompat -o "$sh/$p.yy.c" "$sh/$p.l"
    "$flexbison/win_bison.exe" -d -o "$sh/$p.tab.c" "$sh/$p.y"
done

# What configure would find with MinGW-w64.
cat >"$src/include/config.h" <<EOF
#define PACKAGE_NAME "vkd3d"
#define PACKAGE_VERSION "$VERSION"
#define PACKAGE_STRING "vkd3d $VERSION"
#define HAVE_ATOMIC_EXCHANGE_N 1
#define HAVE_BUILTIN_ADD_OVERFLOW 1
#define HAVE_BUILTIN_CLZ 1
#define HAVE_BUILTIN_CTZ 1
#define HAVE_BUILTIN_POPCOUNT 1
#define HAVE_SYNC_ADD_AND_FETCH 1
#define HAVE_SYNC_BOOL_COMPARE_AND_SWAP 1
#define HAVE_DECL_PROGRAM_INVOCATION_NAME 0
#define HAVE_INTTYPES_H 1
#define HAVE_STDINT_H 1
#define HAVE_STDIO_H 1
#define HAVE_STDLIB_H 1
#define HAVE_STRINGS_H 1
#define HAVE_STRING_H 1
#define HAVE_SYS_STAT_H 1
#define HAVE_SYS_TYPES_H 1
#define HAVE_UNISTD_H 1
#define HAVE_WCHAR_H 1
#define HAVE_SPIRV_UNIFIED1_SPIRV_H 1
#define HAVE_SPIRV_UNIFIED1_GLSL_STD_450_H 1
EOF

# Generated from git in a checkout; a release has no VCS id.
echo '#define VKD3D_VCS_ID ""' >"$src/include/private/vkd3d_version.h"

mkdir -p "$out"
sources=("$src"/libs/vkd3d-common/{blob,debug,error,memory,utf8}.c)
for f in checksum d3d_asm d3dbc dxbc dxil fx glsl hlsl hlsl_codegen hlsl_constant_ops ir msl \
    spirv tpf vkd3d_shader_main hlsl.tab hlsl.yy preproc.tab preproc.yy; do
    sources+=("$sh/$f.c")
done
"$cc" -shared -O2 -pipe -std=gnu11 -w \
    -D_WIN32_WINNT=0x0600 -DHAVE_CONFIG_H -DLIBVKD3D_SHADER_SOURCE \
    -DVKD3D_DEBUG_ENV=VKD3D_SHADER_DEBUG \
    -I"$src/include" -I"$src/include/private" -I"$sh" -I"$sdk/Include" \
    "${sources[@]}" \
    -static -static-libgcc -lm \
    -o "$out/vkd3d-shader.dll"
cp "$src/COPYING" "$out/vkd3d-COPYING.txt"
cp "$src/LICENSE" "$out/vkd3d-LICENSE.txt"
cp "$src/AUTHORS" "$out/vkd3d-AUTHORS.txt"
echo "built $out/vkd3d-shader.dll (vkd3d-shader $VERSION)"
