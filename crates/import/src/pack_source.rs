//! [`builder::pack::Source`] over a [`Project`]: objects from the package's YAML assets, with
//! MonoBehaviours typed by their script's tree when [`builder::typetrees::TypeTrees`] has it.

use std::collections::HashMap;

use builder::pack::{Loaded, Source};
use unity_assets::typehash::script_file_id;

use crate::project::Project;
use crate::yaml::{Document, Node};

/// An asset's YAML documents and the index of each by file ID (`None` for binary assets).
type Parsed = Option<(Vec<Document>, HashMap<i64, usize>)>;

/// Reads pack objects from a project, parsing each asset once.
pub struct PackageSource<'p> {
    project: &'p mut Project,
    docs: HashMap<String, Parsed>,
}

impl<'p> PackageSource<'p> {
    /// A source over `project`.
    pub fn new(project: &'p mut Project) -> Self {
        Self {
            project,
            docs: HashMap::new(),
        }
    }

    /// The root GameObject of the prefab at `path`: its GUID and file ID.
    pub fn prefab_root(&mut self, path: &str) -> Result<(String, i64), String> {
        let guid = self
            .project
            .guid_of(path)
            .ok_or_else(|| format!("{path}: not in the package"))?
            .to_owned();
        self.parse(&guid)?;
        let (docs, _) = self.docs[&guid]
            .as_ref()
            .ok_or_else(|| format!("{path}: not a YAML asset"))?;
        let roots: Vec<i64> = docs
            .iter()
            .filter(|d| d.class_id == 4 && !d.stripped)
            .filter(|d| {
                d.body
                    .get("m_Father")
                    .and_then(|f| f.get("fileID"))
                    .and_then(Node::as_i64)
                    == Some(0)
            })
            .filter_map(|d| {
                d.body
                    .get("m_GameObject")
                    .and_then(|g| g.get("fileID"))
                    .and_then(Node::as_i64)
            })
            .collect();
        match roots[..] {
            [r] => Ok((guid, r)),
            _ => Err(format!(
                "{path}: expected one root transform, found {}",
                roots.len()
            )),
        }
    }

    fn parse(&mut self, guid: &str) -> Result<(), String> {
        if !self.docs.contains_key(guid) {
            let parsed = self.project.documents(guid)?.map(|docs| {
                let index = docs
                    .iter()
                    .enumerate()
                    .map(|(i, d)| (d.file_id, i))
                    .collect();
                (docs, index)
            });
            self.docs.insert(guid.to_owned(), parsed);
        }
        Ok(())
    }
}

/// File ID of the Texture2D a texture importer makes.
const TEXTURE_FILE_ID: i64 = 2_800_000;

impl PackageSource<'_> {
    /// A PNG imported for PC as a Texture2D.
    fn texture(&self, guid: &str, path: &str) -> Result<Loaded, String> {
        let a = &self.project.assets[guid];
        let meta = a
            .meta
            .as_deref()
            .ok_or_else(|| format!("{path}: no .meta"))?;
        let settings = crate::texture::ImportSettings::from_meta(meta)?;
        if settings.cubemap {
            return Ok(Loaded::Unsupported(format!(
                "cubemaps are not packed yet: {path}"
            )));
        }
        let data = a
            .data
            .as_deref()
            .ok_or_else(|| format!("{path}: no data"))?;
        let t =
            crate::texture::import_2d_pc(data, &settings).map_err(|e| format!("{path}: {e}"))?;
        let name = path
            .rsplit('/')
            .next()
            .and_then(|f| f.rsplit_once('.').map(|(n, _)| n))
            .unwrap_or(path);
        let value = builder::texture::texture_2d(
            self.project.trees(),
            &builder::texture::Texture2DDesc {
                name,
                width: t.width,
                height: t.height,
                format: t.format,
                levels: &t.levels,
                srgb: settings.srgb,
                filter: settings.filter as i32,
                aniso: settings.aniso,
                mip_bias: settings.mip_bias,
                wrap: settings.wrap.map(|w| w.max(0)),
            },
        )?;
        Ok(Loaded::Object {
            class_id: builder::texture::TEXTURE_2D,
            value,
        })
    }
}

/// What a binary (non-YAML) asset is, from its extension.
fn binary_kind(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" | "tga" | "psd" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "exr" | "hdr" => {
            "textures are not packed yet"
        }
        "fbx" | "obj" | "blend" | "dae" => "model files are not packed yet",
        "shader" | "cginc" => "shaders are not packed yet",
        _ => "binary assets are not packed yet",
    }
}

impl Source for PackageSource<'_> {
    fn load(&mut self, guid: &str, path_id: i64) -> Result<Option<Loaded>, String> {
        let Some(asset) = self.project.assets.get(guid) else {
            return Ok(Some(Loaded::Unsupported(format!(
                "asset {guid} is not in the package"
            ))));
        };
        let path = asset.path.clone();
        self.parse(guid)?;
        let Some((docs, index)) = &self.docs[guid] else {
            if path.to_ascii_lowercase().ends_with(".png") && path_id == TEXTURE_FILE_ID {
                return self.texture(guid, &path).map(Some);
            }
            return Ok(Some(Loaded::Unsupported(format!(
                "{}: {path}",
                binary_kind(&path)
            ))));
        };
        let Some(&i) = index.get(&path_id) else {
            return Ok(None);
        };
        // Mesh YAML is large: a one-object asset is read once, so it isn't kept.
        let doc = if docs.len() == 1 {
            match self.docs.remove(guid) {
                Some(Some((mut docs, _))) => docs.swap_remove(0),
                _ => unreachable!("parsed above"),
            }
        } else {
            docs[i].clone()
        };
        if doc.stripped {
            return Ok(Some(Loaded::Unsupported(
                "nested prefab instances are not applied yet".into(),
            )));
        }
        if doc.class_id == 114 {
            let file_id = doc
                .body
                .get("m_Script")
                .and_then(|s| s.get("fileID"))
                .and_then(Node::as_i64);
            let trees = self.project.trees();
            let script = trees
                .scripts()
                .iter()
                .find(|s| file_id == Some(i64::from(script_file_id(&s.namespace, &s.class_name))));
            let Some(script) = script else {
                let script_guid = doc
                    .body
                    .get("m_Script")
                    .and_then(|s| s.get("guid"))
                    .and_then(Node::as_str)
                    .unwrap_or("");
                let script_path = self
                    .project
                    .assets
                    .get(script_guid)
                    .map_or(script_guid, |a| a.path.as_str());
                return Ok(Some(Loaded::Unsupported(format!(
                    "script {} in {script_path} has no type tree",
                    file_id.unwrap_or(0)
                ))));
            };
            let (name, tree) = (script.class_name.clone(), script.tree.clone());
            let o = self.project.convert_with(&doc, &tree);
            return Ok(o.value.map(|value| Loaded::Script {
                script: name,
                value,
            }));
        }
        let o = self.project.convert(&doc);
        Ok(Some(match o.value {
            Some(value) => Loaded::Object {
                class_id: o.class_id,
                value,
            },
            None => Loaded::Unsupported(format!(
                "class {} ({}) has no type tree",
                o.class_id, o.type_name
            )),
        }))
    }

    fn guid(&self, file_id: i64) -> Option<String> {
        self.project.guid_for_file_id(file_id).map(str::to_owned)
    }
}
