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
