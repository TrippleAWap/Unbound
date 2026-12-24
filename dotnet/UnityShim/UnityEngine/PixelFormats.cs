using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using UnityEngine.Experimental.Rendering;

namespace UnityEngine;

/// <summary>How textures of each format keep their pixels.</summary>
internal static class PixelFormats
{
    /// <summary>Blocks of pixels that take <paramref name="Bytes"/> each; uncompressed formats have
    /// blocks of one.</summary>
    public readonly record struct Shape(TextureFormat Format, GraphicsFormat Linear, GraphicsFormat Srgb, int Block, int Bytes)
    {
        public bool IsCompressed => Block > 1;
        public int SizeOf(int width, int height) => (width + Block - 1) / Block * ((height + Block - 1) / Block) * Bytes;
    }

    private static readonly Shape[] Shapes =
    [
        new(TextureFormat.RGBA32, GraphicsFormat.R8G8B8A8_UNorm, GraphicsFormat.R8G8B8A8_SRGB, 1, 4),
        new(TextureFormat.ARGB32, GraphicsFormat.R8G8B8A8_UNorm, GraphicsFormat.R8G8B8A8_SRGB, 1, 4),
        new(TextureFormat.BGRA32, GraphicsFormat.B8G8R8A8_UNorm, GraphicsFormat.B8G8R8A8_SRGB, 1, 4),
        new(TextureFormat.RGB24, GraphicsFormat.R8G8B8_UNorm, GraphicsFormat.R8G8B8_SRGB, 1, 3),
        new(TextureFormat.R8, GraphicsFormat.R8_UNorm, GraphicsFormat.R8_SRGB, 1, 1),
        new(TextureFormat.Alpha8, GraphicsFormat.R8_UNorm, GraphicsFormat.R8_UNorm, 1, 1),
        new(TextureFormat.RG16, GraphicsFormat.R8G8_UNorm, GraphicsFormat.R8G8_SRGB, 1, 2),
        new(TextureFormat.RGB565, GraphicsFormat.B5G6R5_UNormPack16, GraphicsFormat.B5G6R5_UNormPack16, 1, 2),
        new(TextureFormat.ARGB4444, GraphicsFormat.B4G4R4A4_UNormPack16, GraphicsFormat.B4G4R4A4_UNormPack16, 1, 2),
        new(TextureFormat.RGBA4444, GraphicsFormat.B4G4R4A4_UNormPack16, GraphicsFormat.B4G4R4A4_UNormPack16, 1, 2),
        new(TextureFormat.R16, GraphicsFormat.R16_UNorm, GraphicsFormat.R16_UNorm, 1, 2),
        new(TextureFormat.RG32, GraphicsFormat.R16G16_UNorm, GraphicsFormat.R16G16_UNorm, 1, 4),
        new(TextureFormat.RGBA64, GraphicsFormat.R16G16B16A16_UNorm, GraphicsFormat.R16G16B16A16_UNorm, 1, 8),
        new(TextureFormat.RHalf, GraphicsFormat.R16_SFloat, GraphicsFormat.R16_SFloat, 1, 2),
        new(TextureFormat.RGHalf, GraphicsFormat.R16G16_SFloat, GraphicsFormat.R16G16_SFloat, 1, 4),
        new(TextureFormat.RGBAHalf, GraphicsFormat.R16G16B16A16_SFloat, GraphicsFormat.R16G16B16A16_SFloat, 1, 8),
        new(TextureFormat.RFloat, GraphicsFormat.R32_SFloat, GraphicsFormat.R32_SFloat, 1, 4),
        new(TextureFormat.RGFloat, GraphicsFormat.R32G32_SFloat, GraphicsFormat.R32G32_SFloat, 1, 8),
        new(TextureFormat.RGBAFloat, GraphicsFormat.R32G32B32A32_SFloat, GraphicsFormat.R32G32B32A32_SFloat, 1, 16),
        new(TextureFormat.DXT1, GraphicsFormat.RGBA_DXT1_UNorm, GraphicsFormat.RGBA_DXT1_SRGB, 4, 8),
        new(TextureFormat.DXT5, GraphicsFormat.RGBA_DXT5_UNorm, GraphicsFormat.RGBA_DXT5_SRGB, 4, 16),
        new(TextureFormat.DXT1Crunched, GraphicsFormat.RGBA_DXT1_UNorm, GraphicsFormat.RGBA_DXT1_SRGB, 4, 8),
        new(TextureFormat.DXT5Crunched, GraphicsFormat.RGBA_DXT5_UNorm, GraphicsFormat.RGBA_DXT5_SRGB, 4, 16),
        new(TextureFormat.BC4, GraphicsFormat.R_BC4_UNorm, GraphicsFormat.R_BC4_UNorm, 4, 8),
        new(TextureFormat.BC5, GraphicsFormat.RG_BC5_UNorm, GraphicsFormat.RG_BC5_UNorm, 4, 16),
        new(TextureFormat.BC6H, GraphicsFormat.RGB_BC6H_UFloat, GraphicsFormat.RGB_BC6H_UFloat, 4, 16),
        new(TextureFormat.BC7, GraphicsFormat.RGBA_BC7_UNorm, GraphicsFormat.RGBA_BC7_SRGB, 4, 16),
        new(TextureFormat.ASTC_4x4, GraphicsFormat.RGBA_ASTC4X4_UNorm, GraphicsFormat.RGBA_ASTC4X4_SRGB, 4, 16),
        new(TextureFormat.ASTC_5x5, GraphicsFormat.RGBA_ASTC5X5_UNorm, GraphicsFormat.RGBA_ASTC5X5_SRGB, 5, 16),
        new(TextureFormat.ASTC_6x6, GraphicsFormat.RGBA_ASTC6X6_UNorm, GraphicsFormat.RGBA_ASTC6X6_SRGB, 6, 16),
        new(TextureFormat.ASTC_8x8, GraphicsFormat.RGBA_ASTC8X8_UNorm, GraphicsFormat.RGBA_ASTC8X8_SRGB, 8, 16),
        new(TextureFormat.ASTC_10x10, GraphicsFormat.RGBA_ASTC10X10_UNorm, GraphicsFormat.RGBA_ASTC10X10_SRGB, 10, 16),
        new(TextureFormat.ASTC_12x12, GraphicsFormat.RGBA_ASTC12X12_UNorm, GraphicsFormat.RGBA_ASTC12X12_SRGB, 12, 16),
    ];

