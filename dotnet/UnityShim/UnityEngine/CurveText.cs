using System.Globalization;
using System.Text;
using UnityShim.Yaml;

namespace UnityEngine;

/// <summary>Keys as text, to and from. A dance has millions of numbers, too many for a node each.</summary>
internal static class CurveText
{
    private static ReadOnlySpan<byte> Blank => " \r\n"u8;

    public static List<Keyframe> Read(YamlNode keys) => Read(keys, "x")[0];

    /// <summary>The keys of each of the <paramref name="parts"/> of a curve of vectors.</summary>
    public static List<Keyframe>[] Read(YamlNode keys, string parts)
    {
        var curves = Array.ConvertAll(new int[parts.Length], _ => new List<Keyframe>());
        var key = new Keyframe[parts.Length];
        if (!keys.IsUnread)
        {
            foreach (var item in keys.Items)
            {
                key.AsSpan().Fill(NewKey);
                foreach (var (name, value) in item.Entries)
                    for (var i = 0; i < key.Length; i++)
                        SetField(ref key[i], Encoding.UTF8.GetBytes(name),
                            value.Kind == YamlKind.Map ? value.Float(parts[i].ToString()) : value.AsFloat());
                Finish();
            }
            return curves;
        }
        var text = keys.UnreadText;
        var hasKey = false;
        while (true)
        {
            text = text.TrimStart(Blank);
            if (text.StartsWith("- "u8))
            {
                if (hasKey)
                    Finish();
                key.AsSpan().Fill(NewKey);
                hasKey = true;
                text = text[2..].TrimStart(Blank);
            }
            var colon = text.IndexOf((byte)':');
            if (colon < 0)
                break;
            var name = text[..colon];
            text = text[(colon + 1)..].TrimStart((byte)' ');
            // Unity breaks long vectors over two lines.
            var end = text.IndexOf(text.StartsWith("{"u8) ? (byte)'}' : (byte)'\n');
            var value = end < 0 ? text : text[..end];
            text = end < 0 ? [] : text[(end + 1)..];
            SetFields(key, name, value, parts);
        }
        if (hasKey)
            Finish();
        return curves;

        void Finish()
        {
            for (var i = 0; i < curves.Length; i++)
                curves[i].Add(key[i]);
        }
    }

    private static void SetFields(Keyframe[] key, ReadOnlySpan<byte> name, ReadOnlySpan<byte> value, string parts)
    {
        if (!value.StartsWith("{"u8))
        {
            var number = YamlNode.ParseFloat(value.TrimEnd(Blank));
            foreach (ref var part in key.AsSpan())
                SetField(ref part, name, number);
            return;
        }
        value = value[1..];
        foreach (var range in value.Split((byte)','))
            if (value[range].Trim(Blank) is [var part, (byte)':', .. var number] && parts.IndexOf((char)part, StringComparison.Ordinal) is var i and >= 0)
                SetField(ref key[i], name, YamlNode.ParseFloat(number.TrimStart((byte)' ')));
    }

    /// <summary>The time of the last key of a list that isn't empty.</summary>
    public static float LastTime(YamlNode keys)
    {
        if (!keys.IsUnread)
            return keys.Items[^1].Float("time");
        var field = "time:"u8;
        var text = keys.UnreadText;
        var value = text[(text.LastIndexOf(field) + field.Length)..];
        var end = value.IndexOf((byte)'\n');
        return YamlNode.ParseFloat((end < 0 ? value : value[..end]).Trim(Blank));
    }

    private static readonly Keyframe NewKey = new() { inWeight = 1 / 3f, outWeight = 1 / 3f };

    private static void SetField(ref Keyframe key, ReadOnlySpan<byte> name, float value)
    {
        if (name.SequenceEqual("time"u8)) key.time = value;
        else if (name.SequenceEqual("value"u8)) key.value = value;
        else if (name.SequenceEqual("inSlope"u8)) key.inTangent = value;
        else if (name.SequenceEqual("outSlope"u8)) key.outTangent = value;
        else if (name.SequenceEqual("tangentMode"u8)) key.TangentMode = (int)value;
        else if (name.SequenceEqual("weightedMode"u8)) key.weightedMode = (WeightedMode)value;
        else if (name.SequenceEqual("inWeight"u8)) key.inWeight = value;
        else if (name.SequenceEqual("outWeight"u8)) key.outWeight = value;
    }

    public static YamlNode Write(IReadOnlyCollection<Keyframe> frames)
    {
        var text = new StringBuilder();
        foreach (var k in frames)
            AppendKey(text, k.time, k.TangentMode, k.weightedMode, field => YamlNode.FloatText(field(k)));
        return ToNode(text);
    }

    /// <summary>Keys of vectors, where <paramref name="each"/> has the keys of each part at the same times.</summary>
    public static YamlNode Write(string parts, IEnumerable<Keyframe[]> each)
    {
        var text = new StringBuilder();
        foreach (var at in each)
            AppendKey(text, at[0].time, at[0].TangentMode, at.Aggregate(WeightedMode.None, (all, k) => all | k.weightedMode),
                field => $"{{{string.Join(", ", at.Select((k, i) => $"{parts[i]}: {YamlNode.FloatText(field(k))}"))}}}");
        return ToNode(text);
    }

    private static void AppendKey(
        StringBuilder text, float time, int tangentMode, WeightedMode weightedMode, Func<Func<Keyframe, float>, string> write) =>
        text.Append("- serializedVersion: 3\n  time: ").Append(YamlNode.FloatText(time))
            .Append("\n  value: ").Append(write(static k => k.value))
            .Append("\n  inSlope: ").Append(write(static k => k.inTangent))
            .Append("\n  outSlope: ").Append(write(static k => k.outTangent))
            .Append(CultureInfo.InvariantCulture, $"\n  tangentMode: {tangentMode}\n  weightedMode: {(int)weightedMode}")
            .Append("\n  inWeight: ").Append(write(static k => k.inWeight))
            .Append("\n  outWeight: ").Append(write(static k => k.outWeight)).Append('\n');

    private static YamlNode ToNode(StringBuilder text) =>
        text.Length == 0 ? YamlNode.Sequence() : YamlNode.Unread(Encoding.UTF8.GetBytes(text.ToString()), 0);
}
