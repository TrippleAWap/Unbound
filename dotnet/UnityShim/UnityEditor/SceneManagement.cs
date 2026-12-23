using UnityEngine;
using UnityEngine.Events;
using UnityEngine.SceneManagement;

namespace UnityEditor.SceneManagement;

public enum NewSceneSetup { EmptyScene, DefaultGameObjects }
public enum NewSceneMode { Single, Additive }
public enum OpenSceneMode { Single, Additive, AdditiveWithoutLoading }

/// <summary>There is one scene, and it stays open.</summary>
public static class EditorSceneManager
{
    public delegate void NewSceneCreatedCallback(Scene scene, NewSceneSetup setup, NewSceneMode mode);
    public delegate void SceneOpenedCallback(Scene scene, OpenSceneMode mode);
    public delegate void SceneClosedCallback(Scene scene);
    public delegate void SceneSavingCallback(Scene scene, string path);
    public delegate void SceneSavedCallback(Scene scene);

    public static event NewSceneCreatedCallback? newSceneCreated { add { } remove { } }
    public static event SceneOpenedCallback? sceneOpened { add { } remove { } }
    public static event SceneClosedCallback? sceneClosed { add { } remove { } }
    public static event SceneSavingCallback? sceneSaving { add { } remove { } }
    public static event SceneSavedCallback? sceneSaved { add { } remove { } }
    public static event UnityAction<Scene, Scene>? activeSceneChangedInEditMode { add { } remove { } }

    public static Scene GetActiveScene() => SceneManager.GetActiveScene();
    public static bool IsPreviewScene(Scene scene) => false;
    public static bool IsPreviewSceneObject(UnityEngine.Object target) => false;
    public static bool MarkSceneDirty(Scene scene) => true;
    public static void MarkAllScenesDirty() { }
    public static bool SaveScene(Scene scene) => true;
    public static bool SaveOpenScenes() => true;
}

public sealed class PrefabStage
{
    private PrefabStage() { }
    public Scene scene => default;
    public GameObject? prefabContentsRoot => null;
    public string assetPath => "";
}

public static class PrefabStageUtility
{
    public static PrefabStage? GetCurrentPrefabStage() => null;
    public static PrefabStage? GetPrefabStage(GameObject target) => null;
}
