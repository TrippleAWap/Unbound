using System.Globalization;
using System.Text;

namespace UnityShim.Yaml;

/// <summary>Writes documents the way Unity lays them out.</summary>
public static class YamlWriter
{
    private const string Header = "%YAML 1.1\n%TAG !u! tag:unity3d.com,2011:\n";

    /// <summary>In UTF-8.</summary>
    public static byte[] Write(IEnumerable<YamlDocument> documents)
    {
        var output = new YamlOutput();
        output.Append(Header);
        foreach (var document in documents)
        {
            output.Append(string.Create(CultureInfo.InvariantCulture, $"--- !u!{document.ClassId} &{document.FileId}"));
            if (document.IsStripped)
                output.Append(" stripped");
            output.Append('\n').Append(document.TypeName).Append(":\n");
            WriteEntries(output, document.Body, 2, isMidLine: false);
        }
        return output.ToArray();
    }

    private static void WriteEntries(YamlOutput output, YamlNode map, int indent, bool isMidLine)
    {
        foreach (var (key, value) in map.Entries)
        {
            if (!isMidLine)
                output.Append(' ', indent);
            isMidLine = false;
            output.Append(Quote(key)).Append(':');
            WriteEntryValue(output, value, indent);
        }
    }

    private static void WriteEntryValue(YamlOutput output, YamlNode value, int indent)
    {
        if (IsOneLine(value))
        {
            output.Append(' ');
            WriteInline(output, value);
            output.Append('\n');
            return;
        }
        output.Append('\n');
        if (value.Kind == YamlKind.Map)
            WriteEntries(output, value, indent + 2, isMidLine: false);
        else
            WriteItems(output, value, indent, isMidLine: false);
    }

    private static void WriteItems(YamlOutput output, YamlNode sequence, int indent, bool isMidLine)
    {
        if (sequence.IsUnread && !isMidLine)
        {
            WriteUnread(output, sequence, indent);
            return;
        }
        foreach (var item in sequence.Items)
        {
            if (!isMidLine)
                output.Append(' ', indent);
            isMidLine = false;
            output.Append("- ");
            if (IsOneLine(item))
            {
                WriteInline(output, item);
                output.Append('\n');
            }
            else if (item.Kind == YamlKind.Map)
                WriteEntries(output, item, indent + 2, isMidLine: true);
            else
                WriteItems(output, item, indent + 2, isMidLine: true);
        }
    }

    private static void WriteUnread(YamlOutput output, YamlNode sequence, int indent)
    {
        var text = sequence.UnreadText;
        if (sequence.UnreadIndent == indent)
        {
            output.Append(text);
            return;
        }
        while (!text.IsEmpty)
        {
            var end = text.IndexOf((byte)'\n') + 1;
            output.Append(' ', indent);
            output.Append(text[sequence.UnreadIndent..end]);
            text = text[end..];
        }
    }

    private static bool IsOneLine(YamlNode value) => value.Kind switch
    {
        YamlKind.Scalar => true,
        YamlKind.Map => value.IsInline || value.Entries.Count == 0,
        _ => !value.IsUnread && value.Items.Count == 0,
    };

    private static void WriteInline(YamlOutput output, YamlNode value)
    {
        switch (value.Kind)
        {
            case YamlKind.Scalar:
                output.Append(Quote(value.Text));
                break;
            case YamlKind.Map:
                output.Append('{');
                var isFirst = true;
                foreach (var (key, inner) in value.Entries)
                {
                    output.Append(isFirst ? "" : ", ").Append(Quote(key)).Append(": ");
                    WriteInline(output, inner);
                    isFirst = false;
                }
                output.Append('}');
                break;
            default:
                output.Append($"[{string.Join(", ", value.Items.Select(i => Quote(i.Text)))}]");
                break;
        }
    }

    private static string Quote(string text)
    {
        if (text.Length == 0)
            return "";
        if (text.AsSpan().ContainsAnyInRange('\0', '\x1f') || text.AsSpan().ContainsAnyExceptInRange(' ', '~'))
            return DoubleQuote(text);
        return IsPlain(text) ? text : $"'{text.Replace("'", "''", StringComparison.Ordinal)}'";
    }

    private static bool IsPlain(string text)
    {
        if (text[0] == ' ' || text[^1] == ' ' || text[^1] == ':')
            return false;
        if ("-?:,[]{}#&*!|>'\"%@`".Contains(text[0], StringComparison.Ordinal))
            return text[0] == '-' && float.TryParse(text, CultureInfo.InvariantCulture, out _);
        return !text.Contains(": ", StringComparison.Ordinal)
            && !text.Contains(" #", StringComparison.Ordinal)
            && text.AsSpan().IndexOfAny(",[]{}") < 0;
    }

    private static string DoubleQuote(string text)
    {
        var quoted = new StringBuilder(text.Length + 8).Append('"');
        foreach (var c in text.EnumerateRunes())
            _ = c.Value switch
            {
                '"' => quoted.Append("\\\""),
                '\\' => quoted.Append("\\\\"),
                '\n' => quoted.Append("\\n"),
                '\r' => quoted.Append("\\r"),
                '\t' => quoted.Append("\\t"),
                > 0xFFFF => quoted.Append(CultureInfo.InvariantCulture, $"\\U{c.Value:X8}"),
                < ' ' or > '~' => quoted.Append(CultureInfo.InvariantCulture, $"\\u{c.Value:X4}"),
                _ => quoted.Append(c),
            };
        return quoted.Append('"').ToString();
    }
}

/// <summary>Text that turns into bytes as it grows.</summary>
internal sealed class YamlOutput
{
    private const int FlushedAt = 1 << 16;

    private readonly StringBuilder text = new();
    private readonly MemoryStream bytes = new();

    public YamlOutput Append(string part)
    {
        text.Append(part);
        if (text.Length > FlushedAt)
            Flush();
        return this;
    }

    public YamlOutput Append(char c, int count = 1)
    {
        text.Append(c, count);
        return this;
    }

    public void Append(ReadOnlySpan<byte> part)
    {
        Flush();
        bytes.Write(part);
    }

    public byte[] ToArray()
    {
        Flush();
        return bytes.ToArray();
    }

    private void Flush()
    {
        bytes.Write(Encoding.UTF8.GetBytes(text.ToString()));
        text.Clear();
    }
}
