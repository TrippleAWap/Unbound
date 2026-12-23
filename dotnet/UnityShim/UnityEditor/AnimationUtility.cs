using UnityEngine;
using UnityShim.Assets;
using UnityShim.Yaml;
using Object = UnityEngine.Object;

namespace UnityEditor;

/// <summary>What one curve of a clip moves.</summary>
public struct EditorCurveBinding : IEquatable<EditorCurveBinding>
{
    public string path;
    public string propertyName;
    public Type type { get; set; }
    public bool isPPtrCurve { get; private set; }
    public readonly bool isDiscreteCurve => isPPtrCurve;

    public static EditorCurveBinding FloatCurve(string path, Type type, string name) =>
        new() { path = path, type = type, propertyName = name };
    public static EditorCurveBinding PPtrCurve(string path, Type type, string name) =>
        new() { path = path, type = type, propertyName = name, isPPtrCurve = true };

    public readonly bool Equals(EditorCurveBinding other) =>
        path == other.path && propertyName == other.propertyName && type == other.type && isPPtrCurve == other.isPPtrCurve;
    public override readonly bool Equals(object? other) => other is EditorCurveBinding b && Equals(b);
    public override readonly int GetHashCode() => HashCode.Combine(path, propertyName, type);
    public static bool operator ==(EditorCurveBinding a, EditorCurveBinding b) => a.Equals(b);
    public static bool operator !=(EditorCurveBinding a, EditorCurveBinding b) => !a.Equals(b);
}

public struct ObjectReferenceKeyframe
{
    public float time;
    public Object? value;
}

public static class AnimationUtility
{
    private const string FloatCurves = "m_FloatCurves", ObjectCurves = "m_PPtrCurves";

    /// <summary>Lists whose keys are vectors, with the property and its parts.</summary>
    private static readonly (string List, string Property, string Parts)[] TransformCurves =
    [
        ("m_PositionCurves", "m_LocalPosition", "xyz"),
        ("m_RotationCurves", "m_LocalRotation", "xyzw"),
        ("m_EulerCurves", "localEulerAnglesRaw", "xyz"),
        ("m_ScaleCurves", "m_LocalScale", "xyz"),
    ];

    private static List<YamlNode> List(AnimationClip clip, string name) => clip.Node.SequenceAt(name).Items;

    public static EditorCurveBinding[] GetCurveBindings(AnimationClip clip)
    {
        var transforms = TransformCurves.SelectMany(t => List(clip, t.List).SelectMany(c => t.Parts.Select(part =>
            EditorCurveBinding.FloatCurve(c.String("path"), typeof(Transform), $"{t.Property}.{part}"))));
        var floats = List(clip, FloatCurves).Select(c =>
            EditorCurveBinding.FloatCurve(c.String("path"), TypeOf(c), c.String("attribute")));
        return transforms.Concat(floats).ToArray();
    }

    public static EditorCurveBinding[] GetObjectReferenceCurveBindings(AnimationClip clip) =>
        List(clip, ObjectCurves).Select(c =>
            EditorCurveBinding.PPtrCurve(c.String("path"), TypeOf(c), c.String("attribute"))).ToArray();

    private static Type TypeOf(YamlNode curve)
    {
        var id = curve.Int("classID");
        return id != ObjectTypes.Script ? ObjectTypes.TypeOf(id)
            : Scripts.TypeOf(curve.Find("script")) ?? typeof(MonoBehaviour);
    }

    private static bool Matches(YamlNode curve, EditorCurveBinding binding) =>
        curve.String("path") == binding.path && curve.String("attribute") == binding.propertyName
        && TypeOf(curve) == binding.type;

    private static (string List, char Part)? TransformPart(EditorCurveBinding binding)
    {
        if (binding.type != typeof(Transform))
            return null;
        foreach (var (list, property, _) in TransformCurves)
            if (binding.propertyName.Length == property.Length + 2 && binding.propertyName.StartsWith(property, StringComparison.Ordinal))
                return (list, binding.propertyName[^1]);
        return null;
    }

