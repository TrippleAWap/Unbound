//! Making a toggle: On and Off clips, a two-state FX layer, a parameter and a menu control.

use import::controller::{AvatarMask, Controller, ExpressionParameter, ParamType};
use import::menu::{ControlType, MAX_CONTROLS, MenuControl};
use import::yaml::Node;
use import::yaml_edit::{YamlFile, asset_ref, flag, float, local_ref, map_of, text};

use crate::assets::{self, template};
use crate::{Session, Toggle};

/// `AnimLayerType` of the FX playable layer.
const FX: i32 = 5;
pub(crate) const CONTROLLER: i64 = 9_100_000;
pub(crate) const CLIP: i64 = 7_400_000;

pub(crate) const CLIP_BODY: &str = "m_ObjectHideFlags: 0
m_CorrespondingSourceObject: {fileID: 0}
m_PrefabInstance: {fileID: 0}
m_PrefabAsset: {fileID: 0}
m_Name:
serializedVersion: 7
m_Legacy: 0
m_Compressed: 0
m_UseHighQualityCurve: 1
m_RotationCurves: []
m_CompressedRotationCurves: []
m_EulerCurves: []
m_PositionCurves: []
m_ScaleCurves: []
m_FloatCurves: []
m_PPtrCurves: []
m_SampleRate: 60
m_WrapMode: 0
m_Bounds:
  m_Center: {x: 0, y: 0, z: 0}
  m_Extent: {x: 0, y: 0, z: 0}
m_ClipBindingConstant:
  genericBindings: []
  pptrCurveMapping: []
m_AnimationClipSettings:
  serializedVersion: 2
  m_AdditiveReferencePoseClip: {fileID: 0}
  m_AdditiveReferencePoseTime: 0
  m_StartTime: 0
  m_StopTime: 0.016666668
  m_OrientationOffsetY: 0
  m_Level: 0
  m_CycleOffset: 0
  m_HasAdditiveReferencePose: 0
  m_LoopTime: 0
  m_LoopBlend: 0
  m_LoopBlendOrientation: 0
  m_LoopBlendPositionY: 0
  m_LoopBlendPositionXZ: 0
  m_KeepOriginalOrientation: 0
  m_KeepOriginalPositionY: 1
  m_KeepOriginalPositionXZ: 0
  m_HeightFromFeet: 0
  m_Mirror: 0
m_EditorCurves: []
m_EulerEditorCurves: []
m_HasGenericRootTransform: 0
m_HasMotionFloatCurves: 0
m_Events: []
";

pub(crate) const CONTROLLER_BODY: &str = "m_ObjectHideFlags: 0
m_CorrespondingSourceObject: {fileID: 0}
m_PrefabInstance: {fileID: 0}
m_PrefabAsset: {fileID: 0}
m_Name:
serializedVersion: 5
m_AnimatorParameters: []
m_AnimatorLayers: []
";

pub(crate) const STATE_BODY: &str = "serializedVersion: 6
m_ObjectHideFlags: 1
m_CorrespondingSourceObject: {fileID: 0}
m_PrefabInstance: {fileID: 0}
m_PrefabAsset: {fileID: 0}
m_Name:
m_Speed: 1
m_CycleOffset: 0
m_Transitions: []
m_StateMachineBehaviours: []
m_Position: {x: 50, y: 50, z: 0}
m_IKOnFeet: 0
m_WriteDefaultValues: 1
m_Mirror: 0
m_SpeedParameterActive: 0
m_MirrorParameterActive: 0
m_CycleOffsetParameterActive: 0
m_TimeParameterActive: 0
m_Motion: {fileID: 0}
m_Tag:
m_SpeedParameter:
m_MirrorParameter:
m_CycleOffsetParameter:
m_TimeParameter:
";

pub(crate) const TRANSITION_BODY: &str = "m_ObjectHideFlags: 1
m_CorrespondingSourceObject: {fileID: 0}
m_PrefabInstance: {fileID: 0}
m_PrefabAsset: {fileID: 0}
m_Name:
m_Conditions: []
m_DstStateMachine: {fileID: 0}
m_DstState: {fileID: 0}
m_Solo: 0
m_Mute: 0
m_IsExit: 0
serializedVersion: 3
m_TransitionDuration: 0
m_TransitionOffset: 0
m_ExitTime: 0
m_HasExitTime: 0
m_HasFixedDuration: 1
m_InterruptionSource: 0
m_OrderedInterruption: 1
m_CanTransitionToSelf: 0
";

