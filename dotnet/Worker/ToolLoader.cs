using System.Collections.Immutable;
using System.Reflection;
using System.Runtime.Loader;
using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;
using Microsoft.CodeAnalysis;
using UnityEditor.AssetImporters;
using UnityShim.Assets;
using Object = UnityEngine.Object;

namespace UnboundTools;

/// <summary>Compiles and loads the user's tools, against the shim in place of Unity.</summary>
internal sealed partial class ToolLoader(ToolPackages packages, string cache, Action<string> note)
{
    /// <summary>VRCSDK3A.dll, by which prefabs refer to VRChat's avatar components.</summary>
    private const string AvatarSdkGuid = "67cc4cb7839cd3741b63733d5adf0442";
    private const long MainScriptId = 11500000;
    /// <summary>Unity projects with VRChat's SDK have it as a package of Unity's.</summary>
    private const string NewtonsoftJson = "Newtonsoft.Json";

    private sealed record Built(byte[] Image, string Key);

    private static readonly string[] RuntimeFiles =
        ((string?)AppContext.GetData("TRUSTED_PLATFORM_ASSEMBLIES") ?? "")
            .Split(Path.PathSeparator, StringSplitOptions.RemoveEmptyEntries)
            .Where(p => Path.GetFileName(p) is var name && (name.StartsWith("System.", StringComparison.Ordinal)
                || name is "mscorlib.dll" or "netstandard.dll" or "Microsoft.CSharp.dll" or "Microsoft.Win32.Primitives.dll" or "Microsoft.Win32.Registry.dll"))
            .ToArray();
    private static readonly HashSet<string> RuntimeNames =
        RuntimeFiles.Select(p => Path.GetFileNameWithoutExtension(p)).ToHashSet(StringComparer.OrdinalIgnoreCase);

    private readonly Dictionary<string, Built?> built = new(StringComparer.Ordinal);
    private readonly Dictionary<string, Assembly> assemblies = new(StringComparer.OrdinalIgnoreCase);
    private readonly List<Assembly> tools = [];
    private readonly Lazy<ImmutableArray<MetadataReference>> baseReferences = new(() =>
        RuntimeFiles.Append(typeof(Object).Assembly.Location)
            .Concat(packages.Libraries.ContainsKey(NewtonsoftJson) ? [] : [typeof(Newtonsoft.Json.JsonConvert).Assembly.Location])
            .Concat(packages.HasVrcSdk ? [] : [typeof(VRC.SDKBase.IEditorOnly).Assembly.Location])
            .Select(p => (MetadataReference)MetadataReference.CreateFromFile(p))
            .ToImmutableArray());

    private Facades? facades;
    private Facades Unitys => facades ??= ReadLibraries();

    private Facades ReadLibraries()
    {
        var made = new Facades(baseReferences.Value);
        foreach (var library in Libraries)
            made.AddLibrary(VirtualFiles.Read(library.Path));
        return made;
    }

    /// <summary>Libraries .NET doesn't have itself.</summary>
    private IEnumerable<Library> Libraries => packages.Libraries.Values.Where(l => !RuntimeNames.Contains(l.Name));

    private static readonly Lazy<byte[]> ShimHash = new(() => PublicApi.HashOf(typeof(Object).Assembly));

    private byte[]? librariesHash;
    private byte[] LibrariesHash => librariesHash ??= SHA256.HashData(
        Libraries.SelectMany(l => SHA256.HashData(VirtualFiles.Read(l.Path))).ToArray());

    public IReadOnlyList<Assembly> Load()
    {
        AssemblyLoadContext.Default.Resolving += (_, name) => Resolve(name.Name ?? "");
        Directory.CreateDirectory(cache);
        var libraries = packages.Libraries.ToLookup(l => AssetStore.GuidOf(l.Value.Path), l => l.Key);
        Scripts.LoadLibrary = guid =>
        {
            foreach (var name in libraries[guid])
                _ = Resolve(name);
        };
        if (packages.HasVrcSdk)
            _ = Resolve("VRCSDK3A");
        else
            RegisterLibrary(typeof(VRC.SDKBase.IEditorOnly).Assembly, AvatarSdkGuid);
        foreach (var assembly in packages.Assemblies.Values.Where(a => !a.IsLibrary))
            Build(assembly);
        foreach (var importer in tools.SelectMany(LoadableTypes).Where(t => t.IsSubclassOf(typeof(ScriptedImporter))))
            ImportedAssets.RegisterImporter(importer);
        return tools;
    }

    private Assembly? Resolve(string name)
    {
        if (assemblies.TryGetValue(name, out var known))
            return known;
        if (packages.Libraries.TryGetValue(name, out var library) && !RuntimeNames.Contains(name))
        {
            var assembly = Add(name, VirtualFiles.Read(library.Path));
            RegisterLibrary(assembly, AssetStore.GuidOf(library.Path));
            return assembly;
        }
        if (packages.Assemblies.TryGetValue(name, out var source))
        {
            Build(source);
            return assemblies.GetValueOrDefault(name);
        }
        return Facades.IsUnitys(name) ? Add(name, Unitys.Make(name)) : null;
    }

