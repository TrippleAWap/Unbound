//! Plays an avatar's animator controllers the way VRChat runs them: the descriptor's playable
//! layers (Base, Additive, Gesture, Action, FX) in order, sharing one parameter set, each with
//! its layers, state machines, transitions, blend trees, write-defaults, masks and the VRChat
//! state behaviours that drive parameters and layer weights.
//!
//! Not modelled: transition interruptions, IK passes, mirroring, synced layers, root motion,
//! and the special playable layers (Sitting, TPose, IKPose). 2D directional blend trees use the
//! cartesian gradient-band weights. [uncertain] Unity's exact formulas for directional trees
//! and direct-tree defaults are not public; these follow its documented behaviour.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use import::clip::Clip;
use import::controller::{
    AvatarMask, Behaviour, BlendTree, BlendType, ConditionMode, Controller, Destination, Motion,
    ParamType, Transition,
};

use crate::animate::{self, AnimState, Bindings, Prop, Sample};

/// VRChat built-in parameters and the values a local desktop user has.
pub const BUILTIN_PARAMS: &[(&str, ParamType, f32)] = &[
    ("IsLocal", ParamType::Bool, 1.0),
    ("Grounded", ParamType::Bool, 1.0),
    ("Upright", ParamType::Float, 1.0),
    ("TrackingType", ParamType::Int, 3.0),
    ("VRMode", ParamType::Int, 0.0),
    ("IsAnimatorEnabled", ParamType::Bool, 1.0),
    ("ScaleFactor", ParamType::Float, 1.0),
    ("ScaleFactorInverse", ParamType::Float, 1.0),
    ("EyeHeightAsMeters", ParamType::Float, 1.6),
    ("EyeHeightAsPercent", ParamType::Float, 0.5),
];

/// VRC `BlendableLayer` → descriptor `AnimLayerType`.
fn blendable_to_type(b: i32) -> i32 {
    match b {
        0 => 4, // Action
        1 => 5, // FX
        2 => 3, // Gesture
        _ => 2, // Additive
    }
}

/// Which `AvatarMaskBodyPart` a human bone ([`import::humanoid::BONE_NAMES`] index) is in.
pub fn body_part(bone: usize) -> usize {
    match bone {
        0 | 7 | 8 | 9 => 1,
        1 | 3 | 5 | 20 => 3,
        2 | 4 | 6 | 21 => 4,
        10 | 11 | 22..=24 => 2,
        12 | 14 | 16 | 18 => 5,
        13 | 15 | 17 | 19 => 6,
        25..=39 => 7,
        _ => 8,
    }
}

#[derive(Debug, Clone, Copy)]
struct Play {
    state: usize,
    /// Normalized time.
    time: f32,
    /// Normalized time before this step (for exit-time crossings).
    prev: f32,
}

#[derive(Debug, Clone, Copy)]
struct Fade {
    from: f32,
    to: f32,
    duration: f32,
    elapsed: f32,
}

impl Fade {
    fn step(&mut self, dt: f32) -> f32 {
        self.elapsed += dt;
        if self.duration <= 0.0 || self.elapsed >= self.duration {
            return self.to;
        }
        self.from + (self.to - self.from) * self.elapsed / self.duration
    }
}

#[derive(Debug, Clone)]
struct LayerRun {
    weight: f32,
    fade: Option<Fade>,
    cur: Option<Play>,
    /// Destination, elapsed seconds, duration seconds.
    next: Option<(Play, f32, f32)>,
}

struct Playable {
    ty: i32,
    controller: Controller,
    mask: Option<AvatarMask>,
    layer_masks: Vec<Option<AvatarMask>>,
    layers: Vec<LayerRun>,
    weight: f32,
    fade: Option<Fade>,
    /// Every property the controller's clips animate (write-defaults fills these).
    animated: Sample,
}

/// A change made by a state behaviour, applied after the step.
enum Effect {
    Layer(i32, usize, f32, f32),
    Playable(i32, f32, f32),
}