pub(crate) const MACHINE_BODY: &str = "serializedVersion: 6
m_ObjectHideFlags: 1
m_CorrespondingSourceObject: {fileID: 0}
m_PrefabInstance: {fileID: 0}
m_PrefabAsset: {fileID: 0}
m_Name:
m_ChildStates: []
m_ChildStateMachines: []
m_AnyStateTransitions: []
m_EntryTransitions: []
m_StateMachineTransitions: {}
m_StateMachineBehaviours: []
m_AnyStatePosition: {x: 50, y: 20, z: 0}
m_EntryPosition: {x: 50, y: 120, z: 0}
m_ExitPosition: {x: 800, y: 120, z: 0}
m_ParentStateMachinePosition: {x: 800, y: 20, z: 0}
m_DefaultState: {fileID: 0}
";

/// One animated value of a clip.
pub(crate) struct Curve {
    /// Path below the avatar's root.
    pub path: String,
    pub class_id: i32,
    pub attribute: String,
    pub value: f32,
    /// Its value on the clip's last frame, the second.
    pub end: f32,
}

impl Curve {
    /// Runs over one frame, as Unity records a toggle.
    pub fn node(&self) -> Node {
        // Active states are stepped: they have no value between on and off.
        let step = self.class_id == 1;
        let slope = float(if step {
            f32::INFINITY
        } else {
            (self.end - self.value) * 60.0
        });
        let key = |time: f32, value: f32| {
            map_of([
                ("serializedVersion", text(3)),
                ("time", float(time)),
                ("value", float(value)),
                ("inSlope", slope.clone()),
                ("outSlope", slope.clone()),
                ("tangentMode", text(if step { 103 } else { 136 })),
                ("weightedMode", text(0)),
                ("inWeight", float(1.0 / 3.0)),
                ("outWeight", float(1.0 / 3.0)),
            ])
        };
        let curve = map_of([
            ("serializedVersion", text(2)),
            (
                "m_Curve",
                Node::Seq(vec![key(0.0, self.value), key(1.0 / 60.0, self.end)]),
            ),
            ("m_PreInfinity", text(2)),
            ("m_PostInfinity", text(2)),
            ("m_RotationOrder", text(4)),
        ]);
        map_of([
            ("serializedVersion", text(2)),
            ("curve", curve),
            ("attribute", text(&self.attribute)),
            ("path", text(&self.path)),
            ("classID", text(self.class_id)),
            ("script", local_ref(0)),
            ("flags", text(if step { 16 } else { 0 })),
        ])
    }
}

fn clip(name: &str, curves: &[Curve]) -> Result<Vec<u8>, String> {
    let mut b = template(CLIP_BODY);
    let curves = Node::Seq(curves.iter().map(Curve::node).collect());
    b.set("m_Name", text(name));
    b.set("m_FloatCurves", curves.clone());
    b.set("m_EditorCurves", curves);
    let mut y = YamlFile::new();
    y.push(74, CLIP, "AnimationClip", &b)?;
    Ok(y.to_bytes())
}

/// A state playing a clip that leaves through one transition.
fn state(name: &str, clip: &str, transition: i64, write_defaults: bool) -> Node {
    let mut b = template(STATE_BODY);
    b.set("m_Name", text(name));
    b.set("m_Transitions", Node::Seq(vec![local_ref(transition)]));
    b.set("m_WriteDefaultValues", flag(write_defaults));
    b.set("m_Motion", asset_ref(CLIP, clip, 2));
    b
}

/// An instant transition to `to` while `parameter` is on (or off).
fn transition(to: i64, parameter: &str, ty: ParamType, on: bool) -> Node {
    // AnimatorConditionMode: 1 If, 2 IfNot, 3 Greater, 4 Less.
    let (mode, threshold) = match (ty, on) {
        (ParamType::Float, true) => (3, 0.5),
        (ParamType::Float, false) => (4, 0.5),
        (ParamType::Int, true) => (3, 0.0),
        (ParamType::Int, false) => (4, 1.0),
        (_, true) => (1, 0.0),
        (_, false) => (2, 0.0),
    };
    let condition = map_of([
        ("m_ConditionMode", text(mode)),
        ("m_ConditionEvent", text(parameter)),
        ("m_EventTreshold", float(threshold)),
    ]);
    let mut b = template(TRANSITION_BODY);
    b.set("m_Conditions", Node::Seq(vec![condition]));
    b.set("m_DstState", local_ref(to));
    b
}

