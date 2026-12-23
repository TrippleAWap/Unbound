using System.Runtime.InteropServices;
using System.Text;
using UnityEngine;
using UnityEngine.Rendering;
using UnityShim.Yaml;

namespace UnityShim.Assets;

/// <summary>How far a frame of a blend shape moves one vertex.</summary>
[StructLayout(LayoutKind.Sequential)]
internal struct BlendDelta
{
    public Vector3 Vertex, Normal, Tangent;
    public int Index;
}

/// <summary>Only the vertices that move are kept.</summary>
internal sealed record ShapeFrame(float Weight, BlendDelta[] Deltas, bool HasNormals, bool HasTangents);

internal sealed record BlendShape(string Name, List<ShapeFrame> Frames);

/// <summary><paramref name="Indices"/> count from <paramref name="BaseVertex"/>.</summary>
internal sealed record SubMeshPart(int[] Indices, MeshTopology Topology, int BaseVertex, Bounds Bounds)
{
    public static readonly SubMeshPart Empty = new([], MeshTopology.Triangles, 0, default);

    /// <summary>The vertices from the first to the last it uses.</summary>
    public (int First, int Count) VertexRange =>
        Indices.Length == 0 ? (BaseVertex, 0) : (Indices.Min() + BaseVertex, Indices.Max() - Indices.Min() + 1);
}

internal sealed class MeshContent
{
    public const int UvChannels = 8;

    public Vector3[] Vertices = [];
    public Vector3[] Normals = [];
    public Vector4[] Tangents = [];
    public Color[] Colors = [];
    public (int Dimension, Vector4[] Values)[] Uvs = Enumerable.Repeat((0, Array.Empty<Vector4>()), UvChannels).ToArray();
    public List<SubMeshPart> SubMeshes = [];
    public IndexFormat IndexFormat;
    public Matrix4x4[] BindPoses = [];
    public byte[] BonesPerVertex = [];
    public BoneWeight1[] BoneWeights = [];
    public uint[] BoneNameHashes = [];
    public uint RootBoneNameHash;
    public List<BlendShape> Shapes = [];
    public Bounds Bounds;

    /// <summary>Large arrays are replaced, never written to, so copies share them.</summary>
    public MeshContent Copy()
    {
        var copy = (MeshContent)MemberwiseClone();
        copy.Uvs = [.. Uvs];
        copy.SubMeshes = [.. SubMeshes];
        copy.Shapes = Shapes.Select(s => s with { Frames = [.. s.Frames] }).ToList();
        return copy;
    }
}

/// <summary>Meshes the way the program that runs the tools stores them
/// (<c>crates/import/src/mesh_cache.rs</c> has the layout).</summary>
internal static class MeshFile
{
    /// <summary>What Unity calls the mesh of a file that holds nothing else.</summary>
    public const long MainId = 4300000;
    private const int BonesKept = 4;
    private const int TriangleStrip = 1;
    private static ReadOnlySpan<byte> Magic => "UBMESH02"u8;
    private static ReadOnlySpan<byte> YamlStart => "--- !u!43 &"u8;
    private static ReadOnlySpan<byte> YamlDocument => "\n--- "u8;

    /// <summary>Whether a file holds one mesh and nothing else, whose text would be slow to parse.</summary>
    public static bool Is(ReadOnlySpan<byte> file)
    {
        if (file.StartsWith(Magic))
            return true;
        var start = file.IndexOf(YamlStart);
        return start >= 0 && file[..start].IndexOf(YamlDocument) < 0 && file[(start + 1)..].IndexOf(YamlDocument) < 0;
    }

    public static bool IsEncoded(ReadOnlySpan<byte> file) => file.StartsWith(Magic);

    /// <summary>The mesh's ID and name, without the rest.</summary>
    public static YamlDocument Outline(ReadOnlySpan<byte> file)
    {
        if (IsEncoded(file))
            return Outline(MainId, new Reader(file[Magic.Length..]).Text());
        var id = Line(file[(file.IndexOf(YamlStart) + YamlStart.Length)..]);
        var name = file.IndexOf("\n  m_Name: "u8);
        return Outline(long.Parse(id), name < 0 ? "" : Line(file[(name + "\n  m_Name: ".Length)..]).Trim('"', '\''));
    }

