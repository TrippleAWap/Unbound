//! AnimatorController (91) assets with their state machines (1107), states (1102), transitions
//! (1101, 1109), blend trees (206) and VRChat state behaviours (114), plus AvatarMask (319),
//! VRCExpressionParameters and the avatar descriptor's playable layers.
//!
//! The state-machine classes are editor-only (no player type trees), so this reads the YAML
//! documents directly.

use std::collections::HashMap;

use crate::menu::menu_reference;
use crate::project::Project;
use crate::yaml::{Document, Node};

/// `AnimatorControllerParameterType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamType {
    /// 1.
    Float,
    /// 3.
    Int,
    /// 4.
    Bool,
    /// 9.
    Trigger,
}

/// A controller parameter.
#[derive(Debug, Clone, PartialEq)]
pub struct Parameter {
    /// `m_Name`.
    pub name: String,
    /// `m_Type`.
    pub ty: ParamType,
    /// Default value (floats, ints and bools all as f32).
    pub default: f32,
}

/// A controller layer.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    /// `m_Name`.
    pub name: String,
    /// Root state machine (index into [`Controller::machines`]).
    pub machine: Option<usize>,
    /// `m_Mask`: GUID of an external AvatarMask asset.
    pub mask: Option<String>,
    /// `m_BlendingMode` 1 = additive.
    pub additive: bool,
    /// `m_DefaultWeight` (Unity ignores it for layer 0, which is always 1).
    pub default_weight: f32,
    /// `m_SyncedLayerIndex` (-1 = not synced).
    pub synced: i32,
}

/// What a state or blend-tree child plays.
#[derive(Debug, Clone, PartialEq)]
pub enum Motion {
    /// Nothing.
    None,
    /// An AnimationClip asset by GUID.
    Clip(String),
    /// A blend tree in this controller (index into [`Controller::trees`]).
    Tree(usize),
}

/// A state.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    /// `m_Name`.
    pub name: String,
    /// `m_Speed`.
    pub speed: f32,
    /// `m_SpeedParameter` when active.
    pub speed_param: Option<String>,
    /// `m_CycleOffset`.
    pub cycle_offset: f32,
    /// `m_TimeParameter` when active (motion time: the parameter is the normalized time).
    pub time_param: Option<String>,
    /// `m_WriteDefaultValues`.
    pub write_defaults: bool,
    /// `m_IKOnFeet`: humanoid feet reach the clip's foot IK goals.
    pub ik_on_feet: bool,
    /// `m_Motion`.
    pub motion: Motion,
    /// Outgoing transitions (indices into [`Controller::transitions`]).
    pub transitions: Vec<usize>,
    /// VRChat behaviours on the state (indices into [`Controller::behaviours`]).
    pub behaviours: Vec<usize>,
}

/// `AnimatorConditionMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConditionMode {
    /// 1: bool/trigger true.
    If,
    /// 2: bool false.
    IfNot,
    /// 3.
    Greater,
    /// 4.
    Less,
    /// 6.
    Equals,
    /// 7.
    NotEqual,
}

/// A transition condition.
#[derive(Debug, Clone, PartialEq)]
pub struct Condition {
    /// `m_ConditionMode`.
    pub mode: ConditionMode,
    /// `m_ConditionEvent`: the parameter.
    pub param: String,
    /// `m_EventTreshold` (sic).
    pub threshold: f32,
}

/// Where a transition goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    /// A state.
    State(usize),
    /// A state machine (entered through its entry transitions or default state).
    Machine(usize),
    /// The owning state machine's exit.
    Exit,
    /// Nowhere (broken reference).
    None,
}

