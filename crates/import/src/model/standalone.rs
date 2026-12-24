//! A model file on disk as a project with one avatar: what one would set up by hand in Unity
//! after dropping the file in (descriptor, face, eyes, swaying hair).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path};

use builder::typetrees::TypeTrees;
use unity_assets::typehash::Md4;

use super::assets::{self, Imported, Source};
use super::character::{Character, Spring};
use super::face::{self, Faces};
use super::settings::{HumanDescription, Rig, Settings};
use super::{Files, Model, Texture, TextureRef, Transform, avatar, fbx, gltf, ids, pmx};
use crate::flatten::native_asset;
use crate::math::{Quat, Vec3, add, qconj, qmul, qrotate, scale};
use crate::project::Project;
use crate::sdk::{self, PHYSBONE, SDK_BASE, SDK3A};
use crate::yaml::Node as Yaml;
use crate::yaml_edit::{YamlFile, flag, float, local_ref, map_of, text, vector};

/// Extensions of the model files [`open`] reads.
pub const EXTENSIONS: [&str; 5] = ["fbx", "glb", "gltf", "pmx", "vrm"];

const PREFAB_ID: i64 = 100_100_000;

/// `VRCAvatarDescriptor.AnimLayerType` values.
const BASE: i32 = 0;
const ADDITIVE: i32 = 2;
const GESTURE: i32 = 3;
const ACTION: i32 = 4;
const FX: i32 = 5;
const SPECIAL_LAYERS: [i32; 3] = [6, 7, 8];

fn extension(path: &Path) -> String {
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    extension.to_ascii_lowercase()
}

/// Whether [`open`] reads this file.
pub fn is_model_file(path: &Path) -> bool {
    EXTENSIONS.contains(&extension(path).as_str())
}

/// Reads a model file into a project whose only prefab is an avatar made of it.
pub fn open(path: &Path) -> Result<Project, String> {
    let shown = path.display();
    let data = std::fs::read(path).map_err(|e| format!("{shown}: {e}"))?;
    let meta = {
        let mut name = path.as_os_str().to_owned();
        name.push(".meta");
        std::fs::read_to_string(name).ok()
    };
    let beside = path.parent().unwrap_or(Path::new(""));
    let files = |relative: &str| read_beside(beside, relative);
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    build(&file, &data, meta.as_deref(), &files)
}

/// A file in or below `folder`; a model must not name files anywhere else.
fn read_beside(folder: &Path, relative: &str) -> Option<Vec<u8>> {
    const LARGEST: u64 = 1 << 30;
    let relative = Path::new(relative);
    let stays_inside = relative
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    let path = folder.join(relative);
    let is_readable = stays_inside && path.metadata().is_ok_and(|m| m.len() <= LARGEST);
    is_readable.then(|| std::fs::read(path).ok())?
}

/// The project of the model file `file`.
fn build(file: &str, data: &[u8], meta: Option<&str>, files: &Files) -> Result<Project, String> {
    let name = assets::stem(file);
    let mut settings = match meta {
        Some(text) => Settings::from_meta(text)?,
        None => Settings::default(),
    };
    // They belong to a Unity project that isn't here.
    settings.remapped_materials.clear();
    settings.borrowed_avatar = None;
    let mut model = match extension(Path::new(file)).as_str() {
        "fbx" => fbx::read(data, &settings)?,
        "glb" | "gltf" | "vrm" => gltf::read(data, files)?,
        "pmx" => pmx::read(data)?,
        other => return Err(format!("{file}: .{other} files are not models")),
    };
    model.nodes[0].name = name.to_owned();
    load_textures(&mut model, files);
    choose_rig(&mut model, &mut settings);
    let faces = face::prepare(&mut model);

    let path = format!("Assets/{name}/{file}");
    let guid = guid_for(&["model", file]);
    let mut project = Project::from_assets(BTreeMap::new());
    let mut imported = assets::convert(&Source {
        project: &project,
        model: &model,
        settings: &settings,
        path: &path,
        guid: &guid,
    });
    let mut prefab = Prefab::new(&model, &settings, &mut imported, project.trees());
    prefab.add_descriptor(&faces)?;
    if let Some(c) = &model.character {
        prefab.add_springs(c)?;
    }
    let mut out = YamlFile::new();
    for d in &imported.objects {
        out.push(d.class_id, d.file_id, &d.type_name, &d.body)?;
    }
    let prefab = native_asset(
        format!("Assets/{name}/{name}.prefab"),
        &guid_for(&["prefab", file]),
        PREFAB_ID,
        out.to_bytes(),
    );
    project.assets.extend(imported.assets);
    project.assets.insert(guid_for(&["prefab", file]), prefab);
    project.warnings = imported.warnings;
    Ok(project)
}

