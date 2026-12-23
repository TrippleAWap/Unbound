using UnityShim.Yaml;

namespace UnityEngine;

public class Motion : Object
{
    internal virtual IEnumerable<AnimationClip> Clips => [];
}

public class AnimationClip : Motion
{
    internal override IEnumerable<AnimationClip> Clips => [this];

    private protected override YamlNode NewNode()
    {
        var made = base.NewNode();
        made.Add("serializedVersion", YamlNode.Scalar(7));
        made.Add("m_Legacy", YamlNode.Scalar(0));
        made.Add("m_Compressed", YamlNode.Scalar(0));
        made.Add("m_UseHighQualityCurve", YamlNode.Scalar(1));
        foreach (var list in new[] { "m_RotationCurves", "m_CompressedRotationCurves", "m_EulerCurves", "m_PositionCurves", "m_ScaleCurves", "m_FloatCurves", "m_PPtrCurves" })
            made.Add(list, YamlNode.Sequence());
        made.Add("m_SampleRate", YamlNode.Scalar(60));
        made.Add("m_WrapMode", YamlNode.Scalar(0));
        return made;
    }

    public float frameRate
    {
        get => Node.Float("m_SampleRate", 60);
        set => SetField("m_SampleRate", YamlNode.Scalar(value));
    }

    public float length => Math.Max(
        UnityEditor.AnimationUtility.GetCurveBindings(this)
            .Select(b => UnityEditor.AnimationUtility.GetEditorCurve(this, b))
            .Where(c => c is { length: > 0 }).Select(c => c![c.length - 1].time).DefaultIfEmpty(0).Max(),
        UnityEditor.AnimationUtility.GetObjectReferenceCurveBindings(this)
            .SelectMany(b => UnityEditor.AnimationUtility.GetObjectReferenceCurve(this, b)!)
            .Select(k => k.time).DefaultIfEmpty(0).Max());

    public bool isLooping => Node.FindPath("m_AnimationClipSettings.m_LoopTime")?.AsLong() == 1;
    public bool legacy => Node.Bool("m_Legacy");
}

public class RuntimeAnimatorController : Object
{
    public virtual AnimationClip[] animationClips => [];
}

public class AnimatorOverrideController : RuntimeAnimatorController
{
    public RuntimeAnimatorController? runtimeAnimatorController => GetReference<RuntimeAnimatorController>("m_Controller");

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
