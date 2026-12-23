using UnityShim.Assets;

namespace UnityEngine.SceneManagement;

public struct Scene
{
    public string name => "Avatar";
    public string path => SceneManager.Scene.Path;
    public bool isLoaded => true;
    public bool IsValid() => true;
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
    public static Scene GetActiveScene() => default;
    public static Scene GetSceneAt(int index) => default;
}
