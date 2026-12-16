// Dev-only fixture generator: builds the same cube avatar as `build-slice`, the way the
// VRChat SDK's VRCAvatarBuilder.ExportCurrentAvatarResource does (Build & Test path):
// instantiate root, add VRCTestMarker, run SDK preprocess callbacks, save
// "Assets/prefab-id-v1_<id>_<10 digits>.prefab", BuildAssetBundles(options 0) for
// StandaloneWindows64. Run via tools/unity-ref/run-ref.ps1, never from product code.
using System;
using System.IO;
using UnityEditor;
using UnityEditor.SceneManagement;
using UnityEngine;
using VRC.Core;
using VRC.SDK3;
using VRC.SDK3.Avatars.Components;
using VRC.SDKBase.Editor.BuildPipeline;

public static class RefCube
{
    public static void Build()
    {
        BuildOne(Environment.GetEnvironmentVariable("REF_SHADER"),
            Environment.GetEnvironmentVariable("REF_KEYWORDS"),
            Environment.GetEnvironmentVariable("REF_NAME"));
    }

    // Several fixtures in one Unity run: REF_SHADERS = "<shader>|<name>[|<keywords>];...",
    // e.g. "Ref/RefSurfaceLambert|ref-surfacelambert;Ref/RefSurfaceAlpha|ref-surfacealpha".
    public static void BuildAll()
    {
        var list = Environment.GetEnvironmentVariable("REF_SHADERS");
        if (string.IsNullOrEmpty(list)) throw new Exception("REF_SHADERS not set");
        foreach (var entry in list.Split(new[] { ';' }, StringSplitOptions.RemoveEmptyEntries))
        {
            var f = entry.Split('|');
            BuildOne(f[0], f.Length > 2 ? f[2] : null, f[1]);
        }
    }

    static void BuildOne(string shaderName, string keywords, string outName)
    {
        var outDir = Environment.GetEnvironmentVariable("REF_OUT");
        if (string.IsNullOrEmpty(outDir)) throw new Exception("REF_OUT not set");
        Directory.CreateDirectory(outDir);

        if (EditorUserBuildSettings.activeBuildTarget != BuildTarget.StandaloneWindows64)
            EditorUserBuildSettings.SwitchActiveBuildTarget(BuildTargetGroup.Standalone, BuildTarget.StandaloneWindows64);
        // VRChat projects use linear color space; it changes the shader defines.
        PlayerSettings.colorSpace = ColorSpace.Linear;

        var scene = EditorSceneManager.NewScene(NewSceneSetup.EmptyScene, NewSceneMode.Single);

        var root = new GameObject("ref-cube");
        var desc = root.AddComponent<VRCAvatarDescriptor>();
        desc.ViewPosition = new Vector3(0f, 1.6f, 0.1f);
        desc.unityVersion = Application.unityVersion;
        var pm = root.GetComponent<PipelineManager>();
        if (pm == null) pm = root.AddComponent<PipelineManager>();
        pm.contentType = (PipelineManager.ContentType)0;

        var body = GameObject.CreatePrimitive(PrimitiveType.Cube);
        body.name = "Body";
        UnityEngine.Object.DestroyImmediate(body.GetComponent<BoxCollider>());
        body.transform.SetParent(root.transform, false);
        body.transform.localPosition = new Vector3(0f, 0.8f, 0f);
        body.transform.localScale = new Vector3(0.5f, 1.6f, 0.3f);

        // REF_SHADER (optional): shader name to put on the cube via a saved material asset,
        // e.g. "Ref/Unlit" from Assets/RefShaders.
        if (!string.IsNullOrEmpty(shaderName))
        {
            var shader = Shader.Find(shaderName);
            if (shader == null) throw new Exception("shader not found: " + shaderName);
            var mat = new Material(shader) { name = "RefMaterial" };
            // REF_KEYWORDS (optional): space-separated keywords enabled on the material, so
            // shader_feature variants using them are built.
            if (!string.IsNullOrEmpty(keywords))
                foreach (var k in keywords.Split(new[] { ' ' }, StringSplitOptions.RemoveEmptyEntries))
                    mat.EnableKeyword(k);
            AssetDatabase.DeleteAsset("Assets/RefMaterial.mat");
            AssetDatabase.CreateAsset(mat, "Assets/RefMaterial.mat");
            body.GetComponent<MeshRenderer>().sharedMaterial = mat;
        }
        if (string.IsNullOrEmpty(outName)) outName = "ref-cube";
        if (!string.IsNullOrEmpty(shaderName))
            DumpSurfaceCode(Shader.Find(shaderName), Path.Combine(outDir, outName + ".generated.shader"));

        EditorSceneManager.SaveScene(scene, "Assets/RefCube.unity");

        // Mirrors ExportCurrentAvatarResource(testAsset: true, buildAssetBundle: true).
        var inst = (GameObject)UnityEngine.Object.Instantiate(root);
        inst.AddComponent<VRCTestMarker>();
        if (!VRCBuildPipelineCallbacks.OnPreprocessAvatar(inst))
            throw new Exception("OnPreprocessAvatar failed");

        var prefabName = "prefab-id-v1_" + pm.blueprintId + "_0123456789.prefab";
        var prefabPath = "Assets/" + prefabName;
        PrefabUtility.SaveAsPrefabAsset(inst, prefabPath);
        UnityEngine.Object.DestroyImmediate(inst);

        var build = new AssetBundleBuild
        {
            assetNames = new[] { prefabPath },
            assetBundleName = (prefabName + ".unity3d").ToLower(),
        };
        var tmp = Path.Combine(Application.temporaryCachePath, "refbuild");
        Directory.CreateDirectory(tmp);
        var manifest = BuildPipeline.BuildAssetBundles(tmp, new[] { build }, BuildAssetBundleOptions.None, BuildTarget.StandaloneWindows64);
        if (manifest == null) throw new Exception("BuildAssetBundles failed");

        // Also an uncompressed copy, easier to diff byte-for-byte.
        var tmpU = Path.Combine(Application.temporaryCachePath, "refbuild-u");
        Directory.CreateDirectory(tmpU);
        BuildPipeline.BuildAssetBundles(tmpU, new[] { build }, BuildAssetBundleOptions.UncompressedAssetBundle, BuildTarget.StandaloneWindows64);

        File.Copy(Path.Combine(tmp, build.assetBundleName), Path.Combine(outDir, outName + ".vrca"), true);
        File.Copy(Path.Combine(tmpU, build.assetBundleName), Path.Combine(outDir, outName + "-uncompressed.unity3d"), true);
        File.Copy(prefabPath, Path.Combine(outDir, outName + ".prefab"), true);
        Debug.Log("RefCube: wrote " + outDir);
    }

