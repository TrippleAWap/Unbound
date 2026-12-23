using System.Globalization;
using System.Text;
using System.Text.RegularExpressions;
using UnityEngine;

namespace UnityShim.Assets;

/// <summary>Tells what kind of asset a YAML file holds without reading all of it, as searches go
/// through every file of the project.</summary>
internal static partial class MainType
{
    private static ReadOnlySpan<byte> Header => "--- !u!"u8;

    private static readonly Dictionary<string, Type?> Known = new(StringComparer.OrdinalIgnoreCase);

    [GeneratedRegex(@"^(\d+) &(-?\d+)")]
    private static partial Regex HeaderPattern();

    [GeneratedRegex(@"m_Script: \{fileID: (-?\d+), guid: ([0-9a-f]{32})")]
    private static partial Regex ScriptPattern();

    public static Type? Of(string path)
    {
        if (VirtualFiles.IsWritten(path))
            return AssetStore.LoadPath(path)?.MainObject?.GetType();
        if (!Known.TryGetValue(path, out var type))
            Known[path] = type = Read(path);
        return type;
    }

    private static Type? Read(string path)
    {
        if (path.EndsWith(".prefab", StringComparison.OrdinalIgnoreCase))
            return typeof(GameObject);
        var content = VirtualFiles.Read(path);
        if (MeshFile.Is(content))
            return typeof(Mesh);
        var rest = content.AsSpan();
        Type? first = null;
        while (rest.IndexOf(Header) is >= 0 and var start)
        {
            rest = rest[(start + Header.Length)..];
            if (HeaderPattern().Match(FirstLine(rest)) is not { Success: true } header)
                continue;
            var classId = int.Parse(header.Groups[1].ValueSpan, CultureInfo.InvariantCulture);
            var isMain = long.Parse(header.Groups[2].ValueSpan, CultureInfo.InvariantCulture) == classId * 100_000L;
            if (!isMain && first is not null)
                continue;
            var end = rest.IndexOf(Header);
            var type = classId == ObjectTypes.Script ? ScriptIn(rest[..(end < 0 ? rest.Length : end)]) : ObjectTypes.TypeOf(classId);
            if (isMain)
                return type;
            first = type;
        }
        return first;
    }

    private static string FirstLine(ReadOnlySpan<byte> text)
    {
        var end = text.IndexOf((byte)'\n');
        return Encoding.UTF8.GetString(end < 0 ? text : text[..end]);
    }

    private static Type ScriptIn(ReadOnlySpan<byte> document)
    {
        var start = document.IndexOf("m_Script: "u8);
        var script = start < 0 ? null : ScriptPattern().Match(FirstLine(document[start..]));
        return script is { Success: true }
            ? Scripts.TypeOf(script.Groups[2].Value, long.Parse(script.Groups[1].ValueSpan, CultureInfo.InvariantCulture)) ?? typeof(ScriptableObject)
            : typeof(ScriptableObject);
    }
}
