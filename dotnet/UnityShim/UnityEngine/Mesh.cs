using System.Runtime.InteropServices;
using Unity.Collections;
using UnityEngine.Rendering;
using UnityShim.Assets;

namespace UnityEngine;

public enum MeshTopology { Triangles = 0, Quads = 2, Lines = 3, LineStrip = 4, Points = 5 }

[StructLayout(LayoutKind.Sequential)]
public struct BoneWeight : IEquatable<BoneWeight>
{
    private float w0, w1, w2, w3;
    private int b0, b1, b2, b3;

    public float weight0 { readonly get => w0; set => w0 = value; }
    public float weight1 { readonly get => w1; set => w1 = value; }
    public float weight2 { readonly get => w2; set => w2 = value; }
    public float weight3 { readonly get => w3; set => w3 = value; }
    public int boneIndex0 { readonly get => b0; set => b0 = value; }
    public int boneIndex1 { readonly get => b1; set => b1 = value; }
    public int boneIndex2 { readonly get => b2; set => b2 = value; }
    public int boneIndex3 { readonly get => b3; set => b3 = value; }

    public readonly bool Equals(BoneWeight other) =>
        (w0, w1, w2, w3, b0, b1, b2, b3) == (other.w0, other.w1, other.w2, other.w3, other.b0, other.b1, other.b2, other.b3);
    public override readonly bool Equals(object? other) => other is BoneWeight w && Equals(w);
    public override readonly int GetHashCode() => HashCode.Combine(w0, w1, w2, w3, b0, b1, b2, b3);
}

public struct BoneWeight1 : IEquatable<BoneWeight1>
{
    public float weight { get; set; }
    public int boneIndex { get; set; }
    public readonly bool Equals(BoneWeight1 other) => weight.Equals(other.weight) && boneIndex == other.boneIndex;
    public override readonly bool Equals(object? other) => other is BoneWeight1 w && Equals(w);
    public override readonly int GetHashCode() => HashCode.Combine(weight, boneIndex);
}

/// <summary>Arrays come back as copies and are changed by setting them, as in Unity.</summary>
public class Mesh : Object
{
    private MeshContent? content;

    private MeshContent Content =>
        content ??= File is { } file ? MeshFile.Decode(AssetStore.EncodedMesh(file.Guid)) : new();

    /// <summary>Whether what it holds may differ from its file.</summary>
    internal bool IsChanged { get; private set; }

    internal byte[] Encode() => MeshFile.Encode(name, Content);

    private protected override void CopyContentFrom(Object other)
    {
        content = ((Mesh)other).Content.Copy();
        IsChanged = true;
    }

    internal override void LeaveFile() => Changing();

    private MeshContent Changing()
    {
        IsChanged = true;
        MarkDirty();
        return Content;
    }

    public bool isReadable => true;
    public int vertexCount => Content.Vertices.Length;

    public Vector3[] vertices
    {
        get => [.. Content.Vertices];
        set => Changing().Vertices = [.. value ?? []];
    }

    public Vector3[] normals
    {
        get => [.. Content.Normals];
        set => Changing().Normals = [.. value ?? []];
    }

    public Vector4[] tangents
    {
        get => [.. Content.Tangents];
        set => Changing().Tangents = [.. value ?? []];
    }

    public Color[] colors
    {
        get => [.. Content.Colors];
        set => Changing().Colors = [.. value ?? []];
    }

    public Color32[] colors32
    {
        get => Array.ConvertAll(Content.Colors, c => (Color32)c);
        set => Changing().Colors = Array.ConvertAll(value ?? [], c => (Color)c);
    }

    public void SetVertices(List<Vector3> values) => vertices = [.. values];
    public void SetVertices(Vector3[] values) => vertices = values;
    public void SetVertices(NativeArray<Vector3> values) => vertices = values.ToArray();
    public void SetNormals(List<Vector3> values) => normals = [.. values];
    public void SetNormals(Vector3[] values) => normals = values;
    public void SetNormals(NativeArray<Vector3> values) => normals = values.ToArray();
    public void SetTangents(List<Vector4> values) => tangents = [.. values];
    public void SetTangents(Vector4[] values) => tangents = values;
    public void SetTangents(NativeArray<Vector4> values) => tangents = values.ToArray();
    public void SetColors(List<Color> values) => colors = [.. values];
    public void SetColors(Color[] values) => colors = values;
    public void SetColors(List<Color32> values) => colors32 = [.. values];
    public void SetColors(Color32[] values) => colors32 = values;
    public void SetColors(NativeArray<Color32> values) => colors32 = values.ToArray();

