//! A set of Unity assets addressed by GUID (from a `.unitypackage`), with their YAML objects
//! converted to [`Value`]s on demand.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use builder::typetrees::TypeTrees;
use unity_assets::value::Value;

use crate::model::standalone;
use crate::to_value::{Ctx, value_from_yaml};
use crate::unitypackage::{self, PackageAsset};
use crate::yaml::{self, Document};

/// Assets by GUID plus the GUID ↔ file-index table PPtrs use.
#[derive(Clone)]
pub struct Project {
    /// Assets by GUID.
    pub assets: BTreeMap<String, PackageAsset>,
    /// `m_FileID` − 1 → GUID, for references converted so far.
    guids: Vec<String>,
    guid_index: HashMap<String, i32>,
    trees: Arc<TypeTrees>,
    /// What went wrong while the project was read.
    pub warnings: Vec<String>,
}

/// A converted object.
#[derive(Debug, Clone)]
pub struct Object {
    /// Unity class ID.
    pub class_id: i32,
    /// Local file ID.
    pub file_id: i64,
    /// `stripped` prefab-instance placeholder.
    pub stripped: bool,
    /// Root key of the YAML document.
    pub type_name: String,
    /// The value, or `None` when there is no type tree for the class.
    pub value: Option<Value>,
    /// Conversion warnings.
    pub warnings: Vec<String>,
}

/// Extensions of text files shaders can include.
const SHADER_SOURCE_EXTENSIONS: &[&str] = &["shader", "cginc", "hlsl", "hlslinc", "glslinc", "cg"];

impl Project {
    /// Reads a `.unitypackage`, or a model file as an avatar of its own.
    pub fn open(path: &Path) -> Result<Self, String> {
        Self::open_indexed(path, None)
    }

    /// [`Self::open`], quicker from the second time on: `indexes` is a folder where what makes
    /// it so is kept ([`unitypackage::read_file`]).
    pub fn open_indexed(path: &Path, indexes: Option<&Path>) -> Result<Self, String> {
        if standalone::is_model_file(path) {
            standalone::open(path)
        } else {
            unitypackage::read_file(path, indexes).map(Self::from_assets)
        }
    }

    /// Reads a `.unitypackage`.
    pub fn open_unitypackage(path: &Path) -> Result<Self, String> {
        unitypackage::read_file(path, None).map(Self::from_assets)
    }

    /// Wraps already-read assets.
    pub fn from_assets(assets: BTreeMap<String, PackageAsset>) -> Self {
        Project {
            assets,
            guids: Vec::new(),
            guid_index: HashMap::new(),
            trees: Arc::new(TypeTrees::unity_2022_3_22f1()),
            warnings: Vec::new(),
        }
    }

    /// Writes the package's shader sources (`.shader`, `.cginc`, `.hlsl`, ...) under `root` at
    /// their asset paths, so `#include "Assets/..."` and relative includes resolve. Files that
    /// are already there unchanged are left alone. Paths that would leave `root` are refused.
    pub fn write_shader_sources(&self, root: &Path) -> Result<(), String> {
        for a in self.assets.values() {
            let ext = Path::new(&a.path)
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase);
            let Some(data) = &a.data else { continue };
            if !ext.is_some_and(|e| SHADER_SOURCE_EXTENSIONS.contains(&e.as_str())) {
                continue;
            }
            let rel = Path::new(&a.path);
            if !rel
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
            {
                return Err(format!("{}: asset path leaves the project", a.path));
            }
            let dst = root.join(rel);
            if std::fs::read(&dst).is_ok_and(|old| old == data[..]) {
                continue;
            }
            if let Some(d) = dst.parent() {
                std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            std::fs::write(&dst, data).map_err(|e| format!("{}: {e}", dst.display()))?;
        }
        Ok(())
    }

    /// The type trees objects are converted with.
    pub fn trees(&self) -> &TypeTrees {
        &self.trees
    }

