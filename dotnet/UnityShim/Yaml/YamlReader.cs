using System.Globalization;
using System.Text;

namespace UnityShim.Yaml;

/// <summary>One object of a Unity asset file.</summary>
public sealed record YamlDocument(int ClassId, long FileId, bool IsStripped, string TypeName, YamlNode Body);

/// <summary>Reads the part of YAML that Unity writes.</summary>
public sealed class YamlReader
{
    /// <summary>Lists of keys, which make up most of a clip and are often only copied.</summary>
    private const string Keys = "m_Curve";

    private readonly string source;
    private int position;

    private YamlReader(string source) => this.source = source;

    public static List<YamlDocument> ReadDocuments(string source)
    {
        var documents = new List<YamlDocument>();
        var start = source.StartsWith("--- ", StringComparison.Ordinal)
            ? 0
            : NextDocument(source, 0);
        while (start >= 0)
        {
            var end = NextDocument(source, start + 3);
            documents.Add(ReadDocument(source, start, end < 0 ? source.Length : end));
            start = end;
        }
        return documents;
    }

    /// <summary>Reads a file that is one map, such as a <c>.meta</c>.</summary>
    public static YamlNode ReadMap(string source, int start = 0)
    {
        var reader = new YamlReader(source) { position = start };
        reader.SkipBlankLines();
        return reader.position < source.Length ? reader.ReadBlock(reader.Indent()) : YamlNode.Map();
    }

    internal static List<YamlNode> ReadItems(string source, int indent) => new YamlReader(source).ReadSequence(indent).Items;

    private static int NextDocument(string source, int from)
    {
        var line = source.IndexOf("\n--- ", from, StringComparison.Ordinal);
        return line < 0 ? -1 : line + 1;
    }

    private static YamlDocument ReadDocument(string source, int start, int end)
    {
        var headerEnd = source.IndexOf('\n', start, end - start);
        if (headerEnd < 0)
            headerEnd = end;
        // "--- !u!21 &2100000 stripped"
        var header = source.AsSpan(start, headerEnd - start).Trim();
        var idStart = header.IndexOf("!u!", StringComparison.Ordinal);
        var anchor = header.IndexOf('&');
        if (idStart < 0 || anchor < idStart)
            throw new FormatException($"not a Unity object: {header}");
        var classId = int.Parse(header[(idStart + 3)..anchor].Trim(), CultureInfo.InvariantCulture);
        var fileId = header[(anchor + 1)..];
        var space = fileId.IndexOf(' ');
        var isStripped = space >= 0 && fileId[space..].Contains("stripped", StringComparison.Ordinal);
        if (space >= 0)
            fileId = fileId[..space];

        var bodyStart = Math.Min(headerEnd + 1, end);
        // A clip is the only object of its file, and can be too large to copy lightly.
        var body = end == source.Length ? ReadMap(source, bodyStart) : ReadMap(source[bodyStart..end]);
        var (typeName, fields) = body.Entries.Count > 0 ? body.Entries[0] : new("", YamlNode.Map());
        if (fields.Kind != YamlKind.Map)
            fields = YamlNode.Map();
        return new(classId, long.Parse(fileId, CultureInfo.InvariantCulture), isStripped, typeName, fields);
    }

    private void SkipBlankLines()
    {
        while (position < source.Length)
        {
            var end = LineEnd();
            var line = source.AsSpan(position, end - position).Trim();
            if (line.Length > 0 && line[0] != '%' && line[0] != '#')
                return;
            position = Math.Min(end + 1, source.Length);
        }
    }

    private int LineEnd()
    {
        var end = source.IndexOf('\n', position);
        return end < 0 ? source.Length : end;
    }

    private int Indent()
    {
        var at = position;
        while (at < source.Length && source[at] == ' ')
            at++;
        return at - position;
    }

    private bool IsItem(int at) =>
        at < source.Length && source[at] == '-' && (at + 1 >= source.Length || source[at + 1] is ' ' or '\n' or '\r');

    /// <summary>Reads the block at the current line, which is indented by <paramref name="indent"/>.</summary>
    private YamlNode ReadBlock(int indent) =>
        IsItem(position + indent) ? ReadSequence(indent) : ReadMapping(indent, YamlNode.Map());

    private YamlNode ReadSequence(int indent)
    {
        var sequence = YamlNode.Sequence();
        while (position < source.Length && Indent() == indent && IsItem(position + indent))
        {
            position += indent + 1;
            sequence.Items.Add(ReadItem(indent));
            SkipBlankLines();
        }
        return sequence;
    }

    private YamlNode ReadItem(int indent)
    {
        SkipSpaces();
        if (AtLineEnd())
        {
            NextLine();
            var inner = Indent();
            return inner > indent ? ReadBlock(inner) : YamlNode.Scalar("");
        }
        var column = position - (source.LastIndexOf('\n', position - 1) + 1);
        if (IsItem(position))
            return ReadInnerSequence(column);
        return StartsEntry() ? ReadMapping(column, YamlNode.Map(), isMidLine: true) : ReadValue(indent);
    }

