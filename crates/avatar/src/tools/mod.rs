//! What Unity's avatar tools do when an avatar is built there: Modular Avatar's and VRCFury's
//! components are applied to a copy of the project, right before it is packed. The user's
//! avatar keeps its components.
//!
//! Both are read from the fields they serialize. The common ones are applied here; for the
//! rest there is a note, so nobody uploads an avatar that silently lacks something.

mod animators;
mod armature;
mod built;
mod clip_text;
mod colliders;
mod condition;
mod cutting;
mod docs;
mod effects;
mod fury;
mod hidden;
mod menu;
mod mesh_edit;
mod modular;
mod motions;
mod moves;
mod optimize;
mod placing;
mod scene;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use import::controller::ExpressionParameter;
use import::humanoid::{BONE_NAMES, Humanoid};
use import::project::Project;
use import::sdk::{self, SDK3A};
use import::yaml::Node;
use import::yaml_edit::{local_ref, map_of, text};

use crate::{Session, assets};
pub use built::{Built, as_built, as_built_by_tools, replace_built};
pub use hidden::Package;
pub(crate) use optimize::reachable_materials;
pub use optimize::{Cost, OptimizeFor, Optimized, optimize};

use animators::{ANIMATOR, Animators, Kind, Work, rename_mask};
use armature::{Joined, clean_up};
use cutting::Sections;
use docs::Docs;
use effects::{Binding, Follower, Followers, Shapes};
use menu::Menus;
use modular::{Items, Renames};
use scene::Scene;

/// An avatar with its tools applied.
pub struct Applied {
    pub project: Project,
    /// What couldn't be done as Unity's tools would.
    pub notes: Vec<String>,
}

/// Parameters of the avatar as the tools add theirs.
struct Avatar {
    parameters: Vec<ExpressionParameter>,
    /// Defaults of parameters only the animators have.
    animator_defaults: BTreeMap<String, f32>,
}

fn parameter_names(a: &Avatar) -> HashSet<String> {
    a.parameters.iter().map(|p| p.name.clone()).collect()
}

/// What tools that pose the avatar work with.
struct Body {
    /// Objects by `HumanBodyBones` value.
    bones: Vec<Option<usize>>,
    /// Folder of the assets the tools make.
    folder: String,
}

/// Properties that follow another's animation.
#[derive(Default)]
struct Links {
    followers: Followers,
    /// (source, follower) blend shapes, to start alike.
    shapes: Vec<(Binding, Binding)>,
}

impl Links {
    fn follow_shape(&mut self, scene: &Scene, from: (usize, &str), to: (usize, &str)) {
        let [source, own] = [from, to].map(|(n, shape)| Binding::shape(n, shape));
        let follower = Follower {
            path: scene.objects[to.0].path.clone(),
            class_id: own.class_id,
            attribute: own.attribute.clone(),
        };
        self.follow(scene, &source, follower);
        self.shapes.push((source, own));
    }

    /// Has a float parameter tell whether animations show an object.
    fn follow_active(&mut self, scene: &Scene, n: usize, parameter: &str) {
        let follower = Follower {
            path: String::new(),
            class_id: ANIMATOR,
            attribute: parameter.to_string(),
        };
        self.follow(scene, &Binding::active(n), follower);
    }

    fn follow(&mut self, scene: &Scene, source: &Binding, follower: Follower) {
        let key = (
            scene.objects[source.object].path.clone(),
            source.attribute.clone(),
        );
        self.followers.entry(key).or_default().push(follower);
    }
}

fn is_tool(guid: &str) -> bool {
    modular::is_component(guid) || fury::is_component(guid)
}

/// What to call a script that is one of the tools' components.
pub(crate) fn component_name(body: &Node) -> Option<String> {
    let guid = docs::asset(body, "m_Script")?;
    if let Some((name, _)) = modular::label(&guid) {
        return Some(format!("Modular Avatar {name}"));
    }
    let name = match guid.as_str() {
        fury::GLOBAL_COLLIDER => Some("Global Collider"),
        guid => fury::label(guid),
    };
    let name = name.map(str::to_string);
    let name = name.or_else(|| fury::feature_class(body).filter(|_| fury::is_component(&guid)));
    Some(format!("VRCFury {}", name?))
}

