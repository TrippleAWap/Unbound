using UnityEngine;
using UnityShim.Yaml;

namespace UnityEditor.Animations;

internal static class References
{
    public static T[] List<T>(this UnityEngine.Object owner, string key) where T : UnityEngine.Object =>
        owner.Node.SequenceAt(key).Items.Select(r => owner.Resolve<T>(r)).OfType<T>().ToArray();
}

public class AnimatorController : RuntimeAnimatorController
{
    public AnimatorControllerLayer[] layers =>
        Node.SequenceAt("m_AnimatorLayers").Items.Select(l => new AnimatorControllerLayer
        {
            name = l.String("m_Name"),
            stateMachine = Resolve<AnimatorStateMachine>(l.Find("m_StateMachine")),
            defaultWeight = l.Float("m_DefaultWeight"),
            avatarMask = Resolve<AvatarMask>(l.Find("m_Mask")),
            syncedLayerIndex = l.Int("m_SyncedLayerIndex", -1),
        }).ToArray();

    public AnimatorControllerParameter[] parameters =>
        Node.SequenceAt("m_AnimatorParameters").Items.Select(p => new AnimatorControllerParameter
        {
            name = p.String("m_Name"),
            type = (AnimatorControllerParameterType)p.Int("m_Type"),
            defaultFloat = p.Float("m_DefaultFloat"),
            defaultInt = p.Int("m_DefaultInt"),
            defaultBool = p.Bool("m_DefaultBool"),
        }).ToArray();

    public override AnimationClip[] animationClips =>
        layers.Select(l => l.stateMachine).OfType<AnimatorStateMachine>().SelectMany(m => m.Motions)
            .SelectMany(m => m.Clips).ToArray();
}

public class AnimatorControllerLayer
{
    public string name { get; set; } = "";
    public AnimatorStateMachine? stateMachine { get; set; }
    public float defaultWeight { get; set; }
    public AvatarMask? avatarMask { get; set; }
    public int syncedLayerIndex { get; set; } = -1;
}

public struct ChildAnimatorState
{
    public AnimatorState state { get; set; }
    public Vector3 position { get; set; }
}

public struct ChildAnimatorStateMachine
{
    public AnimatorStateMachine stateMachine { get; set; }
    public Vector3 position { get; set; }
}

public class AnimatorStateMachine : UnityEngine.Object
{
    public ChildAnimatorState[] states =>
        Node.SequenceAt("m_ChildStates").Items
            .Select(s => new ChildAnimatorState { state = Resolve<AnimatorState>(s.Find("m_State"))!, position = YamlValues.Vector3(s.Find("m_Position")) })
            .Where(s => s.state != null).ToArray();

    public ChildAnimatorStateMachine[] stateMachines =>
        Node.SequenceAt("m_ChildStateMachines").Items
            .Select(s => new ChildAnimatorStateMachine { stateMachine = Resolve<AnimatorStateMachine>(s.Find("m_StateMachine"))!, position = YamlValues.Vector3(s.Find("m_Position")) })
            .Where(s => s.stateMachine != null).ToArray();

    public AnimatorState? defaultState => GetReference<AnimatorState>("m_DefaultState");
    public AnimatorStateTransition[] anyStateTransitions => this.List<AnimatorStateTransition>("m_AnyStateTransitions");
    public AnimatorTransition[] entryTransitions => this.List<AnimatorTransition>("m_EntryTransitions");

    internal IEnumerable<Motion> Motions =>
        states.Select(s => s.state.motion).OfType<Motion>().Concat(stateMachines.SelectMany(m => m.stateMachine.Motions));
}

public class AnimatorState : UnityEngine.Object
{
    public Motion? motion
    {
        get => GetReference<Motion>("m_Motion");
        set => SetReference("m_Motion", value);
    }

    public float speed
    {
        get => Node.Float("m_Speed", 1);
        set => SetField("m_Speed", YamlNode.Scalar(value));
    }

    public bool writeDefaultValues
    {
        get => Node.Bool("m_WriteDefaultValues");
        set => SetField("m_WriteDefaultValues", YamlNode.Scalar(value));
    }

    public AnimatorStateTransition[] transitions => this.List<AnimatorStateTransition>("m_Transitions");
    public StateMachineBehaviour[] behaviours => this.List<StateMachineBehaviour>("m_StateMachineBehaviours");
}

public enum AnimatorConditionMode { If = 1, IfNot = 2, Greater = 3, Less = 4, Equals = 6, NotEqual = 7 }

public struct AnimatorCondition
{
    public AnimatorConditionMode mode { get; set; }
    public string parameter { get; set; }
    public float threshold { get; set; }
}

public class AnimatorTransitionBase : UnityEngine.Object
{
    public AnimatorCondition[] conditions =>
        Node.SequenceAt("m_Conditions").Items.Select(c => new AnimatorCondition
        {
            mode = (AnimatorConditionMode)c.Int("m_ConditionMode"),
            parameter = c.String("m_ConditionEvent"),
            threshold = c.Float("m_EventTreshold"),
        }).ToArray();

    public AnimatorState? destinationState => GetReference<AnimatorState>("m_DstState");
    public AnimatorStateMachine? destinationStateMachine => GetReference<AnimatorStateMachine>("m_DstStateMachine");
    public bool isExit => Node.Bool("m_IsExit");
}

public class AnimatorStateTransition : AnimatorTransitionBase
{
    public float duration => Node.Float("m_TransitionDuration");
    public float exitTime => Node.Float("m_ExitTime");
    public bool hasExitTime => Node.Bool("m_HasExitTime");
}

public class AnimatorTransition : AnimatorTransitionBase { }

public struct ChildMotion
{
    public Motion? motion { get; set; }
    public float threshold { get; set; }
    public Vector2 position { get; set; }
    public float timeScale { get; set; }
    public string directBlendParameter { get; set; }
}

public class BlendTree : Motion
{
    public string blendParameter => Node.String("m_BlendParameter");

    public ChildMotion[] children =>
        Node.SequenceAt("m_Childs").Items.Select(c => new ChildMotion
        {
            motion = Resolve<Motion>(c.Find("m_Motion")),
            threshold = c.Float("m_Threshold"),
            position = YamlValues.Vector2(c.Find("m_Position")),
            timeScale = c.Float("m_TimeScale", 1),
            directBlendParameter = c.String("m_DirectBlendParameter"),
        }).ToArray();

    internal override IEnumerable<AnimationClip> Clips => children.SelectMany(c => c.motion?.Clips ?? []);
}