    /// <summary>A sequence that starts on its parent's item line: <c>- - 0</c>.</summary>
    private YamlNode ReadInnerSequence(int column)
    {
        var sequence = YamlNode.Sequence();
        position++;
        sequence.Items.Add(ReadItem(column));
        SkipBlankLines();
        if (position < source.Length && Indent() == column && IsItem(position + column))
            sequence.Items.AddRange(ReadSequence(column).Items);
        return sequence;
    }

    private YamlNode ReadMapping(int indent, YamlNode map, bool isMidLine = false)
    {
        while (position < source.Length)
        {
            if (!isMidLine)
            {
                if (Indent() != indent || IsItem(position + indent))
                    break;
                position += indent;
            }
            isMidLine = false;
            var key = ReadKey();
            SkipSpaces();
            if (key is "m_EditorCurves" or "m_EulerEditorCurves" && AtLineEnd())
            {
                // The same curves once more, for Unity's animation window.
                SkipBlock(indent);
                map.Add(key, YamlNode.Sequence());
                continue;
            }
            map.Add(key, !AtLineEnd() ? ReadValue(indent) : key == Keys ? LeaveUnread(indent) : ReadNested(indent));
            SkipBlankLines();
        }
        return map;
    }

    private YamlNode LeaveUnread(int indent)
    {
        NextLine();
        var inner = Indent();
        if (inner < indent || !IsItem(position + inner))
            return YamlNode.Scalar("");
        var start = position;
        SkipItems(inner);
        var isEnded = source[position - 1] == '\n';
        var text = new byte[Encoding.UTF8.GetByteCount(source.AsSpan(start, position - start)) + (isEnded ? 0 : 1)];
        Encoding.UTF8.GetBytes(source.AsSpan(start, position - start), text);
        text[^1] = (byte)'\n';
        return YamlNode.Unread(text, inner);
    }

    private void SkipItems(int indent)
    {
        while (position < source.Length && Indent() is var next && (next > indent || (next == indent && IsItem(position + indent))))
            NextLine();
    }

    private void SkipBlock(int indent)
    {
        NextLine();
        SkipItems(indent);
    }

    private YamlNode ReadNested(int indent)
    {
        NextLine();
        SkipBlankLines();
        if (position >= source.Length)
            return YamlNode.Scalar("");
        var inner = Indent();
        // Unity indents a list no further than its key.
        var isNested = inner > indent || (inner == indent && IsItem(position + inner));
        return isNested ? ReadBlock(inner) : YamlNode.Scalar("");
    }

    /// <summary>Whether a key starts here, rather than a plain value.</summary>
    private bool StartsEntry()
    {
        if (source[position] is '{' or '[')
            return false;
        if (source[position] is '"' or '\'')
        {
            var quoteEnd = QuotedEnd(position);
            return quoteEnd < source.Length && source[quoteEnd] == ':';
        }
        return KeyEnd() >= 0;
    }

    private int KeyEnd()
    {
        for (var at = position; at < source.Length && source[at] is not ('\n' or '\r'); at++)
            if (source[at] == ':' && (at + 1 >= source.Length || source[at + 1] is ' ' or '\n' or '\r'))
                return at;
        return -1;
    }

    private string ReadKey()
    {
        if (position < source.Length && source[position] is '"' or '\'')
        {
            var quoted = ReadQuoted();
            position++;
            return quoted;
        }
        var end = KeyEnd();
        if (end < 0)
            throw new FormatException($"expected a key: {source.AsSpan(position, LineEnd() - position)}");
        var key = source[position..end];
        position = end + 1;
        return key;
    }

    private YamlNode ReadValue(int indent)
    {
        switch (source[position])
        {
            case '{' or '[':
                var flow = ReadFlow();
                NextLine();
                return flow;
            case '"' or '\'':
                var quoted = YamlNode.Scalar(ReadQuoted());
                NextLine();
                return quoted;
            default:
                return YamlNode.Scalar(ReadPlain(indent));
        }
    }

    /// <summary>An unquoted value, which goes on over deeper lines.</summary>
    private string ReadPlain(int indent)
    {
        var end = LineEnd();
        var first = source.AsSpan(position, end - position).Trim().ToString();
        NextLine();
        StringBuilder? folded = null;
        while (position < source.Length && !AtLineEnd() && Indent() > indent)
        {
            end = LineEnd();
            folded ??= new StringBuilder(first);
            folded.Append(' ').Append(source.AsSpan(position, end - position).Trim());
            NextLine();
        }
        return folded?.ToString() ?? first;
    }

    private YamlNode ReadFlow()
    {
        SkipFlowSpace();
        if (source[position] == '{')
            return ReadFlowMap();
        if (source[position] == '[')
            return ReadFlowSequence();
        if (source[position] is '"' or '\'')
            return YamlNode.Scalar(ReadQuoted());
        var start = position;
        while (position < source.Length && source[position] is not (',' or '}' or ']'))
            position++;
        return YamlNode.Scalar(source.AsSpan(start, position - start).Trim().ToString());
    }

