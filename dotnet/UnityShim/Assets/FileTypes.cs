using System.Text;

// Tools' sources are compiled with these in place of System.IO's types of the same names.
namespace UnityShim.IO;

using UnityShim.Assets;

public class StreamReader : System.IO.StreamReader
{
    public StreamReader(string path) : base(new System.IO.MemoryStream(VirtualFiles.Read(path))) { }
    public StreamReader(string path, Encoding encoding)
        : base(new System.IO.MemoryStream(VirtualFiles.Read(path)), encoding) { }
    public StreamReader(System.IO.Stream stream) : base(stream) { }
    public StreamReader(System.IO.Stream stream, Encoding encoding) : base(stream, encoding) { }
}

/// <summary>Keeps what is written as a file when it is closed.</summary>
public class FileStream : System.IO.MemoryStream
{
    private readonly string path;
    private readonly bool canSave;
    private bool isSaved;

    public FileStream(string path, System.IO.FileMode mode) : this(path, mode, System.IO.FileAccess.ReadWrite) { }

    public FileStream(string path, System.IO.FileMode mode, System.IO.FileAccess access, System.IO.FileShare share)
        : this(path, mode, access) { }

    public FileStream(string path, System.IO.FileMode mode, System.IO.FileAccess access)
    {
        this.path = path;
        canSave = access != System.IO.FileAccess.Read;
        if (mode == System.IO.FileMode.CreateNew && VirtualFiles.Exists(path))
            throw new System.IO.IOException($"The file '{path}' already exists.");
        var keepsContent = mode is System.IO.FileMode.Open or System.IO.FileMode.Append
            || (mode == System.IO.FileMode.OpenOrCreate && VirtualFiles.Exists(path));
        if (!keepsContent)
            return;
        Write(VirtualFiles.Read(path));
        if (mode != System.IO.FileMode.Append)
            Position = 0;
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing && canSave && !isSaved)
            VirtualFiles.Write(path, ToArray());
        isSaved = true;
        base.Dispose(disposing);
    }
}

public class StreamWriter : System.IO.StreamWriter
{
    public StreamWriter(string path) : this(path, append: false) { }
    public StreamWriter(string path, bool append) : base(Open(path, append)) { }
    public StreamWriter(string path, bool append, Encoding encoding) : base(Open(path, append), encoding) { }
    public StreamWriter(System.IO.Stream stream) : base(stream) { }
    public StreamWriter(System.IO.Stream stream, Encoding encoding) : base(stream, encoding) { }

    private static FileStream Open(string path, bool append) =>
        new(path, append && VirtualFiles.Exists(path) ? System.IO.FileMode.Append : System.IO.FileMode.Create);
}

public static class File
{
    public static bool Exists(string? path) => !string.IsNullOrEmpty(path) && VirtualFiles.Exists(path);
    public static byte[] ReadAllBytes(string path) => VirtualFiles.Read(path);
    public static string ReadAllText(string path) => VirtualFiles.ReadText(path);
    public static string ReadAllText(string path, Encoding encoding) => encoding.GetString(VirtualFiles.Read(path));
    public static string[] ReadAllLines(string path) => ReadLines(path).ToArray();
    public static string[] ReadAllLines(string path, Encoding encoding) => ReadLines(path).ToArray();

    public static IEnumerable<string> ReadLines(string path)
    {
        using var reader = new StreamReader(path);
        while (reader.ReadLine() is { } line)
            yield return line;
    }

    public static void WriteAllBytes(string path, byte[] bytes) => VirtualFiles.Write(path, bytes);
    public static void WriteAllText(string path, string? text) => VirtualFiles.WriteText(path, text ?? "");
    public static void WriteAllText(string path, string? text, Encoding encoding) =>
        VirtualFiles.Write(path, [.. encoding.GetPreamble(), .. encoding.GetBytes(text ?? "")]);
    public static void WriteAllLines(string path, IEnumerable<string> lines) =>
        VirtualFiles.WriteText(path, string.Concat(lines.Select(l => l + Environment.NewLine)));
    public static void AppendAllText(string path, string? text) =>
        VirtualFiles.WriteText(path, (Exists(path) ? VirtualFiles.ReadText(path) : "") + text);

    public static void AppendAllText(string path, string? text, Encoding encoding) => AppendAllText(path, text);

    public static void Delete(string path) => VirtualFiles.Delete(path);
    public static void Copy(string from, string to) => Copy(from, to, overwrite: false);
    public static void Copy(string from, string to, bool overwrite)
    {
        if (!overwrite && Exists(to))
            throw new System.IO.IOException($"The file '{to}' already exists.");
        VirtualFiles.Write(to, VirtualFiles.Read(from));
    }

    public static void Move(string from, string to)
    {
        Copy(from, to);
        Delete(from);
    }

    public static StreamReader OpenText(string path) => new(path);
    public static StreamWriter CreateText(string path) => new(path);
    public static FileStream Create(string path) => new(path, System.IO.FileMode.Create);
    public static FileStream OpenRead(string path) =>
        new(path, System.IO.FileMode.Open, System.IO.FileAccess.Read);
    public static FileStream OpenWrite(string path) => new(path, System.IO.FileMode.OpenOrCreate);
    public static FileStream Open(string path, System.IO.FileMode mode) => new(path, mode);
    public static DateTime GetLastWriteTime(string path) => DateTime.UnixEpoch;
    public static DateTime GetLastWriteTimeUtc(string path) => DateTime.UnixEpoch;
}