    public void GetVertices(List<Vector3> results) => Fill(results, Content.Vertices);
    public void GetNormals(List<Vector3> results) => Fill(results, Content.Normals);
    public void GetTangents(List<Vector4> results) => Fill(results, Content.Tangents);
    public void GetColors(List<Color> results) => Fill(results, Content.Colors);

    private static void Fill<T>(List<T> results, IEnumerable<T> values)
    {
        results.Clear();
        results.AddRange(values);
    }

    private T[] Uv<T>(int channel, Converter<Vector4, T> read) => Array.ConvertAll(Content.Uvs[channel].Values, read);
    private void SetUv<T>(int channel, int dimension, T[]? values, Converter<T, Vector4> write) =>
        Changing().Uvs[channel] = (dimension, Array.ConvertAll(values ?? [], write));

    public Vector2[] uv { get => Uv(0, v => (Vector2)v); set => SetUVs(0, value); }
    public Vector2[] uv2 { get => Uv(1, v => (Vector2)v); set => SetUVs(1, value); }
    public Vector2[] uv3 { get => Uv(2, v => (Vector2)v); set => SetUVs(2, value); }
    public Vector2[] uv4 { get => Uv(3, v => (Vector2)v); set => SetUVs(3, value); }
    public Vector2[] uv5 { get => Uv(4, v => (Vector2)v); set => SetUVs(4, value); }
    public Vector2[] uv6 { get => Uv(5, v => (Vector2)v); set => SetUVs(5, value); }
    public Vector2[] uv7 { get => Uv(6, v => (Vector2)v); set => SetUVs(6, value); }
    public Vector2[] uv8 { get => Uv(7, v => (Vector2)v); set => SetUVs(7, value); }

    public void SetUVs(int channel, Vector2[]? values) => SetUv(channel, 2, values, v => v);
    public void SetUVs(int channel, Vector3[]? values) => SetUv(channel, 3, values, v => v);
    public void SetUVs(int channel, Vector4[]? values) => SetUv(channel, 4, values, v => v);
    public void SetUVs(int channel, List<Vector2>? values) => SetUVs(channel, values?.ToArray());
    public void SetUVs(int channel, List<Vector3>? values) => SetUVs(channel, values?.ToArray());
    public void SetUVs(int channel, List<Vector4>? values) => SetUVs(channel, values?.ToArray());
    public void SetUVs(int channel, NativeArray<Vector2> values) => SetUVs(channel, values.ToArray());
    public void SetUVs(int channel, NativeArray<Vector3> values) => SetUVs(channel, values.ToArray());
    public void SetUVs(int channel, NativeArray<Vector4> values) => SetUVs(channel, values.ToArray());
    public void GetUVs(int channel, List<Vector2> results) => Fill(results, Uv(channel, v => (Vector2)v));
    public void GetUVs(int channel, List<Vector3> results) => Fill(results, Uv(channel, v => (Vector3)v));
    public void GetUVs(int channel, List<Vector4> results) => Fill(results, Content.Uvs[channel].Values);

    public IndexFormat indexFormat
    {
        get => Content.IndexFormat;
        set => Changing().IndexFormat = value;
    }

    public Bounds bounds
    {
        get => Content.Bounds;
        set => Changing().Bounds = value;
    }

    public int subMeshCount
    {
        get => Content.SubMeshes.Count;
        set
        {
            var parts = Changing().SubMeshes;
            if (parts.Count > value)
                parts.RemoveRange(value, parts.Count - value);
            while (parts.Count < value)
                parts.Add(SubMeshPart.Empty);
        }
    }

    public int[] triangles
    {
        get => Enumerable.Range(0, subMeshCount).SelectMany(GetTriangles).ToArray();
        set
        {
            subMeshCount = 1;
            SetTriangles(value, 0);
        }
    }

    public MeshTopology GetTopology(int submesh) => Content.SubMeshes[submesh].Topology;
    public uint GetIndexCount(int submesh) => (uint)Content.SubMeshes[submesh].Indices.Length;
    public uint GetIndexStart(int submesh) => (uint)Content.SubMeshes.Take(submesh).Sum(p => p.Indices.Length);
    public uint GetBaseVertex(int submesh) => (uint)Content.SubMeshes[submesh].BaseVertex;

