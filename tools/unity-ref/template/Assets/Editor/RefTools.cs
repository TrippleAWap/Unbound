// Dev-only: describes an avatar after its Unity tools ran, to compare with what Unbound's worker
// makes of it. RefTools.Build runs the VRChat SDK's build hooks on REF_PREFAB first (the tools come
// from run-ref.ps1 -Tools); RefTools.Describe takes the prefab as it is, such as Unbound's outcome.
// Writes <out>/<REF_NAME>.txt: a line per object, renderer, animator layer, parameter and control.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Text.RegularExpressions;
using UnityEditor;
using UnityEditor.Animations;
using UnityEditor.SceneManagement;
using UnityEngine;
using VRC.SDK3.Avatars.Components;
using VRC.SDK3.Avatars.ScriptableObjects;
using VRC.SDKBase.Editor.BuildPipeline;

public static class RefTools
{
    static readonly Regex MadeUpIds = new Regex(@"\$[0-9a-fA-F-]{8,}|\[VF\d+\]|(?<=VF)\d+(?=_)");

    public static void Build() => Run(true);
    public static void Describe() => Run(false);

    static void Run(bool preprocess)
    {
        var path = Environment.GetEnvironmentVariable("REF_PREFAB");
        var prefab = AssetDatabase.LoadAssetAtPath<GameObject>(path);
        if (prefab == null) throw new Exception("prefab not found after import: " + path);
        EditorSceneManager.NewScene(NewSceneSetup.EmptyScene, NewSceneMode.Single);
        var avatar = UnityEngine.Object.Instantiate(prefab);
        avatar.name = prefab.name;
        if (preprocess && !VRCBuildPipelineCallbacks.OnPreprocessAvatar(avatar))
            throw new Exception("a tool stopped the build: " + string.Join("; ", NdmfErrors()));
        var name = Environment.GetEnvironmentVariable("REF_NAME") + ".txt";
        File.WriteAllLines(Path.Combine(Environment.GetEnvironmentVariable("REF_OUT"), name), Lines(avatar));
    }

    // NDMF only shows its errors in a window. By reflection: it may not be installed.
    static IEnumerable<string> NdmfErrors()
    {
        var reports = Type.GetType("nadena.dev.ndmf.ErrorReport, nadena.dev.ndmf")
            ?.GetField("Reports", BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic)?.GetValue(null);
        foreach (dynamic report in (System.Collections.IEnumerable)reports ?? new object[0])
            foreach (dynamic context in report.Errors)
                yield return $"{context.TheError.Severity} {context.TheError.ToMessage()}";
    }

    static IEnumerable<string> Lines(GameObject avatar)
    {
        foreach (var t in avatar.GetComponentsInChildren<Transform>(true))
        {
            var parts = t.GetComponents<Component>().Skip(1).Select(c => c == null ? "missing" : c.GetType().Name);
            yield return $"object {PathOf(t)} active={t.gameObject.activeSelf} at={Show(t.position)} {string.Join(",", parts.OrderBy(p => p, StringComparer.Ordinal))}";
        }
        foreach (var r in avatar.GetComponentsInChildren<Renderer>(true))
            yield return DescribeRenderer(r);
        var descriptor = avatar.GetComponent<VRCAvatarDescriptor>();
        foreach (var layer in descriptor.baseAnimationLayers.Concat(descriptor.specialAnimationLayers))
            if (layer.animatorController is AnimatorController controller)
                foreach (var line in DescribeController(layer.type.ToString(), controller))
                    yield return line;
        foreach (var p in descriptor.expressionParameters?.parameters ?? new VRCExpressionParameters.Parameter[0])
            yield return $"parameter {Plain(p.name)} {p.valueType} default={Show(p.defaultValue)} saved={p.saved} synced={p.networkSynced}";
        foreach (var line in DescribeMenu(descriptor.expressionsMenu, "", new HashSet<VRCExpressionsMenu>()))
            yield return line;
    }

    static string DescribeRenderer(Renderer r)
    {
        var skinned = r as SkinnedMeshRenderer;
        var mesh = skinned != null ? skinned.sharedMesh : r.GetComponent<MeshFilter>()?.sharedMesh;
        var line = $"renderer {PathOf(r.transform)} enabled={r.enabled} materials={string.Join(",", r.sharedMaterials.Select(m => m == null ? "none" : m.shader.name))}";
        if (mesh == null)
            return line;
        var indices = Enumerable.Range(0, mesh.subMeshCount).Select(i => mesh.GetIndexCount(i));
        var shapes = Enumerable.Range(0, mesh.blendShapeCount)
            .Select(i => $"{Plain(mesh.GetBlendShapeName(i))}={(skinned != null ? Show(skinned.GetBlendShapeWeight(i)) : "")}");
        var bones = skinned == null ? "" : string.Join(",", skinned.bones.Select(b => b == null ? "none" : PathOf(b)).Distinct().OrderBy(b => b, StringComparer.Ordinal));
        return $"{line} vertices={mesh.vertexCount} indices={string.Join("+", indices)} shapes=[{string.Join(",", shapes)}] bones=[{bones}]";
    }

    static IEnumerable<string> DescribeController(string slot, AnimatorController controller)
    {
        foreach (var p in controller.parameters.OrderBy(p => p.name, StringComparer.Ordinal))
            yield return $"animator {slot} parameter {Plain(p.name)} {p.type} {Show(p.defaultFloat)} {p.defaultInt} {p.defaultBool}";
        for (var i = 0; i < controller.layers.Length; i++)
        {
            var layer = controller.layers[i];
            var states = StatesOf(layer.stateMachine).ToList();
            var transitions = states.Sum(s => s.transitions.Length) + layer.stateMachine.anyStateTransitions.Length;
            yield return $"animator {slot} layer {i} {Plain(layer.name)} weight={Show(layer.defaultWeight)} {layer.blendingMode} states=[{string.Join(",", states.Select(s => Plain(s.name)))}] transitions={transitions}";
        }
    }

    static IEnumerable<AnimatorState> StatesOf(AnimatorStateMachine machine) =>
        machine.states.Select(s => s.state).Concat(machine.stateMachines.SelectMany(m => StatesOf(m.stateMachine)));

    static IEnumerable<string> DescribeMenu(VRCExpressionsMenu menu, string at, HashSet<VRCExpressionsMenu> above)
    {
        if (menu == null || !above.Add(menu))
            yield break;
        foreach (var c in menu.controls)
        {
            var subs = (c.subParameters ?? new VRCExpressionsMenu.Control.Parameter[0]).Select(p => Plain(p.name));
            yield return $"menu {at}{c.name} {c.type} {Plain(c.parameter?.name ?? "")}={Show(c.value)} [{string.Join(",", subs)}]";
            foreach (var line in DescribeMenu(c.subMenu, $"{at}{c.name}/", above))
                yield return line;
        }
        above.Remove(menu);
    }

    static string PathOf(Transform t) => t.parent == null ? Plain(t.name) : $"{PathOf(t.parent)}/{Plain(t.name)}";
    static string Plain(string name) => MadeUpIds.Replace(name, "#");
    static string Show(float v) => (Mathf.Round(v * 1000f) / 1000f + 0f).ToString(CultureInfo.InvariantCulture);
    static string Show(Vector3 v) => $"{Show(v.x)},{Show(v.y)},{Show(v.z)}";
}