/// Playable layers that all play VRChat's own controllers.
fn default_layers(types: &[i32]) -> Yaml {
    let layer = |ty: &i32| {
        map_of([
            ("isEnabled", flag(false)),
            ("type", text(ty)),
            ("animatorController", local_ref(0)),
            ("mask", local_ref(0)),
            ("isDefault", flag(true)),
        ])
    };
    Yaml::Seq(types.iter().map(layer).collect())
}

/// The same for the same file every time, so that saved edits find what they changed.
fn guid_for(parts: &[&str]) -> String {
    let mut h = Md4::new();
    for part in ["unbound-standalone"].iter().chain(parts) {
        h.update(part.as_bytes());
        h.update(&[0]);
    }
    h.finish().iter().map(|b| format!("{b:02x}")).collect()
}

/// Takes the pictures a model names into it.
fn load_textures(model: &mut Model, files: &Files) {
    let mut loaded: HashMap<String, Option<usize>> = HashMap::new();
    let mut missing = Vec::new();
    let textures = &mut model.textures;
    let mut take = |r: &mut Option<TextureRef>| {
        let Some(TextureRef::File(name)) = r else {
            return;
        };
        let at = *loaded.entry(name.clone()).or_insert_with(|| {
            let Some(data) = find_texture(name, files) else {
                missing.push(name.clone());
                return None;
            };
            textures.push(Texture {
                name: assets::stem(name).to_owned(),
                extension: picture_extension(name, &data),
                data,
            });
            Some(textures.len() - 1)
        });
        *r = at.map(TextureRef::Embedded);
    };
    for m in &mut model.materials {
        for r in [
            &mut m.main_texture,
            &mut m.normal_texture,
            &mut m.emission_texture,
        ] {
            take(r);
        }
        if let Some(t) = &mut m.toon {
            for r in [&mut t.shade_texture, &mut t.outline_texture, &mut t.sphere] {
                take(r);
            }
        }
    }
    let warnings = missing
        .iter()
        .map(|name| format!("the picture {name} is missing"));
    model.warnings.extend(warnings);
}

/// Files move after the model is made, so usual places are tried after the named one.
fn find_texture(name: &str, files: &Files) -> Option<Vec<u8>> {
    let name = name.replace('\\', "/");
    let file = name.rsplit('/').next().unwrap_or(&name);
    let folders = ["", "textures/", "Textures/", "texture/", "tex/"];
    files(&name).or_else(|| folders.iter().find_map(|f| files(&format!("{f}{file}"))))
}

/// MikuMikuDance gives some pictures extensions of its own.
fn picture_extension(name: &str, data: &[u8]) -> String {
    let own = Path::new(name).extension().unwrap_or_default();
    match data {
        [0x89, b'P', b'N', b'G', ..] => "png".into(),
        [0xff, 0xd8, ..] => "jpg".into(),
        [b'B', b'M', ..] => "bmp".into(),
        _ => own.to_string_lossy().to_ascii_lowercase(),
    }
}

/// Makes the model a humanoid when it has the bones for it.
fn choose_rig(model: &mut Model, settings: &mut Settings) {
    if settings.rig == Rig::Humanoid && !settings.human.bones.is_empty() {
        return;
    }
    let told = model.character.as_ref().map(|c| HumanDescription {
        bones: c.bones.clone(),
        ..HumanDescription::default()
    });
    let fits = |d: &HumanDescription| avatar::build(model, Some(d)).map(|_| ());
    let told = told.filter(|d| fits(d).is_ok());
    let human = match told {
        Some(d) => Ok(d),
        None => avatar::describe(model).and_then(|d| fits(&d).map(|()| d)),
    };
    match human {
        Ok(human) => {
            settings.rig = Rig::Humanoid;
            settings.human = human;
        }
        Err(e) => {
            settings.rig = Rig::Generic;
            let warning = format!("the avatar is not a humanoid, so it won't walk or gesture: {e}");
            model.warnings.push(warning);
        }
    }
}

