using System.Runtime.CompilerServices;
using UnityEditor;
using UnityEditor.AssetImporters;
using UnityEngine;
using UnityShim.Yaml;
using Object = UnityEngine.Object;

namespace UnityShim.Assets;

/// <summary>Assets Unity makes from files of other formats.</summary>
public static class ImportedAssets
{
    private static readonly HashSet<string> NativeExtensions = new(StringComparer.OrdinalIgnoreCase)
    {
        ".prefab", ".asset", ".mat", ".anim", ".controller", ".overrideController", ".mask",
        ".playable", ".unity", ".preset", ".physicMaterial",
    };

    private static readonly Dictionary<string, (long Id, Type Type)> Kinds = new(StringComparer.OrdinalIgnoreCase)
    {
        [".shader"] = (4800000, typeof(Shader)),
        [".cs"] = (11500000, typeof(MonoScript)),
        [".png"] = (2800000, typeof(Texture2D)),
        [".jpg"] = (2800000, typeof(Texture2D)),
        [".jpeg"] = (2800000, typeof(Texture2D)),
        [".tga"] = (2800000, typeof(Texture2D)),
        [".psd"] = (2800000, typeof(Texture2D)),
        [".psb"] = (2800000, typeof(Texture2D)),
        [".tif"] = (2800000, typeof(Texture2D)),
        [".tiff"] = (2800000, typeof(Texture2D)),
        [".bmp"] = (2800000, typeof(Texture2D)),
        [".gif"] = (2800000, typeof(Texture2D)),
        [".exr"] = (2800000, typeof(Texture2D)),
        [".hdr"] = (2800000, typeof(Texture2D)),
        [".dds"] = (2800000, typeof(Texture2D)),
        [".txt"] = (4900000, typeof(TextAsset)),
        [".json"] = (4900000, typeof(TextAsset)),
        [".xml"] = (4900000, typeof(TextAsset)),
        [".csv"] = (4900000, typeof(TextAsset)),
        [".md"] = (4900000, typeof(TextAsset)),
        [".bytes"] = (4900000, typeof(TextAsset)),
        [".wav"] = (8300000, typeof(AudioClip)),
        [".mp3"] = (8300000, typeof(AudioClip)),
        [".ogg"] = (8300000, typeof(AudioClip)),
        [".po"] = (11400000, typeof(LocalizationAsset)),
        [".fbx"] = (919132149155446097, typeof(GameObject)),
    };

    /// <summary>What image files hold when they are imported as a cube.</summary>
    public const long CubemapId = 8900000;

    private static readonly Dictionary<string, Type> Importers = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>Has files of a tool's own formats read by its importer.</summary>
    public static void RegisterImporter(Type importer)
    {
        foreach (var attribute in importer.GetCustomAttributes(typeof(ScriptedImporterAttribute), inherit: false).Cast<ScriptedImporterAttribute>())
            foreach (var extension in attribute.fileExtensions)
                Importers.TryAdd("." + extension.TrimStart('.'), importer);
    }

    public static bool HasImporter(string path) => Importers.ContainsKey(System.IO.Path.GetExtension(path));

    public static Object? RunImporter(AssetFile file, long id)
    {
        var importer = (ScriptedImporter)Activator.CreateInstance(Importers[System.IO.Path.GetExtension(file.Path)])!;
        importer.assetPath = file.Path;
        var context = new AssetImportContext(file.Path);
        importer.OnImportAsset(context);
        if (context.mainObject is { } made)
            made.Bind(ObjectTypes.IdOf(made.GetType()), made.Node, file, id);
        return context.mainObject;
    }

    public static bool IsNative(string path) => NativeExtensions.Contains(System.IO.Path.GetExtension(path));

    /// <summary>Shaders and their includes, whose copies must all be of one version.</summary>
    public static bool BelongsToTool(string path) =>
        !IsNative(path) && (TypeOf(path) == typeof(Shader) || TypeOf(path) == typeof(DefaultAsset) || TypeOf(path) == typeof(TextAsset));

    public static long MainId(string path) => Kind(path).Id;
    public static Type TypeOf(string path) => Kind(path).Type;

    private static (long Id, Type Type) Kind(string path) =>
        Kinds.TryGetValue(System.IO.Path.GetExtension(path), out var kind) ? kind : (102900000, typeof(DefaultAsset));

    public static Object? Load(AssetFile file, long id, Type expected)
    {
        if (expected.IsAbstract || typeof(IScript).IsAssignableFrom(expected))
            expected = typeof(Object);
        if (expected == typeof(LocalizationAsset))
        {
            var texts = LocalizationAsset.Parse(VirtualFiles.ReadText(file.Path));
            texts.Bind(0, texts.Node, file, id);
            return texts;
        }
        var node = YamlNode.Map();
        node.Add("m_Name", YamlNode.Scalar(System.IO.Path.GetFileNameWithoutExtension(file.Path)));
        var made = (Object)RuntimeHelpers.GetUninitializedObject(expected);
        made.Bind(ObjectTypes.IdOf(expected), node, file, id);
        switch (made)
        {
            case Shader shader:
                shader.Read(VirtualFiles.ReadText(file.Path));
                break;
            case Texture texture:
                texture.Describe(AssetStore.TextureInfo(file.Guid));
                break;
        }
        return made;
    }
}
