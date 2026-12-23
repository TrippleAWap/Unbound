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

    private static YamlNode Saved(ConstraintSource source)
    {
        var saved = YamlNode.Map();
        saved.Add("sourceTransform", YamlNode.Reference(source.sourceTransform));
        saved.Add("weight", YamlNode.Scalar(source.weight));
        return saved;
    }
}

public class ParentConstraint : ConstraintBehaviour { }
public class PositionConstraint : ConstraintBehaviour { }
public class RotationConstraint : ConstraintBehaviour { }
public class ScaleConstraint : ConstraintBehaviour { }

public class AimConstraint : ConstraintBehaviour
{
    public enum WorldUpType { SceneUp, ObjectUp, ObjectRotationUp, Vector, None }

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
