using System.Buffers.Binary;
using System.Text;
using System.Text.Json;
using UnityShim.Assets;

namespace UnboundTools;

internal sealed record AssetEntry(string Guid, string Path);

/// <summary>What the program that started the worker wants done.</summary>
/// <param name="Applied">Packages whose work it has done already.</param>
internal sealed record Job(string Prefab, AssetEntry[] Assets, string[] Tools, string Cache, string[]? Applied);

internal sealed record ChangedAsset(string Guid, string Path, int Size, string? Meta);

internal sealed record Report(ChangedAsset[] Changed, string[] Failures, string[] Log);

/// <summary>The pipe to the program that started the worker: frames of a length and that many
/// bytes. It answers each question the worker asks.</summary>
internal sealed class Channel(Stream input, Stream output) : IDisposable
{
    private enum Ask : byte
    {
        Content = 1,
        Meta = 2,
        TextureInfo = 3,
        Done = 4,
        Mesh = 5,
        TexturePixels = 6,
        Graphics = 7,
    }

    private static readonly JsonSerializerOptions Json = new(JsonSerializerDefaults.Web);
    private readonly Lock turn = new();

    public Job ReadJob() =>
        JsonSerializer.Deserialize<Job>(ReadFrame(), Json) ?? throw new InvalidDataException("no job");

    public byte[] Content(string guid) => Question(Ask.Content, guid);
    public byte[] Meta(string guid) => Question(Ask.Meta, guid);
    public byte[] Mesh(string guid) => Question(Ask.Mesh, guid);
    public byte[] TexturePixels(string guid) => Question(Ask.TexturePixels, guid);

    public byte[] Graphics(byte[] command) => Question(Ask.Graphics, command);

    public ImportedTexture TextureInfo(string guid)
    {
        var answer = Question(Ask.TextureInfo, guid);
        int Number(int index) => BinaryPrimitives.ReadInt32LittleEndian(answer.AsSpan(index * sizeof(int)));
        return new(
            Width: Number(0), Height: Number(1), HasMipmaps: Number(2) != 0, IsSrgb: Number(3) != 0, Filter: Number(4),
            WrapU: Number(5), WrapV: Number(6), Aniso: Number(7), MipBias: BitConverter.Int32BitsToSingle(Number(8)),
            IsReadable: Number(9) != 0, IsStreaming: Number(10) != 0);
    }

    public void Finish(Report report, IEnumerable<byte[]> contents)
    {
        WriteFrame(Ask.Done, JsonSerializer.SerializeToUtf8Bytes(report, Json));
        foreach (var content in contents)
            output.Write(content);
        output.Flush();
    }

    private byte[] Question(Ask ask, string guid) => Question(ask, Encoding.ASCII.GetBytes(guid));

    private byte[] Question(Ask ask, byte[] body)
    {
        lock (turn)
        {
            WriteFrame(ask, body);
            output.Flush();
            return ReadFrame();
        }
    }

    private void WriteFrame(Ask ask, byte[] body)
    {
        Span<byte> header = stackalloc byte[5];
        header[0] = (byte)ask;
        BinaryPrimitives.WriteInt32LittleEndian(header[1..], body.Length);
        output.Write(header);
        output.Write(body);
    }

    private byte[] ReadFrame()
    {
        Span<byte> length = stackalloc byte[4];
        input.ReadExactly(length);
        var body = new byte[BinaryPrimitives.ReadInt32LittleEndian(length)];
        input.ReadExactly(body);
        return body;
    }

    public void Dispose()
    {
        input.Dispose();
        output.Dispose();
    }
}
