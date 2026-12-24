using UnityEngine.Rendering;
using UnityShim.Assets;
using UnityShim.Yaml;

namespace UnityEngine;

public class Shader : Object
{
    private static readonly Dictionary<string, string> PathsByName = new(StringComparer.Ordinal);
    private static readonly HashSet<string> NamesRead = new(StringComparer.OrdinalIgnoreCase);
    private static readonly List<string> PropertyNames = [];
    private static readonly Dictionary<string, int> PropertyIds = new(StringComparer.Ordinal);

    private ShaderSource parsed = null!;
    private Dictionary<string, ShaderProperty> byName = null!;

    /// <summary>The source of a shader a tool made; one that is a file has it there.</summary>
    internal string? MadeSource { get; private init; }

    internal string SourceText => MadeSource ?? VirtualFiles.ReadText(
        File?.Path ?? throw new UnityShim.MissingApiException($"the source of shader {name} isn't here"));

    internal static Shader FromSource(string source)
    {
        var made = new Shader { MadeSource = source };
        made.Read(source);
        return made;
    }

    private const string BuiltInGuid = "0000000000000000f000000000000000";
    private const long StandardId = 46;
    private static readonly Dictionary<(string Guid, long Id), Shader> StandIns = [];

    /// <summary>What a material refers to when this is only there because that isn't.</summary>
    internal YamlNode? StandsFor { get; private init; }

    internal static Shader StandInFor(YamlNode? reference)
    {
        var key = (reference?.String("guid") ?? "", reference?.Long("fileID") ?? 0);
        if (StandIns.TryGetValue(key, out var known))
            return known;
        var name = key switch
        {
            (BuiltInGuid, StandardId) => "Standard",
            (BuiltInGuid, _) => "Hidden/BuiltInShader",
            _ => "Hidden/InternalErrorShader",
        };
        var made = new Shader { StandsFor = reference?.Clone() ?? YamlNode.Reference(null) };
        made.Read($"Shader \"{name}\" {{ SubShader {{ Pass {{ }} }} }}");
        return StandIns[key] = made;
    }

    internal ShaderSource Source => parsed;

    internal void Read(string text)
    {
        parsed = ShaderSource.Parse(text);
        // Of two properties with one name, materials get the first.
        byName = parsed.Properties.DistinctBy(p => p.Name).ToDictionary(p => p.Name);
        name = parsed.Name;
        Node.MapAt("m_ParsedForm").MapAt("m_PropInfo").Set("m_Props", DeclaredProperties());
    }

    /// <summary>The properties as Unity keeps them, for tools that read them that way.</summary>
    private YamlNode DeclaredProperties()
    {
        var list = YamlNode.Sequence();
        foreach (var property in parsed.Properties)
        {
            var attributes = YamlNode.Sequence();
            foreach (var attribute in property.DrawerAttributes)
                attributes.Items.Add(YamlNode.Scalar(attribute));
            var item = YamlNode.Map();
            item.Add("m_Name", YamlNode.Scalar(property.Name));
            item.Add("m_Description", YamlNode.Scalar(property.DisplayName));
            item.Add("m_Attributes", attributes);
            item.Add("m_Type", YamlNode.Scalar((int)property.Type));
            item.Add("m_Flags", YamlNode.Scalar((int)property.Flags));
            list.Items.Add(item);
        }
        return list;
    }

    private protected override void CopyContentFrom(Object other)
    {
        var source = (Shader)other;
        (parsed, byName) = (source.parsed, source.byName);
    }

    internal ShaderProperty? Property(string name) => byName.GetValueOrDefault(name);

    /// <summary>Looks through the newest files first: tools look for shaders they just made.</summary>
    public static Shader? Find(string name)
    {
        if (LoadNamed(name) is { } known)
            return known;
        var written = VirtualFiles.Written.Where(IsShader).ToList();
        foreach (var path in written.Concat(AssetStore.AllPaths().Where(IsShader)))
        {
            if (!NamesRead.Add(path))
                continue;
            if (ShaderSource.NameIn(VirtualFiles.ReadText(path)) is { } found)
                PathsByName.TryAdd(found, path);
            if (LoadNamed(name) is { } shader)
                return shader;
        }
        return null;
    }

    private static Shader? LoadNamed(string name) =>
        PathsByName.TryGetValue(name, out var path) ? AssetStore.LoadPath(path)?.MainObject as Shader : null;

    private static bool IsShader(string path) => path.EndsWith(".shader", StringComparison.OrdinalIgnoreCase);

    /// <summary>Tools reach for it by name.</summary>
    internal string customEditor => parsed.CustomEditor;
    public bool isSupported => true;
    public int renderQueue => RenderQueues.Parse(parsed.Tags.GetValueOrDefault("Queue", "Geometry"));
    public int maximumLOD { get; set; } = -1;

    public int GetPropertyCount() => parsed.Properties.Count;
    public string GetPropertyName(int index) => parsed.Properties[index].Name;
    public int GetPropertyNameId(int index) => PropertyToID(GetPropertyName(index));
    public string GetPropertyDescription(int index) => parsed.Properties[index].DisplayName;
    public ShaderPropertyType GetPropertyType(int index) => parsed.Properties[index].Type;
    public ShaderPropertyFlags GetPropertyFlags(int index) => parsed.Properties[index].Flags;
    public string[] GetPropertyAttributes(int index) => parsed.Properties[index].DrawerAttributes;
    public float GetPropertyDefaultFloatValue(int index) => parsed.Properties[index].Default.x;
    public int GetPropertyDefaultIntValue(int index) => (int)parsed.Properties[index].Default.x;
    public Vector4 GetPropertyDefaultVectorValue(int index) => parsed.Properties[index].Default;
    public Vector2 GetPropertyRangeLimits(int index) => parsed.Properties[index].Range;
    public string GetPropertyTextureDefaultName(int index) => parsed.Properties[index].DefaultTexture;
    public TextureDimension GetPropertyTextureDimension(int index) => parsed.Properties[index].Dimension;
    public int FindPropertyIndex(string name) => parsed.Properties.FindIndex(p => p.Name == name);

    public static int PropertyToID(string name)
    {
        lock (PropertyIds)
        {
            if (PropertyIds.TryGetValue(name, out var id))
                return id;
            PropertyNames.Add(name);
            return PropertyIds[name] = PropertyNames.Count - 1;
        }
    }

    internal static string PropertyName(int id)
    {
        lock (PropertyIds)
            return PropertyNames[id];
    }

    private static readonly HashSet<string> GlobalKeywords = new(StringComparer.Ordinal);
    public static void EnableKeyword(string keyword) => GlobalKeywords.Add(keyword);
    public static void DisableKeyword(string keyword) => GlobalKeywords.Remove(keyword);
    public static bool IsKeywordEnabled(string keyword) => GlobalKeywords.Contains(keyword);
}

internal static class RenderQueues
{
    /// <summary>Reads a queue such as <c>Transparent-100</c>.</summary>
    public static int Parse(string tag)
    {
        var split = tag.AsSpan().IndexOfAny('+', '-');
        var name = (split < 0 ? tag : tag[..split]).Trim();
        var offset = split < 0 ? 0 : int.TryParse(tag.AsSpan(split), out var parsed) ? parsed : 0;
        return offset + name.ToLowerInvariant() switch
        {
            "background" => 1000,
            "alphatest" => 2450,
            "transparent" => 3000,
            "overlay" => 4000,
            _ => 2000,
        };
    }
}