/// The tool components of the prefab, by script.
fn tools(scene: &Scene) -> Vec<(i64, String)> {
    scene
        .components()
        .filter_map(|(_, d)| Some((d.file_id, docs::asset(&d.body, "m_Script")?)))
        .filter(|(_, guid)| is_tool(guid))
        .collect()
}

/// Removes what Unity leaves out of a build.
fn strip(scene: &mut Scene) {
    let editor_only: Vec<usize> = scene
        .subtree(scene.root)
        .into_iter()
        .filter(|&n| {
            let object = scene.docs.get(scene.objects[n].game_object);
            object.is_some_and(|d| docs::string(&d.body, "m_TagString") == "EditorOnly")
        })
        .collect();
    for n in editor_only {
        if n != scene.root && !scene.objects[n].removed {
            scene.remove(n);
        }
    }
    modular::filter_platforms(scene);
    fury::delete_marked(scene);
}

/// A copy of `project` whose `prefab` holds all its objects itself, and the prefab's GUID.
pub(crate) fn flatten(project: &Project, prefab: &str) -> Result<(Project, String), String> {
    let guid = project.guid_of(prefab).ok_or("prefab not in package")?;
    let guid = guid.to_string();
    let mut flat = project.clone();
    Scene::load(project, &guid)?
        .finish()
        .save(&mut flat, &guid)?;
    Ok((flat, guid))
}

/// Applies the tools of `prefab`, but for `others`, whose components stay. `None` if it uses none
/// and has nothing to strip. `meshes`: where decoded meshes are kept.
pub fn apply(
    project: &Project,
    prefab: &str,
    meshes: Option<&Path>,
    others: &[Package],
) -> Result<Option<Applied>, String> {
    let guid = project.guid_of(prefab).ok_or("prefab not in package")?;
    let guid = guid.to_string();
    let mut scene = Scene::load(project, &guid)?;
    let before = scene.objects.len();
    hidden::hide(&mut scene, others);
    strip(&mut scene);
    let stripped = scene.subtree(scene.root).len() < before;
    let tools = tools(&scene);
    if tools.is_empty() && !stripped {
        return Ok(None);
    }
    let mut project = project.clone();
    scene.finish().save(&mut project, &guid)?;
    let mut notes = Vec::new();
    if !tools.is_empty() {
        note_unsupported(&tools, &mut notes);
        project = run(project, prefab, &guid, meshes, &mut notes)?;
    }
    hidden::show(&mut project, &guid, others)?;
    Ok(Some(Applied { project, notes }))
}

fn note_unsupported(tools: &[(i64, String)], notes: &mut Vec<String>) {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for (_, guid) in tools {
        let name = match modular::label(guid) {
            Some((name, false)) => {
                Package::ModularAvatar.needed_for(&format!("Modular Avatar's {name}"))
            }
            Some(_) => continue,
            None => match fury::label(guid) {
                Some(name) => Package::VrcFury.needed_for(&format!("VRCFury's {name}")),
                None => continue,
            },
        };
        *counts.entry(name).or_default() += 1;
    }
    let list = counts.into_iter();
    notes.extend(list.map(|(need, c)| format!("{need}; it was left out ({c})")));
}

/// Objects by `HumanBodyBones` value.
fn human_bones(s: &Session, project: &mut Project, scene: &Scene) -> Vec<Option<usize>> {
    let avatar = s.avatar().animator_avatar.clone();
    let Some(h) = avatar.and_then(|g| Humanoid::load(project, &g).ok()) else {
        return Vec::new();
    };
    // Unity's enum has UpperChest last; Mecanim, whose order the names have, after Chest.
    let upper_chest = BONE_NAMES.iter().position(|b| *b == "UpperChest");
    let upper_chest = upper_chest.expect("a bone name");
    let others = (0..BONE_NAMES.len()).filter(|&i| i != upper_chest);
    others
        .chain([upper_chest])
        .map(|i| scene.find(scene.root, &h.bones.get(i)?.as_ref()?.path))
        .collect()
}

fn shapes(s: &Session, scene: &Scene) -> Shapes {
    let av = s.avatar();
    let all = av.renderers.iter().enumerate();
    all.filter(|(_, r)| r.skinned)
        .filter_map(|(i, r)| {
            let n = scene.object_of(av.nodes[r.node].game_object_id)?;
            Some((n, s.blend_shapes(i)))
        })
        .collect()
}

