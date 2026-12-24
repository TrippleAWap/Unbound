//! Tools the user has for Unity (shader lock-in and the like), run on the avatar as it is built.

use std::borrow::Cow;
use std::cell::RefCell;
use std::path::Path;

use dotnet_host::{Assets, Host, TextureInfo};
use import::avatar::encoded_mesh;
use import::project::Project;
use import::texture::{self, Image, ImportSettings};
use import::unitypackage::PackageAsset;

use crate::bundle::Dirs;
use crate::tools::{Applied, flatten};

mod graphics;
mod rig;

use graphics::{Card, Command};

/// Code that came with an avatar is never run: only tools from the user's own folders are.
const CODE: &[&str] = &["cs", "dll", "asmdef", "asmref", "rsp"];

struct ProjectAssets<'a> {
    project: &'a Project,
    /// Converting numbers the GUIDs it meets, so it needs a copy to write to.
    converting: RefCell<Project>,
    meshes: &'a Path,
    textures: &'a Path,
    card: RefCell<Card>,
}

impl ProjectAssets<'_> {
    fn part(&self, guid: &str, part: fn(&PackageAsset) -> Option<&[u8]>) -> Cow<'_, [u8]> {
        let found = self.project.assets.get(guid).and_then(part);
        Cow::Borrowed(found.unwrap_or_default())
    }

    fn settings(&self, guid: &str) -> ImportSettings {
        ImportSettings::from_meta(&self.meta(guid)).unwrap_or_default()
    }

    /// The pixels of an imported texture, bottom row first.
    fn picture(&self, guid: &str) -> Result<Image, String> {
        let image = texture::rows_flipped(texture::decode(&self.content(guid))?);
        Ok(texture::apply_import(image, &self.settings(guid)))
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

    fn texture_info(&self, guid: &str) -> TextureInfo {
        let s = self.settings(guid);
        TextureInfo {
            size: texture::imported_size(&self.content(guid), &s).unwrap_or_default(),
            mipmaps: s.mipmaps,
            srgb: s.srgb,
            filter: s.filter,
            wrap: s.wrap,
            aniso: s.aniso,
            mip_bias: s.mip_bias,
            readable: s.readable,
            streaming: s.streaming,
        }
    }

    fn mesh(&self, guid: &str) -> Vec<u8> {
        let mut project = self.converting.borrow_mut();
        encoded_mesh(&mut project, guid, Some(self.meshes)).unwrap_or_default()
    }

    fn texture_pixels(&self, guid: &str) -> Vec<u8> {
        self.picture(guid).map_or_else(|_| Vec::new(), |p| p.rgba)
    }

    fn graphics(&self, message: &[u8]) -> Result<Vec<u8>, String> {
        match graphics::read(message)? {
            (Command::Format { guid }, _) => {
                let format = texture::pc_format(&self.settings(&guid), &self.picture(&guid)?);
                Ok(format.to_le_bytes().to_vec())
            }
            (Command::Levels { guid }, _) => {
                let (file, settings) = (self.content(&guid), self.settings(&guid));
                let made = texture::import_2d_pc_cached(&file, &settings, Some(self.textures))?;
                Ok(made.levels.concat())
            }
            (command, bytes) => self.card.borrow_mut().run(command, bytes),
        }
    }
}

/// Runs the tools of `host` on a copy of `project`, but for the packages `done`.
pub fn run(
    host: &Host,
    project: &Project,
    prefab: &str,
    dirs: &Dirs,
    done: &[&str],
) -> Result<Applied, String> {
    let (mut project, guid) = flatten(project, prefab)?;
    let assets = ProjectAssets {
        project: &project,
        converting: RefCell::new(project.clone()),
        meshes: &dirs.meshes,
        textures: &dirs.textures,
        card: RefCell::new(Card::new(dirs.shaders.clone())),
    };
    let outcome = host.run(&guid, &assets, done)?;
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
