using System.Runtime.InteropServices;
using UnityShim.Assets;

namespace UnityEngine.Rendering;

public enum VertexAttribute
{
    Position, Normal, Tangent, Color, TexCoord0, TexCoord1, TexCoord2, TexCoord3, TexCoord4, TexCoord5, TexCoord6, TexCoord7,
    BlendWeight, BlendIndices,
}

public enum VertexAttributeFormat
{
    Float32, Float16, UNorm8, SNorm8, UNorm16, SNorm16, UInt8, SInt8, UInt16, SInt16, UInt32, SInt32,
}

[Flags]
public enum MeshUpdateFlags { Default = 0, DontValidateIndices = 1, DontResetBoneBounds = 2, DontNotifyMeshUsers = 4, DontRecalculateBounds = 8 }

public struct VertexAttributeDescriptor(
    VertexAttribute attribute = VertexAttribute.Position,
    VertexAttributeFormat format = VertexAttributeFormat.Float32,
    int dimension = 3,
    int stream = 0)
{
    public VertexAttribute attribute { get; set; } = attribute;
    public VertexAttributeFormat format { get; set; } = format;
    public int dimension { get; set; } = dimension;
    public int stream { get; set; } = stream;
}

public struct SubMeshDescriptor(int indexStart, int indexCount, MeshTopology topology = MeshTopology.Triangles)
{
    public Bounds bounds { get; set; }
    public MeshTopology topology { get; set; } = topology;
    public int indexStart { get; set; } = indexStart;
    public int indexCount { get; set; } = indexCount;
    public int baseVertex { get; set; }
    public int firstVertex { get; set; }
    public int vertexCount { get; set; }
}

/// <summary>How the vertices of a mesh would lie in one buffer.</summary>
internal sealed class VertexLayout
{
    private readonly int[] offsets;

    public VertexLayout(MeshContent mesh) : this(AttributesOf(mesh).ToArray()) { }

    public VertexLayout(VertexAttributeDescriptor[] attributes)
    {
        Attributes = attributes;
        offsets = new int[Attributes.Length];
        for (var i = 0; i < Attributes.Length; i++)
        {
            offsets[i] = Stride;
            Stride += Attributes[i].dimension * (Attributes[i].format == VertexAttributeFormat.UNorm8 ? 1 : sizeof(float));
        }
    }

    public VertexAttributeDescriptor[] Attributes { get; }
    public int Stride { get; }

    private static IEnumerable<VertexAttributeDescriptor> AttributesOf(MeshContent mesh)
    {
        const VertexAttributeFormat Float = VertexAttributeFormat.Float32;
        if (mesh.Vertices.Length > 0)
            yield return new(VertexAttribute.Position, Float, 3);
        if (mesh.Normals.Length > 0)
            yield return new(VertexAttribute.Normal, Float, 3);
        if (mesh.Tangents.Length > 0)
            yield return new(VertexAttribute.Tangent, Float, 4);
        if (mesh.Colors.Length > 0)
            yield return new(VertexAttribute.Color, FitBytes(mesh.Colors) ? VertexAttributeFormat.UNorm8 : Float, 4);
        for (var i = 0; i < mesh.Uvs.Length; i++)
            if (mesh.Uvs[i].Values.Length > 0)
                yield return new(VertexAttribute.TexCoord0 + i, Float, mesh.Uvs[i].Dimension);
        if (mesh.BonesPerVertex.Length == 0)
            yield break;
        yield return new(VertexAttribute.BlendWeight, Float, 4);
        yield return new(VertexAttribute.BlendIndices, VertexAttributeFormat.UInt32, 4);
    }

    private static bool FitBytes(Color[] colors)
    {
        const float Tolerance = 1e-3f;
        foreach (var channel in MemoryMarshal.Cast<Color, float>(colors))
        {
            var steps = channel * byte.MaxValue;
            if (steps is < 0 or > byte.MaxValue || MathF.Abs(steps - MathF.Round(steps)) > Tolerance)
                return false;
        }
        return true;
    }

    public int OffsetOf(VertexAttribute attribute)
    {
        var index = Array.FindIndex(Attributes, a => a.attribute == attribute);
        return index < 0 ? -1 : offsets[index];
    }