    // A package prefab's bundle as the SDK's upload build makes it (no VRCTestMarker):
    // REF_PREFAB (imported by run-ref.ps1 -Package), REF_NAME, optional REF_SHADER stub.
    // Phase 2 writer fixture.
    public static void BuildPrefab()
    {
        var outDir = Environment.GetEnvironmentVariable("REF_OUT");
        var prefabPath = Environment.GetEnvironmentVariable("REF_PREFAB");
        var outName = Environment.GetEnvironmentVariable("REF_NAME");
        if (string.IsNullOrEmpty(outDir) || string.IsNullOrEmpty(prefabPath)) throw new Exception("REF_OUT/REF_PREFAB not set");
        Directory.CreateDirectory(outDir);
        if (EditorUserBuildSettings.activeBuildTarget != BuildTarget.StandaloneWindows64)
            EditorUserBuildSettings.SwitchActiveBuildTarget(BuildTargetGroup.Standalone, BuildTarget.StandaloneWindows64);
        PlayerSettings.colorSpace = ColorSpace.Linear;

        var prefab = AssetDatabase.LoadAssetAtPath<GameObject>(prefabPath);
        if (prefab == null) throw new Exception("prefab not found: " + prefabPath);
        EditorSceneManager.NewScene(NewSceneSetup.EmptyScene, NewSceneMode.Single);
        var inst = (GameObject)UnityEngine.Object.Instantiate(prefab);
        var pm = inst.GetComponent<PipelineManager>();
        if (pm == null) pm = inst.AddComponent<PipelineManager>();
        if (!VRCBuildPipelineCallbacks.OnPreprocessAvatar(inst))
            throw new Exception("OnPreprocessAvatar failed");
        // REF_SHADER (optional): every material is replaced by a saved copy using this shader,
        // so the build skips compiling the avatar's shaders (hours for locked Poiyomi). The
        // copies keep names and saved properties; shader references and keyword lists differ.
        var stub = Environment.GetEnvironmentVariable("REF_SHADER");
        if (!string.IsNullOrEmpty(stub))
        {
            var shader = Shader.Find(stub);
            if (shader == null) throw new Exception("shader not found: " + stub);
            // Material-swap clips in the animator controllers would pull the original
            // materials (and their shaders) back in; we don't pack controllers yet anyway.
            foreach (var a in inst.GetComponentsInChildren<Animator>(true)) a.runtimeAnimatorController = null;
            var desc = inst.GetComponent<VRCAvatarDescriptor>();
            if (desc != null)
            {
                desc.customizeAnimationLayers = false;
                foreach (var layers in new[] { desc.baseAnimationLayers, desc.specialAnimationLayers })
                    if (layers != null)
                        for (int i = 0; i < layers.Length; i++) { layers[i].animatorController = null; layers[i].isDefault = true; }
            }
            AssetDatabase.DeleteAsset("Assets/RefStub");
            AssetDatabase.CreateFolder("Assets", "RefStub");
            var copies = new System.Collections.Generic.Dictionary<Material, Material>();
            foreach (var r in inst.GetComponentsInChildren<Renderer>(true))
            {
                var mats = r.sharedMaterials;
                for (int i = 0; i < mats.Length; i++)
                {
                    if (mats[i] == null) continue;
                    if (!copies.TryGetValue(mats[i], out var copy))
                    {
                        copy = new Material(mats[i]) { name = mats[i].name, shader = shader };
                        // Saving names a material after its file: keep the original name.
                        var file = "Assets/RefStub/" + string.Join("_", mats[i].name.Split(Path.GetInvalidFileNameChars()));
                        var path = file + ".mat";
                        for (int n = 1; File.Exists(path); n++) path = file + " " + n + ".mat";
                        AssetDatabase.CreateAsset(copy, path);
                        copies[mats[i]] = copy;
                    }
                    mats[i] = copy;
                }
                r.sharedMaterials = mats;
            }
        }

        var prefabName = "prefab-id-v1_" + pm.blueprintId + "_0123456789.prefab";
        var savePath = "Assets/" + prefabName;
        PrefabUtility.SaveAsPrefabAsset(inst, savePath);
        UnityEngine.Object.DestroyImmediate(inst);
        var build = new AssetBundleBuild
        {
            assetNames = new[] { savePath },
            assetBundleName = (prefabName + ".unity3d").ToLower(),
        };
        var tmpU = Path.Combine(Application.temporaryCachePath, "refbuild-u");
        Directory.CreateDirectory(tmpU);
        if (BuildPipeline.BuildAssetBundles(tmpU, new[] { build }, BuildAssetBundleOptions.UncompressedAssetBundle, BuildTarget.StandaloneWindows64) == null)
            throw new Exception("BuildAssetBundles failed");
        File.Copy(Path.Combine(tmpU, build.assetBundleName), Path.Combine(outDir, outName + "-uncompressed.unity3d"), true);
        Debug.Log("RefCube.BuildPrefab: wrote " + outDir);
    }

