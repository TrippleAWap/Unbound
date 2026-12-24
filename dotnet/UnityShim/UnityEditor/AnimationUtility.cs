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
    public bool isDiscreteCurve { get; private set; }
    public readonly bool isSerializeReferenceCurve => false;

    public static EditorCurveBinding FloatCurve(string path, Type type, string name) =>
        new() { path = path, type = type, propertyName = name };
    public static EditorCurveBinding PPtrCurve(string path, Type type, string name) =>
        new() { path = path, type = type, propertyName = name, isPPtrCurve = true, isDiscreteCurve = true };
    public static EditorCurveBinding DiscreteCurve(string path, Type type, string name) =>
        new() { path = path, type = type, propertyName = name, isDiscreteCurve = true };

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

public class AnimationClipSettings
{
    public AnimationClip? additiveReferencePoseClip { get; set; }
    public float additiveReferencePoseTime { get; set; }
    public float startTime { get; set; }
    public float stopTime { get; set; }
    public float orientationOffsetY { get; set; }
    public float level { get; set; }
    public float cycleOffset { get; set; }
    public bool hasAdditiveReferencePose { get; set; }
    public bool loopTime { get; set; }
    public bool loopBlend { get; set; }
    public bool loopBlendOrientation { get; set; }
    public bool loopBlendPositionY { get; set; }
    public bool loopBlendPositionXZ { get; set; }
    public bool keepOriginalOrientation { get; set; }
    public bool keepOriginalPositionY { get; set; }
    public bool keepOriginalPositionXZ { get; set; }
    public bool heightFromFeet { get; set; }
    public bool mirror { get; set; }
}

public static class AnimationUtility
{
    public enum TangentMode { Free, Auto, Linear, Constant, ClampedAuto }

    private const string ClipSettings = "m_AnimationClipSettings";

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

    /// <summary>Tools ask for one curve after another, in the order of the clip.</summary>
    [ThreadStatic]
    private static (List<YamlNode> Curves, int Index) lastFound;

    /// <summary>The parts of the vectors that were read last; the next part asked for is likely among them.</summary>
    [ThreadStatic]
    private static (YamlNode Curve, AnimationCurve[] Each) lastRead;

    private static YamlNode? Find(List<YamlNode> curves, Predicate<YamlNode> isWanted)
    {
        if (lastFound.Curves == curves)
            for (var i = lastFound.Index; i <= lastFound.Index + 1 && i < curves.Count; i++)
                if (isWanted(curves[i]))
                    return Found(i);
        return Found(curves.FindIndex(isWanted));

        YamlNode? Found(int index)
        {
            if (index < 0)
                return null;
            lastFound = (curves, index);
            return curves[index];
        }
    }

    public static AnimationCurve? GetEditorCurve(AnimationClip clip, EditorCurveBinding binding)
    {
        if (TransformPart(binding) is not { } place)
            return Find(List(clip, FloatCurves), c => Matches(c, binding))?.Find("curve") is { } curve
                ? AnimationCurve.FromYaml(curve)
                : null;
        if (Find(List(clip, place.List), c => c.String("path") == binding.path)?.Find("curve") is not { } vector)
            return null;
        var parts = PartsOf(place.List);
        // Only keys that are still text can't have changed since.
        if (lastRead.Curve != vector || vector.Find("m_Curve") is not { IsUnread: true })
            lastRead = (vector, AnimationCurve.FromYaml(vector, parts));
        var index = parts.IndexOf(place.Part, StringComparison.Ordinal);
        return index < 0 ? null : lastRead.Each[index].Copy();
    }

    private static string PartsOf(string list) => Array.Find(TransformCurves, t => t.List == list).Parts;

    internal static float LengthOf(AnimationClip clip)
    {
        var length = 0f;
        foreach (var curves in TransformCurves.Select(t => t.List).Append(FloatCurves))
            foreach (var curve in List(clip, curves))
                if (curve.FindPath("curve.m_Curve") is { Kind: YamlKind.Sequence } keys && (keys.IsUnread || keys.Items.Count > 0))
                    length = Math.Max(length, CurveText.LastTime(keys));
        foreach (var curve in List(clip, ObjectCurves))
            if (curve.SequenceAt("curve").Items is [.., var last])
                length = Math.Max(length, last.Float("time"));
        return length;
    }

    public static void SetEditorCurve(AnimationClip clip, EditorCurveBinding binding, AnimationCurve? curve)
    {
        if (TransformPart(binding) is not { } place)
        {
            SetCurve(clip, FloatCurves, binding, curve?.ToYaml());
            return;
        }
        SetTransformCurve(clip, place.List, place.Part, binding.path, curve);
    }