    public byte[] Interleave(MeshContent mesh)
    {
        var buffer = new byte[Stride * mesh.Vertices.Length];
        void Place<T>(int at, T[] values) where T : unmanaged
        {
            for (var i = 0; i < values.Length; i++)
                MemoryMarshal.Write(buffer.AsSpan(i * Stride + at), in values[i]);
        }
        for (var i = 0; i < Attributes.Length; i++)
        {
            var at = offsets[i];
            switch (Attributes[i].attribute)
            {
                case VertexAttribute.Position:
                    Place(at, mesh.Vertices);
                    break;
                case VertexAttribute.Normal:
                    Place(at, mesh.Normals);
                    break;
                case VertexAttribute.Tangent:
                    Place(at, mesh.Tangents);
                    break;
                case VertexAttribute.Color when Attributes[i].format == VertexAttributeFormat.UNorm8:
                    Place(at, Array.ConvertAll(mesh.Colors, c => (Color32)c));
                    break;
                case VertexAttribute.Color:
                    Place(at, mesh.Colors);
                    break;
                case VertexAttribute.BlendWeight:
                    // The indices follow the weights both here and in the struct.
                    Place(at, MeshFile.FourWeights(mesh));
                    break;
                case VertexAttribute.BlendIndices:
                    break;
                case var uv:
                    PlaceUvs(buffer.AsSpan(at), mesh.Uvs[uv - VertexAttribute.TexCoord0]);
                    break;
            }
        }
        return buffer;
    }

    /// <summary>Takes the vertices of a mesh from a buffer.</summary>
    public void Deinterleave(ReadOnlySpan<byte> buffer, MeshContent mesh)
    {
        var count = Stride == 0 ? 0 : buffer.Length / Stride;
        (mesh.Vertices, mesh.Normals, mesh.Tangents, mesh.Colors) = ([], [], [], []);
        for (var i = 0; i < mesh.Uvs.Length; i++)
            mesh.Uvs[i] = (0, []);
        for (var i = 0; i < Attributes.Length; i++)
        {
            var (attribute, at) = (Attributes[i], offsets[i]);
            switch (attribute.attribute)
            {
                case VertexAttribute.Position:
                    mesh.Vertices = Take<Vector3>(buffer, at, count);
                    break;
                case VertexAttribute.Normal:
                    mesh.Normals = Take<Vector3>(buffer, at, count);
                    break;
                case VertexAttribute.Tangent:
                    mesh.Tangents = Take<Vector4>(buffer, at, count);
                    break;
                case VertexAttribute.Color when attribute.format == VertexAttributeFormat.UNorm8:
                    mesh.Colors = Array.ConvertAll(Take<Color32>(buffer, at, count), c => (Color)c);
                    break;
                case VertexAttribute.Color:
                    mesh.Colors = Take<Color>(buffer, at, count);
                    break;
                case VertexAttribute.BlendWeight:
                    MeshFile.SetWeights(mesh, Take<BoneWeight>(buffer, at, count));
                    break;
                case VertexAttribute.BlendIndices:
                    break;
                case var uv:
                    mesh.Uvs[uv - VertexAttribute.TexCoord0] = (attribute.dimension, TakeUvs(buffer[at..], attribute.dimension, count));
                    break;
            }
        }
    }

    private T[] Take<T>(ReadOnlySpan<byte> buffer, int at, int count) where T : unmanaged
    {
        var values = new T[count];
        for (var i = 0; i < count; i++)
            values[i] = MemoryMarshal.Read<T>(buffer[(i * Stride + at)..]);
        return values;
    }

    private Vector4[] TakeUvs(ReadOnlySpan<byte> buffer, int dimension, int count)
    {
        var values = new Vector4[count];
        for (var i = 0; i < count; i++)
            for (var part = 0; part < dimension; part++)
                values[i][part] = MemoryMarshal.Read<float>(buffer[(i * Stride + part * sizeof(float))..]);
        return values;
    }

    private void PlaceUvs(Span<byte> buffer, (int Dimension, Vector4[] Values) uvs)
    {
        for (var i = 0; i < uvs.Values.Length; i++)
            for (var part = 0; part < uvs.Dimension; part++)
                MemoryMarshal.Write(buffer[(i * Stride + part * sizeof(float))..], uvs.Values[i][part]);
    }
}
