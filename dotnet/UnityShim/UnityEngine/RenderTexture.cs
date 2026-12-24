using UnityEngine.Experimental.Rendering;
using UnityEngine.Rendering;
using UnityShim.Assets;

namespace UnityEngine;

public enum RenderTextureFormat
{
    ARGB32, Depth, ARGBHalf, Shadowmap, RGB565, ARGB4444, ARGB1555, Default, ARGB2101010, DefaultHDR, ARGB64, ARGBFloat,
    RGFloat, RGHalf, RFloat, RHalf, R8, ARGBInt, RGInt, RInt, BGRA32, RGB111110Float = 22, RG32, RGBAUShort, RG16,
    BGRA10101010_XR, BGR101010_XR, R16,
}
public enum RenderTextureReadWrite { Default, Linear, sRGB }
[Flags]
public enum RenderTextureMemoryless { None, Color, Depth, MSAA = 4 }
public enum VRTextureUsage { None, OneEye, TwoEyes, DeviceSpecific }

public struct RenderTextureDescriptor(int width, int height, GraphicsFormat colorFormat, int depthBufferBits)
{
    public RenderTextureDescriptor(int width, int height)
        : this(width, height, GraphicsFormat.R8G8B8A8_SRGB, 0) { }
    public RenderTextureDescriptor(int width, int height, RenderTextureFormat colorFormat, int depthBufferBits)
        : this(width, height, GraphicsFormatUtility.GetGraphicsFormat(colorFormat, RenderTextureReadWrite.Default), depthBufferBits) { }

    public int width { get; set; } = width;
    public int height { get; set; } = height;
    public GraphicsFormat graphicsFormat { get; set; } = colorFormat;
    public int depthBufferBits { get; set; } = depthBufferBits;
}

public class RenderTexture : Texture
{
    private int? canvas;

    public RenderTexture(int width, int height, int depth, GraphicsFormat format)
    {
        (this.width, this.height) = (width, height);
        (this.depth, graphicsFormat) = (depth, format);
    }
    public RenderTexture(int width, int height, int depth) : this(width, height, depth, RenderTextureFormat.Default) { }
    public RenderTexture(int width, int height, int depth, RenderTextureFormat format)
        : this(width, height, depth, format, RenderTextureReadWrite.Default) { }
    public RenderTexture(int width, int height, int depth, RenderTextureFormat format, RenderTextureReadWrite readWrite)
        : this(width, height, depth, GraphicsFormatUtility.GetGraphicsFormat(format, readWrite)) { }
    public RenderTexture(RenderTextureDescriptor desc) : this(desc.width, desc.height, desc.depthBufferBits, desc.graphicsFormat) { }
    public RenderTexture(RenderTexture textureToCopy)
        : this(textureToCopy.width, textureToCopy.height, textureToCopy.depth, textureToCopy.graphicsFormat) { }

    /// <summary>What drawing without a target goes to, and what pixels are read from.</summary>
    public static RenderTexture? active { get; set; }

    public int depth { get; set; }
    public int volumeDepth { get; set; } = 1;
    public int antiAliasing { get; set; } = 1;
    public bool sRGB => isDataSRGB;
    public override TextureDimension dimension => TextureDimension.Tex2D;
    public override bool isReadable => false;
    public override GraphicsFormat graphicsFormat { get; }
    public override bool isDataSRGB => GraphicsFormatUtility.IsSRGBFormat(graphicsFormat);

    internal bool HasFloats => PixelFormats.HasFloats(TexelFormat);
    private TextureFormat TexelFormat => PixelFormats.Of(graphicsFormat) is { Bytes: > 0 } shape
        ? shape.Format
        : throw new UnityShim.MissingApiException($"drawing into {graphicsFormat} textures isn't supported here");

    /// <summary>The number the graphics card knows it by.</summary>
    internal int Canvas
    {
        get
        {
            if (canvas is null)
                Fill(default);
            return canvas!.Value;
        }
    }

    public bool IsCreated() => canvas is not null;
    public bool Create() => Canvas > 0;

    internal void Fill(Color color)
    {
        canvas ??= GraphicsCard.NewId();
        GraphicsCard.Stretch(this, canvas.Value, color);
    }

    public void Release()
    {
        if (canvas is { } made)
            GraphicsCard.Forget(made);
        canvas = null;
    }
    private protected override void OnDestroying() => Release();

    /// <summary>What it shows, from the bottom row up, with only the channels its format has.</summary>
    internal (byte[] Texels, TextureFormat Format) Read()
    {
        var (texels, drawn) = (GraphicsCard.Read(Canvas), HasFloats ? TextureFormat.RGBAHalf : TextureFormat.RGBA32);
        if (TexelFormat is TextureFormat.RGBA32 or TextureFormat.BGRA32 or TextureFormat.RGBAHalf or TextureFormat.RGBAFloat)
            return (texels, drawn);
        var own = new byte[width * height * PixelFormats.Of(TexelFormat).Bytes];
        PixelFormats.Convert(texels, drawn, own, TexelFormat);
        return (own, TexelFormat);
    }

    public static RenderTexture GetTemporary(int width, int height) => new(width, height, 0);
    public static RenderTexture GetTemporary(int width, int height, int depthBuffer) => new(width, height, depthBuffer);
    public static RenderTexture GetTemporary(int width, int height, int depthBuffer, RenderTextureFormat format) =>
        new(width, height, depthBuffer, format);
    public static RenderTexture GetTemporary(
        int width, int height, int depthBuffer, RenderTextureFormat format, RenderTextureReadWrite readWrite, int antiAliasing = 1) =>
        new(width, height, depthBuffer, format, readWrite);
    public static RenderTexture GetTemporary(
        int width, int height, int depthBuffer, GraphicsFormat format, int antiAliasing = 1,
        RenderTextureMemoryless memorylessMode = RenderTextureMemoryless.None, VRTextureUsage vrUsage = VRTextureUsage.None,
        bool useDynamicScale = false) => new(width, height, depthBuffer, format);
    public static RenderTexture GetTemporary(RenderTextureDescriptor desc) => new(desc);
    public static void ReleaseTemporary(RenderTexture? temp) => temp?.Release();
}

public class CustomRenderTexture(int width, int height) : RenderTexture(width, height, 0)
{
    public Material? material { get; set; }
    public Material? initializationMaterial { get; set; }
    public Texture? initializationTexture { get; set; }
}
