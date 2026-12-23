using System.Security.Cryptography;
using System.Text;
using UnityShim.Yaml;
using Object = UnityEngine.Object;

namespace UnityShim.Assets;

/// <summary>Finds assets by GUID and by path, and saves the ones that changed.</summary>
public static class AssetStore
{
    private const string GeneratedPath = "Assets/UnboundTools/Generated.asset";

    private static readonly Dictionary<string, string> Paths = new(StringComparer.Ordinal);
    private static readonly Dictionary<string, string> Guids = new(StringComparer.OrdinalIgnoreCase);
    private static readonly Dictionary<string, AssetFile> Files = new(StringComparer.Ordinal);
    private static List<string> unreadMetas = [];

    /// <summary>Sizes textures have once imported, by GUID.</summary>
    public static Func<string, (int Width, int Height)> TextureSize { get; set; } = _ => (0, 0);

    public static void Register(string guid, string path)
    {
        Paths[guid] = path;
        Guids[path] = guid;
    }

    /// <summary>Adds a folder of tools; the GUIDs of its files are read when one is looked for.</summary>
    public static void MountPackage(string at, string folder)
    {
        VirtualFiles.Mount(at, folder);
        unreadMetas.AddRange(VirtualFiles.FilesIn(at, recurse: true)
            .Where(f => f.EndsWith(".meta", StringComparison.OrdinalIgnoreCase)));
    }

    public static string? PathOf(string guid)
    {
        if (Paths.TryGetValue(guid, out var path))
            return path;
        ReadPackageMetas();
        return Paths.GetValueOrDefault(guid);
    }

    public static string GuidOf(string path)
    {
        var clean = VirtualFiles.Normalize(path);
        if (Guids.TryGetValue(clean, out var guid))
            return guid;
        if (VirtualFiles.Exists(clean + ".meta"))
            guid = MetaGuid(clean + ".meta");
        else if (VirtualFiles.Exists(clean) || VirtualFiles.FolderExists(clean))
            guid = NewGuid(clean);
        else
            return "";
        Register(guid, clean);
        return guid;
    }

    public static IEnumerable<string> AllPaths()
    {
        ReadPackageMetas();
        return VirtualFiles.FilesIn("", recurse: true)
            .Where(f => !f.EndsWith(".meta", StringComparison.OrdinalIgnoreCase));
    }

    public static AssetFile? Load(string guid)
    {
        if (Files.TryGetValue(guid, out var file))
            return file;
        if (PathOf(guid) is not { } path || !VirtualFiles.Exists(path))
            return null;
        return Files[guid] = AssetFile.Open(guid, path);
    }

    public static AssetFile? LoadPath(string path) => GuidOf(path) is { Length: > 0 } guid ? Load(guid) : null;

    public static AssetFile Create(string path)
    {
        var clean = VirtualFiles.Normalize(path);
        var guid = Guids.GetValueOrDefault(clean) ?? NewGuid(clean);
        Register(guid, clean);
        // Asked for by path before it is saved.
        VirtualFiles.Write(clean, []);
        return Files[guid] = AssetFile.Create(guid, clean);
    }

    public static void Delete(string path)
    {
        var clean = VirtualFiles.Normalize(path);
        VirtualFiles.Delete(clean);
        VirtualFiles.Delete(clean + ".meta");
        if (!Guids.Remove(clean, out var guid))
            return;
        Paths.Remove(guid);
        if (Files.Remove(guid, out var file))
            file.RemoveAll();
    }

    /// <summary>Forgets what a file held, after a tool wrote it itself.</summary>
    public static void Reimport(string path)
    {
        if (GuidOf(path) is { Length: > 0 } guid && Files.TryGetValue(guid, out var file) && !file.IsNative)
            Files.Remove(guid);
    }

    /// <summary>Writes changed assets, and the objects they use that no file has.</summary>
    public static void Save()
    {
        AssetFile? generated = null;
        void Adopt(Object target)
        {
            generated ??= LoadPath(GeneratedPath) ?? Create(GeneratedPath);
            generated.Add(target);
        }
        foreach (var file in Files.Values.ToList())
            if (file is { IsNative: true } && file != generated && file.Update())
                Write(file, Adopt);
        if (generated is not null)
            Write(generated, Adopt);
    }

    private static void Write(AssetFile file, Action<Object> adopt)
    {
        VirtualFiles.WriteText(file.Path, file.ToYaml(adopt));
        file.IsDirty = false;
    }

    /// <summary>The same path gets the same GUID each time, so that builds repeat.</summary>
    private static string NewGuid(string path) =>
        Convert.ToHexStringLower(MD5.HashData(Encoding.UTF8.GetBytes("unbound-tools:" + path.ToLowerInvariant())));

    private static string MetaGuid(string path) => YamlReader.ReadMap(VirtualFiles.ReadText(path)).String("guid");

    private static void ReadPackageMetas()
    {
        if (unreadMetas.Count == 0)
            return;
        var metas = unreadMetas;
        unreadMetas = [];
        var guids = new string[metas.Count];
        Parallel.For(0, metas.Count, i => guids[i] = GuidLine(VirtualFiles.ReadText(metas[i])));
        for (var i = 0; i < guids.Length; i++)
            if (guids[i].Length > 0 && !Paths.ContainsKey(guids[i]))
                Register(guids[i], metas[i][..^".meta".Length]);
    }

    private static string GuidLine(string meta)
    {
        const string Key = "\nguid: ";
        var start = meta.IndexOf(Key, StringComparison.Ordinal);
        if (start < 0)
            return "";
        start += Key.Length;
        var end = meta.IndexOf('\n', start);
        return meta[start..(end < 0 ? meta.Length : end)].Trim();
    }
}
