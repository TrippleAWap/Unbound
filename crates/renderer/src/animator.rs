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
    /// Whether any of its states has a motion.
    has_motions: bool,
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

fn has_motions(c: &Controller, machine: usize) -> bool {
    let m = &c.machines[machine];
    let moves = |s: &usize| c.states[*s].motion != Motion::None;
    m.states.iter().any(moves) || m.machines.iter().any(|&m| has_motions(c, m))
}

impl Playable {
    /// Whether properties no layer writes go back to their defaults. As measured in Unity
    /// 6000.0.67f1, one layer in a state without Write Defaults turns it off for the whole
    /// controller; layers without motions don't count.
    fn writes_defaults(&self) -> bool {
        let states = &self.controller.states;
        let mut running = self.layers.iter().filter(|l| l.has_motions);
        running.all(|l| {
            let mut plays = l.cur.into_iter().chain(l.next.map(|(n, ..)| n));
            plays.all(|p| states[p.state].write_defaults)
        })
    }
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
                    has_motions: l.machine.is_some_and(|m| has_motions(&src.controller, m)),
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
        let mut defaults = animate::read(rest, &union);
        for k in union.floats.keys() {
            if let Prop::Parameter(name) = k
                && let Some(v) = params.get(name)
            {
                defaults.floats.insert(k.clone(), *v);
            }
        }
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
        for p in self.playables.iter().filter(|p| p.weight > 0.0) {
            if p.writes_defaults() {
                self.reset_animated(p, &mut out);
            }
        }
        for p in &self.playables {
            if p.weight <= 0.0 {
                continue;
            }
            for (li, run) in p.layers.iter().enumerate() {
                let w = run.weight * p.weight;
                let Some(cur) = run.cur else {
                    continue;
                };
                let s = self.layer_sample(b, p, cur, run.next, &out);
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
                    let next = run.next.map(|(n, e, d)| (at0(n), e, d));
                    self.layer_sample(b, p, at0(cur), next, &out)
                });
                out.layer(&s, w, reference.as_ref(), &self.defaults, &keep, &keep_rot);
            }
        }
        self.output = out;
        self.take_animated_parameters();
        let mut state = rest.clone();
        animate::write(b, &self.output, &mut state);
        state
    }

    /// Parameters that clips animate take their values, for the next step's transitions.
    fn take_animated_parameters(&mut self) {
        for (k, v) in &self.output.floats {
            if let Prop::Parameter(name) = k
                && self.types.get(name) == Some(&ParamType::Float)
                && let Some(p) = self.params.get_mut(name)
            {
                *p = *v;
            }
        }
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

    /// Puts what a controller animates back to its defaults, for its layers to write over.
    fn reset_animated(&self, p: &Playable, out: &mut Sample) {
        for (k, v) in &p.animated.floats {
            // Humanoid values are not reset: a layer whose motion has no humanoid curves
            // leaves the human pose to the layers below.
            if matches!(
                k,
                Prop::Muscle(..) | Prop::RootT(_) | Prop::Goal(..) | Prop::FootIk
            ) {
                continue;
            }
            let d = self.defaults.floats.get(k).copied().unwrap_or(*v);
            out.floats.insert(k.clone(), d);
        }
        for k in p.animated.rotations.keys().filter(|k| k.is_some()) {
            if let Some(d) = self.defaults.rotations.get(k) {
                out.rotations.insert(*k, *d);
            }
        }
        for k in p.animated.objects.keys() {
            if let Some(d) = self.defaults.objects.get(k) {
                out.objects.insert(*k, d.clone());
            }
        }
    }

    /// The state's sample.
    fn state_sample(&self, b: &Bindings, p: &Playable, play: Play) -> Sample {
        let c = &p.controller;
        let st = &c.states[play.state];
        let mut s = self.motion_sample(b, c, &st.motion, play.time + st.cycle_offset);
        if st.ik_on_feet && s.is_humanoid() {
            s.floats.insert(Prop::FootIk, 1.0);
        }
        s
    }

    fn layer_sample(
        &self,
        b: &Bindings,
        p: &Playable,
        cur: Play,
        next: Option<(Play, f32, f32)>,
        under: &Sample,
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
                // Properties only one side animates blend with what is under the layer.
                Sample::blend(&[(&a, 1.0 - w), (&bs, w)], under)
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
        Prop::Parameter(_) => return true,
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

    /// A state's clip (what it moves and to where) and whether it writes defaults.
    type TestState = (Option<(&'static str, f32)>, bool);

    fn test_clip(name: &str, value: f32) -> Clip {
        let (class_id, attribute) = match name {
            "Speed" => (95, "Speed"),
            _ => (4, "m_LocalScale.x"),
        };
        let binding = import::clip::Binding {
            path: if class_id == 4 { name } else { "" }.into(),
            attribute: attribute.into(),
            class_id,
        };
        let key = import::clip::Key {
            time: 0.0,
            value: [value],
            in_slope: [0.0],
            out_slope: [0.0],
            weighted: 0,
            in_weight: [0.0],
            out_weight: [0.0],
        };
        let curve = import::clip::Curve {
            keys: vec![key],
            ..Default::default()
        };
        Clip {
            floats: vec![(binding, curve)],
            ..Clip::default()
        }
    }

    /// Runs layers whose states follow each other once `go` is set; returns the scales of X
    /// and Y (2 at rest) and the parameter Speed (0.25 at rest) before and after.
    fn run(layers: &[&[TestState]]) -> [[f32; 3]; 2] {
        let mut c = Controller {
            name: String::new(),
            parameters: ["go", "Speed"]
                .map(|name| import::controller::Parameter {
                    name: name.into(),
                    ty: ParamType::Float,
                    default: 0.25,
                })
                .to_vec(),
            layers: Vec::new(),
            machines: Vec::new(),
            states: Vec::new(),
            transitions: Vec::new(),
            trees: Vec::new(),
            behaviours: Vec::new(),
        };
        let mut clips = HashMap::new();
        for states in layers {
            let first = c.states.len();
            for (i, (clip, write_defaults)) in states.iter().enumerate() {
                let motion = clip.map_or(Motion::None, |(name, value)| {
                    let guid = format!("{name} {value}");
                    clips.insert(guid.clone(), Arc::new(test_clip(name, value)));
                    Motion::Clip(guid)
                });
                let mut transitions = Vec::new();
                if i + 1 < states.len() {
                    transitions.push(c.transitions.len());
                    c.transitions.push(Transition {
                        conditions: vec![import::controller::Condition {
                            mode: ConditionMode::Greater,
                            param: "go".into(),
                            threshold: 0.5,
                        }],
                        dest: Destination::State(c.states.len() + 1),
                        solo: false,
                        mute: false,
                        duration: 0.0,
                        offset: 0.0,
                        exit_time: 0.0,
                        has_exit_time: false,
                        fixed_duration: true,
                        interruption_source: 0,
                        ordered_interruption: true,
                        can_transition_to_self: false,
                    });
                }
                c.states.push(import::controller::State {
                    name: i.to_string(),
                    speed: 1.0,
                    speed_param: None,
                    cycle_offset: 0.0,
                    time_param: None,
                    write_defaults: *write_defaults,
                    ik_on_feet: false,
                    motion,
                    transitions,
                    behaviours: Vec::new(),
                });
            }
            c.layers.push(import::controller::Layer {
                name: String::new(),
                machine: Some(c.machines.len()),
                mask: None,
                additive: false,
                default_weight: 1.0,
                synced: -1,
            });
            c.machines.push(import::controller::StateMachine {
                states: (first..c.states.len()).collect(),
                default_state: (!states.is_empty()).then_some(first),
                ..Default::default()
            });
        }
        let node = |name: &str, parent| import::avatar::Node {
            name: name.into(),
            parent,
            children: Vec::new(),
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [2.0, 1.0, 1.0],
            active: true,
            transform_id: 0,
            game_object_id: 0,
        };
        let av = import::avatar::Avatar {
            nodes: vec![node("Root", None), node("X", Some(0)), node("Y", Some(0))],
            ..Default::default()
        };
        let source = PlayableSource {
            ty: 5,
            layer_masks: vec![None; c.layers.len()],
            controller: c,
            mask: None,
        };
        let b = Bindings::new(&av);
        let rest = AnimState::rest(&av);
        let mut a = Animator::new(&b, &rest, vec![source], clips, &[]);
        [0.0, 1.0].map(|go| {
            a.set("go", go);
            a.step(&b, &rest, 0.1);
            // An animated parameter can't be set.
            a.set("Speed", 9.0);
            a.step(&b, &rest, 0.1);
            let s = a.step(&b, &rest, 0.1);
            [s.pose.scale[1][0], s.pose.scale[2][0], a.params["Speed"]]
        })
    }

    /// Expected values printed by Unity 6000.0.67f1 for the same controllers.
    #[test]
    fn write_defaults_like_unity() {
        const EMPTY: Option<(&str, f32)> = Some(("Nothing", 0.0));
        let x = |v| Some(("X", v));
        let y = Some(("Y", 6.0));
        let scales = |layers: &[&[TestState]]| run(layers).map(|[x, y, _]| [x, y]);
        // Layers leave alone what those under them write.
        assert_eq!(scales(&[&[(x(5.0), true)], &[(y, true)]])[1], [5.0, 6.0]);
        let over = scales(&[&[(x(5.0), true)], &[(x(7.0), true), (EMPTY, true)]]);
        assert_eq!(over, [[7.0, 2.0], [5.0, 2.0]]);
        let base = scales(&[&[], &[(x(7.0), true), (EMPTY, true)]]);
        assert_eq!(base, [[7.0, 2.0], [2.0, 2.0]]);
        // One state without Write Defaults keeps every value in the controller.
        let mixed = scales(&[&[(y, false)], &[(x(7.0), true), (EMPTY, true)]]);
        assert_eq!(mixed[1], [7.0, 6.0]);
        let mixed = scales(&[&[(y, true)], &[(x(7.0), false), (EMPTY, false)]]);
        assert_eq!(mixed[1], [7.0, 6.0]);
        // Unless its layer has no motions at all.
        let still = scales(&[&[(None, false)], &[(x(7.0), true), (EMPTY, true)]]);
        assert_eq!(still[1], [2.0, 2.0]);
        let nothing = scales(&[&[(x(7.0), false), (None, false)]]);
        assert_eq!(nothing[1], [7.0, 2.0]);
    }

    /// As above, for a parameter that clips animate.
    #[test]
    fn animated_parameters_like_unity() {
        const EMPTY: Option<(&str, f32)> = Some(("Nothing", 0.0));
        let p = Some(("Speed", 3.0));
        let speeds = |layers: &[&[TestState]]| run(layers).map(|[_, _, p]| p);
        assert_eq!(speeds(&[&[(p, true), (EMPTY, true)]]), [3.0, 0.25]);
        assert_eq!(speeds(&[&[(p, false), (EMPTY, false)]]), [3.0, 3.0]);
        assert_eq!(speeds(&[&[(EMPTY, true), (p, true)]]), [0.25, 3.0]);
        assert_eq!(speeds(&[&[(EMPTY, false), (p, false)]]), [0.25, 3.0]);
    }
}
