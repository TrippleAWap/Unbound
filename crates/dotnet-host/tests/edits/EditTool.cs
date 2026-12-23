using System.Linq;
using UnityEditor;
using UnityEditor.Animations;
using UnityEngine;
using VRC.SDKBase.Editor.BuildPipeline;

public class EditTool : IVRCSDKPreprocessAvatarCallback
{
    public int callbackOrder => 1;

    public bool OnPreprocessAvatar(GameObject avatar)
    {
        RaiseMesh(avatar.GetComponent<MeshFilter>());
        avatar.GetComponent<Animator>().runtimeAnimatorController = CopyClips();
        return true;
    }

    private static void RaiseMesh(MeshFilter filter)
    {
        var raised = Object.Instantiate(filter.sharedMesh);
        raised.name = "Raised";
        raised.vertices = raised.vertices.Select(v => v + Vector3.up).ToArray();
        raised.RecalculateBounds();
        var deltas = new Vector3[raised.vertexCount];
        deltas[1] = Vector3.right;
        raised.AddBlendShapeFrame("Wide", 100, deltas, null, null);
        AssetDatabase.CreateAsset(raised, "Assets/Made/Raised.asset");
        filter.sharedMesh = raised;
    }

    private static AnimatorController CopyClips()
    {
        var wave = AssetDatabase.LoadAssetAtPath<AnimationClip>("Assets/Wave.anim");
        var same = Object.Instantiate(wave);
        var moved = Object.Instantiate(wave);
        var binding = AnimationUtility.GetCurveBindings(moved).Single();
        var curve = AnimationUtility.GetEditorCurve(moved, binding);
        curve.AddKey(new Keyframe(3, 7));
        AnimationUtility.SetEditorCurve(moved, binding, curve);
        AssetDatabase.CreateAsset(same, "Assets/Made/Same.anim");
        AssetDatabase.CreateAsset(moved, "Assets/Made/Moved.anim");
        AssetDatabase.CreateAsset(new AnimationClip(), "Assets/Made/Unused.anim");

        var controller = AnimatorController.CreateAnimatorControllerAtPath("Assets/Made/Edited.controller");
        var states = controller.layers[0].stateMachine;
        states.AddState("Same").motion = same;
        states.AddState("Moved").motion = moved;
        states.AddState("Tree").motion = TreeInFileOfItsOwn(wave);
        return controller;
    }

    private static BlendTree TreeInFileOfItsOwn(AnimationClip original)
    {
        var tree = new BlendTree { name = "Blend" };
        AssetDatabase.CreateAsset(tree, "Assets/Made/Tree.asset");
        foreach (var frameRate in new[] { 24, 25 })
        {
            var clip = Object.Instantiate(original);
            clip.frameRate = frameRate;
            AssetDatabase.AddObjectToAsset(clip, tree);
            tree.AddChild(clip);
        }
        return tree;
    }
}
