using UnityShim.Assets;

namespace UnityEngine.SceneManagement;

/// <summary>The avatar's scene, or none.</summary>
public struct Scene : IEquatable<Scene>
{
    public int handle { get; internal init; }
    public string name => IsValid() ? "Avatar" : "";
    public string path => IsValid() ? SceneManager.Scene.Path : "";
    public bool isLoaded => IsValid();
    public bool isDirty => false;
    public bool isSubScene { get; set; }
    public readonly bool IsValid() => handle != 0;
    public readonly bool Equals(Scene other) => handle == other.handle;
    public override readonly bool Equals(object? other) => other is Scene scene && Equals(scene);
    public override readonly int GetHashCode() => handle;
    public static bool operator ==(Scene a, Scene b) => a.Equals(b);
    public static bool operator !=(Scene a, Scene b) => !a.Equals(b);
    public int rootCount => GetRootGameObjects().Length;
    public GameObject[] GetRootGameObjects() =>
        SceneManager.Scene.Objects.OfType<Transform>().Where(t => t.parent == null).Select(t => t.gameObject).ToArray();
}

public static class SceneManager
{
    private static AssetFile? scene;

    /// <summary>The file the avatar is in. New objects go into it.</summary>
    public static AssetFile Scene
    {
        get => scene ??= AssetFile.Create("", "Assets/Scene.unity");
        set => scene = value;
    }

    public static int sceneCount => 1;
    public static Scene GetActiveScene() => new() { handle = 1 };
    public static Scene GetSceneAt(int index) => GetActiveScene();
    public static Scene GetSceneByName(string name) => name == GetActiveScene().name ? GetActiveScene() : default;
    public static bool SetActiveScene(Scene scene) => scene.IsValid();
    public static void MoveGameObjectToScene(GameObject target, Scene scene) { }
}
