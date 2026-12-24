using UnityEngine.Experimental.Rendering;
using UnityShim.Assets;

namespace UnityEngine;

public enum RuntimePlatform { WindowsPlayer = 2, WindowsEditor = 7 }

public enum SystemLanguage { Chinese = 6, English = 10, Japanese = 22, Korean = 23, ChineseSimplified = 40, ChineseTraditional = 41, Unknown = 42 }

public static class Application
{
    public static string dataPath => VirtualFiles.ProjectRoot + "/Assets";
    public static string temporaryCachePath => VirtualFiles.ProjectRoot + "/Temp";
    public static string persistentDataPath => VirtualFiles.ProjectRoot + "/PersistentData";
    public static string unityVersion => "2022.3.22f1";
    public static bool isPlaying => false;
    public static bool isEditor => true;
    public static bool isBatchMode => true;
    public static RuntimePlatform platform => RuntimePlatform.WindowsEditor;
    public static string productName => "Avatar";
    public static string companyName => "";
    public static SystemLanguage systemLanguage => SystemLanguage.English;
    public static void OpenURL(string url) { }
}

public static class SystemInfo
{
    public static string graphicsDeviceName => "Direct3D 11";
    public static Rendering.GraphicsDeviceType graphicsDeviceType => Rendering.GraphicsDeviceType.Direct3D11;
    public static string operatingSystem => "Windows";
    public static bool supportsComputeShaders => false;
    public static int maxTextureSize => 16384;
    public static GraphicsFormat GetCompatibleFormat(GraphicsFormat format, FormatUsage usage) =>
        usage == FormatUsage.Sample ? format : GraphicsFormatUtility.Drawable(format);
    public static bool IsFormatSupported(GraphicsFormat format, FormatUsage usage) => GetCompatibleFormat(format, usage) == format;
}

public enum LogType { Error, Assert, Warning, Log, Exception }

public static class Debug
{
    /// <summary>Takes what tools log.</summary>
    public static Action<LogType, string> Sink { get; set; } = (_, _) => { };

    private static void Write(LogType type, object? message) => Sink(type, message?.ToString() ?? "Null");

    public static void Log(object? message) => Write(LogType.Log, message);
    public static void Log(object? message, Object? context) => Write(LogType.Log, message);
    public static void LogFormat(string format, params object?[] parts) => Write(LogType.Log, string.Format(format, parts));
    public static void LogWarning(object? message) => Write(LogType.Warning, message);
    public static void LogWarning(object? message, Object? context) => Write(LogType.Warning, message);
    public static void LogWarningFormat(string format, params object?[] parts) =>
        Write(LogType.Warning, string.Format(format, parts));
    public static void LogError(object? message) => Write(LogType.Error, message);
    public static void LogError(object? message, Object? context) => Write(LogType.Error, message);
    public static void LogErrorFormat(string format, params object?[] parts) =>
        Write(LogType.Error, string.Format(format, parts));
    public static void LogException(Exception exception) => Write(LogType.Exception, exception);
    public static void LogException(Exception exception, Object? context) => Write(LogType.Exception, exception);

    public static ILogger unityLogger { get; } = new Logger(new SinkHandler());

    public static void Assert(bool condition) => Assert(condition, "Assertion failed");
    public static void Assert(bool condition, object? message)
    {
        if (!condition)
            Write(LogType.Assert, message);
    }
}

public static class Resources
{
    public static T[] FindObjectsOfTypeAll<T>() where T : Object => [];
    public static Object[] FindObjectsOfTypeAll(Type type) => [];
    public static T? Load<T>(string path) where T : Object => Load(path, typeof(T)) as T;
    public static Object? Load(string path) => Load(path, typeof(Object));

    public static Object? Load(string path, Type type)
    {
        var wanted = $"/Resources/{path}.";
        var file = AssetStore.AllPaths().FirstOrDefault(p => ("/" + p).Contains(wanted, StringComparison.OrdinalIgnoreCase));
        var found = file is null ? null : AssetStore.LoadPath(file)?.MainObject;
        return type.IsInstanceOfType(found) ? found : null;
    }

    public static void UnloadUnusedAssets() { }
}

public static class Random
{
    private static System.Random source = new(0);
    public static float value => source.NextSingle();
    public static int Range(int min, int max) => min >= max ? min : source.Next(min, max);
    public static float Range(float min, float max) => min + (max - min) * value;
    public static void InitState(int seed) => source = new(seed);
}

public static class Time
{
    private static readonly System.Diagnostics.Stopwatch Clock = System.Diagnostics.Stopwatch.StartNew();
    public static float realtimeSinceStartup => (float)Clock.Elapsed.TotalSeconds;
    public static float time => realtimeSinceStartup;
    public static int frameCount => 1;
}
