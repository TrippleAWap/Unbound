using System.Text;
using UnityEngine;
using Object = UnityEngine.Object;

namespace UnityEditor;

/// <summary>Texts of one language, from a gettext <c>.po</c> file.</summary>
public class LocalizationAsset : Object
{
    private readonly Dictionary<string, string> texts = new(StringComparer.Ordinal);

    public string localeIsoCode { get; set; } = "";
    public bool isEditorAsset { get; set; }

    public string GetLocalizedString(string key) =>
        texts.TryGetValue(key, out var text) && text.Length > 0 ? text : key;
    public void SetLocalizedString(string key, string text) => texts[key] = text;

    internal static LocalizationAsset Parse(string po)
    {
        const string Id = "msgid ", Text = "msgstr ", Language = "Language:";
        var made = new LocalizationAsset();
        var (key, text) = (new StringBuilder(), new StringBuilder());
        var reading = key;
        void Keep()
        {
            if (key.Length > 0)
                made.texts.TryAdd(key.ToString(), text.ToString());
            else if (text.ToString().Split('\n').FirstOrDefault(l => l.StartsWith(Language, StringComparison.OrdinalIgnoreCase)) is { } line)
                made.localeIsoCode = line[Language.Length..].Trim();
        }
        foreach (var line in po.AsSpan().EnumerateLines())
        {
            var part = line.Trim();
            if (part.StartsWith(Id))
            {
                Keep();
                key.Clear();
                text.Clear();
                reading = key;
                part = part[Id.Length..];
            }
            else if (part.StartsWith(Text))
            {
                reading = text;
                part = part[Text.Length..];
            }
            if (part.Trim() is ['"', .. var quoted, '"'])
                AppendUnescaped(reading, quoted);
        }
        Keep();
        return made;
    }

    private static void AppendUnescaped(StringBuilder to, ReadOnlySpan<char> quoted)
    {
        for (var i = 0; i < quoted.Length; i++)
        {
            if (quoted[i] != '\\' || i + 1 == quoted.Length)
            {
                to.Append(quoted[i]);
                continue;
            }
            to.Append(quoted[++i] switch { 'n' => '\n', 't' => '\t', 'r' => '\r', var other => other });
        }
    }
}

public static class L10n
{
    public static string Tr(string text) => text;
    public static string[] Tr(string[] texts) => texts;
}
