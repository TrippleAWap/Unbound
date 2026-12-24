using System.Runtime.InteropServices;
using Unity.Collections;
using UnityEngine.Experimental.Rendering;
using UnityEngine.Rendering;
using UnityShim.Assets;
using UnityShim.Yaml;

namespace UnityEngine;

public class Texture2D : Texture
{
    private const string FileBytes = "_typelessdata", FileSize = "image data";

    /// <summary>Texels, in memory that doesn't move: the largest mip, or all of them.</summary>
    private byte[]? raw;
    /// <summary>The format of <see cref="raw"/>. One given a compressed format is only compressed when
    /// something looks at the result.</summary>
    private TextureFormat stored;
    /// <summary>Texels nothing reads again, as the file they will be saved in.</summary>
    private Task<byte[]>? packed;
    /// <summary>The asset whose pixels these are.</summary>
    private string? importedFrom;
    /// <summary>What was read of that asset, for as long as there is room for it.</summary>
    private WeakReference<byte[]>? read;
    private bool isFormatKnown;

    public Texture2D(int width, int height) : this(width, height, TextureFormat.RGBA32, true) { }
    public Texture2D(int width, int height, TextureFormat textureFormat, bool mipChain) : this(width, height, textureFormat, mipChain, false) { }
    public Texture2D(int width, int height, TextureFormat textureFormat, bool mipChain, bool linear)
        : this(width, height, textureFormat, mipChain ? -1 : 1, linear) { }
    public Texture2D(int width, int height, TextureFormat textureFormat, bool mipChain, bool linear, bool createUninitialized)
        : this(width, height, textureFormat, mipChain, linear) { }
    public Texture2D(int width, int height, GraphicsFormat format, TextureCreationFlags flags)
        : this(width, height, GraphicsFormatUtility.GetTextureFormat(format), flags.HasFlag(TextureCreationFlags.MipChain),
            !GraphicsFormatUtility.IsSRGBFormat(format)) { }
    public Texture2D(int width, int height, TextureFormat textureFormat, int mipCount, bool linear)
    {
        Describe(width, height, textureFormat, mipCount < 0 ? FullMipCount(width, height) : mipCount, !linear);
        SetField("m_IsReadable", YamlNode.Scalar(true));
        SetField("m_StreamingMipmaps", YamlNode.Scalar(false));
        SetField("m_StreamingMipmapsPriority", YamlNode.Scalar(0));
        isFormatKnown = true;
    }

    public static Texture2D whiteTexture { get; } = Plain(255);
    public static Texture2D blackTexture { get; } = Plain(0);

    private static Texture2D Plain(byte channel)
    {
        const int Side = 4;
        var made = new Texture2D(Side, Side, TextureFormat.RGBA32, false);
        made.SetPixels32(Enumerable.Repeat(new Color32(channel, channel, channel, 255), Side * Side).ToArray());
        return made;
    }

    /// <summary>Counts up when drawing with it has to show something new.</summary>
    internal int Version { get; private set; }

    public override TextureDimension dimension => TextureDimension.Tex2D;
    public override bool isDataSRGB => base.isDataSRGB && !HasFloats;
    public override GraphicsFormat graphicsFormat => GraphicsFormatUtility.GetGraphicsFormat(format, isDataSRGB);
    public bool alphaIsTransparency
    {
        get => Node.Bool("m_AlphaIsTransparency");
        set => SetField("m_AlphaIsTransparency", YamlNode.Scalar(value));
    }
    public bool streamingMipmaps => Node.Bool("m_StreamingMipmaps");
    public int streamingMipmapsPriority => Node.Int("m_StreamingMipmapsPriority");

    public TextureFormat format
    {
        get
        {
            // An importer picks it by looking at the pixels, which takes a while.
            if (!isFormatKnown && Origin is { } origin)
                FormatOfFile = GraphicsCard.FormatOf(origin);
            isFormatKnown = true;
            return FormatOfFile;
        }
    }