    private Assembly Add(string name, byte[] image) =>
        assemblies[name] = AssemblyLoadContext.Default.LoadFromStream(new MemoryStream(image));

    private Built? Build(ToolAssembly assembly)
    {
        if (built.TryGetValue(assembly.Name, out var known))
            return known;
        // Guards against assemblies that refer to each other.
        built[assembly.Name] = null;
        var references = assembly.References
            .Select(packages.Assemblies.GetValueOrDefault).OfType<ToolAssembly>()
            .Select(Build).OfType<Built>().ToList();
        var sources = assembly.Sources.Order(StringComparer.Ordinal).Select(p => (p, VirtualFiles.ReadText(p))).ToList();
        var key = KeyOf(assembly, sources, references);
        var path = Path.Combine(cache, $"{assembly.Name}-{key[..16]}.dll");
        if (!File.Exists(path) && !Compile(assembly, sources, references, path))
            return null;
        var result = new Built(File.ReadAllBytes(path), key);
        built[assembly.Name] = result;
        var loaded = Add(assembly.Name, result.Image);
        RegisterSources(loaded, sources);
        if (!assembly.IsLibrary)
            tools.Add(loaded);
        return result;
    }

    private bool Compile(ToolAssembly assembly, List<(string, string)> sources, List<Built> references, string path)
    {
        var images = references.Select(r => r.Image)
            .Concat(Libraries.Select(l => VirtualFiles.Read(l.Path)))
            .Concat(Unitys.All);
        var compiler = new ScriptCompiler(
            assembly, sources, baseReferences.Value.Concat(images.Select(i => MetadataReference.CreateFromImage(i))));
        var image = compiler.Compile();
        note($"compiled {assembly.Name}: left out {compiler.LeftOut.Count} parts in {compiler.Rounds} rounds");
        File.WriteAllLines(Path.ChangeExtension(path, ".txt"), compiler.LeftOut);
        if (image is null)
        {
            note($"{assembly.Name} doesn't compile: {string.Join("; ", compiler.Errors)}");
            return false;
        }
        // Another run may be compiling the same.
        var partial = $"{path}.{Environment.ProcessId}";
        File.WriteAllBytes(partial, image);
        File.Move(partial, path, overwrite: true);
        return true;
    }

    private string KeyOf(ToolAssembly assembly, List<(string Path, string Text)> sources, List<Built> references)
    {
        using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        void Add(string text) => hash.AppendData(Encoding.UTF8.GetBytes(text + "\n"));
        hash.AppendData(ShimHash.Value);
        Add(typeof(ToolLoader).Module.ModuleVersionId.ToString());
        foreach (var part in assembly.Defines.Concat(references.Select(r => r.Key)))
            Add(part);
        hash.AppendData(LibrariesHash);
        foreach (var (path, text) in sources)
        {
            Add(path);
            Add(text);
        }
        return Convert.ToHexStringLower(hash.GetHashAndReset());
    }

    /// <summary>A script file stands for the class it is named after, or for the only script in it.</summary>
    private static void RegisterSources(Assembly assembly, List<(string Path, string Text)> sources)
    {
        var scripts = ScriptTypes(assembly).ToLookup(t => t.Name);
        foreach (var (path, text) in sources)
            if ((scripts[Path.GetFileNameWithoutExtension(path)].FirstOrDefault() ?? OnlyScriptIn(text)) is { } type)
                Scripts.Register(AssetStore.GuidOf(path), MainScriptId, type);

        Type? OnlyScriptIn(string text) =>
            ClassPattern().Matches(text).Select(m => m.Groups[1].Value).Distinct().SelectMany(name => scripts[name]).ToArray()
                is [var only] ? only : null;
    }

    [GeneratedRegex(@"\bclass\s+(\w+)")]
    private static partial Regex ClassPattern();

    private static void RegisterLibrary(Assembly assembly, string guid)
    {
        foreach (var type in ScriptTypes(assembly))
            Scripts.Register(guid, ScriptId.Of(type), type);
    }

    private static IEnumerable<Type> ScriptTypes(Assembly assembly) => LoadableTypes(assembly).Where(t =>
        typeof(UnityEngine.MonoBehaviour).IsAssignableFrom(t) || typeof(UnityEngine.ScriptableObject).IsAssignableFrom(t));

    /// <summary>All types but those whose dependencies are missing.</summary>
    public static Type[] LoadableTypes(Assembly assembly)
    {
        try
        {
            return assembly.GetTypes();
        }
        catch (ReflectionTypeLoadException e)
        {
            return e.Types.OfType<Type>().ToArray();
        }
    }
}
