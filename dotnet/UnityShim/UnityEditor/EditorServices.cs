using System.Reflection;
using System.Text.RegularExpressions;
using UnityEngine;
using UnityShim.Assets;
using Object = UnityEngine.Object;

namespace UnityEditor;

/// <summary>Questions are answered with their second choice, as nobody is there to read them.</summary>
public enum TextureCompressionQuality { Fast = 0, Normal = 50, Best = 100 }

public static class EditorUtility
{
    public static Object? InstanceIDToObject(int id) => Object.OfInstanceID(id);

    public static bool DisplayDialog(string title, string message, string ok, string cancel) => Ask(title, message);
    public static bool DisplayDialog(string title, string message, string ok) => Ask(title, message);
    public static int DisplayDialogComplex(string title, string message, string ok, string cancel, string alt)
    {
        Ask(title, message);
        return 1;
    }

    private static bool Ask(string title, string message)
    {
        Debug.Log($"{title}: {message}");
        return false;
    }

    public static void DisplayProgressBar(string title, string info, float progress) { }
    public static bool DisplayCancelableProgressBar(string title, string info, float progress) => false;
    public static void ClearProgressBar() { }
    public static void SetDirty(Object target) => target.MarkDirty();
    public static int GetDirtyCount(Object target) => target.DirtyCount;
    public static bool scriptCompilationFailed => false;
    public static GameObject CreateGameObjectWithHideFlags(string name, HideFlags flags, params Type[] components) =>
        new(name, components) { hideFlags = flags };
    public static bool IsDirty(Object target) => target.File?.IsDirty == true;
    public static bool IsPersistent(Object target) =>
        target.File is not null && target.File != UnityEngine.SceneManagement.SceneManager.Scene;

    public static void CopySerialized(Object from, Object to)
    {
        (from as IScript)?.WriteFields();
        Cloning.FindTargets(from.Node, from);
        to.Node.Entries.Clear();
        to.Node.Entries.AddRange(from.Node.Clone().Entries);
        (to as Material)?.ForgetProperties();
        if (from is AnimationClip original)
            (to as AnimationClip)?.IsCopyOf(original);
        (to as IScript)?.ReadFields();
        to.MarkDirty();
    }
    public static void CopySerializedIfDifferent(Object from, Object to)
    {
        if (from != to)
            CopySerialized(from, to);
    }

    public static void CompressTexture(Texture2D texture, TextureFormat format, TextureCompressionQuality quality) => texture.Compress(format);
    public static void CompressTexture(Texture2D texture, TextureFormat format, int quality) => texture.Compress(format);

    /// <summary>1 or 0, or -1 for what can't be switched off.</summary>
    public static int GetObjectEnabled(Object target) => target is null ? -1 : target.Node.Int("m_Enabled", -1);
    public static void SetObjectEnabled(Object target, bool enabled) =>
        target.SetField("m_Enabled", UnityShim.Yaml.YamlNode.Scalar(enabled));
}

/// <summary>Settings last as long as the run.</summary>
internal static class Settings
{
    public static readonly Dictionary<string, object> Values = new(StringComparer.Ordinal);
    public static T Get<T>(string key, T otherwise) where T : notnull =>
        Values.TryGetValue(key, out var value) && value is T typed ? typed : otherwise;
}

public static class EditorPrefs
{
    public static bool HasKey(string key) => Settings.Values.ContainsKey(key);
    public static void DeleteKey(string key) => Settings.Values.Remove(key);
    public static bool GetBool(string key) => GetBool(key, false);
    public static bool GetBool(string key, bool otherwise) => Settings.Get(key, otherwise);
    public static void SetBool(string key, bool value) => Settings.Values[key] = value;
    public static int GetInt(string key) => GetInt(key, 0);
    public static int GetInt(string key, int otherwise) => Settings.Get(key, otherwise);
    public static void SetInt(string key, int value) => Settings.Values[key] = value;
    public static float GetFloat(string key, float otherwise) => Settings.Get(key, otherwise);
    public static void SetFloat(string key, float value) => Settings.Values[key] = value;
    public static string GetString(string key) => GetString(key, "");
    public static string GetString(string key, string otherwise) => Settings.Get(key, otherwise);
    public static void SetString(string key, string value) => Settings.Values[key] = value;
}

