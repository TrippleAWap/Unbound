using System.Text;
using System.Text.RegularExpressions;
using UnityEngine;
using UnityShim.Assets;

namespace UnboundTools;

/// <summary>What the avatar's project lacks after tools ran: files they wrote, and files of their
/// own packages the avatar now uses.</summary>
internal sealed partial class Outcome(Job job)
{
    private static readonly HashSet<string> CodeExtensions =
        new(StringComparer.OrdinalIgnoreCase) { ".cs", ".dll", ".asmdef", ".asmref", ".rsp" };

    private readonly HashSet<string> given = job.Assets.Select(a => a.Path).ToHashSet(StringComparer.OrdinalIgnoreCase);
    private readonly SortedDictionary<string, (ChangedAsset Asset, byte[] Content)> files = new(StringComparer.OrdinalIgnoreCase);
    private readonly HashSet<string> seen = new(StringComparer.OrdinalIgnoreCase);
    private readonly Queue<string> unread = new();

    [GeneratedRegex("guid: ?([0-9a-f]{32})")]
    private static partial Regex GuidPattern();
    [GeneratedRegex("^[ \\t]*#[ \\t]*include(?:_with_pragmas)?[ \\t]*\"([^\"]+)\"", RegexOptions.Multiline)]
    private static partial Regex IncludePattern();
    [GeneratedRegex("\\bUsePass\\s*\"([^\"]+)/[^\"/]+\"|\\bFallback\\s*\"([^\"]+)\"", RegexOptions.IgnoreCase)]
    private static partial Regex ShaderNamePattern();

    public ICollection<(ChangedAsset Asset, byte[] Content)> Collect()
    {
        foreach (var path in VirtualFiles.Written.Where(IsAsset))
            Reach(path);
        ReachGuid(job.Prefab);
        while (unread.TryDequeue(out var path))
            Read(path);
        return files.Values;
    }

    private static bool IsAsset(string path) =>
        (path.StartsWith("Assets/", StringComparison.OrdinalIgnoreCase) || path.StartsWith("Packages/", StringComparison.OrdinalIgnoreCase))
        && !path.EndsWith(".meta", StringComparison.OrdinalIgnoreCase);

    private void ReachGuid(string guid)
    {
        if (AssetStore.PathOf(guid) is { } path)
            Reach(path);
    }

    private void Reach(string path)
    {
        if (VirtualFiles.Exists(path) && !CodeExtensions.Contains(Path.GetExtension(path)) && seen.Add(path))
            unread.Enqueue(path);
    }

    private void Read(string path)
    {
        var meta = VirtualFiles.Exists(path + ".meta") ? VirtualFiles.ReadText(path + ".meta") : null;
        foreach (var guid in GuidsIn(meta ?? ""))
            ReachGuid(guid);
        if (ImportedAssets.IsNative(path) && !MeshFile.Is(VirtualFiles.Read(path)))
            foreach (var guid in GuidsIn(VirtualFiles.ReadText(path)))
                ReachGuid(guid);

        var made = ImportedAssets.HasImporter(path) ? (AssetStore.LoadPath(path)?.MainObject as Shader)?.MadeSource : null;
        if (made is not null || IsShaderSource(path))
            ReadShader(path, made ?? VirtualFiles.ReadText(path));
        if (made is null && given.Contains(path) && !VirtualFiles.IsWritten(path))
            return;

        var content = made is null ? VirtualFiles.Read(path) : Encoding.UTF8.GetBytes(made);
        var guidOfFile = AssetStore.GuidOf(path);
        var newMeta = given.Contains(path) ? null : meta ?? $"fileFormatVersion: 2\nguid: {guidOfFile}\n";
        files[path] = (new(guidOfFile, made is null ? path : path + ".shader", content.Length, newMeta), content);
    }

    private static IEnumerable<string> GuidsIn(string text) =>
        GuidPattern().Matches(text).Select(m => m.Groups[1].Value).Distinct();

    private static bool IsShaderSource(string path) =>
        Path.GetExtension(path).ToLowerInvariant() is ".shader" or ".hlsl" or ".cginc" or ".glslinc" or ".hlslinc";

    private void ReadShader(string path, string source)
    {
        var folder = path[..(path.LastIndexOf('/') + 1)];
        foreach (Match include in IncludePattern().Matches(source))
        {
            Reach(VirtualFiles.Normalize(folder + include.Groups[1].Value));
            Reach(VirtualFiles.Normalize(include.Groups[1].Value));
        }
        foreach (Match named in ShaderNamePattern().Matches(source))
            if (Shader.Find(named.Groups[1].Success ? named.Groups[1].Value : named.Groups[2].Value)?.File is { } shader)
                Reach(shader.Path);
    }
}
