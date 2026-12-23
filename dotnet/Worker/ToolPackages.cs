using System.Reflection.Metadata;
using System.Reflection.PortableExecutable;
using System.Text.Json;
using UnityShim.Assets;
using UnityShim.Yaml;

namespace UnboundTools;

/// <summary>Scripts that are compiled together, as an <c>.asmdef</c> says.</summary>
internal sealed record ToolAssembly(string Name, List<string> Sources)
{
    public string[] References { get; init; } = [];
    public string[] Defines { get; init; } = [];
    public bool AllowsUnsafe { get; init; }
    /// <summary>Part of an SDK or library, so compiled only when a tool needs it.</summary>
    public bool IsLibrary { get; init; }
}

internal sealed record Library(string Name, string Path);

/// <summary>The tools the user has, found the way Unity finds scripts.</summary>
internal sealed class ToolPackages
{
    private const string EditorPlatform = "Editor";

    /// <summary>Not UNITY_EDITOR_WIN: tools patch the editor's machine code under it.</summary>
    private static readonly string[] UnityDefines =
    [
        "UNITY_EDITOR", "UNITY_EDITOR_64", "UNITY_STANDALONE", "UNITY_STANDALONE_WIN", "UNITY_64",
        "UNITY_2022", "UNITY_2022_3", "UNITY_2022_3_22", "UNITY_5_3_OR_NEWER", "UNITY_5_4_OR_NEWER", "UNITY_5_5_OR_NEWER",
        "UNITY_5_6_OR_NEWER", "NET_STANDARD_2_1", "NET_STANDARD", "NETSTANDARD2_1", "CSHARP_7_3_OR_NEWER", "ENABLE_MONO",
        "VRC_SDK_VRCSDK3", "DEBUG", "TRACE",
        .. from version in new[] { (2017, 4), (2018, 4), (2019, 4), (2020, 3), (2021, 3), (2022, 3) }
           from minor in Enumerable.Range(1, version.Item2)
           select $"UNITY_{version.Item1}_{minor}_OR_NEWER",
    ];

    /// <summary>The program that runs the tools does the work of these itself, before it starts them.</summary>
    private static readonly string[] AlreadyApplied = ["nadena.dev.modular-avatar", "com.vrcfury.vrcfury"];

    private readonly Dictionary<string, string> versions = new(StringComparer.Ordinal);

    public Dictionary<string, ToolAssembly> Assemblies { get; } = new(StringComparer.Ordinal);
    public Dictionary<string, Library> Libraries { get; } = new(StringComparer.OrdinalIgnoreCase);

    public bool HasVrcSdk => Libraries.ContainsKey("VRCSDKBase");

    public static ToolPackages Open(IEnumerable<string> folders)
    {
        var packages = new ToolPackages();
        var mounted = new List<string>();
        foreach (var folder in folders)
            packages.Mount(folder, mounted);
        foreach (var at in mounted)
            packages.FindLibraries(at);
        foreach (var at in mounted)
            packages.FindAssemblies(at);
        return packages;
    }

    /// <summary>A folder may be a package, a folder of them, a Unity project, or just files.</summary>
    private void Mount(string folder, List<string> mounted)
    {
        if (IsPackage(folder))
        {
            MountPackage(folder, mounted);
            return;
        }
        var ofProject = Path.Combine(folder, "Packages");
        var isProject = Directory.Exists(ofProject);
        var packages = Directory.EnumerateDirectories(isProject ? ofProject : folder).Where(IsPackage).ToList();
        foreach (var package in packages)
            MountPackage(package, mounted);
        if (!isProject)
        {
            if (packages.Count == 0)
                MountAt($"Assets/{Path.GetFileName(folder.TrimEnd('/', '\\'))}", folder, mounted);
            return;
        }
        var assets = Path.Combine(folder, "Assets");
        if (Directory.Exists(assets))
            MountAt("Assets", assets, mounted);
    }

    private static bool IsPackage(string folder) => File.Exists(Path.Combine(folder, "package.json"));

    private void MountPackage(string folder, List<string> mounted)
    {
        using var manifest = JsonDocument.Parse(File.ReadAllBytes(Path.Combine(folder, "package.json")));
        var name = Text(manifest.RootElement, "name") ?? Path.GetFileName(folder);
        if (AlreadyApplied.Contains(name))
            return;
        versions[name] = Text(manifest.RootElement, "version") ?? "0.0.0";
        MountAt($"Packages/{name}", folder, mounted);
    }

    private static void MountAt(string at, string folder, List<string> mounted)
    {
        AssetStore.MountPackage(at, folder);
        mounted.Add(at);
    }

    private static string? Text(JsonElement json, string name) =>
        json.TryGetProperty(name, out var value) && value.ValueKind == JsonValueKind.String ? value.GetString() : null;

    private static string[] Texts(JsonElement json, string name) =>
        json.TryGetProperty(name, out var list) && list.ValueKind == JsonValueKind.Array
            ? list.EnumerateArray().Select(t => t.GetString() ?? "").ToArray()
            : [];

    private static bool Flag(JsonElement json, string name) =>
        json.TryGetProperty(name, out var value) && value.ValueKind == JsonValueKind.True;

