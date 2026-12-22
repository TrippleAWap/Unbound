//! Components that change where or how large things are: Scale Adjuster, Floor Adjuster, World
//! Fixed Object, World Scale Object and Replace Object.

use std::collections::{HashMap, HashSet};

use import::math::Vec3;
use import::model::reposed::reposed;
use import::project::Project;
use import::sdk::{self, CONSTRAINT};
use import::yaml::Node;
use import::yaml_edit::{YamlFile, asset_ref, float, local_ref, map_of, text, vector};

use super::animators::{ANIMATOR, Work};
use super::armature::Joined;
use super::docs::{self, asset, number};
use super::effects::{Binding, Follower};
use super::modular::{
    FLOOR_ADJUSTER, REPLACE_OBJECT, SCALE_ADJUSTER, WORLD_FIXED_OBJECT, WORLD_SCALE_OBJECT, body,
    components, object,
};
use super::scene::{Pose, Scene};
use super::{Body, Links};
use crate::assets;

const SKINNED_MESH: i32 = 137;
const AVATAR: i32 = 90;
const AVATAR_ID: i64 = 9_000_000;
/// `HumanBodyBones.Hips`.
const HIPS: usize = 0;

fn scale_of(b: &Node) -> Vec3 {
    let scale = b.get("m_Scale");
    ["x", "y", "z"].map(|axis| scale.map_or(1.0, |s| number(s, axis)))
}

/// Scales bones without what hangs from them: meshes follow a scaled object inside the bone.
pub(super) fn adjust_scale(w: &mut Work<'_>, avatar: &Body) -> Result<(), String> {
    let mut proxies = HashMap::new();
    let mut adjusted = HashSet::new();
    for (bone, id) in components(w.scene, SCALE_ADJUSTER) {
        let pose = Pose {
            scale: scale_of(body(w.scene, id)),
            ..Pose::IDENTITY
        };
        let proxy = w.scene.add_object(bone, "ScaleProxy", pose);
        let [from, to] = [bone, proxy].map(|n| w.scene.objects[n].transform);
        proxies.insert(from, to);
        adjusted.insert(bone);
    }
    if proxies.is_empty() {
        return Ok(());
    }
    let docs = w.scene.docs.iter_mut();
    for mesh in docs.filter(|d| d.class_id == SKINNED_MESH) {
        let bones = mesh.body.entry("m_Bones");
        docs::redirect(bones, &|id| proxies.get(&id).copied());
    }
    // The adjuster also moved the bones below, which the humanoid would put back.
    let human: HashSet<usize> = avatar.bones.iter().flatten().copied().collect();
    let moved = human.iter().copied().filter(|&n| {
        let mut above = w.scene.ancestors(n).skip(1);
        let parent = above.find(|a| human.contains(a));
        parent.is_some_and(|p| adjusted.contains(&p))
    });
    let moved: Vec<usize> = moved.collect();
    keep_human_bones(w, &moved, &avatar.folder)
}

/// Has the avatar's humanoid poses keep bones where the scene has them.
fn keep_human_bones(w: &mut Work<'_>, bones: &[usize], folder: &str) -> Result<(), String> {
    let root = w.scene.root;
    let animator = w.scene.parts(root).find(|d| d.class_id == ANIMATOR);
    let animator = animator.and_then(|d| Some((d.file_id, asset(&d.body, "m_Avatar")?)));
    let Some((animator, guid)) = animator.filter(|_| !bones.is_empty()) else {
        return Ok(());
    };
    let moved = bones.iter().map(|&n| {
        let bone = &w.scene.objects[n];
        (bone.path.clone(), bone.local.position)
    });
    let moved = moved.collect();
    let objects = w.project.objects(&guid)?;
    let human = objects.iter().find(|o| o.class_id == AVATAR);
    let human = human.and_then(|o| o.value.as_ref());
    let human = human.ok_or_else(|| format!("{guid} holds no Avatar"))?;
    let mut file = YamlFile::new();
    file.push(AVATAR, AVATAR_ID, "Avatar", &reposed(human, &moved)?)?;
    let (path, guid) = assets::free_path(w.project, folder, "Humanoid", "asset");
    let made = assets::native(&path, &guid, AVATAR_ID, file.to_bytes());
    w.project.assets.insert(guid.clone(), made);
    if let Some(b) = w.scene.docs.body_mut(animator) {
        b.set("m_Avatar", asset_ref(AVATAR_ID, &guid, 2));
    }
    Ok(())
}

/// Objects to put elsewhere once everything else has its place.
pub(super) struct Places {
    floors: Vec<usize>,
    fixed: Vec<usize>,
    unscaled: Vec<usize>,
    /// (original, replacement)
    replaced: Vec<(usize, usize)>,
}

