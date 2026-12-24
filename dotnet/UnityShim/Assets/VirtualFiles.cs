using System.Collections.Concurrent;

namespace UnityShim.Assets;

/// <summary>
/// The Unity project tools think they run in. It lives in memory: the avatar's assets are asked
/// for as they are read, tool packages are read from where they are installed, and nothing that
/// is written reaches the disk.
/// </summary>
public static class VirtualFiles
{
    /// <summary>Where the project claims to be, for tools that build absolute paths.</summary>
    public const string ProjectRoot = "C:/UnityProject";

    private static readonly string WorkingFolder = Environment.CurrentDirectory.Replace('\\', '/').TrimEnd('/') + "/";

    /// <summary>Asked for each time it is read: an avatar's files can be larger than memory should be.</summary>
    private sealed record Entry(Func<byte[]> Read)
    {
        public bool IsWritten { get; init; }
    }

    private static readonly ConcurrentDictionary<string, Entry> Files = new(StringComparer.OrdinalIgnoreCase);
    private static readonly ConcurrentDictionary<string, string> Folders = new(StringComparer.OrdinalIgnoreCase);

    public static string Normalize(string path)
    {
        var clean = path.Replace('\\', '/');
        // System.IO.Path resolves against where the worker itself runs.
        foreach (var root in new[] { ProjectRoot, WorkingFolder })
            if (clean.StartsWith(root, StringComparison.OrdinalIgnoreCase))
                clean = clean[root.Length..];
        var parts = new List<string>();
        foreach (var part in clean.Split('/'))
        {
            if (part == ".." && parts.Count > 0)
                parts.RemoveAt(parts.Count - 1);
            else if (part is not ("" or "." or ".."))
                parts.Add(part);
        }
        return string.Join('/', parts);
    }

    public static string FullPath(string path)
    {
        var clean = Normalize(path);
        return clean.Length == 0 ? ProjectRoot
            : clean.Contains(':', StringComparison.Ordinal) ? clean
            : $"{ProjectRoot}/{clean}";
    }

    /// <summary>Adds a file that is read when it is first needed.</summary>
    public static void Provide(string path, Func<byte[]> read) => AddFile(Normalize(path), new Entry(read));

    public static IEnumerable<string> AssetsIn(string path) => FilesIn(path, recurse: true).Where(f => !IsHidden(f));

    /// <summary>Shows a folder of the disk, read-only, at <paramref name="at"/>.</summary>
    public static void Mount(string at, string folder)
    {
        var options = new EnumerationOptions { RecurseSubdirectories = true };
        foreach (var file in System.IO.Directory.EnumerateFiles(folder, "*", options))
        {
            var relative = System.IO.Path.GetRelativePath(folder, file).Replace('\\', '/');
            if (!relative.StartsWith(".git/", StringComparison.Ordinal))
                Provide($"{at}/{relative}", () => System.IO.File.ReadAllBytes(file));
        }
    }

    /// <summary>Files that start with a dot or end with a tilde are there to read, but are no assets.</summary>
    public static bool IsHidden(string path) =>
        path.StartsWith('.') || path.Contains("/.", StringComparison.Ordinal)
        || path.EndsWith('~') || path.Contains("~/", StringComparison.Ordinal);

    public static bool Exists(string path) => Files.ContainsKey(Normalize(path));

    public static byte[] Read(string path) =>
        Files.TryGetValue(Normalize(path), out var file)
            ? file.Read()
            : throw new System.IO.FileNotFoundException($"Could not find file '{path}'.", path);

    public static string ReadText(string path) => Text(Read(path));

    public static string Text(byte[] content)
    {
        using var reader = new System.IO.StreamReader(new System.IO.MemoryStream(content));
        return reader.ReadToEnd();
    }

    public static void Write(string path, byte[] content) =>
        AddFile(Normalize(path), new Entry(() => content) { IsWritten = true });

    public static void WriteText(string path, string text) => Write(path, System.Text.Encoding.UTF8.GetBytes(text));

    public static void Delete(string path) => Files.TryRemove(Normalize(path), out _);

    public static bool FolderExists(string path) => Folders.ContainsKey(Normalize(path)) || Normalize(path).Length == 0;

    public static void CreateFolder(string path)
    {
        var clean = Normalize(path);
        while (clean.Length > 0 && Folders.TryAdd(clean, clean))
            clean = Parent(clean);
    }

    public static void DeleteFolder(string path)
    {
        var inside = Normalize(path) + "/";
        foreach (var file in FilesIn(path, recurse: true).ToList())
            Delete(file);
        foreach (var folder in Folders.Keys.Where(f => (f + "/").StartsWith(inside, StringComparison.OrdinalIgnoreCase)))
            Folders.TryRemove(folder, out _);
    }

    public static IEnumerable<string> FilesIn(string path, bool recurse) => Inside(Files.Keys, path, recurse);
    public static IEnumerable<string> FoldersIn(string path, bool recurse) => Inside(Folders.Keys, path, recurse);

    /// <summary>What tools wrote, in no order.</summary>
    public static IEnumerable<string> Written => Files.Where(f => f.Value.IsWritten).Select(f => f.Key);

    public static bool IsWritten(string path) => Files.TryGetValue(Normalize(path), out var file) && file.IsWritten;

    private static IEnumerable<string> Inside(IEnumerable<string> all, string folder, bool recurse)
    {
        var clean = Normalize(folder);
        var prefix = clean.Length == 0 ? "" : clean + "/";
        return all.Where(f =>
            f.Length > prefix.Length
            && f.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)
            && (recurse || f.IndexOf('/', prefix.Length) < 0));
    }

    private static void AddFile(string path, Entry file)
    {
        Files[path] = file;
        CreateFolder(Parent(path));
    }

    private static string Parent(string path)
    {
        var slash = path.LastIndexOf('/');
        return slash < 0 ? "" : path[..slash];
    }
}
