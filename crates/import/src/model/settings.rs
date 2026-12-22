//! A model's import settings, from its `.meta` file.

use std::collections::HashMap;

use super::{BuildOptions, Normals, normals::Weighting};
use crate::math::Vec3;
use crate::yaml::{self, Node};

/// An object in another asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetRef {
    pub guid: String,
    pub file_id: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rig {
    None,
    Legacy,
    Generic,
    Humanoid,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub global_scale: f32,
    /// Scale by the file's unit.
    pub file_scale: bool,
    /// Without [`Self::file_scale`], one of the file's units is a meter; otherwise a centimeter
    /// is.
    pub file_units: bool,
    pub keep_hierarchy: bool,
    pub sort_nodes: bool,
    pub blend_shapes: bool,
    pub visibility: bool,
    pub materials: bool,
    /// Look for materials in the project before using the file's own.
    pub search_materials: bool,
    pub build: BuildOptions,
    /// Materials used in place of the file's own, by name.
    pub remapped_materials: HashMap<String, AssetRef>,
    pub rig: Rig,
    /// The avatar is another model's.
    pub borrowed_avatar: Option<AssetRef>,
    pub human: HumanDescription,
    pub file_ids: FileIds,
}

/// How the local file IDs of the model's objects are made up.
#[derive(Debug, Clone, PartialEq)]
pub enum FileIds {
    /// Hashes of the objects' names.
    Hashed,
    /// Numbers handed out in order and listed in the settings: `(class, name) → ID`.
    Listed(HashMap<(i32, String), i64>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct HumanDescription {
    pub bones: Vec<HumanBone>,
    /// The T-pose, root first; empty when the model's own pose is used.
    pub skeleton: Vec<SkeletonBone>,
    pub arm_twist: f32,
    pub forearm_twist: f32,
    pub upper_leg_twist: f32,
    pub leg_twist: f32,
    pub arm_stretch: f32,
    pub leg_stretch: f32,
    pub feet_spacing: f32,
    pub translations: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HumanBone {
    pub human: String,
    pub bone: String,
    /// Changed muscle range in degrees; `None` uses the defaults.
    pub limit: Option<MuscleRange>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MuscleRange {
    pub min: Vec3,
    pub max: Vec3,
    pub center: Vec3,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SkeletonBone {
    pub name: String,
    pub parent: String,
    pub position: Vec3,
    pub rotation: [f32; 4],
    pub scale: Vec3,
}

impl Default for HumanDescription {
    fn default() -> Self {
        HumanDescription {
            bones: Vec::new(),
            skeleton: Vec::new(),
            arm_twist: 0.5,
            forearm_twist: 0.5,
            upper_leg_twist: 0.5,
            leg_twist: 0.5,
            arm_stretch: 0.05,
            leg_stretch: 0.05,
            feet_spacing: 0.0,
            translations: false,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            global_scale: 1.0,
            file_scale: true,
            file_units: true,
            keep_hierarchy: false,
            sort_nodes: true,
            blend_shapes: true,
            visibility: true,
            materials: true,
            search_materials: false,
            build: BuildOptions::default(),
            remapped_materials: HashMap::new(),
            rig: Rig::Generic,
            borrowed_avatar: None,
            human: HumanDescription::default(),
            file_ids: FileIds::Hashed,
        }
    }
}

impl Settings {
    pub fn from_meta(text: &str) -> Result<Self, String> {
        let root = yaml::parse_mapping(text).map_err(|e| format!(".meta: {e}"))?;
        let Some(importer) = root.get("ModelImporter") else {
            return Ok(Settings::default());
        };
        let mut s = Settings::default();
        let find = |group: &str, key: &str| importer.get(group).and_then(|g| g.get(key));
        let number = |group: &str, key: &str, or: f32| number(find(group, key), or);
        let switch = |group: &str, key: &str, or: bool| number(group, key, or as u8 as f32) != 0.0;
        s.global_scale = number("meshes", "globalScale", 1.0);
        s.file_scale = switch("meshes", "useFileScale", true);
        s.file_units = switch("meshes", "useFileUnits", true);
        s.keep_hierarchy = switch("meshes", "preserveHierarchy", false);
        s.sort_nodes = switch("meshes", "sortHierarchyByName", true);
        s.blend_shapes = switch("meshes", "importBlendShapes", true);
        s.visibility = switch("meshes", "importVisibility", true);
        s.materials = switch("materials", "materialImportMode", true)
            && switch("materials", "importMaterials", true);
        s.search_materials = !switch("materials", "materialLocation", false);
        let normal_mode = |key: &str, or: f32| match number("tangentSpace", key, or) as i32 {
            1 => Normals::Calculate,
            2 => Normals::None,
            _ => Normals::Import,
        };
        let legacy = "legacyComputeAllNormalsFromSmoothingGroupsWhenMeshHasBlendShapes";
        s.build = BuildOptions {
            normals: normal_mode("normalImportMode", 0.0),
            legacy_shape_normals: switch("tangentSpace", legacy, false),
            shape_normals: normal_mode("blendShapeNormalImportMode", 1.0),
            tangents: number("tangentSpace", "tangentImportMode", 3.0) != 2.0,
            smoothing_angle: number("tangentSpace", "normalSmoothAngle", 60.0),
            weighting: match number("tangentSpace", "normalCalculationMode", 4.0) as i32 {
                0 | 1 => Weighting::Equal,
                2 => Weighting::Area,
                3 => Weighting::Angle,
                _ => Weighting::AreaAndAngle,
            },
            max_bones: number("meshes", "maxBonesPerVertex", 4.0) as usize,
            min_weight: number("meshes", "minBoneWeight", 0.001),
        };
        for e in importer.get("externalObjects").map_or(&[][..], Node::items) {
            let first = e.get("first");
            let field = |k| first.and_then(|f| f.get(k)).and_then(Node::as_str);
            if field("type") == Some("UnityEngine:Material")
                && let (Some(name), Some(to)) = (field("name"), asset_ref(e.get("second")))
            {
                s.remapped_materials.insert(name.into(), to);
            }
        }
        s.rig = match importer.get("animationType").and_then(Node::as_i64) {
            Some(0) => Rig::None,
            Some(1) => Rig::Legacy,
            Some(3) => Rig::Humanoid,
            _ => Rig::Generic,
        };
        s.borrowed_avatar = asset_ref(importer.get("lastHumanDescriptionAvatarSource"));
        if let Some(h) = importer.get("humanDescription") {
            s.human = HumanDescription::read(h);
        }
        s.file_ids = FileIds::read(importer);
        Ok(s)
    }

    /// The material used in place of the file's `name`.
    pub fn material(&self, name: &str) -> Option<&AssetRef> {
        self.remapped_materials.get(name)
    }
}

impl FileIds {
    fn read(importer: &Node) -> Self {
        let meshes = importer.get("meshes");
        let generation = meshes.and_then(|m| m.get("fileIdsGeneration"));
        if generation.and_then(Node::as_i64).unwrap_or(1) >= 2 {
            return FileIds::Hashed;
        }
        let mut listed = HashMap::new();
        for e in importer
            .get("internalIDToNameTable")
            .map_or(&[][..], Node::items)
        {
            let Some(Node::Map(key)) = e.get("first") else {
                continue;
            };
            let name = e.get("second").and_then(Node::as_str).unwrap_or_default();
            if let Some((class, id)) = key.first()
                && let (Ok(class), Some(id)) = (class.parse(), id.as_i64())
            {
                listed.entry((class, name.to_owned())).or_insert(id);
            }
        }
        if let Some(Node::Map(names)) = importer.get("fileIDToRecycleName") {
            for (id, name) in names {
                if let (Ok(id), Some(name)) = (id.parse::<i64>(), name.as_str()) {
                    let class = (id / 100_000) as i32;
                    listed.entry((class, name.to_owned())).or_insert(id);
                }
            }
        }
        FileIds::Listed(listed)
    }
}

impl HumanDescription {
    fn read(h: &Node) -> Self {
        let field = |k: &str, or: f32| number(h.get(k), or);
        let name = |n: &Node, k: &str| -> String {
            n.get(k).and_then(Node::as_str).unwrap_or_default().into()
        };
        let bones = h.get("human").map_or(&[][..], Node::items).iter();
        let skeleton = h.get("skeleton").map_or(&[][..], Node::items).iter();
        HumanDescription {
            bones: bones
                .map(|b| HumanBone {
                    human: name(b, "humanName"),
                    bone: name(b, "boneName"),
                    limit: b
                        .get("limit")
                        .filter(|l| number(l.get("modified"), 0.0) != 0.0)
                        .map(|l| MuscleRange {
                            min: vector(l.get("min"), 0.0),
                            max: vector(l.get("max"), 0.0),
                            center: vector(l.get("value"), 0.0),
                        }),
                })
                .collect(),
            skeleton: skeleton
                .map(|b| SkeletonBone {
                    name: name(b, "name"),
                    parent: name(b, "parentName"),
                    position: vector(b.get("position"), 0.0),
                    rotation: {
                        let r = b.get("rotation");
                        let [x, y, z] = vector(r, 0.0);
                        [x, y, z, number(r.and_then(|r| r.get("w")), 1.0)]
                    },
                    scale: vector(b.get("scale"), 1.0),
                })
                .collect(),
            arm_twist: field("armTwist", 0.5),
            forearm_twist: field("foreArmTwist", 0.5),
            upper_leg_twist: field("upperLegTwist", 0.5),
            leg_twist: field("legTwist", 0.5),
            arm_stretch: field("armStretch", 0.05),
            leg_stretch: field("legStretch", 0.05),
            feet_spacing: field("feetSpacing", 0.0),
            translations: field("hasTranslationDoF", 0.0) != 0.0,
        }
    }
}

fn number(n: Option<&Node>, or: f32) -> f32 {
    n.and_then(Node::as_str)
        .and_then(|s| s.parse().ok())
        .unwrap_or(or)
}

fn vector(n: Option<&Node>, or: f32) -> Vec3 {
    ["x", "y", "z"].map(|k| number(n.and_then(|n| n.get(k)), or))
}

fn asset_ref(n: Option<&Node>) -> Option<AssetRef> {
    let n = n?;
    Some(AssetRef {
        guid: n.get("guid")?.as_str()?.into(),
        file_id: n.get("fileID")?.as_i64()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_changes_the_import() {
        let s = Settings::from_meta(
            "fileFormatVersion: 2\nguid: 0123456789abcdef0123456789abcdef\nModelImporter:\n  \
             externalObjects:\n  - first:\n      type: UnityEngine:Material\n      \
             assembly: UnityEngine.CoreModule\n      name: Skin\n    \
             second: {fileID: 2100000, guid: aaaabbbbccccddddaaaabbbbccccdddd, type: 2}\n  \
             meshes:\n    globalScale: 2\n    fileIdsGeneration: 2\n    useFileScale: 0\n  \
             tangentSpace:\n    normalImportMode: 1\n    normalSmoothAngle: 30\n  \
             humanDescription:\n    human:\n    - boneName: Pelvis\n      humanName: Hips\n      \
             limit:\n        min: {x: 0, y: 0, z: -20}\n        modified: 1\n    \
             armTwist: 0.25\n  animationType: 3\n",
        )
        .unwrap();
        assert_eq!((s.global_scale, s.file_scale), (2.0, false));
        assert_eq!(s.build.normals, Normals::Calculate);
        assert_eq!(s.build.smoothing_angle, 30.0);
        assert_eq!(s.material("Skin").unwrap().file_id, 2_100_000);
        assert_eq!(s.rig, Rig::Humanoid);
        assert_eq!(s.file_ids, FileIds::Hashed);
        assert_eq!(s.human.bones[0].bone, "Pelvis");
        assert_eq!(s.human.bones[0].limit.unwrap().min, [0.0, 0.0, -20.0]);
        assert_eq!(s.human.arm_twist, 0.25);
    }

    #[test]
    fn older_files_list_their_ids() {
        let s = Settings::from_meta(
            "ModelImporter:\n  fileIDToRecycleName:\n    100000: Hips\n    4300000: Body\n  \
             meshes:\n    globalScale: 1\n",
        )
        .unwrap();
        let FileIds::Listed(ids) = s.file_ids else {
            panic!("hashed");
        };
        assert_eq!(ids[&(1, "Hips".into())], 100_000);
        assert_eq!(ids[&(43, "Body".into())], 4_300_000);
    }
}
