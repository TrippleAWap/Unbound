// Dev-only reference capture for the preview renderer: imports a .unitypackage (once per
// project), instantiates an avatar prefab in a fixed scene (the same camera, light, ambient,
// reflection and background as renderer::reference), and writes:
//   <out>/rest-front.png, rest-face.png        rendered with Unity
//   <out>/point-front.png, spot-front.png       plus one extra pixel light (setup in lights.json)
//   <out>/shadow-front.png, shadow-face.png    with soft directional shadows
//   <out>/tex-<name>.png                       REF_TEXTURES as imported (mip 0; through an sRGB
//                                              target, so linear textures come out sRGB-encoded)
//   <out>/rawtex/<guid>.bin, rawtex.json       REF_RAW_TEXTURES=1: compressed texel data as imported
//   <out>/skin/<i>.bin, skin.json               REF_SKIN=1: skinned vertex buffers of the rest shots
//                                              and the bone matrices behind them (float bits)
// REF_HIDE names renderers to disable before every shot; REF_ONLY the only ones to draw (the
// framing still uses every renderer). REF_NO_HDR=1 turns the camera's HDR off.
//   <out>/camera.json                          how Unity set the camera up (HDR, MSAA, device)
//   <out>/materials.json                       each renderer's materials and resolved shaders
//   <out>/clip-<n>-<k>.png                     REF_CLIPS sampled at 0, 1/3, 2/3 of their length
//   <out>/humanoid.json                        HumanPoseHandler ground truth: random muscle
//                                              poses and sampled clips, with every node's
//                                              local position and rotation
//                                              (clips_ik: the clips through a PlayableGraph
//                                              with foot IK off and on)
// Run with tools/unity-ref/run-ref.ps1 -Graphics -Method RefAvatar.Capture (or -Method
// RefAvatar.Humanoid, no -Graphics, for humanoid-fit.json alone). Never from product
// code or cargo test.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Text;
using UnityEditor;
using UnityEditor.SceneManagement;
using UnityEngine;
using UnityEngine.Animations;
using UnityEngine.Playables;
using UnityEngine.Rendering;

public static class RefAvatar
{
    // Keep in sync with crates/renderer/src/reference.rs.
    static readonly Vector3 LightEuler = new Vector3(50f, -30f, 0f);
    static readonly Color LightColor = new Color(1f, 0.9568627f, 0.8392157f);
    static readonly Color AmbientLinear = new Color(0.25f, 0.25f, 0.27f);
    static readonly Color BackgroundLinear = new Color(0.19f, 0.30f, 0.47f);
    const float ReflectionLinear = 0.2f;
    // MSAA of the shots' render texture.
    const int TargetMsaa = 4;
    const float Fov = 30f;
    const int Width = 512, Height = 1024;

    static string F(float v) => v.ToString("R", CultureInfo.InvariantCulture);
    static string Esc(string v) => v.Replace("\\", "\\\\").Replace("\"", "\\\"");

