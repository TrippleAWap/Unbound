using UnityEngine;
using UnityShim.Assets;
using Object = UnityEngine.Object;

namespace UnityEditor;

[Flags]
public enum ImportAssetOptions { Default = 0, ForceUpdate = 1, ForceSynchronousImport = 8, ImportRecursive = 256, DontDownloadFromCacheServer = 8192, ForceUncompressedImport = 16384 }

public static class AssetDatabase
{
    public delegate void ImportPackageCallback(string packageName);
    public static event ImportPackageCallback? importPackageStarted { add { } remove { } }
    public static event ImportPackageCallback? importPackageCompleted { add { } remove { } }

    public static void StartAssetEditing() { }
    public static void StopAssetEditing() { }
    public static void SaveAssets() { }
    public static void SaveAssetIfDirty(Object target) { }
    public static void Refresh() => Refresh(ImportAssetOptions.Default);
    public static void Refresh(ImportAssetOptions options)
    {
        foreach (var path in VirtualFiles.Written)
            AssetStore.Reimport(path);
    }
    public static void ImportAsset(string path) => AssetStore.Reimport(path);
    public static void ImportAsset(string path, ImportAssetOptions options) => AssetStore.Reimport(path);

    public static string GetAssetPath(Object? target) => target == null ? "" : target.File?.Path ?? "";
    public static string AssetPathToGUID(string path) => string.IsNullOrEmpty(path) ? "" : AssetStore.GuidOf(path);
    public static string GUIDToAssetPath(string guid) => string.IsNullOrEmpty(guid) ? "" : AssetStore.PathOf(guid) ?? "";
    public static bool Contains(Object target) => target.File is not null;
    public static bool IsMainAsset(Object target) => target.File?.MainObject == target;
    public static bool IsSubAsset(Object target) => target.File is not null && !IsMainAsset(target);
    public static bool IsNativeAsset(Object target) => target.File?.IsNative == true;
    public static bool IsForeignAsset(Object target) => target.File?.IsNative == false;

    public static bool TryGetGUIDAndLocalFileIdentifier(Object target, out string guid, out long localId)
    {
        (guid, localId) = (target.File?.Guid ?? "", target.FileId);
        return target.File is not null;
    }

    public static Object? LoadMainAssetAtPath(string path) =>
        string.IsNullOrEmpty(path) ? null : AssetStore.LoadPath(path)?.MainObject;
    public static Type? GetMainAssetTypeAtPath(string path) => LoadMainAssetAtPath(path)?.GetType();
    public static Object[] LoadAllAssetsAtPath(string path) => AssetStore.LoadPath(path)?.Objects.ToArray() ?? [];

    public static Object[] LoadAllAssetRepresentationsAtPath(string path) =>
        LoadAllAssetsAtPath(path).Where(o => !IsMainAsset(o)).ToArray();

    public static T? LoadAssetAtPath<T>(string path) where T : Object => LoadAssetAtPath(path, typeof(T)) as T;
    public static Object? LoadAssetAtPath(string path, Type type)
    {
        var main = LoadMainAssetAtPath(path);
        return type.IsInstanceOfType(main) ? main : LoadAllAssetsAtPath(path).FirstOrDefault(type.IsInstanceOfType);
    }

    public static string[] FindAssets(string filter) => FindAssets(filter, null);

    /// <summary>Understands names and <c>t:</c>, which is all tools have asked for.</summary>
    public static string[] FindAssets(string filter, string[]? folders)
    {
        var words = filter.Split(' ', StringSplitOptions.RemoveEmptyEntries);
        var types = words.Where(w => w.StartsWith("t:", StringComparison.OrdinalIgnoreCase)).Select(w => w[2..]).ToArray();
        var names = words.Where(w => !w.Contains(':', StringComparison.Ordinal)).Select(w => w.Trim('*', '"')).ToArray();
        var inside = folders?.Select(f => VirtualFiles.Normalize(f) + "/").ToArray();
        return AssetStore.AllPaths()
            .Where(p => inside is null || inside.Any(f => p.StartsWith(f, StringComparison.OrdinalIgnoreCase)))
            .Where(p => names.All(n => System.IO.Path.GetFileNameWithoutExtension(p).Contains(n, StringComparison.OrdinalIgnoreCase)))
            .Where(p => types.Length == 0 || types.Any(t => IsOfType(p, t)))
            .Select(AssetStore.GuidOf)
            .ToArray();
    }

