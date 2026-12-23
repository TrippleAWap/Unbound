using UnityEngine;
using UnityShim.Yaml;
using Object = UnityEngine.Object;

namespace UnityEditor.Animations;

internal static class References
{
    public static T[] List<T>(this Object owner, string key) where T : Object =>
        owner.Node.SequenceAt(key).Items.Select(r => owner.Resolve<T>(r)).OfType<T>().ToArray();

    public static void SetList(this Object owner, string key, IEnumerable<Object?>? targets) =>
        owner.SetField(key, SequenceOf((targets ?? []).Select(YamlNode.Reference)));

    public static YamlNode SequenceOf(IEnumerable<YamlNode> items)
    {
        var list = YamlNode.Sequence();
        list.Items.AddRange(items);
        return list;
    }

    /// <summary>What belongs to a controller is saved where the controller is.</summary>
    public static T KeptWith<T>(this T made, Object owner) where T : Object
    {
        made.hideFlags = HideFlags.HideInHierarchy;
        owner.File?.Add(made);
        return made;
    }
}

public class AnimatorController : RuntimeAnimatorController
{
    private const string Layers = "m_AnimatorLayers", Parameters = "m_AnimatorParameters";

    private protected override YamlNode NewNode()
    {
        var made = base.NewNode();
        made.Add("serializedVersion", YamlNode.Scalar(5));
        made.Add(Parameters, YamlNode.Sequence());
        made.Add(Layers, YamlNode.Sequence());
        return made;
    }

    public AnimatorControllerLayer[] layers
    {
        get => Node.SequenceAt(Layers).Items.Select(l => AnimatorControllerLayer.Read(this, l)).ToArray();
        set => SetField(Layers, References.SequenceOf(value.Select(l => l.ToYaml(this))));
    }

    public AnimatorControllerParameter[] parameters
    {
        get => Node.SequenceAt(Parameters).Items.Select(p => new AnimatorControllerParameter
        {
            name = p.String("m_Name"),
            type = (AnimatorControllerParameterType)p.Int("m_Type"),
            defaultFloat = p.Float("m_DefaultFloat"),
            defaultInt = p.Int("m_DefaultInt"),
            defaultBool = p.Bool("m_DefaultBool"),
        }).ToArray();
        set => SetField(Parameters, References.SequenceOf(value.Select(p =>
        {
            var saved = YamlNode.Map();
            saved.Add("m_Name", YamlNode.Scalar(p.name));
            saved.Add("m_Type", YamlNode.Scalar((int)p.type));
            saved.Add("m_DefaultFloat", YamlNode.Scalar(p.defaultFloat));
            saved.Add("m_DefaultInt", YamlNode.Scalar(p.defaultInt));
            saved.Add("m_DefaultBool", YamlNode.Scalar(p.defaultBool));
            saved.Add("m_Controller", YamlNode.Reference(this));
            return saved;
        })));
    }

    public override AnimationClip[] animationClips =>
        layers.Select(l => l.stateMachine).OfType<AnimatorStateMachine>().SelectMany(m => m.Motions)
            .SelectMany(m => m.Clips).ToArray();

    public static AnimatorController CreateAnimatorControllerAtPath(string path)
    {
        var made = new AnimatorController { name = Path.GetFileNameWithoutExtension(path) };
        AssetDatabase.CreateAsset(made, path);
        made.AddLayer("Base Layer");
        return made;
    }

    public void AddLayer(string name)
    {
        var unique = MakeUniqueLayerName(name);
        AddLayer(new AnimatorControllerLayer { name = unique, stateMachine = new AnimatorStateMachine { name = unique }.KeptWith(this) });
    }
    public void AddLayer(AnimatorControllerLayer layer) => layers = [.. layers, layer];
    public void RemoveLayer(int index) => layers = layers.Where((_, i) => i != index).ToArray();

    public void AddParameter(string name, AnimatorControllerParameterType type) => AddParameter(new() { name = name, type = type });
    public void AddParameter(AnimatorControllerParameter parameter) => parameters = [.. parameters, parameter];
    public void RemoveParameter(int index) => parameters = parameters.Where((_, i) => i != index).ToArray();
    public void RemoveParameter(AnimatorControllerParameter parameter) =>
        parameters = parameters.Where(p => p.name != parameter.name).ToArray();

