//! Keeps the 3D preview in step with the edits: small ones go straight into the scene, others
//! build it again in the background, and the avatar's animators run on the parameter values
//! being tried.

use std::collections::BTreeSet;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use avatar::Session;
use avatar::tools::{Built, as_built, as_built_by_tools, replace_built};
use import::avatar::Avatar;
use import::project::Project;
use renderer::animate::AnimState;
use renderer::backend::Device;
use renderer::preview::{Clips, Player};
use renderer::scene::Scene;

use crate::project::{Loaded, lower_priority};

/// Time between animated frames.
const FRAME: Duration = Duration::from_millis(33);

/// How long the avatar must stay as it is before the user's Unity tools run on it.
const SETTLED: Duration = Duration::from_secs(2);

/// The objects a scene was made for: each renderer's component and mesh.
type Shape = Vec<(i64, Option<String>)>;

fn shape(av: &Avatar) -> Shape {
    let renderers = av.renderers.iter();
    let mesh = |r: &import::avatar::Renderer| r.mesh.as_ref().map(|(g, _)| g.clone());
    renderers.map(|r| (r.component_id, mesh(r))).collect()
}

/// A new scene on its way, and the objects and materials it is for.
type Building = (
    Receiver<Result<Box<Scene>, String>>,
    Shape,
    BTreeSet<String>,
);

/// The avatar with its tools applied again, and the session revision it is of.
type Applying = (Receiver<Result<Option<Built>, String>>, u64);

