using System.Reflection;
using System.Runtime.CompilerServices;
using UnityEditor;
using UnityEngine;
using Object = UnityEngine.Object;

namespace UnboundTools;

/// <summary>Runs what the VRChat SDK runs on an avatar right before it is built.</summary>
internal static class BuildHooks
{
    /// <summary>A moment of the build at which the SDK calls every tool that has <paramref name="Method"/>.</summary>
    private sealed record Stage(string Contract, string Method, Func<Type, object> Argument);

    private const string Callbacks = "VRC.SDKBase.Editor.BuildPipeline.";

    private sealed record Hook(object Tool, int Order, MethodInfo Run)
    {
        public string Name => Tool.GetType().FullName ?? Tool.GetType().Name;
    }

    public static void Run(GameObject avatar, IReadOnlyList<Assembly> tools, List<string> failures, Action<string> note)
    {
        Stage[] stages =
        [
            new("IVRCSDKBuildRequestedCallback", "OnBuildRequested", buildType => Enum.Parse(buildType, "Avatar")),
            new("IVRCSDKPreprocessAvatarCallback", "OnPreprocessAvatar", _ => avatar),
        ];
        var types = tools.SelectMany(ToolLoader.LoadableTypes).ToList();
        Initialize(types, note);
        Tick(note);
        foreach (var stage in stages)
            foreach (var hook in Find(types, stage, failures).OrderBy(h => h.Order))
                Run(hook, stage, failures, note);
        RemoveEditorOnly(avatar);
    }

    /// <summary>The editor's first tick, when tools do what had to wait until everything was loaded.</summary>
    private static void Tick(Action<string> note)
    {
        var waiting = new[] { EditorApplication.delayCall, EditorApplication.update };
        EditorApplication.delayCall = null;
        foreach (var call in waiting.SelectMany(w => w?.GetInvocationList() ?? []))
        {
            try
            {
                ((EditorApplication.CallbackFunction)call)();
            }
            catch (Exception e)
            {
                note($"{call.Method.DeclaringType?.FullName} failed on the first tick: {e.GetBaseException().Message}");
            }
        }
    }

    private static void RemoveEditorOnly(GameObject avatar)
    {
        foreach (var component in avatar.GetComponentsInChildren<Component>(true))
            if (component.GetType().GetInterface("VRC.SDKBase.IEditorOnly") is not null)
                Object.DestroyImmediate(component);
    }

    private static void Run(Hook hook, Stage stage, List<string> failures, Action<string> note)
    {
        note($"running {hook.Name}.{stage.Method}");
        try
        {
            if (hook.Run.Invoke(hook.Tool, [stage.Argument(hook.Run.GetParameters()[0].ParameterType)]) is false)
                failures.Add($"{hook.Name} stopped the build");
        }
        catch (TargetInvocationException e)
        {
            failures.Add($"{hook.Name} failed: {e.InnerException?.GetBaseException().Message}");
            note($"{hook.Name}: {e.InnerException}");
        }
    }

    private static IEnumerable<Hook> Find(List<Type> types, Stage stage, List<string> failures)
    {
        foreach (var type in types.Where(t => !t.IsAbstract && !t.ContainsGenericParameters))
        {
            if (type.GetInterface(Callbacks + stage.Contract) is not { } contract)
                continue;
            Hook? hook = null;
            try
            {
                var tool = Activator.CreateInstance(type, nonPublic: true)!;
                var order = contract.GetInterfaces().Append(contract)
                    .Select(i => i.GetProperty("callbackOrder")).OfType<PropertyInfo>().First();
                hook = new(tool, (int)order.GetValue(tool)!, contract.GetMethods().First(m => m.Name == stage.Method && !m.GetParameters()[0].ParameterType.IsArray));
            }
            catch (Exception e) when (e is TargetInvocationException or MissingMethodException)
            {
                failures.Add($"{type.FullName} could not be started: {e.GetBaseException().Message}");
            }
            if (hook is not null)
                yield return hook;
        }
    }

    /// <summary>What Unity does as it loads scripts. Much of it sets up windows, so failing is common
    /// and only noted.</summary>
    private static void Initialize(List<Type> types, Action<string> note)
    {
        const BindingFlags Static = BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.DeclaredOnly;
        foreach (var type in types.Where(t => !t.ContainsGenericParameters))
        {
            try
            {
                if (type.IsDefined(typeof(InitializeOnLoadAttribute)))
                    RuntimeHelpers.RunClassConstructor(type.TypeHandle);
                foreach (var method in type.GetMethods(Static).Where(m => m.IsDefined(typeof(InitializeOnLoadMethodAttribute))))
                    method.Invoke(null, null);
            }
            catch (Exception e) when (e is TypeInitializationException or TargetInvocationException)
            {
                note($"{type.FullName} did not initialize: {e.GetBaseException().Message}");
            }
        }
    }
}