/// The running animator of one avatar.
pub struct Animator {
    playables: Vec<Playable>,
    /// Parameter values (bools and triggers as 0/1).
    pub params: HashMap<String, f32>,
    types: HashMap<String, ParamType>,
    clips: HashMap<String, Arc<Clip>>,
    defaults: Sample,
    output: Sample,
    rng: u64,
    /// States entered, as `playable/layer: state`, for logs.
    pub entered: Vec<String>,
}

/// A controller to run, with the descriptor's layer type and mask.
pub struct PlayableSource {
    /// `AnimLayerType`.
    pub ty: i32,
    /// The controller.
    pub controller: Controller,
    /// The descriptor's mask for this layer.
    pub mask: Option<AvatarMask>,
    /// Each controller layer's mask.
    pub layer_masks: Vec<Option<AvatarMask>>,
}

impl Animator {
    /// Sets up the playables (in VRChat's order: pass them sorted by type) with the clips
    /// they use (by GUID, PPtr curves resolved) and the avatar at rest.
    pub fn new(
        b: &Bindings,
        rest: &AnimState,
        sources: Vec<PlayableSource>,
        clips: HashMap<String, Arc<Clip>>,
        expression_defaults: &[(String, f32)],
    ) -> Animator {
        let mut params = HashMap::new();
        let mut types = HashMap::new();
        let mut playables = Vec::new();
        let mut union = Sample::default();
        for src in sources {
            for p in &src.controller.parameters {
                params.entry(p.name.clone()).or_insert(p.default);
                types.entry(p.name.clone()).or_insert(p.ty);
            }
            let mut animated = Sample::default();
            for g in src.controller.clips() {
                if let Some(c) = clips.get(&g) {
                    animate::sample(b, c, c.range.0, &mut animated);
                }
            }
            for (k, v) in &animated.floats {
                union.floats.insert(k.clone(), *v);
            }
            for (k, v) in &animated.rotations {
                union.rotations.insert(*k, *v);
            }
            for (k, v) in &animated.objects {
                union.objects.insert(*k, v.clone());
            }
            let layers = src
                .controller
                .layers
                .iter()
                .enumerate()
                .map(|(i, l)| LayerRun {
                    weight: if i == 0 { 1.0 } else { l.default_weight },
                    fade: None,
                    cur: None,
                    next: None,
                })
                .collect();
            playables.push(Playable {
                // VRChat starts the Action layer at weight 0.
                weight: if src.ty == 4 { 0.0 } else { 1.0 },
                ty: src.ty,
                controller: src.controller,
                mask: src.mask,
                layer_masks: src.layer_masks,
                layers,
                fade: None,
                animated,
            });
        }
        for &(name, ty, v) in BUILTIN_PARAMS {
            if types.contains_key(name) {
                params.insert(name.to_string(), v);
            } else {
                types.insert(name.to_string(), ty);
                params.insert(name.to_string(), v);
            }
        }
        for (name, v) in expression_defaults {
            if params.contains_key(name) {
                params.insert(name.clone(), *v);
            }
        }
        let defaults = animate::read(rest, &union);
        let mut a = Animator {
            playables,
            params,
            types,
            clips,
            defaults: defaults.clone(),
            output: defaults,
            rng: 0x2545_F491_4F6C_DD1D,
            entered: Vec::new(),
        };
        // Enter every layer's default state.
        let mut effects = Vec::new();
        for pi in 0..a.playables.len() {
            for li in 0..a.playables[pi].layers.len() {
                let Some(m) = a.playables[pi].controller.layers[li].machine else {
                    continue;
                };
                if let Some(s) = a.enter_machine(pi, m) {
                    a.playables[pi].layers[li].cur = Some(Play {
                        state: s,
                        time: 0.0,
                        prev: 0.0,
                    });
                    a.on_enter(pi, li, s, &mut effects);
                }
            }
        }
        a.apply_effects(effects);
        a
    }

    /// Sets a parameter (bools as 0/1). Unknown names are added as floats.
    pub fn set(&mut self, name: &str, v: f32) {
        self.params.insert(name.to_string(), v);
        self.types
            .entry(name.to_string())
            .or_insert(ParamType::Float);
    }

