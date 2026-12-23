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
}

public class AnimationCurve
{
    private List<Keyframe> frames = [];

    public AnimationCurve() { }
    public AnimationCurve(params Keyframe[] keys) => this.keys = keys;

    public Keyframe[] keys
    {
        get => frames.ToArray();
        set => frames = value.OrderBy(k => k.time).ToList();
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
        var index = frames.FindIndex(k => k.time >= key.time);
        if (index >= 0 && frames[index].time == key.time)
            return -1;
        index = index < 0 ? frames.Count : index;
        frames.Insert(index, key);
        return index;
    }

    public int MoveKey(int index, Keyframe key)
    {
        frames.RemoveAt(index);
        return AddKey(key);
    }
    public void RemoveKey(int index) => frames.RemoveAt(index);

    public float Evaluate(float time)
    {
        if (frames.Count == 0)
            return 0;
        if (time <= frames[0].time)
            return frames[0].value;
        var next = frames.FindIndex(k => k.time > time);
        if (next < 0)
            return frames[^1].value;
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

    internal static AnimationCurve FromYaml(YamlNode node)
    {
        var curve = new AnimationCurve
        {
            preWrapMode = FromInfinity(node.Int("m_PreInfinity", 2)),
            postWrapMode = FromInfinity(node.Int("m_PostInfinity", 2)),
        };
        if (node.Find("m_Curve") is not { Kind: YamlKind.Sequence } saved)
            return curve;
        curve.frames = saved.Items.ConvertAll(k => new Keyframe
        {
            time = k.Float("time"),
            value = k.Float("value"),
            inTangent = k.Float("inSlope"),
            outTangent = k.Float("outSlope"),
            TangentMode = k.Int("tangentMode"),
            weightedMode = (WeightedMode)k.Int("weightedMode"),
            inWeight = k.Float("inWeight", 1 / 3f),
            outWeight = k.Float("outWeight", 1 / 3f),
        });
        return curve;
    }

    internal YamlNode ToYaml()
    {
        var keys = YamlNode.Sequence();
        foreach (var k in frames)
        {
            var key = YamlNode.Map();
            key.Add("serializedVersion", YamlNode.Scalar(3));
            key.Add("time", YamlNode.Scalar(k.time));
            key.Add("value", YamlNode.Scalar(k.value));
            key.Add("inSlope", YamlNode.Scalar(k.inTangent));
            key.Add("outSlope", YamlNode.Scalar(k.outTangent));
            key.Add("tangentMode", YamlNode.Scalar(k.TangentMode));
            key.Add("weightedMode", YamlNode.Scalar((int)k.weightedMode));
            key.Add("inWeight", YamlNode.Scalar(k.inWeight));
            key.Add("outWeight", YamlNode.Scalar(k.outWeight));
            keys.Items.Add(key);
        }
        var curve = YamlNode.Map();
        curve.Add("serializedVersion", YamlNode.Scalar(2));
        curve.Add("m_Curve", keys);
        curve.Add("m_PreInfinity", YamlNode.Scalar(ToInfinity(preWrapMode)));
        curve.Add("m_PostInfinity", YamlNode.Scalar(ToInfinity(postWrapMode)));
        curve.Add("m_RotationOrder", YamlNode.Scalar(4));
        return curve;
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
