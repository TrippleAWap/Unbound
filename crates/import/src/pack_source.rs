//! [`builder::pack::Source`] over a [`Project`]: objects from the package's YAML assets, with
//! MonoBehaviours typed by their script's tree when [`builder::typetrees::TypeTrees`] has it,
//! and shaders built on Windows once [`PackageSource::with_shaders`] says where. [`shader_jobs`]
//! and [`build_shader_job`] build the same shaders ahead of packing, so a later pack finds
//! every variant in the compile cache.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use builder::pack::{Loaded, ShaderBuild, Source};
use unity_assets::typehash::script_file_id;

use crate::project::Project;
use crate::yaml::{Document, Node};

/// An asset's YAML documents and the index of each by file ID (`None` for binary assets).
type Parsed = Option<(Vec<Document>, HashMap<i64, usize>)>;

/// Reads pack objects from a project, parsing each asset once.
pub struct PackageSource<'p> {
    project: &'p mut Project,
    docs: HashMap<String, Parsed>,
    shaders: Option<ShaderDirs>,
    texture_cache: Option<PathBuf>,
}

/// Where shaders are built from.
#[derive(Debug, Clone)]
pub struct ShaderDirs {
    /// The package's shader sources, written by [`Project::write_shader_sources`].
    pub project_root: PathBuf,
    /// Unity's built-in `CGIncludes`.
    pub cg_includes: PathBuf,
    /// Per-variant compile cache.
    pub cache_dir: Option<PathBuf>,
}

/// A package shader and the keyword sets of the materials using it.
#[derive(Debug, Clone)]
pub struct ShaderJob {
    /// Asset path of the `.shader`.
    pub path: String,
    /// [`builder::pack::keyword_sets`] of its materials.
    pub material_keywords: Vec<Vec<String>>,
}

/// The package shaders that `materials` (shader GUID, enabled keywords) use, in path order,
/// with the keyword sets a pack of those materials would build them with. Built-in shaders and
/// shaders missing from the package are skipped (a pack doesn't build them either).
pub fn shader_jobs<'m>(
    project: &Project,
    materials: impl IntoIterator<Item = (&'m str, &'m [String])>,
) -> Vec<ShaderJob> {
    let mut by_path: std::collections::BTreeMap<String, Vec<Vec<String>>> = Default::default();
    for (guid, keywords) in materials {
        let Some(a) = project.assets.get(guid) else {
            continue;
        };
        if a.path.to_ascii_lowercase().ends_with(".shader") {
            by_path
                .entry(a.path.clone())
                .or_default()
                .push(keywords.to_vec());
        }
    }
    by_path
        .into_iter()
        .map(|(path, sets)| ShaderJob {
            path,
            material_keywords: builder::pack::keyword_sets(sets),
        })
        .collect()
}

/// A package texture to encode for PC ahead of packing.
#[derive(Debug, Clone)]
pub struct TextureJob {
    /// Asset path of the `.png`.
    pub path: String,
    pub png: Vec<u8>,
    pub settings: crate::texture::ImportSettings,
}

/// The package PNGs among `guids` (deduplicated, path order) that a pack encodes as Texture2D:
/// cubemaps and other formats are skipped, as a pack leaves them out.
pub fn texture_jobs<'g>(
    project: &Project,
    guids: impl IntoIterator<Item = &'g str>,
) -> Vec<TextureJob> {
    let mut by_path = std::collections::BTreeMap::new();
    for guid in guids {
        let Some(a) = project.assets.get(guid) else {
            continue;
        };
        if !a.path.to_ascii_lowercase().ends_with(".png") || by_path.contains_key(&a.path) {
            continue;
        }
        let (Some(png), Some(meta)) = (&a.data, &a.meta) else {
            continue;
        };
        let Ok(settings) = crate::texture::ImportSettings::from_meta(meta) else {
            continue;
        };
        if settings.cubemap {
            continue;
        }
        by_path.insert(
            a.path.clone(),
            TextureJob {
                path: a.path.clone(),
                png: png.clone(),
                settings,
            },
        );
    }
    by_path.into_values().collect()
}

/// Encodes a [`TextureJob`] into `cache_dir` as a pack does.
pub fn build_texture_job(job: &TextureJob, cache_dir: &Path) -> Result<(), String> {
    crate::texture::import_2d_pc_cached(&job.png, &job.settings, Some(cache_dir))
        .map(|_| ())
        .map_err(|e| format!("{}: {e}", job.path))
}

/// Builds a [`ShaderJob`] as a pack does (filling `dirs.cache_dir`).
pub fn build_shader_job(dirs: &ShaderDirs, job: &ShaderJob) -> Result<ShaderBuild, String> {
    let file = dirs.project_root.join(&job.path);
    build_shader_file(dirs, &file, &job.material_keywords).map_err(|e| format!("{}: {e}", job.path))
}

impl<'p> PackageSource<'p> {
    /// A source over `project`.
    pub fn new(project: &'p mut Project) -> Self {
        Self {
            project,
            docs: HashMap::new(),
            shaders: None,
            texture_cache: None,
        }
    }