    public string MakeUniqueLayerName(string name) => Unique(name, layers.Select(l => l.name));
    public string MakeUniqueParameterName(string name) => Unique(name, parameters.Select(p => p.name));

    private static string Unique(string name, IEnumerable<string> taken)
    {
        var used = taken.ToHashSet(StringComparer.Ordinal);
        var free = name;
        for (var i = 0; used.Contains(free); i++)
            free = $"{name} {i}";
        return free;
    }
}

public enum AnimatorLayerBlendingMode { Override, Additive }

public class AnimatorControllerLayer
{
    // NDMF reads and writes both lists by these names, as Unity offers no other way to get a whole one.
    private struct StateMotionPair
    {
        public AnimatorState m_State;
        public Motion? m_Motion;
    }

    private struct StateBehavioursPair
    {
        public AnimatorState m_State;
        public ScriptableObject[] m_Behaviours;
    }

    private StateMotionPair[]? m_Motions;
    private StateBehavioursPair[]? m_Behaviours;

    public string name { get; set; } = "";
    public AnimatorStateMachine? stateMachine { get; set; }
    public float defaultWeight { get; set; }
    public AvatarMask? avatarMask { get; set; }
    public AnimatorLayerBlendingMode blendingMode { get; set; }
    public int syncedLayerIndex { get; set; } = -1;
    public bool iKPass { get; set; }
    public bool syncedLayerAffectsTiming { get; set; }

    internal static AnimatorControllerLayer Read(Object owner, YamlNode saved) => new()
    {
        name = saved.String("m_Name"),
        stateMachine = owner.Resolve<AnimatorStateMachine>(saved.Find("m_StateMachine")),
        defaultWeight = saved.Float("m_DefaultWeight"),
        avatarMask = owner.Resolve<AvatarMask>(saved.Find("m_Mask")),
        blendingMode = (AnimatorLayerBlendingMode)saved.Int("m_BlendingMode"),
        syncedLayerIndex = saved.Int("m_SyncedLayerIndex", -1),
        iKPass = saved.Bool("m_IKPass"),
        syncedLayerAffectsTiming = saved.Bool("m_SyncedLayerAffectsTiming"),
        m_Motions = saved.SequenceAt("m_Motions").Items.Select(p => new StateMotionPair
        {
            m_State = owner.Resolve<AnimatorState>(p.Find("m_State"))!,
            m_Motion = owner.Resolve<Motion>(p.Find("m_Motion")),
        }).Where(p => p.m_State != null).ToArray(),
        m_Behaviours = saved.SequenceAt("m_Behaviours").Items.Select(p => new StateBehavioursPair
        {
            m_State = owner.Resolve<AnimatorState>(p.Find("m_State"))!,
            m_Behaviours = p.SequenceAt("m_StateMachineBehaviours").Items
                .Select(b => owner.Resolve<ScriptableObject>(b)).OfType<ScriptableObject>().ToArray(),
        }).Where(p => p.m_State != null).ToArray(),
    };

    internal YamlNode ToYaml(Object owner)
    {
        var saved = YamlNode.Map();
        saved.Add("serializedVersion", YamlNode.Scalar(5));
        saved.Add("m_Name", YamlNode.Scalar(name));
        saved.Add("m_StateMachine", YamlNode.Reference(stateMachine));
        saved.Add("m_Mask", YamlNode.Reference(avatarMask));
        saved.Add("m_Motions", References.SequenceOf((m_Motions ?? []).Select(p =>
        {
            var pair = YamlNode.Map();
            pair.Add("m_State", YamlNode.Reference(p.m_State));
            pair.Add("m_Motion", YamlNode.Reference(p.m_Motion));
            return pair;
        })));
        saved.Add("m_Behaviours", References.SequenceOf((m_Behaviours ?? []).Select(p =>
        {
            var pair = YamlNode.Map();
            pair.Add("m_State", YamlNode.Reference(p.m_State));
            pair.Add("m_StateMachineBehaviours", References.SequenceOf((p.m_Behaviours ?? []).Select(YamlNode.Reference)));
            return pair;
        })));
        saved.Add("m_BlendingMode", YamlNode.Scalar((int)blendingMode));
        saved.Add("m_SyncedLayerIndex", YamlNode.Scalar(syncedLayerIndex));
        saved.Add("m_DefaultWeight", YamlNode.Scalar(defaultWeight));
        saved.Add("m_IKPass", YamlNode.Scalar(iKPass));
        saved.Add("m_SyncedLayerAffectsTiming", YamlNode.Scalar(syncedLayerAffectsTiming));
        saved.Add("m_Controller", YamlNode.Reference(owner));
        return saved;
    }

