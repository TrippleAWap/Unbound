using UnityShim.Assets;

namespace UnityEditor.Compilation
{
    public enum CompilerMessageType { Error, Warning, Info }

    public struct CompilerMessage
    {
        public string message;
        public string file;
        public int line;
        public int column;
        public CompilerMessageType type;
    }

    /// <summary>Tools are compiled before any of them runs.</summary>
    public static class CompilationPipeline
    {
        public static event Action<object>? compilationStarted { add { } remove { } }
        public static event Action<object>? compilationFinished { add { } remove { } }
        public static event Action<string, CompilerMessage[]>? assemblyCompilationFinished { add { } remove { } }
        public static void RequestScriptCompilation() { }
        public static string? GetAssemblyDefinitionFilePathFromAssemblyName(string name) =>
            AssetStore.AllPaths().FirstOrDefault(p => p.EndsWith(".asmdef", StringComparison.OrdinalIgnoreCase)
                && VirtualFiles.ReadText(p).Contains($"\"{name}\"", StringComparison.Ordinal));
    }
}

namespace UnityEditor.PackageManager
{
    /// <summary>Packages don't change during a run.</summary>
    public static class Client
    {
        public static void Resolve() { }
    }

    /// <summary>A package some assembly came with.</summary>
    public sealed class PackageInfo
    {
        private PackageInfo(string assetPath) => this.assetPath = assetPath;

        public string assetPath { get; }
        public string resolvedPath => VirtualFiles.FullPath(assetPath);
        public string name => assetPath[(assetPath.LastIndexOf('/') + 1)..];
        public string version
        {
            get
            {
                using var manifest = System.Text.Json.JsonDocument.Parse(VirtualFiles.Read(assetPath + "/package.json"));
                return manifest.RootElement.TryGetProperty("version", out var found) ? found.GetString() ?? "" : "";
            }
        }

        public static PackageInfo? FindForAssetPath(string path) =>
            VirtualFiles.Normalize(path).Split('/') is ["Packages", var package, ..] ? new($"Packages/{package}") : null;

        public static PackageInfo? FindForAssembly(System.Reflection.Assembly assembly) =>
            Compilation.CompilationPipeline.GetAssemblyDefinitionFilePathFromAssemblyName(assembly.GetName().Name ?? "") is { } path
                ? FindForAssetPath(path)
                : null;
    }
}

namespace UnityEditor.Callbacks
{
    public abstract class CallbackOrderAttribute : Attribute { protected int m_CallbackOrder; }

    [AttributeUsage(AttributeTargets.Method)]
    public sealed class DidReloadScripts : CallbackOrderAttribute
    {
        public DidReloadScripts() : this(1) { }
        public DidReloadScripts(int callbackOrder) => m_CallbackOrder = callbackOrder;
    }
}

namespace UnityEditor
{
    public static class AssemblyReloadEvents
    {
        public delegate void AssemblyReloadCallback();
        public static event AssemblyReloadCallback? beforeAssemblyReload { add { } remove { } }
        public static event AssemblyReloadCallback? afterAssemblyReload { add { } remove { } }
    }

    public static class BuildPipeline
    {
        public static bool isBuildingPlayer => false;
        public static BuildTargetGroup GetBuildTargetGroup(BuildTarget target) => target switch
        {
            BuildTarget.Android => BuildTargetGroup.Android,
            BuildTarget.iOS => BuildTargetGroup.iOS,
            _ => BuildTargetGroup.Standalone,
        };
    }
}
