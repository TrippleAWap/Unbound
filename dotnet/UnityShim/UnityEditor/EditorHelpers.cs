using System.Reflection;
using UnityEngine;
using UnityShim.Assets;

namespace UnityEditor;

public static class ArrayUtility
{
    public static void Add<T>(ref T[] array, T item) => array = [.. array, item];
    public static void AddRange<T>(ref T[] array, T[] items) => array = [.. array, .. items];
    public static void Insert<T>(ref T[] array, int index, T item) => array = [.. array[..index], item, .. array[index..]];
    public static void RemoveAt<T>(ref T[] array, int index) => array = [.. array[..index], .. array[(index + 1)..]];
    public static void Remove<T>(ref T[] array, T item)
    {
        if (IndexOf(array, item) is >= 0 and var index)
            RemoveAt(ref array, index);
    }
    public static int IndexOf<T>(T[] array, T item) => Array.IndexOf(array, item);
    public static bool Contains<T>(T[] array, T item) => IndexOf(array, item) >= 0;
    public static void Clear<T>(ref T[] array) => array = [];
}

public static class FileUtil
{
    public static bool DeleteFileOrDirectory(string path) => AssetDatabase.DeleteAsset(path);
    public static string GetUniqueTempPathInProject() => $"Temp/{Guid.NewGuid():N}";
    public static string GetProjectRelativePath(string path) => VirtualFiles.Normalize(path);
}

/// <summary>Nobody sees the menus, but tools keep settings in their check marks.</summary>
public static class Menu
{
    private static readonly HashSet<string> Checked = new(StringComparer.Ordinal);
    public static void SetChecked(string path, bool isChecked) => _ = isChecked ? Checked.Add(path) : Checked.Remove(path);
    public static bool GetChecked(string path) => Checked.Contains(path);
}

public static class EditorMaterialUtility
{
    private static bool disableApplyMaterialPropertyDrawers { get; set; }
    internal static bool AreDrawersOff => disableApplyMaterialPropertyDrawers;
    public static void ResetDefaultTextures(Material material, Shader shader, bool overrideSetTextures) { }
}

/// <summary>Never raised: editors use it to follow what the user does.</summary>
public static class ObjectChangeEvents
{
    public delegate void ObjectChangeEventsHandler(ref ObjectChangeEventStream stream);
    public static event ObjectChangeEventsHandler? changesPublished { add { } remove { } }
}

public enum ObjectChangeKind { None, ChangeScene, CreateGameObjectHierarchy, ChangeGameObjectStructureHierarchy, ChangeGameObjectStructure, ChangeGameObjectParent, ChangeGameObjectOrComponentProperties, DestroyGameObjectHierarchy, CreateAssetObject, DestroyAssetObject, ChangeAssetObjectProperties, UpdatePrefabInstances }

public readonly struct ChangeGameObjectOrComponentPropertiesEventArgs
{
    public int instanceId => 0;
}

public readonly struct ObjectChangeEventStream
{
    public int length => 0;
    public ObjectChangeKind GetEventType(int index) => throw new ArgumentOutOfRangeException(nameof(index));
    public void GetChangeGameObjectOrComponentPropertiesEvent(int index, out ChangeGameObjectOrComponentPropertiesEventArgs data) =>
        throw new ArgumentOutOfRangeException(nameof(index));
}

public static class SceneHierarchyHooks
{
    public static event Action<GenericMenu, GameObject>? addItemsToGameObjectContextMenu { add { } remove { } }
}

public static class AnimationMode
{
    public static bool InAnimationMode() => false;
}

public class SceneAsset : UnityEngine.Object { }

/// <summary>There is no window that shows the avatar.</summary>
public class SceneView : EditorWindow
{
    public static SceneView? lastActiveSceneView => null;
    public static SceneView? currentDrawingSceneView => null;
    public static System.Collections.ArrayList sceneViews { get; } = [];
    public static event Action<SceneView>? duringSceneGui { add { } remove { } }
    public static event Action<SceneView>? beforeSceneGui { add { } remove { } }
    public static void RepaintAll() { }
    public bool drawGizmos { get; set; }
}

public sealed class SceneVisibilityManager
{
    public static SceneVisibilityManager instance { get; } = new();
    public static event Action? visibilityChanged { add { } remove { } }
    public static event Action? pickingChanged { add { } remove { } }
    public bool IsHidden(GameObject target, bool includeDescendants = false) => false;
    public bool IsPickingDisabled(GameObject target, bool includeDescendants = false) => false;
    public void DisablePicking(GameObject target, bool includeDescendants) { }
    public void Hide(GameObject target, bool includeDescendants) { }
}

/// <summary>Finds the inspectors tools have for their classes; some of those hold build steps too.</summary>
internal static class CustomEditors
{
    public static Type For(Type target)
    {
        var all = TypeCache.GetTypesDerivedFrom<Editor>().Where(t => !t.IsAbstract)
            .SelectMany(t => t.GetCustomAttributes<CustomEditor>().Select(a => (Editor: t, Edits: a))).ToList();
        for (var type = target; type is not null; type = type.BaseType)
            if (all.Find(e => e.Edits.Type == type && (type == target || e.Edits.EditsChildren)).Editor is { } found)
                return found;
        return typeof(Editor);
    }
}
