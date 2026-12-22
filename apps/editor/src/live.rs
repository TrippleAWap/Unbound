//! Keeps the 3D preview in step with the edits: small ones go straight into the scene, others
//! build it again in the background, and the avatar's animators run on the parameter values
//! being tried.

use std::collections::BTreeSet;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use import::avatar::Avatar;
use import::project::Project;
use renderer::animate::AnimState;
use renderer::backend::Device;
use renderer::preview::{Clips, Player};
use renderer::scene::Scene;

use crate::project::{Loaded, lower_priority};

/// Time between animated frames.
const FRAME: Duration = Duration::from_millis(33);

/// The objects a scene or an [`AnimState`] was made for: node count, and each renderer's
/// component and mesh.
type Shape = (usize, Vec<(i64, Option<String>)>);

fn shape(av: &Avatar) -> Shape {
    let renderers = av.renderers.iter();
    let mesh = |r: &import::avatar::Renderer| r.mesh.as_ref().map(|(g, _)| g.clone());
    (
        av.nodes.len(),
        renderers.map(|r| (r.component_id, mesh(r))).collect(),
    )
}

/// A new scene on its way, and the objects and materials it is for.
type Building = (
    Receiver<Result<Box<Scene>, String>>,
    Shape,
    BTreeSet<String>,
);

pub struct Live {
    /// What the scene shows.
    pub state: AnimState,
    /// What the scene was built for.
    shape: Shape,
    materials: BTreeSet<String>,
    building: Option<Building>,
    player: Option<Player>,
    clips: Clips,
    loading: Option<Receiver<(Player, Clips)>>,
    /// Work the next frames owe.
    rebuild: bool,
    reload: bool,
    pose: bool,
    playing: bool,
    last_step: Option<Instant>,
}

/// What [`Loaded::follow`] did.
#[derive(Default)]
pub struct Followed {
    /// The picture is out of date.
    pub redraw: bool,
    /// The scene was replaced by a new one.
    pub rebuilt: bool,
    pub warnings: Vec<String>,
    pub error: Option<String>,
}

impl Live {
    pub fn new(av: &Avatar) -> Self {
        Live {
            state: AnimState::rest(av),
            shape: shape(av),
            materials: av.materials.keys().cloned().collect(),
            building: None,
            player: None,
            clips: Clips::default(),
            loading: None,
            rebuild: false,
            reload: true,
            pose: false,
            playing: false,
            last_step: None,
        }
    }

    /// What is running in the background, for the viewport to say.
    pub fn status(&self) -> Option<&'static str> {
        if self.building.is_some() || self.rebuild {
            Some("Updating the preview…")
        } else if self.loading.is_some() {
            Some("Loading animations…")
        } else {
            None
        }
    }

    /// Current animator states, once the animators run.
    pub fn states(&self) -> Vec<(&'static str, String, String)> {
        self.player.as_ref().map(Player::states).unwrap_or_default()
    }

    /// Whether the scene shows the avatar's current objects (else it waits for a new one).
    pub fn current(&self, av: &Avatar) -> bool {
        self.shape == shape(av)
    }
}

