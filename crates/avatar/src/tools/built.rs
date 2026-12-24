//! The avatar as a build makes it, for the previews.

use std::path::Path;

use import::avatar::Renderer;
use import::project::Project;
use import::unitypackage::PackageAsset;

use super::apply;
use crate::bundle::{Dirs, apply_tools};
use crate::session::{Changes, Session, drawn_alike, is_animation};

/// An avatar with its tools applied.
pub struct Built {
    pub session: Session,
    /// What the tools left out.
    pub notes: Vec<String>,
}

/// Opens `prefab` with its tools applied. `None` if a build changes nothing about it.
pub fn as_built(
    project: &Project,
    package: &Path,
    prefab: &str,
    meshes: Option<&Path>,
) -> Result<Option<Built>, String> {
    let Some(applied) = apply(project, prefab, meshes, &[])? else {
        return Ok(None);
    };
    Ok(Some(Built {
        session: Session::new(applied.project, package, prefab, meshes)?,
        notes: applied.notes,
    }))
}

/// Opens `prefab` as a build makes it, the user's own Unity tools included. Slow: they compile
/// first and may write shaders of their own.
pub fn as_built_by_tools(
    project: &Project,
    package: &Path,
    prefab: &str,
    dirs: &Dirs,
) -> Result<Built, String> {
    let applied = apply_tools(project, prefab, dirs)?;
    Ok(Built {
        session: Session::new(applied.project, package, prefab, Some(&dirs.meshes))?,
        notes: applied.notes,
    })
}

/// Puts `new` in the place of `built`, which a preview shows instead of `edited`.
pub fn replace_built(edited: &mut Session, built: &mut Option<Built>, new: Option<Built>) {
    let mut old = std::mem::replace(built, new);
    match (built, &mut old) {
        (Some(new), Some(old)) => new.session.show_instead_of(&mut old.session),
        (Some(new), None) => new.session.show_instead_of(edited),
        (None, Some(old)) => edited.show_instead_of(&mut old.session),
        (None, None) => {}
    }
}

impl Session {
    /// Makes [`Self::take_changes`] tell what a preview of `shown` needs to show this session.
    pub fn show_instead_of(&mut self, shown: &mut Session) {
        let pending = shown.take_changes();
        let changes = differences(shown, self);
        self.changes = Changes {
            pose: self.changes.pose | pending.pose | changes.pose,
            rebuild: self.changes.rebuild | pending.rebuild | changes.rebuild,
            animation: self.changes.animation | pending.animation | changes.animation,
            materials: std::mem::take(&mut self.changes.materials)
                .into_iter()
                .chain(pending.materials)
                .chain(changes.materials)
                .collect(),
        };
    }
}

fn differences(old: &Session, new: &Session) -> Changes {
    let (a, b) = (old.avatar(), new.avatar());
    let mut out = Changes {
        pose: a.nodes != b.nodes || a.renderers != b.renderers,
        rebuild: a.renderers.len() != b.renderers.len()
            || !(a.renderers.iter().zip(&b.renderers)).all(|(a, b)| same_drawing(a, b)),
        animation: a.nodes != b.nodes
            || old.parameters() != new.parameters()
            || old.descriptor() != new.descriptor()
            || !animations(old.project()).eq(animations(new.project())),
        ..Changes::default()
    };
    for (g, m) in &b.materials {
        match a.materials.get(g) {
            Some(old) if old == m => continue,
            Some(old) => out.rebuild |= !drawn_alike(old, m),
            // A material no renderer has comes with an animation that asks for it.
            None => continue,
        }
        out.materials.insert(g.clone());
    }
    out
}

/// Whether a scene built for one renderer draws the other.
fn same_drawing(a: &Renderer, b: &Renderer) -> bool {
    a.component_id == b.component_id && a.mesh == b.mesh && a.materials == b.materials
}

/// The controllers and clips, by GUID.
fn animations(project: &Project) -> impl Iterator<Item = (&String, &PackageAsset)> {
    project.assets.iter().filter(|(_, a)| is_animation(a))
}