/// The objects of the model's prefab, while components are added to them.
struct Prefab<'a> {
    model: &'a Model,
    settings: &'a Settings,
    trees: &'a TypeTrees,
    imported: &'a mut Imported,
    /// Per node: where its GameObject is among the objects.
    at: Vec<usize>,
    taken: HashSet<i64>,
    /// Per node, relative to the root.
    world: Vec<Transform>,
}

impl<'a> Prefab<'a> {
    fn new(
        model: &'a Model,
        settings: &'a Settings,
        imported: &'a mut Imported,
        trees: &'a TypeTrees,
    ) -> Self {
        const GAME_OBJECT: i32 = 1;
        let objects = &imported.objects;
        let at = (0..objects.len()).filter(|&i| objects[i].class_id == GAME_OBJECT);
        let rest: Vec<Transform> = model.nodes.iter().map(|n| n.local).collect();
        Prefab {
            at: at.collect(),
            taken: objects.iter().map(|d| d.file_id).collect(),
            world: model.from_root(&rest),
            model,
            settings,
            trees,
            imported,
        }
    }

    /// The ID of the component of a class that the model file gave a node.
    fn part(&self, node: usize, class_id: i32) -> i64 {
        let next = self.at.get(node + 1).copied();
        let end = next.unwrap_or(self.imported.objects.len());
        let own = &self.imported.objects[self.at[node]..end];
        own.iter()
            .find(|d| d.class_id == class_id)
            .map_or(0, |d| d.file_id)
    }

    fn transform(&self, node: usize) -> Yaml {
        const TRANSFORM: i32 = 4;
        local_ref(self.part(node, TRANSFORM))
    }

    /// The renderer that shows a mesh.
    fn renderer(&self, mesh: usize) -> Yaml {
        const SKINNED_MESH_RENDERER: i32 = 137;
        let node = self.model.nodes.iter().position(|n| n.mesh == Some(mesh));
        local_ref(node.map_or(0, |n| self.part(n, SKINNED_MESH_RENDERER)))
    }

    /// Adds a script component to a node. Fields that are not given keep their defaults.
    fn add<const N: usize>(
        &mut self,
        node: usize,
        class: &str,
        assembly: &str,
        fields: [(&str, Yaml); N],
    ) -> Result<i64, String> {
        const MONO_BEHAVIOUR: i32 = 114;
        let object = self.imported.objects[self.at[node]].file_id;
        let mut body = sdk::component(self.trees, class, assembly, object)?;
        for (k, v) in fields {
            body.set(k, v);
        }
        let mut id = ids::component_id(&self.model.path(node), class);
        while id == 0 || !self.taken.insert(id) {
            id = id.wrapping_add(1);
        }
        self.imported.objects.push(crate::yaml::Document {
            class_id: MONO_BEHAVIOUR,
            file_id: id,
            stripped: false,
            type_name: "MonoBehaviour".into(),
            body,
        });
        let object = &mut self.imported.objects[self.at[node]].body;
        object
            .entry("m_Component")
            .items_mut()
            .push(map_of([("component", local_ref(id))]));
        Ok(id)
    }