impl Loaded {
    /// Brings the preview up to date. `play`: run the animators with these values of the
    /// expression parameters; else the avatar stands as edited. `idle`: no drag is going on,
    /// so slow work may start.
    pub fn follow(
        &mut self,
        device: &Device,
        play: bool,
        values: &[f32],
        idle: bool,
        ctx: &egui::Context,
    ) -> Followed {
        let mut out = Followed::default();
        let live = &mut self.live;
        let changes = self.session.take_changes();
        live.rebuild |= changes.rebuild;
        live.reload |= changes.animation;
        live.pose |= changes.pose;
        for g in &changes.materials {
            if let Some(m) = self.session.avatar().materials.get(g) {
                live.rebuild |= !self.scene.set_material(g, m);
                out.redraw = true;
            }
        }

        let built = live.building.as_ref().map(|(rx, ..)| rx.try_recv());
        if let Some(r) = built
            && !matches!(r, Err(TryRecvError::Empty))
        {
            let (_, shape, materials) = live.building.take().expect("just polled");
            match r {
                Ok(Ok(scene)) => {
                    self.scene = *scene;
                    out.rebuilt = true;
                    live.shape = shape;
                    live.materials = materials;
                    live.pose = true;
                    // Values edited while it was built.
                    for (g, m) in &self.session.avatar().materials {
                        if live.materials.contains(g) {
                            live.rebuild |= !self.scene.set_material(g, m);
                        }
                    }
                    out.warnings.append(&mut self.scene.warnings.clone());
                }
                Ok(Err(e)) => out.error = Some(format!("3D preview: {e}")),
                Err(_) => out.error = Some("The preview update stopped unexpectedly".into()),
            }
        }
        if live.rebuild && idle && live.building.is_none() {
            live.rebuild = false;
            let av = self.session.avatar().clone();
            let (shape, materials) = (shape(&av), av.materials.keys().cloned().collect());
            let project = self.session.project().clone();
            let (device, folders) = (device.clone(), self.folders.clone());
            let rx = background(ctx, "update preview", move || {
                folders.scene(&device, &av, &project).map(Box::new)
            });
            live.building = Some((rx, shape, materials));
        }

        if let Some(rx) = &live.loading {
            match rx.try_recv() {
                Ok((player, clips)) => {
                    out.warnings.extend(player.warnings.iter().cloned());
                    live.player = Some(player);
                    live.clips = clips;
                    live.loading = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    out.error = Some("Loading the animations stopped unexpectedly".into());
                    live.loading = None;
                }
            }
        }
        if play
            && live.reload
            && idle
            && live.loading.is_none()
            && let Some(descriptor) = self.session.descriptor().cloned()
        {
            live.reload = false;
            let av = self.session.avatar().clone();
            let mut project = Project::clone(self.session.project());
            let parameters = self.session.parameters().to_vec();
            let mut clips = std::mem::take(&mut live.clips);
            live.loading = Some(background(ctx, "load animations", move || {
                let p = Player::load(&mut project, &av, &descriptor, &parameters, &mut clips);
                (p, clips)
            }));
        }

        let playing = play && live.player.is_some();
        live.pose |= playing != live.playing;
        live.playing = playing;
        // Objects came or went: the old scene stays as it was until the new one is there.
        if !live.current(self.session.avatar()) {
            return out;
        }
        if playing {
            let now = Instant::now();
            let dt = live.last_step.map_or(FRAME, |t| now - t);
            if dt >= FRAME {
                live.last_step = Some(now);
                let player = live.player.as_mut().expect("checked");
                for (p, v) in self.session.parameters().iter().zip(values) {
                    player.set(&p.name, *v);
                }
                let av = self.session.avatar();
                match player.step(av, dt.as_secs_f32().min(0.1)) {
                    Some(state) => live.state = state,
                    None => live.reload = true,
                }
                let missing = self.swap_missing();
                if !missing.is_empty() {
                    self.session.add_materials(missing.into_iter().collect());
                    self.live.rebuild = true;
                }
                self.scene.update(self.session.avatar(), &self.live.state);
                out.redraw = true;
            }
            ctx.request_repaint_after(FRAME);
        } else if live.pose {
            live.last_step = None;
            live.state = AnimState::rest(self.session.avatar());
            self.scene.update(self.session.avatar(), &live.state);
            out.redraw = true;
        }
        self.live.pose = false;
        out
    }

    /// Materials an animation swapped in that the scene was not built with. Until it is, the
    /// ones they replace stay on.
    fn swap_missing(&mut self) -> BTreeSet<String> {
        let live = &mut self.live;
        let mut missing = BTreeSet::new();
        let renderers = &self.session.avatar().renderers;
        for (slots, r) in live.state.materials.iter_mut().zip(renderers) {
            for (i, slot) in slots.iter_mut().enumerate() {
                if let Some(g) = slot
                    && !live.materials.contains(g)
                {
                    if !self.session.avatar().materials.contains_key(g) {
                        missing.insert(g.clone());
                    }
                    *slot = r.materials.get(i).cloned().flatten();
                }
            }
        }
        missing
    }
}

/// Runs `work` on a low-priority thread.
fn background<T: Send + 'static>(
    ctx: &egui::Context,
    name: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> Receiver<T> {
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            lower_priority();
            let _ = tx.send(work());
            ctx.request_repaint();
        })
        .expect("spawn a thread");
    rx
}
