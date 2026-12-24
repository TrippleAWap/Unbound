//! Components left for the package they come from, when the user has it: its own code runs on
//! the avatar next, so they pass through here as scripts nobody knows.

use import::project::Project;
use import::yaml::Node;

use super::docs::{Docs, asset};
use super::scene::Scene;
use super::{fury, modular};

/// A Unity package whose components are applied here when the user doesn't have it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Package {
    ModularAvatar,
    VrcFury,
}

impl Package {
    pub const ALL: [Package; 2] = [Package::ModularAvatar, Package::VrcFury];

    /// As in the package's `package.json`.
    pub fn id(self) -> &'static str {
        match self {
            Package::ModularAvatar => "nadena.dev.modular-avatar",
            Package::VrcFury => "com.vrcfury.vrcfury",
        }
    }

    /// Says that only the package itself can do `what`.
    pub(super) fn needed_for(self, what: &str) -> String {
        format!("{what} needs {} in your tool folders", self.id())
    }

    fn owns(self, script: &str) -> bool {
        match self {
            Package::ModularAvatar => modular::is_component(script),
            Package::VrcFury => fury::is_component(script),
        }
    }

    /// The packages `prefab` has components of.
    pub fn used_by(project: &Project, prefab: &str) -> Result<Vec<Package>, String> {
        let guid = project.guid_of(prefab).ok_or("prefab not in package")?;
        let scene = Scene::load(project, guid)?;
        let scripts: Vec<String> = scene
            .components()
            .filter_map(|(_, d)| asset(&d.body, "m_Script"))
            .collect();
        let is_used = |p: &Package| scripts.iter().any(|s| p.owns(s));
        Ok(Self::ALL.into_iter().filter(is_used).collect())
    }
}

/// Backwards, a GUID is another one: nobody's, and easy to turn back.
fn turn_script(body: &mut Node) {
    if let Some(guid) = asset(body, "m_Script")
        && let Some(script) = body.get_mut("m_Script")
    {
        script.set("guid", Node::Scalar(guid.chars().rev().collect()));
    }
}

pub(super) fn hide(scene: &mut Scene, packages: &[Package]) {
    for d in scene.docs.iter_mut() {
        let script = asset(&d.body, "m_Script");
        if script.is_some_and(|s| packages.iter().any(|p| p.owns(&s))) {
            turn_script(&mut d.body);
        }
    }
}

pub(super) fn show(project: &mut Project, guid: &str, packages: &[Package]) -> Result<(), String> {
    if packages.is_empty() {
        return Ok(());
    }
    let mut docs = Docs::load(project, guid)?;
    for d in docs.iter_mut() {
        let was = asset(&d.body, "m_Script").map(|s| s.chars().rev().collect::<String>());
        if was.is_some_and(|s| packages.iter().any(|p| p.owns(&s))) {
            turn_script(&mut d.body);
        }
    }
    docs.save(project, guid)
}