fn child_state(id: i64, y: f32) -> Node {
    map_of([
        ("serializedVersion", text(1)),
        ("m_State", local_ref(id)),
        ("m_Position", import::yaml_edit::vector(&[300.0, y, 0.0])),
    ])
}

/// A layer of the controller `main` that plays `machine`.
pub(crate) fn layer(name: &str, machine: i64, main: i64) -> Node {
    map_of([
        ("serializedVersion", text(5)),
        ("m_Name", text(name)),
        ("m_StateMachine", local_ref(machine)),
        ("m_Mask", local_ref(0)),
        ("m_Motions", Node::Seq(Vec::new())),
        ("m_Behaviours", Node::Seq(Vec::new())),
        ("m_BlendingMode", text(0)),
        ("m_SyncedLayerIndex", text(-1)),
        ("m_DefaultWeight", text(1)),
        ("m_IKPass", text(0)),
        ("m_SyncedLayerAffectsTiming", text(0)),
        ("m_Controller", local_ref(main)),
    ])
}

/// Adds the toggle's layer to a controller's file.
fn add_layer(
    y: &mut YamlFile,
    layer: &str,
    (off, on): (&str, &str),
    (parameter, ty): (&str, Option<ParamType>),
    default: bool,
    write_defaults: bool,
) -> Result<(), String> {
    let (_, main) = y
        .ids()
        .find(|(c, _)| *c == 91)
        .ok_or("no AnimatorController")?;
    let mut ids: Vec<i64> = Vec::new();
    for part in ["machine", "off", "on", "to off", "to on"] {
        let id = assets::file_id(&[layer, part], |id| y.contains(id) || ids.contains(&id));
        ids.push(id);
    }
    let [machine, s_off, s_on, t_off, t_on] = ids[..] else {
        unreachable!("five parts")
    };
    let kind = ty.unwrap_or(ParamType::Bool);
    let go = |to, on| transition(to, parameter, kind, on);
    let state = |name, clip, leave| state(name, clip, leave, write_defaults);
    y.push(1102, s_off, "AnimatorState", &state("Off", off, t_on))?;
    y.push(1102, s_on, "AnimatorState", &state("On", on, t_off))?;
    y.push(1101, t_on, "AnimatorStateTransition", &go(s_on, true))?;
    y.push(1101, t_off, "AnimatorStateTransition", &go(s_off, false))?;
    let mut m = template(MACHINE_BODY);
    m.set("m_Name", text(layer));
    let states = vec![child_state(s_off, 110.0), child_state(s_on, 200.0)];
    m.set("m_ChildStates", Node::Seq(states));
    m.set(
        "m_DefaultState",
        local_ref(if default { s_on } else { s_off }),
    );
    y.push(1107, machine, "AnimatorStateMachine", &m)?;
    y.edit(main, |b| {
        if ty.is_none() {
            b.entry("m_AnimatorParameters").items_mut().push(map_of([
                ("m_Name", text(parameter)),
                ("m_Type", text(4)),
                ("m_DefaultFloat", text(0)),
                ("m_DefaultInt", text(0)),
                ("m_DefaultBool", flag(default)),
                ("m_Controller", local_ref(0)),
            ]));
        }
        b.entry("m_AnimatorLayers")
            .items_mut()
            .push(self::layer(layer, machine, main));
        Ok(())
    })
}