    public int[] GetIndices(int submesh) => GetIndices(submesh, true);
    public int[] GetIndices(int submesh, bool applyBaseVertex)
    {
        var part = Content.SubMeshes[submesh];
        var offset = applyBaseVertex ? part.BaseVertex : 0;
        return Array.ConvertAll(part.Indices, i => i + offset);
    }
    public void GetIndices(List<int> results, int submesh) => Fill(results, GetIndices(submesh));
    public void GetIndices(List<int> results, int submesh, bool applyBaseVertex) =>
        Fill(results, GetIndices(submesh, applyBaseVertex));

    public int[] GetTriangles(int submesh) => GetTriangles(submesh, true);
    public int[] GetTriangles(int submesh, bool applyBaseVertex) =>
        GetTopology(submesh) == MeshTopology.Triangles ? GetIndices(submesh, applyBaseVertex) : [];
    public void GetTriangles(List<int> results, int submesh) => Fill(results, GetTriangles(submesh));

    public void SetTriangles(int[] indices, int submesh, bool calculateBounds = true, int baseVertex = 0) =>
        SetIndices(indices, MeshTopology.Triangles, submesh, calculateBounds, baseVertex);
    public void SetTriangles(List<int> indices, int submesh, bool calculateBounds = true, int baseVertex = 0) =>
        SetTriangles(indices.ToArray(), submesh, calculateBounds, baseVertex);

    public void SetIndices(int[] indices, MeshTopology topology, int submesh, bool calculateBounds = true, int baseVertex = 0) =>
        SetIndices(indices, 0, indices.Length, topology, submesh, calculateBounds, baseVertex);
    public void SetIndices(List<int> indices, MeshTopology topology, int submesh, bool calculateBounds = true, int baseVertex = 0) =>
        SetIndices(indices.ToArray(), topology, submesh, calculateBounds, baseVertex);
    public void SetIndices(List<int> indices, int start, int length, MeshTopology topology, int submesh, bool calculateBounds = true, int baseVertex = 0) =>
        SetIndices(indices.ToArray(), start, length, topology, submesh, calculateBounds, baseVertex);
    public void SetIndices(List<ushort> indices, int start, int length, MeshTopology topology, int submesh, bool calculateBounds = true, int baseVertex = 0) =>
        SetIndices(indices.ToArray(), start, length, topology, submesh, calculateBounds, baseVertex);
    public void SetIndices(ushort[] indices, MeshTopology topology, int submesh, bool calculateBounds = true, int baseVertex = 0) =>
        SetIndices(indices, 0, indices.Length, topology, submesh, calculateBounds, baseVertex);
    public void SetIndices(ushort[] indices, int start, int length, MeshTopology topology, int submesh, bool calculateBounds = true, int baseVertex = 0) =>
        SetIndices(Array.ConvertAll(indices, i => (int)i), start, length, topology, submesh, calculateBounds, baseVertex);

    public void SetIndices(int[] indices, int start, int length, MeshTopology topology, int submesh, bool calculateBounds = true, int baseVertex = 0)
    {
        var own = indices.AsSpan(start, length).ToArray();
        var mesh = Changing();
        if (submesh >= mesh.SubMeshes.Count)
            throw new IndexOutOfRangeException($"the mesh has {mesh.SubMeshes.Count} submeshes, so none with index {submesh}");
        mesh.SubMeshes[submesh] = new(own, topology, baseVertex, BoundsOf(own, baseVertex));
        if (calculateBounds)
            bounds = BoundsOf(mesh.Vertices);
    }

    public SubMeshDescriptor GetSubMesh(int submesh)
    {
        var part = Content.SubMeshes[submesh];
        var (first, count) = part.VertexRange;
        return new((int)GetIndexStart(submesh), part.Indices.Length, part.Topology)
        {
            baseVertex = part.BaseVertex,
            firstVertex = first,
            vertexCount = count,
            bounds = part.Bounds,
        };
    }

    /// <summary>Cuts a submesh anew from the indices of all of them.</summary>
    public void SetSubMesh(int submesh, SubMeshDescriptor cut, MeshUpdateFlags flags = MeshUpdateFlags.Default)
    {
        var all = Content.SubMeshes.SelectMany(p => p.Indices).Skip(cut.indexStart).Take(cut.indexCount).ToArray();
        SetIndices(all, cut.topology, submesh, true, cut.baseVertex);
    }