    internal bool HasFloats => PixelFormats.HasFloats(FormatOfFile);
    private PixelFormats.Shape Shape => PixelFormats.Of(format);

    private string? Origin => importedFrom ??= File is { IsNative: false } file ? file.Guid : null;

    private protected override void CopyContentFrom(Object other)
    {
        var source = (Texture2D)other;
        (importedFrom, stored, packed, isFormatKnown) = (source.Origin, source.stored, source.packed, source.isFormatKnown);
        raw = source.raw is { } texels ? Pinned(texels) : null;
    }

    private static byte[] Pinned(ReadOnlySpan<byte> bytes)
    {
        var made = GC.AllocateUninitializedArray<byte>(bytes.Length, pinned: true);
        bytes.CopyTo(made);
        return made;
    }

    private static int SizeOfLevels(PixelFormats.Shape shape, int width, int height, int count)
    {
        var size = 0;
        for (var level = 0; level < count; level++)
            size += shape.SizeOf(Math.Max(1, width >> level), Math.Max(1, height >> level));
        return size;
    }

    private int SizeOfAll => SizeOfLevels(Shape, width, height, mipmapCount);

    /// <summary>Texels as they are kept, with their format; the largest mip is first.</summary>
    private (byte[] Texels, TextureFormat Format) Kept()
    {
        if (raw is not null)
            return (raw, stored);
        if (packed is not null)
            return Keep(GraphicsCard.Open(packed.Result).Rgba, TextureFormat.RGBA32);
        if (Node.Find(FileBytes) is { Text.Length: > 0 } text)
            return Keep(Convert.FromHexString(text.Text), format);
        if (Origin is not { } origin)
            return Keep(new byte[SizeOfLevels(Shape, width, height, 1)], format);
        if (read is not null && read.TryGetTarget(out var known))
            return (known, TextureFormat.RGBA32);
        var pixels = AssetStore.TexturePixels(origin);
        if (pixels.Length != width * height * 4)
            throw new UnityShim.MissingApiException($"the pixels of {name} can't be read here");
        read = new(pixels);
        return (pixels, TextureFormat.RGBA32);
    }

    private (byte[] Texels, TextureFormat Format) Keep(byte[] texels, TextureFormat texelFormat)
    {
        (raw, stored, packed) = (Pinned(texels), texelFormat, null);
        return (raw, stored);
    }

    /// <summary>The largest mip in a format whose pixels can be read one by one.</summary>
    private (byte[] Texels, TextureFormat Format) Pixels()
    {
        var kept = Kept();
        return PixelFormats.Of(kept.Format).IsCompressed
            ? (GraphicsCard.Decode(width, height, kept.Format, kept.Texels), TextureFormat.RGBA32)
            : kept;
    }

    /// <summary>The largest mip to write pixels into.</summary>
    private Span<byte> Writable(out TextureFormat texelFormat)
    {
        var pixels = Pixels();
        if (pixels.Texels != raw)
            pixels = Keep(pixels.Texels, pixels.Format);
        texelFormat = pixels.Format;
        return raw.AsSpan(0, SizeOfLevels(PixelFormats.Of(texelFormat), width, height, 1));
    }

    /// <summary>All mips in the texture's own format.</summary>
    private byte[] Levels()
    {
        if (raw is null && packed is null && Node.Find(FileBytes) is null && Origin is { } origin)
            return Pinned(GraphicsCard.LevelsOf(origin));
        var kept = Kept();
        return kept.Format == format && kept.Texels.Length == SizeOfAll
            ? kept.Texels
            : Keep(GraphicsCard.Encode(this), format).Texels;
    }

    internal byte[] Rgba() => Converted(TextureFormat.RGBA32);
    internal byte[] Halves() => Converted(TextureFormat.RGBAHalf);

    private byte[] Converted(TextureFormat target)
    {
        var (texels, source) = Pixels();
        var size = SizeOfLevels(PixelFormats.Of(source), width, height, 1);
        if (source == target && texels.Length == size)
            return texels;
        var made = new byte[width * height * PixelFormats.Of(target).Bytes];
        PixelFormats.Convert(texels.AsSpan(0, size), source, made, target);
        return made;
    }