    public static void Capture()
    {
        var prefabPath = Environment.GetEnvironmentVariable("REF_PREFAB");
        var outDir = Environment.GetEnvironmentVariable("REF_OUT");
        var clips = (Environment.GetEnvironmentVariable("REF_CLIPS") ?? "")
            .Split(new[] { ';' }, StringSplitOptions.RemoveEmptyEntries);
        Directory.CreateDirectory(outDir);
        PlayerSettings.colorSpace = ColorSpace.Linear;

        // run-ref.ps1 imports the package with -importPackage before this runs.
        var prefab = AssetDatabase.LoadAssetAtPath<GameObject>(prefabPath);
        if (prefab == null) throw new Exception("prefab not found after import: " + prefabPath);

        EditorSceneManager.NewScene(NewSceneSetup.EmptyScene, NewSceneMode.Single);
        var root = (GameObject)UnityEngine.Object.Instantiate(prefab);
        root.transform.position = Vector3.zero;
        root.transform.rotation = Quaternion.identity;
        // Camera.Render outside the player loop reuses the last skinning unless forced.
        foreach (var smr in root.GetComponentsInChildren<SkinnedMeshRenderer>(true))
        {
            smr.forceMatrixRecalculationPerRender = true;
            if (Environment.GetEnvironmentVariable("REF_SKIN") == "1")
                smr.vertexBufferTarget |= GraphicsBuffer.Target.Raw;
        }
        // REF_HIDE: ';'-separated renderer names to disable, to find which renderer draws what.
        var hide = new HashSet<string>((Environment.GetEnvironmentVariable("REF_HIDE") ?? "")
            .Split(new[] { ';' }, StringSplitOptions.RemoveEmptyEntries));
        foreach (var r in root.GetComponentsInChildren<Renderer>(true))
        {
            if (hide.Contains(r.name)) r.enabled = false;
        }

        var lightGo = new GameObject("Directional Light");
        var light = lightGo.AddComponent<Light>();
        light.type = LightType.Directional;
        light.color = LightColor;
        light.intensity = 1f;
        light.shadows = LightShadows.None;
        lightGo.transform.rotation = Quaternion.Euler(LightEuler);

        RenderSettings.ambientMode = AmbientMode.Flat;
        RenderSettings.ambientLight = AmbientLinear.gamma;
        RenderSettings.fog = false;
        RenderSettings.skybox = null;
        var cube = new Cubemap(4, TextureFormat.RGBA32, false, true);
        var refl = new Color(ReflectionLinear, ReflectionLinear, ReflectionLinear * 56f / 51f, 1f);
        foreach (CubemapFace face in Enum.GetValues(typeof(CubemapFace)))
        {
            if (face == CubemapFace.Unknown) continue;
            var px = new Color[16];
            for (int i = 0; i < px.Length; i++) px[i] = refl;
            cube.SetPixels(px, face);
        }
        cube.Apply();
        RenderSettings.defaultReflectionMode = DefaultReflectionMode.Custom;
        RenderSettings.customReflectionTexture = cube;
        QualitySettings.pixelLightCount = 4;
        QualitySettings.shadows = ShadowQuality.Disable;
        DynamicGI.UpdateEnvironment();

        var camGo = new GameObject("Camera");
        var cam = camGo.AddComponent<Camera>();
        cam.clearFlags = CameraClearFlags.SolidColor;
        cam.backgroundColor = BackgroundLinear.gamma;
        cam.fieldOfView = Fov;
        cam.nearClipPlane = 0.01f;
        cam.farClipPlane = 100f;
        cam.allowMSAA = true;
        cam.allowHDR = Environment.GetEnvironmentVariable("REF_NO_HDR") != "1";
        File.WriteAllText(Path.Combine(outDir, "camera.json"), new StringBuilder()
            .Append("{\"allowHDR\":").Append(cam.allowHDR ? "true" : "false")
            .Append(",\"allowMSAA\":").Append(cam.allowMSAA ? "true" : "false")
            .Append(",\"qualityAntiAliasing\":").Append(QualitySettings.antiAliasing)
            .Append(",\"targetMsaa\":").Append(TargetMsaa)
            .Append(",\"device\":\"").Append(SystemInfo.graphicsDeviceType).Append('"')
            .Append(",\"uvStartsAtTop\":").Append(SystemInfo.graphicsUVStartsAtTop ? "true" : "false")
            .Append(",\"colorSpace\":\"").Append(QualitySettings.activeColorSpace).Append("\"}")
            .ToString());

        // Imported texture pixels (mip 0, after the importer's processing) for REF_TEXTURES.
        foreach (var texPath in (Environment.GetEnvironmentVariable("REF_TEXTURES") ?? "")
                     .Split(new[] { ';' }, StringSplitOptions.RemoveEmptyEntries))
        {
            var tex = AssetDatabase.LoadAssetAtPath<Texture2D>(texPath);
            if (tex == null) { Debug.LogWarning("RefAvatar: no texture " + texPath); continue; }
            var rt = RenderTexture.GetTemporary(tex.width, tex.height, 0, RenderTextureFormat.ARGB32,
                RenderTextureReadWrite.sRGB);
            Graphics.Blit(tex, rt);
            var prev = RenderTexture.active;
            RenderTexture.active = rt;
            var copy = new Texture2D(tex.width, tex.height, TextureFormat.RGBA32, false, false);
            copy.ReadPixels(new Rect(0, 0, tex.width, tex.height), 0, 0);
            RenderTexture.active = prev;
            RenderTexture.ReleaseTemporary(rt);
            File.WriteAllBytes(Path.Combine(outDir, "tex-" + Path.GetFileNameWithoutExtension(texPath) + ".png"),
                copy.EncodeToPNG());
        }

        // What Unity resolved each renderer's materials to (missing shaders, fallbacks).
        var mats = new StringBuilder("[");
        foreach (var r in root.GetComponentsInChildren<Renderer>(true))
        {
            foreach (var m in r.sharedMaterials)
            {
                if (mats.Length > 1) mats.Append(',');
                var sh = m == null ? null : m.shader;
                mats.Append("{\"renderer\":\"").Append(r.name).Append("\",\"material\":\"")
                    .Append(m == null ? "" : m.name).Append("\",\"shader\":\"")
                    .Append(sh == null ? "" : sh.name).Append("\",\"supported\":")
                    .Append(sh != null && sh.isSupported ? "true" : "false").Append(",\"passes\":")
                    .Append(m == null ? 0 : m.passCount).Append('}');
            }
        }
        File.WriteAllText(Path.Combine(outDir, "materials.json"), mats.Append(']').ToString());

        // Rest-pose bounds from the renderers (same framing rule as renderer::reference).
        var bounds = RestBounds(root);
        var center = bounds.center;
        float height = bounds.size.y;
        float dist = height * 0.55f / Mathf.Tan(Fov * 0.5f * Mathf.Deg2Rad);
        // REF_ONLY: draw only these renderers (';'-separated names), framed as the whole avatar.
        var only = new HashSet<string>((Environment.GetEnvironmentVariable("REF_ONLY") ?? "")
            .Split(new[] { ';' }, StringSplitOptions.RemoveEmptyEntries));
        if (only.Count > 0)
        {
            foreach (var r in root.GetComponentsInChildren<Renderer>(true))
            {
                if (!only.Contains(r.name)) r.enabled = false;
            }
        }
        var json = new StringBuilder();
        json.Append("{\"bounds\":[").Append(V(bounds.min)).Append(',').Append(V(bounds.max)).Append("],");

        Shot(cam, new Vector3(center.x, center.y, center.z + dist), Path.Combine(outDir, "rest-front.png"), Width, Height);
        var head = new Vector3(center.x, bounds.max.y - height * 0.1f, center.z);
        Shot(cam, new Vector3(head.x, head.y, head.z + height * 0.35f), Path.Combine(outDir, "rest-face.png"), 512, 512);
        if (Environment.GetEnvironmentVariable("REF_SKIN") == "1") SkinDump(root, outDir);

        // Extra pixel lights (ForwardAdd), one at a time, then directional shadows. lights.json
        // records the setup so the preview renders the same scene.
        var frontPos = new Vector3(center.x, center.y, center.z + dist);
        var pointGo = new GameObject("Point Light");
        var point = pointGo.AddComponent<Light>();
        point.type = LightType.Point;
        point.color = new Color(1f, 0.35f, 0.2f);
        point.intensity = 1f;
        point.range = 1.2f;
        point.renderMode = LightRenderMode.ForcePixel;
        point.shadows = LightShadows.None;
        pointGo.transform.position = center + new Vector3(0.3f, 0.25f, 0.4f);
        Shot(cam, frontPos, Path.Combine(outDir, "point-front.png"), Width, Height);
        pointGo.SetActive(false);

        var spotGo = new GameObject("Spot Light");
        var spot = spotGo.AddComponent<Light>();
        spot.type = LightType.Spot;
        spot.color = new Color(0.3f, 0.55f, 1f);
        spot.intensity = 1f;
        spot.range = 3f;
        spot.spotAngle = 40f;
        spot.renderMode = LightRenderMode.ForcePixel;
        spot.shadows = LightShadows.None;
        spotGo.transform.position = center + new Vector3(-0.6f, 0.5f, 1.4f);
        spotGo.transform.LookAt(center + new Vector3(0f, 0.25f, 0f));
        Shot(cam, frontPos, Path.Combine(outDir, "spot-front.png"), Width, Height);
        spotGo.SetActive(false);

        QualitySettings.shadows = ShadowQuality.All;
        QualitySettings.shadowResolution = ShadowResolution.High;
        QualitySettings.shadowCascades = 1;
        QualitySettings.shadowDistance = 20f;
        QualitySettings.shadowProjection = ShadowProjection.StableFit;
        light.shadows = LightShadows.Soft;
        light.shadowStrength = 1f;
        light.shadowBias = 0.05f;
        light.shadowNormalBias = 0.4f;
        light.shadowNearPlane = 0.2f;
        Shot(cam, frontPos, Path.Combine(outDir, "shadow-front.png"), Width, Height);
        Shot(cam, new Vector3(head.x, head.y, head.z + height * 0.35f), Path.Combine(outDir, "shadow-face.png"), 512, 512);
        light.shadows = LightShadows.None;
        QualitySettings.shadows = ShadowQuality.Disable;

        var lj = new StringBuilder("{");
        lj.Append("\"point\":{\"position\":[").Append(V(pointGo.transform.position)).Append("],\"color\":[")
            .Append(F(point.color.r)).Append(',').Append(F(point.color.g)).Append(',').Append(F(point.color.b))
            .Append("],\"intensity\":").Append(F(point.intensity)).Append(",\"range\":").Append(F(point.range)).Append("},");
        var sq = spotGo.transform.rotation;
        lj.Append("\"spot\":{\"position\":[").Append(V(spotGo.transform.position)).Append("],\"rotation\":[")
            .Append(F(sq.x)).Append(',').Append(F(sq.y)).Append(',').Append(F(sq.z)).Append(',').Append(F(sq.w))
            .Append("],\"color\":[").Append(F(spot.color.r)).Append(',').Append(F(spot.color.g)).Append(',').Append(F(spot.color.b))
            .Append("],\"intensity\":").Append(F(spot.intensity)).Append(",\"range\":").Append(F(spot.range))
            .Append(",\"angle\":").Append(F(spot.spotAngle)).Append("},");
        lj.Append("\"shadow\":{\"resolution\":").Append(light.shadowCustomResolution > 0 ? light.shadowCustomResolution : 0)
            .Append(",\"distance\":").Append(F(QualitySettings.shadowDistance))
            .Append(",\"strength\":").Append(F(light.shadowStrength)).Append(",\"bias\":").Append(F(light.shadowBias))
            .Append(",\"normal_bias\":").Append(F(light.shadowNormalBias)).Append(",\"near_plane\":").Append(F(light.shadowNearPlane))
            .Append("}}");
        File.WriteAllText(Path.Combine(outDir, "lights.json"), lj.ToString());

        // Humanoid ground truth.
        var animator = root.GetComponent<Animator>();
        var rest = Snapshot(root.transform);
        json.Append("\"muscle_names\":[");
        for (int i = 0; i < HumanTrait.MuscleCount; i++)
            json.Append(i > 0 ? "," : "").Append('"').Append(HumanTrait.MuscleName[i]).Append('"');
        json.Append("],\"poses\":[");
        if (animator != null && animator.avatar != null && animator.avatar.isHuman)
        {
            var handler = new HumanPoseHandler(animator.avatar, root.transform);
            var rng = new System.Random(1234);
            for (int p = 0; p < 6; p++)
            {
                Restore(root.transform, rest);
                var pose = new HumanPose();
                handler.GetHumanPose(ref pose);
                // Pose 0: all muscles zero; 1: each muscle 0.5; others random in [-1, 1].
                for (int m = 0; m < pose.muscles.Length; m++)
                    pose.muscles[m] = p == 0 ? 0f : p == 1 ? 0.5f : (float)(rng.NextDouble() * 2 - 1);
                pose.bodyPosition = new Vector3(0.05f * p, 1f - 0.03f * p, -0.02f * p);
                pose.bodyRotation = Quaternion.Euler(5f * p, -7f * p, 3f * p);
                handler.SetHumanPose(ref pose);
                json.Append(p > 0 ? "," : "").Append("{\"muscles\":[");
                for (int m = 0; m < pose.muscles.Length; m++)
                    json.Append(m > 0 ? "," : "").Append(F(pose.muscles[m]));
                json.Append("],\"body_position\":[").Append(V(pose.bodyPosition))
                    .Append("],\"body_rotation\":[").Append(Q(pose.bodyRotation))
                    .Append("],\"nodes\":").Append(Nodes(root.transform)).Append('}');
            }
        }
        // Single-muscle poses (±0.7, body at rest) and body-only poses, human bones only: these
        // isolate each muscle's axis and sign and how body position/rotation place the hips.
        json.Append("],\"muscle_poses\":[");
        if (animator != null && animator.avatar != null && animator.avatar.isHuman)
        {
            var handler = new HumanPoseHandler(animator.avatar, root.transform);
            bool firstPose = true;
            for (int m = -1; m < HumanTrait.MuscleCount; m++)
            {
                foreach (float v in m < 0 ? new[] { 0f } : new[] { 0.7f, -0.7f })
                {
                    Restore(root.transform, rest);
                    var pose = new HumanPose();
                    handler.GetHumanPose(ref pose);
                    for (int k = 0; k < pose.muscles.Length; k++) pose.muscles[k] = k == m ? v : 0f;
                    pose.bodyPosition = new Vector3(0f, 1f, 0f);
                    pose.bodyRotation = Quaternion.identity;
                    handler.SetHumanPose(ref pose);
                    json.Append(firstPose ? "" : ",").Append("{\"muscle\":").Append(m)
                        .Append(",\"value\":").Append(F(v)).Append(",\"nodes\":")
                        .Append(HumanNodes(animator, root.transform)).Append('}');
                    firstPose = false;
                }
            }
        }
        json.Append("],\"body_poses\":[");
        if (animator != null && animator.avatar != null && animator.avatar.isHuman)
        {
            var handler = new HumanPoseHandler(animator.avatar, root.transform);
            var cases = new[]
            {
                (new Vector3(0f, 1f, 0f), Quaternion.identity),
                (new Vector3(0.2f, 1f, 0f), Quaternion.identity),
                (new Vector3(0f, 0.8f, 0.3f), Quaternion.identity),
                (new Vector3(0f, 1f, 0f), Quaternion.Euler(30f, 0f, 0f)),
                (new Vector3(0f, 1f, 0f), Quaternion.Euler(0f, 45f, 0f)),
                (new Vector3(0f, 1f, 0f), Quaternion.Euler(0f, 0f, 20f)),
            };
            for (int c = 0; c < cases.Length; c++)
            {
                Restore(root.transform, rest);
                var pose = new HumanPose();
                handler.GetHumanPose(ref pose);
                if (c == 0)
                    json.Append("{\"rest_muscles\":[").Append(string.Join(",", Array.ConvertAll(pose.muscles, F)))
                        .Append("],\"rest_body_position\":[").Append(V(pose.bodyPosition))
                        .Append("],\"rest_body_rotation\":[").Append(Q(pose.bodyRotation)).Append("]},");
                for (int k = 0; k < pose.muscles.Length; k++) pose.muscles[k] = 0f;
                pose.bodyPosition = cases[c].Item1;
                pose.bodyRotation = cases[c].Item2;
                handler.SetHumanPose(ref pose);
                json.Append(c > 0 ? "," : "").Append("{\"body_position\":[").Append(V(pose.bodyPosition))
                    .Append("],\"body_rotation\":[").Append(Q(pose.bodyRotation))
                    .Append("],\"nodes\":").Append(HumanNodes(animator, root.transform)).Append('}');
            }
        }
        json.Append("],\"clips\":[");
        int ci = 0;
        foreach (var clipPath in clips)
        {
            var clip = AssetDatabase.LoadAssetAtPath<AnimationClip>(clipPath);
            if (clip == null) { Debug.LogWarning("RefAvatar: no clip " + clipPath); continue; }
            for (int k = 0; k < 3; k++)
            {
                Restore(root.transform, rest);
                float t = clip.length * k / 3f;
                Sample(root, clip, t);
                Shot(cam, new Vector3(center.x, center.y, center.z + dist),
                    Path.Combine(outDir, "clip-" + ci + "-" + k + ".png"), Width, Height);
                json.Append(ci + k > 0 ? "," : "").Append("{\"path\":\"").Append(clipPath)
                    .Append("\",\"time\":").Append(F(t)).Append(",\"nodes\":").Append(Nodes(root.transform)).Append('}');
                EndSample();
            }
            ci++;
        }
        // The same clips evaluated by an Animator through a PlayableGraph, with foot IK off
        // (a control: should match the samples above) and on (as a state with Foot IK does).
        json.Append("],\"clips_ik\":[");
        bool firstIk = true;
        foreach (var clipPath in clips)
        {
            if (animator == null) break;
            var clip = AssetDatabase.LoadAssetAtPath<AnimationClip>(clipPath);
            if (clip == null) continue;
            for (int k = 0; k < 3; k++)
            {
                float t = clip.length * k / 3f;
                foreach (bool ik in new[] { false, true })
                {
                    Restore(root.transform, rest);
                    animator.applyRootMotion = false;
                    var graph = PlayableGraph.Create("RefAvatar");
                    graph.SetTimeUpdateMode(DirectorUpdateMode.Manual);
                    var output = AnimationPlayableOutput.Create(graph, "anim", animator);
                    var playable = AnimationClipPlayable.Create(graph, clip);
                    playable.SetApplyFootIK(ik);
                    playable.SetTime(t);
                    output.SetSourcePlayable(playable);
                    graph.Evaluate(0);
                    root.transform.SetPositionAndRotation(Vector3.zero, Quaternion.identity);
                    json.Append(firstIk ? "" : ",").Append("{\"path\":\"").Append(clipPath)
                        .Append("\",\"time\":").Append(F(t)).Append(",\"ik\":").Append(ik ? "true" : "false")
                        .Append(",\"nodes\":").Append(Nodes(root.transform)).Append('}');
                    firstIk = false;
                    graph.Destroy();
                }
            }
        }
        Restore(root.transform, rest);
        json.Append("]}");
        File.WriteAllText(Path.Combine(outDir, "humanoid.json"), json.ToString());
        if (Environment.GetEnvironmentVariable("REF_RAW_TEXTURES") == "1") RawTextures(root, outDir);
        Debug.Log("RefAvatar: done");
    }

