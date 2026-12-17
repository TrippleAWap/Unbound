// Dev-only: how Unity compiles AnimatorControllers for a player build (the ControllerConstant:
// layers, state machines, transitions and conditions, blend trees, parameter values, state
// behaviour ranges), on synthetic controllers covering what avatar controllers use. Writes
// <REF_OUT>/controllers/ (each .controller, .anim and .mask and its .meta, as the editor saved
// them) and
// <REF_OUT>/controllers.unity3d (the controllers built, uncompressed). Run with
// tools/unity-ref/run-ref.ps1 -Method RefControllers.Run. Never from product code or cargo test.
using System;
using System.Collections.Generic;
using System.IO;
using UnityEditor;
using UnityEditor.Animations;
using UnityEngine;
using VRC.SDK3.Avatars.Components;
using VRC.SDKBase;

public static class RefControllers
{
    const string Dir = "Assets/RefControllers";

    static readonly List<string> Paths = new List<string>();

    static AnimationClip Clip(string name, string path, string prop, float a, float b, float length = 1)
    {
        var clip = new AnimationClip { frameRate = 60 };
        var c = AnimationCurve.Linear(0, a, length, b);
        AnimationUtility.SetEditorCurve(clip, EditorCurveBinding.FloatCurve(path, typeof(SkinnedMeshRenderer), prop), c);
        var p = Dir + "/" + name + ".anim";
        AssetDatabase.CreateAsset(clip, p);
        Paths.Add(p);
        return clip;
    }

    static AnimatorController New(string name)
    {
        var p = Dir + "/" + name + ".controller";
        Paths.Add(p);
        return AnimatorController.CreateAnimatorControllerAtPath(p);
    }

    static AnimatorStateMachine Root(AnimatorController c, int layer = 0) => c.layers[layer].stateMachine;

    // Basic: every parameter type with defaults, every condition mode, transition settings,
    // state settings (speed/mirror/cycle/time parameters, tags, write defaults, IK on feet).
    static void Basic(AnimationClip a, AnimationClip b, AnimationClip c)
    {
        var ctl = New("basic");
        ctl.AddParameter(new AnimatorControllerParameter { name = "Speed", type = AnimatorControllerParameterType.Float, defaultFloat = 1.5f });
        ctl.AddParameter(new AnimatorControllerParameter { name = "Mode", type = AnimatorControllerParameterType.Int, defaultInt = 3 });
        ctl.AddParameter(new AnimatorControllerParameter { name = "On", type = AnimatorControllerParameterType.Bool, defaultBool = true });
        ctl.AddParameter(new AnimatorControllerParameter { name = "Jump", type = AnimatorControllerParameterType.Trigger });
        ctl.AddParameter(new AnimatorControllerParameter { name = "Mirror", type = AnimatorControllerParameterType.Bool });
        ctl.AddParameter(new AnimatorControllerParameter { name = "Cycle", type = AnimatorControllerParameterType.Float, defaultFloat = 0.25f });
        ctl.AddParameter(new AnimatorControllerParameter { name = "Time", type = AnimatorControllerParameterType.Float });
        ctl.AddParameter(new AnimatorControllerParameter { name = "Weight", type = AnimatorControllerParameterType.Float, defaultFloat = -2 });
        var sm = Root(ctl);
        var idle = sm.AddState("Idle");
        idle.motion = a;
        idle.tag = "Rest";
        idle.speed = 0.5f;
        idle.speedParameter = "Speed";
        idle.speedParameterActive = true;
        var walk = sm.AddState("Walk");
        walk.motion = b;
        walk.mirrorParameter = "Mirror";
        walk.mirrorParameterActive = true;
        walk.cycleOffset = 0.1f;
        walk.cycleOffsetParameter = "Cycle";
        walk.cycleOffsetParameterActive = true;
        walk.writeDefaultValues = false;
        walk.iKOnFeet = true;
        var pose = sm.AddState("Pose");
        pose.motion = c;
        pose.timeParameter = "Time";
        pose.timeParameterActive = true;
        pose.mirror = true;
        var empty = sm.AddState("Empty");
        sm.defaultState = walk;

        var t = idle.AddTransition(walk);
        t.AddCondition(AnimatorConditionMode.Greater, 0.75f, "Speed");
        t.AddCondition(AnimatorConditionMode.If, 0, "On");
        t.hasExitTime = false;
        t.duration = 0.2f;
        t.offset = 0.3f;
        t.interruptionSource = TransitionInterruptionSource.Destination;
        t.orderedInterruption = false;
        t = walk.AddTransition(idle);
        t.AddCondition(AnimatorConditionMode.Less, 0.25f, "Speed");
        t.AddCondition(AnimatorConditionMode.IfNot, 0, "On");
        t.hasExitTime = true;
        t.exitTime = 0.9f;
        t.hasFixedDuration = false;
        t.duration = 0.5f;
        t.interruptionSource = TransitionInterruptionSource.SourceThenDestination;
        t = walk.AddTransition(pose);
        t.AddCondition(AnimatorConditionMode.Equals, 2, "Mode");
        t.interruptionSource = TransitionInterruptionSource.Source;
        t = pose.AddTransition(empty);
        t.AddCondition(AnimatorConditionMode.NotEqual, 2, "Mode");
        t.interruptionSource = TransitionInterruptionSource.DestinationThenSource;
        t = pose.AddTransition(idle);
        t.AddCondition(AnimatorConditionMode.Greater, 4, "Mode");
        t.AddCondition(AnimatorConditionMode.Less, 9, "Mode");
        t.mute = true;
        t = empty.AddTransition(idle);
        t.hasExitTime = true;
        t.exitTime = 0;
        t.duration = 0;
        // A solo transition: the others from the same state are ignored.
        t = empty.AddTransition(walk);
        t.AddCondition(AnimatorConditionMode.If, 0, "Jump");
        t.solo = true;

        var any = sm.AddAnyStateTransition(pose);
        any.AddCondition(AnimatorConditionMode.If, 0, "Jump");
        any.canTransitionToSelf = false;
        any.duration = 0.1f;
        any = sm.AddAnyStateTransition(empty);
        any.AddCondition(AnimatorConditionMode.Less, -1, "Weight");
        any.canTransitionToSelf = true;
    }

