using System.Reflection;
using System.Runtime.ExceptionServices;
using UnityEditor;
using UnityEngine;
using UnityShim.Yaml;
using Object = UnityEngine.Object;

namespace UnityShim.Assets;

/// <summary>An object whose fields are those of a C# class, kept in its YAML.</summary>
internal interface IScript
{
    void ReadFields();
    /// <summary>Tells whether anything changed.</summary>
    bool WriteFields();
}

/// <summary>The tools' component classes and the assets that stand for them.</summary>
public static class Scripts
{
    private static readonly Dictionary<(string Guid, long Id), Type> Types = [];
    private static readonly Dictionary<Type, (string Guid, long Id)> Assets = [];

    /// <summary>Loads the tools' library with a GUID and registers its classes, if there is such a library.</summary>
    public static Action<string> LoadLibrary { private get; set; } = _ => { };

    public static void Register(string guid, long fileId, Type type)
    {
        Types[(guid, fileId)] = type;
        Assets.TryAdd(type, (guid, fileId));
    }

    /// <summary>The class a reference to a script stands for, if it is one of the tools'.</summary>
    internal static Type? TypeOf(YamlNode? script) => TypeOf(script?.String("guid") ?? "", script?.Long("fileID") ?? 0);
    internal static Type? TypeOf(string guid, long fileId)
    {
        if (!Types.ContainsKey((guid, fileId)))
            LoadLibrary(guid);
        return Types.GetValueOrDefault((guid, fileId));
    }

    internal static bool HasNoScript(YamlNode body) =>
        body.Find("m_Script") is not { } script || (script.Target is not Object && script.Long("fileID") == 0);

    /// <summary>The asset that stands for a class of the tools.</summary>
    internal static MonoScript? AssetOf(Type type) =>
        Assets.TryGetValue(type, out var asset)
            ? AssetStore.Load(asset.Guid)?.Find(asset.Id, typeof(MonoScript)) as MonoScript
            : null;

    internal static Type TypeOfObject(YamlNode body)
    {
        if (TypeOf(body.Find("m_Script")) is { } type)
            return type;
        var isComponent = body.Find("m_GameObject")?.Long("fileID") is not (null or 0);
        return isComponent ? typeof(MonoBehaviour) : typeof(ScriptableObject);
    }

    internal static YamlNode ReferenceTo(Type type)
    {
        var reference = YamlNode.Map(isInline: true);
        if (!Assets.TryGetValue(type, out var asset))
        {
            reference.Add("fileID", YamlNode.Scalar(0));
            return reference;
        }
        reference.Add("fileID", YamlNode.Scalar(asset.Id));
        reference.Add("guid", YamlNode.Scalar(asset.Guid));
        reference.Add("type", YamlNode.Scalar(3));
        return reference;
    }

    internal static Object Construct(Type type)
    {
        const BindingFlags Any = BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic;
        try
        {
            return (Object)Activator.CreateInstance(type, Any, null, null, null)!;
        }
        catch (TargetInvocationException e) when (e.InnerException is not null)
        {
            ExceptionDispatchInfo.Throw(e.InnerException);
            throw;
        }
    }
}
