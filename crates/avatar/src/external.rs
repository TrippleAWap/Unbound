//! Tools the user has for Unity (shader lock-in and the like), run on the avatar as it is built.

use std::borrow::Cow;

use dotnet_host::{Assets, Host};
use import::project::Project;
use import::texture::{self, ImportSettings};
use import::unitypackage::PackageAsset;

use crate::tools::{Applied, flatten};

/// Code that came with an avatar is never run: only tools from the user's own folders are.
const CODE: &[&str] = &["cs", "dll", "asmdef", "asmref", "rsp"];

struct ProjectAssets<'a>(&'a Project);

impl ProjectAssets<'_> {
    fn part(&self, guid: &str, part: fn(&PackageAsset) -> Option<&[u8]>) -> Cow<'_, [u8]> {
        let found = self.0.assets.get(guid).and_then(part);
        Cow::Borrowed(found.unwrap_or_default())
    }
}

impl Assets for ProjectAssets<'_> {
    fn list(&self) -> Vec<(&str, &str)> {
        let files = self.0.assets.iter().filter(|(_, a)| a.data.is_some());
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
}

/// Runs the tools of `host` on a copy of `project`.
pub fn run(host: &Host, project: &Project, prefab: &str) -> Result<Applied, String> {
    let (mut project, guid) = flatten(project, prefab)?;
    let outcome = host.run(&guid, &ProjectAssets(&project))?;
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