    private static YamlDocument Outline(long id, string name)
    {
        var body = YamlNode.Map();
        body.Add("m_ObjectHideFlags", YamlNode.Scalar(0));
        body.Add("m_Name", YamlNode.Scalar(name));
        return new(ObjectTypes.Mesh, id, false, nameof(Mesh), body);
    }

    private static string Line(ReadOnlySpan<byte> text)
    {
        var end = text.IndexOf((byte)'\n');
        return Encoding.UTF8.GetString(text[..(end < 0 ? text.Length : end)]).Trim();
    }

    public static MeshContent Decode(byte[] file)
    {
        if (!IsEncoded(file))
            throw new InvalidDataException("the mesh could not be read");
        var reader = new Reader(file.AsSpan(Magic.Length));
        reader.Text();
        var parts = new (int FirstByte, int Count, int Topology, int BaseVertex, Bounds Bounds)[reader.Int()];
        for (var i = 0; i < parts.Length; i++)
        {
            var (firstByte, count, topology, baseVertex) = (reader.Int(), reader.Int(), reader.Int(), reader.Int());
            reader.Array<int>(2);
            parts[i] = (firstByte, count, topology, baseVertex, reader.Bounds());
        }
        var mesh = new MeshContent { IndexFormat = reader.Int() == 1 ? IndexFormat.UInt16 : IndexFormat.UInt32 };
        var width = mesh.IndexFormat == IndexFormat.UInt16 ? sizeof(ushort) : sizeof(uint);
        var indices = reader.Counted<int>();
        foreach (var part in parts)
        {
            var own = indices.AsSpan(part.FirstByte / width, part.Count).ToArray();
            mesh.SubMeshes.Add(part.Topology == TriangleStrip
                ? new(Unstrip(own), MeshTopology.Triangles, part.BaseVertex, part.Bounds)
                : new(own, (MeshTopology)part.Topology, part.BaseVertex, part.Bounds));
        }
        reader.Int();
        mesh.Vertices = reader.Floats<Vector3>();
        mesh.Normals = reader.Floats<Vector3>();
        mesh.Tangents = reader.Floats<Vector4>();
        mesh.Colors = reader.Floats<Color>();
        for (var i = 0; i < mesh.Uvs.Length; i++)
        {
            var dimension = reader.Int();
            mesh.Uvs[i] = (dimension, Widen(reader.Counted<float>(), dimension));
        }
        SetWeights(mesh, reader.Counted<BoneWeight>());
        mesh.BindPoses = Array.ConvertAll(reader.Floats<Matrix4x4>(), m => m.transpose);
        mesh.BoneNameHashes = reader.Counted<uint>();
        mesh.RootBoneNameHash = (uint)reader.Int();
        ReadShapes(ref reader, mesh);
        mesh.Bounds = reader.Bounds();
        return mesh;
    }

    private static void ReadShapes(ref Reader reader, MeshContent mesh)
    {
        var deltas = reader.Counted<BlendDelta>();
        var frames = new (int First, int Count, int Flags)[reader.Int()];
        for (var i = 0; i < frames.Length; i++)
            frames[i] = (reader.Int(), reader.Int(), reader.Int());
        var channels = new (string Name, int First, int Count)[reader.Int()];
        for (var i = 0; i < channels.Length; i++)
        {
            var name = reader.Text();
            reader.Int();
            channels[i] = (name, reader.Int(), reader.Int());
        }
        var weights = reader.Counted<float>();
        foreach (var (name, first, count) in channels)
            mesh.Shapes.Add(new(name, Enumerable.Range(first, count).Select(f => new ShapeFrame(
                weights[f],
                deltas.AsSpan(frames[f].First, frames[f].Count).ToArray(),
                (frames[f].Flags & 1) != 0,
                (frames[f].Flags & 2) != 0
            )).ToList()));
    }