public static class SessionState
{
    public static bool GetBool(string key, bool otherwise) => Settings.Get(key, otherwise);
    public static void SetBool(string key, bool value) => Settings.Values[key] = value;
    public static void EraseBool(string key) => Settings.Values.Remove(key);
    public static int GetInt(string key, int otherwise) => Settings.Get(key, otherwise);
    public static void SetInt(string key, int value) => Settings.Values[key] = value;
    public static string GetString(string key, string otherwise) => Settings.Get(key, otherwise);
    public static void SetString(string key, string value) => Settings.Values[key] = value;
}

/// <summary>Settings of a tool, as they are before anyone changed them.</summary>
public class ScriptableSingleton<T> : ScriptableObject where T : ScriptableObject
{
    private static T? made;
    public static T instance => made ??= CreateInstance<T>();
    protected virtual void Save(bool saveAsText) { }
    protected static string GetFilePath() => "";
}

public sealed class FilePathAttribute(string relativePath, FilePathAttribute.Location location) : Attribute
{
    public enum Location { PreferencesFolder, ProjectFolder }
    internal (string, Location) Place { get; } = (relativePath, location);
}

public enum PlayModeStateChange { EnteredEditMode, ExitingEditMode, EnteredPlayMode, ExitingPlayMode }

public static class EditorApplication
{
    public delegate void CallbackFunction();

    /// <summary>Raised once, before the avatar is built.</summary>
    public static CallbackFunction? update { get; set; }
    public static CallbackFunction? delayCall { get; set; }
    public delegate void HierarchyWindowItemCallback(int instanceID, Rect selectionRect);
    public static HierarchyWindowItemCallback? hierarchyWindowItemOnGUI { get; set; }
    public static event Action? hierarchyChanged { add { } remove { } }
    public static event Action? projectChanged { add { } remove { } }
    public static event Action? quitting { add { } remove { } }
    public static event Action<PlayModeStateChange>? playModeStateChanged { add { } remove { } }

    public static bool isPlaying => false;
    public static bool isPaused { get; set; }
    public static bool isPlayingOrWillChangePlaymode => false;
    public static bool isCompiling => false;
    public static bool isUpdating => false;
    public static bool isFocused => false;
    public static event Action<bool>? focusChanged { add { } remove { } }
    public static void Exit(int code) => throw new UnityShim.MissingApiException("tools can't close the editor");
    public static void QueuePlayerLoopUpdate() { }
    public static void RepaintHierarchyWindow() { }
    public static double timeSinceStartup => Time.realtimeSinceStartup;
    public static string applicationContentsPath => VirtualFiles.ProjectRoot + "/Editor";
}

public static class Selection
{
    public static Object[] objects { get; set; } = [];
    public static Object? activeObject
    {
        get => objects.FirstOrDefault();
        set => objects = value is null ? [] : [value];
    }
    public static GameObject? activeGameObject
    {
        get => activeObject as GameObject;
        set => activeObject = value;
    }
    public static Transform? activeTransform => activeGameObject?.transform;
    public static event Action? selectionChanged { add { } remove { } }
    public static GameObject[] gameObjects => objects.OfType<GameObject>().ToArray();
    public static string[] assetGUIDs => [];
}

public static class Undo
{
    public static void RecordObject(Object target, string name) => target.MarkDirty();
    public static void RecordObjects(Object[] targets, string name) => Array.ForEach(targets, t => t.MarkDirty());
    public static void RegisterCompleteObjectUndo(Object target, string name) => target.MarkDirty();
    public static void RegisterFullObjectHierarchyUndo(Object target, string name) => target.MarkDirty();
    public static void SetTransformParent(Transform target, Transform? parent, string name) => target.SetParent(parent);
    public static void SetCurrentGroupName(string name) { }
    public static int GetCurrentGroup() => 0;
    public static string GetCurrentGroupName() => "";
    public static void IncrementCurrentGroup() { }
    public static void CollapseUndoOperations(int group) { }
    public static event Action? undoRedoPerformed { add { } remove { } }
    public static void RegisterCreatedObjectUndo(Object target, string name) { }
    public static void DestroyObjectImmediate(Object target) => Object.DestroyImmediate(target);
    public static T AddComponent<T>(GameObject target) where T : Component => target.AddComponent<T>();
}