/// A state transition (1101) or an entry / state-machine transition (1109, no timing).
#[derive(Debug, Clone, PartialEq)]
pub struct Transition {
    /// All must hold.
    pub conditions: Vec<Condition>,
    /// Target.
    pub dest: Destination,
    /// `m_Solo`.
    pub solo: bool,
    /// `m_Mute`.
    pub mute: bool,
    /// `m_TransitionDuration` (seconds if `fixed_duration`, else normalized source time).
    pub duration: f32,
    /// `m_TransitionOffset`: normalized start time in the destination.
    pub offset: f32,
    /// `m_ExitTime` (normalized).
    pub exit_time: f32,
    /// `m_HasExitTime`.
    pub has_exit_time: bool,
    /// `m_HasFixedDuration`.
    pub fixed_duration: bool,
    /// `m_InterruptionSource` (0 none, 1 source, 2 destination, 3 source then destination,
    /// 4 destination then source).
    pub interruption_source: i32,
    /// `m_OrderedInterruption`.
    pub ordered_interruption: bool,
    /// `m_CanTransitionToSelf`.
    pub can_transition_to_self: bool,
}

/// A state machine.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StateMachine {
    /// `m_Name`.
    pub name: String,
    /// Child states.
    pub states: Vec<usize>,
    /// Child state machines.
    pub machines: Vec<usize>,
    /// `m_AnyStateTransitions`.
    pub any_state: Vec<usize>,
    /// `m_EntryTransitions`.
    pub entry: Vec<usize>,
    /// `m_StateMachineTransitions`: transitions out of a child machine's exit, by child machine.
    pub machine_transitions: Vec<(usize, Vec<usize>)>,
    /// `m_DefaultState`.
    pub default_state: Option<usize>,
}

/// `BlendTreeType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlendType {
    /// 0.
    Simple1D,
    /// 1.
    SimpleDirectional2D,
    /// 2.
    FreeformDirectional2D,
    /// 3.
    FreeformCartesian2D,
    /// 4.
    Direct,
}

/// A blend-tree child.
#[derive(Debug, Clone, PartialEq)]
pub struct Child {
    /// `m_Motion`.
    pub motion: Motion,
    /// `m_Threshold` (1D).
    pub threshold: f32,
    /// `m_Position` (2D).
    pub position: [f32; 2],
    /// `m_TimeScale`.
    pub time_scale: f32,
    /// `m_DirectBlendParameter` (direct trees).
    pub direct_param: String,
}

/// A blend tree.
#[derive(Debug, Clone, PartialEq)]
pub struct BlendTree {
    /// `m_Name`.
    pub name: String,
    /// `m_Childs` (sic).
    pub children: Vec<Child>,
    /// `m_BlendParameter`.
    pub param: String,
    /// `m_BlendParameterY`.
    pub param_y: String,
    /// `m_BlendType`.
    pub blend_type: BlendType,
    /// `m_NormalizedBlendValues` (direct trees: weights are normalized to sum 1).
    pub normalized: bool,
}

/// What a VRC state behaviour does. Recognized by field names, so no SDK script GUIDs are
/// needed.
#[derive(Debug, Clone, PartialEq)]
pub enum Behaviour {
    /// VRCAvatarParameterDriver.
    ParameterDriver {
        /// `localOnly`.
        local_only: bool,
        /// The writes, in order.
        params: Vec<DriverParam>,
    },
    /// VRCAnimatorLayerControl: blends one controller layer's weight.
    LayerControl {
        /// `playable` (VRC `BlendableLayer`: 0 Action, 1 FX, 2 Gesture, 3 Additive)
        /// [uncertain] enum order from SDK docs, not verified against the binary.
        playable: i32,
        /// `layer` index in that controller.
        layer: usize,
        /// `goalWeight`.
        goal: f32,
        /// `blendDuration` in seconds.
        duration: f32,
    },
    /// VRCPlayableLayerControl: blends a whole playable layer's weight.
    PlayableLayerControl {
        /// `layer` (BlendableLayer).
        playable: i32,
        /// `goalWeight`.
        goal: f32,
        /// `blendDuration`.
        duration: f32,
    },
    /// Anything else (tracking control, locomotion control, pose space…).
    Other,
}

/// One parameter-driver entry.
#[derive(Debug, Clone, PartialEq)]
pub struct DriverParam {
    /// `type`: 0 Set, 1 Add, 2 Random, 3 Copy.
    pub kind: i32,
    /// `name`: the destination parameter.
    pub name: String,
    /// `source` (Copy).
    pub source: String,
    /// `value`.
    pub value: f32,
    /// `valueMin`, `valueMax` (Random).
    pub range: (f32, f32),
    /// `chance` (Random bool/trigger).
    pub chance: f32,
    /// `convertRange` with `sourceMin/Max` → `destMin/Max` (Copy).
    pub convert: Option<([f32; 2], [f32; 2])>,
}