    public Motion? GetOverrideMotion(AnimatorState state) =>
        (m_Motions ?? []).FirstOrDefault(p => p.m_State == state).m_Motion;
    public void SetOverrideMotion(AnimatorState state, Motion? motion) =>
        m_Motions = [.. (m_Motions ?? []).Where(p => p.m_State != state), new() { m_State = state, m_Motion = motion }];

    public StateMachineBehaviour[] GetOverrideBehaviours(AnimatorState state) =>
        ((m_Behaviours ?? []).FirstOrDefault(p => p.m_State == state).m_Behaviours ?? []).OfType<StateMachineBehaviour>().ToArray();
    public void SetOverrideBehaviours(AnimatorState state, StateMachineBehaviour[] behaviours) =>
        m_Behaviours = [.. (m_Behaviours ?? []).Where(p => p.m_State != state), new() { m_State = state, m_Behaviours = behaviours }];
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

public class AnimatorStateMachine : Object
{
    private const string Between = "m_StateMachineTransitions";
    private static readonly Vector3 StateSpacing = new(35, 65, 0);

    private protected override YamlNode NewNode()
    {
        var made = base.NewNode();
        made.Add("serializedVersion", YamlNode.Scalar(6));
        made.Add("m_ChildStates", YamlNode.Sequence());
        made.Add("m_ChildStateMachines", YamlNode.Sequence());
        made.Add("m_AnyStateTransitions", YamlNode.Sequence());
        made.Add("m_EntryTransitions", YamlNode.Sequence());
        made.Add(Between, YamlNode.Sequence());
        made.Add("m_StateMachineBehaviours", YamlNode.Sequence());
        made.Add("m_AnyStatePosition", YamlValues.Of(new Vector3(50, 20, 0)));
        made.Add("m_EntryPosition", YamlValues.Of(new Vector3(50, 120, 0)));
        made.Add("m_ExitPosition", YamlValues.Of(new Vector3(800, 120, 0)));
        made.Add("m_ParentStateMachinePosition", YamlValues.Of(new Vector3(800, 20, 0)));
        made.Add("m_DefaultState", YamlNode.Reference(null));
        return made;
    }

    private static YamlNode Child(string key, Object target, Vector3 position)
    {
        var child = YamlNode.Map();
        child.Add("serializedVersion", YamlNode.Scalar(1));
        child.Add(key, YamlNode.Reference(target));
        child.Add("m_Position", YamlValues.Of(position));
        return child;
    }

    public ChildAnimatorState[] states
    {
        get => Node.SequenceAt("m_ChildStates").Items
            .Select(s => new ChildAnimatorState { state = Resolve<AnimatorState>(s.Find("m_State"))!, position = YamlValues.Vector3(s.Find("m_Position")) })
            .Where(s => s.state != null).ToArray();
        set => SetField("m_ChildStates", References.SequenceOf(value.Select(s => Child("m_State", s.state, s.position))));
    }

    public ChildAnimatorStateMachine[] stateMachines
    {
        get => Node.SequenceAt("m_ChildStateMachines").Items
            .Select(s => new ChildAnimatorStateMachine { stateMachine = Resolve<AnimatorStateMachine>(s.Find("m_StateMachine"))!, position = YamlValues.Vector3(s.Find("m_Position")) })
            .Where(s => s.stateMachine != null).ToArray();
        set => SetField("m_ChildStateMachines", References.SequenceOf(value.Select(s => Child("m_StateMachine", s.stateMachine, s.position))));
    }