    static string Bits(Matrix4x4 m)
    {
        var b = new StringBuilder("[");
        for (int i = 0; i < 16; i++)
        {
            if (i > 0) b.Append(',');
            b.Append(BitConverter.SingleToInt32Bits(m[i % 4, i / 4])); // column-major
        }
        return b.Append(']').ToString();
    }

    static string PathOf(Transform t, Transform root)
    {
        var p = t.name;
        while (t.parent != null && t != root) { t = t.parent; p = t.name + "/" + p; }
        return p;
    }

    // The skinned vertex buffers Unity rendered the rest shots with (<out>/skin/<i>.bin, raw
    // bytes) and, as float bits, the matrices that produced them (skin.json).
    static void SkinDump(GameObject root, string outDir)
    {
        var dir = Path.Combine(outDir, "skin");
        Directory.CreateDirectory(dir);
        var json = new StringBuilder("[");
        int i = 0;
        foreach (var smr in root.GetComponentsInChildren<SkinnedMeshRenderer>(true))
        {
            var buf = smr.GetVertexBuffer();
            if (json.Length > 1) json.Append(',');
            json.Append("{\"index\":").Append(i).Append(",\"path\":\"").Append(Esc(PathOf(smr.transform, root.transform)))
                .Append("\",\"mesh\":\"").Append(smr.sharedMesh == null ? "" : Esc(smr.sharedMesh.name))
                .Append("\",\"vertices\":").Append(smr.sharedMesh == null ? 0 : smr.sharedMesh.vertexCount)
                .Append(",\"rendererL2W\":").Append(Bits(smr.transform.localToWorldMatrix))
                .Append(",\"root\":").Append(smr.rootBone == null ? "null" : "\"" + Esc(PathOf(smr.rootBone, root.transform)) + "\"")
                .Append(",\"rootL2W\":").Append(Bits((smr.rootBone ?? smr.transform).localToWorldMatrix))
                .Append(",\"rootW2L\":").Append(Bits((smr.rootBone ?? smr.transform).worldToLocalMatrix))
                .Append(",\"bones\":[");
            var bones = smr.bones;
            for (int b = 0; b < bones.Length; b++)
            {
                if (b > 0) json.Append(',');
                json.Append(bones[b] == null ? "null" : Bits(bones[b].localToWorldMatrix));
            }
            json.Append(']');
            if (buf != null)
            {
                var data = new byte[buf.count * buf.stride];
                buf.GetData(data);
                File.WriteAllBytes(Path.Combine(dir, i + ".bin"), data);
                json.Append(",\"stride\":").Append(buf.stride).Append(",\"count\":").Append(buf.count);
                buf.Dispose();
            }
            json.Append('}');
            i++;
        }
        File.WriteAllText(Path.Combine(outDir, "skin.json"), json.Append(']').ToString());

        // Every transform: local TRS and Unity's world values, as float bits (transforms.json).
        var tj = new StringBuilder("[");
        foreach (var t in root.GetComponentsInChildren<Transform>(true))
        {
            if (tj.Length > 1) tj.Append(',');
            tj.Append("{\"path\":\"").Append(Esc(PathOf(t, root.transform)))
                .Append("\",\"lp\":").Append(VBits(t.localPosition)).Append(",\"lr\":").Append(QBits(t.localRotation))
                .Append(",\"ls\":").Append(VBits(t.localScale)).Append(",\"p\":").Append(VBits(t.position))
                .Append(",\"r\":").Append(QBits(t.rotation)).Append(",\"s\":").Append(VBits(t.lossyScale))
                .Append(",\"l2w\":").Append(Bits(t.localToWorldMatrix)).Append(",\"w2l\":").Append(Bits(t.worldToLocalMatrix))
                .Append('}');
        }
        File.WriteAllText(Path.Combine(outDir, "transforms.json"), tj.Append(']').ToString());
    }