    public Matrix4x4[] bindposes
    {
        get => [.. Content.BindPoses];
        set
        {
            var mesh = Changing();
            mesh.BindPoses = [.. value ?? []];
            // They named the bones that were there.
            (mesh.BoneNameHashes, mesh.RootBoneNameHash) = ([], 0);
        }
    }
    public void GetBindposes(List<Matrix4x4> results) => Fill(results, Content.BindPoses);
    public int bindposeCount => Content.BindPoses.Length;

    public BoneWeight[] boneWeights
    {
        get => MeshFile.FourWeights(Content);
        set => MeshFile.SetWeights(Changing(), value ?? []);
    }

    public NativeArray<byte> GetBonesPerVertex() => new(Content.BonesPerVertex, Allocator.Temp);
    public NativeArray<BoneWeight1> GetAllBoneWeights() => new(Content.BoneWeights, Allocator.Temp);
    public void SetBoneWeights(NativeArray<byte> bonesPerVertex, NativeArray<BoneWeight1> weights)
    {
        var mesh = Changing();
        (mesh.BonesPerVertex, mesh.BoneWeights) = (bonesPerVertex.ToArray(), weights.ToArray());
    }

    public int blendShapeCount => Content.Shapes.Count;
    public string GetBlendShapeName(int shape) => Content.Shapes[shape].Name;
    public int GetBlendShapeIndex(string shape) => Content.Shapes.FindIndex(s => s.Name == shape);
    public int GetBlendShapeFrameCount(int shape) => Content.Shapes[shape].Frames.Count;
    public float GetBlendShapeFrameWeight(int shape, int frame) => Content.Shapes[shape].Frames[frame].Weight;

    public void GetBlendShapeFrameVertices(int shape, int frame, Vector3[]? vertices, Vector3[]? normals, Vector3[]? tangents)
    {
        foreach (var part in new[] { vertices, normals, tangents })
            Array.Clear(part ?? []);
        foreach (var delta in Content.Shapes[shape].Frames[frame].Deltas)
        {
            if (vertices is not null)
                vertices[delta.Index] = delta.Vertex;
            if (normals is not null)
                normals[delta.Index] = delta.Normal;
            if (tangents is not null)
                tangents[delta.Index] = delta.Tangent;
        }
    }

    public void AddBlendShapeFrame(string shape, float weight, Vector3[] vertices, Vector3[]? normals, Vector3[]? tangents)
    {
        var mesh = Changing();
        if (vertices.Length != mesh.Vertices.Length)
            throw new ArgumentException($"the frame has {vertices.Length} vertices and the mesh {mesh.Vertices.Length}");
        var deltas = new List<BlendDelta>();
        for (var i = 0; i < vertices.Length; i++)
        {
            var delta = new BlendDelta { Vertex = vertices[i], Normal = normals?[i] ?? default, Tangent = tangents?[i] ?? default, Index = i };
            if (!delta.Vertex.Equals(default) || !delta.Normal.Equals(default) || !delta.Tangent.Equals(default))
                deltas.Add(delta);
        }
        if (mesh.Shapes.Find(s => s.Name == shape) is not { } target)
            mesh.Shapes.Add(target = new(shape, []));
        else if (target.Frames[^1].Weight >= weight)
            throw new ArgumentException($"frames of {shape} have to be added by rising weight");
        target.Frames.Add(new(weight, deltas.ToArray(), normals is not null, tangents is not null));
    }

    /// <summary>What a blend shape moves at a weight, between the two frames it lies between.</summary>
    internal IEnumerable<(int Index, Vector3 Vertex, Vector3 Normal, Vector3 Tangent)> ShapeAt(int shape, float weight)
    {
        var frames = Content.Shapes[shape].Frames;
        var next = frames.FindIndex(f => f.Weight >= weight);
        if (next < 0)
            next = frames.Count - 1;
        var (from, to) = (next == 0 ? 0 : frames[next - 1].Weight, frames[next].Weight);
        var share = to == from ? 1 : (weight - from) / (to - from);
        var before = next == 0 ? [] : frames[next - 1].Deltas;
        return Scaled(before, 1 - share).Concat(Scaled(frames[next].Deltas, share));

        static IEnumerable<(int, Vector3, Vector3, Vector3)> Scaled(BlendDelta[] deltas, float share) =>
            deltas.Select(d => (d.Index, d.Vertex * share, d.Normal * share, d.Tangent * share));
    }