    private YamlNode ReadFlowMap()
    {
        var map = YamlNode.Map(isInline: true);
        position++;
        while (!TryCloseFlow('}'))
        {
            var key = ReadKey();
            SkipFlowSpace();
            map.Add(key, ReadFlow());
        }
        // An empty map is spelled like this wherever it is.
        return map.Entries.Count == 0 ? YamlNode.Map() : map;
    }

    private YamlNode ReadFlowSequence()
    {
        var sequence = YamlNode.Sequence();
        position++;
        while (!TryCloseFlow(']'))
            sequence.Items.Add(ReadFlow());
        return sequence;
    }

    private bool TryCloseFlow(char close)
    {
        SkipFlowSpace();
        if (position < source.Length && source[position] == ',')
        {
            position++;
            SkipFlowSpace();
        }
        if (position >= source.Length)
            throw new FormatException($"missing '{close}'");
        if (source[position] != close)
            return false;
        position++;
        return true;
    }

    private int QuotedEnd(int at)
    {
        var quote = source[at++];
        for (; at < source.Length; at++)
        {
            if (source[at] == '\\' && quote == '"')
                at++;
            else if (source[at] == quote)
            {
                if (quote != '\'' || at + 1 >= source.Length || source[at + 1] != '\'')
                    return at + 1;
                at++;
            }
        }
        throw new FormatException("a quoted text has no end");
    }

    private string ReadQuoted()
    {
        var end = QuotedEnd(position);
        var isDouble = source[position] == '"';
        var inner = source.AsSpan(position + 1, end - position - 2);
        position = end;
        if (inner.IndexOfAny("\\'\n") < 0)
            return inner.ToString();
        return isDouble ? Unescape(inner) : Fold(inner).Replace("''", "'", StringComparison.Ordinal);
    }

    private static string Fold(ReadOnlySpan<char> quoted)
    {
        var text = new StringBuilder(quoted.Length);
        for (var at = 0; at < quoted.Length; at++)
            if (quoted[at] is '\n' or '\r')
                at = FoldLine(quoted, at, text);
            else
                text.Append(quoted[at]);
        return text.ToString();
    }

    /// <summary>One line break is a space; each further one stays.</summary>
    private static int FoldLine(ReadOnlySpan<char> quoted, int at, StringBuilder text)
    {
        while (text.Length > 0 && text[^1] == ' ')
            text.Length--;
        var breaks = 0;
        for (; at < quoted.Length && quoted[at] is '\n' or '\r' or ' ' or '\t'; at++)
            if (quoted[at] == '\n')
                breaks++;
        if (breaks == 1)
            text.Append(' ');
        else
            text.Append('\n', breaks - 1);
        return at - 1;
    }

    private static string Unescape(ReadOnlySpan<char> quoted)
    {
        var text = new StringBuilder(quoted.Length);
        for (var at = 0; at < quoted.Length; at++)
        {
            if (quoted[at] is '\n' or '\r')
            {
                at = FoldLine(quoted, at, text);
                continue;
            }
            if (quoted[at] != '\\')
            {
                text.Append(quoted[at]);
                continue;
            }
            at++;
            switch (quoted[at])
            {
                case 'n': text.Append('\n'); break;
                case 'r': text.Append('\r'); break;
                case 't': text.Append('\t'); break;
                case '0': text.Append('\0'); break;
                case 'a': text.Append('\a'); break;
                case 'b': text.Append('\b'); break;
                case 'e': text.Append('\x1b'); break;
                case 'f': text.Append('\f'); break;
                case 'v': text.Append('\v'); break;
                case 'N': text.Append('\x85'); break;
                case '_': text.Append('\xa0'); break;
                case 'x': at = AppendCode(quoted, at, 2, text); break;
                case 'u': at = AppendCode(quoted, at, 4, text); break;
                case 'U': at = AppendCode(quoted, at, 8, text); break;
                case '\r' or '\n':
                    // An escaped line break joins the lines without a space.
                    while (at + 1 < quoted.Length && quoted[at + 1] is '\n' or ' ' or '\t')
                        at++;
                    break;
                default: text.Append(quoted[at]); break;
            }
        }
        return text.ToString();
    }

    private static int AppendCode(ReadOnlySpan<char> quoted, int at, int digits, StringBuilder text)
    {
        var code = int.Parse(quoted.Slice(at + 1, digits), NumberStyles.HexNumber, CultureInfo.InvariantCulture);
        // Half of a surrogate pair is not a code point of its own.
        if (code <= char.MaxValue)
            text.Append((char)code);
        else
            text.Append(char.ConvertFromUtf32(code));
        return at + digits;
    }

    private void SkipSpaces()
    {
        while (position < source.Length && source[position] == ' ')
            position++;
    }

    private void SkipFlowSpace()
    {
        while (position < source.Length && source[position] is ' ' or '\n' or '\r')
            position++;
    }

    private bool AtLineEnd() => position >= source.Length || source[position] is '\n' or '\r';
    private void NextLine() => position = Math.Min(LineEnd() + 1, source.Length);
}
