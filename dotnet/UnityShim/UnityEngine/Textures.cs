using UnityEngine.Experimental.Rendering;
using UnityEngine.Rendering;
using UnityShim.Assets;
using UnityShim.Yaml;

namespace UnityEngine;

public enum TextureWrapMode { Repeat, Clamp, Mirror, MirrorOnce }
public enum FilterMode { Point, Bilinear, Trilinear }
public enum TextureFormat
{
    Alpha8 = 1, ARGB4444, RGB24, RGBA32, ARGB32, RGB565 = 7, R16 = 9, DXT1, DXT5 = 12, RGBA4444, BGRA32,
    RHalf, RGHalf, RGBAHalf, RFloat, RGFloat, RGBAFloat, YUY2, RGB9e5Float, BC6H = 24, BC7, BC4, BC5,
    DXT1Crunched, DXT5Crunched, ETC_RGB4 = 34, EAC_R = 41, EAC_R_SIGNED, EAC_RG, EAC_RG_SIGNED, ETC2_RGB = 45, ETC2_RGBA1, ETC2_RGBA8,
    ASTC_4x4, ASTC_5x5, ASTC_6x6, ASTC_8x8, ASTC_10x10, ASTC_12x12, RG16 = 62, R8, ETC_RGB4Crunched, ETC2_RGBA8Crunched,
    RG32 = 72, RGB48, RGBA64,
}

/// <summary>A texture's settings are where its file has them, so that saved and imported ones
/// work the same.</summary>
public class Texture : Object
{
    private const string Settings = "m_TextureSettings";

    public virtual int width { get => Node.Int("m_Width"); set => SetField("m_Width", YamlNode.Scalar(value)); }
    public virtual int height { get => Node.Int("m_Height"); set => SetField("m_Height", YamlNode.Scalar(value)); }
    public virtual TextureDimension dimension => TextureDimension.Unknown;
    public virtual bool isReadable => Node.Bool("m_IsReadable");
    public Vector2 texelSize => new(1f / width, 1f / height);
    public FilterMode filterMode
    {
        get => (FilterMode)Setting("m_FilterMode", (int)FilterMode.Bilinear);
        set => SetSetting("m_FilterMode", YamlNode.Scalar((int)value));
    }
    public TextureWrapMode wrapMode
    {
        get => wrapModeU;
        set => (wrapModeU, wrapModeV, wrapModeW) = (value, value, value);
    }
    public TextureWrapMode wrapModeU { get => Wrap("m_WrapU"); set => SetSetting("m_WrapU", YamlNode.Scalar((int)value)); }
    public TextureWrapMode wrapModeV { get => Wrap("m_WrapV"); set => SetSetting("m_WrapV", YamlNode.Scalar((int)value)); }
    public TextureWrapMode wrapModeW { get => Wrap("m_WrapW"); set => SetSetting("m_WrapW", YamlNode.Scalar((int)value)); }
    public int anisoLevel { get => Setting("m_Aniso", 1); set => SetSetting("m_Aniso", YamlNode.Scalar(value)); }
    public float mipMapBias
    {
        get => Node.Find(Settings)?.Float("m_MipBias") ?? 0;
        set => SetSetting("m_MipBias", YamlNode.Scalar(value));
    }
    public int mipmapCount => Math.Max(1, Node.Int("m_MipCount", 1));
    public virtual bool isDataSRGB => Node.Int("m_ColorSpace", 1) == 1;
    public virtual GraphicsFormat graphicsFormat => GraphicsFormatUtility.GetGraphicsFormat(FormatOfFile, isDataSRGB);

    private protected TextureFormat FormatOfFile
    {
        get => (TextureFormat)Node.Int("m_TextureFormat", (int)TextureFormat.RGBA32);
        set => SetField("m_TextureFormat", YamlNode.Scalar((int)value));
    }

    private int Setting(string key, int otherwise) => Node.Find(Settings)?.Int(key, otherwise) ?? otherwise;
    // Files have -1 for the project's default.
    private TextureWrapMode Wrap(string key) => (TextureWrapMode)Math.Max(0, Setting(key, 0));

    private void SetSetting(string key, YamlNode value)
    {
        Node.MapAt(Settings).Set(key, value);
        MarkDirty();
    }

    private protected void Describe(int width, int height, TextureFormat format, int mipmaps, bool isSrgb)
    {
        (this.width, this.height, FormatOfFile) = (width, height, format);
        SetField("m_MipCount", YamlNode.Scalar(mipmaps));
        SetField("m_ColorSpace", YamlNode.Scalar(isSrgb));
    }

    internal static int FullMipCount(int width, int height) => 1 + System.Numerics.BitOperations.Log2((uint)Math.Max(width, height));

    internal void Describe(ImportedTexture imported)
    {
        var (width, height) = (imported.Width, imported.Height);
        Describe(width, height, TextureFormat.RGBA32, imported.HasMipmaps ? FullMipCount(width, height) : 1, imported.IsSrgb);
        (filterMode, anisoLevel, mipMapBias) = ((FilterMode)imported.Filter, imported.Aniso, imported.MipBias);
        SetSetting("m_WrapU", YamlNode.Scalar(imported.WrapU));
        SetSetting("m_WrapV", YamlNode.Scalar(imported.WrapV));
        SetField("m_IsReadable", YamlNode.Scalar(imported.IsReadable));
        SetField("m_StreamingMipmaps", YamlNode.Scalar(imported.IsStreaming));
        SetField("m_StreamingMipmapsPriority", YamlNode.Scalar(0));
    }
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