    static string VBits(Vector3 v) =>
        "[" + BitConverter.SingleToInt32Bits(v.x) + "," + BitConverter.SingleToInt32Bits(v.y) + "," +
        BitConverter.SingleToInt32Bits(v.z) + "]";

    static string QBits(Quaternion q) =>
        "[" + BitConverter.SingleToInt32Bits(q.x) + "," + BitConverter.SingleToInt32Bits(q.y) + "," +
        BitConverter.SingleToInt32Bits(q.z) + "," + BitConverter.SingleToInt32Bits(q.w) + "]";

    // Unity's imported (compressed) texel data, every mip, for each 2D texture the avatar's
    // materials use: <out>/rawtex/<guid>.bin plus rawtex.json (format, size, mips). Runs last:
    // it reimports textures as readable, which doesn't change their compressed data.
    static void RawTextures(GameObject root, string outDir)
    {
        var dir = Path.Combine(outDir, "rawtex");
        Directory.CreateDirectory(dir);
        var seen = new HashSet<string>();
        var json = new StringBuilder("[");
        foreach (var r in root.GetComponentsInChildren<Renderer>(true))
        {
            foreach (var m in r.sharedMaterials)
            {
                if (m == null) continue;
                foreach (var prop in m.GetTexturePropertyNames())
                {
                    var tex = m.GetTexture(prop) as Texture2D;
                    if (tex == null) continue;
                    var path = AssetDatabase.GetAssetPath(tex);
                    if (string.IsNullOrEmpty(path) || !seen.Add(path)) continue;
                    var importer = AssetImporter.GetAtPath(path) as TextureImporter;
                    if (importer == null) continue;
                    if (!importer.isReadable)
                    {
                        importer.isReadable = true;
                        importer.SaveAndReimport();
                        tex = AssetDatabase.LoadAssetAtPath<Texture2D>(path);
                    }
                    var guid = AssetDatabase.AssetPathToGUID(path);
                    File.WriteAllBytes(Path.Combine(dir, guid + ".bin"), tex.GetRawTextureData());
                    if (json.Length > 1) json.Append(',');
                    json.Append("{\"guid\":\"").Append(guid).Append("\",\"path\":\"").Append(Esc(path))
                        .Append("\",\"format\":\"").Append(tex.format).Append("\",\"width\":").Append(tex.width)
                        .Append(",\"height\":").Append(tex.height).Append(",\"mips\":").Append(tex.mipmapCount)
                        .Append(",\"srgb\":").Append(tex.isDataSRGB ? "true" : "false").Append('}');
                }
            }
        }
        File.WriteAllText(Path.Combine(outDir, "rawtex.json"), json.Append(']').ToString());
    }

