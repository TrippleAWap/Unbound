using UnityShim.Yaml;

namespace UnityEngine.Animations;

[Serializable]
public struct ConstraintSource
{
    public Transform? sourceTransform { get; set; }
    public float weight { get; set; }
}

[Flags]
public enum Axis { None = 0, X = 1, Y = 2, Z = 4 }

public interface IConstraint
{
    bool constraintActive { get; set; }
    float weight { get; set; }
    bool locked { get; set; }
    int sourceCount { get; }
    ConstraintSource GetSource(int index);
    void SetSource(int index, ConstraintSource source);
    int AddSource(ConstraintSource source);
    void RemoveSource(int index);
    void GetSources(List<ConstraintSource> sources);
    void SetSources(List<ConstraintSource> sources);
}

public class ConstraintBehaviour : Behaviour, IConstraint
{
    public bool constraintActive
    {
        get => Node.Bool("m_Active");
        set => SetField("m_Active", YamlNode.Scalar(value));
    }
    public float weight
    {
        get => Node.Float("m_Weight", 1);
        set => SetField("m_Weight", YamlNode.Scalar(value));
    }
    public bool locked
    {
        get => Node.Bool("m_IsLocked");
        set => SetField("m_IsLocked", YamlNode.Scalar(value));
    }

    private List<YamlNode> Sources => Node.SequenceAt("m_Sources").Items;

    public int sourceCount => Sources.Count;
    public ConstraintSource GetSource(int index) => new()
    {
        sourceTransform = Resolve<Transform>(Sources[index].Find("sourceTransform")),
        weight = Sources[index].Float("weight"),
    };
    public void SetSource(int index, ConstraintSource source)
    {
        Sources[index] = Saved(source);
        MarkDirty();
    }
    public int AddSource(ConstraintSource source)
    {
        Sources.Add(Saved(source));
        MarkDirty();
        return Sources.Count - 1;
    }
    public void RemoveSource(int index)
    {
        Sources.RemoveAt(index);
        MarkDirty();
    }
    public void GetSources(List<ConstraintSource> sources)
    {
        sources.Clear();
        sources.AddRange(Enumerable.Range(0, sourceCount).Select(GetSource));
    }
    public void SetSources(List<ConstraintSource> sources)
    {
        Sources.Clear();
        Sources.AddRange(sources.Select(Saved));
        MarkDirty();
    }

    /// <summary>The axes a constraint moves are saved one by one; it moves all it says nothing about.</summary>
    private protected Axis ReadAxes(string field) =>
        new[] { Axis.X, Axis.Y, Axis.Z }.Where(a => Node.Int(field + a, 1) != 0).Aggregate(Axis.None, (all, a) => all | a);

    private protected Vector3 ReadVector(string field, float otherwise = 0) =>
        Node.Find(field) is { } saved ? YamlValues.Vector3(saved) : new(otherwise, otherwise, otherwise);

    private protected void WriteAxes(string field, Axis value)
    {
        foreach (var axis in new[] { Axis.X, Axis.Y, Axis.Z })
            SetField(field + axis, YamlNode.Scalar(value.HasFlag(axis)));
    }

    private static YamlNode Saved(ConstraintSource source)
    {
        var saved = YamlNode.Map();
        saved.Add("sourceTransform", YamlNode.Reference(source.sourceTransform));
        saved.Add("weight", YamlNode.Scalar(source.weight));
        return saved;
    }
}

public class ParentConstraint : ConstraintBehaviour
{
    private const string Translations = "m_TranslationOffsets", Rotations = "m_RotationOffsets";

    public Vector3 translationAtRest
    {
        get => ReadVector("m_TranslationAtRest");
        set => SetField("m_TranslationAtRest", YamlValues.Of(value));
    }
    public Vector3 rotationAtRest
    {
        get => ReadVector("m_RotationAtRest");
        set => SetField("m_RotationAtRest", YamlValues.Of(value));
    }
    private Vector3 Offset(string list, int source) =>
        YamlValues.Vector3(Node.SequenceAt(list).Items.ElementAtOrDefault(source));

    private void SetOffset(string list, int source, Vector3 value)
    {
        var offsets = Node.SequenceAt(list).Items;
        while (offsets.Count <= source)
            offsets.Add(YamlValues.Of(Vector3.zero));
        offsets[source] = YamlValues.Of(value);
        MarkDirty();
    }

    public Vector3 GetTranslationOffset(int source) => Offset(Translations, source);
    public void SetTranslationOffset(int source, Vector3 value) => SetOffset(Translations, source, value);
    public Vector3 GetRotationOffset(int source) => Offset(Rotations, source);
    public void SetRotationOffset(int source, Vector3 value) => SetOffset(Rotations, source, value);