/// A decoded AnimatorController.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Controller {
    /// `m_Name`.
    pub name: String,
    /// `m_AnimatorParameters`.
    pub parameters: Vec<Parameter>,
    /// `m_AnimatorLayers`.
    pub layers: Vec<Layer>,
    /// Every state machine.
    pub machines: Vec<StateMachine>,
    /// Every state.
    pub states: Vec<State>,
    /// Every transition.
    pub transitions: Vec<Transition>,
    /// Every blend tree.
    pub trees: Vec<BlendTree>,
    /// Every state behaviour.
    pub behaviours: Vec<Behaviour>,
}

pub(crate) fn f32_of(n: &Node, key: &str) -> f32 {
    n.get(key)
        .and_then(Node::as_str)
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0.0)
}

pub(crate) fn i64_of(n: &Node, key: &str) -> i64 {
    n.get(key).and_then(Node::as_i64).unwrap_or(0)
}

pub(crate) fn bool_of(n: &Node, key: &str) -> bool {
    i64_of(n, key) != 0
}

pub(crate) fn str_of(n: &Node, key: &str) -> String {
    n.get(key)
        .and_then(Node::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

/// A `{fileID, guid}` reference: (fileID, guid if external).
pub(crate) fn reference(n: Option<&Node>) -> Option<(i64, Option<String>)> {
    let n = n?;
    let id = n.get("fileID")?.as_i64()?;
    if id == 0 {
        return None;
    }
    let guid = n
        .get("guid")
        .and_then(Node::as_str)
        .map(str::to_owned)
        .filter(|g| !g.is_empty());
    Some((id, guid))
}

/// Local fileID → index, per class.
struct Index {
    of: HashMap<i64, (i32, usize)>,
}

impl Index {
    fn get(&self, r: Option<(i64, Option<String>)>, class: i32) -> Option<usize> {
        match r? {
            (id, None) => self.of.get(&id).filter(|x| x.0 == class).map(|x| x.1),
            _ => None,
        }
    }
}

impl Controller {
    /// Loads the controller asset with this GUID.
    pub fn load(project: &Project, guid: &str) -> Result<Controller, String> {
        let docs = project
            .documents(guid)?
            .ok_or_else(|| format!("controller {guid} is not YAML"))?;
        Controller::from_documents(&docs)
    }

    /// Decodes a controller file's documents.
    pub fn from_documents(docs: &[Document]) -> Result<Controller, String> {
        // Index the objects of each class in file order.
        let mut counts: HashMap<i32, usize> = HashMap::new();
        let mut of = HashMap::new();
        for d in docs {
            let c = counts.entry(d.class_id).or_default();
            of.insert(d.file_id, (d.class_id, *c));
            *c += 1;
        }
        let ix = Index { of };
        let refs = |n: &Node, key: &str, class: i32| -> Vec<usize> {
            n.get(key)
                .map(Node::items)
                .unwrap_or(&[])
                .iter()
                .filter_map(|e| ix.get(reference(Some(e)), class))
                .collect()
        };
        let motion = |n: Option<&Node>| match reference(n) {
            Some((_, Some(g))) => Motion::Clip(g),
            r @ Some((_, None)) => ix.get(r, 206).map_or(Motion::None, Motion::Tree),
            None => Motion::None,
        };
        let mut c = Controller::default();
        let root = docs
            .iter()
            .find(|d| d.class_id == 91)
            .ok_or("no AnimatorController object")?;
        let b = &root.body;
        c.name = str_of(b, "m_Name");
        for p in b
            .get("m_AnimatorParameters")
            .map(Node::items)
            .unwrap_or(&[])
        {
            let ty = match i64_of(p, "m_Type") {
                1 => ParamType::Float,
                3 => ParamType::Int,
                4 => ParamType::Bool,
                9 => ParamType::Trigger,
                t => return Err(format!("parameter type {t}")),
            };
            let default = match ty {
                ParamType::Float => f32_of(p, "m_DefaultFloat"),
                ParamType::Int => i64_of(p, "m_DefaultInt") as f32,
                ParamType::Bool | ParamType::Trigger => {
                    f32::from(u8::from(bool_of(p, "m_DefaultBool")))
                }
            };
            c.parameters.push(Parameter {
                name: str_of(p, "m_Name"),
                ty,
                default,
            });
        }
        for l in b.get("m_AnimatorLayers").map(Node::items).unwrap_or(&[]) {
            c.layers.push(Layer {
                name: str_of(l, "m_Name"),
                machine: ix.get(reference(l.get("m_StateMachine")), 1107),
                mask: reference(l.get("m_Mask")).and_then(|r| r.1),
                additive: i64_of(l, "m_BlendingMode") == 1,
                default_weight: f32_of(l, "m_DefaultWeight"),
                synced: i64_of(l, "m_SyncedLayerIndex") as i32,
            });
        }
        let cond = |n: &Node| -> Vec<Condition> {
            n.get("m_Conditions")
                .map(Node::items)
                .unwrap_or(&[])
                .iter()
                .filter_map(|k| {
                    let mode = match i64_of(k, "m_ConditionMode") {
                        1 => ConditionMode::If,
                        2 => ConditionMode::IfNot,
                        3 => ConditionMode::Greater,
                        4 => ConditionMode::Less,
                        6 => ConditionMode::Equals,
                        7 => ConditionMode::NotEqual,
                        _ => return None,
                    };
                    Some(Condition {
                        mode,
                        param: str_of(k, "m_ConditionEvent"),
                        threshold: f32_of(k, "m_EventTreshold"),
                    })
                })
                .collect()
        };
        for d in docs {
            let n = &d.body;
            match d.class_id {
                1107 => {
                    let mut m = StateMachine {
                        name: str_of(n, "m_Name"),
                        states: n
                            .get("m_ChildStates")
                            .map(Node::items)
                            .unwrap_or(&[])
                            .iter()
                            .filter_map(|e| ix.get(reference(e.get("m_State")), 1102))
                            .collect(),
                        machines: n
                            .get("m_ChildStateMachines")
                            .map(Node::items)
                            .unwrap_or(&[])
                            .iter()
                            .filter_map(|e| ix.get(reference(e.get("m_StateMachine")), 1107))
                            .collect(),
                        any_state: refs(n, "m_AnyStateTransitions", 1101),
                        entry: refs(n, "m_EntryTransitions", 1109),
                        machine_transitions: Vec::new(),
                        default_state: ix.get(reference(n.get("m_DefaultState")), 1102),
                    };
                    // `m_StateMachineTransitions` is a map serialized as a list of
                    // `{first: {fileID}, second: [{fileID}…]}`.
                    for e in n
                        .get("m_StateMachineTransitions")
                        .map(Node::items)
                        .unwrap_or(&[])
                    {
                        if let Some(sm) = ix.get(reference(e.get("first")), 1107) {
                            m.machine_transitions.push((sm, refs(e, "second", 1109)));
                        }
                    }
                    c.machines.push(m);
                }
                1102 => {
                    let param = |active: &str, key: &str| {
                        bool_of(n, active)
                            .then(|| str_of(n, key))
                            .filter(|s| !s.is_empty())
                    };
                    c.states.push(State {
                        name: str_of(n, "m_Name"),
                        speed: f32_of(n, "m_Speed"),
                        speed_param: param("m_SpeedParameterActive", "m_SpeedParameter"),
                        cycle_offset: f32_of(n, "m_CycleOffset"),
                        time_param: param("m_TimeParameterActive", "m_TimeParameter"),
                        write_defaults: bool_of(n, "m_WriteDefaultValues"),
                        ik_on_feet: bool_of(n, "m_IKOnFeet"),
                        motion: motion(n.get("m_Motion")),
                        transitions: refs(n, "m_Transitions", 1101),
                        behaviours: refs(n, "m_StateMachineBehaviours", 114),
                    });
                }
                1101 | 1109 => {
                    let dest = if bool_of(n, "m_IsExit") {
                        Destination::Exit
                    } else if let Some(s) = ix.get(reference(n.get("m_DstState")), 1102) {
                        Destination::State(s)
                    } else if let Some(m) = ix.get(reference(n.get("m_DstStateMachine")), 1107) {
                        Destination::Machine(m)
                    } else {
                        Destination::None
                    };
                    let timed = d.class_id == 1101;
                    let t = Transition {
                        conditions: cond(n),
                        dest,
                        solo: bool_of(n, "m_Solo"),
                        mute: bool_of(n, "m_Mute"),
                        duration: if timed {
                            f32_of(n, "m_TransitionDuration")
                        } else {
                            0.0
                        },
                        offset: f32_of(n, "m_TransitionOffset"),
                        exit_time: f32_of(n, "m_ExitTime"),
                        has_exit_time: timed && bool_of(n, "m_HasExitTime"),
                        fixed_duration: bool_of(n, "m_HasFixedDuration"),
                        interruption_source: i64_of(n, "m_InterruptionSource") as i32,
                        ordered_interruption: bool_of(n, "m_OrderedInterruption"),
                        can_transition_to_self: bool_of(n, "m_CanTransitionToSelf"),
                    };
                    // Keep 1101 and 1109 in one list: shift 1109 indices past the 1101s.
                    c.transitions.push(t);
                }
                206 => {
                    let blend_type = match i64_of(n, "m_BlendType") {
                        1 => BlendType::SimpleDirectional2D,
                        2 => BlendType::FreeformDirectional2D,
                        3 => BlendType::FreeformCartesian2D,
                        4 => BlendType::Direct,
                        _ => BlendType::Simple1D,
                    };
                    let children = n
                        .get("m_Childs")
                        .map(Node::items)
                        .unwrap_or(&[])
                        .iter()
                        .map(|ch| {
                            let pos = ch.get("m_Position");
                            Child {
                                motion: motion(ch.get("m_Motion")),
                                threshold: f32_of(ch, "m_Threshold"),
                                position: [
                                    pos.map_or(0.0, |p| f32_of(p, "x")),
                                    pos.map_or(0.0, |p| f32_of(p, "y")),
                                ],
                                time_scale: f32_of(ch, "m_TimeScale"),
                                direct_param: str_of(ch, "m_DirectBlendParameter"),
                            }
                        })
                        .collect();
                    c.trees.push(BlendTree {
                        name: str_of(n, "m_Name"),
                        children,
                        param: str_of(n, "m_BlendParameter"),
                        param_y: str_of(n, "m_BlendParameterY"),
                        blend_type,
                        normalized: bool_of(n, "m_NormalizedBlendValues"),
                    });
                }
                114 => c.behaviours.push(behaviour(n)),
                _ => {}
            }
        }
        // The transitions list holds 1101s and 1109s in file order, but the index above
        // numbers each class separately: renumber 1109 references.
        let mut t1101 = Vec::new();
        let mut t1109 = Vec::new();
        for (i, d) in docs
            .iter()
            .filter(|d| d.class_id == 1101 || d.class_id == 1109)
            .enumerate()
        {
            if d.class_id == 1101 {
                t1101.push(i);
            } else {
                t1109.push(i);
            }
        }
        let map = |v: &mut Vec<usize>, table: &[usize]| {
            for x in v.iter_mut() {
                *x = table[*x];
            }
        };
        for s in &mut c.states {
            map(&mut s.transitions, &t1101);
        }
        for m in &mut c.machines {
            map(&mut m.any_state, &t1101);
            map(&mut m.entry, &t1109);
            for (_, v) in &mut m.machine_transitions {
                map(v, &t1109);
            }
        }
        Ok(c)
    }

    /// The state machine that directly contains `state`.
    pub fn machine_of_state(&self, state: usize) -> Option<usize> {
        self.machines.iter().position(|m| m.states.contains(&state))
    }

    /// The parent of a state machine.
    pub fn parent_machine(&self, machine: usize) -> Option<usize> {
        self.machines
            .iter()
            .position(|m| m.machines.contains(&machine))
    }

    /// Clip GUIDs used anywhere in the controller.
    pub fn clips(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .states
            .iter()
            .map(|s| &s.motion)
            .chain(
                self.trees
                    .iter()
                    .flat_map(|t| t.children.iter().map(|c| &c.motion)),
            )
            .filter_map(|m| match m {
                Motion::Clip(g) => Some(g.clone()),
                _ => None,
            })
            .collect();
        out.sort();
        out.dedup();
        out
    }
}

fn behaviour(n: &Node) -> Behaviour {
    if let Some(ps) = n.get("parameters").filter(|_| n.get("localOnly").is_some()) {
        let params = ps
            .items()
            .iter()
            .map(|p| DriverParam {
                kind: i64_of(p, "type") as i32,
                name: str_of(p, "name"),
                source: str_of(p, "source"),
                value: f32_of(p, "value"),
                range: (f32_of(p, "valueMin"), f32_of(p, "valueMax")),
                chance: f32_of(p, "chance"),
                convert: bool_of(p, "convertRange").then(|| {
                    (
                        [f32_of(p, "sourceMin"), f32_of(p, "sourceMax")],
                        [f32_of(p, "destMin"), f32_of(p, "destMax")],
                    )
                }),
            })
            .collect();
        return Behaviour::ParameterDriver {
            local_only: bool_of(n, "localOnly"),
            params,
        };
    }
    if n.get("goalWeight").is_some() && n.get("blendDuration").is_some() {
        if n.get("playable").is_some() {
            return Behaviour::LayerControl {
                playable: i64_of(n, "playable") as i32,
                layer: i64_of(n, "layer").max(0) as usize,
                goal: f32_of(n, "goalWeight"),
                duration: f32_of(n, "blendDuration"),
            };
        }
        return Behaviour::PlayableLayerControl {
            playable: i64_of(n, "layer") as i32,
            goal: f32_of(n, "goalWeight"),
            duration: f32_of(n, "blendDuration"),
        };
    }
    Behaviour::Other
}

/// An AvatarMask (319).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AvatarMask {
    /// `m_Mask`: humanoid body parts (`AvatarMaskBodyPart` order: Root, Body, Head, LeftLeg,
    /// RightLeg, LeftArm, RightArm, LeftFingers, RightFingers, LeftFootIK, RightFootIK,
    /// LeftHandIK, RightHandIK).
    pub body: Vec<bool>,
    /// `m_Elements`: transform paths and whether each is included. Empty = all included.
    pub transforms: Vec<(String, bool)>,
}

impl AvatarMask {
    /// Loads a mask asset.
    pub fn load(project: &Project, guid: &str) -> Result<AvatarMask, String> {
        let docs = project
            .documents(guid)?
            .ok_or_else(|| format!("mask {guid} is not YAML"))?;
        let d = docs
            .iter()
            .find(|d| d.class_id == 319)
            .ok_or("no AvatarMask object")?;
        Ok(AvatarMask::from_node(&d.body))
    }

    /// Decodes an AvatarMask body.
    pub fn from_node(n: &Node) -> AvatarMask {
        let hex = n.get("m_Mask").and_then(Node::as_str).unwrap_or("");
        let body = hex
            .as_bytes()
            .chunks(8)
            .filter(|c| c.len() == 8)
            .map(|c| {
                std::str::from_utf8(c)
                    .ok()
                    .and_then(|s| u32::from_str_radix(s, 16).ok())
            })
            .map(|v| v.is_some_and(|v| v != 0))
            .collect();
        let transforms = n
            .get("m_Elements")
            .map(Node::items)
            .unwrap_or(&[])
            .iter()
            .map(|e| (str_of(e, "m_Path"), f32_of(e, "m_Weight") > 0.0))
            .collect();
        AvatarMask { body, transforms }
    }

    /// Whether a transform path is animated through this mask.
    pub fn includes_transform(&self, path: &str) -> bool {
        if self.transforms.is_empty() {
            return true;
        }
        self.transforms
            .iter()
            .find(|(p, _)| p == path)
            .is_none_or(|(_, on)| *on)
    }

    /// Whether a body part (`AvatarMaskBodyPart` index) is included.
    pub fn includes_body(&self, part: usize) -> bool {
        self.body.get(part).copied().unwrap_or(true)
    }
}

/// An entry of VRCExpressionParameters.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ExpressionParameter {
    /// `name`.
    pub name: String,
    /// `valueType`: 0 Int, 1 Float, 2 Bool.
    pub value_type: i32,
    /// `defaultValue`.
    pub default: f32,
    /// `networkSynced`: counts toward VRChat's 256-bit sync budget. Assets from SDKs before
    /// the field existed have none, and every parameter there was synced.
    pub synced: bool,
    /// `saved`: kept between worlds.
    pub saved: bool,
}