    public AnimatorState? defaultState
    {
        get => GetReference<AnimatorState>("m_DefaultState");
        set => SetReference("m_DefaultState", value);
    }

    public AnimatorStateTransition[] anyStateTransitions
    {
        get => this.List<AnimatorStateTransition>("m_AnyStateTransitions");
        set => this.SetList("m_AnyStateTransitions", value);
    }

    public AnimatorTransition[] entryTransitions
    {
        get => this.List<AnimatorTransition>("m_EntryTransitions");
        set => this.SetList("m_EntryTransitions", value);
    }

    public StateMachineBehaviour[] behaviours
    {
        get => this.List<StateMachineBehaviour>("m_StateMachineBehaviours");
        set => this.SetList("m_StateMachineBehaviours", value);
    }

    public Vector3 anyStatePosition
    {
        get => YamlValues.Vector3(Node.Find("m_AnyStatePosition"));
        set => SetField("m_AnyStatePosition", YamlValues.Of(value));
    }

    public Vector3 entryPosition
    {
        get => YamlValues.Vector3(Node.Find("m_EntryPosition"));
        set => SetField("m_EntryPosition", YamlValues.Of(value));
    }

    public Vector3 exitPosition
    {
        get => YamlValues.Vector3(Node.Find("m_ExitPosition"));
        set => SetField("m_ExitPosition", YamlValues.Of(value));
    }

    public Vector3 parentStateMachinePosition
    {
        get => YamlValues.Vector3(Node.Find("m_ParentStateMachinePosition"));
        set => SetField("m_ParentStateMachinePosition", YamlValues.Of(value));
    }

    private YamlNode? PairOf(AnimatorStateMachine source) =>
        Node.SequenceAt(Between).Items.Find(p => Resolve<AnimatorStateMachine>(p.Find("first")) == source);

    public AnimatorTransition[] GetStateMachineTransitions(AnimatorStateMachine source) =>
        PairOf(source)?.SequenceAt("second").Items.Select(t => Resolve<AnimatorTransition>(t)).OfType<AnimatorTransition>().ToArray() ?? [];

    public void SetStateMachineTransitions(AnimatorStateMachine source, AnimatorTransition[] transitions)
    {
        var pair = PairOf(source);
        if (pair is null)
        {
            pair = YamlNode.Map();
            pair.Add("first", YamlNode.Reference(source));
            Node.SequenceAt(Between).Items.Add(pair);
        }
        pair.Set("second", References.SequenceOf(transitions.Select(YamlNode.Reference)));
        MarkDirty();
    }

    public AnimatorState AddState(string name) =>
        AddState(name, states is [.., var last] ? last.position + StateSpacing : new(200, 0, 0));
    public AnimatorState AddState(string name, Vector3 position)
    {
        var made = new AnimatorState { name = name }.KeptWith(this);
        AddState(made, position);
        return made;
    }
    public void AddState(AnimatorState state, Vector3 position)
    {
        states = [.. states, new() { state = state, position = position }];
        if (defaultState == null)
            defaultState = state;
    }
    public void RemoveState(AnimatorState state) => states = states.Where(s => s.state != state).ToArray();

    public AnimatorStateMachine AddStateMachine(string name) => AddStateMachine(name, new(200, 0, 0));
    public AnimatorStateMachine AddStateMachine(string name, Vector3 position)
    {
        var made = new AnimatorStateMachine { name = name }.KeptWith(this);
        AddStateMachine(made, position);
        return made;
    }
    public void AddStateMachine(AnimatorStateMachine machine, Vector3 position) =>
        stateMachines = [.. stateMachines, new() { stateMachine = machine, position = position }];

    public AnimatorStateTransition AddAnyStateTransition(AnimatorState target)
    {
        var made = new AnimatorStateTransition { destinationState = target, hasExitTime = false, hasFixedDuration = true, duration = 0.25f }.KeptWith(this);
        anyStateTransitions = [.. anyStateTransitions, made];
        return made;
    }