    // AnimationClip.SampleAnimation ignores humanoid (muscle) curves in the editor; sample
    // the way the Animation window does instead (no foot IK; the preview solver has none yet). Leaves animation mode on: the caller shoots, then calls
    // EndSample, which restores the scene.
    static void Sample(GameObject root, AnimationClip clip, float t)
    {
        if (!AnimationMode.InAnimationMode()) AnimationMode.StartAnimationMode();
        AnimationMode.BeginSampling();
        AnimationMode.SampleAnimationClip(root, clip, t);
        AnimationMode.EndSampling();
        // The Animation window previews root motion by moving the root; a VRChat avatar's
        // Animator has no root motion, so the root stays where it is.
        if (root.transform.position != Vector3.zero || root.transform.rotation != Quaternion.identity)
            Debug.Log("RefAvatar: " + clip.name + " @" + F(t) + " moved the root to " + V(root.transform.position));
        root.transform.SetPositionAndRotation(Vector3.zero, Quaternion.identity);
    }

    static void EndSample()
    {
        if (AnimationMode.InAnimationMode()) AnimationMode.StopAnimationMode();
    }

    static Bounds RestBounds(GameObject root)
    {
        var rs = root.GetComponentsInChildren<SkinnedMeshRenderer>(false);
        var b = new Bounds();
        bool first = true;
        foreach (var r in rs)
        {
            if (!r.enabled || !r.gameObject.activeInHierarchy || r.sharedMesh == null) continue;
            var baked = new Mesh();
            r.BakeMesh(baked, true);
            var m = r.transform.localToWorldMatrix;
            foreach (var v in baked.vertices)
            {
                var w = m.MultiplyPoint3x4(v);
                if (first) { b = new Bounds(w, Vector3.zero); first = false; } else b.Encapsulate(w);
            }
        }
        return b;
    }