    // For a surface shader, saves the code Unity's surface generator expands it to (what the
    // inspector's "Show generated code" writes to Temp/GeneratedFromSurface-<name>.shader).
    internal static void DumpSurfaceCode(Shader shader, string outPath)
    {
        var path = AssetDatabase.GetAssetPath(shader);
        if (string.IsNullOrEmpty(path) || !File.ReadAllText(path).Contains("#pragma surface")) return;
        var m = typeof(ShaderUtil).GetMethod("OpenParsedSurfaceShader",
            System.Reflection.BindingFlags.Static | System.Reflection.BindingFlags.Public | System.Reflection.BindingFlags.NonPublic);
        if (m == null) throw new Exception("ShaderUtil.OpenParsedSurfaceShader not found");
        Debug.Log("RefCube: " + m);
        var generated = Path.Combine("Temp", "GeneratedFromSurface-" + shader.name.Replace('/', '-') + ".shader");
        if (File.Exists(generated)) File.Delete(generated);
        try
        {
            // Shader first; any other parameter gets its type's default.
            var args = Array.ConvertAll(m.GetParameters(), p =>
                p.ParameterType == typeof(Shader) ? shader
                : p.ParameterType.IsValueType ? Activator.CreateInstance(p.ParameterType) : null);
            m.Invoke(null, args);
        }
        catch (Exception e)
        {
            // Opening the file in an external editor may fail in batch mode; the file is
            // written before that.
            Debug.Log("RefCube: OpenParsedSurfaceShader threw " + e.InnerException?.Message);
        }
        if (!File.Exists(generated))
        {
            var found = Directory.GetFiles("Temp", "GeneratedFromSurface-*");
            if (found.Length == 0) throw new Exception("no generated surface code in Temp");
            generated = found[0];
        }
        File.Copy(generated, outPath, true);
    }
}
