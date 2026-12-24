using System.Globalization;
using System.Text.RegularExpressions;
using UnityEngine.Rendering;

namespace UnityEngine;

/// <summary>A property a shader declares.</summary>
internal sealed record ShaderProperty(
    string Name,
    string DisplayName,
    ShaderPropertyType Type,
    string[] Attributes,
    Vector4 Default,
    string DefaultTexture,
    Vector2 Range,
    TextureDimension Dimension
)
{
    public ShaderPropertyFlags Flags { get; } = FlagsOf(Attributes);

    /// <summary>The attributes that have no meaning to Unity itself.</summary>
    public string[] DrawerAttributes { get; } = Attributes.Where(a => FlagsOf([a]) == ShaderPropertyFlags.None).ToArray();

    private static ShaderPropertyFlags FlagsOf(string[] attributes)
    {
        var flags = ShaderPropertyFlags.None;
        foreach (var attribute in attributes)
            flags |= attribute switch
            {
                "HideInInspector" => ShaderPropertyFlags.HideInInspector,
                "PerRendererData" => ShaderPropertyFlags.PerRendererData,
                "NoScaleOffset" => ShaderPropertyFlags.NoScaleOffset,
                "Normal" => ShaderPropertyFlags.Normal,
                "HDR" => ShaderPropertyFlags.HDR,
                "Gamma" => ShaderPropertyFlags.Gamma,
                "NonModifiableTextureData" => ShaderPropertyFlags.NonModifiableTextureData,
                "MainTexture" => ShaderPropertyFlags.MainTexture,
                "MainColor" => ShaderPropertyFlags.MainColor,
                _ => ShaderPropertyFlags.None,
            };
        return flags;
    }
}

/// <summary>What a shader's source says about it: its name, properties and tags.</summary>
internal sealed partial class ShaderSource
{
    private readonly string source;
    private int position;

    private ShaderSource(string source) => this.source = source;

    public string Name { get; private set; } = "";
    public List<ShaderProperty> Properties { get; } = [];
    public string CustomEditor => EditorPattern().Match(source).Groups["name"].Value;
    /// <summary>Tags of the first subshader.</summary>
    public Dictionary<string, string> Tags { get; } = new(StringComparer.OrdinalIgnoreCase);

    [GeneratedRegex("^\\s*Shader\\s*\"(?<name>[^\"]*)\"", RegexOptions.Multiline)]
    private static partial Regex NamePattern();
    [GeneratedRegex("^\\s*CustomEditor\\s*\"(?<name>[^\"]*)\"", RegexOptions.Multiline | RegexOptions.RightToLeft)]
    private static partial Regex EditorPattern();
    [GeneratedRegex("\\bSubShader\\b")]
    private static partial Regex SubShaderPattern();
    [GeneratedRegex("""
        //[^\n]*|/\*.*?\*/|\b(?:CG|HLSL)(?:PROGRAM|INCLUDE)\b.*?\bEND(?:CG|HLSL)\b|"(?<text>[^"\n]*)"|(?<word>\w+)|(?<brace>[{}])
        """, RegexOptions.Singleline)]
    private static partial Regex TokenPattern();
    [GeneratedRegex("\"(?<key>[^\"]*)\"\\s*=\\s*\"(?<value>[^\"]*)\"")]
    private static partial Regex TagPattern();

    private IReadOnlyList<string[]>? subShaders;
    /// <summary>The names of the passes of each subshader; those without one are empty.</summary>
    public IReadOnlyList<string[]> SubShaders => subShaders ??= ReadPasses();

    private List<string[]> ReadPasses()
    {
        const int InSubShader = 2, InPass = 3;
        var found = new List<List<string>>();
        var (depth, word) = (0, "");
        foreach (Match token in TokenPattern().Matches(source))
        {
            var text = token.Groups["text"];
            if (token.Groups["word"].Success)
                word = token.Groups["word"].Value;
            else if (token.Groups["brace"].Value == "}")
                depth--;
            else if (token.Groups["brace"].Success)
            {
                depth++;
                if (depth == InSubShader && word == "SubShader")
                    found.Add([]);
                else if (depth == InPass && word is "Pass" or "GrabPass")
                    found.LastOrDefault()?.Add("");
            }
            else if (text.Success && depth == InPass && word == "Name" && found is [.., [.., _] passes])
                passes[^1] = text.Value;
            else if (text.Success && depth == InSubShader && word == "UsePass")
                found.LastOrDefault()?.Add(text.Value[(text.Value.LastIndexOf('/') + 1)..]);
        }
        return found.ConvertAll(passes => passes.ToArray());
    }

    public static string? NameIn(string source) =>
        NamePattern().Match(source) is { Success: true } match ? match.Groups["name"].Value : null;

    public static ShaderSource Parse(string text)
    {
        var shader = new ShaderSource(text);
        var name = NamePattern().Match(text);
        if (!name.Success)
            return shader;
        shader.Name = name.Groups["name"].Value;
        shader.position = name.Index + name.Length;
        shader.SkipSpace();
        shader.TrySkip('{');
        shader.SkipSpace();
        if (string.CompareOrdinal(text, shader.position, "Properties", 0, "Properties".Length) == 0)
        {
            shader.position += "Properties".Length;
            shader.ReadProperties();
        }
        shader.ReadTags();
        return shader;
    }