    static void Shot(Camera cam, Vector3 pos, string path, int w, int h)
    {
        cam.transform.position = pos;
        cam.transform.rotation = Quaternion.Euler(0f, 180f, 0f);
        var desc = new RenderTextureDescriptor(w, h, RenderTextureFormat.ARGB32, 24)
        {
            sRGB = true,
            msaaSamples = TargetMsaa,
        };
        var rt = new RenderTexture(desc);
        cam.targetTexture = rt;
        cam.aspect = (float)w / h;
        cam.Render();
        RenderTexture.active = rt;
        var tex = new Texture2D(w, h, TextureFormat.RGBA32, false, false);
        tex.ReadPixels(new Rect(0, 0, w, h), 0, 0);
        tex.Apply();
        File.WriteAllBytes(path, tex.EncodeToPNG());
        RenderTexture.active = null;
        cam.targetTexture = null;
        UnityEngine.Object.DestroyImmediate(rt);
        UnityEngine.Object.DestroyImmediate(tex);
    }

    // Humanoid fixtures for fitting Mecanim's math (no graphics needed): <out>/humanoid-fit.json
    // with "set": random HumanPoseHandler.SetHumanPose inputs (muscles, body position and
    // rotation) and the human bones' resulting local transforms, and "get": random human bone
    // rotations and the HumanPose GetHumanPose reads back from them. Floats round-trip ("R").
    public static void Humanoid()
    {
        var prefabPath = Environment.GetEnvironmentVariable("REF_PREFAB");
        var outDir = Environment.GetEnvironmentVariable("REF_OUT");
        Directory.CreateDirectory(outDir);
        var prefab = AssetDatabase.LoadAssetAtPath<GameObject>(prefabPath);
        if (prefab == null) throw new Exception("prefab not found after import: " + prefabPath);
        EditorSceneManager.NewScene(NewSceneSetup.EmptyScene, NewSceneMode.Single);
        var root = (GameObject)UnityEngine.Object.Instantiate(prefab);
        root.transform.position = Vector3.zero;
        root.transform.rotation = Quaternion.identity;
        var animator = root.GetComponent<Animator>();
        if (animator == null || animator.avatar == null || !animator.avatar.isHuman)
            throw new Exception("not a humanoid: " + prefabPath);
        // Without graphics nothing is visible, and a culling Animator stops writing transforms.
        animator.cullingMode = AnimatorCullingMode.AlwaysAnimate;
        var rest = Snapshot(root.transform);
        var handler = new HumanPoseHandler(animator.avatar, root.transform);
        var rng = new System.Random(4321);
        Func<float, float, float> uni = (a, b) => a + (float)rng.NextDouble() * (b - a);
        var json = new StringBuilder("{\"muscle_names\":[");
        for (int i = 0; i < HumanTrait.MuscleCount; i++)
            json.Append(i > 0 ? "," : "").Append('"').Append(HumanTrait.MuscleName[i]).Append('"');
        json.Append("],\"human_scale\":").Append(F(animator.humanScale)).Append(",\"set\":[");
        // REF_SWEEP=1: instead of random poses, grids over muscle pairs (others 0, body at the
        // origin, unrotated), to isolate how the body frame depends on single muscles.
        var sweep = new List<float[]>();
        if (Environment.GetEnvironmentVariable("REF_SWEEP") == "1")
        {
            Func<string, int> mi = n => Array.IndexOf(HumanTrait.MuscleName, n);
            string[][] pairs =
            {
                new[] { "Spine Twist Left-Right", "Left Arm Down-Up" },
                new[] { "Spine Twist Left-Right", "Left Arm Front-Back" },
                new[] { "Spine Twist Left-Right", "Left Shoulder Down-Up" },
                new[] { "Spine Twist Left-Right", "Spine Front-Back" },
                new[] { "Spine Twist Left-Right", "Chest Twist Left-Right" },
                new[] { "Spine Twist Left-Right", "Spine Left-Right" },
                new[] { "Left Upper Leg Twist In-Out", "Spine Twist Left-Right" },
            };
            foreach (var pr in pairs)
                for (int a = -4; a <= 4; a++)
                    for (int b = -4; b <= 4; b++)
                    {
                        var m = new float[HumanTrait.MuscleCount];
                        m[mi(pr[0])] = a / 4f;
                        m[mi(pr[1])] = b / 4f;
                        sweep.Add(m);
                    }
        }
        int setCount = sweep.Count > 0 ? sweep.Count : 400;
        for (int p = 0; p < setCount; p++)
        {
            Restore(root.transform, rest);
            var pose = new HumanPose();
            handler.GetHumanPose(ref pose);
            if (sweep.Count > 0)
            {
                Array.Copy(sweep[p], pose.muscles, pose.muscles.Length);
                pose.bodyPosition = new Vector3(0f, 1f, 0f);
                pose.bodyRotation = Quaternion.identity;
            }
            else
            {
                // Every third pose moves only a random subset of muscles.
                bool sparse = p % 3 == 2;
                for (int m = 0; m < pose.muscles.Length; m++)
                    pose.muscles[m] = sparse && rng.NextDouble() < 0.7 ? 0f : uni(-1f, 1f);
                pose.bodyPosition = new Vector3(uni(-0.5f, 0.5f), uni(0.5f, 1.5f), uni(-0.5f, 0.5f));
                pose.bodyRotation = Quaternion.Euler(uni(-60f, 60f), uni(-180f, 180f), uni(-60f, 60f));
            }
            var muscles = (float[])pose.muscles.Clone();
            var bp = pose.bodyPosition;
            var br = pose.bodyRotation;
            handler.SetHumanPose(ref pose);
            var back = new HumanPose();
            handler.GetHumanPose(ref back);
            json.Append(p > 0 ? "," : "").Append("{\"muscles\":[")
                .Append(string.Join(",", Array.ConvertAll(muscles, F)))
                .Append("],\"body_position\":[").Append(V(bp))
                .Append("],\"body_rotation\":[").Append(Q(br))
                .Append("],\"nodes\":").Append(HumanNodes(animator, root.transform))
                .Append(",\"get_muscles\":[").Append(string.Join(",", Array.ConvertAll(back.muscles, F)))
                .Append("],\"get_body_position\":[").Append(V(back.bodyPosition))
                .Append("],\"get_body_rotation\":[").Append(Q(back.bodyRotation)).Append("]}");
        }
        json.Append("],\"get\":[");
        for (int p = 0; p < 200; p++)
        {
            Restore(root.transform, rest);
            for (int b = 0; b < (int)HumanBodyBones.LastBone; b++)
            {
                var t = animator.GetBoneTransform((HumanBodyBones)b);
                if (t == null) continue;
                t.localRotation = t.localRotation * Quaternion.Euler(uni(-40f, 40f), uni(-40f, 40f), uni(-40f, 40f));
                if (b == (int)HumanBodyBones.Hips)
                    t.localPosition += new Vector3(uni(-0.2f, 0.2f), uni(-0.2f, 0.2f), uni(-0.2f, 0.2f));
            }
            var pose = new HumanPose();
            handler.GetHumanPose(ref pose);
            json.Append(p > 0 ? "," : "").Append("{\"nodes\":").Append(HumanNodes(animator, root.transform))
                .Append(",\"muscles\":[").Append(string.Join(",", Array.ConvertAll(pose.muscles, F)))
                .Append("],\"body_position\":[").Append(V(pose.bodyPosition))
                .Append("],\"body_rotation\":[").Append(Q(pose.bodyRotation)).Append("]}");
        }
        // "probe": bone transforms written directly (upper arm/leg positions moved, chest and
        // hips rotated about arbitrary axes), then GetHumanPose: what the body frame reads.
        json.Append("],\"probe\":[");
        for (int p = 0; p < 300; p++)
        {
            Restore(root.transform, rest);
            var zero = new HumanPose();
            handler.GetHumanPose(ref zero);
            for (int m = 0; m < zero.muscles.Length; m++) zero.muscles[m] = 0f;
            zero.bodyPosition = new Vector3(0f, 1f, 0f);
            zero.bodyRotation = Quaternion.identity;
            handler.SetHumanPose(ref zero);
            Func<HumanBodyBones, Transform> bt = animator.GetBoneTransform;
            int kind = p % 3;
            if (p >= 300 - 111)
            {
                // Single-axis chest rotations (world X, Y, Z), -90..90° in
                // 5° steps, hips at rest: clean 1-D curves of the body frame.
                int k = p - (300 - 111), ax = k / 37, st = k % 37;
                float ang = -90f + 5f * st;
                var chest = bt(HumanBodyBones.Chest);
                var w = ax == 0 ? Vector3.right : ax == 1 ? Vector3.up : Vector3.forward;
                chest.rotation = Quaternion.AngleAxis(ang, w) * chest.rotation;
                kind = 3;
            }
            if (kind == 0)
                foreach (var b in new[] { HumanBodyBones.LeftUpperArm, HumanBodyBones.RightUpperArm,
                             HumanBodyBones.LeftUpperLeg, HumanBodyBones.RightUpperLeg })
                    bt(b).position += new Vector3(uni(-0.04f, 0.04f), uni(-0.04f, 0.04f), uni(-0.04f, 0.04f));
            if (kind == 1 || kind == 2)
            {
                var axis = new Vector3(uni(-1f, 1f), uni(-1f, 1f), uni(-1f, 1f)).normalized;
                bt(HumanBodyBones.Chest).rotation = Quaternion.AngleAxis(uni(-50f, 50f), axis) * bt(HumanBodyBones.Chest).rotation;
                var axis2 = new Vector3(uni(-1f, 1f), uni(-1f, 1f), uni(-1f, 1f)).normalized;
                bt(HumanBodyBones.Hips).rotation = Quaternion.AngleAxis(uni(-30f, 30f), axis2) * bt(HumanBodyBones.Hips).rotation;
            }
            var pose = new HumanPose();
            handler.GetHumanPose(ref pose);
            json.Append(p > 0 ? "," : "").Append("{\"nodes\":").Append(HumanNodes(animator, root.transform))
                .Append(",\"muscles\":[").Append(string.Join(",", Array.ConvertAll(pose.muscles, F)))
                .Append("],\"body_position\":[").Append(V(pose.bodyPosition))
                .Append("],\"body_rotation\":[").Append(Q(pose.bodyRotation)).Append("]}");
        }
        // REF_CLIPS through a PlayableGraph (no foot IK, no root motion) at 12 times each:
        // the Animator curves' editor values there, the HumanPose the Animator then holds, and
        // the human bones.
        json.Append("],\"clips\":[");
        bool firstClip = true;
        foreach (var clipPath in (Environment.GetEnvironmentVariable("REF_CLIPS") ?? "")
                     .Split(new[] { ';' }, StringSplitOptions.RemoveEmptyEntries))
        {
            var clip = AssetDatabase.LoadAssetAtPath<AnimationClip>(clipPath);
            if (clip == null) { Debug.LogWarning("RefAvatar: no clip " + clipPath); continue; }
            var bindings = Array.FindAll(AnimationUtility.GetCurveBindings(clip),
                b => b.type == typeof(Animator) && b.path == "");
            for (int k = 0; k < 12; k++)
            {
                float t = clip.length * k / 12f;
                Restore(root.transform, rest);
                animator.applyRootMotion = false;
                var graph = PlayableGraph.Create("RefAvatar");
                graph.SetTimeUpdateMode(DirectorUpdateMode.Manual);
                var output = AnimationPlayableOutput.Create(graph, "anim", animator);
                var playable = AnimationClipPlayable.Create(graph, clip);
                playable.SetApplyFootIK(false);
                playable.SetTime(t);
                output.SetSourcePlayable(playable);
                graph.Evaluate(0);
                root.transform.SetPositionAndRotation(Vector3.zero, Quaternion.identity);
                var pose = new HumanPose();
                handler.GetHumanPose(ref pose);
                json.Append(firstClip ? "" : ",").Append("{\"path\":\"").Append(clipPath)
                    .Append("\",\"time\":").Append(F(t)).Append(",\"curves\":{");
                for (int b = 0; b < bindings.Length; b++)
                {
                    var curve = AnimationUtility.GetEditorCurve(clip, bindings[b]);
                    json.Append(b > 0 ? "," : "").Append('"').Append(bindings[b].propertyName).Append("\":")
                        .Append(F(curve.Evaluate(t)));
                }
                json.Append("},\"muscles\":[").Append(string.Join(",", Array.ConvertAll(pose.muscles, F)))
                    .Append("],\"body_position\":[").Append(V(pose.bodyPosition))
                    .Append("],\"body_rotation\":[").Append(Q(pose.bodyRotation))
                    .Append("],\"nodes\":").Append(HumanNodes(animator, root.transform)).Append('}');
                firstClip = false;
                graph.Destroy();
            }
        }
        json.Append("]}");
        File.WriteAllText(Path.Combine(outDir, "humanoid-fit.json"), json.ToString());
        handler.Dispose();
    }

