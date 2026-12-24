using UnityEngine.Experimental.Rendering;
using UnityShim.Assets;

namespace UnityEngine
{
    public static class Graphics
    {
        private const int AllPasses = -1;
        private static readonly Vector4 Whole = new(1, 1, 0, 0);

        public static void Blit(Texture? source, RenderTexture? dest) => Paint(source, dest, null, AllPasses, Whole);
        public static void Blit(Texture? source, RenderTexture? dest, Vector2 scale, Vector2 offset) =>
            Paint(source, dest, null, AllPasses, new(scale.x, scale.y, offset.x, offset.y));
        public static void Blit(Texture? source, Material mat) => Paint(source, RenderTexture.active, mat, AllPasses, Whole);
        public static void Blit(Texture? source, RenderTexture? dest, Material mat) => Paint(source, dest, mat, AllPasses, Whole);
        public static void Blit(Texture? source, RenderTexture? dest, Material mat, int pass) => Paint(source, dest, mat, pass, Whole);

        private static void Paint(Texture? source, RenderTexture? canvas, Material? material, int pass, Vector4 placement)
        {
            if (canvas == null)
                throw new UnityShim.MissingApiException("there is no screen to draw to");
            GraphicsCard.Paint(canvas!, source, material, pass, placement);
            RenderTexture.active = canvas;
        }

        public static void SetRenderTarget(RenderTexture? rt) => RenderTexture.active = rt;

        public static void CopyTexture(Texture src, Texture dst)
        {
            if (src is RenderTexture && dst is RenderTexture canvas)
                GraphicsCard.Paint(canvas, src, null, AllPasses, Whole);
            else if (src is Texture2D from && dst is Texture2D to)
                to.LoadRawTextureData(from.GetRawTextureData<byte>());
            else
                throw new UnityShim.MissingApiException($"copying a {src.GetType().Name} into a {dst.GetType().Name} isn't supported here");
        }
    }

    public static class GL
    {
        public static bool sRGBWrite { get; set; }

        public static void Clear(bool clearDepth, bool clearColor, Color backgroundColor)
        {
            if (clearColor)
                RenderTexture.active?.Fill(backgroundColor);
        }
        public static void Clear(bool clearDepth, bool clearColor, Color backgroundColor, float depth) =>
            Clear(clearDepth, clearColor, backgroundColor);
    }
}

namespace UnityEngine.Experimental.Rendering
{
    public enum FormatUsage
    {
        Sample, Linear, Sparse, Render = 4, Blend, GetPixels, SetPixels, SetPixels32, ReadPixels, LoadStore, MSAA2x,
        MSAA4x, MSAA8x, StencilSampling = 16,
    }

    [Flags]
    public enum TextureCreationFlags
    {
        None = 0, MipChain = 1, DontInitializePixels = 4, Crunch = 64, DontUploadUponCreate = 1024, IgnoreMipmapLimit = 2048,
    }

    public static class GraphicsFormatUtility
    {
        public static GraphicsFormat GetGraphicsFormat(TextureFormat format, bool isSRGB) =>
            isSRGB ? PixelFormats.Of(format).Srgb : PixelFormats.Of(format).Linear;

        public static GraphicsFormat GetGraphicsFormat(RenderTextureFormat format, RenderTextureReadWrite readWrite) =>
            GetGraphicsFormat(format, readWrite != RenderTextureReadWrite.Linear);

        public static GraphicsFormat GetGraphicsFormat(RenderTextureFormat format, bool isSRGB) => GetGraphicsFormat(format switch
        {
            RenderTextureFormat.ARGB32 or RenderTextureFormat.Default => TextureFormat.RGBA32,
            RenderTextureFormat.BGRA32 => TextureFormat.BGRA32,
            RenderTextureFormat.ARGB4444 => TextureFormat.ARGB4444,
            RenderTextureFormat.RGB565 => TextureFormat.RGB565,
            RenderTextureFormat.R8 => TextureFormat.R8,
            RenderTextureFormat.RG16 => TextureFormat.RG16,
            RenderTextureFormat.R16 => TextureFormat.R16,
            RenderTextureFormat.RG32 => TextureFormat.RG32,
            RenderTextureFormat.ARGB64 or RenderTextureFormat.RGBAUShort => TextureFormat.RGBA64,
            RenderTextureFormat.ARGBHalf or RenderTextureFormat.DefaultHDR => TextureFormat.RGBAHalf,
            RenderTextureFormat.RGHalf => TextureFormat.RGHalf,
            RenderTextureFormat.RHalf => TextureFormat.RHalf,
            RenderTextureFormat.ARGBFloat => TextureFormat.RGBAFloat,
            RenderTextureFormat.RGFloat => TextureFormat.RGFloat,
            RenderTextureFormat.RFloat => TextureFormat.RFloat,
            _ => throw new UnityShim.MissingApiException($"drawing into {format} textures isn't supported here"),
        }, isSRGB);

        public static TextureFormat GetTextureFormat(GraphicsFormat format) => PixelFormats.Of(format).Format;

        public static bool IsSRGBFormat(GraphicsFormat format) =>
            PixelFormats.Of(format) is { Bytes: > 0 } shape && shape.Srgb == format && shape.Linear != format;
        public static bool IsCompressedFormat(TextureFormat format) => PixelFormats.Of(format).IsCompressed;
        public static bool IsCompressedFormat(GraphicsFormat format) => PixelFormats.Of(format).IsCompressed;
        public static bool IsCrunchFormat(TextureFormat format) => PixelFormats.IsCrunched(format);
        public static uint GetBlockWidth(TextureFormat format) => (uint)PixelFormats.Of(format).Block;
        public static uint GetBlockHeight(TextureFormat format) => (uint)PixelFormats.Of(format).Block;
        public static uint GetBlockSize(TextureFormat format) => (uint)PixelFormats.Of(format).Bytes;
        public static uint GetBlockWidth(GraphicsFormat format) => (uint)PixelFormats.Of(format).Block;
        public static uint GetBlockHeight(GraphicsFormat format) => (uint)PixelFormats.Of(format).Block;
        public static uint GetBlockSize(GraphicsFormat format) => (uint)PixelFormats.Of(format).Bytes;
        public static uint ComputeMipmapSize(int width, int height, TextureFormat format) =>
            (uint)PixelFormats.Of(format).SizeOf(width, height);
        public static uint ComputeMipmapSize(int width, int height, GraphicsFormat format) =>
            (uint)PixelFormats.Of(format).SizeOf(width, height);

        /// <summary>The one closest to a format that a graphics card draws into.</summary>
        internal static GraphicsFormat Drawable(GraphicsFormat format)
        {
            var shape = PixelFormats.Of(format);
            if (shape.Format == TextureFormat.BC6H || format == GraphicsFormat.R16G16B16_SFloat)
                return GraphicsFormat.R16G16B16A16_SFloat;
            if (shape.Bytes == 0)
                return GraphicsFormat.None;
            var isSrgb = IsSRGBFormat(format);
            var hasNoTarget = shape.IsCompressed || shape.Bytes == 3 || (isSrgb && shape.Bytes < 4);
            return hasNoTarget ? GetGraphicsFormat(TextureFormat.RGBA32, isSrgb) : format;
        }
    }
}
