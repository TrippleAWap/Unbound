using System.Net;
using Stopwatch = System.Diagnostics.Stopwatch;
using UnboundTools;
using UnityEngine;
using UnityEngine.SceneManagement;
using UnityShim.Assets;

const int DiscardPort = 9;
using var channel = new Channel(Console.OpenStandardInput(), new BufferedStream(Console.OpenStandardOutput()));
// Tools that print would break the pipe.
Console.SetOut(Console.Error);
// A build is no reason to call home or look for updates.
HttpClient.DefaultProxy = new WebProxy(IPAddress.Loopback.ToString(), DiscardPort);
var clock = Stopwatch.StartNew();
var log = new List<string>();
void Note(string text)
{
    lock (log)
        log.Add($"[{clock.Elapsed.TotalSeconds:F1} s] {text}");
}
Debug.Sink = (type, text) => Note($"{type}: {text}");

var job = channel.ReadJob();
AssetStore.TextureInfo = channel.TextureInfo;
GraphicsCard.Run = channel.Graphics;
AssetStore.EncodedMesh = channel.Mesh;
AssetStore.TexturePixels = channel.TexturePixels;

var failures = new List<string>();
var packages = ToolPackages.Open(job.Tools, job.Applied);
foreach (var (guid, path) in job.Assets)
{
    // As in a Unity project: an avatar's old copy of a shader gives way to the installed one.
    if (ImportedAssets.BelongsToTool(path) && AssetStore.PathOf(guid) is not null)
        continue;
    AssetStore.Register(guid, path);
    VirtualFiles.Provide(path, () => channel.Content(guid));
    VirtualFiles.Provide(path + ".meta", () => channel.Meta(guid));
}
Note($"opened {packages.Assemblies.Count} assemblies of tools");
var loaded = new ToolLoader(packages, job.Cache, Note).Load();
Note($"loaded {loaded.Count} assemblies");

var file = AssetStore.Load(job.Prefab) ?? throw new InvalidDataException("the avatar isn't among the assets");
SceneManager.Scene = file;
var avatar = file.MainObject as GameObject ?? throw new InvalidDataException("the avatar has no root object");
BuildHooks.Run(avatar, loaded, failures, Note);
foreach (var stray in SceneManager.GetActiveScene().GetRootGameObjects().Where(o => o != avatar))
{
    Note($"{stray.name} is no part of the avatar");
    UnityEngine.Object.DestroyImmediate(stray);
}
AssetStore.Save();
Note("done");

var results = new Outcome(job).Collect();
channel.Finish(new(results.Select(r => r.Asset).ToArray(), failures.ToArray(), log.ToArray()), results.Select(r => r.Content));