    private static IEnumerable<string> FilesOf(string at, string extension) =>
        VirtualFiles.FilesIn(at, recurse: true).Where(f => f.EndsWith(extension, StringComparison.OrdinalIgnoreCase));

    private void FindLibraries(string at)
    {
        foreach (var path in FilesOf(at, ".dll"))
        {
            using var image = new PEReader(new MemoryStream(VirtualFiles.Read(path)));
            if (!image.HasMetadata || !IsForEditor(path))
                continue;
            var reader = image.GetMetadataReader();
            if (!reader.IsAssembly)
                continue;
            var name = reader.GetString(reader.GetAssemblyDefinition().Name);
            Libraries.TryAdd(name, new(name, path));
        }
    }

    /// <summary>Packages bring some libraries twice, for the editor and for the game.</summary>
    private static bool IsForEditor(string library)
    {
        var meta = $"{library}.meta";
        if (!VirtualFiles.Exists(meta))
            return true;
        var platforms = YamlReader.ReadMap(VirtualFiles.ReadText(meta)).FindPath("PluginImporter.platformData");
        if (platforms is not { Kind: YamlKind.Sequence })
            return true;
        var settings = platforms.Items.Select(p => p.FindPath("second.settings")).OfType<YamlNode>();
        return !settings.Any(s => s.Int("Exclude Editor") != 0);
    }

    private void FindAssemblies(string at)
    {
        var isLibrary = at.StartsWith("Packages/com.vrchat.", StringComparison.Ordinal)
            || at.StartsWith("Packages/com.unity.", StringComparison.Ordinal);
        var definitions = new Dictionary<string, ToolAssembly?>(StringComparer.OrdinalIgnoreCase);
        foreach (var path in FilesOf(at, ".asmdef"))
            definitions[Parent(path)] = ReadDefinition(path, isLibrary);
        foreach (var path in FilesOf(at, ".cs"))
            Owner(path, at, definitions)?.Sources.Add(path);
        foreach (var assembly in definitions.Values)
            if (assembly is { Sources.Count: > 0 })
                Assemblies.TryAdd(assembly.Name, assembly);
    }

    private static string Parent(string path)
    {
        var slash = path.LastIndexOf('/');
        return slash < 0 ? "" : path[..slash];
    }

    /// <summary>The assembly of the nearest folder above; loose scripts of a project share two.</summary>
    private static ToolAssembly? Owner(string source, string at, Dictionary<string, ToolAssembly?> definitions)
    {
        for (var folder = Parent(source); folder.Length >= at.Length; folder = Parent(folder))
            if (definitions.TryGetValue(folder, out var found))
                return found;
        if (!at.StartsWith("Assets", StringComparison.Ordinal))
            return null;
        var isEditor = $"/{source}".Contains("/Editor/", StringComparison.OrdinalIgnoreCase);
        var name = (isEditor ? "Assembly-CSharp-Editor" : "Assembly-CSharp") + at["Assets".Length..].Replace('/', '-');
        if (definitions.GetValueOrDefault(name) is not { } loose)
            definitions[name] = loose = new(name, []) { Defines = UnityDefines };
        return loose;
    }

    private ToolAssembly? ReadDefinition(string path, bool isLibrary)
    {
        using var json = JsonDocument.Parse(
            VirtualFiles.ReadText(path),
            new() { AllowTrailingCommas = true, CommentHandling = JsonCommentHandling.Skip }
        );
        var root = json.RootElement;
        var included = Texts(root, "includePlatforms");
        var isForEditor = included.Length == 0
            ? !Texts(root, "excludePlatforms").Contains(EditorPlatform)
            : included.Contains(EditorPlatform);
        string[] defines = [.. UnityDefines, .. VersionDefines(root)];
        var isWanted = Texts(root, "defineConstraints")
            .All(c => c.StartsWith('!') ? !defines.Contains(c[1..].Trim()) : defines.Contains(c));
        if (!isForEditor || !isWanted || Text(root, "name") is not { } name)
            return null;
        return new(name, [])
        {
            References = Texts(root, "references").Select(AssemblyName).Where(n => n.Length > 0).ToArray(),
            Defines = defines,
            AllowsUnsafe = Flag(root, "allowUnsafeCode"),
            IsLibrary = isLibrary,
        };
    }

    /// <summary>References are names, or GUIDs of <c>.asmdef</c> files.</summary>
    private static string AssemblyName(string reference)
    {
        const string Guid = "GUID:";
        if (!reference.StartsWith(Guid, StringComparison.OrdinalIgnoreCase))
            return reference;
        if (AssetStore.PathOf(reference[Guid.Length..]) is not { } path || !VirtualFiles.Exists(path))
            return "";
        using var json = JsonDocument.Parse(VirtualFiles.ReadText(path));
        return Text(json.RootElement, "name") ?? "";
    }

    private IEnumerable<string> VersionDefines(JsonElement root)
    {
        if (!root.TryGetProperty("versionDefines", out var list))
            yield break;
        foreach (var entry in list.EnumerateArray())
            if (Text(entry, "name") is { } package && Text(entry, "define") is { Length: > 0 } define
                && versions.TryGetValue(package, out var version)
                && VersionRange.Contains(Text(entry, "expression") ?? "", version))
                yield return define;
    }
}
