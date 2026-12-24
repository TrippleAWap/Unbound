using UnityEngine;
using UnityShim.Assets;
using Object = UnityEngine.Object;

namespace UnityEditor;

public enum PrefabUnpackMode { OutermostRoot, Completely }
public enum InteractionMode { AutomatedAction, UserAction }
public enum PrefabAssetType { NotAPrefab, Regular, Model, Variant, MissingAsset }
public enum PrefabInstanceStatus { NotAPrefab, Connected, MissingAsset }

public sealed class PropertyModification
{
    public Object? target { get; set; }
    public string propertyPath { get; set; } = "";
    public string value { get; set; } = "";
    public Object? objectReference { get; set; }
}

/// <summary>Avatars arrive with their prefabs unpacked, so nothing in the scene is part of one.</summary>
public static class PrefabUtility
{
    public static bool IsPartOfAnyPrefab(Object target) => IsPartOfPrefabAsset(target);
    public static bool IsPartOfPrefabAsset(Object target) =>
        EditorUtility.IsPersistent(target) && target.File?.Path.EndsWith(".prefab", StringComparison.OrdinalIgnoreCase) == true;
    public static bool IsPartOfPrefabInstance(Object target) => false;
    public static bool IsPartOfModelPrefab(Object target) => false;
    public static bool IsPartOfVariantPrefab(Object target) => false;
    public static bool IsPartOfImmutablePrefab(Object target) => false;
    public static bool IsPartOfPrefabThatCanBeAppliedTo(Object target) => false;
    public static bool IsAnyPrefabInstanceRoot(GameObject target) => false;
    public static bool IsOutermostPrefabInstanceRoot(GameObject target) => false;
    public static bool IsPrefabAssetMissing(Object target) => false;
    public static bool IsAddedGameObjectOverride(GameObject target) => false;
    public static bool IsAddedComponentOverride(Object target) => false;
    public static PrefabAssetType GetPrefabAssetType(Object target) =>
        IsPartOfPrefabAsset(target) ? PrefabAssetType.Regular : PrefabAssetType.NotAPrefab;
    public static PrefabInstanceStatus GetPrefabInstanceStatus(Object target) => PrefabInstanceStatus.NotAPrefab;
    public static T? GetCorrespondingObjectFromSource<T>(T target) where T : Object => null;
    public static T? GetCorrespondingObjectFromOriginalSource<T>(T target) where T : Object => null;
    public static T? GetCorrespondingObjectFromSourceAtPath<T>(T target, string path) where T : Object => null;
    public static GameObject? GetNearestPrefabInstanceRoot(Object target) => null;
    public static GameObject? GetOutermostPrefabInstanceRoot(Object target) => null;
    public static string GetPrefabAssetPathOfNearestInstanceRoot(Object target) => "";
    public static PropertyModification[]? GetPropertyModifications(Object target) => null;
    public static void SetPropertyModifications(Object target, PropertyModification[] modifications) { }
    public static void RecordPrefabInstancePropertyModifications(Object target) => target.MarkDirty();
    public static void RevertPropertyOverride(SerializedProperty property, InteractionMode mode) { }
    public static void UnpackPrefabInstance(GameObject target, PrefabUnpackMode mode, InteractionMode interaction) { }

    public static void RevertObjectOverride(Object target, InteractionMode mode) { }

    public static GameObject SavePrefabAsset(GameObject asset)
    {
        asset.MarkDirty();
        return asset;
    }

    public static GameObject? LoadPrefabContents(string path) => AssetDatabase.LoadMainAssetAtPath(path) as GameObject;
    public static void UnloadPrefabContents(GameObject root) { }

    public static Object InstantiatePrefab(Object original) => Object.Instantiate(original);
    public static Object InstantiatePrefab(Object original, Transform parent) => Object.Instantiate(original, parent);
}

public static class GameObjectUtility
{
    public static int GetMonoBehavioursWithMissingScriptCount(GameObject target) => Missing(target).Length;

    /// <summary>These may be another tool's, whose code just isn't installed here, so only those with
    /// no script at all go.</summary>
    public static int RemoveMonoBehavioursWithMissingScript(GameObject target)
    {
        var missing = Missing(target);
        Array.ForEach(missing, Object.DestroyImmediate);
        return missing.Length;
    }

    private static MonoBehaviour[] Missing(GameObject target) =>
        target.GetComponents<MonoBehaviour>()
            .Where(b => b.GetType() == typeof(MonoBehaviour) && Scripts.HasNoScript(b.Node)).ToArray();

    public static StaticEditorFlags GetStaticEditorFlags(GameObject target) => (StaticEditorFlags)target.Node.Int("m_StaticEditorFlags");
    public static void SetStaticEditorFlags(GameObject target, StaticEditorFlags flags) =>
        target.SetField("m_StaticEditorFlags", UnityShim.Yaml.YamlNode.Scalar((int)flags));

    public static string GetUniqueNameForSibling(Transform? parent, string name)
    {
        var unique = name;
        for (var i = 1; parent != null && parent.Cast<Transform>().Any(c => c.name == unique); i++)
            unique = $"{name} ({i})";
        return unique;
    }
}

[Flags]
public enum StaticEditorFlags
{
    ContributeGI = 1, OccluderStatic = 2, BatchingStatic = 4, NavigationStatic = 8, OccludeeStatic = 16,
    OffMeshLinkGeneration = 32, ReflectionProbeStatic = 64,
}
