using UnityShim.Yaml;

namespace UnityEngine;

public enum WeightedMode
{
    None,
    In,
    Out,
    Both,
}

public enum WrapMode
{
    Default = 0,
    Once = 1,
    Clamp = 1,
    Loop = 2,
    PingPong = 4,
    ClampForever = 8,
}

public struct Keyframe
{
    public Keyframe(float time, float value) : this(time, value, 0, 0) { }

    public Keyframe(float time, float value, float inTangent, float outTangent)
        : this(time, value, inTangent, outTangent, 1 / 3f, 1 / 3f) => weightedMode = WeightedMode.None;

    public Keyframe(float time, float value, float inTangent, float outTangent, float inWeight, float outWeight)
    {
        (this.time, this.value, this.inTangent, this.outTangent) = (time, value, inTangent, outTangent);
        (this.inWeight, this.outWeight, weightedMode) = (inWeight, outWeight, WeightedMode.Both);
    }

    public float time { get; set; }
    public float value { get; set; }
    public float inTangent { get; set; }
    public float outTangent { get; set; }
    public float inWeight { get; set; }
    public float outWeight { get; set; }
    public WeightedMode weightedMode { get; set; }
    internal int TangentMode { get; set; }
    public int tangentMode
    {
        readonly get => TangentMode;
        set => TangentMode = value;
    }
}

public class AnimationCurve
{
    private List<Keyframe> frames = [];

    public AnimationCurve() { }
    public AnimationCurve(params Keyframe[] keys) => this.keys = keys;

    internal AnimationCurve Copy() => new() { frames = [.. frames], preWrapMode = preWrapMode, postWrapMode = postWrapMode };

    public Keyframe[] keys
    {
        get => frames.ToArray();
        set => frames = value.OrderBy(k => k.time).ToList();
    }
    public void CopyFrom(AnimationCurve other)
    {
        keys = other.keys;
        (preWrapMode, postWrapMode) = (other.preWrapMode, other.postWrapMode);
    }
    public int length => frames.Count;
    public Keyframe this[int index] => frames[index];
    public WrapMode preWrapMode { get; set; } = WrapMode.ClampForever;
    public WrapMode postWrapMode { get; set; } = WrapMode.ClampForever;

    public static AnimationCurve Constant(float start, float end, float value) => Linear(start, value, end, value);

    public static AnimationCurve Linear(float start, float startValue, float end, float endValue)
    {
        if (start == end)
            return new(new Keyframe(start, startValue));
        var slope = (endValue - startValue) / (end - start);
        return new(new Keyframe(start, startValue, 0, slope), new Keyframe(end, endValue, slope, 0));
    }

    public static AnimationCurve EaseInOut(float start, float startValue, float end, float endValue) =>
        new(new Keyframe(start, startValue), new Keyframe(end, endValue));

    public int AddKey(float time, float value) => AddKey(new(time, value));

    public int AddKey(Keyframe key)
    {
        var index = FirstFrom(key.time);
        if (index < frames.Count && frames[index].time == key.time)
            return -1;
        frames.Insert(index, key);
        return index;
    }

    public int MoveKey(int index, Keyframe key)
    {
        frames.RemoveAt(index);
        return AddKey(key);
    }
    public void RemoveKey(int index) => frames.RemoveAt(index);
    public void ClearKeys() => frames.Clear();

    internal void Replace(int index, Keyframe key) => frames[index] = key;

    public void SmoothTangents(int index, float weight)
    {
        var key = frames[index];
        key.inTangent = key.outTangent = Mathf.LerpUnclamped(SlopeTo(index, index - 1), SlopeTo(index, index + 1), (1 + weight) / 2);
        frames[index] = key;
    }

    private float SlopeTo(int from, int to) =>
        to < 0 || to >= frames.Count ? 0 : (frames[to].value - frames[from].value) / (frames[to].time - frames[from].time);

    /// <summary>Gives a key the slopes its tangent modes ask for.</summary>
    internal void ShapeTangents(int index)
    {
        var key = frames[index];
        var (left, right) = UnityEditor.AnimationUtility.ModesOf(key);
        key.inTangent = Shaped(left, index, index - 1, key.inTangent);
        key.outTangent = Shaped(right, index, index + 1, key.outTangent);
        frames[index] = key;
    }

    private float Shaped(UnityEditor.AnimationUtility.TangentMode mode, int index, int neighbor, float own)
    {
        switch (mode)
        {
            case UnityEditor.AnimationUtility.TangentMode.Linear:
                return SlopeTo(index, neighbor);
            case UnityEditor.AnimationUtility.TangentMode.Constant:
                return float.PositiveInfinity;
            case UnityEditor.AnimationUtility.TangentMode.Auto or UnityEditor.AnimationUtility.TangentMode.ClampedAuto:
                var (before, after) = (SlopeTo(index, index - 1), SlopeTo(index, index + 1));
                var turnsBack = before * after <= 0;
                return index == 0 || index == frames.Count - 1 || (turnsBack && mode == UnityEditor.AnimationUtility.TangentMode.ClampedAuto)
                    ? 0
                    : (before + after) / 2;
            default:
                return own;
        }
    }

    public float Evaluate(float time)
    {
        if (frames.Count == 0)
            return 0;
        if (time <= frames[0].time)
            return frames[0].value;
        if (time >= frames[^1].time)
            return frames[^1].value;
        var next = FirstFrom(MathF.BitIncrement(time));
        var (a, b) = (frames[next - 1], frames[next]);
        if (float.IsInfinity(a.outTangent) || float.IsInfinity(b.inTangent))
            return a.value;
        return a.weightedMode.HasFlag(WeightedMode.Out) || b.weightedMode.HasFlag(WeightedMode.In)
            ? Weighted(a, b, time)
            : Hermite(a, b, time);
    }