    public AnimatorTransition AddEntryTransition(AnimatorState target) => AddEntryTransition(new AnimatorTransition { destinationState = target });
    public AnimatorTransition AddEntryTransition(AnimatorStateMachine target) =>
        AddEntryTransition(new AnimatorTransition { destinationStateMachine = target });
    private AnimatorTransition AddEntryTransition(AnimatorTransition made)
    {
        entryTransitions = [.. entryTransitions, made.KeptWith(this)];
        return made;
    }

    public T AddStateMachineBehaviour<T>() where T : StateMachineBehaviour
    {
        var made = ScriptableObject.CreateInstance<T>().KeptWith(this);
        behaviours = [.. behaviours, made];
        return made;
    }

    internal IEnumerable<Motion> Motions =>
        states.Select(s => s.state.motion).OfType<Motion>().Concat(stateMachines.SelectMany(m => m.stateMachine.Motions));
}

public class AnimatorState : Object
{
    private protected override YamlNode NewNode()
    {
        var made = base.NewNode();
        made.Add("serializedVersion", YamlNode.Scalar(6));
        made.Add("m_Speed", YamlNode.Scalar(1));
        made.Add("m_CycleOffset", YamlNode.Scalar(0));
        made.Add("m_Transitions", YamlNode.Sequence());
        made.Add("m_StateMachineBehaviours", YamlNode.Sequence());
        made.Add("m_Position", YamlValues.Of(new Vector3(50, 50, 0)));
        made.Add("m_IKOnFeet", YamlNode.Scalar(0));
        made.Add("m_WriteDefaultValues", YamlNode.Scalar(1));
        made.Add("m_Mirror", YamlNode.Scalar(0));
        made.Add("m_SpeedParameterActive", YamlNode.Scalar(0));
        made.Add("m_MirrorParameterActive", YamlNode.Scalar(0));
        made.Add("m_CycleOffsetParameterActive", YamlNode.Scalar(0));
        made.Add("m_TimeParameterActive", YamlNode.Scalar(0));
        made.Add("m_Motion", YamlNode.Reference(null));
        foreach (var text in new[] { "m_Tag", "m_SpeedParameter", "m_MirrorParameter", "m_CycleOffsetParameter", "m_TimeParameter" })
            made.Add(text, YamlNode.Scalar(""));
        return made;
    }

    private void Set(string key, bool value) => SetField(key, YamlNode.Scalar(value));
    private void Set(string key, float value) => SetField(key, YamlNode.Scalar(value));
    private void Set(string key, string value) => SetField(key, YamlNode.Scalar(value ?? ""));

    public int nameHash => Animator.StringToHash(name);
    public Motion? motion { get => GetReference<Motion>("m_Motion"); set => SetReference("m_Motion", value); }
    public string tag { get => Node.String("m_Tag"); set => Set("m_Tag", value); }
    public float speed { get => Node.Float("m_Speed", 1); set => Set("m_Speed", value); }
    public float cycleOffset { get => Node.Float("m_CycleOffset"); set => Set("m_CycleOffset", value); }
    public bool mirror { get => Node.Bool("m_Mirror"); set => Set("m_Mirror", value); }
    public bool iKOnFeet { get => Node.Bool("m_IKOnFeet"); set => Set("m_IKOnFeet", value); }
    public bool writeDefaultValues { get => Node.Bool("m_WriteDefaultValues"); set => Set("m_WriteDefaultValues", value); }
    public string speedParameter { get => Node.String("m_SpeedParameter"); set => Set("m_SpeedParameter", value); }
    public bool speedParameterActive { get => Node.Bool("m_SpeedParameterActive"); set => Set("m_SpeedParameterActive", value); }
    public string mirrorParameter { get => Node.String("m_MirrorParameter"); set => Set("m_MirrorParameter", value); }
    public bool mirrorParameterActive { get => Node.Bool("m_MirrorParameterActive"); set => Set("m_MirrorParameterActive", value); }
    public string cycleOffsetParameter { get => Node.String("m_CycleOffsetParameter"); set => Set("m_CycleOffsetParameter", value); }
    public bool cycleOffsetParameterActive { get => Node.Bool("m_CycleOffsetParameterActive"); set => Set("m_CycleOffsetParameterActive", value); }
    public string timeParameter { get => Node.String("m_TimeParameter"); set => Set("m_TimeParameter", value); }
    public bool timeParameterActive { get => Node.Bool("m_TimeParameterActive"); set => Set("m_TimeParameterActive", value); }

