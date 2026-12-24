using UnityEngine;

namespace UnityEditor.Build
{
    public interface IOrderedCallback
    {
        int callbackOrder { get; }
    }

    public interface IPreprocessBuildWithReport : IOrderedCallback
    {
        void OnPreprocessBuild(Reporting.BuildReport report);
    }

    public interface IPostprocessBuildWithReport : IOrderedCallback
    {
        void OnPostprocessBuild(Reporting.BuildReport report);
    }

    public interface IProcessSceneWithReport : IOrderedCallback
    {
        void OnProcessScene(UnityEngine.SceneManagement.Scene scene, Reporting.BuildReport report);
    }

    public interface IPreprocessShaders : IOrderedCallback
    {
        void OnProcessShader(Shader shader, Rendering.ShaderSnippetData snippet, IList<Rendering.ShaderCompilerData> data);
    }
}

namespace UnityEditor.Build.Reporting
{
    public class BuildReport : UnityEngine.Object { }
}

namespace UnityEditor.Rendering
{
    public struct ShaderSnippetData
    {
        public UnityEngine.Rendering.PassType passType { get; }
        public string passName { get; }
    }

    public struct ShaderCompilerData { }
    public enum ShaderCompilerMessageSeverity { Error, Warning }
}
