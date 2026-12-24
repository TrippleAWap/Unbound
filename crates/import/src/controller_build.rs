//! AnimatorControllers (91) compiled to the form a player build stores: the
//! `ControllerConstant` (layers, flattened state machines, transitions, blend trees, parameter
//! values), the name table `m_TOS`, the clip list and the state behaviour ranges, as Unity
//! 2022.3's `AnimatorController::BuildAsset` makes them. Checked field by field against
//! Unity's own build of `fixtures/unity-ref/controllers` (`tools/unity-ref`,
//! `RefControllers.Run`).
//!
//! Names are hashed with CRC-32 (`Animator.StringToHash`). Each layer's states are flattened
//! machine by machine (depth first, a machine's own states before its sub-machines), then the
//! layer's default state is swapped to the front. Every machine gets an entry and an exit
//! selector; a transition into a machine or to an exit targets [`SELECTOR`] plus the
//! selector's index.

use std::collections::HashMap;

use unity_assets::value::{Object, Value};

use crate::blend2d;
use crate::clip_build::crc32;
use crate::controller::{bool_of, f32_of, i64_of, reference, str_of};
use crate::project::Project;
use crate::yaml::{Document, Node};

/// `m_DestinationState` of a transition into a selector: this plus the selector's index
/// (machine `i`'s entry is `2 * i`, its exit `2 * i + 1`).
pub const SELECTOR: u32 = 30000;
/// "None" in IDs and indices.
const NONE: u32 = u32::MAX;
/// `BlendTreeType::Direct`.
const DIRECT: i64 = 4;
/// Bits of `HumanPoseMask` per `AvatarMaskBodyPart` (from `HumanPoseMaskFromBodyMask`,
/// editor `0x1414f5140`): root, DoFs 1..=55, goals 56..=59, hands 60/61, TDoFs 62..=82.
const BODY_PART_BITS: [&[u32]; 13] = [
    &[0],
    &[1, 2, 3, 4, 5, 6, 7, 8, 9, 62, 63, 64],
    &[10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 65, 66],
    &[22, 23, 24, 25, 26, 27, 28, 29, 67, 68, 69, 70],
    &[30, 31, 32, 33, 34, 35, 36, 37, 71, 72, 73, 74],
    &[38, 39, 40, 41, 42, 43, 44, 45, 46, 75, 76, 77, 78],
    &[47, 48, 49, 50, 51, 52, 53, 54, 55, 79, 80, 81, 82],
    &[60],
    &[61],
    &[56],
    &[57],
    &[58],
    &[59],
];

fn obj(type_name: &str, fields: Vec<(&str, Value)>) -> Value {
    Value::Object(Object {
        type_name: type_name.into(),
        fields: fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
    })
}

/// An `OffsetPtr` to `v`.
fn ptr(v: Value) -> Value {
    obj("OffsetPtr", vec![("data", v)])
}

fn u(x: u32) -> Value {
    Value::UInt(x.into())
}

fn fl(x: f32) -> Value {
    Value::Float(x)
}

fn arr(v: Vec<Value>) -> Value {
    Value::Array(v)
}

fn pptr(file_id: i64, path_id: i64) -> Value {
    obj(
        "PPtr<Object>",
        vec![
            ("m_FileID", Value::Int(file_id)),
            ("m_PathID", Value::Int(path_id)),
        ],
    )
}

/// A motion as a state or blend tree child names it.
#[derive(Clone)]
enum Motion<'d> {
    None,
    /// A clip: its asset GUID and file ID.
    Clip(String, i64),
    /// A blend tree in the controller asset.
    Tree(&'d Node),
}

/// A state machine of a layer, flattened.
struct Machine<'d> {
    node: &'d Node,
    id: i64,
    /// `m_Name`; the layer's name for its root machine.
    name: String,
    /// Dot-separated path from the layer.
    full: String,
    parent: Option<usize>,
}

/// One layer's machines and states.
struct Flat<'d> {
    machines: Vec<Machine<'d>>,
    /// State file ID and its machine, in constant order.
    states: Vec<(i64, usize)>,
    /// The same in the asset's order (before the default state is swapped to the front).
    listed: Vec<(i64, usize)>,
    index: HashMap<i64, usize>,
}

struct Build<'d, 'p> {
    project: &'p mut Project,
    guid: String,
    docs: HashMap<i64, &'d Document>,
    tos: HashMap<u32, String>,
    /// `m_AnimationClips` as (asset GUID, file ID): every clip motion, repeats included.
    clips: Vec<(String, i64)>,
    /// The first index of each clip in [`Self::clips`].
    clip_ids: HashMap<(String, i64), u32>,
    /// Each clip's `m_Name` and `m_LoopTime`, read once.
    clip_info: HashMap<(String, i64), (String, bool)>,
}

/// Controller `guid` of `project` as a player build stores it.
pub fn build(project: &mut Project, guid: &str) -> Result<Value, String> {
    let docs = project
        .documents(guid)?
        .ok_or_else(|| format!("{guid}: not a YAML asset"))?;
    build_documents(project, guid, &docs)
}

