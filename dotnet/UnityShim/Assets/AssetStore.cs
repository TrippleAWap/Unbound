using System.Security.Cryptography;
using System.Text;
using UnityEditor;
using UnityEditor.Animations;
using UnityEngine;
using UnityShim.Yaml;
using Object = UnityEngine.Object;

namespace UnityShim.Assets;

/// <summary>What an importer makes of an image file.</summary>
public readonly record struct ImportedTexture(
    int Width, int Height, bool HasMipmaps, bool IsSrgb, int Filter, int WrapU, int WrapV, int Aniso, float MipBias,
    bool IsReadable, bool IsStreaming);

/// <summary>Finds assets by GUID and by path, and saves the ones that changed.</summary>
public static class AssetStore
{
    private const string GeneratedFolder = "Assets/UnboundTools";
    private const string GeneratedPath = $"{GeneratedFolder}/Generated.asset";
    private static int numbered;

    private static readonly Dictionary<string, string> Paths = new(StringComparer.Ordinal);
    private static readonly Dictionary<string, string> Guids = new(StringComparer.OrdinalIgnoreCase);
    private static readonly Dictionary<string, AssetFile> Files = new(StringComparer.Ordinal);
    private static List<string> unreadMetas = [];

    /// <summary>What textures are once imported, by GUID.</summary>
    public static Func<string, ImportedTexture> TextureInfo { get; set; } = _ => default;

    /// <summary>RGBA pixels of textures from the bottom row up, by GUID; empty where they can't be read.</summary>
    public static Func<string, byte[]> TexturePixels { get; set; } = _ => [];

    /// <summary>Meshes of the avatar in the form <see cref="MeshFile"/> reads, by GUID.</summary>
    public static Func<string, byte[]> EncodedMesh { get; set; } = _ => [];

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

    public static bool Move(string from, string to)
    {
        var (source, target) = (VirtualFiles.Normalize(from), VirtualFiles.Normalize(to));
        if (GuidOf(source) is not { Length: > 0 } guid || !VirtualFiles.Exists(source))
            return false;
        VirtualFiles.Write(target, VirtualFiles.Read(source));
        VirtualFiles.Delete(source);
        VirtualFiles.Delete(source + ".meta");
        Guids.Remove(source);
        Register(guid, target);
        if (Files.TryGetValue(guid, out var file))
            file.Path = target;
        return true;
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
        var native = Files.Values.Where(f => f.IsNative).ToList();
        var changed = native.Where(f => !f.IsMade && f.Update()).ToList();
        var used = new UsedObjects(changed.SelectMany(f => f.LoadedObjects));
        foreach (var file in native.Where(f => f.IsMade))
            file.KeepOnly(used);
        var controllers = new ControllerFiles();
        foreach (var controller in changed.SelectMany(f => f.LoadedObjects).Concat(used.All).OfType<AnimatorController>().ToList())
            controllers.Gather(controller, FileOf(controller));
        foreach (var target in used.All)
            GiveFile(target);
        foreach (var mesh in Files.Values.SelectMany(f => f.ChangedMeshes).ToList())
            SaveMesh(mesh);
        foreach (var file in changed.Concat(Files.Values.Where(f => f.IsMade)).ToList())
            if (file.IsEmpty)
                Delete(file.Path);
            else if (file.OnlyMesh is null)
                Write(file);
    }

    private static AssetFile FileOf(AnimatorController controller)
    {
        if (controller.File is { } own && (!own.IsMade || own.MainObject == controller))
            return own;
        var file = CreateNumbered("Controllers", ".controller");
        file.Add(controller);
        return file;
    }

    private static void GiveFile(Object target)
    {
        if (target is Texture2D { FitsInImage: true } picture)
        {
            GiveImageFile(picture);
            return;
        }
        (target as Texture2D)?.WriteTexels();
        // The importer knows these by their file alone.
        var ownExtension = target switch
        {
            Material => ".mat",
            AnimationClip => ".anim",
            Texture2D => ".asset",
            _ => null,
        };
        if (ownExtension is not null && target.File is not { IsSingle: true })
            CreateNumbered($"{target.GetType().Name}s", ownExtension).Add(target);
        else if (target.File is null)
            (LoadPath(GeneratedPath) ?? Create(GeneratedPath)).Add(target);
    }

    private static void GiveImageFile(Texture2D picture)
    {
        var path = $"{GeneratedFolder}/Textures/{++numbered}.png";
        Register(NewGuid(path), path);
        ImageFile.Save(picture, path);
        picture.File?.Remove(picture);
        (picture.File, picture.FileId) = (Load(GuidOf(path)), ImportedAssets.MainId(path));
    }

    private static AssetFile CreateNumbered(string folder, string extension) =>
        Create($"{GeneratedFolder}/{folder}/{++numbered}{extension}");

    /// <summary>Meshes are not written as text, so one that is among other objects moves to a file of
    /// its own.</summary>
    private static void SaveMesh(Mesh mesh)
    {
        if (mesh.File is not { } file || file.OnlyMesh != mesh || mesh.FileId != MeshFile.MainId)
        {
            file = CreateNumbered("Meshes", ".asset");
            file.Add(mesh);
        }
        VirtualFiles.Write(file.Path, mesh.Encode());
        file.IsDirty = false;
    }

    private static void Write(AssetFile file)
    {
        VirtualFiles.Write(file.Path, file.ToYaml());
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