    /// The playable layers VRChat gives such an avatar.
    fn base_layers(&self) -> &'static [i32] {
        const HUMANOID: [i32; 5] = [BASE, ADDITIVE, GESTURE, ACTION, FX];
        const GENERIC: [i32; 3] = [BASE, ACTION, FX];
        match self.settings.rig {
            Rig::Humanoid => &HUMANOID,
            _ => &GENERIC,
        }
    }

    fn human_bone(&self, name: &str) -> Option<usize> {
        let bones = self.settings.human.bones.iter();
        let bone = bones.filter(|b| b.human == name).map(|b| &b.bone).next()?;
        self.model.nodes.iter().position(|n| n.name == *bone)
    }

    /// Between the eyes, relative to the root.
    fn view(&self) -> Vec3 {
        const IN_FRONT_OF_EYES: Vec3 = [0.0, 0.0, 0.05];
        const FROM_HEAD: Vec3 = [0.0, 0.07, 0.08];
        let place = |bone: &str| self.human_bone(bone).map(|n| self.world[n]);
        let told = self.model.character.as_ref().and_then(|c| c.view);
        if let (Some(view), Some(head)) = (told, place("Head")) {
            return add(head.position, qrotate(head.rotation, view));
        }
        if let (Some(l), Some(r)) = (place("LeftEye"), place("RightEye")) {
            let middle = scale(add(l.position, r.position), 0.5);
            return add(middle, IN_FRONT_OF_EYES);
        }
        match place("Head") {
            Some(head) => add(head.position, FROM_HEAD),
            None => [0.0, 1.6, 0.2],
        }
    }

    fn add_descriptor(&mut self, faces: &Faces) -> Result<(), String> {
        const VISEME_BLEND_SHAPES: i32 = 3;
        let id = self.add(
            0,
            "VRCAvatarDescriptor",
            SDK3A,
            [
                ("ViewPosition", point(self.view())),
                ("baseAnimationLayers", default_layers(self.base_layers())),
                ("specialAnimationLayers", default_layers(&SPECIAL_LAYERS)),
            ],
        )?;
        self.add(0, "PipelineManager", SDK_BASE, [])?;
        let mut fields = Vec::new();
        if let Some((mesh, shapes)) = &faces.mouth {
            fields.push(("lipSync", text(VISEME_BLEND_SHAPES)));
            fields.push(("VisemeSkinnedMesh", self.renderer(*mesh)));
            let shapes = shapes.iter().map(text).collect();
            fields.push(("VisemeBlendShapes", Yaml::Seq(shapes)));
        }
        if let Some(settings) = self.eye_look(faces) {
            fields.push(("enableEyeLook", flag(true)));
            fields.push(("customEyeLookSettings", settings));
        }
        let mut objects = self.imported.objects.iter_mut();
        let descriptor = objects.find(|d| d.file_id == id).expect("just added");
        for (k, v) in fields {
            descriptor.body.set(k, v);
        }
        Ok(())
    }

    /// How the eyes move and blink; `None` for a face that can do neither.
    fn eye_look(&self, faces: &Faces) -> Option<Yaml> {
        const BLEND_SHAPES: i32 = 2;
        const UP: f32 = -12.0;
        const SIDEWAYS: f32 = 16.0;
        const X: Vec3 = [1.0, 0.0, 0.0];
        const Y: Vec3 = [0.0, 1.0, 0.0];
        let eyes = ["LeftEye", "RightEye"].map(|e| self.human_bone(e));
        if eyes == [None, None] && faces.eyelids.is_none() {
            return None;
        }
        let look = |axis: Vec3, degrees: f32| {
            let [left, right] = eyes.map(|e| vector(&self.turned(e, axis, degrees)));
            map_of([("linked", flag(true)), ("left", left), ("right", right)])
        };
        let [left, right] = eyes.map(|e| e.map_or_else(|| local_ref(0), |e| self.transform(e)));
        let mut out = map_of([
            (
                "eyeMovement",
                map_of([("confidence", float(0.5)), ("excitement", float(0.5))]),
            ),
            ("leftEye", left),
            ("rightEye", right),
            ("eyesLookingStraight", look(X, 0.0)),
            ("eyesLookingUp", look(X, UP)),
            ("eyesLookingDown", look(X, -UP)),
            ("eyesLookingLeft", look(Y, -SIDEWAYS)),
            ("eyesLookingRight", look(Y, SIDEWAYS)),
        ]);
        if let Some((mesh, shapes)) = faces.eyelids {
            out.set("eyelidType", text(BLEND_SHAPES));
            out.set("eyelidsSkinnedMesh", self.renderer(mesh));
            let shape = |s: Option<usize>| match s {
                Some(s) => text(s),
                None => text(-1),
            };
            out.set("eyelidsBlendshapes", Yaml::Seq(shapes.map(shape).into()));
        }
        Some(out)
    }

    /// A node's local rotation after turning it around an axis of the root.
    fn turned(&self, node: Option<usize>, axis: Vec3, degrees: f32) -> Quat {
        let Some(node) = node else {
            return Transform::IDENTITY.rotation;
        };
        let (sin, cos) = (degrees.to_radians() / 2.0).sin_cos();
        let [x, y, z] = scale(axis, sin);
        let parent = self.model.nodes[node].parent.unwrap_or(0);
        let back = qconj(self.world[parent].rotation);
        qmul(back, qmul([x, y, z, cos], self.world[node].rotation))
    }

    fn add_springs(&mut self, c: &Character) -> Result<(), String> {
        const CAPSULE: i32 = 1;
        let mut colliders = Vec::with_capacity(c.colliders.len());
        for collider in &c.colliders {
            let (middle, height, rotation) = collider.capsule();
            let mut fields = [
                ("shapeType", text(0)),
                ("radius", float(collider.radius)),
                ("height", float(height)),
                ("position", point(middle)),
                ("rotation", vector(&rotation)),
            ];
            if height > 0.0 {
                fields[0].1 = text(CAPSULE);
            }
            colliders.push(self.add(collider.node, "VRCPhysBoneCollider", PHYSBONE, fields)?);
        }
        for s in outermost(self.model, &c.springs) {
            let used = s.colliders.iter().map(|&i| local_ref(colliders[i]));
            let fields = [
                ("pull", float(s.pull)),
                ("spring", float(s.momentum)),
                ("stiffness", float(0.0)),
                ("gravity", float(s.gravity)),
                ("radius", float(s.radius)),
                ("colliders", Yaml::Seq(used.collect())),
                ("endpointPosition", point(self.end_of(s.root))),
            ];
            self.add(s.root, "VRCPhysBone", PHYSBONE, fields)?;
        }
        Ok(())
    }

    /// A bone without children only sways with an end to swing.
    fn end_of(&self, root: usize) -> Vec3 {
        const LENGTH: f32 = 0.07;
        let node = &self.model.nodes[root];
        if !node.children.is_empty() {
            return [0.0; 3];
        }
        let away = qrotate(qconj(node.local.rotation), node.local.position);
        scale(crate::math::normalize(away), LENGTH)
    }
}