    public static AnimationCurve? GetEditorCurve(AnimationClip clip, EditorCurveBinding binding)
    {
        if (TransformPart(binding) is not { } place)
            return List(clip, FloatCurves).Find(c => Matches(c, binding))?.Find("curve") is { } curve
                ? AnimationCurve.FromYaml(curve)
                : null;
        var vector = List(clip, place.List).Find(c => c.String("path") == binding.path)?.Find("curve");
        return vector is null ? null : AnimationCurve.FromYaml(PartOf(vector, place.Part.ToString()));
    }

    private static YamlNode PartOf(YamlNode curve, string part)
    {
        var single = curve.Clone();
        foreach (var key in single.SequenceAt("m_Curve").Items)
            foreach (var field in new[] { "value", "inSlope", "outSlope", "inWeight", "outWeight" })
                if (key.Find(field)?.Find(part) is { } number)
                    key.Set(field, number);
        return single;
    }

    public static void SetEditorCurve(AnimationClip clip, EditorCurveBinding binding, AnimationCurve? curve)
    {
        if (TransformPart(binding) is not { } place)
        {
            SetCurve(clip, FloatCurves, binding, curve?.ToYaml());
            return;
        }
        if (curve is not null)
            throw new NotSupportedException($"setting the curve of {binding.propertyName}");
        List(clip, place.List).RemoveAll(c => c.String("path") == binding.path);
        clip.MarkDirty();
    }

    public static ObjectReferenceKeyframe[]? GetObjectReferenceCurve(AnimationClip clip, EditorCurveBinding binding) =>
        List(clip, ObjectCurves).Find(c => Matches(c, binding))?.SequenceAt("curve").Items
            .Select(k => new ObjectReferenceKeyframe { time = k.Float("time"), value = clip.Resolve<Object>(k.Find("value")) })
            .ToArray();

    public static void SetObjectReferenceCurve(AnimationClip clip, EditorCurveBinding binding, ObjectReferenceKeyframe[]? keys)
    {
        YamlNode? curve = null;
        if (keys is not null)
        {
            curve = YamlNode.Sequence();
            foreach (var key in keys)
            {
                var saved = YamlNode.Map();
                saved.Add("time", YamlNode.Scalar(key.time));
                saved.Add("value", YamlNode.Reference(key.value));
                curve.Items.Add(saved);
            }
        }
        SetCurve(clip, ObjectCurves, binding, curve);
    }

    private static void SetCurve(AnimationClip clip, string list, EditorCurveBinding binding, YamlNode? curve)
    {
        var curves = List(clip, list);
        var index = curves.FindIndex(c => Matches(c, binding));
        clip.MarkDirty();
        if (curve is null)
        {
            if (index >= 0)
                curves.RemoveAt(index);
            return;
        }
        if (index >= 0)
        {
            curves[index].Set("curve", curve);
            return;
        }
        var made = YamlNode.Map();
        made.Add("serializedVersion", YamlNode.Scalar(2));
        made.Add("curve", curve);
        made.Add("attribute", YamlNode.Scalar(binding.propertyName));
        made.Add("path", YamlNode.Scalar(binding.path));
        made.Add("classID", YamlNode.Scalar(ObjectTypes.IdOf(binding.type)));
        made.Add("script", typeof(IScript).IsAssignableFrom(binding.type) ? Scripts.ReferenceTo(binding.type) : YamlNode.Reference(null));
        made.Add("flags", YamlNode.Scalar(0));
        curves.Add(made);
    }

    public static string CalculateTransformPath(Transform target, Transform root)
    {
        var names = new Stack<string>();
        for (var t = target; t != null && t != root; t = t.parent)
            names.Push(t.name);
        return string.Join('/', names);
    }

    public static Object? GetAnimatedObject(GameObject root, EditorCurveBinding binding)
    {
        var found = root.transform.Find(binding.path)?.gameObject;
        return binding.type == typeof(GameObject) ? found : found?.GetComponent(binding.type);
    }
}