impl Session {
    /// The FX controller, made and set on the descriptor if the avatar uses VRChat's default.
    fn fx_controller(&mut self, notes: &mut Vec<String>) -> Result<String, String> {
        let d = self
            .descriptor
            .as_ref()
            .ok_or("the avatar has no VRC Avatar Descriptor")?;
        let fx = d.layers.iter().find(|l| l.ty == FX);
        if let Some(g) = fx.and_then(|l| l.controller.clone()) {
            return Ok(g);
        }
        let (path, guid) = self.new_asset("FX", "controller");
        let name = path.rsplit('/').next().unwrap_or("FX");
        let mut b = template(CONTROLLER_BODY);
        b.set("m_Name", text(name.trim_end_matches(".controller")));
        let mut y = YamlFile::new();
        y.push(91, CONTROLLER, "AnimatorController", &b)?;
        self.put(
            &guid,
            assets::native(&path, &guid, CONTROLLER, y.to_bytes()),
        );
        self.edit_descriptor(|b| {
            b.set("customizeAnimationLayers", text(1));
            let layer = b
                .entry("baseAnimationLayers")
                .items_mut()
                .iter_mut()
                .find(|l| l.get("type").and_then(Node::as_i64) == Some(i64::from(FX)))
                .ok_or("the avatar descriptor lists no FX layer")?;
            layer.set("isDefault", text(0));
            layer.set("animatorController", asset_ref(CONTROLLER, &guid, 2));
            Ok(())
        })?;
        notes.push("The avatar used VRChat's default FX layer; it now has its own".into());
        Ok(guid)
    }

    /// The objects a toggle switches (whether each shows while it is on) and the values of its
    /// Off and On clips.
    #[allow(clippy::type_complexity)]
    fn toggle_curves(
        &self,
        t: &Toggle,
    ) -> Result<(Vec<(usize, bool)>, Vec<Curve>, Vec<Curve>), String> {
        let av = &self.avatar;
        let (mut objects, mut off, mut on) = (Vec::new(), Vec::new(), Vec::new());
        let shown = t.objects.iter().map(|o| (o, true));
        for (o, shows) in shown.chain(t.hide.iter().map(|o| (o, false))) {
            let n = self.find_object(o)?;
            if n == 0 {
                return Err("the avatar's root can't be toggled".into());
            }
            if objects.iter().any(|(m, _)| *m == n) {
                return Err(format!("{o} is listed twice"));
            }
            let path = av.path(n);
            if (0..av.nodes.len()).any(|m| m != n && av.path(m) == path) {
                return Err(format!(
                    "another object shares the path {path}, so an animation can't tell them apart"
                ));
            }
            objects.push((n, shows));
            for (list, active) in [(&mut on, shows), (&mut off, !shows)] {
                list.push(Curve {
                    path: path.clone(),
                    class_id: 1,
                    attribute: "m_IsActive".into(),
                    value: f32::from(u8::from(active)),
                    end: f32::from(u8::from(active)),
                });
            }
        }
        for s in &t.shapes {
            let r = self.find_renderer(&s.object)?;
            if !self.blend_shapes(r).contains(&s.shape) {
                return Err(format!("{} has no blend shape {:?}", s.object, s.shape));
            }
            if !s.on.is_finite() || !s.off.is_finite() {
                return Err(format!("{}: weights must be finite", s.shape));
            }
            for (list, value) in [(&mut on, s.on), (&mut off, s.off)] {
                list.push(Curve {
                    path: av.path(av.renderers[r].node),
                    class_id: 137,
                    attribute: format!("blendShape.{}", s.shape),
                    value,
                    end: value,
                });
            }
        }
        Ok((objects, off, on))
    }

    /// Makes sure the toggle's parameter exists; returns its name and whether it starts on.
    fn toggle_parameter(
        &mut self,
        t: &Toggle,
        notes: &mut Vec<String>,
    ) -> Result<(String, bool), String> {
        let given = t.parameter.as_deref().map(str::trim);
        let name = match given.filter(|p| !p.is_empty()) {
            Some(p) => p.to_string(),
            None => {
                let taken = |p: &str| self.parameters.iter().any(|x| x.name == p);
                let mut name = t.name.clone();
                let mut n = 2;
                while taken(&name) {
                    name = format!("{} {n}", t.name);
                    n += 1;
                }
                name
            }
        };
        if let Some(p) = self.parameters.iter().find(|p| p.name == name) {
            let on = p.default != 0.0;
            if on != t.default_on {
                notes.push(format!(
                    "{name} exists already and starts {}; the toggle follows it",
                    if on { "on" } else { "off" }
                ));
            }
            return Ok((name, on));
        }
        let mut list = self.parameters.clone();
        list.push(ExpressionParameter {
            name: name.clone(),
            value_type: 2,
            default: f32::from(u8::from(t.default_on)),
            synced: t.synced,
            saved: t.saved,
        });
        self.set_parameters(&list)?;
        Ok((name, t.default_on))
    }