    public Color32[] GetPixels32() => MemoryMarshal.Cast<byte, Color32>(Rgba()).ToArray();
    public Color32[] GetPixels32(int miplevel) => miplevel == 0 ? GetPixels32() : throw NoSmallMips();
    public Color[] GetPixels() => GetPixels(0, 0, width, height);
    public Color[] GetPixels(int miplevel) => miplevel == 0 ? GetPixels() : throw NoSmallMips();
    public Color[] GetPixels(int x, int y, int blockWidth, int blockHeight)
    {
        var (texels, source) = Pixels();
        var (step, columns) = (PixelFormats.Of(source).Bytes, width);
        var made = new Color[blockWidth * blockHeight];
        for (var row = 0; row < blockHeight; row++)
            for (var column = 0; column < blockWidth; column++)
                made[row * blockWidth + column] = PixelFormats.Read(texels.AsSpan(((y + row) * columns + x + column) * step), source);
        return made;
    }

    private static UnityShim.MissingApiException NoSmallMips() => new("pixels of smaller mips can't be read here");

    private static int Wrapped(int at, int size, TextureWrapMode mode)
    {
        if (mode is TextureWrapMode.Clamp or TextureWrapMode.MirrorOnce)
            return Math.Clamp(at, 0, size - 1);
        var inTile = (at % size + size) % size;
        var isMirrored = mode == TextureWrapMode.Mirror && (Mathf.FloorToInt((float)at / size) & 1) == 1;
        return isMirrored ? size - 1 - inTile : inTile;
    }

    public Color GetPixel(int x, int y)
    {
        var (texels, source) = Pixels();
        return At(texels, source, x, y);
    }
    public Color GetPixel(int x, int y, int mipLevel) => mipLevel == 0 ? GetPixel(x, y) : throw NoSmallMips();

    private int IndexOf(int x, int y) => Wrapped(y, height, wrapModeV) * width + Wrapped(x, width, wrapModeU);

    private Color At(byte[] texels, TextureFormat source, int x, int y) =>
        PixelFormats.Read(texels.AsSpan(IndexOf(x, y) * PixelFormats.Of(source).Bytes), source);

    /// <summary>A pixel's own color is at its corner, unlike where shaders sample it.</summary>
    public Color GetPixelBilinear(float u, float v)
    {
        var (texels, source) = Pixels();
        var (x, y) = (u * width, v * height);
        var (left, bottom) = (Mathf.FloorToInt(x), Mathf.FloorToInt(y));
        Color Row(int row) => Color.Lerp(At(texels, source, left, row), At(texels, source, left + 1, row), x - left);
        return Color.Lerp(Row(bottom), Row(bottom + 1), y - bottom);
    }
    public Color GetPixelBilinear(float u, float v, int mipLevel) => mipLevel == 0 ? GetPixelBilinear(u, v) : throw NoSmallMips();

    public void SetPixel(int x, int y, Color color)
    {
        var texels = Writable(out var target);
        PixelFormats.Write(texels[(IndexOf(x, y) * PixelFormats.Of(target).Bytes)..], target, color);
    }

    public void SetPixels(Color[] colors) => SetPixels(0, 0, width, height, colors);
    public void SetPixels(int x, int y, int blockWidth, int blockHeight, Color[] colors)
    {
        var texels = Writable(out var target);
        var (step, columns) = (PixelFormats.Of(target).Bytes, width);
        for (var row = 0; row < blockHeight; row++)
            for (var column = 0; column < blockWidth; column++)
                PixelFormats.Write(texels[(((y + row) * columns + x + column) * step)..], target, colors[row * blockWidth + column]);
    }