fn run(
    project: Project,
    prefab: &str,
    guid: &str,
    meshes: Option<&Path>,
    notes: &mut Vec<String>,
) -> Result<Project, String> {
    let session = Session::new(project, Path::new(""), prefab, meshes)?;
    let mut scene = Scene::load(&session.project, guid)?;
    let shapes = shapes(&session, &scene);
    let mut meshes = session.avatar().meshes.clone();
    let mut project = Project::clone(&session.project);
    let bones = human_bones(&session, &mut project, &scene);
    let mut avatar = Avatar {
        parameters: session.parameters().to_vec(),
        animator_defaults: BTreeMap::new(),
    };
    let mut menus = Menus::new(session.menu().clone());
    let mut links = Links::default();

    let stem = prefab.rsplit('/').next().unwrap_or("Avatar");
    let stem = assets::file_name(stem.trim_end_matches(".prefab"));
    let body = Body {
        bones,
        folder: format!("{}/{stem}/Build", assets::FOLDER),
    };

    let renames = Renames::read(&scene);
    modular::mesh_settings(&mut scene);
    modular::add_parameters(&mut scene, &renames, &mut avatar);
    let items = Items::read(&scene, &renames, &mut avatar);
    let features = fury::read(&scene);
    let mut w = Work {
        project: &mut project,
        scene: &mut scene,
        notes,
    };
    colliders::rename_tags(w.scene);
    let places = placing::Places::read(&mut w);
    modular::install_menus(&mut w, &mut menus, &items, &renames);
    let mut plan = fury::plan(
        &features,
        &mut w,
        &shapes,
        &mut avatar,
        &mut menus,
        &mut links,
    );
    menus.split_pages();
    let mut project = save_expressions(session, guid, &avatar, menus, w.scene)?;
    w = Work {
        project: &mut project,
        scene: w.scene,
        notes: w.notes,
    };

    let kinds: HashMap<&str, (Kind, f32)> = avatar
        .parameters
        .iter()
        .map(|p| {
            (
                p.name.as_str(),
                (Kind::of_expression(p.value_type), p.default),
            )
        })
        .collect();
    let kind_of = |p: &str| {
        let own = avatar.animator_defaults.get(p).copied();
        let unknown = (Kind::Bool, own.unwrap_or(0.0));
        kinds.get(p).copied().unwrap_or(unknown)
    };
    placing::adjust_scale(&mut w, &body)?;
    colliders::add_global(&mut w)?;
    let mut animators = Animators::load(&mut w, body.folder.clone())?;
    modular::merge_animators(&mut animators, &mut w, &renames)?;
    plan.merge_controllers(&mut animators, &mut w)?;
    motions::merge(&mut animators, &mut w, &renames, &body.folder)?;
    let mut sections = Sections::default();
    let mut reactions = modular::reactions(
        &mut animators,
        &mut w,
        &items,
        &shapes,
        &mut sections,
        &mut links,
    )?;
    reactions.extend(plan.reactions(&mut animators, &mut w, &shapes, &kind_of)?);
    sections.cut(&mut w, &mut meshes, &body, &mut reactions)?;
    cutting::remove_colors(&mut w, &mut meshes, &body);
    effects::add_reactions(&mut animators, &mut w, &shapes, &reactions, &kind_of)?;
    animators.set_defaults(&avatar.animator_defaults);
    modular::link_shapes(&mut w, &mut links);
    start_shapes_alike(w.scene, &shapes, &links);

    let mut on_head = modular::head_accessories(w.scene);
    on_head.append(&mut plan.on_head);
    show_on_head(&mut w, &on_head)?;
    modular::block_physbones(w.scene);
    modular::move_to(w.scene);
    let mut joined = Joined::default();
    fury::link_armatures(&features, &mut w, &mut joined, &body.bones)?;
    modular::move_bones(&mut w, &mut joined, &body.bones)?;
    places.fix_to_world(&mut w, &mut links, &body)?;
    for (id, _) in tools(w.scene) {
        w.scene.remove_component(id);
    }
    clean_up(w.scene, &joined);
    places.replace(&mut w, &mut joined);
    places.adjust_floor(&mut w, &body)?;
    rename_paths(&mut animators, &mut w, &joined, &links)?;
    animators.save(w.project)?;
    scene.finish().save(&mut project, guid)?;
    Ok(project)
}