    private void ReadProperties()
    {
        SkipSpace();
        TrySkip('{');
        for (SkipSpace(); position < source.Length && source[position] != '}'; SkipSpace())
            if (ReadProperty() is { } property)
                Properties.Add(property);
            else
                return;
        position++;
    }

    private ShaderProperty? ReadProperty()
    {
        var attributes = new List<string>();
        while (TrySkip('['))
        {
            attributes.Add(ReadUntil(']').Trim());
            position++;
            SkipSpace();
        }
        var name = ReadWord();
        SkipSpace();
        if (name.Length == 0 || !TrySkip('('))
            return null;
        SkipSpace();
        var displayName = ReadString();
        SkipSpace();
        TrySkip(',');
        SkipSpace();
        var type = ReadWord();
        SkipSpace();
        var range = type.Equals("Range", StringComparison.OrdinalIgnoreCase) ? ReadTuple() : default;
        SkipSpace();
        TrySkip(')');
        SkipSpace();
        TrySkip('=');
        SkipSpace();
        var kind = KindOf(type);
        var (value, texture) = kind == ShaderPropertyType.Texture ? (default, ReadTextureDefault())
            : source[position] == '(' ? (ReadTuple(), "")
            : (new Vector4(ReadNumber(), 0), "");
        if (kind == ShaderPropertyType.Range)
            value.x = Mathf.Clamp(value.x, range.x, range.y);
        return new(name, displayName, kind, attributes.ToArray(), value, texture, range, DimensionOf(type));
    }

    private static ShaderPropertyType KindOf(string type) => type.ToLowerInvariant() switch
    {
        "color" => ShaderPropertyType.Color,
        "vector" => ShaderPropertyType.Vector,
        // "Int" has always been a float; the real one came later as "Integer".
        "float" or "int" => ShaderPropertyType.Float,
        "integer" => ShaderPropertyType.Int,
        "range" => ShaderPropertyType.Range,
        _ => ShaderPropertyType.Texture,
    };

    private static TextureDimension DimensionOf(string type) => type.ToLowerInvariant() switch
    {
        "2d" or "rect" => TextureDimension.Tex2D,
        "3d" => TextureDimension.Tex3D,
        "cube" => TextureDimension.Cube,
        "2darray" => TextureDimension.Tex2DArray,
        "cubearray" => TextureDimension.CubeArray,
        "any" => TextureDimension.Any,
        _ => TextureDimension.None,
    };

    private string ReadTextureDefault()
    {
        var name = source[position] == '"' ? ReadString() : ReadWord();
        SkipSpace();
        if (TrySkip('{'))
        {
            ReadUntil('}');
            position++;
        }
        return name;
    }

    private Vector4 ReadTuple()
    {
        var value = new Vector4();
        TrySkip('(');
        for (var i = 0; position < source.Length && source[position] != ')'; i++)
        {
            SkipSpace();
            var part = ReadNumber();
            if (i < 4)
                value[i] = part;
            SkipSpace();
            TrySkip(',');
        }
        position++;
        return value;
    }

    private float ReadNumber()
    {
        var start = position;
        while (position < source.Length && (char.IsAsciiLetterOrDigit(source[position]) || source[position] is '.' or '-' or '+'))
            position++;
        if (position == start)
            position++;
        var digits = source.AsSpan(start, position - start).TrimEnd('f');
        return float.TryParse(digits, NumberStyles.Float, CultureInfo.InvariantCulture, out var number) ? number : 0;
    }

    private string ReadWord()
    {
        var start = position;
        while (position < source.Length && (char.IsAsciiLetterOrDigit(source[position]) || source[position] == '_'))
            position++;
        return source[start..position];
    }

    private string ReadString()
    {
        if (!TrySkip('"'))
            return "";
        var text = ReadUntil('"');
        position++;
        return text;
    }

    private string ReadUntil(char end)
    {
        var at = source.IndexOf(end, position);
        at = at < 0 ? source.Length : at;
        var text = source[position..at];
        position = at;
        return text;
    }

    private bool TrySkip(char c)
    {
        if (position >= source.Length || source[position] != c)
            return false;
        position++;
        return true;
    }

    private void SkipSpace()
    {
        while (position < source.Length)
        {
            if (char.IsWhiteSpace(source[position]))
                position++;
            else if (source.AsSpan(position).StartsWith("//"))
                ReadUntil('\n');
            else if (source.AsSpan(position).StartsWith("/*"))
            {
                var end = source.IndexOf("*/", position + 2, StringComparison.Ordinal);
                position = end < 0 ? source.Length : end + 2;
            }
            else
                return;
        }
    }

    private void ReadTags()
    {
        var subShader = SubShaderPattern().Match(source, Math.Min(position, source.Length));
        if (!subShader.Success)
            return;
        var tags = source.IndexOf("Tags", subShader.Index, StringComparison.Ordinal);
        var pass = source.IndexOf("Pass", subShader.Index, StringComparison.Ordinal);
        if (tags < 0 || (pass >= 0 && pass < tags))
            return;
        var end = source.IndexOf('}', tags);
        foreach (Match tag in TagPattern().Matches(source[tags..(end < 0 ? source.Length : end)]))
            Tags[tag.Groups["key"].Value] = tag.Groups["value"].Value;
    }
}