    // Layers: override with a transform + body mask, additive with weight and IK pass, a synced
    // layer (with and without timing), an empty layer.
    static void Layers(AnimationClip a, AnimationClip b, AvatarMask mask)
    {
        var ctl = New("layers");
        ctl.AddParameter("Blend", AnimatorControllerParameterType.Float);
        var s = Root(ctl).AddState("Base");
        s.motion = a;
        ctl.AddLayer("Override");
        ctl.AddLayer("Additive");
        ctl.AddLayer("Synced");
        ctl.AddLayer("Synced Timing");
        ctl.AddLayer("Empty");
        var layers = ctl.layers;
        layers[1].avatarMask = mask;
        layers[1].defaultWeight = 1;
        layers[1].blendingMode = AnimatorLayerBlendingMode.Override;
        var o = layers[1].stateMachine.AddState("Over");
        o.motion = b;
        layers[1].stateMachine.AddState("Other");
        layers[2].blendingMode = AnimatorLayerBlendingMode.Additive;
        layers[2].defaultWeight = 0.5f;
        layers[2].iKPass = true;
        layers[2].stateMachine.AddState("Add").motion = a;
        layers[3].syncedLayerIndex = 1;
        layers[3].syncedLayerAffectsTiming = false;
        layers[4].syncedLayerIndex = 1;
        layers[4].syncedLayerAffectsTiming = true;
        layers[4].defaultWeight = 0.25f;
        ctl.layers = layers;
        // Synced layers name their own motions per state of the source layer.
        layers = ctl.layers;
        foreach (var st in layers[1].stateMachine.states)
        {
            layers[3].SetOverrideMotion(st.state, b);
            layers[4].SetOverrideMotion(st.state, a);
        }
        ctl.layers = layers;
    }

