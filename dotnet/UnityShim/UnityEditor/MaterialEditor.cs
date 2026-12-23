using UnityEngine;
using UnityEngine.Rendering;
using Object = UnityEngine.Object;

namespace UnityEditor;

/// <summary>One property of some materials, read and written like the inspector does.</summary>
public sealed class MaterialProperty
{
    [Flags]
    public enum PropFlags
    {
        None = 0, HideInInspector = 1, PerRendererData = 2, NoScaleOffset = 4, Normal = 8, HDR = 16, Gamma = 32,
        NonModifiableTextureData = 64,
    }

    public enum PropType { Color, Vector, Float, Range, Texture, Int }

    private readonly ShaderProperty declared;
    private readonly Material first;

    internal MaterialProperty(Material[] targets, ShaderProperty declared) =>
        (this.targets, first, this.declared) = (targets, targets[0], declared);

    public Object[] targets { get; }
    public string name => declared.Name;
    public string displayName => declared.DisplayName;
    public PropType type => (PropType)declared.Type;
    public ShaderPropertyType propertyType => declared.Type;
    public PropFlags flags => (PropFlags)(int)declared.Flags;
    public ShaderPropertyFlags propertyFlags => declared.Flags;
    public Vector2 rangeLimits => declared.Range;
    public TextureDimension textureDimension => declared.Dimension;
    public bool hasMixedValue => false;
    internal string[] DrawerAttributes => declared.DrawerAttributes;

    private void Each(Action<Material> set)
    {
        foreach (var target in targets.Cast<Material>())
            set(target);
    }

    public float floatValue
    {
        get => first.GetFloat(name);
        set => Each(m => m.SetFloat(name, value));
    }
    public int intValue
    {
        get => first.GetInteger(name);
        set => Each(m => m.SetInteger(name, value));
    }
    public Color colorValue
    {
        get => first.GetColor(name);
        set => Each(m => m.SetColor(name, value));
    }
    public Vector4 vectorValue
    {
        get => first.GetVector(name);
        set => Each(m => m.SetVector(name, value));
    }
    public Texture? textureValue
    {
        get => first.GetTexture(name);
        set => Each(m => m.SetTexture(name, value));
    }

    public Vector4 textureScaleAndOffset
    {
        get
        {
            var (scale, offset) = (first.GetTextureScale(name), first.GetTextureOffset(name));
            return new(scale.x, scale.y, offset.x, offset.y);
        }
        set => Each(m =>
        {
            m.SetTextureScale(name, new(value.x, value.y));
            m.SetTextureOffset(name, new(value.z, value.w));
        });
    }
}

public class Editor : ScriptableObject
{
    public Object target { get; internal set; } = null!;
    public Object[] targets => [target];
    private SerializedObject? targetProperties;
    public SerializedObject serializedObject => targetProperties ??= new(target);
    public virtual void OnInspectorGUI() { }
    public void Repaint() { }

    public static Editor CreateEditor(Object target) => CreateEditor(target, CustomEditors.For(target.GetType()));
    public static Editor CreateEditor(Object target, Type editorType)
    {
        var editor = (Editor)CreateInstance(editorType);
        editor.target = target;
        return editor;
    }
}

public class MaterialEditor : Editor
{
    public static MaterialProperty[] GetMaterialProperties(Object[] materials)
    {
        var targets = materials.Cast<Material>().ToArray();
        return targets[0].shader is { } shader
            ? shader.Source.Properties.Select(p => new MaterialProperty(targets, p)).ToArray()
            : [];
    }

    public static MaterialProperty? GetMaterialProperty(Object[] materials, string name) =>
        GetMaterialProperties(materials).FirstOrDefault(p => p.name == name);

    /// <summary>Has each property's drawer set the keywords that go with its value.</summary>
    public static void ApplyMaterialPropertyDrawers(Material material) => ApplyMaterialPropertyDrawers([material]);

    public static void ApplyMaterialPropertyDrawers(Object[] targets)
    {
        if (EditorMaterialUtility.AreDrawersOff)
            return;
        foreach (var property in GetMaterialProperties(targets))
            foreach (var drawer in property.DrawerAttributes.Select(MaterialPropertyDrawer.Create))
                drawer?.Apply(property);
    }
}

public abstract class ShaderGUI
{
    public virtual void OnGUI(MaterialEditor materialEditor, MaterialProperty[] properties) { }
    public virtual void OnClosed(Material material) { }
    public virtual void AssignNewShaderToMaterial(Material material, Shader oldShader, Shader newShader) =>
        material.shader = newShader;
    public virtual void ValidateMaterial(Material material) { }

