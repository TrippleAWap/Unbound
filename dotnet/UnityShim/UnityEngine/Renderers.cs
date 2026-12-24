using UnityEngine.Rendering;
using UnityShim.Yaml;

namespace UnityEngine;

public class Renderer : Component
{
    private protected override YamlNode NewNode()
    {
        var made = base.NewNode();
        made.Add("m_Enabled", YamlNode.Scalar(1));
        made.Add("m_CastShadows", YamlNode.Scalar(1));
        made.Add("m_ReceiveShadows", YamlNode.Scalar(1));
        made.Add("m_DynamicOccludee", YamlNode.Scalar(1));
        made.Add("m_MotionVectors", YamlNode.Scalar(1));
        made.Add("m_LightProbeUsage", YamlNode.Scalar(1));
        made.Add("m_ReflectionProbeUsage", YamlNode.Scalar(1));
        made.Add("m_RenderingLayerMask", YamlNode.Scalar(1));
        return made;
    }

    public bool enabled
    {
        get => Node.Bool("m_Enabled");
        set => SetField("m_Enabled", YamlNode.Scalar(value));
    }

    public Material?[] sharedMaterials
    {
        get => Node.SequenceAt("m_Materials").Items.Select(m => Resolve<Material>(m)).ToArray();
        set
        {
            var list = YamlNode.Sequence();
            foreach (var material in value)
                list.Items.Add(YamlNode.Reference(material));
            SetField("m_Materials", list);
        }
    }

    public Material?[] materials
    {
        get => sharedMaterials;
        set => sharedMaterials = value;
    }

    public Material? sharedMaterial
    {
        get => sharedMaterials.FirstOrDefault();
        set => sharedMaterials = sharedMaterials is { Length: > 0 } all ? [value, .. all[1..]] : [value];
    }

    public Material? material
    {
        get => sharedMaterial;
        set => sharedMaterial = value;
    }

    public void GetSharedMaterials(List<Material?> results)
    {
        results.Clear();
        results.AddRange(sharedMaterials);
    }

    public GameObject? lightProbeProxyVolumeOverride
    {
        get => GetReference<GameObject>("m_LightProbeVolumeOverride");
        set => SetReference("m_LightProbeVolumeOverride", value);
    }

    public bool allowOcclusionWhenDynamic
    {
        get => Node.Bool("m_DynamicOccludee");
        set => SetField("m_DynamicOccludee", YamlNode.Scalar(value));
    }

    private protected virtual Bounds OwnBounds => GetComponent<MeshFilter>()?.sharedMesh?.bounds ?? default;
    /// <summary>What the bounds move with.</summary>
    private protected virtual Transform Carrier => transform;
    public Matrix4x4 localToWorldMatrix => transform.localToWorldMatrix;
    public Matrix4x4 worldToLocalMatrix => transform.worldToLocalMatrix;
    public Bounds bounds => GeometryUtility.Moved(OwnBounds, Carrier.localToWorldMatrix);

    /// <summary>Not saved, in Unity either.</summary>
    public bool forceRenderingOff { get; set; }

    public ShadowCastingMode shadowCastingMode
    {
        get => (ShadowCastingMode)Node.Int("m_CastShadows");
        set => SetField("m_CastShadows", YamlNode.Scalar((int)value));
    }

    public bool receiveShadows
    {
        get => Node.Bool("m_ReceiveShadows");
        set => SetField("m_ReceiveShadows", YamlNode.Scalar(value));
    }

    public Transform? probeAnchor
    {
        get => GetReference<Transform>("m_ProbeAnchor");
        set => SetReference("m_ProbeAnchor", value);
    }

    public LightProbeUsage lightProbeUsage
    {
        get => (LightProbeUsage)Node.Int("m_LightProbeUsage");
        set => SetField("m_LightProbeUsage", YamlNode.Scalar((int)value));
    }

    public ReflectionProbeUsage reflectionProbeUsage
    {
        get => (ReflectionProbeUsage)Node.Int("m_ReflectionProbeUsage");
        set => SetField("m_ReflectionProbeUsage", YamlNode.Scalar((int)value));
    }
}

public static class GeometryUtility
{
    public static Bounds CalculateBounds(Vector3[] positions, Matrix4x4 transform) =>
        Mesh.BoundsOf(positions.Select(transform.MultiplyPoint3x4));

    internal static Bounds Moved(Bounds bounds, Matrix4x4 transform)
    {
        var e = bounds.extents;
        var reach = Vector3.zero;
        for (var axis = 0; axis < 3; axis++)
        {
            var side = transform.GetColumn(axis) * e[axis];
            reach += new Vector3(MathF.Abs(side.x), MathF.Abs(side.y), MathF.Abs(side.z));
        }
        return new(transform.MultiplyPoint3x4(bounds.center), reach * 2);
    }
}

public enum SkinQuality { Auto, Bone1, Bone2, Bone4 = 4 }

public class MeshRenderer : Renderer { }

public class SkinnedMeshRenderer : Renderer
{
    private protected override Bounds OwnBounds => localBounds;
    private protected override Transform Carrier => rootBone is { } root ? root : transform;

    public void BakeMesh(Mesh mesh) => BakeMesh(mesh, useScale: false);