    // Sub-state machines: nesting, entry transitions with conditions, exit transitions,
    // transitions to a state machine, state machine transitions, a default state inside one.
    static void Machines(AnimationClip a, AnimationClip b, AnimationClip c)
    {
        var ctl = New("machines");
        ctl.AddParameter("Go", AnimatorControllerParameterType.Int);
        ctl.AddParameter("Back", AnimatorControllerParameterType.Bool);
        var root = Root(ctl);
        var start = root.AddState("Start");
        start.motion = a;
        var sub = root.AddStateMachine("Sub");
        var inner = sub.AddStateMachine("Inner");
        var s1 = sub.AddState("One");
        s1.motion = b;
        var s2 = sub.AddState("Two");
        s2.motion = c;
        var deep = inner.AddState("Deep");
        deep.motion = a;
        var deep2 = inner.AddState("Deep Two");
        sub.defaultState = s2;
        inner.defaultState = deep;
        root.defaultState = start;

        var e = sub.AddEntryTransition(s1);
        e.AddCondition(AnimatorConditionMode.Equals, 1, "Go");
        e = sub.AddEntryTransition(inner);
        e.AddCondition(AnimatorConditionMode.Equals, 2, "Go");
        var e2 = inner.AddEntryTransition(deep2);
        e2.AddCondition(AnimatorConditionMode.Equals, 3, "Go");
        var t = start.AddTransition(sub);
        t.AddCondition(AnimatorConditionMode.Greater, 0, "Go");
        t = s1.AddExitTransition();
        t.AddCondition(AnimatorConditionMode.If, 0, "Back");
        t = deep.AddExitTransition();
        t.AddCondition(AnimatorConditionMode.If, 0, "Back");
        t = deep2.AddTransition(s2);
        t.AddCondition(AnimatorConditionMode.IfNot, 0, "Back");
        // Where the sub machine goes on exit.
        var smt = root.AddStateMachineTransition(sub, start);
        smt.AddCondition(AnimatorConditionMode.If, 0, "Back");
        root.AddStateMachineTransition(sub);
        var r = root.AddEntryTransition(sub);
        r.AddCondition(AnimatorConditionMode.Less, 0, "Go");
        var any = root.AddAnyStateTransition(inner);
        any.AddCondition(AnimatorConditionMode.Equals, 9, "Go");
    }

    static BlendTree Tree(AnimatorController ctl, string name, BlendTreeType type, string x, string y)
    {
        var bt = new BlendTree { name = name, blendType = type, blendParameter = x, blendParameterY = y, hideFlags = HideFlags.HideInHierarchy };
        AssetDatabase.AddObjectToAsset(bt, ctl);
        return bt;
    }

    // Blend trees of every type, nested, with per-child time scale, cycle offset and mirror.
    static void BlendTrees(AnimationClip a, AnimationClip b, AnimationClip c, AnimationClip d)
    {
        var ctl = New("blendtrees");
        foreach (var p in new[] { "X", "Y", "W1", "W2", "W3" })
            ctl.AddParameter(p, AnimatorControllerParameterType.Float);
        var sm = Root(ctl);

        var oned = Tree(ctl, "1D", BlendTreeType.Simple1D, "X", "Y");
        oned.useAutomaticThresholds = false;
        oned.AddChild(a, -1);
        oned.AddChild(b, 0.25f);
        oned.AddChild(c, 2);
        var kids = oned.children;
        kids[1].timeScale = 2;
        kids[1].cycleOffset = 0.5f;
        kids[2].mirror = true;
        oned.children = kids;
        sm.AddState("1D").motion = oned;

        var simple = Tree(ctl, "2D Simple", BlendTreeType.SimpleDirectional2D, "X", "Y");
        simple.AddChild(a, new Vector2(0, 0));
        simple.AddChild(b, new Vector2(0, 1));
        simple.AddChild(c, new Vector2(1, 0));
        simple.AddChild(d, new Vector2(-1, 0));
        simple.AddChild(a, new Vector2(0, -1));
        sm.AddState("2D Simple").motion = simple;

        var free = Tree(ctl, "2D Freeform", BlendTreeType.FreeformDirectional2D, "X", "Y");
        free.AddChild(a, new Vector2(0, 0));
        free.AddChild(b, new Vector2(0, 1));
        free.AddChild(c, new Vector2(0, 2));
        free.AddChild(d, new Vector2(0.7f, 0.7f));
        free.AddChild(a, new Vector2(-1, 0.2f));
        free.AddChild(b, new Vector2(0.3f, -1));
        sm.AddState("2D Freeform").motion = free;

        var cart = Tree(ctl, "2D Cartesian", BlendTreeType.FreeformCartesian2D, "X", "Y");
        cart.AddChild(a, new Vector2(0, 0));
        cart.AddChild(b, new Vector2(1, 0));
        cart.AddChild(c, new Vector2(0, 1));
        cart.AddChild(d, new Vector2(1, 1));
        cart.AddChild(a, new Vector2(0.4f, 0.6f));
        sm.AddState("2D Cartesian").motion = cart;

        var direct = Tree(ctl, "Direct", BlendTreeType.Direct, "X", "Y");
        direct.AddChild(a);
        direct.AddChild(b);
        direct.AddChild(c);
        kids = direct.children;
        kids[0].directBlendParameter = "W1";
        kids[1].directBlendParameter = "W2";
        kids[2].directBlendParameter = "W3";
        direct.children = kids;
        var so = new SerializedObject(direct);
        so.FindProperty("m_NormalizedBlendValues").boolValue = true;
        so.ApplyModifiedPropertiesWithoutUndo();
        sm.AddState("Direct").motion = direct;

        // Direct of nested trees and an empty child, as avatar "direct blend tree" FX layers are.
        var outer = Tree(ctl, "Nested", BlendTreeType.Direct, "X", "Y");
        var n1 = Tree(ctl, "Inner 1D", BlendTreeType.Simple1D, "W1", "Y");
        n1.AddChild(a, 0);
        n1.AddChild(b, 1);
        var n2 = Tree(ctl, "Inner 2D", BlendTreeType.SimpleDirectional2D, "X", "Y");
        n2.AddChild(c, new Vector2(0, 1));
        n2.AddChild(d, new Vector2(1, 0));
        outer.AddChild(n1);
        outer.AddChild(n2);
        outer.AddChild((Motion)null);
        kids = outer.children;
        kids[0].directBlendParameter = "W2";
        kids[1].directBlendParameter = "W3";
        kids[2].directBlendParameter = "W1";
        outer.children = kids;
        sm.AddState("Nested").motion = outer;

        var empty = Tree(ctl, "Empty", BlendTreeType.Simple1D, "X", "Y");
        sm.AddState("Empty Tree").motion = empty;
        // A state whose tree is shared with another state.
        sm.AddState("Shared").motion = oned;
    }

