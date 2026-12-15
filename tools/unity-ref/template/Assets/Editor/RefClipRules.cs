// Dev-only: how Unity compiles AnimationClip curves to its runtime clip (dense, streamed or
// constant), from AnimationUtility.GetAnimationClipStats on synthetic one-curve clips.
// Writes <REF_OUT>/clip-rules.json, clip-samples.json, clip-weighted.json and
// clip-weighted.unity3d (those clips compiled). Run with tools/unity-ref/run-ref.ps1 -Method
// RefClipRules.Run. Never from product code or cargo test.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Reflection;
using System.Text;
using UnityEditor;
using UnityEngine;
using UnityEngine.Playables;

public static class RefClipRules
{
    static string F(float v) => v.ToString("R", CultureInfo.InvariantCulture);

    static readonly MethodInfo StatsMethod = typeof(AnimationUtility).GetMethod(
        "GetAnimationClipStats", BindingFlags.Static | BindingFlags.NonPublic | BindingFlags.Public);

    static string Stats(AnimationClip clip)
    {
        var stats = StatsMethod.Invoke(null, new object[] { clip });
        var sb = new StringBuilder("{");
        bool first = true;
        foreach (var f in stats.GetType().GetFields(BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic))
        {
            var v = f.GetValue(stats);
            if (!(v is int) && !(v is float) && !(v is bool)) continue;
            sb.Append(first ? "" : ",").Append('"').Append(f.Name).Append("\":")
                .Append(v is float fv ? F(fv) : v is bool bv ? (bv ? "true" : "false") : v.ToString());
            first = false;
        }
        return sb.Append('}').ToString();
    }

    // One case: a clip at `rate` with one float curve per key list.
    static string Case(string name, float rate, params Keyframe[][] curves) => Case(name, rate, true, curves);

    static void SetHighQuality(AnimationClip clip, bool hq)
    {
        var so = new SerializedObject(clip);
        so.FindProperty("m_UseHighQualityCurve").boolValue = hq;
        so.ApplyModifiedPropertiesWithoutUndo();
    }

    static string Case(string name, float rate, bool hq, params Keyframe[][] curves)
    {
        var clip = new AnimationClip { frameRate = rate };
        for (int c = 0; c < curves.Length; c++)
            AnimationUtility.SetEditorCurve(clip, EditorCurveBinding.FloatCurve("", typeof(Animator), "p" + c),
                new AnimationCurve(curves[c]));
        // Unity compiles the runtime clip for assets only.
        var path = "Assets/RefClipRules/case" + (counter++) + ".anim";
        SetHighQuality(clip, hq);
        AssetDatabase.CreateAsset(clip, path);
        AssetDatabase.SaveAssets();
        clip = AssetDatabase.LoadAssetAtPath<AnimationClip>(path);
        var sb = new StringBuilder("{\"name\":\"").Append(name).Append("\",\"hq\":").Append(hq ? "true" : "false")
            .Append(",\"rate\":").Append(F(rate))
            .Append(",\"curves\":[");
        for (int c = 0; c < curves.Length; c++)
        {
            sb.Append(c > 0 ? "," : "").Append('[');
            for (int k = 0; k < curves[c].Length; k++)
                sb.Append(k > 0 ? "," : "").Append('[').Append(F(curves[c][k].time)).Append(',')
                    .Append(F(curves[c][k].value)).Append(',').Append(F(curves[c][k].inTangent)).Append(',')
                    .Append(F(curves[c][k].outTangent)).Append(']');
            sb.Append(']');
        }
        sb.Append("],\"stats\":").Append(Stats(clip)).Append('}');
        return sb.ToString();
    }

    static int counter;

    static Keyframe[] Keys(int n, Func<int, float> time, Func<int, float> value, float slope = 0f)
    {
        var k = new Keyframe[n];
        for (int i = 0; i < n; i++) k[i] = new Keyframe(time(i), value(i), slope, slope);
        return k;
    }

