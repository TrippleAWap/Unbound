//! What the materials' shaders say about merging the meshes they are on.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use import::clip_build::{PROPERTY_NAME_BITS, property_name_hash};
use import::yaml::Node;
use renderer::scene::material_queue;
use shaderlab::Pass;

use super::super::docs::material;
use super::animated::NameHash;
use crate::Session;

/// The last render queue that is drawn front to back, where order doesn't show.
const LAST_OPAQUE_QUEUE: i32 = 2500;
const INCLUDED: [&str; 4] = [".cginc", ".hlsl", ".glslinc", ".hlslinc"];

pub(super) struct Shaders<'a> {
    session: &'a Session,
    /// By material: whether it looks the same whichever is drawn first.
    opaque: HashMap<String, bool>,
    /// By shader: the properties it may react to.
    read: HashMap<String, Rc<HashSet<NameHash>>>,
    included: Option<HashSet<NameHash>>,
}

impl<'a> Shaders<'a> {
    pub fn new(session: &'a Session) -> Shaders<'a> {
        Shaders {
            session,
            opaque: HashMap::new(),
            read: HashMap::new(),
            included: None,
        }
    }

    pub fn is_opaque(&mut self, reference: &Node) -> bool {
        let Some(key) = material(Some(reference)) else {
            return false;
        };
        if let Some(&known) = self.opaque.get(&key) {
            return known;
        }
        let is_opaque = self.find_opaque(&key).unwrap_or(false);
        self.opaque.insert(key, is_opaque);
        is_opaque
    }

    /// `None` if its shader isn't in the package or can't be read.
    fn find_opaque(&self, material: &str) -> Option<bool> {
        let m = self.session.avatar().materials.get(material)?;
        let source = self.source(m.shader.as_ref()?)?;
        let source = shaderlab::surface::expand(&source).ok()?;
        let shader = shaderlab::parse(&source).ok()?;
        let sub = shader.subshaders.first()?;
        let reads_screen = |p: &Pass| matches!(p, Pass::Grab { .. });
        let queue = material_queue(sub, Some(m));
        Some(queue <= LAST_OPAQUE_QUEUE && !sub.passes.iter().any(reads_screen))
    }

    /// Whether a curve of this property could change how the material looks.
    pub fn may_read(&mut self, reference: &Node, property: u32) -> bool {
        let shader = material(Some(reference))
            .and_then(|key| self.session.avatar().materials.get(&key)?.shader.clone());
        let Some(shader) = shader else {
            return true;
        };
        let name = property & PROPERTY_NAME_BITS;
        if let Some(read) = self.read.get(&shader) {
            return read.contains(&name) || self.included().contains(&name);
        }
        let Some(source) = self.source(&shader) else {
            return true;
        };
        let read = Rc::new(names_in(&source));
        self.read.insert(shader, read.clone());
        read.contains(&name) || self.included().contains(&name)
    }

    /// Those of all files that shaders of the package may include.
    fn included(&mut self) -> &HashSet<NameHash> {
        let assets = &self.session.project().assets;
        self.included.get_or_insert_with(|| {
            let is_included = |path: &str| INCLUDED.iter().any(|ext| path.ends_with(ext));
            let files = assets.values().filter(|a| is_included(&a.path));
            files
                .filter_map(|a| a.data.as_deref())
                .flat_map(|data| names_in(&String::from_utf8_lossy(data)))
                .collect()
        })
    }

    fn source(&self, shader: &str) -> Option<String> {
        let data = self.session.project().assets.get(shader)?.data.as_deref()?;
        Some(String::from_utf8_lossy(data).into_owned())
    }
}

/// Everything that could be the name of a property.
fn names_in(source: &str) -> HashSet<NameHash> {
    let words = source.split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
    let names: HashSet<&str> = words.filter(|w| !w.is_empty()).collect();
    names.into_iter().map(property_name_hash).collect()
}