    // State behaviours on states and on state machines (they apply to every state inside).
    static void Behaviours(AnimationClip a, AnimationClip b)
    {
        var ctl = New("behaviours");
        ctl.AddParameter("P", AnimatorControllerParameterType.Int);
        ctl.AddLayer("Second");
        var root = Root(ctl);
        var s = root.AddState("Driven");
        s.motion = a;
        var drv = s.AddStateMachineBehaviour<VRCAvatarParameterDriver>();
        drv.parameters.Add(new VRC_AvatarParameterDriver.Parameter { name = "P", value = 2, type = VRC_AvatarParameterDriver.ChangeType.Set });
        s.AddStateMachineBehaviour<VRCAnimatorLayerControl>().goalWeight = 0.5f;
        root.AddState("Plain").motion = b;
        var sub = root.AddStateMachine("Sub");
        sub.AddStateMachineBehaviour<VRCAnimatorTrackingControl>();
        var inner = sub.AddState("Inner");
        inner.AddStateMachineBehaviour<VRCAnimatorLocomotionControl>();
        sub.AddState("Inner Two");
        var second = Root(ctl, 1);
        second.AddState("Second").AddStateMachineBehaviour<VRCPlayableLayerControl>();
    }

    // A VRChat-style FX controller: parameter names with '/', many toggles, write defaults off.
    static void Fx(AnimationClip on, AnimationClip off)
    {
        var ctl = New("fx");
        var names = new[] { "GestureLeft", "GestureRight", "Toggle/Hat", "Toggle/Coat", "VRCFT/v2/JawOpen", "IsLocal", "Viseme", "AFK" };
        var types = new[] { AnimatorControllerParameterType.Int, AnimatorControllerParameterType.Int, AnimatorControllerParameterType.Bool, AnimatorControllerParameterType.Bool, AnimatorControllerParameterType.Float, AnimatorControllerParameterType.Bool, AnimatorControllerParameterType.Int, AnimatorControllerParameterType.Bool };
        for (int i = 0; i < names.Length; i++)
            ctl.AddParameter(names[i], types[i]);
        ctl.RemoveLayer(0);
        foreach (var p in new[] { "Toggle/Hat", "Toggle/Coat" })
        {
            ctl.AddLayer(p);
            var layers = ctl.layers;
            layers[layers.Length - 1].defaultWeight = 1;
            ctl.layers = layers;
            var sm = layers[layers.Length - 1].stateMachine;
            var offS = sm.AddState("Off");
            offS.motion = off;
            offS.writeDefaultValues = false;
            var onS = sm.AddState("On");
            onS.motion = on;
            onS.writeDefaultValues = false;
            var t = offS.AddTransition(onS);
            t.AddCondition(AnimatorConditionMode.If, 0, p);
            t.hasExitTime = false;
            t.duration = 0;
            t = onS.AddTransition(offS);
            t.AddCondition(AnimatorConditionMode.IfNot, 0, p);
            t.hasExitTime = false;
            t.duration = 0;
        }
    }