    /// Weight of each playable, by `AnimLayerType`.
    pub fn playable_weights(&self) -> Vec<(i32, f32)> {
        self.playables.iter().map(|p| (p.ty, p.weight)).collect()
    }

    /// Current state name per playable layer: (type, layer name, state name).
    pub fn current_states(&self) -> Vec<(i32, String, String)> {
        let mut out = Vec::new();
        for p in &self.playables {
            for (l, run) in p.controller.layers.iter().zip(&p.layers) {
                if let Some(c) = run.cur {
                    out.push((
                        p.ty,
                        l.name.clone(),
                        p.controller.states[c.state].name.clone(),
                    ));
                }
            }
        }
        out
    }

    /// Advances by `dt` seconds and returns the avatar's animated state.
    pub fn step(&mut self, b: &Bindings, rest: &AnimState, dt: f32) -> AnimState {
        let mut effects = Vec::new();
        for pi in 0..self.playables.len() {
            let p = &mut self.playables[pi];
            if let Some(f) = &mut p.fade {
                let w = f.step(dt);
                let done = f.elapsed >= f.duration;
                p.weight = w;
                if done {
                    p.fade = None;
                }
            }
            for li in 0..self.playables[pi].layers.len() {
                self.step_layer(b, pi, li, dt, &mut effects);
            }
        }
        self.apply_effects(effects);
        // Compose.
        let mut out = self.output.clone();
        for p in &self.playables {
            if p.weight <= 0.0 {
                continue;
            }
            for (li, run) in p.layers.iter().enumerate() {
                let w = run.weight * p.weight;
                let Some(cur) = run.cur else {
                    continue;
                };
                let s = self.layer_sample(b, p, cur, run.next);
                let layer = &p.controller.layers[li];
                let masks = [
                    p.mask.as_ref(),
                    p.layer_masks.get(li).and_then(Option::as_ref),
                ];
                let keep = |k: &Prop| masks.iter().flatten().all(|m| prop_in_mask(b, m, k));
                let keep_rot = |k: Option<usize>| {
                    masks.iter().flatten().all(|m| match k {
                        Some(n) => m.includes_transform(&b.paths[n]),
                        None => m.includes_body(1),
                    })
                };
                // Additive layers add the difference from the motion's first frame.
                // VRChat blends the whole Additive playable additively.
                let additive = layer.additive || p.ty == 2;
                let reference = additive.then(|| {
                    let at0 = |p: Play| Play {
                        time: 0.0,
                        prev: 0.0,
                        ..p
                    };
                    self.layer_sample(b, p, at0(cur), run.next.map(|(n, e, d)| (at0(n), e, d)))
                });
                out.layer(&s, w, reference.as_ref(), &self.defaults, &keep, &keep_rot);
            }
        }
        self.output = out;
        let mut state = rest.clone();
        animate::write(b, &self.output, &mut state);
        state
    }

    fn param(&self, name: &str) -> Option<f32> {
        self.params.get(name).copied()
    }

    /// Length in seconds of a motion at these parameters (weighted for trees).
    fn motion_length(&self, c: &Controller, m: &Motion) -> f32 {
        match m {
            Motion::None => 0.0,
            Motion::Clip(g) => self
                .clips
                .get(g)
                .map_or(0.0, |c| (c.range.1 - c.range.0).max(0.0)),
            Motion::Tree(t) => {
                let tree = &c.trees[*t];
                let w = self.tree_weights(tree);
                let mut len = 0.0;
                let mut total = 0.0;
                for (ch, w) in tree.children.iter().zip(w) {
                    if w > 0.0 {
                        let l = self.motion_length(c, &ch.motion);
                        let ts = if ch.time_scale.abs() > 1e-6 {
                            ch.time_scale.abs()
                        } else {
                            1.0
                        };
                        len += w * l / ts;
                        total += w;
                    }
                }
                if total > 0.0 { len / total } else { 0.0 }
            }
        }
    }

