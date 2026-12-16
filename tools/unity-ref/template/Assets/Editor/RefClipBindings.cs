// Dev-only: how Unity binds and compiles each kind of curve an avatar clip carries (blend
// shapes, GameObject active state, renderer material properties, component enables, material
// swaps, humanoid muscles and root motion, Animator parameters, script fields), on synthetic
// clips. Writes <REF_OUT>/clip-bindings/
// (each clip's .anim as the editor saved it) and <REF_OUT>/clip-bindings.unity3d (the clips
// compiled, uncompressed). Run with tools/unity-ref/run-ref.ps1 -Method RefClipBindings.Run.
// Never from product code or cargo test.
using System;
using System.Collections.Generic;
using System.IO;
using UnityEditor;
using UnityEngine;

public static class RefClipBindings
{
    const string Dir = "Assets/RefClipBindings";

    // A curve through (time, value) pairs with Unity's default (auto) tangents.
    static AnimationCurve Curve(params float[] tv)
    {
        var keys = new Keyframe[tv.Length / 2];
        for (int i = 0; i < keys.Length; i++) keys[i] = new Keyframe(tv[2 * i], tv[2 * i + 1]);
        var c = new AnimationCurve(keys);
        for (int i = 0; i < keys.Length; i++) AnimationUtility.SetKeyLeftTangentMode(c, i, AnimationUtility.TangentMode.Auto);
        for (int i = 0; i < keys.Length; i++) AnimationUtility.SetKeyRightTangentMode(c, i, AnimationUtility.TangentMode.Auto);
        return c;
    }

    // A stepped curve (constant tangents), as toggles are keyed.
    static AnimationCurve Steps(params float[] tv)
    {
        var c = Curve(tv);
        for (int i = 0; i < c.length; i++)
        {
            AnimationUtility.SetKeyLeftTangentMode(c, i, AnimationUtility.TangentMode.Constant);
            AnimationUtility.SetKeyRightTangentMode(c, i, AnimationUtility.TangentMode.Constant);
        }
        return c;
    }

    static void Float(AnimationClip clip, string path, Type type, string prop, AnimationCurve c) =>
        AnimationUtility.SetEditorCurve(clip, EditorCurveBinding.FloatCurve(path, type, prop), c);

    static void Save(AnimationClip clip, string name, bool hq, List<string> paths)
    {
        var path = Dir + "/" + name + ".anim";
        AssetDatabase.CreateAsset(clip, path);
        var so = new SerializedObject(clip);
        so.FindProperty("m_UseHighQualityCurve").boolValue = hq;
        so.ApplyModifiedPropertiesWithoutUndo();
        AssetDatabase.SaveAssets();
        paths.Add(path);
    }

    static void Mixed(AnimationClip clip)
    {
        Float(clip, "Body", typeof(SkinnedMeshRenderer), "blendShape.Smile", Curve(0, 0, 0.5f, 100, 1, 20));
        Float(clip, "Hat", typeof(GameObject), "m_IsActive", Steps(0, 1, 0.5f, 0));
        Float(clip, "Body", typeof(SkinnedMeshRenderer), "material._Color.r", Curve(0, 1, 1, 0.25f));
        Float(clip, "Arm", typeof(Transform), "m_LocalPosition.x", Curve(0, 0, 0.3f, 0.1f, 1, -0.2f));
        Float(clip, "Arm", typeof(Transform), "m_LocalPosition.y", Curve(0, 0.5f, 1, 0.5f));
        Float(clip, "Arm", typeof(Transform), "m_LocalPosition.z", Curve(0, 0, 1, 0));
        Float(clip, "Arm", typeof(Transform), "localEulerAnglesRaw.x", Curve(0, 0, 1, 90));
        Float(clip, "Arm", typeof(Transform), "localEulerAnglesRaw.y", Curve(0, 0, 1, 0));
        Float(clip, "Arm", typeof(Transform), "localEulerAnglesRaw.z", Curve(0, 10, 1, 10));
        Float(clip, "Prop", typeof(MeshRenderer), "m_Enabled", Steps(0, 1, 0.75f, 0));
        Float(clip, "", typeof(Animator), "Spine Front-Back", Curve(0, 0, 1, 0.5f));
    }