    // Runtime values of low- and high-quality clips driving a Transform, sampled through a
    // PlayableGraph at many times (inside, between and beyond keys).
    static string Samples(Func<int, float> rnd)
    {
        var root = new GameObject("root");
        var animator = root.AddComponent<Animator>();
        animator.cullingMode = AnimatorCullingMode.AlwaysAnimate;
        var child = new GameObject("c").transform;
        child.SetParent(root.transform, false);
        var sb = new StringBuilder("[");
        int ci = 0;
        var specs = new List<(string, float, bool, Keyframe[])>();
        foreach (bool hq in new[] { false, true })
        {
            specs.Add(("off-frame sloped", 30f, hq, Keys(6, i => (i * 4.3f + 0.37f) / 30f, rnd, 0.7f)));
            specs.Add(("every-frame", 30f, hq, Keys(20, i => i / 30f, rnd)));
            specs.Add(("late start", 30f, hq, Keys(5, i => (i * 3f + 10.5f) / 30f, rnd, -1.1f)));
            specs.Add(("24fps sloped", 24f, hq, Keys(7, i => (i * 2.6f + 0.2f) / 24f, rnd, 2f)));
        }
        foreach (var (name, rate, hq, keys) in specs)
        {
            var clip = new AnimationClip { frameRate = rate };
            AnimationUtility.SetEditorCurve(clip, EditorCurveBinding.FloatCurve("c", typeof(Transform), "m_LocalPosition.x"),
                new AnimationCurve(keys));
            var path = "Assets/RefClipRules/sample" + (counter++) + ".anim";
            SetHighQuality(clip, hq);
            AssetDatabase.CreateAsset(clip, path);
            AssetDatabase.SaveAssets();
            clip = AssetDatabase.LoadAssetAtPath<AnimationClip>(path);
            sb.Append(ci++ > 0 ? ",\n" : "").Append("{\"name\":\"").Append(name).Append("\",\"hq\":")
                .Append(hq ? "true" : "false").Append(",\"rate\":").Append(F(rate)).Append(",\"length\":")
                .Append(F(clip.length)).Append(",\"keys\":[");
            for (int k = 0; k < keys.Length; k++)
                sb.Append(k > 0 ? "," : "").Append('[').Append(F(keys[k].time)).Append(',').Append(F(keys[k].value))
                    .Append(',').Append(F(keys[k].inTangent)).Append(',').Append(F(keys[k].outTangent)).Append(']');
            sb.Append("],\"samples\":[");
            for (int k = 0; k <= 200; k++)
            {
                float t = clip.length * k / 200f;
                var graph = UnityEngine.Playables.PlayableGraph.Create("RefClipRules");
                graph.SetTimeUpdateMode(UnityEngine.Playables.DirectorUpdateMode.Manual);
                var output = UnityEngine.Animations.AnimationPlayableOutput.Create(graph, "anim", animator);
                var playable = UnityEngine.Animations.AnimationClipPlayable.Create(graph, clip);
                playable.SetTime(t);
                output.SetSourcePlayable(playable);
                graph.Evaluate(0);
                sb.Append(k > 0 ? "," : "").Append('[').Append(F(t)).Append(',').Append(F(child.localPosition.x)).Append(']');
                graph.Destroy();
            }
            sb.Append("]}");
        }
        UnityEngine.Object.DestroyImmediate(root);
        return sb.Append(']').ToString();
    }

