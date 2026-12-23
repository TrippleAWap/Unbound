using UnityEngine.Experimental.Rendering;
using UnityEngine.Rendering;
using UnityShim;
using UnityShim.Assets;

namespace UnityEngine;

public enum TextureWrapMode { Repeat, Clamp, Mirror, MirrorOnce }
public enum FilterMode { Point, Bilinear, Trilinear }
public enum TextureFormat
{
    Alpha8 = 1, ARGB4444, RGB24, RGBA32, ARGB32, RGB565 = 7, R16 = 9, DXT1, DXT5 = 12, RGBA4444, BGRA32,
    RHalf, RGHalf, RGBAHalf, RFloat, RGFloat, RGBAFloat, YUY2, RGB9e5Float, BC6H = 24, BC7, BC4, BC5,
    DXT1Crunched, DXT5Crunched, ETC_RGB4 = 34, ETC2_RGB = 45, ETC2_RGBA1, ETC2_RGBA8,
    ASTC_4x4, ASTC_5x5, ASTC_6x6, ASTC_8x8, ASTC_10x10, ASTC_12x12, RG16 = 62, R8, ETC_RGB4Crunched, ETC2_RGBA8Crunched,
    RG32 = 72, RGB48, RGBA64,
}

public class Texture : Object
{
    public virtual int width { get; set; }
    public virtual int height { get; set; }
    public virtual TextureDimension dimension => TextureDimension.Unknown;
    public virtual bool isReadable => false;
    public Vector2 texelSize => new(1f / width, 1f / height);
    public FilterMode filterMode { get; set; } = FilterMode.Bilinear;
    public TextureWrapMode wrapMode
    {
        get => wrapModeU;
        set => (wrapModeU, wrapModeV, wrapModeW) = (value, value, value);
    }
    public TextureWrapMode wrapModeU { get; set; }
    public TextureWrapMode wrapModeV { get; set; }
    public TextureWrapMode wrapModeW { get; set; }
    public int anisoLevel { get; set; } = 1;
    public float mipMapBias { get; set; }
    public int mipmapCount { get; protected set; } = 1;
    /// <summary>How pixels are read here. Builds compress them later.</summary>
    public GraphicsFormat graphicsFormat => GraphicsFormat.R8G8B8A8_SRGB;
}

/// <summary>Imported textures can be read. Making new ones needs what only Unity has here.</summary>
public class Texture2D : Texture
{
    private Color32[]? pixels;

    public Texture2D(int width, int height) => (this.width, this.height) = (width, height);
    public Texture2D(int width, int height, TextureFormat format, bool mipChain) : this(width, height) => this.format = format;
    public Texture2D(int width, int height, TextureFormat format, bool mipChain, bool linear)
        : this(width, height, format, mipChain) { }

    public TextureFormat format { get; } = TextureFormat.RGBA32;
    public override TextureDimension dimension => TextureDimension.Tex2D;
    public override bool isReadable => File is not null;

    public static Texture2D whiteTexture { get; } = new(4, 4);
    public static Texture2D blackTexture { get; } = new(4, 4);

    public Color32[] GetPixels32() => (Color32[])Pixels.Clone();
    public Color[] GetPixels() => Array.ConvertAll(Pixels, p => (Color)p);
    public Color GetPixel(int x, int y) => Pixels[y * width + x];

    private Color32[] Pixels => pixels ??=
        File is { } file && AssetStore.TexturePixels(file.Guid) is { Length: > 0 } read && read.Length == width * height * 4
            ? System.Runtime.InteropServices.MemoryMarshal.Cast<byte, Color32>(read).ToArray()
            : throw new MissingApiException($"the pixels of {name} can't be read here");
}

public class Texture2DArray : Texture
{
    public int depth { get; private set; } = 1;
    public override TextureDimension dimension => TextureDimension.Tex2DArray;
}
public class Texture3D : Texture
{
    public int depth { get; private set; } = 1;
    public override TextureDimension dimension => TextureDimension.Tex3D;
}
public class CubemapArray : Texture
{
    public int cubemapCount { get; private set; } = 1;
    public override TextureDimension dimension => TextureDimension.CubeArray;
}
public class Cubemap : Texture
{
    public override TextureDimension dimension => TextureDimension.Cube;
}
public class RenderTexture : Texture
{
    public int volumeDepth { get; set; } = 1;
    public override TextureDimension dimension => TextureDimension.Tex2D;
}
