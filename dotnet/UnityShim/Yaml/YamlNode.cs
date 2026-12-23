using System.Globalization;
using System.Text;

namespace UnityShim.Yaml;

public enum YamlKind
{
    Scalar,
    Map,
    Sequence,
}

/// <summary>A value of a Unity YAML document. Maps keep their order, as Unity writes it.</summary>
public sealed class YamlNode
{
    private string text = "";
    private readonly List<KeyValuePair<string, YamlNode>>? entries;
    private readonly List<YamlNode>? items;
    private (byte[] Text, int Indent)? unread;

    private YamlNode(string text) => (Kind, this.text) = (YamlKind.Scalar, text);

    private YamlNode(YamlKind kind, bool isInline)
    {
        Kind = kind;
        IsInline = isInline;
        if (kind == YamlKind.Map)
            entries = [];
        else
            items = [];
    }

    public static YamlNode Scalar(string text) => new(text);
    public static YamlNode Scalar(long value) => new(value.ToString(CultureInfo.InvariantCulture));
    public static YamlNode Scalar(bool value) => new(value ? "1" : "0");
    public static YamlNode Scalar(float value) => new(FloatText(value));
    public static YamlNode Map(bool isInline = false) => new(YamlKind.Map, isInline);
    public static YamlNode Sequence() => new(YamlKind.Sequence, false);

    /// <summary>A sequence, never an empty one, that stays text until something looks inside.</summary>
    internal static YamlNode Unread(byte[] text, int indent) => new(YamlKind.Sequence, false) { unread = (text, indent) };

    internal bool IsUnread => unread is not null;
    internal int UnreadIndent => unread?.Indent ?? 0;
    /// <summary>In UTF-8, with a line break at its end.</summary>
    internal ReadOnlySpan<byte> UnreadText => unread is { } u ? u.Text : [];

    public static YamlNode Vector(params ReadOnlySpan<(string Name, float Value)> parts)
    {
        var map = Map(isInline: true);
        foreach (var (name, value) in parts)
            map.Add(name, Scalar(value));
        return map;
    }

    /// <summary>A reference to an object, which is spelled out when the file is written.</summary>
    public static YamlNode Reference(object? target) =>
        new(YamlKind.Map, isInline: true) { Target = target ?? NoTarget };

    /// <summary>What a reference that points at nothing has as its target.</summary>
    public static readonly object NoTarget = new();

    public YamlKind Kind { get; }
    /// <summary>The object this node refers to, once that is known.</summary>
    public object? Target { get; set; }
    /// <summary>Written on one line, like <c>{x: 0, y: 1}</c>.</summary>
    public bool IsInline { get; }
    public List<YamlNode> Items
    {
        get
        {
            if (items is null)
                throw new InvalidOperationException($"{Kind} has no items");
            if (unread is { } u)
            {
                unread = null;
                items.AddRange(YamlReader.ReadItems(Encoding.UTF8.GetString(u.Text), u.Indent));
            }
            return items;
        }
    }
    public List<KeyValuePair<string, YamlNode>> Entries =>
        entries ?? throw new InvalidOperationException($"{Kind} has no entries");

    public string Text
    {
        get => text;
        set => text = Kind == YamlKind.Scalar ? value : throw new InvalidOperationException($"{Kind} has no text");
    }

    public YamlNode? Find(string key)
    {
        if (entries is null)
            return null;
        foreach (var (name, value) in entries)
            if (name == key)
                return value;
        return null;
    }

    /// <summary>The value at a path such as <c>m_SavedProperties.m_Floats</c>.</summary>
    public YamlNode? FindPath(string path)
    {
        YamlNode? node = this;
        foreach (var key in path.Split('.'))
            node = node?.Find(key);
        return node;
    }

    /// <summary>Appends without looking for an entry of that name.</summary>
    public void Add(string key, YamlNode value) => Entries.Add(new(key, value));

    public void Set(string key, YamlNode value)
    {
        var index = Entries.FindIndex(e => e.Key == key);
        if (index < 0)
            Add(key, value);
        else
            Entries[index] = new(key, value);
    }

    public void Remove(string key) => Entries.RemoveAll(e => e.Key == key);

    /// <summary>The sequence called <paramref name="key"/>, made if there is none.</summary>
    public YamlNode SequenceAt(string key)
    {
        if (Find(key) is { Kind: YamlKind.Sequence } found)
            return found;
        var made = Sequence();
        Set(key, made);
        return made;
    }

    public YamlNode MapAt(string key)
    {
        if (Find(key) is { Kind: YamlKind.Map } found)
            return found;
        var made = Map();
        Set(key, made);
        return made;
    }

    public string String(string key) => Find(key)?.Text ?? "";
    public float Float(string key, float otherwise = 0) => Find(key)?.AsFloat() ?? otherwise;
    public long Long(string key, long otherwise = 0) => Find(key)?.AsLong() ?? otherwise;
    public int Int(string key, int otherwise = 0) => (int)Long(key, otherwise);
    public bool Bool(string key) => Long(key) != 0;

    public float AsFloat() => ParseFloat(text);

    internal static float ParseFloat(ReadOnlySpan<char> text) =>
        float.TryParse(text, NumberStyles.Float, CultureInfo.InvariantCulture, out var value) ? value : 0;

    public long AsLong()
    {
        if (long.TryParse(text, NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out var value))
            return value;
        return ulong.TryParse(text, NumberStyles.None, CultureInfo.InvariantCulture, out var large)
            ? unchecked((long)large)
            : (long)AsFloat();
    }

    internal static float ParseFloat(ReadOnlySpan<byte> text) =>
        float.TryParse(text, NumberStyles.Float, CultureInfo.InvariantCulture, out var value) ? value : 0;

    internal static bool AreEqual(YamlNode a, YamlNode b)
    {
        if (a.IsUnread && b.IsUnread)
            return a.unread!.Value.Text == b.unread!.Value.Text || a.UnreadText.SequenceEqual(b.UnreadText);
        if (a.Kind != b.Kind || a.IsUnread != b.IsUnread)
            return false;
        if (a.Target is not null || b.Target is not null)
            return TargetOf(a) == TargetOf(b);
        return a.Kind switch
        {
            YamlKind.Scalar => a.text == b.text,
            YamlKind.Sequence => a.Items.Count == b.Items.Count && a.Items.Zip(b.Items).All(p => AreEqual(p.First, p.Second)),
            _ => a.Entries.Count == b.Entries.Count
                && a.Entries.Zip(b.Entries).All(p => p.First.Key == p.Second.Key && AreEqual(p.First.Value, p.Second.Value)),
        };
    }

    private static object? TargetOf(YamlNode reference) =>
        reference.Target ?? (reference.Find("fileID")?.AsLong() == 0 ? NoTarget : null);

    public YamlNode Clone()
    {
        if (Kind == YamlKind.Scalar)
            return Scalar(text);
        var copy = new YamlNode(Kind, IsInline) { Target = Target, unread = unread };
        if (IsUnread)
            return copy;
        if (entries is not null)
            foreach (var (name, value) in entries)
                copy.Add(name, value.Clone());
        if (items is not null)
            foreach (var item in items)
                copy.Items.Add(item.Clone());
        return copy;
    }

    internal static string FloatText(float value) => value switch
    {
        float.PositiveInfinity => "Infinity",
        float.NegativeInfinity => "-Infinity",
        _ => value.ToString("R", CultureInfo.InvariantCulture).Replace("E", "e", StringComparison.Ordinal),
    };
}