    pub(crate) fn add_toggle(
        &mut self,
        t: &Toggle,
        notes: &mut Vec<String>,
    ) -> Result<Toggle, String> {
        let mut t = t.clone();
        t.name = t.name.trim().to_string();
        if t.name.is_empty() {
            return Err("the toggle needs a name".into());
        }
        if t.objects.is_empty() && t.hide.is_empty() && t.shapes.is_empty() {
            return Err("the toggle changes nothing: pick objects or blend shapes".into());
        }
        let (objects, off, on) = self.toggle_curves(&t)?;
        let mut menus = self.menu.clone();
        let at = match &t.menu {
            Some(g) => menus
                .menus
                .iter()
                .position(|m| m.guid.as_ref() == Some(g))
                .ok_or_else(|| format!("no menu {g}"))?,
            None => menus.root,
        };
        if menus.menus[at].controls.len() >= MAX_CONTROLS {
            return Err(format!(
                "menu {} is full ({MAX_CONTROLS} controls); pick another menu or make a sub-menu",
                menus.menus[at].name
            ));
        }
        let (parameter, default) = self.toggle_parameter(&t, notes)?;
        t.parameter = Some(parameter.clone());

        let mut clips = Vec::new();
        for (suffix, curves) in [("Off", &off), ("On", &on)] {
            let (path, guid) = self.new_asset(&format!("{} {suffix}", t.name), "anim");
            let name = path.rsplit('/').next().unwrap_or(suffix);
            let data = clip(name.trim_end_matches(".anim"), curves)?;
            self.put(&guid, assets::native(&path, &guid, CLIP, data));
            clips.push(guid);
        }

        let fx = self.fx_controller(notes)?;
        let controller = Controller::load(&self.project, &fx)?;
        let declared = controller.parameters.iter().find(|p| p.name == parameter);
        let ty = declared.map(|p| p.ty);
        // VRChat wants Write Defaults the same everywhere: follow the controller.
        let states = &controller.states;
        let write_defaults = states.iter().filter(|s| s.write_defaults).count() * 2 >= states.len();
        let mut layer = t.name.clone();
        let mut n = 2;
        while controller.layers.iter().any(|l| l.name == layer) {
            layer = format!("{} {n}", t.name);
            n += 1;
        }
        self.edit_asset(&fx, |y| {
            add_layer(
                y,
                &layer,
                (&clips[0], &clips[1]),
                (&parameter, ty),
                default,
                write_defaults,
            )
        })?;
        self.mark_animation();
        self.check_mask(&on, notes);

        let mut c = MenuControl::new(ControlType::Toggle, &t.name);
        c.parameter = parameter;
        menus.menus[at].controls.push(c);
        self.set_menus(menus)?;

        // The avatar as it starts, for people who have its animations off.
        for (n, shows) in objects {
            let active = shows == default;
            if self.avatar.nodes[n].active != active {
                self.set_active(n, active)?;
            }
            let av = &self.avatar;
            if let Some(p) = av.nodes[n].parent
                && !av.active_in_hierarchy(p)
            {
                notes.push(format!(
                    "{} is inside an object that is off, so the toggle won't show it",
                    av.nodes[n].name
                ));
            }
        }
        Ok(t)
    }

    /// Notes objects the FX layer's mask keeps animations away from.
    fn check_mask(&self, curves: &[Curve], notes: &mut Vec<String>) {
        let layers = self.descriptor.iter().flat_map(|d| &d.layers);
        let mask = layers
            .filter(|l| l.ty == FX)
            .find_map(|l| l.mask.as_ref())
            .and_then(|g| AvatarMask::load(&self.project, g).ok());
        let Some(mask) = mask else { return };
        for c in curves.iter().filter(|c| !mask.includes_transform(&c.path)) {
            notes.push(format!(
                "the FX layer's avatar mask leaves out {}, so it may not toggle",
                c.path
            ));
        }
    }
}