/// Writes the parameters and menus the way the editor does; returns the project with them.
fn save_expressions(
    mut session: Session,
    prefab_guid: &str,
    avatar: &Avatar,
    menus: Menus,
    scene: &mut Scene,
) -> Result<Project, String> {
    if avatar.parameters != session.parameters() {
        session.set_parameters(&avatar.parameters)?;
    }
    if menus.tree != *session.menu() {
        session.set_menus(menus.tree)?;
    }
    let edited = Docs::load(session.project(), prefab_guid)?;
    if let Some(&(_, id)) = scene.of_class("VRCAvatarDescriptor").first()
        && let (Some(to), Some(from)) = (scene.docs.body_mut(id), edited.get(id))
    {
        to.clone_from(&from.body);
    }
    Ok(Arc::unwrap_or_clone(session.project))
}

/// Blend shapes linked to others take their weights before any animation runs.
fn start_shapes_alike(scene: &mut Scene, shapes: &Shapes, links: &Links) {
    // A link may follow a link listed after it.
    for _ in 0..links.shapes.len().min(4) {
        for (from, to) in &links.shapes {
            if let Some(v) = effects::current(scene, shapes, from) {
                effects::apply(scene, shapes, to, &v);
            }
        }
    }
}

/// VRChat shrinks the head in first person; a Head Chop component excepts these objects.
fn show_on_head(w: &mut Work<'_>, objects: &[usize]) -> Result<(), String> {
    if objects.is_empty() {
        return Ok(());
    }
    let root = w.scene.root;
    let owner = w.scene.objects[root].game_object;
    let mut body = sdk::component(w.project.trees(), "VRCHeadChop", SDK3A, owner)?;
    let bones = objects.iter().map(|&n| {
        map_of([
            ("transform", local_ref(w.scene.objects[n].transform)),
            ("scaleFactor", text(1)),
            ("applyCondition", text(0)),
        ])
    });
    body.set("targetBones", Node::Seq(bones.collect()));
    body.set("globalScaleFactor", text(1));
    w.scene.add_component(root, "VRCHeadChop", body);
    Ok(())
}

/// Has every animation of the avatar name objects by where they are now.
fn rename_paths(
    animators: &mut Animators,
    w: &mut Work<'_>,
    joined: &Joined,
    links: &Links,
) -> Result<(), String> {
    let mut objects = HashMap::new();
    let mut bones = HashMap::new();
    let mut named = HashSet::new();
    for (n, o) in w.scene.objects.iter().enumerate() {
        // Of objects with one path, animations only ever reached the first.
        if !named.insert(o.path.as_str()) {
            continue;
        }
        let standing = joined.standing(w.scene, n);
        if w.scene.objects[standing].removed {
            continue;
        }
        let path = w.scene.path(standing);
        // An animation of an outfit's bone moves the avatar's, which the outfit follows.
        let bone = w.scene.path(joined.standing(w.scene, joined.target(n)));
        for (map, now) in [(&mut objects, path), (&mut bones, bone)] {
            if now != o.path {
                map.insert(o.path.as_str(), now);
            }
        }
    }
    if objects.is_empty() && bones.is_empty() && links.followers.is_empty() {
        return Ok(());
    }
    let edit = |clip: &mut Node| {
        effects::follow(clip, &links.followers);
        animators::curves_mut(clip, &mut |c, is_transform| {
            let map = if is_transform { &bones } else { &objects };
            if let Some(new) = map.get(docs::string(c, "path")) {
                c.set("path", text(new));
            }
        });
    };
    let edit_mask = |mask: &mut Node| {
        let new = |p: &str| objects.get(p).cloned().unwrap_or_else(|| p.to_string());
        rename_mask(mask, &new);
    };
    let rename = |c: &clip_text::Curve<'_>| {
        let map = if c.moves_transform() {
            &bones
        } else {
            &objects
        };
        let new = map.get(&*c.path).filter(|_| !c.is_animators());
        new.cloned()
    };
    let followed: HashSet<&str> = links.followers.keys().map(|(p, _)| p.as_str()).collect();
    let is_followed = |clip: &str| {
        !followed.is_empty() && clip_text::curves(clip).any(|c| followed.contains(&*c.path))
    };
    animators.edit_motions(w.project, &is_followed, &rename, &edit, &edit_mask)
}
