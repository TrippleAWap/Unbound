using UnityShim.Yaml;

namespace UnityEngine;

public class Motion : Object
{
    internal virtual IEnumerable<AnimationClip> Clips => [];
}

public class AnimationClip : Motion
{
    internal override IEnumerable<AnimationClip> Clips => [this];

    private AnimationClip? original;

    /// <summary>The avatar's own clip this is a copy of, if the copy still does the same.</summary>
    internal AnimationClip? UnchangedOriginal =>
        original is { File.IsMade: false } from && Curves(from).SequenceEqual(Curves(this), EqualFields.Instance) ? from : null;

    internal void IsCopyOf(AnimationClip from) => original = from.original ?? from;

    private protected override void CopyContentFrom(Object other) => IsCopyOf((AnimationClip)other);

    private static IEnumerable<KeyValuePair<string, YamlNode>> Curves(AnimationClip clip) =>
        clip.Node.Entries.Where(e => e.Key is not ("m_Name" or "m_ObjectHideFlags"));

    private sealed class EqualFields : IEqualityComparer<KeyValuePair<string, YamlNode>>
    {
        public static readonly EqualFields Instance = new();
        public bool Equals(KeyValuePair<string, YamlNode> a, KeyValuePair<string, YamlNode> b) =>
            a.Key == b.Key && YamlNode.AreEqual(a.Value, b.Value);
        public int GetHashCode(KeyValuePair<string, YamlNode> field) => field.Key.GetHashCode(StringComparison.Ordinal);
    }

    private protected override YamlNode NewNode()
    {
        var made = base.NewNode();
        made.Add("serializedVersion", YamlNode.Scalar(7));
        made.Add("m_Legacy", YamlNode.Scalar(0));
        made.Add("m_Compressed", YamlNode.Scalar(0));
        made.Add("m_UseHighQualityCurve", YamlNode.Scalar(1));
        foreach (var list in CurveLists)
            made.Add(list, YamlNode.Sequence());
        made.Add("m_SampleRate", YamlNode.Scalar(60));
        made.Add("m_WrapMode", YamlNode.Scalar(0));
        made.Add("m_Bounds", YamlValues.Of(default(Bounds)));
        made.Add("m_Events", YamlNode.Sequence());
        return made;
    }

    public Bounds localBounds
    {
        get => YamlValues.Bounds(Node.Find("m_Bounds"));
        set => SetField("m_Bounds", YamlValues.Of(value));
    }

    public WrapMode wrapMode
    {
        get => (WrapMode)Node.Int("m_WrapMode");
        set => SetField("m_WrapMode", YamlNode.Scalar((int)value));
    }

    public AnimationEvent[] events
    {
        get => Node.SequenceAt("m_Events").Items.Select(e => AnimationEvent.Read(this, e)).ToArray();
        set
        {
            var saved = YamlNode.Sequence();
            saved.Items.AddRange(value.Select(e => e.ToYaml()));
            SetField("m_Events", saved);
        }
    }

    public bool empty =>
        UnityEditor.AnimationUtility.GetCurveBindings(this).Length == 0
        && UnityEditor.AnimationUtility.GetObjectReferenceCurveBindings(this).Length == 0;

    public void SetCurve(string relativePath, Type type, string propertyName, AnimationCurve? curve) =>
        UnityEditor.AnimationUtility.SetEditorCurve(this, UnityEditor.EditorCurveBinding.FloatCurve(relativePath, type, propertyName), curve);

    public void SampleAnimation(GameObject root, float time) => UnityShim.Assets.AnimatedField.Pose(root, this, time);

    public void ClearCurves()
    {
        foreach (var list in CurveLists)
            SetField(list, YamlNode.Sequence());
    }

    private static readonly string[] CurveLists =
    [
        "m_RotationCurves", "m_CompressedRotationCurves", "m_EulerCurves", "m_PositionCurves", "m_ScaleCurves", "m_FloatCurves",
        "m_PPtrCurves",
    ];

    public float frameRate
    {
        get => Node.Float("m_SampleRate", 60);
        set => SetField("m_SampleRate", YamlNode.Scalar(value));
    }

    public float length => UnityEditor.AnimationUtility.LengthOf(this);

    public bool isLooping => Node.FindPath("m_AnimationClipSettings.m_LoopTime")?.AsLong() == 1;
    public bool legacy
    {
        get => Node.Bool("m_Legacy");
        set => SetField("m_Legacy", YamlNode.Scalar(value));
    }
}