    private static float Hermite(Keyframe a, Keyframe b, float time)
    {
        var span = b.time - a.time;
        var t = (time - a.time) / span;
        var (t2, t3) = (t * t, t * t * t);
        return (2 * t3 - 3 * t2 + 1) * a.value + (t3 - 2 * t2 + t) * span * a.outTangent
            + (3 * t2 - 2 * t3) * b.value + (t3 - t2) * span * b.inTangent;
    }

    /// <summary>A Bézier curve whose handles reach as far as the weights say.</summary>
    private static float Weighted(Keyframe a, Keyframe b, float time)
    {
        var span = b.time - a.time;
        var x = (time - a.time) / span;
        var outWeight = a.weightedMode.HasFlag(WeightedMode.Out) ? a.outWeight : 1 / 3f;
        var inWeight = b.weightedMode.HasFlag(WeightedMode.In) ? b.inWeight : 1 / 3f;
        var (low, high) = (0f, 1f);
        for (var i = 0; i < 24; i++)
        {
            var middle = (low + high) / 2;
            if (Bezier(0, outWeight, 1 - inWeight, 1, middle) < x)
                low = middle;
            else
                high = middle;
        }
        return Bezier(a.value, a.value + a.outTangent * outWeight * span, b.value - b.inTangent * inWeight * span, b.value, low);
    }

    private static float Bezier(float p0, float p1, float p2, float p3, float t)
    {
        var u = 1 - t;
        return u * u * u * p0 + 3 * u * u * t * p1 + 3 * u * t * t * p2 + t * t * t * p3;
    }

    internal static AnimationCurve FromYaml(YamlNode node) =>
        FromYaml(node, node.Find("m_Curve") is { Kind: YamlKind.Sequence } keys ? CurveText.Read(keys) : []);

    /// <summary>One curve for each of the <paramref name="parts"/> of a curve of vectors.</summary>
    internal static AnimationCurve[] FromYaml(YamlNode node, string parts) =>
        node.Find("m_Curve") is { Kind: YamlKind.Sequence } keys
            ? Array.ConvertAll(CurveText.Read(keys, parts), frames => FromYaml(node, frames))
            : parts.Select(_ => FromYaml(node, [])).ToArray();

    private static AnimationCurve FromYaml(YamlNode node, List<Keyframe> frames) => new()
    {
        frames = frames,
        preWrapMode = FromInfinity(node.Int("m_PreInfinity", 2)),
        postWrapMode = FromInfinity(node.Int("m_PostInfinity", 2)),
    };

    internal YamlNode ToYaml() => ToYaml(CurveText.Write(frames));

    private YamlNode ToYaml(YamlNode keys)
    {
        var curve = YamlNode.Map();
        curve.Add("serializedVersion", YamlNode.Scalar(2));
        curve.Add("m_Curve", keys);
        curve.Add("m_PreInfinity", YamlNode.Scalar(ToInfinity(preWrapMode)));
        curve.Add("m_PostInfinity", YamlNode.Scalar(ToInfinity(postWrapMode)));
        curve.Add("m_RotationOrder", YamlNode.Scalar(4));
        return curve;
    }

    /// <summary>One curve of vectors, with a key wherever any of its parts has one.</summary>
    internal static YamlNode ToYaml(string parts, AnimationCurve[] each)
    {
        var times = each.SelectMany(c => c.frames).Select(k => k.time).Distinct().Order();
        return each[0].ToYaml(CurveText.Write(parts, times.Select(time => Array.ConvertAll(each, c => c.KeyAt(time)))));
    }

    /// <summary>The first key at or after a time, or how many there are.</summary>
    private int FirstFrom(float time)
    {
        var (low, high) = (0, frames.Count);
        while (low < high)
        {
            var middle = (low + high) / 2;
            if (frames[middle].time < time)
                low = middle + 1;
            else
                high = middle;
        }
        return low;
    }

    /// <summary>The key at a time, or one that would leave the curve as it is.</summary>
    private Keyframe KeyAt(float time)
    {
        var next = FirstFrom(time);
        if (next < frames.Count && frames[next].time == time)
            return frames[next];
        if (next == 0 || next == frames.Count)
            return new(time, Evaluate(time));
        var (a, b) = (frames[next - 1], frames[next]);
        if (float.IsInfinity(a.outTangent) || float.IsInfinity(b.inTangent))
            return new(time, a.value, float.PositiveInfinity, float.PositiveInfinity);
        var step = (b.time - a.time) * 1e-3f;
        var slope = (Evaluate(time + step) - Evaluate(time - step)) / (2 * step);
        return new(time, Evaluate(time), slope, slope);
    }

    private static WrapMode FromInfinity(int saved) => saved switch
    {
        0 => WrapMode.PingPong,
        1 => WrapMode.Loop,
        _ => WrapMode.ClampForever,
    };

    private static int ToInfinity(WrapMode mode) => mode switch
    {
        WrapMode.PingPong => 0,
        WrapMode.Loop => 1,
        _ => 2,
    };
}

/// <summary>Kept as it was read: no tool has needed to look inside one yet.</summary>
public class Gradient
{
    internal YamlNode Node { get; init; } = YamlNode.Map();
}