    fn state_length(&self, c: &Controller, s: usize) -> f32 {
        let l = self.motion_length(c, &c.states[s].motion);
        // Empty or single-frame motions: a nominal second, so exit times still advance.
        if l > 1e-4 { l } else { 1.0 }
    }

    fn tree_weights(&self, t: &BlendTree) -> Vec<f32> {
        let n = t.children.len();
        if n == 0 {
            return Vec::new();
        }
        match t.blend_type {
            BlendType::Simple1D => {
                let x = self.param(&t.param).unwrap_or(0.0);
                let mut order: Vec<usize> = (0..n).collect();
                order.sort_by(|&a, &b| t.children[a].threshold.total_cmp(&t.children[b].threshold));
                let th = |i: usize| t.children[order[i]].threshold;
                let mut w = vec![0.0; n];
                if x <= th(0) {
                    w[order[0]] = 1.0;
                } else if x >= th(n - 1) {
                    w[order[n - 1]] = 1.0;
                } else {
                    let i = (0..n - 1)
                        .find(|&i| x >= th(i) && x <= th(i + 1))
                        .unwrap_or(0);
                    let span = th(i + 1) - th(i);
                    let f = if span > 0.0 { (x - th(i)) / span } else { 0.0 };
                    w[order[i]] = 1.0 - f;
                    w[order[i + 1]] += f;
                }
                w
            }
            BlendType::Direct => {
                let mut w: Vec<f32> = t
                    .children
                    .iter()
                    .map(|c| self.param(&c.direct_param).unwrap_or(0.0))
                    .collect();
                if t.normalized {
                    let s: f32 = w.iter().sum();
                    if s > 0.0 {
                        w.iter_mut().for_each(|x| *x /= s);
                    }
                }
                w
            }
            _ => {
                let p = [
                    self.param(&t.param).unwrap_or(0.0),
                    self.param(&t.param_y).unwrap_or(0.0),
                ];
                gradient_band(
                    &t.children.iter().map(|c| c.position).collect::<Vec<_>>(),
                    p,
                )
            }
        }
    }

    /// Samples a motion at a normalized time.
    fn motion_sample(&self, b: &Bindings, c: &Controller, m: &Motion, norm: f32) -> Sample {
        match m {
            Motion::None => Sample::default(),
            Motion::Clip(g) => {
                let Some(clip) = self.clips.get(g) else {
                    return Sample::default();
                };
                let (a, z) = clip.range;
                let len = (z - a).max(0.0);
                let f = if clip.looping {
                    norm.rem_euclid(1.0)
                } else {
                    norm.clamp(0.0, 1.0)
                };
                let mut s = Sample::default();
                animate::sample(b, clip, a + f * len, &mut s);
                s
            }
            Motion::Tree(t) => {
                let tree = &c.trees[*t];
                let w = self.tree_weights(tree);
                let kids: Vec<(Sample, f32)> = tree
                    .children
                    .iter()
                    .zip(&w)
                    .filter(|(_, w)| **w > 1e-6)
                    .map(|(ch, w)| {
                        (
                            self.motion_sample(b, c, &ch.motion, norm * ch.time_scale),
                            *w,
                        )
                    })
                    .collect();
                if tree.blend_type == BlendType::Direct {
                    // Direct trees add each child's difference from the defaults.
                    let mut out = Sample::default();
                    for (s, w) in &kids {
                        for (k, v) in &s.floats {
                            let d = self.defaults.floats.get(k).copied().unwrap_or(0.0);
                            let e = out.floats.entry(k.clone()).or_insert(d);
                            *e += w * (v - d);
                        }
                        for (k, (g, _)) in &s.objects {
                            let e = out.objects.entry(*k).or_insert((None, f32::MIN));
                            if *w > e.1 {
                                *e = (g.clone(), *w);
                            }
                        }
                    }
                    let rots: Vec<(&Sample, f32)> = kids.iter().map(|(s, w)| (s, *w)).collect();
                    let blended = Sample::blend(&rots, &self.defaults);
                    out.rotations = blended.rotations;
                    out
                } else {
                    let refs: Vec<(&Sample, f32)> = kids.iter().map(|(s, w)| (s, *w)).collect();
                    Sample::blend(&refs, &self.defaults)
                }
            }
        }
    }