    /// The GUID of the asset with this project path.
    pub fn guid_of(&self, path: &str) -> Option<&str> {
        self.assets
            .iter()
            .find(|(_, a)| a.path == path)
            .map(|(g, _)| g.as_str())
    }

    /// The GUID a PPtr's `m_FileID` refers to (`None` for 0 = same file).
    pub fn guid_for_file_id(&self, file_id: i64) -> Option<&str> {
        let i = usize::try_from(file_id).ok()?.checked_sub(1)?;
        self.guids.get(i).map(String::as_str)
    }

    /// The PPtr `m_FileID` this project gives references to asset `guid`
    /// ([`Self::guid_for_file_id`] maps it back).
    pub fn file_id_of(&mut self, guid: &str) -> i64 {
        i64::from(Self::file_index(
            &mut self.guids,
            &mut self.guid_index,
            guid,
        ))
    }

    fn file_index(guids: &mut Vec<String>, index: &mut HashMap<String, i32>, guid: &str) -> i32 {
        if let Some(&i) = index.get(guid) {
            return i;
        }
        guids.push(guid.to_string());
        let i = guids.len() as i32;
        index.insert(guid.to_string(), i);
        i
    }

    /// The YAML documents of an asset (`None` for binary assets).
    pub fn documents(&self, guid: &str) -> Result<Option<Vec<Document>>, String> {
        let a = self
            .assets
            .get(guid)
            .ok_or_else(|| format!("no asset {guid}"))?;
        let Some(data) = &a.data else {
            return Ok(None);
        };
        if let Some(mesh) = crate::mesh_cache::decode(data) {
            return Ok(Some(vec![crate::mesh_yaml::document(&mesh)]));
        }
        if !data.starts_with(b"%YAML") {
            return Ok(None);
        }
        let text = std::str::from_utf8(data).map_err(|e| format!("{}: {e}", a.path))?;
        yaml::parse(text)
            .map(Some)
            .map_err(|e| format!("{}: {e}", a.path))
    }

    /// Converts a parsed document. PPtrs to other assets get file IDs from this project's
    /// table ([`Self::guid_for_file_id`]).
    pub fn convert(&mut self, doc: &Document) -> Object {
        let (guids, index) = (&mut self.guids, &mut self.guid_index);
        let mut file_index = |g: &str| Self::file_index(guids, index, g);
        let mut ctx = Ctx {
            file_index: &mut file_index,
            warnings: Vec::new(),
            defaults: None,
        };
        let value = self
            .trees
            .class(doc.class_id)
            .map(|tree| value_from_yaml(tree, &doc.body, &mut ctx));
        Object {
            class_id: doc.class_id,
            file_id: doc.file_id,
            stripped: doc.stripped,
            type_name: doc.type_name.clone(),
            value,
            warnings: ctx.warnings,
        }
    }

    /// Converts a MonoBehaviour document with its script's tree; fields missing from the YAML
    /// get the script's constructor values.
    pub fn convert_script(
        &mut self,
        doc: &Document,
        script: &builder::typetrees::Script,
    ) -> Object {
        let (guids, index) = (&mut self.guids, &mut self.guid_index);
        let mut file_index = |g: &str| Self::file_index(guids, index, g);
        let mut ctx = Ctx {
            file_index: &mut file_index,
            warnings: Vec::new(),
            defaults: Some(&script.defaults),
        };
        let value = value_from_yaml(&script.tree, &doc.body, &mut ctx);
        Object {
            class_id: doc.class_id,
            file_id: doc.file_id,
            stripped: doc.stripped,
            type_name: doc.type_name.clone(),
            value: Some(value),
            warnings: ctx.warnings,
        }
    }

    /// Converts every document of an asset.
    pub fn objects(&mut self, guid: &str) -> Result<Vec<Object>, String> {
        let docs = self.documents(guid)?.unwrap_or_default();
        Ok(self.convert_all(&docs))
    }

    /// Converts parsed documents (from [`Self::documents`], which can run on other threads).
    pub fn convert_all(&mut self, docs: &[Document]) -> Vec<Object> {
        docs.iter().map(|d| self.convert(d)).collect()
    }
}