    // Weighted-tangent keys: the editor's AnimationCurve.Evaluate and the runtime value of the
    // same curve in a low- and a high-quality clip, at many times, plus each clip's saved .anim
    // (the editor merges float curves into Vector3/Quaternion curves before saving).
    static string Weighted()
    {
        var rng = new System.Random(91);
        Func<float, float, float> r = (a, b) => a + (b - a) * (float)rng.NextDouble();
        var root = new GameObject("root");
        var animator = root.AddComponent<Animator>();
        animator.cullingMode = AnimatorCullingMode.AlwaysAnimate;
        Func<string, Transform> child = n =>
        {
            var t = new GameObject(n).transform;
            t.SetParent(root.transform, false);
            return t;
        };
        Transform c = child("c"), d = child("d"), e = child("e"), q = child("r");
        var outDir = Path.Combine(Environment.GetEnvironmentVariable("REF_OUT"), "clip-weighted");
        Directory.CreateDirectory(outDir);
        var sb = new StringBuilder("[");
        int ci = 0;
        var paths = new List<string>();
        // (name, mode, which keys are weighted, key time step and offset in frames)
        var specs = new List<(string, WeightedMode, Func<int, bool>, float, float)>
        {
            ("both", WeightedMode.Both, i => true, 5.3f, 0.4f),
            ("in", WeightedMode.In, i => true, 5.3f, 0.4f),
            ("out", WeightedMode.Out, i => true, 5.3f, 0.4f),
            // Only key 2's out tangent weighted: is the whole curve baked or one segment?
            ("mixed", WeightedMode.Out, i => i == 2, 5.3f, 0.4f),
            // Keys on half frames: which way a key and a frame half a frame apart resolve.
            ("half", WeightedMode.Both, i => true, 5.5f, 0.5f),
            // Only the first key's in tangent weighted: no weighted segment at all.
            ("lone", WeightedMode.In, i => i == 0, 5.3f, 0.4f),
        };
        Func<WeightedMode, Func<int, bool>, float, float, Keyframe[]> weightedKeys = (mode, weighted, step, offset) =>
        {
            var keys = new Keyframe[6];
            for (int i = 0; i < keys.Length; i++)
            {
                // Segment 2→3 has both weights 1/3 (Unity's solver goes linear), 3→4 has
                // out + in = 2/3 (quadratic); the rest are cubic.
                float wi = i == 3 ? 1f / 3f : i == 4 ? 0.5f : r(0.02f, 1f);
                float wo = i == 2 ? 1f / 3f : i == 3 ? 1f / 6f : r(0.02f, 1f);
                keys[i] = new Keyframe((i * step + offset) / 30f, r(-1f, 1f), r(-4f, 4f), r(-4f, 4f), wi, wo)
                    { weightedMode = weighted(i) ? mode : WeightedMode.None };
            }
            return keys;
        };
        Action<AnimationClip, string, string, Type, AnimationCurve> set = (clip, path, prop, type, curve) =>
            AnimationUtility.SetEditorCurve(clip, EditorCurveBinding.FloatCurve(path, type, prop), curve);
        foreach (var (name, mode, weighted, step, offset) in specs)
        foreach (bool hq in new[] { false, true })
        {
            var keys = weightedKeys(mode, weighted, step, offset);
            var curve = new AnimationCurve(keys);
            var clip = new AnimationClip { frameRate = 30f };
            set(clip, "c", "m_LocalPosition.x", typeof(Transform), curve);
            // A plain every-frame component in the same Vector3 curve (its key times split the
            // weighted segments), and one in a curve of its own (dense in a low-quality clip?).
            set(clip, "c", "m_LocalPosition.y", typeof(Transform), new AnimationCurve(Keys(20, i => i / 30f, i => r(-1f, 1f))));
            set(clip, "d", "m_LocalPosition.x", typeof(Transform), new AnimationCurve(Keys(20, i => i / 30f, i => r(-1f, 1f))));
            // A constant curve.
            foreach (var axis in new[] { "x", "y", "z" })
                set(clip, "e", "m_LocalScale." + axis, typeof(Transform), new AnimationCurve(Keys(3, i => 4 * i / 30f, i => 1.5f)));
            // A weighted quaternion curve: x, y, z weighted at the spec's key times, w plain on
            // other times.
            foreach (var axis in new[] { "x", "y", "z" })
                set(clip, "r", "m_LocalRotation." + axis, typeof(Transform), new AnimationCurve(weightedKeys(mode, weighted, step, offset)));
            set(clip, "r", "m_LocalRotation.w", typeof(Transform), new AnimationCurve(Keys(6, i => (3 + 5 * i) / 30f, i => r(0.5f, 1f))));
            var path = "Assets/RefClipRules/weighted-" + name + (hq ? "-hq" : "-lq") + ".anim";
            paths.Add(path);
            SetHighQuality(clip, hq);
            AssetDatabase.CreateAsset(clip, path);
            AssetDatabase.SaveAssets();
            File.Copy(path, Path.Combine(outDir, Path.GetFileName(path)), true);
            clip = AssetDatabase.LoadAssetAtPath<AnimationClip>(path);
            sb.Append(ci++ > 0 ? ",\n" : "").Append("{\"name\":\"").Append(name).Append("\",\"mode\":").Append((int)mode).Append(",\"hq\":")
                .Append(hq ? "true" : "false").Append(",\"file\":\"").Append(Path.GetFileName(path))
                .Append("\",\"length\":").Append(F(clip.length)).Append(",\"keys\":[");
            for (int k = 0; k < keys.Length; k++)
                sb.Append(k > 0 ? "," : "").Append('[').Append(F(keys[k].time)).Append(',').Append(F(keys[k].value))
                    .Append(',').Append(F(keys[k].inTangent)).Append(',').Append(F(keys[k].outTangent))
                    .Append(',').Append(F(keys[k].inWeight)).Append(',').Append(F(keys[k].outWeight))
                    .Append(',').Append((int)keys[k].weightedMode).Append(']');
            // Samples: t, editor Evaluate of c.x, then runtime c.x, c.y, d.x, e.x, r.xyzw.
            sb.Append("],\"samples\":[");
            for (int k = 0; k <= 200; k++)
            {
                float t = clip.length * k / 200f;
                var graph = PlayableGraph.Create("RefClipRules");
                graph.SetTimeUpdateMode(DirectorUpdateMode.Manual);
                var output = UnityEngine.Animations.AnimationPlayableOutput.Create(graph, "anim", animator);
                var playable = UnityEngine.Animations.AnimationClipPlayable.Create(graph, clip);
                playable.SetTime(t);
                output.SetSourcePlayable(playable);
                graph.Evaluate(0);
                var lr = q.localRotation;
                sb.Append(k > 0 ? "," : "").Append('[').Append(F(t)).Append(',').Append(F(curve.Evaluate(t)))
                    .Append(',').Append(F(c.localPosition.x)).Append(',').Append(F(c.localPosition.y))
                    .Append(',').Append(F(d.localPosition.x)).Append(',').Append(F(e.localScale.x))
                    .Append(',').Append(F(lr.x)).Append(',').Append(F(lr.y)).Append(',').Append(F(lr.z)).Append(',').Append(F(lr.w)).Append(']');
                graph.Destroy();
            }
            sb.Append("]}");
        }
        UnityEngine.Object.DestroyImmediate(root);
        // The compiled clips (m_MuscleClip: streamed/dense/constant data), uncompressed.
        var build = new AssetBundleBuild { assetNames = paths.ToArray(), assetBundleName = "clip-weighted.unity3d" };
        var tmp = Path.Combine(Application.temporaryCachePath, "refclips");
        Directory.CreateDirectory(tmp);
        if (BuildPipeline.BuildAssetBundles(tmp, new[] { build }, BuildAssetBundleOptions.UncompressedAssetBundle,
                BuildTarget.StandaloneWindows64) == null)
            throw new Exception("BuildAssetBundles failed");
        File.Copy(Path.Combine(tmp, build.assetBundleName),
            Path.Combine(Environment.GetEnvironmentVariable("REF_OUT"), build.assetBundleName), true);
        return sb.Append(']').ToString();
    }