    private static bool IsOfType(string path, string type)
    {
        var name = type[(type.LastIndexOf('.') + 1)..];
        return Named(ImportedAssets.IsNative(path) ? MainType.Of(path) : ImportedAssets.TypeOf(path), name);
    }

    private static bool Named(Type? type, string name)
    {
        for (; type is not null; type = type.BaseType)
            if (type.Name.Equals(name, StringComparison.OrdinalIgnoreCase))
                return true;
        return false;
    }

    public static void CreateAsset(Object target, string path) => AssetStore.Create(path).Add(target);
    private static void CreateAssetFromObjects(Object[] assets, string path)
    {
        var file = AssetStore.Create(path);
        foreach (var asset in assets)
            file.Add(asset);
    }

    public static void AddObjectToAsset(Object target, string path) =>
        (AssetStore.LoadPath(path) ?? throw new ArgumentException($"no asset at {path}")).Add(target);
    public static void AddObjectToAsset(Object target, Object asset) =>
        (asset.File ?? throw new ArgumentException($"{asset} is not an asset")).Add(target);
    public static void RemoveObjectFromAsset(Object target)
    {
        target.File?.Remove(target);
        target.File = null;
    }

    public static bool CopyAsset(string from, string to)
    {
        if (!VirtualFiles.Exists(from))
            return false;
        VirtualFiles.Write(to, VirtualFiles.Read(from));
        return true;
    }

    /// <summary>Says what went wrong, or nothing.</summary>
    public static string MoveAsset(string from, string to) =>
        AssetStore.Move(from, to) ? "" : $"no asset at {from}";
    public static string GetAssetOrScenePath(Object? target) => GetAssetPath(target);

    public static bool DeleteAsset(string path)
    {
        var exists = VirtualFiles.Exists(path) || VirtualFiles.FolderExists(path);
        foreach (var inside in VirtualFiles.FilesIn(path, recurse: true).ToList())
            AssetStore.Delete(inside);
        AssetStore.Delete(path);
        return exists;
    }
    public static bool MoveAssetToTrash(string path) => DeleteAsset(path);

    public static bool IsValidFolder(string path) => VirtualFiles.FolderExists(path);
    public static string CreateFolder(string parent, string name)
    {
        var path = $"{parent}/{name}";
        VirtualFiles.CreateFolder(path);
        return AssetStore.GuidOf(path);
    }

    public static string GenerateUniqueAssetPath(string path)
    {
        var (stem, extension) = (System.IO.Path.ChangeExtension(path, null), System.IO.Path.GetExtension(path));
        for (var i = 1; VirtualFiles.Exists(path); i++)
            path = $"{stem} {i}{extension}";
        return path;
    }

    public static string[] GetAllAssetPaths() => AssetStore.AllPaths().ToArray();
    public static string[] GetSubFolders(string path) => VirtualFiles.FoldersIn(path, recurse: false).ToArray();
    public static bool IsAssetImportWorkerProcess() => false;
    /// <summary>Of the file alone; what it depends on doesn't change while tools run.</summary>
    public static Hash128 GetAssetDependencyHash(string path) =>
        VirtualFiles.Exists(path) ? new(System.Security.Cryptography.MD5.HashData(VirtualFiles.Read(path))) : default;

    public static string[] GetDependencies(string path, bool recursive) => [path];
}

public class DefaultAsset : Object { }

public class MonoScript : TextAsset
{
    public Type? GetClass() => File is { } file ? Scripts.TypeOf(file.Guid, FileId) : null;
    public static MonoScript? FromMonoBehaviour(MonoBehaviour behaviour) => Scripts.AssetOf(behaviour.GetType());
    public static MonoScript? FromScriptableObject(ScriptableObject target) => Scripts.AssetOf(target.GetType());
}

public struct GUID(string? hex) : IEquatable<GUID>
{
    private readonly string hex = hex ?? "";
    public static GUID Generate() => new(Guid.NewGuid().ToString("N"));
    public static bool TryParse(string hex, out GUID result)
    {
        result = new(hex);
        return hex.Length == 32;
    }
    public readonly bool Empty() => string.IsNullOrEmpty(hex);
    public readonly bool Equals(GUID other) => ToString() == other.ToString();
    public override readonly bool Equals(object? other) => other is GUID g && Equals(g);
    public override readonly int GetHashCode() => ToString().GetHashCode(StringComparison.Ordinal);
    public override readonly string ToString() => hex ?? "";
    public static bool operator ==(GUID a, GUID b) => a.Equals(b);
    public static bool operator !=(GUID a, GUID b) => !a.Equals(b);
}
