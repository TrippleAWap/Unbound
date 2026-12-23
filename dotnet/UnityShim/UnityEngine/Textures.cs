namespace UnityEngine;

public enum TextureWrapMode { Repeat, Clamp, Mirror, MirrorOnce }
public enum FilterMode { Point, Bilinear, Trilinear }
public enum TextureFormat
{
    Alpha8 = 1, ARGB4444, RGB24, RGBA32, ARGB32, RGB565 = 7, R16 = 9, DXT1, DXT5 = 12, RGBA4444, BGRA32,
    RHalf, RGHalf, RGBAHalf, RFloat, RGFloat, RGBAFloat, BC6H = 24, BC7, BC4, BC5, RG16 = 62, R8,
}

public class Texture : Object
{
    public virtual int width { get; set; }
    public virtual int height { get; set; }
    public Vector2 texelSize => new(1f / width, 1f / height);
    public FilterMode filterMode { get; set; } = FilterMode.Bilinear;
    public TextureWrapMode wrapMode { get; set; }
    public int anisoLevel { get; set; } = 1;
}

/// <summary>Sizes are known; pixels are not read.</summary>
public class Texture2D : Texture
{
    public Texture2D(int width, int height) => (this.width, this.height) = (width, height);
    public Texture2D(int width, int height, TextureFormat format, bool mipChain) : this(width, height) => this.format = format;
    public Texture2D(int width, int height, TextureFormat format, bool mipChain, bool linear)
        : this(width, height, format, mipChain) { }

    public TextureFormat format { get; } = TextureFormat.RGBA32;

    public static Texture2D whiteTexture { get; } = new(4, 4);
    public static Texture2D blackTexture { get; } = new(4, 4);
}

public class Texture2DArray : Texture { }
public class Texture3D : Texture { }
public class Cubemap : Texture { }
public class RenderTexture : Texture { }