public static class Directory
{
    public static bool Exists(string? path) => !string.IsNullOrEmpty(path) && VirtualFiles.FolderExists(path);

    public static DirectoryInfo CreateDirectory(string path)
    {
        VirtualFiles.CreateFolder(path);
        return new(path);
    }

    public static void Delete(string path) => VirtualFiles.DeleteFolder(path);
    public static void Delete(string path, bool recursive) => VirtualFiles.DeleteFolder(path);
    public static DirectoryInfo? GetParent(string path) => new DirectoryInfo(path).Parent;
    public static void Move(string from, string to)
    {
        var skipped = VirtualFiles.Normalize(from).Length;
        foreach (var file in VirtualFiles.FilesIn(from, recurse: true).ToList())
            File.Move(file, to + file[skipped..]);
        VirtualFiles.CreateFolder(to);
        VirtualFiles.DeleteFolder(from);
    }
    public static string GetCurrentDirectory() => VirtualFiles.ProjectRoot;
    public static string[] GetFiles(string path) => GetFiles(path, "*");
    public static string[] GetFiles(string path, string pattern) =>
        GetFiles(path, pattern, System.IO.SearchOption.TopDirectoryOnly);
    public static string[] GetFiles(string path, string pattern, System.IO.SearchOption option) =>
        Matching(path, VirtualFiles.FilesIn(path, Recurses(option)), pattern);
    public static IEnumerable<string> EnumerateFiles(string path) => GetFiles(path);
    public static IEnumerable<string> EnumerateFiles(string path, string pattern) => GetFiles(path, pattern);
    public static IEnumerable<string> EnumerateFileSystemEntries(string path) => GetFiles(path).Concat(GetDirectories(path));
    public static IEnumerable<string> EnumerateFiles(string path, string pattern, System.IO.SearchOption option) =>
        GetFiles(path, pattern, option);
    public static string[] GetDirectories(string path) => GetDirectories(path, "*");
    public static string[] GetDirectories(string path, string pattern) =>
        GetDirectories(path, pattern, System.IO.SearchOption.TopDirectoryOnly);
    public static string[] GetDirectories(string path, string pattern, System.IO.SearchOption option) =>
        Matching(path, VirtualFiles.FoldersIn(path, Recurses(option)), pattern);

    private static bool Recurses(System.IO.SearchOption option) => option == System.IO.SearchOption.AllDirectories;

    /// <summary>Paths start the way the folder was given, as System.IO has them.</summary>
    private static string[] Matching(string folder, IEnumerable<string> found, string pattern)
    {
        var skipped = VirtualFiles.Normalize(folder).Length;
        var start = folder.TrimEnd('/', '\\');
        return found
            .Where(f => System.IO.Enumeration.FileSystemName.MatchesSimpleExpression(pattern, f.AsSpan(f.LastIndexOf('/') + 1)))
            .Select(f => skipped == 0 ? $"{start}/{f}" : start + f[skipped..])
            .Order(StringComparer.Ordinal)
            .ToArray();
    }
}

public class FileInfo(string path)
{
    public string FullName => VirtualFiles.FullPath(path);
    public string Name => System.IO.Path.GetFileName(path);
    public string Extension => System.IO.Path.GetExtension(path);
    public bool Exists => File.Exists(path);
    public long Length => VirtualFiles.Read(path).Length;
    public string? DirectoryName => System.IO.Path.GetDirectoryName(path);
    public DirectoryInfo Directory => new(DirectoryName ?? "");
    public DateTime LastWriteTime => File.GetLastWriteTime(path);
    public DateTime LastWriteTimeUtc => File.GetLastWriteTimeUtc(path);
    public void Delete() => File.Delete(path);
    public override string ToString() => path;
}

public class DirectoryInfo(string path)
{
    public string FullName => VirtualFiles.FullPath(path);
    public string Name => System.IO.Path.GetFileName(path.TrimEnd('/', '\\'));
    public bool Exists => Directory.Exists(path);
    public DirectoryInfo? Parent => System.IO.Path.GetDirectoryName(path) is { Length: > 0 } parent ? new(parent) : null;
    public void Create() => VirtualFiles.CreateFolder(path);
    public void Delete(bool recursive) => VirtualFiles.DeleteFolder(path);
    public FileInfo[] GetFiles() => GetFiles("*");
    public FileInfo[] GetFiles(string pattern) => GetFiles(pattern, System.IO.SearchOption.TopDirectoryOnly);
    public FileInfo[] GetFiles(string pattern, System.IO.SearchOption option) =>
        Directory.GetFiles(path, pattern, option).Select(f => new FileInfo(f)).ToArray();
    public IEnumerable<FileInfo> EnumerateFiles(string pattern) => GetFiles(pattern);
    public DirectoryInfo[] GetDirectories() =>
        Directory.GetDirectories(path).Select(f => new DirectoryInfo(f)).ToArray();
    public override string ToString() => path;
}
