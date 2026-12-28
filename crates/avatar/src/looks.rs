//! Whether two versions of an avatar look the same: both are drawn with every control used, posed
//! and in different light, and the pictures compared.

use std::collections::BTreeMap;

use import::avatar::{Avatar, add_materials};
use import::project::Project;
use renderer::animate::AnimState;
use renderer::backend::Device;
use renderer::preview::{Clips, Folders, Player};
use renderer::scene::Scene;
use renderer::uniforms::{Camera, LightKind, Lighting, PixelLight, Shadows, euler_deg};

use crate::Session;
use crate::tools::reachable_materials;

const SIZE: (u32, u32) = (576, 768);
const FIELD_OF_VIEW: f32 = 30.0;
/// Longer than usual transitions take.
const STEPS: usize = 30;
const STEP_SECONDS: f32 = 1.0 / 15.0;
const BOOL: i32 = 2;
const INT: i32 = 0;
/// Of 255, between the averages of 3 × 3 pixels. Less can't be told apart side by side.
const VISIBLE: i32 = 12;

/// How two pictures of one look differ.
#[derive(Clone, Debug)]
pub struct Difference {
    /// What was done to the avatar, such as `Hat=1`.
    pub look: String,
    /// Pixels whose surroundings visibly differ.
    pub pixels: usize,
    pub before: Vec<u8>,
    pub after: Vec<u8>,
}

/// Pictures of an avatar to hold a changed one against.
pub struct Pictures {
    cameras: Vec<Camera>,
    /// Those of all cameras by look.
    taken: Vec<(String, Vec<Vec<u8>>)>,
}

impl Pictures {
    /// Width and height of each.
    pub const SIZE: (u32, u32) = SIZE;

    pub fn take(session: &Session, folders: &Folders, device: &Device) -> Result<Self, String> {
        let mut taken = Vec::new();
        let mut cameras = Vec::new();
        draw(
            session,
            folders,
            device,
            &mut cameras,
            &mut |look, views| {
                taken.push((look, views));
            },
        )?;
        Ok(Pictures { cameras, taken })
    }