public static class PlayerSettings
{
    public static ColorSpace colorSpace => ColorSpace.Linear;
    public static string companyName => Application.companyName;
    public static string productName => Application.productName;
    public static bool GetVirtualTexturingSupportEnabled() => false;
    public static bool stripUnusedMeshComponents { get; set; }
    public static bool legacyClampBlendShapeWeights { get; set; }
    public static string GetScriptingDefineSymbolsForGroup(BuildTargetGroup group) => "";
    public static ApiCompatibilityLevel GetApiCompatibilityLevel(BuildTargetGroup group) => ApiCompatibilityLevel.NET_Standard;
    public static void SetApiCompatibilityLevel(BuildTargetGroup group, ApiCompatibilityLevel level) { }
}

public enum ApiCompatibilityLevel { NET_2_0 = 1, NET_2_0_Subset, NET_4_6, NET_Standard = 6 }

public enum BuildTarget { NoTarget = -2, StandaloneOSX = 2, StandaloneWindows = 5, iOS = 9, Android = 13, StandaloneWindows64 = 19, StandaloneLinux64 = 24 }
public enum BuildTargetGroup { Unknown, Standalone, iOS = 4, Android = 7 }

public static class EditorUserBuildSettings
{
    public static BuildTarget activeBuildTarget => BuildTarget.StandaloneWindows64;
    public static BuildTargetGroup selectedBuildTargetGroup { get; set; } = BuildTargetGroup.Standalone;
}

public static class EditorSettings
{
    public static bool enterPlayModeOptionsEnabled { get; set; }
    public static EnterPlayModeOptions enterPlayModeOptions { get; set; }
}

[Flags]
public enum EnterPlayModeOptions { None, DisableDomainReload, DisableSceneReload, DisableSceneBackupUnlessDirty = 4 }

/// <summary>The passes of a shader.</summary>
public sealed class ShaderData
{
    private readonly IReadOnlyList<string[]> subShaders;
    internal ShaderData(Shader shader) => subShaders = shader.Source.SubShaders;

    public int SubshaderCount => subShaders.Count;
    public int SerializedSubshaderCount => subShaders.Count;
    public Subshader GetSubshader(int index) => new(subShaders[index]);
    public Subshader GetSerializedSubshader(int index) => new(subShaders[index]);

    public sealed class Subshader
    {
        private readonly string[] passes;
        internal Subshader(string[] passes) => this.passes = passes;
        public int PassCount => passes.Length;
        public Pass GetPass(int index) => new(passes[index]);
    }

    public sealed class Pass
    {
        internal Pass(string name) => Name = name;
        public string Name { get; }
    }
}

public readonly struct ShaderMessage
{
    public Rendering.ShaderCompilerMessageSeverity severity => default;
    public string message => "";
    public string file => "";
    public int line => 0;
}

public struct ShaderInfo
{
    public string name { get; internal set; }
    public readonly bool supported => true;
    public readonly bool hasErrors => false;
}

public static class ShaderUtil
{
    public static bool allowAsyncCompilation { get; set; }
    public static void RegisterShader(Shader shader) { }
    public static Shader CreateShaderAsset(string source) => Shader.FromSource(source);
    public static Shader CreateShaderAsset(string source, bool compileInitialShaderVariants) => Shader.FromSource(source);
    public static Shader CreateShaderAsset(AssetImporters.AssetImportContext context, string source, bool compileInitialShaderVariants) =>
        Shader.FromSource(source);
    public enum ShaderPropertyType { Color, Vector, Float, Range, TexEnv, Int }