/// Reads a VRCExpressionParameters asset.
pub fn expression_parameters(
    project: &Project,
    guid: &str,
) -> Result<Vec<ExpressionParameter>, String> {
    let docs = project
        .documents(guid)?
        .ok_or_else(|| format!("{guid} is not YAML"))?;
    let d = docs
        .iter()
        .find(|d| d.body.get("parameters").is_some())
        .ok_or("no parameters")?;
    Ok(d.body
        .get("parameters")
        .map(Node::items)
        .unwrap_or(&[])
        .iter()
        .map(|p| ExpressionParameter {
            name: str_of(p, "name"),
            value_type: i64_of(p, "valueType") as i32,
            default: f32_of(p, "defaultValue"),
            synced: p.get("networkSynced").is_none() || bool_of(p, "networkSynced"),
            saved: bool_of(p, "saved"),
        })
        .filter(|p| !p.name.is_empty())
        .collect())
}

/// VRChat `AnimLayerType`.
pub const LAYER_TYPES: [(i32, &str); 8] = [
    (0, "Base"),
    (2, "Additive"),
    (3, "Gesture"),
    (4, "Action"),
    (5, "FX"),
    (6, "Sitting"),
    (7, "TPose"),
    (8, "IKPose"),
];

/// A playable layer of the avatar descriptor.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayableLayer {
    /// `type` (see [`LAYER_TYPES`]).
    pub ty: i32,
    /// `animatorController` GUID (`None` when unset).
    pub controller: Option<String>,
    /// `mask` GUID.
    pub mask: Option<String>,
    /// `isDefault`: VRChat's built-in controller (not available here).
    pub is_default: bool,
}