    public static void Run()
    {
        var outDir = Environment.GetEnvironmentVariable("REF_OUT");
        Directory.CreateDirectory(outDir);
        var rng = new System.Random(77);
        Func<int, float> rnd = i => (float)rng.NextDouble();
        AssetDatabase.DeleteAsset("Assets/RefClipRules");
        AssetDatabase.CreateFolder("Assets", "RefClipRules");
        var cases = new List<string>();
        foreach (var clipPath in (Environment.GetEnvironmentVariable("REF_CLIPS") ?? "")
                     .Split(new[] { ';' }, StringSplitOptions.RemoveEmptyEntries))
        {
            var clip = AssetDatabase.LoadAssetAtPath<AnimationClip>(clipPath);
            if (clip != null)
                cases.Add("{\"name\":\"" + clipPath + "\",\"rate\":" + F(clip.frameRate) + ",\"stats\":" + Stats(clip) + "}");
        }
        foreach (float rate in new[] { 30f, 60f, 24f })
        {
            // Keys on every frame, 2..80 keys.
            foreach (int n in new[] { 2, 3, 4, 5, 6, 8, 10, 12, 16, 20, 30, 47, 80 })
            {
                cases.Add(Case($"every-frame n{n}", rate, Keys(n, i => i / rate, rnd)));
                cases.Add(Case($"every-2nd-frame n{n}", rate, Keys(n, i => 2 * i / rate, rnd)));
                cases.Add(Case($"every-3rd-frame n{n}", rate, Keys(n, i => 3 * i / rate, rnd)));
                cases.Add(Case($"off-frame n{n}", rate, Keys(n, i => (i + 0.37f) / rate, rnd)));
                cases.Add(Case($"every-frame-sloped n{n}", rate, Keys(n, i => i / rate, rnd, 1.5f)));
            }
            cases.Add(Case("constant n5", rate, Keys(5, i => i / rate, i => 0.25f)));
            cases.Add(Case("every-frame + sparse", rate, Keys(30, i => i / rate, rnd), Keys(4, i => 10 * i / rate, rnd)));
            cases.Add(Case("sparse x2", rate, Keys(4, i => 10 * i / rate, rnd), Keys(4, i => 10 * i / rate, rnd)));
        }
        // Low-quality clips: which curves become dense.
        foreach (float rate in new[] { 30f, 24f })
        {
            foreach (int n in new[] { 2, 3, 5, 10, 47 })
            {
                cases.Add(Case($"lq every-frame n{n}", rate, false, Keys(n, i => i / rate, rnd)));
                cases.Add(Case($"lq off-frame n{n}", rate, false, Keys(n, i => (i + 0.37f) / rate, rnd)));
                cases.Add(Case($"lq sparse n{n}", rate, false, Keys(n, i => 7.3f * i / rate, rnd, 0.8f)));
            }
            cases.Add(Case("lq constant", rate, false, Keys(5, i => i / rate, i => 0.25f)));
            cases.Add(Case("lq mixed", rate, false, Keys(30, i => i / rate, rnd), Keys(4, i => 10 * i / rate, rnd)));
        }
        File.WriteAllText(Path.Combine(outDir, "clip-rules.json"), "[" + string.Join(",\n", cases) + "]");
        File.WriteAllText(Path.Combine(outDir, "clip-samples.json"), Samples(rnd));
        File.WriteAllText(Path.Combine(outDir, "clip-weighted.json"), Weighted());
        AssetDatabase.DeleteAsset("Assets/RefClipRules");
        Debug.Log("RefClipRules: " + cases.Count + " cases");
    }
}
