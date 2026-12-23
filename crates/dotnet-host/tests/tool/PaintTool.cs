using UnityEditor;
using UnityEngine;
using VRC.SDKBase.Editor.BuildPipeline;

public class PaintTool : IVRCSDKPreprocessAvatarCallback
{
    public int callbackOrder => 1;

    public bool OnPreprocessAvatar(GameObject avatar)
    {
        foreach (var renderer in avatar.GetComponentsInChildren<MeshRenderer>(true))
        {
            var painted = Object.Instantiate(renderer.sharedMaterial);
            painted.SetColor("_Color", Color.green);
            AssetDatabase.CreateAsset(painted, "Assets/Painted/" + renderer.name + ".mat");
            renderer.sharedMaterial = painted;
        }
        new GameObject("Added").transform.SetParent(avatar.transform, false);
        return true;
    }
}

public class ToolForMoreThanTheShimHas : IVRCSDKPreprocessAvatarCallback
{
    public int callbackOrder => 2;

    public bool OnPreprocessAvatar(GameObject avatar)
    {
        Lightmapping.Bake();
        return true;
    }
}