pub struct Live {
    /// What the scene shows.
    pub state: AnimState,
    /// What the scene was built for.
    shape: Shape,
    materials: BTreeSet<String>,
    building: Option<Building>,
    applying: Option<Applying>,
    /// The user's Unity tools at work on it.
    tooling: Option<Applying>,
    /// The last session revision they started on, and the last one seen and when.
    tooled: Option<u64>,
    seen: Option<(u64, Instant)>,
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
            applying: None,
            tooling: None,
            tooled: None,
            seen: None,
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
        } else if self.applying.is_some() {
            Some("Applying the avatar's tools…")
        } else if self.tooling.is_some() {
            Some("Running your Unity tools…")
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
        self.state.pose.position.len() == av.nodes.len() && self.fits(av)
    }

    fn fits(&self, av: &Avatar) -> bool {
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
        self.apply_tools(idle, ctx, &mut out);
        if self.shows_built() {
            // Values show right away; the rest of an edit once the tools are applied to it.
            for g in self.session.take_changes().materials {
                if let Some(m) = self.session.avatar().materials.get(&g) {
                    self.scene.set_material(&g, m);
                    out.redraw = true;
                }
            }
        }
        let live = &mut self.live;
        let session = shown(self.as_built, &mut self.built, &mut self.session);
        let changes = session.take_changes();
        live.rebuild |= changes.rebuild;
        live.reload |= changes.animation;
        live.pose |= changes.pose;
        for g in &changes.materials {
            if let Some(m) = session.avatar().materials.get(g) {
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
                    for (g, m) in &session.avatar().materials {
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
            let av = session.avatar().clone();
            let (shape, materials) = (shape(&av), av.materials.keys().cloned().collect());
            let project = session.project().clone();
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
            && let Some(descriptor) = session.descriptor().cloned()
        {
            live.reload = false;
            let av = session.avatar().clone();
            let mut project = Project::clone(session.project());
            let parameters = session.parameters().to_vec();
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
        if !live.fits(session.avatar()) {
            return out;
        }
        if playing {
            let now = Instant::now();
            let dt = live.last_step.map_or(FRAME, |t| now - t);
            if dt >= FRAME {
                live.last_step = Some(now);
                let player = live.player.as_mut().expect("checked");
                for (p, v) in self.tried.iter().zip(values) {
                    player.set(&p.name, *v);
                }
                let av = session.avatar();
                let state = player.step(av, dt.as_secs_f32().min(0.1));
                if state.is_none() {
                    live.reload = true;
                    live.player = None;
                }
                let before = std::mem::replace(
                    &mut live.state,
                    state.unwrap_or_else(|| AnimState::rest(av)),
                );
                let missing = live.swap_missing(av);
                if !missing.is_empty() {
                    session.add_materials(missing.into_iter().collect());
                    live.rebuild = true;
                }
                if live.pose || live.state != before {
                    self.scene.update(session.avatar(), &live.state);
                    out.redraw = true;
                    live.pose = false;
                }
            }
            ctx.request_repaint_after(FRAME);
        } else if live.pose {
            live.last_step = None;
            live.state = AnimState::rest(session.avatar());
            self.scene.update(session.avatar(), &live.state);
            out.redraw = true;
            live.pose = false;
        }
        out
    }

    /// Keeps the avatar with its tools applied in step with the edits.
    fn apply_tools(&mut self, idle: bool, ctx: &egui::Context, out: &mut Followed) {
        let revision = self.session.revision();
        if let Some((built, of)) = finished(&mut self.live.applying, out) {
            self.show_applied(built, of, false, out);
        }
        // What the tools made of an older state gives way to our quick rendition of the new one.
        if let Some((built, of)) = finished(&mut self.live.tooling, out)
            && of == revision
            && self.run_tools
            && built.is_some()
        {
            self.show_applied(built, of, true, out);
        }
        if !self.as_built || !idle || self.live.applying.is_some() {
            return;
        }
        if self.built_at != revision || (self.built_by_tools && !self.run_tools) {
            let project = self.session.project().clone();
            let package = self.session.package().to_path_buf();
            let prefab = self.session.prefab().to_string();
            let meshes = self.folders.meshes();
            let rx = background(ctx, "apply tools", move || {
                as_built(&project, &package, &prefab, Some(&meshes))
            });
            self.live.applying = Some((rx, revision));
            self.live.tooled = None;
        } else if self.run_tools && !self.folders.tools.is_empty() {
            self.run_unity_tools(revision, ctx);
        }
    }

    fn run_unity_tools(&mut self, revision: u64, ctx: &egui::Context) {
        let live = &mut self.live;
        if live.tooling.is_some() || live.tooled == Some(revision) {
            return;
        }
        let since = match live.seen {
            Some((seen, since)) if seen == revision => since,
            _ => live.seen.insert((revision, Instant::now())).1,
        };
        if let Some(left) = SETTLED.checked_sub(since.elapsed()) {
            ctx.request_repaint_after(left);
            return;
        }
        let project = self.session.project().clone();
        let package = self.session.package().to_path_buf();
        let prefab = self.session.prefab().to_string();
        let folders = self.folders.clone();
        let rx = background(ctx, "run Unity tools", move || {
            let dirs = crate::bundle::dirs(&folders, &project)?;
            as_built_by_tools(&project, &package, &prefab, &dirs).map(Some)
        });
        live.tooling = Some((rx, revision));
        live.tooled = Some(revision);
    }

    fn show_applied(&mut self, built: Option<Built>, of: u64, by_tools: bool, out: &mut Followed) {
        self.built_at = of;
        self.built_by_tools = by_tools;
        if let Some(b) = &built {
            out.warnings.extend(left_out(b));
        }
        if self.as_built {
            replace_built(&mut self.session, &mut self.built, built);
        } else {
            self.built = built;
        }
    }
}

/// The outcome of `work` once it ended (nothing if it failed), and the revision it is of.
fn finished(work: &mut Option<Applying>, out: &mut Followed) -> Option<(Option<Built>, u64)> {
    let result = match work.as_ref()?.0.try_recv() {
        Ok(r) => r.map_err(|e| format!("Applying the avatar's tools: {e}")),
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => {
            Err("Applying the avatar's tools stopped unexpectedly".into())
        }
    };
    let (_, revision) = work.take()?;
    let built = result.unwrap_or_else(|e| {
        out.error = Some(e);
        None
    });
    Some((built, revision))
}

/// What the log says about the parts of the tools a build leaves out.
pub fn left_out(b: &Built) -> impl Iterator<Item = String> {
    b.notes
        .iter()
        .map(|n| format!("Not in the preview or a build: {n}"))
}

/// [`Loaded::shown`], leaving the rest of it free to borrow.
fn shown<'a>(
    as_built: bool,
    built: &'a mut Option<Built>,
    edited: &'a mut Session,
) -> &'a mut Session {
    match built {
        Some(b) if as_built => &mut b.session,
        _ => edited,
    }
}

impl Live {
    /// Materials an animation swapped in that the scene was not built with. Until it is, the
    /// ones they replace stay on.
    fn swap_missing(&mut self, av: &Avatar) -> BTreeSet<String> {
        let mut missing = BTreeSet::new();
        for (slots, r) in self.state.materials.iter_mut().zip(&av.renderers) {
            for (i, slot) in slots.iter_mut().enumerate() {
                if let Some(g) = slot
                    && !self.materials.contains(g)
                {
                    if !av.materials.contains_key(g) {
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