    public void SetPixels32(Color32[] colors) => SetPixels32(0, 0, width, height, colors);
    public void SetPixels32(int x, int y, int blockWidth, int blockHeight, Color32[] colors)
    {
        var texels = Writable(out var target);
        var (step, columns) = (PixelFormats.Of(target).Bytes, width);
        for (var row = 0; row < blockHeight; row++)
            PixelFormats.Convert(
                MemoryMarshal.AsBytes(colors.AsSpan(row * blockWidth, blockWidth)), TextureFormat.RGBA32,
                texels.Slice(((y + row) * columns + x) * step, blockWidth * step), target);
    }

    public byte[] GetRawTextureData() => Levels().ToArray();
    public NativeArray<T> GetRawTextureData<T>() where T : struct
    {
        var levels = Levels();
        return NativeArray<T>.Over(levels, 0, levels.Length);
    }

    /// <summary>What is written into it shows after <see cref="Apply()"/>.</summary>
    public NativeArray<T> GetPixelData<T>(int mipLevel) where T : struct
    {
        // Mips that weren't filled in yet have no memory to give.
        var hasLevel = mipLevel == 0 && Kept() is var kept && kept.Format == format && kept.Texels == raw;
        var levels = hasLevel ? raw! : Levels();
        var (from, size) = Level(mipLevel);
        return NativeArray<T>.Over(levels, from, size);
    }

    private (int From, int Size) Level(int mipLevel) => (
        SizeOfLevels(Shape, width, height, mipLevel),
        Shape.SizeOf(Math.Max(1, width >> mipLevel), Math.Max(1, height >> mipLevel)));

    public void SetPixelData<T>(T[] data, int mipLevel, int sourceDataStartIndex = 0) where T : struct =>
        SetLevel(MemoryMarshal.AsBytes(data.AsSpan(sourceDataStartIndex)), mipLevel);
    public void SetPixelData<T>(NativeArray<T> data, int mipLevel, int sourceDataStartIndex = 0) where T : struct =>
        SetLevel(MemoryMarshal.AsBytes(data.AsSpan()[sourceDataStartIndex..]), mipLevel);

    private void SetLevel(ReadOnlySpan<byte> bytes, int mipLevel)
    {
        if (raw is null || stored != format || raw.Length != SizeOfAll)
            Keep(new byte[SizeOfAll], format);
        var (from, size) = Level(mipLevel);
        bytes[..Math.Min(size, bytes.Length)].CopyTo(raw.AsSpan(from));
    }

    public void LoadRawTextureData(byte[] data) => Load(data);
    public void LoadRawTextureData<T>(NativeArray<T> data) where T : struct => Load(MemoryMarshal.AsBytes(data.AsSpan()));
    public void LoadRawTextureData(ReadOnlySpan<byte> data) => Load(data);

    private void Load(ReadOnlySpan<byte> data)
    {
        if (data.Length < SizeOfAll)
            throw new UnityException($"{name} needs {SizeOfAll} bytes of texture data, not {data.Length}");
        (raw, stored, packed) = (Pinned(data[..SizeOfAll]), format, null);
    }

    public void ReadPixels(Rect source, int destX, int destY) => ReadPixels(source, destX, destY, true);
    public void ReadPixels(Rect source, int destX, int destY, bool recalculateMipMaps)
    {
        var from = RenderTexture.active ?? throw new UnityShim.MissingApiException("there is no screen to read pixels from");
        var (texels, sourceFormat) = from.Read();
        var target = Writable(out var targetFormat);
        var (step, targetStep) = (PixelFormats.Of(sourceFormat).Bytes, PixelFormats.Of(targetFormat).Bytes);
        var (x, y, sourceColumns, targetColumns) = ((int)source.x, (int)source.y, from.width, width);
        var columns = Math.Min((int)source.width, Math.Min(sourceColumns - x, targetColumns - destX));
        var rows = Math.Min((int)source.height, Math.Min(from.height - y, height - destY));
        for (var row = 0; row < rows; row++)
            PixelFormats.Convert(
                texels.AsSpan(((y + row) * sourceColumns + x) * step, columns * step), sourceFormat,
                target.Slice(((destY + row) * targetColumns + destX) * targetStep, columns * targetStep), targetFormat);
    }