    public Axis translationAxis
    {
        get => ReadAxes("m_AffectTranslation");
        set => WriteAxes("m_AffectTranslation", value);
    }
    public Axis rotationAxis
    {
        get => ReadAxes("m_AffectRotation");
        set => WriteAxes("m_AffectRotation", value);
    }
}

public class PositionConstraint : ConstraintBehaviour
{
    public Vector3 translationAtRest
    {
        get => ReadVector("m_TranslationAtRest");
        set => SetField("m_TranslationAtRest", YamlValues.Of(value));
    }
    public Vector3 translationOffset
    {
        get => ReadVector("m_TranslationOffset");
        set => SetField("m_TranslationOffset", YamlValues.Of(value));
    }
    public Axis translationAxis
    {
        get => ReadAxes("m_AffectTranslation");
        set => WriteAxes("m_AffectTranslation", value);
    }
}

public class RotationConstraint : ConstraintBehaviour
{
    public Vector3 rotationAtRest
    {
        get => ReadVector("m_RotationAtRest");
        set => SetField("m_RotationAtRest", YamlValues.Of(value));
    }
    public Vector3 rotationOffset
    {
        get => ReadVector("m_RotationOffset");
        set => SetField("m_RotationOffset", YamlValues.Of(value));
    }
    public Axis rotationAxis
    {
        get => ReadAxes("m_AffectRotation");
        set => WriteAxes("m_AffectRotation", value);
    }
}

public class ScaleConstraint : ConstraintBehaviour
{
    public Vector3 scaleAtRest
    {
        get => ReadVector("m_ScaleAtRest", 1);
        set => SetField("m_ScaleAtRest", YamlValues.Of(value));
    }
    public Vector3 scaleOffset
    {
        get => ReadVector("m_ScaleOffset", 1);
        set => SetField("m_ScaleOffset", YamlValues.Of(value));
    }
    public Axis scalingAxis
    {
        get => ReadAxes("m_AffectScaling");
        set => WriteAxes("m_AffectScaling", value);
    }
}

public class AimConstraint : ConstraintBehaviour
{
    public enum WorldUpType { SceneUp, ObjectUp, ObjectRotationUp, Vector, None }

    public Vector3 rotationAtRest
    {
        get => ReadVector("m_RotationAtRest");
        set => SetField("m_RotationAtRest", YamlValues.Of(value));
    }
    public Vector3 rotationOffset
    {
        get => ReadVector("m_RotationOffset");
        set => SetField("m_RotationOffset", YamlValues.Of(value));
    }
    public Axis rotationAxis
    {
        get => ReadAxes("m_AffectRotation");
        set => WriteAxes("m_AffectRotation", value);
    }
    public Vector3 aimVector
    {
        get => ReadVector("m_AimVector");
        set => SetField("m_AimVector", YamlValues.Of(value));
    }
    public Vector3 upVector
    {
        get => ReadVector("m_UpVector");
        set => SetField("m_UpVector", YamlValues.Of(value));
    }
    public Vector3 worldUpVector
    {
        get => ReadVector("m_WorldUpVector");
        set => SetField("m_WorldUpVector", YamlValues.Of(value));
    }
    public WorldUpType worldUpType
    {
        get => (WorldUpType)Node.Int("m_UpType");
        set => SetField("m_UpType", YamlNode.Scalar((int)value));
    }
    public Transform? worldUpObject
    {
        get => GetReference<Transform>("m_WorldUpObject");
        set => SetReference("m_WorldUpObject", value);
    }
}

public class LookAtConstraint : ConstraintBehaviour
{
    public Vector3 rotationAtRest
    {
        get => ReadVector("m_RotationAtRest");
        set => SetField("m_RotationAtRest", YamlValues.Of(value));
    }
    public Vector3 rotationOffset
    {
        get => ReadVector("m_RotationOffset");
        set => SetField("m_RotationOffset", YamlValues.Of(value));
    }
    public float roll
    {
        get => Node.Float("m_Roll");
        set => SetField("m_Roll", YamlNode.Scalar(value));
    }
    public bool useUpObject
    {
        get => Node.Bool("m_UseUpObject");
        set => SetField("m_UseUpObject", YamlNode.Scalar(value));
    }
    public Transform? worldUpObject
    {
        get => GetReference<Transform>("m_WorldUpObject");
        set => SetReference("m_WorldUpObject", value);
    }
}

/// <summary>A field clips can't move.</summary>
[AttributeUsage(AttributeTargets.All)]
public class NotKeyableAttribute : Attribute { }