    private static int[] Unstrip(int[] strip)
    {
        var triangles = new List<int>(Math.Max(strip.Length - 2, 0) * 3);
        for (var i = 2; i < strip.Length; i++)
        {
            var (a, b, c) = (strip[i - 2], strip[i - 1], strip[i]);
            if (a == b || b == c || a == c)
                continue;
            triangles.AddRange(i % 2 == 0 ? [a, b, c] : [b, a, c]);
        }
        return triangles.ToArray();
    }

    private static Vector4[] Widen(float[] values, int dimension)
    {
        var wide = new Vector4[dimension == 0 ? 0 : values.Length / dimension];
        for (var i = 0; i < wide.Length; i++)
            for (var part = 0; part < dimension; part++)
                wide[i][part] = values[i * dimension + part];
        return wide;
    }

    private static float[] Narrow(Vector4[] values, int dimension)
    {
        var narrow = new float[values.Length * dimension];
        for (var i = 0; i < values.Length; i++)
            for (var part = 0; part < dimension; part++)
                narrow[i * dimension + part] = values[i][part];
        return narrow;
    }

    /// <summary>Unity lists a vertex's bones from the heaviest and leaves out those without weight.</summary>
    public static void SetWeights(MeshContent mesh, BoneWeight[] weights)
    {
        mesh.BonesPerVertex = new byte[weights.Length];
        var all = new List<BoneWeight1>(weights.Length * 2);
        Span<BoneWeight1> own = stackalloc BoneWeight1[BonesKept];
        for (var i = 0; i < weights.Length; i++)
        {
            var w = weights[i];
            own[0] = new() { boneIndex = w.boneIndex0, weight = w.weight0 };
            own[1] = new() { boneIndex = w.boneIndex1, weight = w.weight1 };
            own[2] = new() { boneIndex = w.boneIndex2, weight = w.weight2 };
            own[3] = new() { boneIndex = w.boneIndex3, weight = w.weight3 };
            own.Sort((a, b) => b.weight.CompareTo(a.weight));
            byte used = 0;
            foreach (var bone in own)
                if (bone.weight > 0)
                {
                    all.Add(bone);
                    used++;
                }
            mesh.BonesPerVertex[i] = used;
        }
        mesh.BoneWeights = all.ToArray();
    }

    /// <summary>The four heaviest bones of each vertex, whose weights add up to one.</summary>
    public static BoneWeight[] FourWeights(MeshContent mesh)
    {
        var four = new BoneWeight[mesh.BonesPerVertex.Length];
        Span<BoneWeight1> kept = stackalloc BoneWeight1[BonesKept];
        var start = 0;
        for (var i = 0; i < four.Length; i++)
        {
            var own = mesh.BoneWeights.AsSpan(start, mesh.BonesPerVertex[i]);
            start += own.Length;
            kept.Clear();
            own[..Math.Min(own.Length, BonesKept)].CopyTo(kept);
            var sum = kept[0].weight + kept[1].weight + kept[2].weight + kept[3].weight;
            var scale = sum > 0 ? 1 / sum : 0;
            four[i] = new()
            {
                boneIndex0 = kept[0].boneIndex, weight0 = kept[0].weight * scale,
                boneIndex1 = kept[1].boneIndex, weight1 = kept[1].weight * scale,
                boneIndex2 = kept[2].boneIndex, weight2 = kept[2].weight * scale,
                boneIndex3 = kept[3].boneIndex, weight3 = kept[3].weight * scale,
            };
        }
        return four;
    }