    public void Apply() => Apply(true, false);
    public void Apply(bool updateMipmaps) => Apply(updateMipmaps, false);
    public void Apply(bool updateMipmaps, bool makeNoLongerReadable)
    {
        Version++;
        if (!makeNoLongerReadable)
            return;
        SetField("m_IsReadable", YamlNode.Scalar(false));
        if (raw is not { } texels || stored != TextureFormat.RGBA32)
            return;
        // Atlases of a whole avatar would fill the memory.
        var (columns, rows) = (width, height);
        packed = Task.Run(() => PngFile.Write(columns, rows, texels));
        raw = null;
    }

    public bool Reinitialize(int width, int height) => Reinitialize(width, height, format, mipmapCount > 1);
    public bool Reinitialize(int width, int height, TextureFormat format, bool hasMipMap)
    {
        Describe(width, height, format, hasMipMap ? FullMipCount(width, height) : 1, base.isDataSRGB);
        (raw, packed, importedFrom, isFormatKnown) = (null, null, null, true);
        Node.Remove(FileBytes);
        return true;
    }

    /// <summary>The largest mip is what the new format is made from.</summary>
    public Hash128 imageContentsHash =>
        new(System.Security.Cryptography.MD5.HashData(HasFloats ? Halves() : Rgba()));

    public void Compress(bool highQuality)
    {
        const int ChannelsPerPixel = 4;
        var pixels = Rgba();
        var isOpaque = true;
        for (var alpha = ChannelsPerPixel - 1; alpha < pixels.Length && isOpaque; alpha += ChannelsPerPixel)
            isOpaque = pixels[alpha] == byte.MaxValue;
        Compress(isOpaque ? TextureFormat.DXT1 : TextureFormat.DXT5);
    }

    internal void Compress(TextureFormat target)
    {
        var (texels, source) = Pixels();
        if (texels != raw)
            Keep(texels, source);
        (FormatOfFile, isFormatKnown) = (target, true);
    }

    internal void Open(byte[] file)
    {
        var (columns, rows, rgba) = GraphicsCard.Open(file);
        Reinitialize(columns, rows, TextureFormat.RGBA32, mipmapCount > 1);
        Keep(rgba, TextureFormat.RGBA32);
        Version++;
    }

    internal byte[] ToPng() => packed?.Result ?? PngFile.Write(width, height, Rgba());

    /// <summary>Whether an image file can hold it: not colors beyond white, nor what a tool compressed itself.</summary>
    internal bool FitsInImage =>
        !HasFloats && (raw is null ? Node.Find(FileBytes) is null : !PixelFormats.Of(stored).IsCompressed);

    /// <summary>Has its file say all of it.</summary>
    internal void WriteTexels()
    {
        // Nothing makes mips of floats here.
        if (HasFloats && Kept().Texels.Length != SizeOfAll)
            SetField("m_MipCount", YamlNode.Scalar(1));
        var levels = Levels();
        SetField("serializedVersion", YamlNode.Scalar(3));
        SetField("m_CompleteImageSize", YamlNode.Scalar(levels.Length));
        SetField("m_ImageCount", YamlNode.Scalar(1));
        SetField("m_TextureDimension", YamlNode.Scalar((int)TextureDimension.Tex2D));
        SetField(FileSize, YamlNode.Scalar(levels.Length));
        SetField(FileBytes, YamlNode.Scalar(Convert.ToHexStringLower(levels)));
    }
}

public static class ImageConversion
{
    public static byte[] EncodeToPNG(this Texture2D tex) => tex.ToPng();
    public static bool LoadImage(this Texture2D tex, byte[] data) => tex.LoadImage(data, false);
    public static bool LoadImage(this Texture2D tex, byte[] data, bool markNonReadable)
    {
        tex.Open(data);
        return true;
    }
}