    /// The state's sample, with write-defaults filling what its motion doesn't animate.
    fn state_sample(&self, b: &Bindings, p: &Playable, play: Play) -> Sample {
        let c = &p.controller;
        let st = &c.states[play.state];
        let mut s = self.motion_sample(b, c, &st.motion, play.time + st.cycle_offset);
        if st.ik_on_feet && s.is_humanoid() {
            s.floats.insert(Prop::FootIk, 1.0);
        }
        if st.write_defaults {
            // Humanoid values are not reset: a layer whose motion has no humanoid curves
            // leaves the human pose to the layers below.
            for (k, v) in &p.animated.floats {
                if matches!(
                    k,
                    Prop::Muscle(..) | Prop::RootT(_) | Prop::Goal(..) | Prop::FootIk
                ) {
                    continue;
                }
                if !s.floats.contains_key(k) {
                    let d = self.defaults.floats.get(k).copied().unwrap_or(*v);
                    s.floats.insert(k.clone(), d);
                }
            }
            for k in p.animated.rotations.keys().filter(|k| k.is_some()) {
                if !s.rotations.contains_key(k)
                    && let Some(d) = self.defaults.rotations.get(k)
                {
                    s.rotations.insert(*k, *d);
                }
            }
            for k in p.animated.objects.keys() {
                if !s.objects.contains_key(k)
                    && let Some(d) = self.defaults.objects.get(k)
                {
                    s.objects.insert(*k, d.clone());
                }
            }
        }
        s
    }