    public static Shape Of(TextureFormat format) => Array.Find(Shapes, s => s.Format == format) is { Bytes: > 0 } shape
        ? shape
        : throw new UnityShim.MissingApiException($"textures of format {format} aren't supported here");

    public static Shape Of(GraphicsFormat format) => Array.Find(Shapes, s => s.Linear == format || s.Srgb == format);

    public static bool IsCrunched(TextureFormat format) => format is TextureFormat.DXT1Crunched or TextureFormat.DXT5Crunched;

    /// <summary>Whether it holds more than 8 bits of a channel.</summary>
    public static bool HasFloats(TextureFormat format) => format is TextureFormat.R16 or TextureFormat.RG32 or TextureFormat.RGBA64
        or TextureFormat.RHalf or TextureFormat.RGHalf or TextureFormat.RGBAHalf
        or TextureFormat.RFloat or TextureFormat.RGFloat or TextureFormat.RGBAFloat or TextureFormat.BC6H;

    public static Color Read(ReadOnlySpan<byte> at, TextureFormat format)
    {
        ushort Short(int index, ReadOnlySpan<byte> from) => MemoryMarshal.Read<ushort>(from[(index * 2)..]);
        float Half(int index, ReadOnlySpan<byte> from) => (float)MemoryMarshal.Read<Half>(from[(index * 2)..]);
        float Float(int index, ReadOnlySpan<byte> from) => MemoryMarshal.Read<float>(from[(index * 4)..]);
        float Bits(int value, int shift, int count) => (value >> shift & (1 << count) - 1) / (float)((1 << count) - 1);
        return format switch
        {
            TextureFormat.RGBA32 => new Color32(at[0], at[1], at[2], at[3]),
            TextureFormat.ARGB32 => new Color32(at[1], at[2], at[3], at[0]),
            TextureFormat.BGRA32 => new Color32(at[2], at[1], at[0], at[3]),
            TextureFormat.RGB24 => new Color32(at[0], at[1], at[2], 255),
            TextureFormat.R8 => new Color(at[0] / 255f, 0, 0),
            TextureFormat.Alpha8 => new Color(1, 1, 1, at[0] / 255f),
            TextureFormat.RG16 => new Color(at[0] / 255f, at[1] / 255f, 0),
            TextureFormat.RGB565 => new(Bits(Short(0, at), 11, 5), Bits(Short(0, at), 5, 6), Bits(Short(0, at), 0, 5)),
            TextureFormat.ARGB4444 => new(Bits(Short(0, at), 8, 4), Bits(Short(0, at), 4, 4), Bits(Short(0, at), 0, 4), Bits(Short(0, at), 12, 4)),
            TextureFormat.RGBA4444 => new(Bits(Short(0, at), 12, 4), Bits(Short(0, at), 8, 4), Bits(Short(0, at), 4, 4), Bits(Short(0, at), 0, 4)),
            TextureFormat.R16 => new(Short(0, at) / 65535f, 0, 0),
            TextureFormat.RG32 => new(Short(0, at) / 65535f, Short(1, at) / 65535f, 0),
            TextureFormat.RGBA64 => new(Short(0, at) / 65535f, Short(1, at) / 65535f, Short(2, at) / 65535f, Short(3, at) / 65535f),
            TextureFormat.RHalf => new(Half(0, at), 0, 0),
            TextureFormat.RGHalf => new(Half(0, at), Half(1, at), 0),
            TextureFormat.RGBAHalf => new(Half(0, at), Half(1, at), Half(2, at), Half(3, at)),
            TextureFormat.RFloat => new(Float(0, at), 0, 0),
            TextureFormat.RGFloat => new(Float(0, at), Float(1, at), 0),
            TextureFormat.RGBAFloat => new(Float(0, at), Float(1, at), Float(2, at), Float(3, at)),
            _ => throw new UnityShim.MissingApiException($"pixels of format {format} can't be read here"),
        };
    }

