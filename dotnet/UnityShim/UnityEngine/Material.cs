using UnityEngine.Rendering;
using UnityShim.Yaml;

namespace UnityEngine;

[Flags]
public enum MaterialGlobalIlluminationFlags { None, RealtimeEmissive, BakedEmissive, AnyEmissive, EmissiveIsBlack }

public class Material : Object
{
    private const string Floats = "m_Floats", Ints = "m_Ints", Colors = "m_Colors", Textures = "m_TexEnvs";
    private static readonly char[] KeywordSeparators = [' '];

    // Materials have thousands of properties, which files list one after another.
    private Dictionary<(string List, string Name), YamlNode>? saved;

    public Material(Shader shader) => this.shader = shader;

    public Material(Material source)
    {
        source.FindReferences();
        Bind(source.ClassId, source.Node.Clone(), null, 0);
        name = source.name;
        CopyContentFrom(source);
    }

    // Materials can't save these.
    private Dictionary<string, Matrix4x4>? matrices;

    private protected override void CopyContentFrom(Object other) =>
        matrices = ((Material)other).matrices is { } theirs ? new(theirs) : null;

    /// <summary>Rows, one after another.</summary>
    internal Dictionary<string, float[]> Matrices => (matrices ?? []).ToDictionary(
        m => m.Key, m => Enumerable.Range(0, 16).Select(i => m.Value[i / 4, i % 4]).ToArray());

    internal Dictionary<string, float> FloatValues => Named(
        [Floats, Ints], p => p.Type is ShaderPropertyType.Float or ShaderPropertyType.Range or ShaderPropertyType.Int,
        n => HasInteger(n) ? GetInteger(n) : GetFloat(n));
    internal Dictionary<string, Color> Vectors => Named(
        [Colors], p => p.Type is ShaderPropertyType.Color or ShaderPropertyType.Vector, GetColor);

    private Dictionary<string, T> Named<T>(string[] lists, Predicate<ShaderProperty> isKind, Func<string, T> value) =>
        Saved.Keys.Where(k => lists.Contains(k.List)).Select(k => k.Name)
            .Union(KnownShader is { } s ? s.Source.Properties.FindAll(isKind).Select(p => p.Name) : [])
            .ToDictionary(n => n, value);

    private protected override YamlNode NewNode()
    {
        var made = YamlNode.Map();
        made.Add("serializedVersion", YamlNode.Scalar(8));
        made.Add("m_ObjectHideFlags", YamlNode.Scalar(0));
        made.Add("m_Name", YamlNode.Scalar(""));
        made.Add("m_Shader", YamlNode.Reference(null));
        made.Add("m_Parent", YamlNode.Reference(null));
        made.Add("m_ValidKeywords", YamlNode.Sequence());
        made.Add("m_InvalidKeywords", YamlNode.Sequence());
        made.Add("m_LightmapFlags", YamlNode.Scalar(4));
        made.Add("m_EnableInstancingVariants", YamlNode.Scalar(0));
        made.Add("m_DoubleSidedGI", YamlNode.Scalar(0));
        made.Add("m_CustomRenderQueue", YamlNode.Scalar(-1));
        made.Add("stringTagMap", YamlNode.Map());
        made.Add("disabledShaderPasses", YamlNode.Sequence());
        var properties = YamlNode.Map();
        properties.Add("serializedVersion", YamlNode.Scalar(3));
        foreach (var list in new[] { Textures, Ints, Floats, Colors })
            properties.Add(list, YamlNode.Sequence());
        made.Add("m_SavedProperties", properties);
        return made;
    }

    /// <summary>Has references lead to objects, as a copy in another file can't follow them.</summary>
    private void FindReferences()
    {
        _ = shader;
        _ = parent;
        foreach (var name in GetTexturePropertyNames())
            GetTexture(name);
    }

    /// <summary>For when the properties were changed without this class.</summary>
    internal void ForgetProperties() => saved = null;

    private Dictionary<(string List, string Name), YamlNode> Saved
    {
        get
        {
            if (saved is not null)
                return saved;
            saved = [];
            foreach (var list in new[] { Textures, Ints, Floats, Colors })
                foreach (var item in Node.MapAt("m_SavedProperties").SequenceAt(list).Items)
                    if (item.Kind == YamlKind.Map)
                        foreach (var (name, value) in item.Entries)
                            saved.TryAdd((list, name), value);
            return saved;
        }
    }

