using UnityEngine;
using Object = UnityEngine.Object;

namespace UnityEditor
{
    public class AssetImporter : Object
    {
        public string assetPath { get; internal set; } = "";
        /// <summary>None: how files were imported can't be changed from here.</summary>
        public static AssetImporter? GetAtPath(string path) => null;
        public void SaveAndReimport() { }
    }
}

namespace UnityEditor
{
    public class TextureImporter : AssetImporter
    {
        public bool isReadable { get; set; } = true;
        public bool sRGBTexture { get; set; } = true;
        public int maxTextureSize { get; set; }
        public bool streamingMipmaps { get; set; }
        public TextureImporterPlatformSettings GetDefaultPlatformTextureSettings() => new();
    }

    public enum TextureImporterCompression { Uncompressed, Compressed, CompressedHQ, CompressedLQ }

    public sealed class TextureImporterPlatformSettings
    {
        public string name { get; set; } = "";
        public bool overridden { get; set; }
        public int maxTextureSize { get; set; } = 2048;
        public TextureImporterCompression textureCompression { get; set; } = TextureImporterCompression.Compressed;
    }

    public class ModelImporter : AssetImporter
    {
        public bool isReadable { get; set; } = true;
    }
}

namespace UnityEditor.AssetImporters
{
    [AttributeUsage(AttributeTargets.Class)]
    public sealed class ScriptedImporterAttribute(int version, string[] exts) : Attribute
    {
        public ScriptedImporterAttribute(int version, string ext) : this(version, [ext]) { }
        public ScriptedImporterAttribute(int version, string ext, int queueOffset) : this(version, [ext]) => importQueuePriority = queueOffset;
        public int version { get; } = version;
        public string[] fileExtensions { get; } = exts;
        public int importQueuePriority { get; }
        public string[]? overrideFileExtensions { get; set; }
    }

    /// <summary>Tools' way to have Unity read files of their own formats.</summary>
    public abstract class ScriptedImporter : AssetImporter
    {
        public abstract void OnImportAsset(AssetImportContext ctx);
    }

    public class AssetImportContext
    {
        internal AssetImportContext(string path) => assetPath = path;

        public string assetPath { get; }
        public Object? mainObject { get; private set; }
        public BuildTarget selectedBuildTarget => EditorUserBuildSettings.activeBuildTarget;

        public void AddObjectToAsset(string identifier, Object target) => mainObject ??= target;
        public void AddObjectToAsset(string identifier, Object target, Texture2D thumbnail) => mainObject ??= target;
        public void SetMainObject(Object target) => mainObject = target;
        public void DependsOnSourceAsset(string path) { }
        public void DependsOnSourceAsset(GUID guid) { }
        public void DependsOnArtifact(string path) { }
        public void DependsOnCustomDependency(string dependency) { }
        public void LogImportError(string message, Object? target = null) => Debug.LogError(message, target);
        public void LogImportWarning(string message, Object? target = null) => Debug.LogWarning(message, target);
    }

    public abstract class AssetImporterEditor : Editor { }
    public class ScriptedImporterEditor : AssetImporterEditor
    {
        protected void ApplyRevertGUI() { }
    }
}