    struct Local { public Vector3 p; public Quaternion r; public Vector3 s; }

    static Dictionary<Transform, Local> Snapshot(Transform root)
    {
        var d = new Dictionary<Transform, Local>();
        foreach (var t in root.GetComponentsInChildren<Transform>(true))
            d[t] = new Local { p = t.localPosition, r = t.localRotation, s = t.localScale };
        return d;
    }

    static void Restore(Transform root, Dictionary<Transform, Local> d)
    {
        foreach (var kv in d)
        {
            kv.Key.localPosition = kv.Value.p;
            kv.Key.localRotation = kv.Value.r;
            kv.Key.localScale = kv.Value.s;
        }
    }

    static string V(Vector3 v) => F(v.x) + "," + F(v.y) + "," + F(v.z);
    static string Q(Quaternion q) => F(q.x) + "," + F(q.y) + "," + F(q.z) + "," + F(q.w);

    /// Local position and rotation of the human bones (and their ancestors), by path.
    static string HumanNodes(Animator animator, Transform root)
    {
        var set = new HashSet<Transform>();
        for (int b = 0; b < (int)HumanBodyBones.LastBone; b++)
        {
            var t = animator.GetBoneTransform((HumanBodyBones)b);
            for (; t != null && t != root; t = t.parent) set.Add(t);
        }
        var sb = new StringBuilder("{");
        bool first = true;
        foreach (var t in set)
        {
            var path = AnimationUtility.CalculateTransformPath(t, root);
            sb.Append(first ? "" : ",").Append('"').Append(path.Replace("\\", "\\\\").Replace("\"", "\\\""))
                .Append("\":[").Append(V(t.localPosition)).Append(',').Append(Q(t.localRotation)).Append(']');
            first = false;
        }
        return sb.Append('}').ToString();
    }

    static string Nodes(Transform root)
    {
        var sb = new StringBuilder("{");
        bool first = true;
        foreach (var t in root.GetComponentsInChildren<Transform>(true))
        {
            if (t == root) continue;
            var path = AnimationUtility.CalculateTransformPath(t, root);
            sb.Append(first ? "" : ",").Append('"').Append(path.Replace("\\", "\\\\").Replace("\"", "\\\""))
                .Append("\":[").Append(V(t.localPosition)).Append(',').Append(Q(t.localRotation)).Append(']');
            first = false;
        }
        return sb.Append('}').ToString();
    }
}