    private void Save(string list, string name, YamlNode value)
    {
        var items = Node.MapAt("m_SavedProperties").SequenceAt(list).Items;
        var entry = YamlNode.Map();
        entry.Add(name, value);
        if (Saved.ContainsKey((list, name)))
            items[items.FindIndex(i => i.Entries[0].Key == name)] = entry;
        else
            items.Add(entry);
        Saved[(list, name)] = value;
        MarkDirty();
    }

    private ShaderProperty? Declared(string name) => KnownShader is { } s ? s.Property(name) : null;

    private Shader? KnownShader => GetReference<Shader>("m_Shader");

    /// <summary>Never null, as in Unity: one that isn't here is stood in for.</summary>
    public Shader shader
    {
        get => KnownShader ?? Shader.StandInFor(Node.Find("m_Shader"));
        set
        {
            if (value?.StandsFor is { } reference)
                SetField("m_Shader", reference.Clone());
            else
                SetReference("m_Shader", value);
        }
    }

    public int passCount => shader.Source.SubShaders.FirstOrDefault()?.Length ?? 0;

    public Material? parent
    {
        get => GetReference<Material>("m_Parent");
        set => SetReference("m_Parent", value);
    }
    public bool isVariant => parent != null;

    public Color color
    {
        get => GetColor("_Color");
        set => SetColor("_Color", value);
    }

    public Texture? mainTexture
    {
        get => GetTexture("_MainTex");
        set => SetTexture("_MainTex", value);
    }

    public int renderQueue
    {
        get => Node.Int("m_CustomRenderQueue", -1) is var own and >= 0 ? own : KnownShader?.renderQueue ?? 2000;
        set => SetField("m_CustomRenderQueue", YamlNode.Scalar(value));
    }
    internal int rawRenderQueue => Node.Int("m_CustomRenderQueue", -1);

    public bool enableInstancing
    {
        get => Node.Bool("m_EnableInstancingVariants");
        set => SetField("m_EnableInstancingVariants", YamlNode.Scalar(value));
    }

    public bool doubleSidedGI
    {
        get => Node.Bool("m_DoubleSidedGI");
        set => SetField("m_DoubleSidedGI", YamlNode.Scalar(value));
    }

    public MaterialGlobalIlluminationFlags globalIlluminationFlags
    {
        get => (MaterialGlobalIlluminationFlags)Node.Int("m_LightmapFlags", 4);
        set => SetField("m_LightmapFlags", YamlNode.Scalar((int)value));
    }

    /// <summary>The texture whose scale and offset <paramref name="name"/> stands for, as in <c>_MainTex_ST</c>.</summary>
    private string? PlacedBy(string name) =>
        name.EndsWith("_ST", StringComparison.Ordinal) && name[..^3] is var texture
        && (HasTexture(texture) || Saved.ContainsKey((Textures, texture))) ? texture : null;

    public bool HasProperty(string name) => PlacedBy(name) is not null || IsOwnProperty(name);
    private bool IsOwnProperty(string name) =>
        KnownShader != null ? Declared(name) is not null : new[] { Floats, Ints, Colors, Textures }.Any(l => Saved.ContainsKey((l, name)));
    public bool HasProperty(int id) => HasProperty(Shader.PropertyName(id));
    public bool HasFloat(string name) => Declared(name)?.Type is ShaderPropertyType.Float or ShaderPropertyType.Range;
    public bool HasInt(string name) => HasFloat(name);
    public bool HasInteger(string name) => Declared(name)?.Type == ShaderPropertyType.Int;
    public bool HasColor(string name) =>
        Declared(name)?.Type is ShaderPropertyType.Color or ShaderPropertyType.Vector || PlacedBy(name) is not null;
    public bool HasVector(string name) => HasColor(name);
    public bool HasTexture(string name) => Declared(name)?.Type == ShaderPropertyType.Texture;