    public static byte[] Encode(string name, MeshContent mesh)
    {
        using var writer = new Writer();
        writer.Raw(Magic);
        writer.Text(name);
        writer.Int(mesh.SubMeshes.Count);
        var isWide = mesh.IndexFormat == IndexFormat.UInt32 || mesh.SubMeshes.Any(p => p.Indices.Any(i => i > ushort.MaxValue));
        var width = isWide ? sizeof(uint) : sizeof(ushort);
        var first = 0;
        foreach (var part in mesh.SubMeshes)
        {
            var vertices = part.VertexRange;
            foreach (var value in (int[])[first * width, part.Indices.Length, (int)part.Topology, part.BaseVertex, vertices.First, vertices.Count])
                writer.Int(value);
            writer.Bounds(part.Bounds);
            first += part.Indices.Length;
        }
        writer.Int(isWide ? 2 : 1);
        writer.Int(first);
        foreach (var part in mesh.SubMeshes)
            writer.Array(part.Indices);
        writer.Int(mesh.Vertices.Length);
        writer.Floats(mesh.Vertices);
        writer.Floats(mesh.Normals);
        writer.Floats(mesh.Tangents);
        writer.Floats(mesh.Colors);
        foreach (var (dimension, values) in mesh.Uvs)
        {
            writer.Int(values.Length == 0 ? 0 : dimension);
            writer.Counted(Narrow(values, dimension));
        }
        writer.Counted(FourWeights(mesh));
        writer.Floats(Array.ConvertAll(mesh.BindPoses, m => m.transpose));
        writer.Counted(mesh.BoneNameHashes);
        writer.Int((int)mesh.RootBoneNameHash);
        WriteShapes(writer, mesh.Shapes);
        writer.Bounds(mesh.Bounds);
        return writer.ToArray();
    }

    private static void WriteShapes(Writer writer, List<BlendShape> shapes)
    {
        var frames = shapes.SelectMany(s => s.Frames).ToList();
        writer.Int(frames.Sum(f => f.Deltas.Length));
        foreach (var frame in frames)
            writer.Array(frame.Deltas);
        writer.Int(frames.Count);
        var first = 0;
        foreach (var frame in frames)
        {
            writer.Int(first);
            writer.Int(frame.Deltas.Length);
            writer.Int((frame.HasNormals ? 1 : 0) | (frame.HasTangents ? 2 : 0));
            first += frame.Deltas.Length;
        }
        writer.Int(shapes.Count);
        first = 0;
        foreach (var shape in shapes)
        {
            writer.Text(shape.Name);
            writer.Int(Animator.StringToHash(shape.Name));
            writer.Int(first);
            writer.Int(shape.Frames.Count);
            first += shape.Frames.Count;
        }
        writer.Counted(frames.Select(f => f.Weight).ToArray());
    }

    private ref struct Reader(ReadOnlySpan<byte> rest)
    {
        private ReadOnlySpan<byte> rest = rest;

        public T[] Array<T>(int count) where T : unmanaged
        {
            var size = checked(count * System.Runtime.CompilerServices.Unsafe.SizeOf<T>());
            var values = MemoryMarshal.Cast<byte, T>(rest[..size]).ToArray();
            rest = rest[size..];
            return values;
        }

        public int Int()
        {
            var value = MemoryMarshal.Read<int>(rest);
            rest = rest[sizeof(int)..];
            return value;
        }

        public T[] Counted<T>() where T : unmanaged => Array<T>(Int());

        /// <summary>Values that are preceded by how many floats they are.</summary>
        public T[] Floats<T>() where T : unmanaged =>
            Array<T>(Int() * sizeof(float) / System.Runtime.CompilerServices.Unsafe.SizeOf<T>());

        public string Text() => Encoding.UTF8.GetString(Counted<byte>());

        public Bounds Bounds()
        {
            var parts = Array<Vector3>(2);
            return new() { center = parts[0], extents = parts[1] };
        }
    }

    private sealed class Writer : IDisposable
    {
        private readonly MemoryStream output = new();

        public void Raw(ReadOnlySpan<byte> bytes) => output.Write(bytes);
        public void Array<T>(T[] values) where T : unmanaged => output.Write(MemoryMarshal.AsBytes(values.AsSpan()));
        public void Int(int value) => output.Write(BitConverter.GetBytes(value));

        public void Counted<T>(T[] values) where T : unmanaged
        {
            Int(values.Length);
            Array(values);
        }

        public void Floats<T>(T[] values) where T : unmanaged
        {
            Int(values.Length * System.Runtime.CompilerServices.Unsafe.SizeOf<T>() / sizeof(float));
            Array(values);
        }

        public void Text(string text) => Counted(Encoding.UTF8.GetBytes(text));
        public void Bounds(Bounds bounds) => Array([bounds.center, bounds.extents]);
        public byte[] ToArray() => output.ToArray();
        public void Dispose() => output.Dispose();
    }
}