    public AnimatorStateTransition[] transitions
    {
        get => this.List<AnimatorStateTransition>("m_Transitions");
        set => this.SetList("m_Transitions", value);
    }

    public StateMachineBehaviour[] behaviours
    {
        get => this.List<StateMachineBehaviour>("m_StateMachineBehaviours");
        set => this.SetList("m_StateMachineBehaviours", value);
    }

    public void AddTransition(AnimatorStateTransition transition) => transitions = [.. transitions, transition];
    public void RemoveTransition(AnimatorStateTransition transition) =>
        transitions = transitions.Where(t => t != transition).ToArray();

    public AnimatorStateTransition AddTransition(AnimatorState target) => Lead(new() { destinationState = target }, hasExitTime: false);
    public AnimatorStateTransition AddTransition(AnimatorState target, bool defaultExitTime) =>
        Lead(new() { destinationState = target }, defaultExitTime);
    public AnimatorStateTransition AddTransition(AnimatorStateMachine target) =>
        Lead(new() { destinationStateMachine = target }, hasExitTime: false);
    public AnimatorStateTransition AddExitTransition() => AddExitTransition(false);
    public AnimatorStateTransition AddExitTransition(bool defaultExitTime) => Lead(new() { isExit = true }, defaultExitTime);

    private AnimatorStateTransition Lead(AnimatorStateTransition made, bool hasExitTime)
    {
        (made.hasExitTime, made.hasFixedDuration, made.duration) = (hasExitTime, true, 0.25f);
        if (hasExitTime)
            made.exitTime = 0.75f;
        AddTransition(made.KeptWith(this));
        return made;
    }

    public T AddStateMachineBehaviour<T>() where T : StateMachineBehaviour => (T)AddStateMachineBehaviour(typeof(T));
    public StateMachineBehaviour AddStateMachineBehaviour(Type type)
    {
        var made = (StateMachineBehaviour)ScriptableObject.CreateInstance(type).KeptWith(this);
        behaviours = [.. behaviours, made];
        return made;
    }
}

public enum AnimatorConditionMode { If = 1, IfNot = 2, Greater = 3, Less = 4, Equals = 6, NotEqual = 7 }

public struct AnimatorCondition
{
    public AnimatorConditionMode mode { get; set; }
    public string parameter { get; set; }
    public float threshold { get; set; }
}

public enum TransitionInterruptionSource { None, Source, Destination, SourceThenDestination, DestinationThenSource }

public class AnimatorTransitionBase : Object
{
    private protected override YamlNode NewNode()
    {
        var made = base.NewNode();
        made.Add("m_Conditions", YamlNode.Sequence());
        made.Add("m_DstStateMachine", YamlNode.Reference(null));
        made.Add("m_DstState", YamlNode.Reference(null));
        made.Add("m_Solo", YamlNode.Scalar(0));
        made.Add("m_Mute", YamlNode.Scalar(0));
        made.Add("m_IsExit", YamlNode.Scalar(0));
        made.Add("serializedVersion", YamlNode.Scalar(1));
        return made;
    }

    public AnimatorCondition[] conditions
    {
        get => Node.SequenceAt("m_Conditions").Items.Select(c => new AnimatorCondition
        {
            mode = (AnimatorConditionMode)c.Int("m_ConditionMode"),
            parameter = c.String("m_ConditionEvent"),
            threshold = c.Float("m_EventTreshold"),
        }).ToArray();
        set => SetField("m_Conditions", References.SequenceOf(value.Select(c =>
        {
            var saved = YamlNode.Map();
            saved.Add("m_ConditionMode", YamlNode.Scalar((int)c.mode));
            saved.Add("m_ConditionEvent", YamlNode.Scalar(c.parameter ?? ""));
            saved.Add("m_EventTreshold", YamlNode.Scalar(c.threshold));
            return saved;
        })));
    }