    public static void Run()
    {
        var outDir = Environment.GetEnvironmentVariable("REF_OUT");
        Directory.CreateDirectory(Path.Combine(outDir, "clip-bindings"));
        AssetDatabase.DeleteAsset(Dir);
        AssetDatabase.CreateFolder("Assets", "RefClipBindings");
        var paths = new List<string>();

        var clip = new AnimationClip { frameRate = 60 };
        Float(clip, "Body", typeof(SkinnedMeshRenderer), "blendShape.Smile", Curve(0, 0, 0.5f, 100, 1, 0));
        Float(clip, "Body", typeof(SkinnedMeshRenderer), "blendShape.Blink", Curve(0, 0, 0.1f, 100, 0.2f, 0));
        Float(clip, "Body", typeof(SkinnedMeshRenderer), "blendShape.Const", Curve(0, 35, 1, 35));
        Float(clip, "Body/Face", typeof(SkinnedMeshRenderer), "blendShape.Smile", Curve(0, 10, 1, 90));
        Save(clip, "blendshapes", true, paths);

        clip = new AnimationClip { frameRate = 60 };
        Float(clip, "Hat", typeof(GameObject), "m_IsActive", Steps(0, 1, 0.5f, 0, 1, 1));
        Float(clip, "Hat/Pom", typeof(GameObject), "m_IsActive", Steps(0, 0, 1, 0));
        Float(clip, "", typeof(GameObject), "m_IsActive", Steps(0, 1, 1, 1));
        Save(clip, "active", true, paths);

        clip = new AnimationClip { frameRate = 60 };
        Float(clip, "Body", typeof(SkinnedMeshRenderer), "material._Color.r", Curve(0, 1, 1, 0.25f));
        Float(clip, "Body", typeof(SkinnedMeshRenderer), "material._Color.g", Curve(0, 1, 1, 1));
        Float(clip, "Body", typeof(SkinnedMeshRenderer), "material._Color.b", Curve(0, 1, 0.5f, 0, 1, 1));
        Float(clip, "Body", typeof(SkinnedMeshRenderer), "material._Color.a", Curve(0, 1, 1, 1));
        Float(clip, "Body", typeof(SkinnedMeshRenderer), "material._Glossiness", Curve(0, 0, 1, 0.8f));
        Float(clip, "Prop", typeof(MeshRenderer), "material._EmissionColor.r", Curve(0, 0, 1, 2));
        Save(clip, "material", true, paths);

        clip = new AnimationClip { frameRate = 60 };
        Float(clip, "Body", typeof(SkinnedMeshRenderer), "m_Enabled", Steps(0, 1, 0.5f, 0));
        Float(clip, "Prop", typeof(MeshRenderer), "m_Enabled", Steps(0, 0, 1, 0));
        Float(clip, "Light", typeof(Light), "m_Enabled", Steps(0, 1, 0.25f, 0, 0.5f, 1));
        Save(clip, "enabled", true, paths);

        clip = new AnimationClip { frameRate = 60 };
        var red = new Material(Shader.Find("Ref/Unlit")) { name = "Red" };
        var blue = new Material(Shader.Find("Ref/Unlit")) { name = "Blue" };
        AssetDatabase.CreateAsset(red, Dir + "/Red.mat");
        AssetDatabase.CreateAsset(blue, Dir + "/Blue.mat");
        AnimationUtility.SetObjectReferenceCurve(clip,
            EditorCurveBinding.PPtrCurve("Body", typeof(SkinnedMeshRenderer), "m_Materials.Array.data[0]"),
            new[]
            {
                new ObjectReferenceKeyframe { time = 0, value = red },
                new ObjectReferenceKeyframe { time = 0.5f, value = blue },
                new ObjectReferenceKeyframe { time = 1, value = red },
            });
        Float(clip, "Body", typeof(SkinnedMeshRenderer), "blendShape.Smile", Curve(0, 0, 1, 50));
        Save(clip, "pptr", true, paths);

        clip = new AnimationClip { frameRate = 60 };
        Float(clip, "", typeof(Animator), "Spine Front-Back", Curve(0, 0, 0.5f, 0.6f, 1, 0));
        Float(clip, "", typeof(Animator), "Left Arm Down-Up", Curve(0, 0.4f, 1, 0.4f));
        Float(clip, "", typeof(Animator), "LeftHand.Index.1 Stretched", Curve(0, -1, 1, 1));
        Float(clip, "", typeof(Animator), "RightHand.Thumb.Spread", Curve(0, 0.2f, 0.5f, -0.3f, 1, 0.2f));
        Float(clip, "", typeof(Animator), "Jaw Close", Curve(0, 0, 1, 0.5f));
        Save(clip, "muscles", true, paths);

        clip = new AnimationClip { frameRate = 60 };
        Float(clip, "", typeof(Animator), "RootT.x", Curve(0, 0, 1, 0.5f));
        Float(clip, "", typeof(Animator), "RootT.y", Curve(0, 1, 1, 1.1f));
        Float(clip, "", typeof(Animator), "RootT.z", Curve(0, 0, 1, 2));
        Float(clip, "", typeof(Animator), "RootQ.x", Curve(0, 0, 1, 0));
        Float(clip, "", typeof(Animator), "RootQ.y", Curve(0, 0, 1, 0.38268343f));
        Float(clip, "", typeof(Animator), "RootQ.z", Curve(0, 0, 1, 0));
        Float(clip, "", typeof(Animator), "RootQ.w", Curve(0, 1, 1, 0.9238795f));
        Float(clip, "", typeof(Animator), "Spine Front-Back", Curve(0, 0, 1, 0.3f));
        Save(clip, "root", true, paths);

        clip = new AnimationClip { frameRate = 60 };
        Float(clip, "", typeof(Animator), "FT/v2/JawOpen", Curve(0, 0, 1, 1));
        Float(clip, "", typeof(Animator), "GestureWeight", Curve(0, 0.25f, 1, 0.25f));
        Float(clip, "", typeof(Animator), "Drive/Toggle", Steps(0, 0, 0.5f, 1));
        Float(clip, "Body", typeof(SkinnedMeshRenderer), "blendShape.Smile", Curve(0, 0, 1, 50));
        Save(clip, "parameters", true, paths);

        clip = new AnimationClip { frameRate = 60 };
        Float(clip, "", typeof(Animator), "Spine Front-Back", Curve(0, 0, 1, 0.5f));
        Float(clip, "", typeof(Animator), "FT/v2/JawOpen", Curve(0, 0, 1, 1));
        Save(clip, "parameters-humanoid", true, paths);

        clip = new AnimationClip { frameRate = 60 };
        Float(clip, "Rig", typeof(RefScriptTarget), "m_Enabled", Steps(0, 1, 0.5f, 0));
        Float(clip, "Rig", typeof(RefScriptTarget), "GlobalWeight", Curve(0, 0, 1, 1));
        Float(clip, "Rig", typeof(RefScriptTarget), "Count", Steps(0, 1, 0.5f, 3));
        Float(clip, "Rig", typeof(RefScriptTarget), "Flag", Steps(0, 0, 0.5f, 1));
        Float(clip, "Rig", typeof(RefScriptTarget), "Offset.y", Curve(0, 0, 1, 2));
        Float(clip, "Rig/Other", typeof(RefScriptTarget), "GlobalWeight", Curve(0, 0.5f, 1, 0.5f));
        Save(clip, "script", true, paths);

        clip = new AnimationClip { frameRate = 60 };
        Mixed(clip);
        Save(clip, "mixed-hq", true, paths);
        clip = new AnimationClip { frameRate = 30 };
        Mixed(clip);
        Save(clip, "mixed-lq", false, paths);

        foreach (var p in paths)
            File.Copy(p, Path.Combine(outDir, "clip-bindings", Path.GetFileName(p)), true);

        var build = new AssetBundleBuild { assetNames = paths.ToArray(), assetBundleName = "clip-bindings.unity3d" };
        var tmp = Path.Combine(Application.temporaryCachePath, "refclipbindings");
        Directory.CreateDirectory(tmp);
        if (BuildPipeline.BuildAssetBundles(tmp, new[] { build }, BuildAssetBundleOptions.UncompressedAssetBundle,
                BuildTarget.StandaloneWindows64) == null)
            throw new Exception("BuildAssetBundles failed");
        File.Copy(Path.Combine(tmp, build.assetBundleName), Path.Combine(outDir, build.assetBundleName), true);
        Debug.Log("RefClipBindings: " + paths.Count + " clips");
    }
}