    fn layer_sample(
        &self,
        b: &Bindings,
        p: &Playable,
        cur: Play,
        next: Option<(Play, f32, f32)>,
    ) -> Sample {
        let a = self.state_sample(b, p, cur);
        match next {
            Some((n, elapsed, dur)) => {
                let w = if dur > 0.0 {
                    (elapsed / dur).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let bs = self.state_sample(b, p, n);
                // Properties only one side animates keep that side's value (Unity blends
                // them against the current stream value, approximated by the defaults).
                Sample::blend(&[(&a, 1.0 - w), (&bs, w)], &self.output)
            }
            None => a,
        }
    }

    fn step_layer(&mut self, _b: &Bindings, pi: usize, li: usize, dt: f32, fx: &mut Vec<Effect>) {
        if let Some(f) = &mut self.playables[pi].layers[li].fade {
            let w = f.step(dt);
            let done = f.elapsed >= f.duration;
            self.playables[pi].layers[li].weight = w;
            if done {
                self.playables[pi].layers[li].fade = None;
            }
        }
        let Some(mut cur) = self.playables[pi].layers[li].cur else {
            return;
        };
        let c = &self.playables[pi].controller;
        let advance = |this: &Animator, play: &mut Play| {
            let st = &c.states[play.state];
            play.prev = play.time;
            if let Some(tp) = &st.time_param {
                play.time = this.param(tp).unwrap_or(0.0);
                return;
            }
            let mut speed = st.speed;
            if let Some(sp) = &st.speed_param {
                speed *= this.param(sp).unwrap_or(1.0);
            }
            play.time += dt * speed / this.state_length(c, play.state);
        };
        advance(self, &mut cur);
        let mut next = self.playables[pi].layers[li].next;
        if let Some((n, el, dur)) = &mut next {
            advance(self, n);
            *el += dt;
            if *el >= *dur {
                cur = *n;
                next = None;
            }
        }
        // New transitions start only outside a transition (no interruptions).
        if next.is_none()
            && let Some((ti, from_any)) = self.pick_transition(pi, li, cur)
        {
            let c = &self.playables[pi].controller;
            let t = c.transitions[ti].clone();
            let dur = if t.fixed_duration {
                t.duration
            } else {
                t.duration * self.state_length(c, cur.state)
            };
            let dest = self.resolve(pi, cur.state, t.dest, from_any);
            self.consume_triggers(&t.conditions);
            if let Some(d) = dest {
                let play = Play {
                    state: d,
                    time: t.offset,
                    prev: t.offset,
                };
                if dur <= 0.0 {
                    cur = play;
                } else {
                    next = Some((play, 0.0, dur));
                }
                self.on_enter(pi, li, d, fx);
            }
        }
        let run = &mut self.playables[pi].layers[li];
        run.cur = Some(cur);
        run.next = next;
    }

    fn conditions_hold(&self, t: &Transition) -> bool {
        t.conditions.iter().all(|k| {
            let Some(v) = self.param(&k.param) else {
                return false;
            };
            match k.mode {
                ConditionMode::If => v != 0.0,
                ConditionMode::IfNot => v == 0.0,
                ConditionMode::Greater => v > k.threshold,
                ConditionMode::Less => v < k.threshold,
                ConditionMode::Equals => v == k.threshold,
                ConditionMode::NotEqual => v != k.threshold,
            }
        })
    }

    fn exit_time_reached(t: &Transition, play: Play) -> bool {
        if !t.has_exit_time {
            return true;
        }
        let e = t.exit_time;
        if e < 1.0 {
            // Checked once per loop, when the loop's normalized time passes `e`.
            (play.prev - e).floor() < (play.time - e).floor() || play.prev == e
        } else {
            play.time >= e
        }
    }

    /// The first transition that can fire: AnyState transitions first, then the state's own.
    fn pick_transition(&self, pi: usize, li: usize, cur: Play) -> Option<(usize, bool)> {
        let c = &self.playables[pi].controller;
        let root = c.layers[li].machine?;
        let mut machines = vec![root];
        let mut i = 0;
        while i < machines.len() {
            machines.extend(c.machines[machines[i]].machines.iter().copied());
            i += 1;
        }
        let usable = |list: &[usize]| -> Vec<usize> {
            let solo = list.iter().any(|&t| c.transitions[t].solo);
            list.iter()
                .copied()
                .filter(|&t| !c.transitions[t].mute && (!solo || c.transitions[t].solo))
                .collect()
        };
        for &m in &machines {
            for t in usable(&c.machines[m].any_state) {
                let tr = &c.transitions[t];
                if tr.dest == Destination::State(cur.state) && !tr.can_transition_to_self {
                    continue;
                }
                if (tr.has_exit_time || !tr.conditions.is_empty())
                    && self.conditions_hold(tr)
                    && Self::exit_time_reached(tr, cur)
                {
                    return Some((t, true));
                }
            }
        }
        for t in usable(&c.states[cur.state].transitions) {
            let tr = &c.transitions[t];
            if (tr.has_exit_time || !tr.conditions.is_empty())
                && self.conditions_hold(tr)
                && Self::exit_time_reached(tr, cur)
            {
                return Some((t, false));
            }
        }
        None
    }

    /// Follows a destination to a state.
    fn resolve(&self, pi: usize, from: usize, d: Destination, _any: bool) -> Option<usize> {
        let c = &self.playables[pi].controller;
        match d {
            Destination::State(s) => Some(s),
            Destination::Machine(m) => self.enter_machine(pi, m),
            Destination::None => None,
            Destination::Exit => {
                let m = c.machine_of_state(from)?;
                match c.parent_machine(m) {
                    Some(parent) => {
                        let list = c.machines[parent]
                            .machine_transitions
                            .iter()
                            .find(|(sm, _)| *sm == m)
                            .map(|(_, l)| l.clone())
                            .unwrap_or_default();
                        for t in list {
                            let tr = &c.transitions[t];
                            if self.conditions_hold(tr) {
                                return self.resolve(pi, from, tr.dest, false);
                            }
                        }
                        self.enter_machine(pi, parent)
                    }
                    None => self.enter_machine(pi, m),
                }
            }
        }
    }

    /// The state a machine's entry leads to: the first entry transition whose conditions hold,
    /// else the default state.
    fn enter_machine(&self, pi: usize, m: usize) -> Option<usize> {
        let c = &self.playables[pi].controller;
        let sm = &c.machines[m];
        for &t in &sm.entry {
            let tr = &c.transitions[t];
            if !tr.mute && self.conditions_hold(tr) {
                match tr.dest {
                    Destination::State(s) => return Some(s),
                    Destination::Machine(sub) if sub != m => return self.enter_machine(pi, sub),
                    _ => {}
                }
            }
        }
        if let Some(s) = sm.default_state {
            return Some(s);
        }
        // A machine whose default is in a child machine.
        sm.machines
            .first()
            .and_then(|&sub| self.enter_machine(pi, sub))
    }

    fn consume_triggers(&mut self, conds: &[import::controller::Condition]) {
        for k in conds {
            if self.types.get(&k.param) == Some(&ParamType::Trigger) {
                self.params.insert(k.param.clone(), 0.0);
            }
        }
    }

    fn random(&mut self) -> f32 {
        // xorshift64*
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        let x = self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D);
        (x >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Runs a state's VRChat behaviours (parameter drivers write now; layer weights fade).
    fn on_enter(&mut self, pi: usize, li: usize, s: usize, fx: &mut Vec<Effect>) {
        let p = &self.playables[pi];
        let st = &p.controller.states[s];
        self.entered.push(format!(
            "{}/{}: {}",
            layer_type_name(p.ty),
            p.controller.layers[li].name,
            st.name
        ));
        let behaviours: Vec<Behaviour> = st
            .behaviours
            .iter()
            .map(|&i| p.controller.behaviours[i].clone())
            .collect();
        for bh in behaviours {
            match bh {
                Behaviour::ParameterDriver { params, .. } => {
                    for d in params {
                        let ty = self.types.get(&d.name).copied();
                        let Some(ty) = ty else { continue };
                        let cur = self.param(&d.name).unwrap_or(0.0);
                        let v = match d.kind {
                            0 => d.value,
                            1 => cur + d.value,
                            2 => match ty {
                                ParamType::Bool | ParamType::Trigger => {
                                    f32::from(u8::from(self.random() < d.chance))
                                }
                                ParamType::Int => {
                                    let (a, b) = (d.range.0.round(), d.range.1.round());
                                    (a + (self.random() * (b - a + 1.0)).floor()).min(b)
                                }
                                ParamType::Float => {
                                    d.range.0 + self.random() * (d.range.1 - d.range.0)
                                }
                            },
                            3 => {
                                let src = self.param(&d.source).unwrap_or(0.0);
                                match d.convert {
                                    Some(([s0, s1], [d0, d1])) if s1 != s0 => {
                                        d0 + (src - s0) / (s1 - s0) * (d1 - d0)
                                    }
                                    _ => src,
                                }
                            }
                            _ => continue,
                        };
                        let v = match ty {
                            ParamType::Bool | ParamType::Trigger => f32::from(u8::from(v != 0.0)),
                            ParamType::Int => v.round().clamp(-128.0, 255.0),
                            ParamType::Float => v.clamp(-1.0, 1.0),
                        };
                        self.params.insert(d.name.clone(), v);
                    }
                }
                Behaviour::LayerControl {
                    playable,
                    layer,
                    goal,
                    duration,
                } => fx.push(Effect::Layer(
                    blendable_to_type(playable),
                    layer,
                    goal,
                    duration,
                )),
                Behaviour::PlayableLayerControl {
                    playable,
                    goal,
                    duration,
                } => fx.push(Effect::Playable(
                    blendable_to_type(playable),
                    goal,
                    duration,
                )),
                Behaviour::Other => {}
            }
        }
    }

    fn apply_effects(&mut self, fx: Vec<Effect>) {
        for e in fx {
            match &e {
                Effect::Layer(ty, l, g, d) => self.entered.push(format!(
                    "  layer control {}#{l} -> {g} over {d}s",
                    layer_type_name(*ty)
                )),
                Effect::Playable(ty, g, d) => self.entered.push(format!(
                    "  playable control {} -> {g} over {d}s",
                    layer_type_name(*ty)
                )),
            }
            match e {
                Effect::Layer(ty, layer, goal, duration) => {
                    for p in self.playables.iter_mut().filter(|p| p.ty == ty) {
                        if let Some(l) = p.layers.get_mut(layer) {
                            l.fade = Some(Fade {
                                from: l.weight,
                                to: goal,
                                duration,
                                elapsed: 0.0,
                            });
                            if duration <= 0.0 {
                                l.weight = goal;
                            }
                        }
                    }
                }
                Effect::Playable(ty, goal, duration) => {
                    for p in self.playables.iter_mut().filter(|p| p.ty == ty) {
                        p.fade = Some(Fade {
                            from: p.weight,
                            to: goal,
                            duration,
                            elapsed: 0.0,
                        });
                        if duration <= 0.0 {
                            p.weight = goal;
                        }
                    }
                }
            }
        }
    }
}

/// Name of an `AnimLayerType`.
pub fn layer_type_name(ty: i32) -> &'static str {
    import::controller::LAYER_TYPES
        .iter()
        .find(|(t, _)| *t == ty)
        .map_or("?", |(_, n)| n)
}

fn prop_in_mask(b: &Bindings, m: &AvatarMask, k: &Prop) -> bool {
    let node = match k {
        Prop::Active(n) | Prop::Position(n, _) | Prop::Scale(n, _) => Some(*n),
        Prop::Enabled(r) | Prop::Blend(r, _) | Prop::Material(r, _, _) => {
            b.renderer_nodes.get(*r).copied()
        }
        Prop::Muscle(bone, _) => return m.includes_body(body_part(*bone)),
        Prop::RootT(_) => return m.includes_body(1),
        // Body parts 9 and 10: LeftFootIK, RightFootIK.
        Prop::Goal(side, _) => return m.includes_body(9 + usize::from(*side)),
        Prop::FootIk => return m.includes_body(9) || m.includes_body(10),
    };
    node.is_none_or(|n| m.includes_transform(&b.paths[n]))
}

/// Gradient-band interpolation (freeform cartesian) weights for 2D blend positions.
pub fn gradient_band(points: &[[f32; 2]], p: [f32; 2]) -> Vec<f32> {
    let n = points.len();
    if n == 1 {
        return vec![1.0];
    }
    let mut w: Vec<f32> = (0..n)
        .map(|i| {
            let pi = points[i];
            let mut best = f32::MAX;
            for (j, pj) in points.iter().enumerate() {
                if i == j {
                    continue;
                }
                let d = [pj[0] - pi[0], pj[1] - pi[1]];
                let len2 = d[0] * d[0] + d[1] * d[1];
                if len2 <= 1e-12 {
                    continue;
                }
                let v = [p[0] - pi[0], p[1] - pi[1]];
                let h = 1.0 - (v[0] * d[0] + v[1] * d[1]) / len2;
                best = best.min(h);
            }
            best.max(0.0)
        })
        .collect();
    let s: f32 = w.iter().sum();
    if s > 0.0 {
        w.iter_mut().for_each(|x| *x /= s);
    } else {
        // Outside every band: nearest point.
        let near = (0..n)
            .min_by(|&a, &b| {
                let d = |q: [f32; 2]| (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2);
                d(points[a]).total_cmp(&d(points[b]))
            })
            .unwrap_or(0);
        w[near] = 1.0;
    }
    w
}

/// All clip GUIDs the playables reference (to load before [`Animator::new`]).
pub fn clip_guids(sources: &[PlayableSource]) -> HashSet<String> {
    sources.iter().flat_map(|s| s.controller.clips()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradient_band_hits_points() {
        let pts = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]];
        let w = gradient_band(&pts, [1.0, 0.0]);
        assert!((w[1] - 1.0).abs() < 1e-5, "{w:?}");
        let w = gradient_band(&pts, [0.5, 0.0]);
        assert!(
            (w[0] - 0.5).abs() < 1e-5 && (w[1] - 0.5).abs() < 1e-5,
            "{w:?}"
        );
        assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn body_parts() {
        assert_eq!(body_part(0), 1);
        assert_eq!(body_part(18), 5);
        assert_eq!(body_part(40), 8);
        assert_eq!(body_part(24), 2);
    }
}