    pub fn len(&self) -> usize {
        self.taken.len() * self.cameras.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The pictures in which `changed`, a version of the same avatar, visibly looks different. An
    /// error if its menu offers something else: then pictures of different looks would be compared.
    pub fn differences(
        &self,
        changed: &Session,
        folders: &Folders,
        device: &Device,
    ) -> Result<Vec<Difference>, String> {
        let mut differences = Vec::new();
        let mut before = self.taken.iter();
        let mut only_in_one = None;
        let mut cameras = self.cameras.clone();
        draw(
            changed,
            folders,
            device,
            &mut cameras,
            &mut |look, after| {
                let Some((_, views)) = before.next().filter(|(known, _)| *known == look) else {
                    only_in_one.get_or_insert(look);
                    return;
                };
                for (before, after) in views.iter().zip(after) {
                    let pixels = visible_differences(before, &after);
                    if pixels > 0 {
                        differences.push(Difference {
                            look: look.clone(),
                            pixels,
                            before: before.clone(),
                            after,
                        });
                    }
                }
            },
        )?;
        match only_in_one.or_else(|| before.next().map(|(look, _)| look.clone())) {
            Some(look) => Err(format!(
                "the avatars differ in what they offer, from {look:?} on"
            )),
            None => Ok(differences),
        }
    }
}

/// Draws all looks from `cameras`, which are set up for the avatar if there are none.
fn draw(
    session: &Session,
    folders: &Folders,
    device: &Device,
    cameras: &mut Vec<Camera>,
    show: &mut dyn FnMut(String, Vec<Vec<u8>>),
) -> Result<(), String> {
    let mut project = Project::clone(session.project());
    let mut av = session.avatar().clone();
    let prefab = project.guid_of(session.prefab());
    let prefab = prefab.ok_or("prefab not in package")?;
    let shown = reachable_materials(&project, prefab);
    add_materials(&mut project, &mut av, shown);
    let av = &av;
    let mut scene = folders.scene(device, av, &project)?;
    scene.background = [0.2, 0.2, 0.2, 1.0];
    if cameras.is_empty() {
        let (low, high) = scene.bounds();
        cameras.extend([20.0, 200.0].map(|yaw| camera(low, high, yaw)));
    }
    let daylight = Lighting {
        shadows: Some(Shadows::default()),
        ..Lighting::default()
    };
    let mut take = |look: String, state: &AnimState, light: &Lighting, scene: &mut Scene| {
        scene.update(av, state);
        let views = cameras.iter();
        let views = views.map(|c| scene.render(c, light, 1.0, SIZE)).collect();
        show(look, views);
    };

    let rest = AnimState::rest(av);
    take("at rest".into(), &rest, &daylight, &mut scene);
    take("lit by a lamp".into(), &rest, &lamp(&scene), &mut scene);
    take("posed".into(), &posed(av), &daylight, &mut scene);

    let Some(descriptor) = session.descriptor() else {
        return Ok(());
    };
    let parameters = session.parameters();
    let clips = &mut Clips::default();
    let mut player = Player::load(&mut project, av, descriptor, parameters, clips);
    let settle = |player: &mut Player| {
        let mut state = None;
        for _ in 0..STEPS {
            state = player.step(av, STEP_SECONDS);
        }
        state.expect("loaded for this avatar")
    };
    let playing = settle(&mut player);
    take("playing".into(), &playing, &daylight, &mut scene);
    for (parameter, default, values) in uses(session) {
        for value in values {
            player.set(&parameter, value);
            let state = settle(&mut player);
            let look = format!("{parameter}={value}");
            take(look, &state, &daylight, &mut scene);
        }
        player.set(&parameter, default);
        settle(&mut player);
    }
    Ok(())
}

/// The values the avatar's menu or its wearer can give each parameter, besides the default.
fn uses(session: &Session) -> Vec<(String, f32, Vec<f32>)> {
    let mut chosen: BTreeMap<&str, Vec<f32>> = BTreeMap::new();
    for control in session.menu().menus.iter().flat_map(|m| &m.controls) {
        let values = chosen.entry(&control.parameter).or_default();
        if !values.contains(&control.value) {
            values.push(control.value);
        }
    }
    let parameters = session.parameters().iter();
    let used = parameters.map(|p| {
        let mut values = match p.value_type {
            BOOL => vec![0.0, 1.0],
            INT => chosen.remove(p.name.as_str()).unwrap_or_default(),
            _ => vec![0.0, 0.5, 1.0],
        };
        values.retain(|v| *v != p.default);
        (p.name.clone(), p.default, values)
    });
    used.collect()
}

fn camera(low: [f32; 3], high: [f32; 3], yaw: f32) -> Camera {
    let target: [f32; 3] = std::array::from_fn(|i| (low[i] + high[i]) / 2.0);
    let height = high[1] - low[1];
    let width = (high[0] - low[0]).max(high[2] - low[2]);
    let fit = height.max(width * SIZE.1 as f32 / SIZE.0 as f32).max(0.05);
    let distance = fit * 0.55 / (FIELD_OF_VIEW.to_radians() / 2.0).tan();
    let (sin, cos) = yaw.to_radians().sin_cos();
    let forward = [sin, 0.0, cos];
    Camera {
        position: std::array::from_fn(|i| target[i] - forward[i] * distance),
        rotation: euler_deg([0.0, yaw, 0.0]),
        fov_y: FIELD_OF_VIEW,
        near: 0.05,
        far: 100.0,
        depth_texture: false,
    }
}

/// Dark but for a colored lamp at the avatar's side.
fn lamp(scene: &Scene) -> Lighting {
    let (low, high) = scene.bounds();
    Lighting {
        color: [0.05; 3],
        ambient: [0.02; 3],
        lights: vec![PixelLight {
            kind: LightKind::Point,
            position: [high[0], (low[1] + high[1]) / 2.0, high[2] + 0.5],
            rotation: euler_deg([0.0; 3]),
            color: [1.5, 0.8, 0.5],
            range: 10.0,
        }],
        ..Lighting::default()
    }
}

/// Every object turned a bit, by its name so that it is the same in all versions of an avatar.
fn posed(av: &Avatar) -> AnimState {
    let mut state = AnimState::rest(av);
    for (node, rotation) in av.nodes.iter().zip(&mut state.pose.rotation) {
        let seed: usize = node.name.bytes().map(usize::from).sum();
        let mut angles = [0.0; 3];
        angles[seed % 3] = (seed % 25) as f32 - 12.0;
        *rotation = turned(*rotation, euler_deg(angles));
    }
    state
}

fn turned([ax, ay, az, aw]: [f32; 4], [bx, by, bz, bw]: [f32; 4]) -> [f32; 4] {
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

/// How many pixels differ visibly together with those around them.
fn visible_differences(before: &[u8], after: &[u8]) -> usize {
    if before == after {
        return 0;
    }
    let (width, height) = (SIZE.0 as usize, SIZE.1 as usize);
    let is_visible = |x: usize, y: usize, channel: usize| {
        let around = (y - 1..=y + 1).flat_map(|y| (x - 1..=x + 1).map(move |x| (x, y)));
        let differences = around.map(|(x, y)| {
            let i = (y * width + x) * 4 + channel;
            i32::from(before[i]) - i32::from(after[i])
        });
        differences.sum::<i32>().abs() > VISIBLE * 9
    };
    let inner = (1..height - 1).flat_map(|y| (1..width - 1).map(move |x| (x, y)));
    inner
        .filter(|&(x, y)| (0..3).any(|channel| is_visible(x, y, channel)))
        .count()
}