/// [`build`] of the controller's parsed documents.
pub fn build_documents(
    project: &mut Project,
    guid: &str,
    docs: &[Document],
) -> Result<Value, String> {
    let ctl = docs
        .iter()
        .find(|d| d.class_id == 91)
        .ok_or_else(|| format!("{guid}: no AnimatorController"))?;
    let mut b = Build {
        project,
        guid: guid.to_owned(),
        docs: docs.iter().map(|d| (d.file_id, d)).collect(),
        tos: HashMap::new(),
        clips: Vec::new(),
        clip_ids: HashMap::new(),
        clip_info: HashMap::new(),
    };
    b.id("GravityWeight");
    b.controller(&ctl.body)
}

/// Transitions that take part: unmuted, and only the solo ones when any is solo.
fn active<'n>(ts: impl IntoIterator<Item = &'n Node>) -> Vec<&'n Node> {
    let live: Vec<&Node> = ts.into_iter().filter(|t| !bool_of(t, "m_Mute")).collect();
    if live.iter().any(|t| bool_of(t, "m_Solo")) {
        live.into_iter().filter(|t| bool_of(t, "m_Solo")).collect()
    } else {
        live
    }
}

fn items<'n>(n: &'n Node, key: &str) -> &'n [Node] {
    n.get(key).map(Node::items).unwrap_or(&[])
}