    /// <summary>The parts of a position, rotation or scale are saved as one curve, so their keys are
    /// brought to the same times.</summary>
    private static void SetTransformCurve(AnimationClip clip, string list, char part, string path, AnimationCurve? curve)
    {
        var curves = List(clip, list);
        var index = curves.FindIndex(c => c.String("path") == path);
        clip.MarkDirty();
        if (curve is null)
        {
            if (index >= 0)
                curves.RemoveAt(index);
            return;
        }
        var parts = PartsOf(list);
        var each = index >= 0 && curves[index].Find("curve") is { } saved
            ? AnimationCurve.FromYaml(saved, parts)
            : parts.Select(_ => new AnimationCurve()).ToArray();
        each[parts.IndexOf(part, StringComparison.Ordinal)] = curve;
        var made = YamlNode.Map();
        made.Add("curve", AnimationCurve.ToYaml(parts, each));
        made.Add("path", YamlNode.Scalar(path));
        if (index < 0)
            curves.Add(made);
        else
            curves[index] = made;
    }

    public static void SetEditorCurves(AnimationClip clip, EditorCurveBinding[] bindings, AnimationCurve?[] curves)
    {
        for (var i = 0; i < bindings.Length; i++)
            SetEditorCurve(clip, bindings[i], curves[i]);
    }

    public static void SetObjectReferenceCurves(AnimationClip clip, EditorCurveBinding[] bindings, ObjectReferenceKeyframe[]?[] curves)
    {
        for (var i = 0; i < bindings.Length; i++)
            SetObjectReferenceCurve(clip, bindings[i], curves[i]);
    }

    public static AnimationClipSettings GetAnimationClipSettings(AnimationClip clip)
    {
        var saved = clip.Node.MapAt(ClipSettings);
        return new()
        {
            additiveReferencePoseClip = clip.Resolve<AnimationClip>(saved.Find("m_AdditiveReferencePoseClip")),
            additiveReferencePoseTime = saved.Float("m_AdditiveReferencePoseTime"),
            startTime = saved.Float("m_StartTime"),
            stopTime = saved.Find("m_StopTime")?.AsFloat() ?? clip.length,
            orientationOffsetY = saved.Float("m_OrientationOffsetY"),
            level = saved.Float("m_Level"),
            cycleOffset = saved.Float("m_CycleOffset"),
            hasAdditiveReferencePose = saved.Bool("m_HasAdditiveReferencePose"),
            loopTime = saved.Bool("m_LoopTime"),
            loopBlend = saved.Bool("m_LoopBlend"),
            loopBlendOrientation = saved.Bool("m_LoopBlendOrientation"),
            loopBlendPositionY = saved.Bool("m_LoopBlendPositionY"),
            loopBlendPositionXZ = saved.Bool("m_LoopBlendPositionXZ"),
            keepOriginalOrientation = saved.Bool("m_KeepOriginalOrientation"),
            keepOriginalPositionY = saved.Bool("m_KeepOriginalPositionY"),
            keepOriginalPositionXZ = saved.Bool("m_KeepOriginalPositionXZ"),
            heightFromFeet = saved.Bool("m_HeightFromFeet"),
            mirror = saved.Bool("m_Mirror"),
        };
    }