    /// <summary>Takes over triangles and UVs.</summary>
    internal void CopySurfaceFrom(Mesh other)
    {
        var (from, to) = (other.Content, Changing());
        to.IndexFormat = from.IndexFormat;
        to.SubMeshes = [.. from.SubMeshes];
        from.Uvs.CopyTo(to.Uvs, 0);
    }

    public void ClearBlendShapes() => Changing().Shapes.Clear();

    public void Clear() => Clear(true);
    public void Clear(bool keepVertexLayout)
    {
        Changing();
        content = new() { SubMeshes = [SubMeshPart.Empty] };
    }

    internal static Bounds BoundsOf(IEnumerable<Vector3> points)
    {
        using var each = points.GetEnumerator();
        if (!each.MoveNext())
            return default;
        var (min, max) = (each.Current, each.Current);
        while (each.MoveNext())
            (min, max) = (Vector3.Min(min, each.Current), Vector3.Max(max, each.Current));
        return new((min + max) / 2, max - min);
    }

    private Bounds BoundsOf(int[] indices, int baseVertex) =>
        BoundsOf(indices.Select(i => Content.Vertices[i + baseVertex]));

    public void RecalculateBounds()
    {
        var mesh = Changing();
        mesh.Bounds = BoundsOf(mesh.Vertices);
        mesh.SubMeshes = mesh.SubMeshes.ConvertAll(p => p with { Bounds = BoundsOf(p.Indices, p.BaseVertex) });
    }

    public void RecalculateBounds(MeshUpdateFlags flags) => RecalculateBounds();

    public void RecalculateNormals()
    {
        var sums = new Vector3[vertexCount];
        var corners = triangles;
        for (var i = 0; i + 2 < corners.Length; i += 3)
        {
            var (a, b, c) = (Content.Vertices[corners[i]], Content.Vertices[corners[i + 1]], Content.Vertices[corners[i + 2]]);
            var facing = Vector3.Cross(b - a, c - a);
            for (var corner = 0; corner < 3; corner++)
                sums[corners[i + corner]] += facing;
        }
        normals = Array.ConvertAll(sums, n => n.normalized);
    }

    /// <summary>These tell Unity which sizes of textures to load; bundles are built without them.</summary>
    public void RecalculateUVDistributionMetrics(float uvAreaThreshold = 1e-9f) { }
    public void RecalculateUVDistributionMetric(int channel, float uvAreaThreshold = 1e-9f) { }
    public void UploadMeshData(bool markNoLongerReadable) { }
    public void MarkDynamic() { }
    public void MarkModified() { }
    public void Optimize() { }

    private VertexAttributeDescriptor? Attribute(VertexAttribute attribute)
    {
        foreach (var found in GetVertexAttributes())
            if (found.attribute == attribute)
                return found;
        return null;
    }

    public VertexAttributeDescriptor[] GetVertexAttributes() => new VertexLayout(Content).Attributes;
    public int vertexAttributeCount => GetVertexAttributes().Length;
    public bool HasVertexAttribute(VertexAttribute attribute) => Attribute(attribute) is not null;
    public int GetVertexAttributeDimension(VertexAttribute attribute) => Attribute(attribute)?.dimension ?? 0;
    public VertexAttributeFormat GetVertexAttributeFormat(VertexAttribute attribute) => Attribute(attribute)?.format ?? default;
    public int GetVertexAttributeStream(VertexAttribute attribute) => Attribute(attribute)?.stream ?? -1;
    public int GetVertexAttributeOffset(VertexAttribute attribute) => new VertexLayout(Content).OffsetOf(attribute);
    public int vertexBufferCount => vertexCount == 0 ? 0 : 1;
    public int GetVertexBufferStride(int stream) => stream == 0 ? new VertexLayout(Content).Stride : 0;
    /// <summary>The layout vertices are to be set in; the mesh keeps none of its own.</summary>
    private VertexLayout? wanted;

    public void SetVertexBufferParams(int vertexCount, params VertexAttributeDescriptor[] attributes)
    {
        wanted = new(attributes);
        wanted.Deinterleave(new byte[wanted.Stride * vertexCount], Changing());
    }

    public void SetVertexBufferData<T>(T[] data, int dataStart, int bufferStart, int count, int stream = 0, MeshUpdateFlags flags = MeshUpdateFlags.Default)
        where T : struct
    {
        if (stream != 0)
            throw new UnityShim.MissingApiException("meshes have one vertex stream here");
        var layout = wanted ?? new(Content);
        var buffer = layout.Interleave(Content);
        var bytes = MemoryMarshal.AsBytes(data.AsSpan(dataStart, count));
        bytes.CopyTo(buffer.AsSpan(bufferStart * System.Runtime.CompilerServices.Unsafe.SizeOf<T>()));
        layout.Deinterleave(buffer, Changing());
    }