fn owners(scene: &Scene, script: &str) -> Vec<usize> {
    let all = components(scene, script).into_iter();
    all.map(|(n, _)| n).collect()
}

impl Places {
    /// Finds the objects while their paths are still what the author saw.
    pub fn read(w: &mut Work<'_>) -> Places {
        let mut replaced: Vec<(usize, usize)> = Vec::new();
        for (n, id) in components(w.scene, REPLACE_OBJECT) {
            let problem = match object(w.scene, body(w.scene, id), "targetObject") {
                None => "what it replaces isn't on the avatar",
                Some(o) if w.scene.is_inside(n, o) => "it is inside what it replaces",
                Some(o) if replaced.iter().any(|(r, _)| *r == o) => {
                    "something else already replaces the same object"
                }
                Some(o) => {
                    replaced.push((o, n));
                    continue;
                }
            };
            let name = &w.scene.objects[n].name;
            w.notes.push(format!(
                "{name}: Replace Object was left out because {problem}"
            ));
        }
        Places {
            floors: owners(w.scene, FLOOR_ADJUSTER),
            fixed: owners(w.scene, WORLD_FIXED_OBJECT),
            unscaled: owners(w.scene, WORLD_SCALE_OBJECT),
            replaced,
        }
    }

    pub fn fix_to_world(
        &self,
        w: &mut Work<'_>,
        links: &mut Links,
        avatar: &Body,
    ) -> Result<(), String> {
        if !self.fixed.is_empty() {
            self.fix_objects(w, links, avatar)?;
        }
        for &n in &self.unscaled {
            constrain(w, n, "VRCScaleConstraint", &avatar.folder)?;
        }
        Ok(())
    }

    fn fix_objects(
        &self,
        w: &mut Work<'_>,
        links: &mut Links,
        avatar: &Body,
    ) -> Result<(), String> {
        let root = w.scene.root;
        let name = "(MA WorldFixedRoot)";
        let still = w.scene.add_object(root, name, Pose::IDENTITY);
        constrain(w, still, "VRCParentConstraint", &avatar.folder)?;
        // What shows and hides an object above must still do so.
        let mut stand_ins = HashMap::from([(root, still)]);
        for &n in &self.fixed {
            if w.scene.is_inside(n, still) {
                continue;
            }
            let mut above: Vec<usize> = w.scene.ancestors(n).skip(1).collect();
            above.reverse();
            let mut parent = still;
            for a in above {
                parent = match stand_ins.get(&a) {
                    Some(&copy) => copy,
                    None => add_stand_in(w.scene, links, parent, a),
                };
                stand_ins.insert(a, parent);
            }
            w.scene.attach(n, parent);
        }
        Ok(())
    }

    pub fn replace(&self, w: &mut Work<'_>, joined: &mut Joined) {
        for &(original, replacement) in &self.replaced {
            let original = joined.standing(w.scene, original);
            if original == w.scene.root || w.scene.is_inside(replacement, original) {
                let name = &w.scene.objects[replacement].name;
                w.notes.push(format!(
                    "{name}: Replace Object was left out because it ended up inside what it replaces"
                ));
                continue;
            }
            replace(w.scene, original, replacement);
            joined.replace(original, replacement);
        }
    }

    /// Lowers the body so the adjuster's height becomes the floor.
    pub fn adjust_floor(&self, w: &mut Work<'_>, avatar: &Body) -> Result<(), String> {
        let shown = self.floors.iter().filter(|&&n| w.scene.is_shown(n));
        let shown: Vec<usize> = shown.copied().collect();
        let floor = match shown[..] {
            [] => return Ok(()),
            [floor] => floor,
            _ => {
                let note = "Several Floor Adjusters are shown, so none was applied";
                w.notes.push(note.into());
                return Ok(());
            }
        };
        let Some(hips) = avatar.bones.get(HIPS).copied().flatten() else {
            let note = "Floor Adjuster needs a humanoid avatar, so it was left out";
            w.notes.push(note.into());
            return Ok(());
        };
        let root = w.scene.world(w.scene.root);
        let height = w.scene.world(floor).position[1] - root.position[1];
        let mut lowered = w.scene.world(hips);
        lowered.position[1] -= height;
        w.scene.set_world(hips, &lowered);
        if let Some(&(_, id)) = w.scene.of_class("VRCAvatarDescriptor").first()
            && let Some(b) = w.scene.docs.body_mut(id)
        {
            let view = b.entry("ViewPosition");
            let y = number(view, "y") - height / root.scale[1];
            view.set("y", float(y));
        }
        keep_human_bones(w, &[hips], &avatar.folder)
    }
}