    public float GetFloat(string name) =>
        Saved.TryGetValue((Floats, name), out var value) ? value.AsFloat() : Declared(name)?.Default.x ?? 0;
    public void SetFloat(string name, float value) => Save(Floats, name, YamlNode.Scalar(value));
    public int GetInt(string name) => (int)GetFloat(name);
    public void SetInt(string name, int value) => SetFloat(name, value);
    public int GetInteger(string name) =>
        Saved.TryGetValue((Ints, name), out var value) ? (int)value.AsLong() : (int)(Declared(name)?.Default.x ?? 0);
    public void SetInteger(string name, int value) => Save(Ints, name, YamlNode.Scalar(value));
    public Color GetColor(string name) =>
        PlacedBy(name) is { } texture ? Placement(texture)
        : Saved.TryGetValue((Colors, name), out var value) ? YamlValues.Color(value) : Declared(name)?.Default ?? default;
    public void SetColor(string name, Color value)
    {
        if (PlacedBy(name) is { } texture)
            SaveTexture(texture, TextureReference(texture), new(value.r, value.g), new(value.b, value.a));
        else
            Save(Colors, name, YamlValues.Of(value));
    }

    private Vector4 Placement(string texture)
    {
        var (scale, offset) = (GetTextureScale(texture), GetTextureOffset(texture));
        return new(scale.x, scale.y, offset.x, offset.y);
    }
    public Vector4 GetVector(string name) => GetColor(name);
    public void SetVector(string name, Vector4 value) => SetColor(name, value);

    public float GetFloat(int id) => GetFloat(Shader.PropertyName(id));
    public void SetFloat(int id, float value) => SetFloat(Shader.PropertyName(id), value);
    public Color GetColor(int id) => GetColor(Shader.PropertyName(id));
    public void SetColor(int id, Color value) => SetColor(Shader.PropertyName(id), value);
    public Vector4 GetVector(int id) => GetVector(Shader.PropertyName(id));
    public void SetVector(int id, Vector4 value) => SetVector(Shader.PropertyName(id), value);
    public int GetInt(int id) => GetInt(Shader.PropertyName(id));
    public void SetInt(int id, int value) => SetInt(Shader.PropertyName(id), value);
    public int GetInteger(int id) => GetInteger(Shader.PropertyName(id));
    public void SetInteger(int id, int value) => SetInteger(Shader.PropertyName(id), value);
    public Matrix4x4 GetMatrix(string name) => matrices?.GetValueOrDefault(name) ?? default;
    public void SetMatrix(string name, Matrix4x4 value) => (matrices ??= [])[name] = value;
    public Matrix4x4 GetMatrix(int id) => GetMatrix(Shader.PropertyName(id));
    public void SetMatrix(int id, Matrix4x4 value) => SetMatrix(Shader.PropertyName(id), value);
    public Texture? GetTexture(int id) => GetTexture(Shader.PropertyName(id));
    public void SetTexture(int id, Texture? value) => SetTexture(Shader.PropertyName(id), value);

    public Texture? GetTexture(string name) => Resolve<Texture>(Saved.GetValueOrDefault((Textures, name))?.Find("m_Texture"));

    public void SetTexture(string name, Texture? value) =>
        SaveTexture(name, YamlNode.Reference(value), GetTextureScale(name), GetTextureOffset(name));

    public Vector2 GetTextureScale(string name) =>
        Saved.TryGetValue((Textures, name), out var value) ? YamlValues.Vector2(value.Find("m_Scale")) : Vector2.one;
    public Vector2 GetTextureOffset(string name) =>
        YamlValues.Vector2(Saved.GetValueOrDefault((Textures, name))?.Find("m_Offset"));
    public void SetTextureScale(string name, Vector2 value) =>
        SaveTexture(name, TextureReference(name), value, GetTextureOffset(name));
    public void SetTextureOffset(string name, Vector2 value) =>
        SaveTexture(name, TextureReference(name), GetTextureScale(name), value);

    private YamlNode TextureReference(string name) =>
        Saved.GetValueOrDefault((Textures, name))?.Find("m_Texture") ?? YamlNode.Reference(null);