    public static MeshDataArray AcquireReadOnlyMeshData(Mesh mesh) => new([new(mesh)]);
    public static MeshDataArray AcquireReadOnlyMeshData(Mesh[] meshes) => new(Array.ConvertAll(meshes, m => new MeshData(m)));
    public static MeshDataArray AcquireReadOnlyMeshData(List<Mesh> meshes) => AcquireReadOnlyMeshData(meshes.ToArray());

    public readonly struct MeshDataArray : IDisposable
    {
        private readonly MeshData[] all;
        internal MeshDataArray(MeshData[] all) => this.all = all;
        public int Length => all.Length;
        public MeshData this[int index] => all[index];
        public void Dispose() { }
    }

    /// <summary>A mesh as jobs read it.</summary>
    public readonly struct MeshData
    {
        private readonly Mesh mesh;
        private readonly VertexLayout layout;
        private readonly Lazy<byte[]> vertices;

        internal MeshData(Mesh mesh)
        {
            var (content, ordered) = (mesh.Content, new VertexLayout(mesh.Content));
            (this.mesh, layout) = (mesh, ordered);
            vertices = new(() => Pinned<byte>(ordered.Interleave(content)));
        }

        private static byte[] Pinned<T>(ReadOnlySpan<T> values) where T : struct
        {
            var source = MemoryMarshal.AsBytes(values);
            var pinned = GC.AllocateUninitializedArray<byte>(source.Length, pinned: true);
            source.CopyTo(pinned);
            return pinned;
        }

        public int vertexCount => mesh.vertexCount;
        public int subMeshCount => mesh.subMeshCount;
        public int vertexBufferCount => mesh.vertexBufferCount;
        public IndexFormat indexFormat => mesh.indexFormat;
        public SubMeshDescriptor GetSubMesh(int index) => mesh.GetSubMesh(index);

        private VertexAttributeDescriptor? Find(VertexAttribute attribute)
        {
            var index = Array.FindIndex(layout.Attributes, a => a.attribute == attribute);
            return index < 0 ? null : layout.Attributes[index];
        }

        public bool HasVertexAttribute(VertexAttribute attribute) => Find(attribute) is not null;
        public int GetVertexAttributeDimension(VertexAttribute attribute) => Find(attribute)?.dimension ?? 0;
        public VertexAttributeFormat GetVertexAttributeFormat(VertexAttribute attribute) => Find(attribute)?.format ?? default;
        public int GetVertexAttributeStream(VertexAttribute attribute) => Find(attribute)?.stream ?? -1;
        public int GetVertexAttributeOffset(VertexAttribute attribute) => layout.OffsetOf(attribute);
        public int GetVertexBufferStride(int stream) => stream == 0 ? layout.Stride : 0;

        public NativeArray<T> GetVertexData<T>(int stream = 0) where T : struct =>
            NativeArray<T>.Over(vertices.Value, 0, stream == 0 ? vertices.Value.Length : 0);

        public NativeArray<T> GetIndexData<T>() where T : struct
        {
            var all = mesh.Content.SubMeshes.SelectMany(p => p.Indices);
            var bytes = indexFormat == IndexFormat.UInt16
                ? Pinned<ushort>(all.Select(i => (ushort)i).ToArray())
                : Pinned<int>(all.ToArray());
            return NativeArray<T>.Over(bytes, 0, bytes.Length);
        }
    }

    public GraphicsBuffer GetVertexBuffer(int index)
    {
        var layout = new VertexLayout(Content);
        return new(layout.Interleave(Content), layout.Stride);
    }
}

/// <summary>Bytes that would be on the graphics card.</summary>
public sealed class GraphicsBuffer : IDisposable
{
    private readonly byte[] data;

    internal GraphicsBuffer(byte[] data, int stride) => (this.data, this.stride) = (data, stride);

    public int stride { get; }
    public int count => stride == 0 ? 0 : data.Length / stride;
    public void GetData(Array target) => Buffer.BlockCopy(data, 0, target, 0, Math.Min(data.Length, Buffer.ByteLength(target)));
    public void Release() { }
    public void Dispose() { }
}