public class AnimationEvent
{
    public float time { get; set; }
    public string functionName { get; set; } = "";
    public string stringParameter { get; set; } = "";
    public Object? objectReferenceParameter { get; set; }
    public float floatParameter { get; set; }
    public int intParameter { get; set; }
    public SendMessageOptions messageOptions { get; set; }

    internal static AnimationEvent Read(Object owner, YamlNode saved) => new()
    {
        time = saved.Float("time"),
        functionName = saved.String("functionName"),
        stringParameter = saved.String("data"),
        objectReferenceParameter = owner.Resolve<Object>(saved.Find("objectReferenceParameter")),
        floatParameter = saved.Float("floatParameter"),
        intParameter = saved.Int("intParameter"),
        messageOptions = (SendMessageOptions)saved.Int("messageOptions"),
    };

    internal YamlNode ToYaml()
    {
        var saved = YamlNode.Map();
        saved.Add("time", YamlNode.Scalar(time));
        saved.Add("functionName", YamlNode.Scalar(functionName));
        saved.Add("data", YamlNode.Scalar(stringParameter));
        saved.Add("objectReferenceParameter", YamlNode.Reference(objectReferenceParameter));
        saved.Add("floatParameter", YamlNode.Scalar(floatParameter));
        saved.Add("intParameter", YamlNode.Scalar(intParameter));
        saved.Add("messageOptions", YamlNode.Scalar((int)messageOptions));
        return saved;
    }
}

public enum SendMessageOptions { RequireReceiver, DontRequireReceiver }

public class RuntimeAnimatorController : Object
{
    public virtual AnimationClip[] animationClips => [];
}

public class AnimatorOverrideController : RuntimeAnimatorController
{
    public AnimatorOverrideController() { }
    public AnimatorOverrideController(RuntimeAnimatorController controller) => runtimeAnimatorController = controller;

    public RuntimeAnimatorController? runtimeAnimatorController
    {
        get => GetReference<RuntimeAnimatorController>("m_Controller");
        set => SetReference("m_Controller", value);
    }

    private YamlNode? PairOf(AnimationClip original) =>
        Node.SequenceAt("m_Clips").Items.Find(p => Resolve<AnimationClip>(p.Find("m_OriginalClip")) == original);

    public AnimationClip? this[AnimationClip original]
    {
        get => Resolve<AnimationClip>(PairOf(original)?.Find("m_OverrideClip"));
        set
        {
            var pair = PairOf(original);
            if (pair is null)
            {
                pair = YamlNode.Map();
                pair.Add("m_OriginalClip", YamlNode.Reference(original));
                Node.SequenceAt("m_Clips").Items.Add(pair);
            }
            pair.Set("m_OverrideClip", YamlNode.Reference(value));
            MarkDirty();
        }
    }

    public int overridesCount => runtimeAnimatorController?.animationClips.Distinct().Count() ?? 0;

    public void GetOverrides(List<KeyValuePair<AnimationClip, AnimationClip?>> results)
    {
        results.Clear();
        foreach (var clip in runtimeAnimatorController?.animationClips.Distinct() ?? [])
            results.Add(new(clip, this[clip]));
    }

    public void ApplyOverrides(IList<KeyValuePair<AnimationClip, AnimationClip?>> overrides)
    {
        foreach (var (original, replacement) in overrides)
            this[original] = replacement;
    }

    public override AnimationClip[] animationClips
    {
        get
        {
            var replaced = new Dictionary<AnimationClip, AnimationClip>();
            foreach (var pair in Node.SequenceAt("m_Clips").Items)
                if (Resolve<AnimationClip>(pair.Find("m_OriginalClip")) is { } from
                    && Resolve<AnimationClip>(pair.Find("m_OverrideClip")) is { } to)
                    replaced[from] = to;
            return runtimeAnimatorController?.animationClips.Select(c => replaced.GetValueOrDefault(c, c)).ToArray() ?? [];
        }
    }
}

public enum AnimatorControllerParameterType { Float = 1, Int = 3, Bool = 4, Trigger = 9 }

public class AnimatorControllerParameter
{
    public string name { get; set; } = "";
    public AnimatorControllerParameterType type { get; set; }
    public float defaultFloat { get; set; }
    public int defaultInt { get; set; }
    public bool defaultBool { get; set; }
    public int nameHash => Animator.StringToHash(name);
}