    private void SaveTexture(string name, YamlNode texture, Vector2 scale, Vector2 offset)
    {
        var value = YamlNode.Map();
        value.Add("m_Texture", texture);
        value.Add("m_Scale", YamlValues.Of(scale));
        value.Add("m_Offset", YamlValues.Of(offset));
        Save(Textures, name, value);
    }

    public string[] GetTexturePropertyNames() =>
        Saved.Keys.Where(k => k.List == Textures).Select(k => k.Name)
            .Union(KnownShader is { } s ? s.Source.Properties.Where(p => p.Type == ShaderPropertyType.Texture).Select(p => p.Name) : [])
            .ToArray();
    public void GetTexturePropertyNames(List<string> results)
    {
        results.Clear();
        results.AddRange(GetTexturePropertyNames());
    }
    public int[] GetTexturePropertyNameIDs() => Array.ConvertAll(GetTexturePropertyNames(), Shader.PropertyToID);
    public void GetTexturePropertyNameIDs(List<int> results)
    {
        results.Clear();
        results.AddRange(GetTexturePropertyNameIDs());
    }

    private static IEnumerable<string> Words(YamlNode? list) => list switch
    {
        { Kind: YamlKind.Sequence } => list.Items.Select(i => i.Text),
        { Kind: YamlKind.Scalar } => list.Text.Split(KeywordSeparators, StringSplitOptions.RemoveEmptyEntries),
        _ => [],
    };

    /// <summary>Unity splits keywords by whether the shader has them; older files have one line of them.</summary>
    public string[] shaderKeywords
    {
        get => Words(Node.Find("m_ValidKeywords")).Concat(Words(Node.Find("m_InvalidKeywords")))
            .Concat(Words(Node.Find("m_ShaderKeywords"))).Distinct().ToArray();
        set
        {
            Node.Remove("m_ShaderKeywords");
            var keywords = YamlNode.Sequence();
            foreach (var keyword in value.Distinct().Order(StringComparer.Ordinal))
                keywords.Items.Add(YamlNode.Scalar(keyword));
            Node.Set("m_ValidKeywords", keywords);
            SetField("m_InvalidKeywords", YamlNode.Sequence());
        }
    }

    public LocalKeyword[] enabledKeywords => shaderKeywords.Select(k => new LocalKeyword(shader, k)).ToArray();
    public bool IsKeywordEnabled(string keyword) => shaderKeywords.Contains(keyword);

    public void EnableKeyword(string keyword)
    {
        var now = shaderKeywords;
        if (!now.Contains(keyword))
            shaderKeywords = [.. now, keyword];
    }

    public void DisableKeyword(string keyword)
    {
        var now = shaderKeywords;
        if (now.Contains(keyword))
            shaderKeywords = now.Where(k => k != keyword).ToArray();
    }

    public string GetTag(string tag, bool searchFallbacks) => GetTag(tag, searchFallbacks, "");

    public string GetTag(string tag, bool searchFallbacks, string defaultValue) =>
        Node.Find("stringTagMap")?.Find(tag)?.Text
        ?? (KnownShader is { } s ? s.Source.Tags.GetValueOrDefault(tag) : null)
        ?? defaultValue;

    public void SetOverrideTag(string tag, string value)
    {
        var tags = Node.MapAt("stringTagMap");
        if (string.IsNullOrEmpty(value))
            tags.Remove(tag);
        else
            tags.Set(tag, YamlNode.Scalar(value));
        MarkDirty();
    }

    public void SetShaderPassEnabled(string pass, bool enabled)
    {
        var disabled = Node.SequenceAt("disabledShaderPasses").Items;
        disabled.RemoveAll(p => p.Text == pass);
        if (!enabled)
            disabled.Add(YamlNode.Scalar(pass));
        MarkDirty();
    }

    public bool GetShaderPassEnabled(string pass) =>
        !Node.SequenceAt("disabledShaderPasses").Items.Exists(p => p.Text == pass);

    public void CopyPropertiesFromMaterial(Material source)
    {
        source.FindReferences();
        foreach (var field in new[] { "m_SavedProperties", "m_ValidKeywords", "m_InvalidKeywords", "m_ShaderKeywords", "m_CustomRenderQueue" })
            if (source.Node.Find(field) is { } value)
                Node.Set(field, value.Clone());
        saved = null;
        MarkDirty();
    }
}
