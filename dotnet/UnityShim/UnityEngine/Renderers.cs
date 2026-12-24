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

public enum SkinQuality { Auto, Bone1, Bone2, Bone4 = 4 }

public class MeshRenderer : Renderer { }

public class SkinnedMeshRenderer : Renderer
{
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

public class TrailRenderer : Renderer { }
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