/// The springs whose root no other one moves already.
fn outermost<'s>(model: &Model, springs: &'s [Spring]) -> Vec<&'s Spring> {
    let roots: HashSet<usize> = springs.iter().map(|s| s.root).collect();
    let mut seen = HashSet::new();
    let hangs_from_another = |root: usize| {
        let mut above = model.nodes[root].parent;
        while let Some(n) = above {
            if roots.contains(&n) {
                return true;
            }
            above = model.nodes[n].parent;
        }
        false
    };
    springs
        .iter()
        .filter(|s| !hangs_from_another(s.root) && seen.insert(s.root))
        .collect()
}

fn point(v: Vec3) -> Yaml {
    vector(&v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::humanoid::Humanoid;
    use crate::model::reposed::reposed;
    use crate::yaml::Document;

    /// A stick figure with a face, one swaying lock of hair and a picture beside the file.
    fn figure() -> Vec<u8> {
        const BONES: [(&str, &str, [f32; 3]); 18] = [
            ("hips", "", [0.0, 1.0, 0.0]),
            ("spine", "hips", [0.0, 0.2, 0.0]),
            ("neck", "spine", [0.0, 0.3, 0.0]),
            ("head", "neck", [0.0, 0.1, 0.0]),
            ("leftEye", "head", [0.03, 0.1, 0.05]),
            ("rightEye", "head", [-0.03, 0.1, 0.05]),
            ("leftUpperArm", "spine", [0.2, 0.25, 0.0]),
            ("leftLowerArm", "leftUpperArm", [0.3, 0.0, 0.0]),
            ("leftHand", "leftLowerArm", [0.3, 0.0, 0.0]),
            ("rightUpperArm", "spine", [-0.2, 0.25, 0.0]),
            ("rightLowerArm", "rightUpperArm", [-0.3, 0.0, 0.0]),
            ("rightHand", "rightLowerArm", [-0.3, 0.0, 0.0]),
            ("leftUpperLeg", "hips", [0.1, 0.0, 0.0]),
            ("leftLowerLeg", "leftUpperLeg", [0.0, -0.5, 0.0]),
            ("leftFoot", "leftLowerLeg", [0.0, -0.4, 0.0]),
            ("rightUpperLeg", "hips", [-0.1, 0.0, 0.0]),
            ("rightLowerLeg", "rightUpperLeg", [0.0, -0.5, 0.0]),
            ("rightFoot", "rightLowerLeg", [0.0, -0.4, 0.0]),
        ];
        let place = |name: &str| BONES.iter().position(|b| b.0 == name).unwrap();
        let hair = BONES.len();
        let mut nodes: Vec<_> = BONES
            .iter()
            .map(|(name, _, at)| {
                let below = BONES.iter().enumerate().filter(|(_, b)| b.1 == *name);
                let mut children: Vec<usize> = below.map(|(i, _)| i).collect();
                if *name == "head" {
                    children.push(hair);
                }
                serde_json::json!({"name": name, "translation": at, "children": children})
            })
            .collect();
        nodes.push(serde_json::json!({"name": "hair", "translation": [0, 0.1, -0.1]}));
        nodes.push(serde_json::json!({"name": "Face", "mesh": 0}));
        let bones: serde_json::Map<_, _> = BONES
            .iter()
            .map(|b| (b.0.to_owned(), serde_json::json!({"node": place(b.0)})))
            .collect();
        let face_node = hair + 1;
        let shape = |i: usize| serde_json::json!({"morphTargetBinds": [{"node": face_node, "index": i, "weight": 1}]});
        let json = serde_json::json!({
            "asset": {"version": "2.0"},
            "scenes": [{"nodes": [0, face_node]}],
            "nodes": nodes,
            "materials": [{"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}},
                "extensions": {"VRMC_materials_mtoon": {}}}],
            "textures": [{"source": 0}],
            "images": [{"uri": "skin.png"}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "material": 0,
                "targets": [{"POSITION": 0}, {"POSITION": 0}]}],
                "extras": {"targetNames": ["mouth", "lids"]}}],
            "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}],
            "bufferViews": [{"buffer": 0, "byteLength": 36}],
            "buffers": [{"uri": "points.bin", "byteLength": 36}],
            "extensions": {
                "VRMC_vrm": {
                    "humanoid": {"humanBones": bones},
                    "expressions": {"preset": {"aa": shape(0), "blink": shape(1)}},
                    "lookAt": {"offsetFromHeadBone": [0, 0.1, 0.08]},
                },
                "VRMC_springBone": {
                    "colliders": [{"node": place("head"),
                        "shape": {"sphere": {"offset": [0, 0.1, 0], "radius": 0.1}}}],
                    "colliderGroups": [{"colliders": [0]}],
                    "springs": [{"joints": [{"node": hair, "hitRadius": 0.02}],
                        "colliderGroups": [0]}],
                },
            },
        });
        json.to_string().into_bytes()
    }

    fn beside(name: &str) -> Option<Vec<u8>> {
        let points = [0.0f32, 1.5, 0.0, 0.1, 1.5, 0.0, 0.0, 1.6, 0.0];
        match name {
            "points.bin" => Some(points.iter().flat_map(|f| f.to_le_bytes()).collect()),
            "skin.png" => Some(b"\x89PNG".to_vec()),
            _ => None,
        }
    }

    fn scripts(p: &mut Project, documents: &[Document], class: &str) -> Vec<Document> {
        let script = sdk::script_ref(p.trees(), class, "").unwrap();
        let wanted = script.get("fileID").and_then(Yaml::as_i64);
        let of_class = |d: &&Document| {
            let script = d.body.get("m_Script").and_then(|s| s.get("fileID"));
            script.is_some_and(|s| s.as_i64() == wanted)
        };
        documents.iter().filter(of_class).cloned().collect()
    }

    #[test]
    fn a_character_file_becomes_an_avatar() {
        let mut p = build("Stick.vrm", &figure(), None, &beside).unwrap();
        assert_eq!(p.warnings, Vec::<String>::new());
        let guid = p.guid_of("Assets/Stick/Stick.prefab").unwrap().to_owned();
        let documents = p.documents(&guid).unwrap().unwrap();
        let [descriptor] = &scripts(&mut p, &documents, "VRCAvatarDescriptor")[..] else {
            panic!("one descriptor");
        };
        let body = &descriptor.body;
        let number =
            |n: Option<&Yaml>| -> f64 { n.and_then(Yaml::as_str).unwrap().parse().unwrap() };
        let view = body.get("ViewPosition").unwrap();
        assert!((number(view.get("y")) - 1.7).abs() < 1e-4);
        assert!((number(view.get("z")) - 0.08).abs() < 1e-4);
        assert_eq!(number(body.get("lipSync")), 3.0);
        let layers = |list: &str| -> Vec<f64> {
            let layers = body.get(list).unwrap().items();
            layers.iter().map(|l| number(l.get("type"))).collect()
        };
        assert_eq!(layers("baseAnimationLayers"), [0.0, 2.0, 3.0, 4.0, 5.0]);
        assert_eq!(layers("specialAnimationLayers"), [6.0, 7.0, 8.0]);
        let mouth = body.get("VisemeBlendShapes").unwrap().items();
        assert_eq!(mouth[10].as_str(), Some("mouth"));
        let eyes = body.get("customEyeLookSettings").unwrap();
        let lids = eyes.get("eyelidsBlendshapes").unwrap().items();
        let lids: Vec<f64> = lids.iter().map(|n| number(Some(n))).collect();
        assert_eq!(lids, [1.0, -1.0, -1.0]);
        assert_eq!(scripts(&mut p, &documents, "PipelineManager").len(), 1);

        let [hair] = &scripts(&mut p, &documents, "VRCPhysBone")[..] else {
            panic!("one PhysBone");
        };
        let [collider] = &scripts(&mut p, &documents, "VRCPhysBoneCollider")[..] else {
            panic!("one collider");
        };
        let used = &hair.body.get("colliders").unwrap().items()[0];
        let used = used.get("fileID").and_then(Yaml::as_i64);
        assert_eq!(used, Some(collider.file_id));

        for file in [
            "skin.png",
            "StickAvatar.asset",
            "Face.asset",
            "material 0.mat",
        ] {
            let path = format!("Assets/Stick/Stick/{file}");
            assert!(p.guid_of(&path).is_some(), "{path}");
        }
        assert!(p.guid_of("Assets/Unbound/Toon/Toon.shader").is_some());
    }

    fn assert_close(a: &Yaml, b: &Yaml, at: &str) {
        match (a, b) {
            (Yaml::Map(a), Yaml::Map(b)) => {
                assert_eq!(a.len(), b.len(), "{at}");
                for ((name, a), (other, b)) in a.iter().zip(b) {
                    assert_eq!(name, other, "{at}");
                    assert_close(a, b, &format!("{at}.{name}"));
                }
            }
            (Yaml::Seq(a), Yaml::Seq(b)) => {
                assert_eq!(a.len(), b.len(), "{at}");
                for (i, (a, b)) in a.iter().zip(b).enumerate() {
                    assert_close(a, b, &format!("{at}[{i}]"));
                }
            }
            (Yaml::Scalar(a), Yaml::Scalar(b)) if a != b => {
                let [a, b] = [a, b].map(|v| v.parse::<f32>().unwrap());
                assert!((a - b).abs() < 1e-5, "{at}: {a} {b}");
            }
            (Yaml::Scalar(_), Yaml::Scalar(_)) => {}
            _ => panic!("{at}: different kinds"),
        }
    }

    #[test]
    fn a_humanoid_with_moved_bones_is_rebuilt() {
        let mut p = build("Stick.vrm", &figure(), None, &beside).unwrap();
        let guid = p.guid_of("Assets/Stick/Stick/StickAvatar.asset").unwrap();
        let guid = guid.to_owned();
        let mut written = p.documents(&guid).unwrap().unwrap()[0].body.clone();
        let Yaml::Map(fields) = &mut written else {
            panic!("an Avatar has fields");
        };
        fields.retain(|(name, _)| name != "m_HumanDescription");
        let objects = p.objects(&guid).unwrap();
        let avatar = objects[0].value.clone().unwrap();

        let same = reposed(&avatar, &HashMap::new()).unwrap();
        assert_close(&same, &written, "Avatar");

        let hips = Humanoid::from_value(&avatar).unwrap().bones[0].clone();
        let hips = hips.unwrap();
        let mut lower = hips.local_position.unwrap();
        lower[1] -= 0.1;
        let moved = HashMap::from([(hips.path, lower)]);
        let moved = reposed(&avatar, &moved).unwrap();
        let scale = |avatar: &Yaml| {
            let human = avatar.get("m_Avatar").unwrap().get("m_Human").unwrap();
            let scale = human.get("data").unwrap().get("m_Scale").unwrap();
            scale.as_str().unwrap().parse::<f32>().unwrap()
        };
        assert!((scale(&written) - scale(&moved) - 0.1).abs() < 1e-5);
    }

    #[test]
    fn files_elsewhere_are_not_read() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        assert!(read_beside(&folder, "lib.rs").is_some());
        assert!(read_beside(&folder, "../Cargo.toml").is_none());
        let absolute = folder.join("lib.rs");
        assert!(read_beside(&folder, &absolute.to_string_lossy()).is_none());
    }
}