    // Ordering: the default state third of four, a named transition, a 1D tree whose
    // thresholds aren't sorted and with an empty child.
    static void Order(AnimationClip a, AnimationClip b, AnimationClip c)
    {
        var ctl = New("order");
        ctl.AddParameter("X", AnimatorControllerParameterType.Float);
        var sm = Root(ctl);
        var s0 = sm.AddState("S0");
        s0.motion = a;
        sm.AddState("S1").motion = b;
        var s2 = sm.AddState("S2");
        s2.motion = c;
        sm.AddState("S3").motion = a;
        sm.defaultState = s2;
        var t = s0.AddTransition(s2);
        t.name = "Named";
        var tree = Tree(ctl, "Unsorted", BlendTreeType.Simple1D, "X", "X");
        tree.useAutomaticThresholds = false;
        tree.AddChild(a, 1);
        tree.AddChild(b, -1);
        tree.AddChild((Motion)null, 0.5f);
        sm.AddState("Tree").motion = tree;
    }

    // A controller with no parameters and one layer with no states.
    static void Empty() => New("empty");

    public static void Run()
    {
        var outDir = Environment.GetEnvironmentVariable("REF_OUT") ?? throw new Exception("REF_OUT not set");
        Directory.CreateDirectory(Path.Combine(outDir, "controllers"));
        if (AssetDatabase.IsValidFolder(Dir))
            AssetDatabase.DeleteAsset(Dir);
        AssetDatabase.CreateFolder("Assets", "RefControllers");

        var a = Clip("a", "Body", "blendShape.A", 0, 100);
        var b = Clip("b", "Body", "blendShape.B", 100, 0, 2);
        var c = Clip("c", "Body", "blendShape.C", 0, 50, 0.5f);
        var d = Clip("d", "Body", "blendShape.D", 25, 75);

        var mask = new AvatarMask();
        mask.SetHumanoidBodyPartActive(AvatarMaskBodyPart.LeftArm, false);
        mask.SetHumanoidBodyPartActive(AvatarMaskBodyPart.Head, false);
        mask.transformCount = 3;
        mask.SetTransformPath(0, "Armature");
        mask.SetTransformActive(0, false);
        mask.SetTransformPath(1, "Armature/Hips");
        mask.SetTransformActive(1, true);
        mask.SetTransformPath(2, "Body");
        mask.SetTransformActive(2, true);
        AssetDatabase.CreateAsset(mask, Dir + "/mask.mask");
        Paths.Add(Dir + "/mask.mask");

        Basic(a, b, c);
        Layers(a, b, mask);
        Machines(a, b, c);
        BlendTrees(a, b, c, d);
        Behaviours(a, b);
        Fx(a, b);
        Order(a, b, c);
        Empty();
        AssetDatabase.SaveAssets();

        foreach (var p in Paths)
        {
            File.Copy(p, Path.Combine(outDir, "controllers", Path.GetFileName(p)), true);
            File.Copy(p + ".meta", Path.Combine(outDir, "controllers", Path.GetFileName(p) + ".meta"), true);
        }

        var build = new AssetBundleBuild { assetNames = Paths.ToArray(), assetBundleName = "controllers.unity3d" };
        var tmp = Path.Combine(Application.temporaryCachePath, "refcontrollers");
        Directory.CreateDirectory(tmp);
        if (BuildPipeline.BuildAssetBundles(tmp, new[] { build }, BuildAssetBundleOptions.UncompressedAssetBundle,
                BuildTarget.StandaloneWindows64) == null)
            throw new Exception("BuildAssetBundles failed");
        File.Copy(Path.Combine(tmp, build.assetBundleName), Path.Combine(outDir, build.assetBundleName), true);
        Debug.Log("RefControllers: " + Paths.Count + " assets");
    }
}
