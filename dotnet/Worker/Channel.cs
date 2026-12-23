using System.Buffers.Binary;
using System.Text;
using System.Text.Json;

namespace UnboundTools;

internal sealed record AssetEntry(string Guid, string Path);

/// <summary>What the program that started the worker wants done.</summary>
internal sealed record Job(string Prefab, AssetEntry[] Assets, string[] Tools, string Cache);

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
        TextureSize = 3,
        Done = 4,
        Mesh = 5,
        TexturePixels = 6,
    }

    private static readonly JsonSerializerOptions Json = new(JsonSerializerDefaults.Web);
    private readonly Lock turn = new();

    public Job ReadJob() =>
        JsonSerializer.Deserialize<Job>(ReadFrame(), Json) ?? throw new InvalidDataException("no job");

    public byte[] Content(string guid) => Question(Ask.Content, guid);
    public byte[] Meta(string guid) => Question(Ask.Meta, guid);
    public byte[] Mesh(string guid) => Question(Ask.Mesh, guid);
    public byte[] TexturePixels(string guid) => Question(Ask.TexturePixels, guid);

    public (int Width, int Height) TextureSize(string guid)
    {
        var answer = Question(Ask.TextureSize, guid);
        return (BinaryPrimitives.ReadInt32LittleEndian(answer), BinaryPrimitives.ReadInt32LittleEndian(answer.AsSpan(4)));
    }

    public void Finish(Report report, IEnumerable<byte[]> contents)
    {
        WriteFrame(Ask.Done, JsonSerializer.SerializeToUtf8Bytes(report, Json));
        foreach (var content in contents)
            output.Write(content);
        output.Flush();
    }

    private byte[] Question(Ask ask, string guid)
    {
        lock (turn)
        {
            WriteFrame(ask, Encoding.ASCII.GetBytes(guid));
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