    protected static MaterialProperty? FindProperty(string name, MaterialProperty[] properties) =>
        FindProperty(name, properties, true);
    protected static MaterialProperty? FindProperty(string name, MaterialProperty[] properties, bool propertyIsMandatory)
    {
        var found = Array.Find(properties, p => p.name == name);
        return found is null && propertyIsMandatory ? throw new ArgumentException($"no material property {name}") : found;
    }
}

public abstract class MaterialPropertyDrawer
{
    private static readonly Dictionary<string, MaterialPropertyDrawer?> Known = new(StringComparer.Ordinal);

    public virtual void Apply(MaterialProperty prop) { }
    public virtual void OnGUI(Rect position, MaterialProperty prop, string label, MaterialEditor editor) { }
    public virtual void OnGUI(Rect position, MaterialProperty prop, GUIContent label, MaterialEditor editor) { }
    public virtual float GetPropertyHeight(MaterialProperty prop, string label, MaterialEditor editor) => 0;

    /// <summary>Makes the drawer a shader names, such as <c>Toggle(_KEYWORD)</c>.</summary>
    internal static MaterialPropertyDrawer? Create(string attribute)
    {
        if (!Known.TryGetValue(attribute, out var drawer))
            Known[attribute] = drawer = Construct(attribute);
        return drawer;
    }

    private static MaterialPropertyDrawer? Construct(string attribute)
    {
        var open = attribute.IndexOf('(', StringComparison.Ordinal);
        var name = open < 0 ? attribute : attribute[..open];
        var parts = open < 0 ? [] : attribute[(open + 1)..attribute.LastIndexOf(')')].Split(',', StringSplitOptions.TrimEntries);
        var type = TypeCache.GetTypesDerivedFrom<MaterialPropertyDrawer>()
            .FirstOrDefault(t => !t.IsAbstract && (t.Name == name || t.Name == name + "Drawer" || t.Name == name + "Decorator"));
        foreach (var constructor in type?.GetConstructors() ?? [])
            if (Arguments(constructor.GetParameters(), parts) is { } arguments)
                return (MaterialPropertyDrawer)constructor.Invoke(arguments);
        return null;
    }

    private static object[]? Arguments(System.Reflection.ParameterInfo[] parameters, string[] parts)
    {
        if (parameters is [{ ParameterType.IsArray: true } rest] && rest.ParameterType == typeof(string[]))
            return [parts];
        if (parameters.Length != parts.Length)
            return null;
        var arguments = new object[parts.Length];
        for (var i = 0; i < parts.Length; i++)
            if (parameters[i].ParameterType == typeof(string))
                arguments[i] = parts[i];
            else if (parameters[i].ParameterType == typeof(float)
                && float.TryParse(parts[i], System.Globalization.CultureInfo.InvariantCulture, out var number))
                arguments[i] = number;
            else
                return null;
        return arguments;
    }
}

/// <summary>Unity's <c>[Toggle]</c>: a keyword that is on when the value is.</summary>
internal class ToggleDrawer(string? keyword) : MaterialPropertyDrawer
{
    public ToggleDrawer() : this(null) { }

    private protected virtual bool IsOn(float value) => Math.Abs(value) > 0.001f;

    public override void Apply(MaterialProperty prop)
    {
        if (prop.propertyType is not (ShaderPropertyType.Float or ShaderPropertyType.Range))
            return;
        foreach (var material in prop.targets.Cast<Material>())
        {
            var name = string.IsNullOrEmpty(keyword) ? prop.name.ToUpperInvariant() + "_ON" : keyword;
            if (IsOn(material.GetFloat(prop.name)))
                material.EnableKeyword(name);
            else
                material.DisableKeyword(name);
        }
    }
}

internal sealed class ToggleOffDrawer(string? keyword) : ToggleDrawer(keyword)
{
    public ToggleOffDrawer() : this(null) { }
    private protected override bool IsOn(float value) => !base.IsOn(value);
}

/// <summary>Unity's <c>[KeywordEnum]</c>: one keyword for each choice.</summary>
internal sealed class KeywordEnumDrawer(params string[] choices) : MaterialPropertyDrawer
{
    public override void Apply(MaterialProperty prop)
    {
        foreach (var material in prop.targets.Cast<Material>())
            for (var i = 0; i < choices.Length; i++)
            {
                var keyword = $"{prop.name}_{choices[i]}".Replace(' ', '_').ToUpperInvariant();
                if (i == (int)material.GetFloat(prop.name))
                    material.EnableKeyword(keyword);
                else
                    material.DisableKeyword(keyword);
            }
    }
}
