using System.Buffers.Binary;
using System.IO.Compression;

namespace UnityShim.Assets;

/// <summary>Writes RGBA pixels as PNG.</summary>
internal static class PngFile
{
    private static ReadOnlySpan<byte> Signature => [0x89, (byte)'P', (byte)'N', (byte)'G', 0x0d, 0x0a, 0x1a, 0x0a];
    private const byte BitsPerChannel = 8, Rgba = 6;

    /// <param name="pixels">From the bottom row up, as textures have them.</param>
    public static byte[] Write(int width, int height, ReadOnlySpan<byte> pixels)
    {
        Span<byte> header = stackalloc byte[13];
        BinaryPrimitives.WriteInt32BigEndian(header, width);
        BinaryPrimitives.WriteInt32BigEndian(header[4..], height);
        (header[8], header[9]) = (BitsPerChannel, Rgba);
        using var packed = new System.IO.MemoryStream();
        using (var packer = new ZLibStream(packed, CompressionLevel.Fastest, leaveOpen: true))
        {
            var row = width * 4;
            // The byte before each row says how it is filtered: from the pixel to its left.
            var filtered = new byte[row + 1];
            filtered[0] = 1;
            for (var y = height - 1; y >= 0; y--)
            {
                var source = pixels.Slice(y * row, row);
                source[..4].CopyTo(filtered.AsSpan(1));
                for (var x = 4; x < row; x++)
                    filtered[x + 1] = (byte)(source[x] - source[x - 4]);
                packer.Write(filtered);
            }
        }
        using var file = new System.IO.MemoryStream((int)packed.Length + 64);
        file.Write(Signature);
        WriteChunk(file, "IHDR"u8, header);
        WriteChunk(file, "IDAT"u8, packed.GetBuffer().AsSpan(0, (int)packed.Length));
        WriteChunk(file, "IEND"u8, default);
        return file.ToArray();
    }

    private static void WriteChunk(System.IO.Stream file, ReadOnlySpan<byte> kind, ReadOnlySpan<byte> body)
    {
        Span<byte> number = stackalloc byte[4];
        BinaryPrimitives.WriteInt32BigEndian(number, body.Length);
        file.Write(number);
        file.Write(kind);
        file.Write(body);
        BinaryPrimitives.WriteUInt32BigEndian(number, Crc(Crc(uint.MaxValue, kind), body) ^ uint.MaxValue);
        file.Write(number);
    }

    private static readonly uint[] CrcOfByte = Enumerable.Range(0, 256).Select(value =>
    {
        var crc = (uint)value;
        for (var bit = 0; bit < 8; bit++)
            crc = (crc & 1) != 0 ? crc >> 1 ^ 0xEDB88320 : crc >> 1;
        return crc;
    }).ToArray();

    private static uint Crc(uint crc, ReadOnlySpan<byte> bytes)
    {
        foreach (var b in bytes)
            crc = CrcOfByte[(byte)(crc ^ b)] ^ crc >> 8;
        return crc;
    }
}
