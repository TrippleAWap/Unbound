//! What the avatar's animations do to its objects and renderers. Names are kept as the hashes
//! that Unity finds things by: a clip can have other names than the avatar, with the same hash.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use import::clip_build::{PROPERTY_NAME_BITS, RendererValue, crc32, property_name_hash};
use import::project::Project;

use super::super::animators::Animators;
use super::super::clip_text;
use super::super::cutting::SKINNED_MESH;
use super::materials::in_reachable_files;

const GAME_OBJECT: i32 = 1;
const ACTIVE: &str = "m_IsActive";
const MATERIALS: &str = "m_Materials.";

/// Every clip that animates something, and the hash of the keyframes it does that with. Two things
/// with equal timelines always change together.
pub(super) type Timeline = BTreeSet<(String, u64)>;

pub(super) type NameHash = u32;

#[derive(Default)]
pub(super) struct OfRenderer {
    pub values: BTreeMap<RendererValue, Timeline>,
    /// Everything else, such as whether it is on.
    pub settings: BTreeMap<String, Timeline>,
    pub swaps_materials: bool,
}

#[derive(Default)]
pub(super) struct Animated {
    active: HashMap<NameHash, Timeline>,
    renderers: HashMap<NameHash, OfRenderer>,
    /// The names of all material properties, whatever renders with them.
    properties: HashSet<NameHash>,
}

impl Animated {
    /// `played_by_objects`: the GUIDs of what objects inside the avatar play by themselves. Their
    /// renderers are left as they are, so only the material properties matter.
    pub fn read(
        animators: &mut Animators,
        project: &Project,
        played_by_objects: &[&str],
    ) -> Result<Animated, String> {
        let mut all = Animated {
            properties: in_reachable_files(project, played_by_objects, &properties_in)
                .into_iter()
                .collect(),
            ..Animated::default()
        };
        animators.visit_curves(project, &mut |a| {
            let path = name_hash(a.path);
            all.properties.extend(property_set_by(a.attribute));
            let timeline = if a.class_id == GAME_OBJECT && a.attribute == ACTIVE {
                all.active.entry(path).or_default()
            } else if a.class_id == SKINNED_MESH {
                let r = all.renderers.entry(path).or_default();
                r.swaps_materials |= a.attribute.starts_with(MATERIALS);
                match RendererValue::set_by(a.attribute) {
                    Some(value) => r.values.entry(value).or_default(),
                    None => r.settings.entry(a.attribute.to_string()).or_default(),
                }
            } else {
                return;
            };
            timeline.insert((a.clip.to_string(), a.keys));
        })?;
        Ok(all)
    }

    /// When an object's own switch is thrown, if it ever is.
    pub fn switches(&self, path: &str) -> Option<&Timeline> {
        self.active.get(&name_hash(path))
    }

    pub fn renderer(&self, path: &str) -> Option<&OfRenderer> {
        self.renderers.get(&name_hash(path))
    }

    pub fn is_property_animated(&self, name: &str) -> bool {
        self.properties.contains(&property_name_hash(name))
    }

    pub fn shape(&self, path: &str, shape: &str) -> Option<&Timeline> {
        self.renderer(path)?
            .values
            .get(&RendererValue::Shape(name_hash(shape)))
    }
}

fn property_set_by(attribute: &str) -> Option<NameHash> {
    match RendererValue::set_by(attribute)? {
        RendererValue::Property(hash) => Some(hash & PROPERTY_NAME_BITS),
        RendererValue::Shape(_) => None,
    }
}

fn properties_in(_guid: &str, text: &str) -> Vec<NameHash> {
    let attributes = clip_text::curves(text).filter_map(|c| c.attribute);
    attributes.filter_map(|a| property_set_by(&a)).collect()
}

pub(super) fn name_hash(name: &str) -> NameHash {
    crc32(name.as_bytes())
}