/// The avatar descriptor's animation setup.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Descriptor {
    /// `baseAnimationLayers` then `specialAnimationLayers`.
    pub layers: Vec<PlayableLayer>,
    /// `expressionParameters` GUID.
    pub expression_parameters: Option<String>,
    /// [`menu_key`](crate::menu::menu_key) of `expressionsMenu` (the root of the action menu).
    pub expressions_menu: Option<String>,
}

/// Finds the VRCAvatarDescriptor in a prefab's documents (by its `baseAnimationLayers` field).
pub fn descriptor(project: &Project, prefab_guid: &str) -> Result<Option<Descriptor>, String> {
    let docs = project.documents(prefab_guid)?.unwrap_or_default();
    let Some(d) = docs
        .iter()
        .find(|d| d.class_id == 114 && d.body.get("baseAnimationLayers").is_some())
    else {
        return Ok(None);
    };
    let n = &d.body;
    let mut out = Descriptor {
        expression_parameters: reference(n.get("expressionParameters")).and_then(|r| r.1),
        expressions_menu: menu_reference(n.get("expressionsMenu"), None),
        ..Default::default()
    };
    let custom = bool_of(n, "customizeAnimationLayers");
    for key in ["baseAnimationLayers", "specialAnimationLayers"] {
        for l in n.get(key).map(Node::items).unwrap_or(&[]) {
            out.layers.push(PlayableLayer {
                ty: i64_of(l, "type") as i32,
                controller: custom
                    .then(|| reference(l.get("animatorController")).and_then(|r| r.1))
                    .flatten(),
                mask: reference(l.get("mask")).and_then(|r| r.1),
                is_default: !custom || bool_of(l, "isDefault"),
            });
        }
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "%YAML 1.1
--- !u!91 &9100000
AnimatorController:
  m_Name: Test
  m_AnimatorParameters:
  - m_Name: GestureLeft
    m_Type: 3
    m_DefaultFloat: 0
    m_DefaultInt: 2
    m_DefaultBool: 0
  m_AnimatorLayers:
  - m_Name: Left Hand
    m_StateMachine: {fileID: 1107000}
    m_Mask: {fileID: 0}
    m_BlendingMode: 0
    m_SyncedLayerIndex: -1
    m_DefaultWeight: 1
--- !u!1107 &1107000
AnimatorStateMachine:
  m_Name: Left Hand
  m_ChildStates:
  - m_State: {fileID: 1102001}
  - m_State: {fileID: 1102002}
  m_ChildStateMachines: []
  m_AnyStateTransitions:
  - {fileID: 1101001}
  m_EntryTransitions:
  - {fileID: 1109001}
  m_StateMachineTransitions: {}
  m_DefaultState: {fileID: 1102001}
--- !u!1101 &1101001
AnimatorStateTransition:
  m_Conditions:
  - m_ConditionMode: 6
    m_ConditionEvent: GestureLeft
    m_EventTreshold: 1
  m_DstStateMachine: {fileID: 0}
  m_DstState: {fileID: 1102002}
  m_TransitionDuration: 0.1
  m_HasExitTime: 0
  m_HasFixedDuration: 1
--- !u!1109 &1109001
AnimatorTransition:
  m_Conditions: []
  m_DstStateMachine: {fileID: 0}
  m_DstState: {fileID: 1102002}
--- !u!1102 &1102001
AnimatorState:
  m_Name: Idle
  m_Speed: 1
  m_Transitions: []
  m_StateMachineBehaviours: []
  m_WriteDefaultValues: 0
  m_Motion: {fileID: 0}
--- !u!1102 &1102002
AnimatorState:
  m_Name: Fist
  m_Speed: 1
  m_Transitions: []
  m_StateMachineBehaviours: []
  m_WriteDefaultValues: 1
  m_IKOnFeet: 1
  m_Motion: {fileID: 206001}
--- !u!206 &206001
BlendTree:
  m_Name: Blend Tree
  m_Childs:
  - m_Motion: {fileID: 7400000, guid: aaaa, type: 2}
    m_Threshold: 0
    m_Position: {x: 0, y: 0}
    m_TimeScale: 1
    m_DirectBlendParameter: GestureLeftWeight
  m_BlendParameter: GestureLeftWeight
  m_BlendType: 0
";

    #[test]
    fn decodes_controller() {
        let docs = crate::yaml::parse(SAMPLE).unwrap();
        let c = Controller::from_documents(&docs).unwrap();
        assert_eq!(c.parameters[0].ty, ParamType::Int);
        assert_eq!(c.parameters[0].default, 2.0);
        assert_eq!(c.layers[0].machine, Some(0));
        let m = &c.machines[0];
        assert_eq!(m.states, [0, 1]);
        assert_eq!(m.default_state, Some(0));
        // One 1101 (index 0) and one 1109 (index 1) in one list.
        assert_eq!(m.any_state, [0]);
        assert_eq!(m.entry, [1]);
        assert_eq!(c.transitions[0].dest, Destination::State(1));
        assert_eq!(c.transitions[0].conditions[0].mode, ConditionMode::Equals);
        assert!(c.transitions[0].fixed_duration);
        assert_eq!(c.states[1].motion, Motion::Tree(0));
        assert!(c.states[1].write_defaults);
        assert!(c.states[1].ik_on_feet && !c.states[0].ik_on_feet);
        assert_eq!(c.trees[0].children[0].motion, Motion::Clip("aaaa".into()));
        assert_eq!(c.clips(), ["aaaa"]);
    }

    #[test]
    fn mask_body_parts() {
        let n = crate::yaml::parse_mapping(
            "m_Mask: 01000000000000000100000000000000\nm_Elements: []\n",
        )
        .unwrap();
        let m = AvatarMask::from_node(&n);
        assert_eq!(m.body, [true, false, true, false]);
        assert!(m.includes_transform("Armature/Hips"));
    }
}