    public static ShaderData GetShaderData(Shader shader) => new(shader);
    /// <summary>Shaders are compiled when the avatar is built, which tells what is wrong with them.</summary>
    public static void CompilePass(Material material, int pass, bool forceSync = false) { }
    public static bool anythingCompiling => false;
    public static bool ShaderHasError(Shader shader) => false;
    public static ShaderMessage[] GetShaderMessages(Shader shader) => [];
    public static ShaderInfo[] GetAllShaderInfo() =>
        AssetStore.AllPaths().Where(p => p.EndsWith(".shader", StringComparison.OrdinalIgnoreCase))
            .Select(p => new ShaderInfo { name = ShaderSource.NameIn(VirtualFiles.ReadText(p)) ?? "" }).ToArray();
    public static int GetPropertyCount(Shader shader) => shader.GetPropertyCount();
    public static string GetPropertyName(Shader shader, int index) => shader.GetPropertyName(index);
    public static string GetPropertyDescription(Shader shader, int index) => shader.GetPropertyDescription(index);
    public static ShaderPropertyType GetPropertyType(Shader shader, int index) => (ShaderPropertyType)shader.GetPropertyType(index);
}

public static partial class ObjectNames
{
    [GeneratedRegex("(?<=[a-z0-9])(?=[A-Z])")]
    private static partial Regex WordStart();

    public static string NicifyVariableName(string name)
    {
        var bare = name.StartsWith("m_", StringComparison.Ordinal) ? name[2..] : name.TrimStart('_');
        return bare.Length == 0 ? "" : char.ToUpperInvariant(bare[0]) + WordStart().Replace(bare[1..], " ");
    }
}

public static class TypeCache
{
    private static readonly string? ShimName = typeof(Object).Assembly.GetName().Name;

    private static IEnumerable<Type> Types => AppDomain.CurrentDomain.GetAssemblies()
        .Where(a => a == typeof(Object).Assembly || a.GetReferencedAssemblies().Any(r => r.Name == ShimName))
        .SelectMany(TypesOf);

    private static Type[] TypesOf(Assembly assembly)
    {
        try
        {
            return assembly.GetTypes();
        }
        catch (ReflectionTypeLoadException e)
        {
            return e.Types.OfType<Type>().ToArray();
        }
    }

    public static IList<Type> GetTypesDerivedFrom<T>() => GetTypesDerivedFrom(typeof(T));
    public static IList<Type> GetTypesDerivedFrom(Type parent) =>
        Types.Where(t => t != parent && parent.IsAssignableFrom(t)).ToList();
    public static IList<Type> GetTypesWithAttribute<T>() where T : Attribute => GetTypesWithAttribute(typeof(T));
    public static IList<Type> GetTypesWithAttribute(Type attribute) => Types.Where(t => t.IsDefined(attribute)).ToList();
    public static IList<MethodInfo> GetMethodsWithAttribute<T>() where T : Attribute =>
        Types.SelectMany(t => t.GetMethods(BindingFlags.Static | BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic))
            .Where(m => m.IsDefined(typeof(T))).ToList();
}

public sealed class InitializeOnLoadAttribute : Attribute { }
public sealed class InitializeOnLoadMethodAttribute : Attribute { }
public sealed class CanEditMultipleObjects : Attribute { }

public sealed class CustomEditor(Type type, bool editorForChildClasses) : Attribute
{
    public CustomEditor(Type type) : this(type, false) { }
    public Type Type { get; } = type;
    public bool EditsChildren { get; } = editorForChildClasses;
}

public sealed class CustomPropertyDrawer(Type type, bool useForChildren) : Attribute
{
    public CustomPropertyDrawer(Type type) : this(type, false) { }
    public Type Type { get; } = type;
    public bool DrawsChildren { get; } = useForChildren;
}

[AttributeUsage(AttributeTargets.Method, AllowMultiple = true)]
public sealed class MenuItem(string itemName, bool isValidateFunction, int priority) : Attribute
{
    public MenuItem(string itemName) : this(itemName, false, 1000) { }
    public MenuItem(string itemName, bool isValidateFunction) : this(itemName, isValidateFunction, 1000) { }
    public string menuItem = itemName;
    public bool validate = isValidateFunction;
    public int priority = priority;
}

public class AssetPostprocessor
{
    public string assetPath { get; internal set; } = "";
    public AssetImporter? assetImporter => AssetImporter.GetAtPath(assetPath);
}