    public static void SetAnimationClipSettings(AnimationClip clip, AnimationClipSettings settings)
    {
        var saved = clip.Node.MapAt(ClipSettings);
        if (saved.Entries.Count == 0)
            saved.Add("serializedVersion", YamlNode.Scalar(2));
        if (clip.Resolve<AnimationClip>(saved.Find("m_AdditiveReferencePoseClip")) != settings.additiveReferencePoseClip)
            saved.Set("m_AdditiveReferencePoseClip", YamlNode.Reference(settings.additiveReferencePoseClip));
        Change("m_AdditiveReferencePoseTime", YamlNode.Scalar(settings.additiveReferencePoseTime));
        Change("m_StartTime", YamlNode.Scalar(settings.startTime));
        Change("m_StopTime", YamlNode.Scalar(settings.stopTime));
        Change("m_OrientationOffsetY", YamlNode.Scalar(settings.orientationOffsetY));
        Change("m_Level", YamlNode.Scalar(settings.level));
        Change("m_CycleOffset", YamlNode.Scalar(settings.cycleOffset));
        Change("m_HasAdditiveReferencePose", YamlNode.Scalar(settings.hasAdditiveReferencePose));
        Change("m_LoopTime", YamlNode.Scalar(settings.loopTime));
        Change("m_LoopBlend", YamlNode.Scalar(settings.loopBlend));
        Change("m_LoopBlendOrientation", YamlNode.Scalar(settings.loopBlendOrientation));
        Change("m_LoopBlendPositionY", YamlNode.Scalar(settings.loopBlendPositionY));
        Change("m_LoopBlendPositionXZ", YamlNode.Scalar(settings.loopBlendPositionXZ));
        Change("m_KeepOriginalOrientation", YamlNode.Scalar(settings.keepOriginalOrientation));
        Change("m_KeepOriginalPositionY", YamlNode.Scalar(settings.keepOriginalPositionY));
        Change("m_KeepOriginalPositionXZ", YamlNode.Scalar(settings.keepOriginalPositionXZ));
        Change("m_HeightFromFeet", YamlNode.Scalar(settings.heightFromFeet));
        Change("m_Mirror", YamlNode.Scalar(settings.mirror));
        clip.MarkDirty();

        // Tools write back what they read, and a clip that stays as it was needs no copy in the build.
        void Change(string name, YamlNode value)
        {
            if (saved.Find(name) is not { Kind: YamlKind.Scalar } old || old.AsFloat() != value.AsFloat())
                saved.Set(name, value);
        }
    }

    public static void SetAdditiveReferencePose(AnimationClip clip, AnimationClip? pose, float time)
    {
        var settings = GetAnimationClipSettings(clip);
        (settings.additiveReferencePoseClip, settings.additiveReferencePoseTime) = (pose, time);
        settings.hasAdditiveReferencePose = pose != null;
        SetAnimationClipSettings(clip, settings);
    }

    // How a key's mode is packed: whether its sides are apart, then three or four bits for each side.
    private const int Broken = 1, LeftShift = 1, RightShift = 5, SideMask = 0xF;

    private static void ChangeKey(AnimationCurve curve, int index, Func<int, int> change)
    {
        var key = curve[index];
        key.TangentMode = change(key.TangentMode);
        curve.Replace(index, key);
    }

    public static bool GetKeyBroken(AnimationCurve curve, int index) => (curve[index].TangentMode & Broken) != 0;
    public static void SetKeyBroken(AnimationCurve curve, int index, bool broken) =>
        ChangeKey(curve, index, mode => broken ? mode | Broken : mode & ~Broken);
    public static TangentMode GetKeyLeftTangentMode(AnimationCurve curve, int index) =>
        (TangentMode)(curve[index].TangentMode >> LeftShift & SideMask);
    public static TangentMode GetKeyRightTangentMode(AnimationCurve curve, int index) =>
        (TangentMode)(curve[index].TangentMode >> RightShift & SideMask);

    public static void SetKeyLeftTangentMode(AnimationCurve curve, int index, TangentMode mode)
    {
        ChangeKey(curve, index, old => old & ~(SideMask << LeftShift) | (int)mode << LeftShift);
        curve.ShapeTangents(index);
    }

    public static void SetKeyRightTangentMode(AnimationCurve curve, int index, TangentMode mode)
    {
        ChangeKey(curve, index, old => old & ~(SideMask << RightShift) | (int)mode << RightShift);
        curve.ShapeTangents(index);
    }

    internal static (TangentMode Left, TangentMode Right) ModesOf(Keyframe key) =>
        ((TangentMode)(key.TangentMode >> LeftShift & SideMask), (TangentMode)(key.TangentMode >> RightShift & SideMask));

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

    public static bool GetFloatValue(GameObject root, EditorCurveBinding binding, out float data)
    {
        var found = AnimatedField.ReadFloat(root, binding);
        data = found ?? 0;
        return found is not null;
    }

    public static bool GetObjectReferenceValue(GameObject root, EditorCurveBinding binding, out Object? targetObject) =>
        AnimatedField.TryReadReference(root, binding, out targetObject);

    public static void SetAnimationEvents(AnimationClip clip, AnimationEvent[] events) => clip.events = events;
    public static AnimationEvent[] GetAnimationEvents(AnimationClip clip) => clip.events;

    public static Object? GetAnimatedObject(GameObject root, EditorCurveBinding binding)
    {
        var found = root.transform.Find(binding.path)?.gameObject;
        return binding.type == typeof(GameObject) ? found : found?.GetComponent(binding.type);
    }
}
