using System.Globalization;
using System.Text;

namespace UnityShim.Yaml;

/// <summary>Writes documents the way Unity lays them out.</summary>
public static class YamlWriter
{
    private const string Header = "%YAML 1.1\n%TAG !u! tag:unity3d.com,2011:\n";

    public static string Write(IEnumerable<YamlDocument> documents)
    {
        var output = new StringBuilder(Header);
        foreach (var document in documents)
        {
            output.Append(CultureInfo.InvariantCulture, $"--- !u!{document.ClassId} &{document.FileId}");
            if (document.IsStripped)
                output.Append(" stripped");
            output.Append('\n').Append(document.TypeName).Append(":\n");
            WriteEntries(output, document.Body, 2, isMidLine: false);
        }
        return output.ToString();
    }

    private static void WriteEntries(StringBuilder output, YamlNode map, int indent, bool isMidLine)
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

    private static void WriteEntryValue(StringBuilder output, YamlNode value, int indent)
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

    private static void WriteItems(StringBuilder output, YamlNode sequence, int indent, bool isMidLine)
    {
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

    private static bool IsOneLine(YamlNode value) => value.Kind switch
    {
        YamlKind.Scalar => true,
        YamlKind.Map => value.IsInline || value.Entries.Count == 0,
        _ => value.Items.Count == 0,
    };

    private static void WriteInline(StringBuilder output, YamlNode value)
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
                output.Append('[').AppendJoin(", ", value.Items.Select(i => Quote(i.Text))).Append(']');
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