    /// <summary>Makes <paramref name="mesh"/> the shape this has now, with its bones and blend shapes
    /// where they are. Without <paramref name="useScale"/>, the scale of this ends up in the vertices.</summary>
    public void BakeMesh(Mesh mesh, bool useScale)
    {
        mesh.Clear();
        if (sharedMesh is not { } source)
            return;
        var (vertices, normals, tangents) = (source.vertices, source.normals, source.tangents);
        ApplyShapes(source, vertices, normals, tangents);
        var place = transform;
        var toLocal = useScale ? place.worldToLocalMatrix : Matrix4x4.TRS(place.position, place.rotation, Vector3.one).inverse;
        var bindPoses = source.bindposes;
        var joints = bones.Take(bindPoses.Length)
            .Select((bone, i) => bone == null ? Matrix4x4.zero : toLocal * bone.localToWorldMatrix * bindPoses[i]).ToArray();
        var weights = joints.Length == 0 ? [] : source.boneWeights;
        var unskinned = toLocal * Carrier.localToWorldMatrix;
        for (var i = 0; i < vertices.Length; i++)
        {
            var moved = weights.Length == 0 ? unskinned : Blend(joints, weights[i]);
            vertices[i] = moved.MultiplyPoint3x4(vertices[i]);
            if (i < normals.Length)
                normals[i] = moved.MultiplyVector(normals[i]).normalized;
            if (i < tangents.Length)
            {
                var along = moved.MultiplyVector(tangents[i]).normalized;
                tangents[i] = new(along.x, along.y, along.z, tangents[i].w);
            }
        }
        (mesh.vertices, mesh.normals, mesh.tangents, mesh.colors) = (vertices, normals, tangents, source.colors);
        mesh.CopySurfaceFrom(source);
        mesh.RecalculateBounds();
    }

    private void ApplyShapes(Mesh source, Vector3[] vertices, Vector3[] normals, Vector4[] tangents)
    {
        for (var shape = 0; shape < source.blendShapeCount; shape++)
            if (GetBlendShapeWeight(shape) is not 0 and var weight)
                foreach (var (index, vertex, normal, tangent) in source.ShapeAt(shape, weight))
                {
                    vertices[index] += vertex;
                    if (index < normals.Length)
                        normals[index] += normal;
                    if (index < tangents.Length)
                        tangents[index] += (Vector4)tangent;
                }
    }

    private static Matrix4x4 Blend(Matrix4x4[] joints, BoneWeight weight)
    {
        Span<Vector4> columns = stackalloc Vector4[4];
        Add(columns, weight.boneIndex0, weight.weight0);
        Add(columns, weight.boneIndex1, weight.weight1);
        Add(columns, weight.boneIndex2, weight.weight2);
        Add(columns, weight.boneIndex3, weight.weight3);
        return new(columns[0], columns[1], columns[2], columns[3]);

        void Add(Span<Vector4> sum, int joint, float share)
        {
            if (share == 0 || joint >= joints.Length)
                return;
            for (var i = 0; i < 4; i++)
                sum[i] += joints[joint].GetColumn(i) * share;
        }
    }

    public Mesh? sharedMesh
    {
        get => GetReference<Mesh>("m_Mesh");
        set => SetReference("m_Mesh", value);
    }

    public Transform? rootBone
    {
        get => GetReference<Transform>("m_RootBone");
        set => SetReference("m_RootBone", value);
    }

    public Transform?[] bones
    {
        get => Node.SequenceAt("m_Bones").Items.Select(b => Resolve<Transform>(b)).ToArray();
        set
        {
            var list = YamlNode.Sequence();
            foreach (var bone in value)
                list.Items.Add(YamlNode.Reference(bone));
            SetField("m_Bones", list);
        }
    }

    public Bounds localBounds
    {
        get => YamlValues.Bounds(Node.Find("m_AABB"));
        set => SetField("m_AABB", YamlValues.Of(value));
    }

    public SkinQuality quality
    {
        get => (SkinQuality)Node.Int("m_Quality");
        set => SetField("m_Quality", YamlNode.Scalar((int)value));
    }

    public bool skinnedMotionVectors
    {
        get => Node.Bool("m_SkinnedMotionVectors");
        set => SetField("m_SkinnedMotionVectors", YamlNode.Scalar(value));
    }

    public bool updateWhenOffscreen
    {
        get => Node.Bool("m_UpdateWhenOffscreen");
        set => SetField("m_UpdateWhenOffscreen", YamlNode.Scalar(value));
    }

    public float GetBlendShapeWeight(int index)
    {
        var weights = Node.SequenceAt("m_BlendShapeWeights").Items;
        return index < weights.Count ? weights[index].AsFloat() : 0;
    }

    public void SetBlendShapeWeight(int index, float value)
    {
        var weights = Node.SequenceAt("m_BlendShapeWeights").Items;
        while (weights.Count <= index)
            weights.Add(YamlNode.Scalar(0));
        weights[index] = YamlNode.Scalar(value);
        MarkDirty();
    }
}

public class ParticleSystemRenderer : Renderer
{
    public Material? trailMaterial
    {
        get => sharedMaterials.ElementAtOrDefault(1);
        set => sharedMaterials = [sharedMaterial, value];
    }
}

public class TrailRenderer : Renderer
{
    public bool autodestruct
    {
        get => Node.Bool("m_Autodestruct");
        set => SetField("m_Autodestruct", YamlNode.Scalar(value));
    }
}
public class LineRenderer : Renderer { }
public class SpriteRenderer : Renderer { }

public class MeshFilter : Component
{
    public Mesh? sharedMesh
    {
        get => GetReference<Mesh>("m_Mesh");
        set => SetReference("m_Mesh", value);
    }
    public Mesh? mesh
    {
        get => sharedMesh;
        set => sharedMesh = value;
    }
}