impl<'d> Build<'d, '_> {
    /// Hashes `s` and records it in `m_TOS`.
    fn id(&mut self, s: &str) -> u32 {
        let h = crc32(s.as_bytes());
        self.tos.entry(h).or_insert_with(|| s.to_owned());
        h
    }

    /// The hash of a parameter name, or 0 when `active` is off.
    fn param(&mut self, n: &Node, name: &str, active: &str) -> u32 {
        if bool_of(n, active) {
            let s = str_of(n, name);
            self.id(&s)
        } else {
            0
        }
    }

    /// A same-file object's body, by file ID.
    fn doc(&self, r: Option<&Node>, class_id: i32) -> Option<(i64, &'d Node)> {
        match reference(r)? {
            (id, None) => self
                .docs
                .get(&id)
                .filter(|d| d.class_id == class_id)
                .map(|d| (id, &d.body)),
            _ => None,
        }
    }

    /// The objects a list of references names, in order.
    fn docs_of(&self, n: &Node, key: &str, class_id: i32) -> Vec<&'d Node> {
        items(n, key)
            .iter()
            .filter_map(|r| self.doc(Some(r), class_id).map(|d| d.1))
            .collect()
    }

    fn motion(&self, r: Option<&Node>) -> Motion<'d> {
        match reference(r) {
            None => Motion::None,
            Some((id, Some(g))) => Motion::Clip(g, id),
            Some((id, None)) => match self.docs.get(&id) {
                Some(d) if d.class_id == 206 => Motion::Tree(&d.body),
                Some(d) if d.class_id == 74 => Motion::Clip(self.guid.clone(), id),
                _ => Motion::None,
            },
        }
    }

    /// Adds every clip of `m` to `m_AnimationClips`, blend tree children in their order.
    fn collect(&mut self, m: &Motion<'d>) {
        match m {
            Motion::None => {}
            Motion::Clip(g, id) => {
                let n = self.clips.len() as u32;
                self.clip_ids.entry((g.clone(), *id)).or_insert(n);
                self.clips.push((g.clone(), *id));
            }
            Motion::Tree(n) => {
                for c in items(n, "m_Childs") {
                    let cm = self.motion(c.get("m_Motion"));
                    self.collect(&cm);
                }
            }
        }
    }

    /// A clip's `m_Name` and `m_LoopTime` (empty and false when it isn't a YAML clip).
    fn clip_info(&mut self, g: &str, id: i64) -> (String, bool) {
        let key = (g.to_owned(), id);
        if let Some(i) = self.clip_info.get(&key) {
            return i.clone();
        }
        let docs = self
            .project
            .assets
            .get(g)
            .and_then(|a| a.data.as_deref())
            .and_then(clip_summary)
            .or_else(|| self.project.documents(g).ok().flatten())
            .unwrap_or_default();
        for d in docs.iter().filter(|d| d.class_id == 74) {
            let loops = d
                .body
                .get("m_AnimationClipSettings")
                .is_some_and(|s| bool_of(s, "m_LoopTime"));
            let info = (str_of(&d.body, "m_Name"), loops);
            self.clip_info.insert((g.to_owned(), d.file_id), info);
        }
        self.clip_info.entry(key).or_default().clone()
    }

    /// Records a clip's asset path followed by its name in `m_TOS`.
    fn clip_key(&mut self, g: &str, id: i64) {
        let Some(path) = self.project.assets.get(g).map(|a| a.path.clone()) else {
            return;
        };
        let (name, _) = self.clip_info(g, id);
        self.id(&format!("{path}{name}"));
    }

    fn clip_id(&self, g: &str, id: i64) -> u32 {
        self.clip_ids
            .get(&(g.to_owned(), id))
            .copied()
            .unwrap_or(NONE)
    }

    fn clip_loops(&mut self, g: &str, id: i64) -> bool {
        self.clip_info(g, id).1
    }

    /// Whether every clip of `m` loops (a state without clips counts as looping).
    fn loops(&mut self, m: &Motion<'d>) -> bool {
        match m {
            Motion::None => true,
            Motion::Clip(g, id) => self.clip_loops(g, *id),
            Motion::Tree(n) => items(n, "m_Childs").iter().all(|c| {
                let cm = self.motion(c.get("m_Motion"));
                self.loops(&cm)
            }),
        }
    }

    fn flatten(&self, root: i64, layer_name: &str) -> Flat<'d> {
        let mut f = Flat {
            machines: Vec::new(),
            states: Vec::new(),
            listed: Vec::new(),
            index: HashMap::new(),
        };
        self.visit(
            &mut f,
            root,
            None,
            layer_name.to_owned(),
            layer_name.to_owned(),
        );
        f.listed = f.states.clone();
        if let Some(root) = f.machines.first()
            && let Some((d, _)) = self.doc(root.node.get("m_DefaultState"), 1102)
            && let Some(i) = f.states.iter().position(|s| s.0 == d)
        {
            f.states.swap(0, i);
        }
        f.index = f.states.iter().enumerate().map(|(i, s)| (s.0, i)).collect();
        f
    }

    fn visit(&self, f: &mut Flat<'d>, id: i64, parent: Option<usize>, name: String, full: String) {
        let Some(d) = self.docs.get(&id).filter(|d| d.class_id == 1107) else {
            return;
        };
        let mi = f.machines.len();
        f.machines.push(Machine {
            node: &d.body,
            id,
            name,
            full: full.clone(),
            parent,
        });
        for c in items(&d.body, "m_ChildStates") {
            if let Some((sid, _)) = self.doc(c.get("m_State"), 1102) {
                f.states.push((sid, mi));
            }
        }
        for c in items(&d.body, "m_ChildStateMachines") {
            if let Some((cid, cn)) = self.doc(c.get("m_StateMachine"), 1107) {
                let n = str_of(cn, "m_Name");
                self.visit(f, cid, Some(mi), n.clone(), format!("{full}.{n}"));
            }
        }
    }

    fn state_names(&self, f: &Flat<'d>, si: usize) -> (String, String, String) {
        let (sid, mi) = f.states[si];
        let name = str_of(&self.docs[&sid].body, "m_Name");
        let m = &f.machines[mi];
        let path = format!("{}.{name}", m.name);
        let full = format!("{}.{name}", m.full);
        (name, path, full)
    }

    /// A transition's destination: index, full path and name.
    fn destination(&self, t: &Node, f: &Flat<'d>, from_machine: usize) -> (u32, String, String) {
        if let Some((sid, _)) = self.doc(t.get("m_DstState"), 1102)
            && let Some(&si) = f.index.get(&sid)
        {
            let (name, _, full) = self.state_names(f, si);
            return (si as u32, full, name);
        }
        if let Some((mid, mn)) = self.doc(t.get("m_DstStateMachine"), 1107)
            && let Some(mi) = f.machines.iter().position(|m| m.id == mid)
        {
            return (
                SELECTOR + 2 * mi as u32,
                "Exit".into(),
                str_of(mn, "m_Name"),
            );
        }
        let exit = if bool_of(t, "m_IsExit") {
            SELECTOR + 2 * from_machine as u32 + 1
        } else {
            NONE
        };
        (exit, "Exit".into(), "Exit".into())
    }

    fn conditions(&mut self, t: &Node) -> Value {
        let cs = items(t, "m_Conditions")
            .iter()
            .map(|c| {
                let event = str_of(c, "m_ConditionEvent");
                ptr(obj(
                    "ConditionConstant",
                    vec![
                        ("m_ConditionMode", u(i64_of(c, "m_ConditionMode") as u32)),
                        ("m_EventID", u(self.id(&event))),
                        ("m_EventThreshold", fl(f32_of(c, "m_EventTreshold"))),
                        ("m_ExitTime", fl(0.0)),
                    ],
                ))
            })
            .collect();
        arr(cs)
    }

    fn transition(
        &mut self,
        t: &Node,
        f: &Flat<'d>,
        (src_full, src_name, from_machine): (&str, &str, usize),
    ) -> Value {
        let (dst, dst_full, dst_name) = self.destination(t, f, from_machine);
        let conditions = self.conditions(t);
        let full = self.id(&format!("{src_full} -> {dst_full}"));
        let id = self.id(&format!("{src_name} -> {dst_name}"));
        let user = self.id(&str_of(t, "m_Name"));
        ptr(obj(
            "TransitionConstant",
            vec![
                ("m_ConditionConstantArray", conditions),
                ("m_DestinationState", u(dst)),
                ("m_FullPathID", u(full)),
                ("m_ID", u(id)),
                ("m_UserID", u(user)),
                (
                    "m_TransitionDuration",
                    fl(f32_of(t, "m_TransitionDuration")),
                ),
                ("m_TransitionOffset", fl(f32_of(t, "m_TransitionOffset"))),
                ("m_ExitTime", fl(f32_of(t, "m_ExitTime"))),
                ("m_HasExitTime", Value::Bool(bool_of(t, "m_HasExitTime"))),
                (
                    "m_HasFixedDuration",
                    Value::Bool(bool_of(t, "m_HasFixedDuration")),
                ),
                (
                    "m_InterruptionSource",
                    Value::Int(i64_of(t, "m_InterruptionSource")),
                ),
                (
                    "m_OrderedInterruption",
                    Value::Bool(bool_of(t, "m_OrderedInterruption")),
                ),
                (
                    "m_CanTransitionToSelf",
                    Value::Bool(bool_of(t, "m_CanTransitionToSelf")),
                ),
            ],
        ))
    }

    /// A blend tree node with no children of its own.
    fn node_value(
        blend_type: u32,
        events: (u32, u32),
        children: Vec<u32>,
        data: (Vec<f32>, Vec<[f32; 2]>, blend2d::Freeform, Vec<u32>, bool),
        clip: (u32, f32, f32, bool),
    ) -> Value {
        let (thresholds, positions, free, direct, normalized) = data;
        let v2 = |[x, y]: [f32; 2]| obj("Vector2f", vec![("x", fl(x)), ("y", fl(y))]);
        obj(
            "BlendTreeNodeConstant",
            vec![
                ("m_BlendType", u(blend_type)),
                ("m_BlendEventID", u(events.0)),
                ("m_BlendEventYID", u(events.1)),
                ("m_ChildIndices", arr(children.into_iter().map(u).collect())),
                (
                    "m_Blend1dData",
                    ptr(obj(
                        "Blend1dDataConstant",
                        vec![(
                            "m_ChildThresholdArray",
                            arr(thresholds.into_iter().map(fl).collect()),
                        )],
                    )),
                ),
                (
                    "m_Blend2dData",
                    ptr(obj(
                        "Blend2dDataConstant",
                        vec![
                            (
                                "m_ChildPositionArray",
                                arr(positions.into_iter().map(v2).collect()),
                            ),
                            (
                                "m_ChildMagnitudeArray",
                                arr(free.magnitudes.into_iter().map(fl).collect()),
                            ),
                            (
                                "m_ChildPairVectorArray",
                                arr(free.pair_vectors.into_iter().map(v2).collect()),
                            ),
                            (
                                "m_ChildPairAvgMagInvArray",
                                arr(free.pair_avg_mag_inv.into_iter().map(fl).collect()),
                            ),
                            (
                                "m_ChildNeighborListArray",
                                arr(free
                                    .neighbors
                                    .into_iter()
                                    .map(|n| {
                                        obj(
                                            "MotionNeighborList",
                                            vec![(
                                                "m_NeighborArray",
                                                arr(n.into_iter().map(u).collect()),
                                            )],
                                        )
                                    })
                                    .collect()),
                            ),
                        ],
                    )),
                ),
                (
                    "m_BlendDirectData",
                    ptr(obj(
                        "BlendDirectDataConstant",
                        vec![
                            (
                                "m_ChildBlendEventIDArray",
                                arr(direct.into_iter().map(u).collect()),
                            ),
                            ("m_NormalizedBlendValues", Value::Bool(normalized)),
                        ],
                    )),
                ),
                ("m_ClipID", u(clip.0)),
                ("m_Duration", fl(clip.1)),
                ("m_CycleOffset", fl(clip.2)),
                ("m_Mirror", Value::Bool(clip.3)),
            ],
        )
    }

    /// Adds `m`'s nodes (depth first) and returns its index.
    fn node(&mut self, m: &Motion<'d>, child: (f32, f32, bool), nodes: &mut Vec<Value>) -> u32 {
        let at = nodes.len();
        nodes.push(Value::Bool(false));
        let empty = || {
            (
                Vec::new(),
                Vec::new(),
                blend2d::Freeform::default(),
                Vec::new(),
                false,
            )
        };
        let v = match m {
            Motion::None => unreachable!("empty motions have no node"),
            Motion::Clip(g, id) => {
                let clip = self.clip_id(g, *id);
                Self::node_value(
                    0,
                    (NONE, NONE),
                    Vec::new(),
                    empty(),
                    (clip, 1.0 / child.0, child.1, child.2),
                )
            }
            Motion::Tree(n) => {
                let ty = i64_of(n, "m_BlendType");
                let mut kids: Vec<(&Node, Motion<'d>)> = items(n, "m_Childs")
                    .iter()
                    .map(|c| (c, self.motion(c.get("m_Motion"))))
                    .filter(|(_, m)| !matches!(m, Motion::None))
                    .collect();
                if ty == 0 {
                    kids.sort_by(|a, b| {
                        f32_of(a.0, "m_Threshold").total_cmp(&f32_of(b.0, "m_Threshold"))
                    });
                }
                // Unity names every child's direct parameter and clip (asset path + clip
                // name) in `m_TOS`, whatever the tree's type.
                for c in items(n, "m_Childs") {
                    self.id(&str_of(c, "m_DirectBlendParameter"));
                }
                for (_, cm) in &kids {
                    if let Motion::Clip(g, id) = cm {
                        self.clip_key(g, *id);
                    }
                }
                let mut children = Vec::new();
                for (c, cm) in &kids {
                    let k = (
                        f32_of(c, "m_TimeScale"),
                        f32_of(c, "m_CycleOffset"),
                        bool_of(c, "m_Mirror"),
                    );
                    children.push(self.node(cm, k, nodes));
                }
                let x = str_of(n, "m_BlendParameter");
                let y = str_of(n, "m_BlendParameterY");
                let events = match ty {
                    0 => (self.id(&x), NONE),
                    DIRECT => (NONE, NONE),
                    _ => (self.id(&x), self.id(&y)),
                };
                let mut data = empty();
                match ty {
                    0 => data.0 = kids.iter().map(|c| f32_of(c.0, "m_Threshold")).collect(),
                    DIRECT => {
                        data.3 = kids
                            .iter()
                            .map(|c| self.id(&str_of(c.0, "m_DirectBlendParameter")))
                            .collect();
                        data.4 = bool_of(n, "m_NormalizedBlendValues");
                    }
                    _ => {
                        data.1 = kids
                            .iter()
                            .map(|c| {
                                let p = c.0.get("m_Position");
                                [
                                    p.map_or(0.0, |p| f32_of(p, "x")),
                                    p.map_or(0.0, |p| f32_of(p, "y")),
                                ]
                            })
                            .collect();
                        data.2 = blend2d::precompute(ty as u32, &data.1);
                    }
                }
                Self::node_value(ty as u32, events, children, data, (NONE, 0.0, 0.0, false))
            }
        };
        nodes[at] = v;
        at as u32
    }

    fn tree_constant(&mut self, m: &Motion<'d>) -> Value {
        let mut nodes = Vec::new();
        self.node(m, (1.0, 0.0, false), &mut nodes);
        ptr(obj(
            "BlendTreeConstant",
            vec![("m_NodeArray", arr(nodes.into_iter().map(ptr).collect()))],
        ))
    }

    /// State `si` of `f`, with the motion each synchronized layer gives it.
    fn state(&mut self, f: &Flat<'d>, si: usize, synced: &[HashMap<i64, Motion<'d>>]) -> Value {
        let (sid, mi) = f.states[si];
        let n = &self.docs[&sid].body;
        let (name, path, full) = self.state_names(f, si);
        let transitions: Vec<Value> = active(self.docs_of(n, "m_Transitions", 1101))
            .into_iter()
            .map(|t| self.transition(t, f, (&full, &name, mi)))
            .collect();
        let own = self.motion(n.get("m_Motion"));
        let mut indices = Vec::new();
        let mut trees = Vec::new();
        for m in
            std::iter::once(&own).chain(synced.iter().map(|s| s.get(&sid).unwrap_or(&Motion::None)))
        {
            if matches!(m, Motion::None) {
                indices.push(Value::Int(-1));
            } else {
                indices.push(Value::Int(trees.len() as i64));
                let t = self.tree_constant(m);
                trees.push(t);
            }
        }
        let looping = self.loops(&own);
        let tag = str_of(n, "m_Tag");
        ptr(obj(
            "StateConstant",
            vec![
                ("m_TransitionConstantArray", arr(transitions)),
                ("m_BlendTreeConstantIndexArray", arr(indices)),
                ("m_BlendTreeConstantArray", arr(trees)),
                ("m_NameID", u(self.id(&name))),
                ("m_PathID", u(self.id(&path))),
                ("m_FullPathID", u(self.id(&full))),
                ("m_TagID", u(self.id(&tag))),
                (
                    "m_SpeedParamID",
                    u(self.param(n, "m_SpeedParameter", "m_SpeedParameterActive")),
                ),
                (
                    "m_MirrorParamID",
                    u(self.param(n, "m_MirrorParameter", "m_MirrorParameterActive")),
                ),
                (
                    "m_CycleOffsetParamID",
                    u(self.param(n, "m_CycleOffsetParameter", "m_CycleOffsetParameterActive")),
                ),
                (
                    "m_TimeParamID",
                    u(self.param(n, "m_TimeParameter", "m_TimeParameterActive")),
                ),
                ("m_Speed", fl(f32_of(n, "m_Speed"))),
                ("m_CycleOffset", fl(f32_of(n, "m_CycleOffset"))),
                ("m_IKOnFeet", Value::Bool(bool_of(n, "m_IKOnFeet"))),
                (
                    "m_WriteDefaultValues",
                    Value::Bool(bool_of(n, "m_WriteDefaultValues")),
                ),
                ("m_Loop", Value::Bool(looping)),
                ("m_Mirror", Value::Bool(bool_of(n, "m_Mirror"))),
            ],
        ))
    }

    fn selector_transition(&mut self, dst: u32, conditions: Value) -> Value {
        ptr(obj(
            "SelectorTransitionConstant",
            vec![
                ("m_Destination", u(dst)),
                ("m_ConditionConstantArray", conditions),
            ],
        ))
    }

    fn default_state(&self, f: &Flat<'d>, m: &Machine<'d>) -> Option<u32> {
        let (d, _) = self.doc(m.node.get("m_DefaultState"), 1102)?;
        f.index.get(&d).map(|&i| i as u32)
    }

    /// Machine `mi`'s entry and exit selectors.
    fn selectors(&mut self, f: &Flat<'d>, mi: usize) -> [Value; 2] {
        let m = &f.machines[mi];
        let mut entry = Vec::new();
        for t in active(self.docs_of(m.node, "m_EntryTransitions", 1109)) {
            let (dst, _, _) = self.destination(t, f, mi);
            let c = self.conditions(t);
            entry.push(self.selector_transition(dst, c));
        }
        let d = self.default_state(f, m).unwrap_or(NONE);
        entry.push(self.selector_transition(d, arr(Vec::new())));
        let mut exit = Vec::new();
        match m.parent {
            None => exit.push(self.selector_transition(SELECTOR, arr(Vec::new()))),
            Some(p) => {
                let pm = &f.machines[p];
                let ts: Vec<&Node> = items(pm.node, "m_StateMachineTransitions")
                    .iter()
                    .filter(|e| self.doc(e.get("first"), 1107).map(|d| d.0) == Some(m.id))
                    .flat_map(|e| {
                        e.get("second")
                            .map(Node::items)
                            .unwrap_or(&[])
                            .iter()
                            .filter_map(|r| self.doc(Some(r), 1109).map(|d| d.1))
                    })
                    .collect();
                let ts = active(ts);
                if ts.is_empty() {
                    let d = self.default_state(f, pm).unwrap_or(NONE);
                    exit.push(self.selector_transition(d, arr(Vec::new())));
                } else {
                    for t in ts {
                        let (dst, _, _) = self.destination(t, f, p);
                        let c = self.conditions(t);
                        exit.push(self.selector_transition(dst, c));
                    }
                }
            }
        }
        // Machine paths are hashed but not named in `m_TOS`.
        let id = crc32(f.machines[mi].full.as_bytes());
        [(entry, true), (exit, false)].map(|(ts, is_entry)| {
            ptr(obj(
                "SelectorStateConstant",
                vec![
                    ("m_TransitionConstantArray", arr(ts)),
                    ("m_FullPathID", u(id)),
                    ("m_IsEntry", Value::Bool(is_entry)),
                ],
            ))
        })
    }

    fn state_machine(&mut self, f: &Flat<'d>, synced: &[HashMap<i64, Motion<'d>>]) -> Value {
        let states: Vec<Value> = (0..f.states.len())
            .map(|si| self.state(f, si, synced))
            .collect();
        let mut any = Vec::new();
        for (mi, m) in f.machines.iter().enumerate() {
            for t in active(self.docs_of(m.node, "m_AnyStateTransitions", 1101)) {
                let name = "AnyState";
                any.push(self.transition(t, f, ("Entry", name, mi)));
            }
        }
        let selectors: Vec<Value> = (0..f.machines.len())
            .flat_map(|mi| self.selectors(f, mi))
            .collect();
        ptr(obj(
            "StateMachineConstant",
            vec![
                ("m_StateConstantArray", arr(states)),
                ("m_AnyStateTransitionConstantArray", arr(any)),
                ("m_SelectorStateConstantArray", arr(selectors)),
                ("m_DefaultState", u(0)),
                ("m_SynchronizedLayerCount", u(1 + synced.len() as u32)),
            ],
        ))
    }

    /// `m_BodyMask` and `m_SkeletonMask` of a layer's mask.
    fn mask(&mut self, r: Option<&Node>) -> (Value, Value) {
        let mut words = [u32::MAX, u32::MAX, (1 << 19) - 1];
        let mut elements = Vec::new();
        let mask = reference(r).and_then(|(id, g)| {
            let g = g.unwrap_or_else(|| self.guid.clone());
            let docs = self.project.documents(&g).ok().flatten()?;
            docs.into_iter()
                .find(|d| d.class_id == 319 && d.file_id == id)
                .map(|d| d.body)
        });
        if let Some(m) = &mask {
            let hex = m.get("m_Mask").and_then(Node::as_str).unwrap_or("");
            for (part, bits) in BODY_PART_BITS.iter().enumerate() {
                let on = hex
                    .get(part * 8..part * 8 + 8)
                    .and_then(|s| u32::from_str_radix(s, 16).ok())
                    .is_none_or(|v| v != 0);
                if !on {
                    for &bit in *bits {
                        words[(bit / 32) as usize] &= !(1 << (bit % 32));
                    }
                }
            }
            for e in items(m, "m_Elements") {
                elements.push(obj(
                    "SkeletonMaskElement",
                    vec![
                        ("m_PathHash", u(crc32(str_of(e, "m_Path").as_bytes()))),
                        ("m_Weight", fl(f32_of(e, "m_Weight"))),
                    ],
                ));
            }
        }
        let body = obj(
            "HumanPoseMask",
            vec![
                ("word0", u(words[0])),
                ("word1", u(words[1])),
                ("word2", u(words[2])),
            ],
        );
        let skeleton = ptr(obj("SkeletonMask", vec![("m_Data", arr(elements))]));
        (body, skeleton)
    }

    fn values(&mut self, ctl: &Node) -> (Value, Value) {
        let mut ids = Vec::new();
        let (mut floats, mut ints, mut bools) = (Vec::new(), Vec::new(), Vec::new());
        for p in items(ctl, "m_AnimatorParameters") {
            let ty = i64_of(p, "m_Type") as u32;
            let index = match ty {
                1 => {
                    floats.push(fl(f32_of(p, "m_DefaultFloat")));
                    floats.len()
                }
                3 => {
                    ints.push(Value::Int(i64_of(p, "m_DefaultInt")));
                    ints.len()
                }
                _ => {
                    bools.push(Value::Bool(bool_of(p, "m_DefaultBool")));
                    bools.len()
                }
            } - 1;
            let id = self.id(&str_of(p, "m_Name"));
            ids.push(obj(
                "ValueConstant",
                vec![
                    ("m_ID", u(id)),
                    ("m_Type", u(ty)),
                    ("m_Index", u(index as u32)),
                ],
            ));
        }
        let values = ptr(obj("ValueArrayConstant", vec![("m_ValueArray", arr(ids))]));
        let defaults = ptr(obj(
            "ValueArray",
            vec![
                ("m_PositionValues", arr(Vec::new())),
                ("m_QuaternionValues", arr(Vec::new())),
                ("m_ScaleValues", arr(Vec::new())),
                ("m_FloatValues", arr(floats)),
                ("m_IntValues", arr(ints)),
                ("m_BoolValues", arr(bools)),
            ],
        ));
        (values, defaults)
    }

    fn controller(&mut self, ctl: &'d Node) -> Result<Value, String> {
        let layers = items(ctl, "m_AnimatorLayers");
        // Clips first: IDs index the full list.
        let mut flats: Vec<Option<Flat<'d>>> = Vec::new();
        for l in layers {
            let synced = i64_of(l, "m_SyncedLayerIndex");
            if synced >= 0 {
                for e in items(l, "m_Motions") {
                    let m = self.motion(e.get("m_Motion"));
                    self.collect(&m);
                }
                flats.push(None);
                continue;
            }
            let root = reference(l.get("m_StateMachine")).map_or(0, |r| r.0);
            let f = self.flatten(root, &str_of(l, "m_Name"));
            for &(sid, _) in &f.listed {
                let m = self.motion(self.docs[&sid].body.get("m_Motion"));
                self.collect(&m);
            }
            flats.push(Some(f));
        }

        let mut machine_index = vec![0u32; layers.len()];
        let mut machines = Vec::new();
        for (li, l) in layers.iter().enumerate() {
            let Some(f) = &flats[li] else { continue };
            let synced: Vec<HashMap<i64, Motion<'d>>> = layers
                .iter()
                .filter(|o| i64_of(o, "m_SyncedLayerIndex") == li as i64)
                .map(|o| {
                    items(o, "m_Motions")
                        .iter()
                        .filter_map(|e| {
                            let (sid, _) = self.doc(e.get("m_State"), 1102)?;
                            Some((sid, self.motion(e.get("m_Motion"))))
                        })
                        .collect()
                })
                .collect();
            let _ = l;
            machine_index[li] = machines.len() as u32;
            machines.push(self.state_machine(f, &synced));
        }

        let mut layer_values = Vec::new();
        let mut sync_seen: HashMap<i64, u32> = HashMap::new();
        for (li, l) in layers.iter().enumerate() {
            let synced = i64_of(l, "m_SyncedLayerIndex");
            let (sm, sync_index) = if synced >= 0 {
                let k = sync_seen.entry(synced).or_default();
                *k += 1;
                (machine_index.get(synced as usize).copied().unwrap_or(0), *k)
            } else {
                (machine_index[li], 0)
            };
            let (body, skeleton) = self.mask(l.get("m_Mask"));
            let binding = self.id(&str_of(l, "m_Name"));
            layer_values.push(ptr(obj(
                "LayerConstant",
                vec![
                    ("m_StateMachineIndex", u(sm)),
                    ("m_StateMachineSynchronizedLayerIndex", u(sync_index)),
                    ("m_BodyMask", body),
                    ("m_SkeletonMask", skeleton),
                    ("m_Binding", u(binding)),
                    (
                        "(int&)m_LayerBlendingMode",
                        Value::Int(i64_of(l, "m_BlendingMode")),
                    ),
                    ("m_DefaultWeight", fl(f32_of(l, "m_DefaultWeight"))),
                    ("m_IKPass", Value::Bool(bool_of(l, "m_IKPass"))),
                    (
                        "m_SyncedLayerAffectsTiming",
                        Value::Bool(bool_of(l, "m_SyncedLayerAffectsTiming")),
                    ),
                ],
            )));
        }

        let (values, defaults) = self.values(ctl);
        let (ranges, indices, behaviours) = self.behaviours(layers, &flats);
        let constant = obj(
            "ControllerConstant",
            vec![
                ("m_LayerArray", arr(layer_values)),
                ("m_StateMachineArray", arr(machines)),
                ("m_Values", values),
                ("m_DefaultValues", defaults),
            ],
        );
        let clips: Vec<Value> = self
            .clips
            .clone()
            .into_iter()
            .map(|(g, id)| {
                let file = if g == self.guid {
                    0
                } else {
                    self.project.file_id_of(&g)
                };
                pptr(file, id)
            })
            .collect();
        let mut tos: Vec<(u32, String)> = self.tos.drain().collect();
        tos.sort();
        Ok(obj(
            "AnimatorController",
            vec![
                ("m_Name", Value::String(str_of(ctl, "m_Name"))),
                (
                    "m_ControllerSize",
                    u(crate::controller_size::size(&constant)),
                ),
                ("m_Controller", constant),
                (
                    "m_TOS",
                    Value::Map(
                        tos.into_iter()
                            .map(|(k, s)| (u(k), Value::String(s)))
                            .collect(),
                    ),
                ),
                ("m_AnimationClips", arr(clips)),
                (
                    "m_StateMachineBehaviourVectorDescription",
                    obj(
                        "StateMachineBehaviourVectorDescription",
                        vec![
                            ("m_StateMachineBehaviourRanges", Value::Map(ranges)),
                            ("m_StateMachineBehaviourIndices", arr(indices)),
                        ],
                    ),
                ),
                ("m_StateMachineBehaviours", arr(behaviours)),
                (
                    "m_MultiThreadedStateMachine",
                    Value::Bool(
                        ctl.get("m_MultiThreadedStateMachine")
                            .is_none_or(|_| bool_of(ctl, "m_MultiThreadedStateMachine")),
                    ),
                ),
            ],
        ))
    }

    /// State behaviours: ranges by (state or machine full path ID, layer), sorted; the index
    /// list; the behaviours, each once. A machine's behaviours also run in every state in it.
    #[allow(clippy::type_complexity)]
    fn behaviours(
        &mut self,
        layers: &[Node],
        flats: &[Option<Flat<'d>>],
    ) -> (Vec<(Value, Value)>, Vec<Value>, Vec<Value>) {
        let mut unique: Vec<i64> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        let mut ranges: Vec<((u32, i64), (u32, u32))> = Vec::new();
        let own = |b: &Self, n: &Node| -> Vec<i64> {
            items(n, "m_StateMachineBehaviours")
                .iter()
                .filter_map(|r| b.doc(Some(r), 114).map(|d| d.0))
                .collect()
        };
        for (li, f) in flats.iter().enumerate() {
            let Some(f) = f else { continue };
            let _ = &layers[li];
            // Each machine's behaviours with its ancestors' first.
            let mut inherited: Vec<Vec<i64>> = Vec::new();
            for m in &f.machines {
                let mut list = m.parent.map(|p| inherited[p].clone()).unwrap_or_default();
                list.extend(own(self, m.node));
                inherited.push(list);
            }
            let mut add = |key: u32, list: Vec<i64>, indices: &mut Vec<u32>| {
                let start = indices.len() as u32;
                for b in &list {
                    let i = match unique.iter().position(|x| x == b) {
                        Some(i) => i,
                        None => {
                            unique.push(*b);
                            unique.len() - 1
                        }
                    };
                    indices.push(i as u32);
                }
                ranges.push(((key, li as i64), (start, list.len() as u32)));
            };
            for (mi, m) in f.machines.iter().enumerate() {
                if !inherited[mi].is_empty() {
                    let key = crc32(m.full.as_bytes());
                    add(key, inherited[mi].clone(), &mut indices);
                }
            }
            for si in 0..f.states.len() {
                let (sid, mi) = f.states[si];
                let mut list = inherited[mi].clone();
                list.extend(own(self, &self.docs[&sid].body));
                if !list.is_empty() {
                    let (_, _, full) = self.state_names(f, si);
                    add(crc32(full.as_bytes()), list, &mut indices);
                }
            }
        }
        ranges.sort_by_key(|r| r.0);
        let ranges = ranges
            .into_iter()
            .map(|((id, layer), (start, count))| {
                (
                    obj(
                        "StateKey",
                        vec![("m_StateID", u(id)), ("m_LayerIndex", Value::Int(layer))],
                    ),
                    obj(
                        "StateRange",
                        vec![("m_StartIndex", u(start)), ("m_Count", u(count))],
                    ),
                )
            })
            .collect();
        (
            ranges,
            indices.into_iter().map(u).collect(),
            unique.into_iter().map(|id| pptr(0, id)).collect(),
        )
    }
}

/// Parses only the `m_Name` and `m_LoopTime` lines of a one-clip `.anim`: clips can be megabytes
/// of curves, and a controller needs just these two fields. `None` for anything else.
fn clip_summary(data: &[u8]) -> Option<Vec<Document>> {
    let text = std::str::from_utf8(data).ok()?;
    if !text.starts_with("%YAML") || text.matches("\n--- ").count() != 1 {
        return None;
    }
    let header = text.lines().find(|l| l.starts_with("--- !u!74 "))?;
    let mut name = None;
    let mut loop_time = None;
    for line in text.lines() {
        if name.is_none() && line.starts_with("  m_Name: ") {
            name = Some(line);
        } else if line.starts_with("    m_LoopTime: ") {
            loop_time = Some(line);
            break;
        }
    }
    let mut fragment = format!("%YAML 1.1\n{header}\nAnimationClip:\n{}\n", name?);
    if let Some(l) = loop_time {
        fragment.push_str("  m_AnimationClipSettings:\n");
        fragment.push_str(l);
        fragment.push('\n');
    }
    crate::yaml::parse(&fragment).ok()
}