    public void AddCondition(AnimatorConditionMode mode, float threshold, string parameter) =>
        conditions = [.. conditions, new() { mode = mode, threshold = threshold, parameter = parameter }];
    public void RemoveCondition(AnimatorCondition condition)
    {
        var left = conditions.ToList();
        left.Remove(condition);
        conditions = left.ToArray();
    }

    public AnimatorState? destinationState
    {
        get => GetReference<AnimatorState>("m_DstState");
        set => SetReference("m_DstState", value);
    }

    public AnimatorStateMachine? destinationStateMachine
    {
        get => GetReference<AnimatorStateMachine>("m_DstStateMachine");
        set => SetReference("m_DstStateMachine", value);
    }

    private protected void Set(string key, bool value) => SetField(key, YamlNode.Scalar(value));
    private protected void Set(string key, float value) => SetField(key, YamlNode.Scalar(value));

    public bool isExit { get => Node.Bool("m_IsExit"); set => Set("m_IsExit", value); }
    public bool solo { get => Node.Bool("m_Solo"); set => Set("m_Solo", value); }
    public bool mute { get => Node.Bool("m_Mute"); set => Set("m_Mute", value); }
}

public class AnimatorStateTransition : AnimatorTransitionBase
{
    private protected override YamlNode NewNode()
    {
        var made = base.NewNode();
        made.Set("serializedVersion", YamlNode.Scalar(3));
        made.Add("m_TransitionDuration", YamlNode.Scalar(0));
        made.Add("m_TransitionOffset", YamlNode.Scalar(0));
        made.Add("m_ExitTime", YamlNode.Scalar(0));
        made.Add("m_HasExitTime", YamlNode.Scalar(0));
        made.Add("m_HasFixedDuration", YamlNode.Scalar(1));
        made.Add("m_InterruptionSource", YamlNode.Scalar(0));
        made.Add("m_OrderedInterruption", YamlNode.Scalar(1));
        made.Add("m_CanTransitionToSelf", YamlNode.Scalar(1));
        return made;
    }

    public float duration { get => Node.Float("m_TransitionDuration"); set => Set("m_TransitionDuration", value); }
    public float offset { get => Node.Float("m_TransitionOffset"); set => Set("m_TransitionOffset", value); }
    public float exitTime { get => Node.Float("m_ExitTime"); set => Set("m_ExitTime", value); }
    public bool hasExitTime { get => Node.Bool("m_HasExitTime"); set => Set("m_HasExitTime", value); }
    public bool hasFixedDuration { get => Node.Bool("m_HasFixedDuration"); set => Set("m_HasFixedDuration", value); }
    public bool orderedInterruption { get => Node.Bool("m_OrderedInterruption"); set => Set("m_OrderedInterruption", value); }
    public bool canTransitionToSelf { get => Node.Bool("m_CanTransitionToSelf"); set => Set("m_CanTransitionToSelf", value); }
    public TransitionInterruptionSource interruptionSource
    {
        get => (TransitionInterruptionSource)Node.Int("m_InterruptionSource");
        set => SetField("m_InterruptionSource", YamlNode.Scalar((int)value));
    }
}

public class AnimatorTransition : AnimatorTransitionBase { }

public struct ChildMotion
{
    public Motion? motion { get; set; }
    public float threshold { get; set; }
    public Vector2 position { get; set; }
    public float timeScale { get; set; }
    public float cycleOffset { get; set; }
    public string directBlendParameter { get; set; }
    public bool mirror { get; set; }
}

public enum BlendTreeType { Simple1D, SimpleDirectional2D, FreeformDirectional2D, FreeformCartesian2D, Direct }

public class BlendTree : Motion
{
    private const string Normalized = "m_NormalizedBlendValues";

    private protected override YamlNode NewNode()
    {
        var made = base.NewNode();
        made.Add("m_Childs", YamlNode.Sequence());
        made.Add("m_BlendParameter", YamlNode.Scalar("Blend"));
        made.Add("m_BlendParameterY", YamlNode.Scalar("Blend"));
        made.Add("m_MinThreshold", YamlNode.Scalar(0));
        made.Add("m_MaxThreshold", YamlNode.Scalar(1));
        made.Add("m_UseAutomaticThresholds", YamlNode.Scalar(1));
        made.Add(Normalized, YamlNode.Scalar(0));
        made.Add("m_BlendType", YamlNode.Scalar(0));
        return made;
    }