    /// Reuses (and fills) encoded textures in `dir` ([`crate::texture::import_2d_pc_cached`]).
    pub fn with_texture_cache(mut self, dir: &Path) -> Self {
        self.texture_cache = Some(dir.to_path_buf());
        self
    }

    /// Builds the package's shaders (Windows only): writes their sources under
    /// `dirs.project_root` so includes resolve, and compiles with Unity's built-in
    /// `dirs.cg_includes`, reusing compiled variants from `dirs.cache_dir`.
    pub fn with_shaders(mut self, dirs: ShaderDirs) -> Result<Self, String> {
        self.project.write_shader_sources(&dirs.project_root)?;
        self.shaders = Some(dirs);
        Ok(self)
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
/// File ID of the Shader a shader importer makes.
const SHADER_FILE_ID: i64 = 4_800_000;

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
        let t = crate::texture::import_2d_pc_cached(data, &settings, self.texture_cache.as_deref())
            .map_err(|e| format!("{path}: {e}"))?;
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
        "shader" => "shaders are built only with PackageSource::with_shaders",
        "cginc" => "include files are not assets",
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
            let lower = path.to_ascii_lowercase();
            if lower.ends_with(".png") && path_id == TEXTURE_FILE_ID {
                return self.texture(guid, &path).map(Some);
            }
            if lower.ends_with(".shader") && path_id == SHADER_FILE_ID && self.shaders.is_some() {
                return Ok(Some(Loaded::Shader));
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
            let script = script.clone();
            let o = self.project.convert_script(&doc, &script);
            let Some(mut value) = o.value else {
                return Ok(None);
            };
            crate::sdk_hooks::load_and_save(&script.namespace, &script.class_name, &mut value)?;
            return Ok(Some(Loaded::Script {
                script: script.class_name,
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

    fn build_shader(
        &mut self,
        guid: &str,
        _path_id: i64,
        material_keywords: &[Vec<String>],
    ) -> Result<ShaderBuild, String> {
        let dirs = self.shaders.as_ref().ok_or("shader building is off")?;
        let path = self
            .project
            .assets
            .get(guid)
            .ok_or_else(|| format!("shader {guid} is not in the package"))?
            .path
            .clone();
        build_shader_job(
            dirs,
            &ShaderJob {
                path,
                material_keywords: material_keywords.to_vec(),
            },
        )
    }
}

#[cfg(windows)]
fn build_shader_file(
    dirs: &ShaderDirs,
    file: &Path,
    material_keywords: &[Vec<String>],
) -> Result<ShaderBuild, String> {
    let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
    let opts = builder::shader::ShaderOptions {
        env: shader_compiler::unity::Environment {
            cg_includes: dirs.cg_includes.clone(),
            project_root: Some(dirs.project_root.clone()),
            // VRChat projects use linear color space.
            linear: true,
        },
        source_dir: file.parent().unwrap_or(Path::new(".")).to_path_buf(),
        material_keywords: material_keywords.to_vec(),
        cache_dir: dirs.cache_dir.clone(),
    };
    let built = builder::shader::build_shader(&text, &opts)?;
    Ok(ShaderBuild {
        json: built.json,
        builtin_dependencies: built.builtin_dependencies,
    })
}

#[cfg(not(windows))]
fn build_shader_file(_: &ShaderDirs, _: &Path, _: &[Vec<String>]) -> Result<ShaderBuild, String> {
    Err("building shaders needs Windows (d3dcompiler_47.dll)".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unitypackage::PackageAsset;

    #[test]
    fn shader_jobs_group_materials_by_package_shader() {
        let asset = |path: &str| PackageAsset {
            path: path.into(),
            data: Some(Vec::new()),
            meta: None,
        };
        let project = Project::from_assets(
            [
                ("a".to_string(), asset("Assets/B.shader")),
                ("b".to_string(), asset("Assets/A.shader")),
                ("c".to_string(), asset("Assets/T.png")),
            ]
            .into(),
        );
        let kw = |k: &[&str]| k.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (k1, k2, k3, none) = (kw(&["Y", "X"]), kw(&["X", "Y"]), kw(&["Z"]), kw(&[]));
        let mats: Vec<(&str, &[String])> = vec![
            ("a", &k1),
            ("a", &k2),
            ("a", &k3),
            ("b", &none),
            // Not a shader, and a shader outside the package (e.g. built-in): skipped.
            ("c", &none),
            ("0000000000000000f000000000000000", &none),
        ];
        let jobs = shader_jobs(&project, mats);
        let got: Vec<(&str, &Vec<Vec<String>>)> = jobs
            .iter()
            .map(|j| (j.path.as_str(), &j.material_keywords))
            .collect();
        assert_eq!(
            got,
            [
                ("Assets/A.shader", &vec![none.clone()]),
                ("Assets/B.shader", &vec![kw(&["X", "Y"]), kw(&["Z"])]),
            ]
        );
    }
}
