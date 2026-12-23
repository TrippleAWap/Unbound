//! Tools the user has for Unity (shader lock-in and the like), run on the avatar as it is built.

use std::borrow::Cow;
use std::cell::RefCell;
use std::path::Path;

use dotnet_host::{Assets, Host};
use import::avatar::encoded_mesh;
use import::project::Project;
use import::texture::{self, ImportSettings};
use import::unitypackage::PackageAsset;

use crate::tools::{Applied, flatten};

/// Code that came with an avatar is never run: only tools from the user's own folders are.
const CODE: &[&str] = &["cs", "dll", "asmdef", "asmref", "rsp"];

struct ProjectAssets<'a> {
    project: &'a Project,
    /// Converting numbers the GUIDs it meets, so it needs a copy to write to.
    converting: RefCell<Project>,
    meshes: &'a Path,
}

impl ProjectAssets<'_> {
    fn part(&self, guid: &str, part: fn(&PackageAsset) -> Option<&[u8]>) -> Cow<'_, [u8]> {
        let found = self.project.assets.get(guid).and_then(part);
        Cow::Borrowed(found.unwrap_or_default())
    }
}

impl Assets for ProjectAssets<'_> {
    fn list(&self) -> Vec<(&str, &str)> {
        let files = self.project.assets.iter().filter(|(_, a)| a.data.is_some());
        files
            .map(|(guid, a)| (guid.as_str(), a.path.as_str()))
            .filter(|(_, path)| {
                let extension = path.rsplit('.').next().unwrap_or_default();
                !CODE.iter().any(|c| extension.eq_ignore_ascii_case(c))
            })
            .collect()
    }

    fn content(&self, guid: &str) -> Cow<'_, [u8]> {
        self.part(guid, |a| a.data.as_deref())
    }

    fn meta(&self, guid: &str) -> Cow<'_, [u8]> {
        self.part(guid, |a| a.meta.as_deref())
    }

    fn texture_size(&self, guid: &str) -> (u32, u32) {
        let settings = ImportSettings::from_meta(&self.meta(guid)).unwrap_or_default();
        texture::imported_size(&self.content(guid), &settings).unwrap_or_default()
    }

    fn mesh(&self, guid: &str) -> Vec<u8> {
        let mut project = self.converting.borrow_mut();
        encoded_mesh(&mut project, guid, Some(self.meshes)).unwrap_or_default()
    }

    fn texture_pixels(&self, guid: &str) -> Vec<u8> {
        let settings = ImportSettings::from_meta(&self.meta(guid)).unwrap_or_default();
        let Ok(image) = texture::decode(&self.content(guid)) else {
            return Vec::new();
        };
        let image = texture::apply_import(image, &settings);
        let rows = image.rgba.chunks_exact(image.width as usize * 4);
        rows.rev().flatten().copied().collect()
    }
}

/// Runs the tools of `host` on a copy of `project`. `meshes`: where converted meshes are kept.
pub fn run(host: &Host, project: &Project, prefab: &str, meshes: &Path) -> Result<Applied, String> {
    let (mut project, guid) = flatten(project, prefab)?;
    let assets = ProjectAssets {
        project: &project,
        converting: RefCell::new(project.clone()),
        meshes,
    };
    let outcome = host.run(&guid, &assets)?;
    for changed in outcome.changed {
        let known = project.assets.get(&changed.guid);
        let meta = changed.meta.map(|m| m.into_bytes().into());
        let asset = PackageAsset {
            path: changed.path,
            data: Some(changed.data.into()),
            meta: meta.or_else(|| known.and_then(|a| a.meta.clone())),
        };
        project.assets.insert(changed.guid, asset);
    }
    Ok(Applied {
        project,
        notes: outcome.failures,
    })
}