    public string blendParameter
    {
        get => Node.String("m_BlendParameter");
        set => SetField("m_BlendParameter", YamlNode.Scalar(value ?? ""));
    }

    public string blendParameterY
    {
        get => Node.String("m_BlendParameterY");
        set => SetField("m_BlendParameterY", YamlNode.Scalar(value ?? ""));
    }

    public BlendTreeType blendType
    {
        get => (BlendTreeType)Node.Int("m_BlendType");
        set => SetField("m_BlendType", YamlNode.Scalar((int)value));
    }

    public float minThreshold
    {
        get => Node.Float("m_MinThreshold");
        set => SetField("m_MinThreshold", YamlNode.Scalar(value));
    }

    public float maxThreshold
    {
        get => Node.Float("m_MaxThreshold");
        set => SetField("m_MaxThreshold", YamlNode.Scalar(value));
    }

    public bool useAutomaticThresholds
    {
        get => Node.Bool("m_UseAutomaticThresholds");
        set
        {
            SetField("m_UseAutomaticThresholds", YamlNode.Scalar(value));
            SpreadThresholds();
        }
    }

    public ChildMotion[] children
    {
        get => Node.SequenceAt("m_Childs").Items.Select(c => new ChildMotion
        {
            motion = Resolve<Motion>(c.Find("m_Motion")),
            threshold = c.Float("m_Threshold"),
            position = YamlValues.Vector2(c.Find("m_Position")),
            timeScale = c.Float("m_TimeScale", 1),
            cycleOffset = c.Float("m_CycleOffset"),
            directBlendParameter = c.String("m_DirectBlendParameter"),
            mirror = c.Bool("m_Mirror"),
        }).ToArray();
        set
        {
            SetField("m_Childs", References.SequenceOf(value.Select(c =>
            {
                var saved = YamlNode.Map();
                saved.Add("serializedVersion", YamlNode.Scalar(2));
                saved.Add("m_Motion", YamlNode.Reference(c.motion));
                saved.Add("m_Threshold", YamlNode.Scalar(c.threshold));
                saved.Add("m_Position", YamlValues.Of(c.position));
                saved.Add("m_TimeScale", YamlNode.Scalar(c.timeScale));
                saved.Add("m_CycleOffset", YamlNode.Scalar(c.cycleOffset));
                saved.Add("m_DirectBlendParameter", YamlNode.Scalar(c.directBlendParameter ?? ""));
                saved.Add("m_Mirror", YamlNode.Scalar(c.mirror));
                return saved;
            })));
            SpreadThresholds();
        }
    }

    private void SpreadThresholds()
    {
        var items = Node.SequenceAt("m_Childs").Items;
        if (!useAutomaticThresholds || blendType != BlendTreeType.Simple1D || items.Count == 0)
            return;
        for (var i = 0; i < items.Count; i++)
            items[i].Set("m_Threshold", YamlNode.Scalar(items.Count == 1 ? minThreshold : Mathf.Lerp(minThreshold, maxThreshold, i / (items.Count - 1f))));
    }

    public void AddChild(Motion? motion) => AddChild(motion, default, 0);
    public void AddChild(Motion? motion, float threshold) => AddChild(motion, default, threshold);
    public void AddChild(Motion? motion, Vector2 position) => AddChild(motion, position, 0);
    private void AddChild(Motion? motion, Vector2 position, float threshold) => children =
    [
        .. children,
        new() { motion = motion, position = position, threshold = threshold, timeScale = 1, directBlendParameter = blendParameter },
    ];
    public void RemoveChild(int index) => children = children.Where((_, i) => i != index).ToArray();

    public BlendTree CreateBlendTreeChild(float threshold)
    {
        var made = new BlendTree { name = "BlendTree" }.KeptWith(this);
        AddChild(made, threshold);
        return made;
    }

    internal override IEnumerable<AnimationClip> Clips => children.SelectMany(c => c.motion?.Clips ?? []);
}