/// An empty object that is shown whenever `of` is.
fn add_stand_in(scene: &mut Scene, links: &mut Links, parent: usize, of: usize) -> usize {
    let name = scene.objects[of].name.clone();
    let copy = scene.add_object(parent, &name, Pose::IDENTITY);
    scene.objects[copy].active = scene.objects[of].active;
    let own = Binding::active(copy);
    let follower = Follower {
        path: scene.objects[copy].path.clone(),
        class_id: own.class_id,
        attribute: own.attribute,
    };
    links.follow(scene, &Binding::active(of), follower);
    copy
}

/// Constrains an object to one that never moves.
fn constrain(w: &mut Work<'_>, n: usize, class: &str, folder: &str) -> Result<(), String> {
    let owner = w.scene.objects[n].game_object;
    let mut body = sdk::component(w.project.trees(), class, CONSTRAINT, owner)?;
    let source = map_of([
        ("SourceTransform", fixed_transform(w.project, folder)?),
        ("Weight", text(1)),
    ]);
    let sources = map_of([("source0", source), ("totalLength", text(1))]);
    body.set("IsActive", text(1));
    body.set("Locked", text(1));
    body.set("Sources", sources);
    w.scene.add_component(n, class, body);
    Ok(())
}

/// A transform at the world's origin: one of a prefab that is in no scene.
fn fixed_transform(project: &mut Project, folder: &str) -> Result<Node, String> {
    const OBJECT: i64 = 1_000_000;
    const TRANSFORM: i64 = 4_000_000;
    let reference = |guid: &str| asset_ref(TRANSFORM, guid, 3);
    if let Some(guid) = project.guid_of(&format!("{folder}/Fixed.prefab")) {
        return Ok(reference(guid));
    }
    let component = map_of([("component", local_ref(TRANSFORM))]);
    let object = map_of([
        ("serializedVersion", text(6)),
        ("m_Component", Node::Seq(vec![component])),
        ("m_Name", text("Fixed")),
        ("m_TagString", text("Untagged")),
        ("m_IsActive", text(1)),
    ]);
    let transform = map_of([
        ("m_GameObject", local_ref(OBJECT)),
        ("m_LocalRotation", vector(&Pose::IDENTITY.rotation)),
        ("m_LocalPosition", vector(&Pose::IDENTITY.position)),
        ("m_LocalScale", vector(&Pose::IDENTITY.scale)),
        ("m_Children", Node::Seq(Vec::new())),
        ("m_Father", local_ref(0)),
    ]);
    let mut file = YamlFile::new();
    file.push(1, OBJECT, "GameObject", &object)?;
    file.push(4, TRANSFORM, "Transform", &transform)?;
    let (path, guid) = assets::free_path(project, folder, "Fixed", "prefab");
    let made = assets::native(&path, &guid, OBJECT, file.to_bytes());
    project.assets.insert(guid.clone(), made);
    Ok(reference(&guid))
}

/// An object's parts by class and script, those of a kind in order.
fn parts_by_kind(scene: &Scene, n: usize) -> HashMap<(i32, Option<String>), Vec<i64>> {
    let mut out: HashMap<_, Vec<i64>> = HashMap::new();
    for d in scene.parts(n) {
        let kind = (d.class_id, asset(&d.body, "m_Script"));
        out.entry(kind).or_default().push(d.file_id);
    }
    out
}

/// Puts an object in another's place, with its children and everything that refers to it.
fn replace(scene: &mut Scene, original: usize, replacement: usize) {
    let [from, to] = [original, replacement].map(|n| {
        let o = &scene.objects[n];
        [o.game_object, o.transform]
    });
    let mut stand_ins: HashMap<i64, i64> = from.into_iter().zip(to).collect();
    let mut candidates = parts_by_kind(scene, replacement);
    for (kind, parts) in parts_by_kind(scene, original) {
        let new = candidates.remove(&kind).unwrap_or_default();
        stand_ins.extend(parts.into_iter().zip(new));
    }
    for c in scene.objects[original].children.clone() {
        scene.attach(c, replacement);
    }
    let parent = scene.objects[original].parent.expect("not the root");
    let before = scene.objects[parent].children.iter();
    let before = before.take_while(|&&c| c != original);
    let place = before.filter(|&&c| c != replacement).count();
    scene.remove(original);
    scene.attach(replacement, parent);
    let siblings = &mut scene.objects[parent].children;
    let newest = siblings.pop().expect("just attached");
    siblings.insert(place, newest);
    let removed: HashSet<i64> = scene.objects[original].components.iter().copied().collect();
    for d in scene.docs.iter_mut() {
        // Objects and transforms are written from the tree.
        if !matches!(d.class_id, 1 | 4 | 224) && !removed.contains(&d.file_id) {
            docs::redirect(&mut d.body, &|id| stand_ins.get(&id).copied());
        }
    }
}