    public static void Write(Span<byte> at, TextureFormat format, Color color)
    {
        static int Bits(float value, int shift, int count) =>
            (int)MathF.Round(Mathf.Clamp01(value) * ((1 << count) - 1)) << shift;
        void Shorts(Span<byte> to, params ReadOnlySpan<int> values)
        {
            for (var i = 0; i < values.Length; i++)
                MemoryMarshal.Write(to[(i * 2)..], (ushort)values[i]);
        }
        void Halves(Span<byte> to, params ReadOnlySpan<float> values)
        {
            for (var i = 0; i < values.Length; i++)
                MemoryMarshal.Write(to[(i * 2)..], (Half)values[i]);
        }
        void Floats(Span<byte> to, params ReadOnlySpan<float> values) => MemoryMarshal.AsBytes(values).CopyTo(to);
        Color32 c = color;
        switch (format)
        {
            case TextureFormat.RGBA32: (at[0], at[1], at[2], at[3]) = (c.r, c.g, c.b, c.a); break;
            case TextureFormat.ARGB32: (at[0], at[1], at[2], at[3]) = (c.a, c.r, c.g, c.b); break;
            case TextureFormat.BGRA32: (at[0], at[1], at[2], at[3]) = (c.b, c.g, c.r, c.a); break;
            case TextureFormat.RGB24: (at[0], at[1], at[2]) = (c.r, c.g, c.b); break;
            case TextureFormat.R8: at[0] = c.r; break;
            case TextureFormat.Alpha8: at[0] = c.a; break;
            case TextureFormat.RG16: (at[0], at[1]) = (c.r, c.g); break;
            case TextureFormat.RGB565: Shorts(at, Bits(color.r, 11, 5) | Bits(color.g, 5, 6) | Bits(color.b, 0, 5)); break;
            case TextureFormat.ARGB4444:
                Shorts(at, Bits(color.a, 12, 4) | Bits(color.r, 8, 4) | Bits(color.g, 4, 4) | Bits(color.b, 0, 4));
                break;
            case TextureFormat.RGBA4444:
                Shorts(at, Bits(color.r, 12, 4) | Bits(color.g, 8, 4) | Bits(color.b, 4, 4) | Bits(color.a, 0, 4));
                break;
            case TextureFormat.R16: Shorts(at, Bits(color.r, 0, 16)); break;
            case TextureFormat.RG32: Shorts(at, Bits(color.r, 0, 16), Bits(color.g, 0, 16)); break;
            case TextureFormat.RGBA64:
                Shorts(at, Bits(color.r, 0, 16), Bits(color.g, 0, 16), Bits(color.b, 0, 16), Bits(color.a, 0, 16));
                break;
            case TextureFormat.RHalf: Halves(at, color.r); break;
            case TextureFormat.RGHalf: Halves(at, color.r, color.g); break;
            case TextureFormat.RGBAHalf: Halves(at, color.r, color.g, color.b, color.a); break;
            case TextureFormat.RFloat: Floats(at, color.r); break;
            case TextureFormat.RGFloat: Floats(at, color.r, color.g); break;
            case TextureFormat.RGBAFloat: Floats(at, color.r, color.g, color.b, color.a); break;
            default: throw new UnityShim.MissingApiException($"pixels of format {format} can't be set");
        }
    }

    /// <summary>Changes pixels from one uncompressed format to another.</summary>
    public static void Convert(ReadOnlySpan<byte> from, TextureFormat source, Span<byte> to, TextureFormat target)
    {
        if (source == target)
        {
            from.CopyTo(to);
            return;
        }
        var (step, targetStep) = (Of(source).Bytes, Of(target).Bytes);
        for (int read = 0, write = 0; read < from.Length; read += step, write += targetStep)
            Write(to[write..], target, Read(from[read..], source));
    }
}
