//! [`builder::pack::Source`] over a [`Project`]: objects from the package's YAML assets, with
//! MonoBehaviours typed by their script's tree when [`builder::typetrees::TypeTrees`] has it,
//! and shaders built on Windows once [`PackageSource::with_shaders`] says where. [`shader_jobs`]
//! and [`build_shader_job`] build the same shaders ahead of packing, so a later pack finds
//! every variant in the compile cache.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use builder::pack::{
    BUILTIN_EXTRA_GUID, Loaded, PACKED_VERSION, ShaderBuild, ShaderRequest, Source,
};
use builder::shader_library::{ShaderLibrary, shader_name};
use builder::work;
use unity_assets::typehash::{Md4, script_file_id, type_tree_hash};
use unity_assets::value::{Object, Value};

use crate::clip::{Clip, Keyframes};
use crate::project::Project;
use crate::texture::{self, ImportSettings, Imported2D};
use crate::yaml::{Document, Node};

/// An asset's YAML documents and the index of each by file ID (`None` for binary assets).
type Parsed = Option<(Vec<Document>, HashMap<i64, usize>)>;

/// Reads pack objects from a project, parsing each asset once.
pub struct PackageSource<'p> {
    project: &'p mut Project,
    docs: HashMap<String, Parsed>,
    /// Keyframes of the clips in `docs`, whose documents are without them.
    keyframes: HashMap<String, Keyframes>,
    shaders: Option<ShaderDirs>,
    texture_cache: Option<PathBuf>,
    object_cache: Option<PathBuf>,
    /// Textures imported ahead of their turn, by GUID.
    textures: HashMap<String, Result<Imported2D, String>>,
    /// Content hashes of large YAML assets, for [`Self::object_record`].
    data_hashes: HashMap<String, [u8; 16]>,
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
    /// The package's shaders and Unity's built-in ones (beside `cg_includes`), by name.
    pub library: Arc<ShaderLibrary>,
    /// Set to give up on the builds from here ([`builder::shader::ShaderOptions::stop`]).
    pub stop: Arc<AtomicBool>,
}

impl ShaderDirs {
    /// Finds the shaders of `project` and Unity's by name; writes nothing.
    pub fn new(
        project: &Project,
        project_root: PathBuf,
        cg_includes: PathBuf,
        cache_dir: Option<PathBuf>,
    ) -> Self {
        let mut library = ShaderLibrary::default();
        for a in project.assets.values() {
            if a.path.to_ascii_lowercase().ends_with(".shader")
                && let Some(data) = &a.data
            {
                library.insert(&String::from_utf8_lossy(data), project_root.join(&a.path));
            }
        }
        if let Some(builtin) = cg_includes.parent() {
            library.index(builtin);
        }
        ShaderDirs {
            project_root,
            cg_includes,
            cache_dir,
            library: Arc::new(library),
            stop: Arc::default(),
        }
    }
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
    /// Asset path.
    pub path: String,
    pub file: crate::unitypackage::Bytes,
    pub settings: crate::texture::ImportSettings,
}

/// The package textures among `guids` (deduplicated, path order) that a pack encodes.
pub fn texture_jobs<'g>(
    project: &Project,
    guids: impl IntoIterator<Item = &'g str>,
) -> Vec<TextureJob> {
    let mut by_path = std::collections::BTreeMap::new();
    for guid in guids {
        let Some(a) = project.assets.get(guid) else {
            continue;
        };
        if !crate::texture::is_texture(&a.path) || by_path.contains_key(&a.path) {
            continue;
        }
        let (Some(file), Some(meta)) = (&a.data, &a.meta) else {
            continue;
        };
        let Ok(settings) = crate::texture::ImportSettings::from_meta(meta) else {
            continue;
        };
        by_path.insert(
            a.path.clone(),
            TextureJob {
                path: a.path.clone(),
                file: file.clone(),
                settings,
            },
        );
    }
    by_path.into_values().collect()
}

/// Encodes a [`TextureJob`] into `cache_dir` as a pack does.
pub fn build_texture_job(job: &TextureJob, cache_dir: &Path) -> Result<(), String> {
    crate::texture::import_2d_pc_cached(&job.file, &job.settings, Some(cache_dir))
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
            keyframes: HashMap::new(),
            textures: HashMap::new(),
            shaders: None,
            texture_cache: None,
            object_cache: None,
            data_hashes: HashMap::new(),
        }
    }

    /// Reuses (and fills) packed objects of large YAML assets in `dir` (see
    /// [`OBJECT_CACHE_MIN`]).
    pub fn with_object_cache(mut self, dir: &Path) -> Self {
        self.object_cache = Some(dir.to_path_buf());
        self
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
            let (parsed, keyframes) = parsed(self.project, guid)?;
            self.keep_parsed(guid, parsed, keyframes);
        }
        Ok(())
    }

    fn keep_parsed(&mut self, guid: &str, parsed: Parsed, keyframes: Option<Keyframes>) {
        if let Some(keyframes) = keyframes {
            self.keyframes.insert(guid.to_owned(), keyframes);
        }
        self.docs.insert(guid.to_owned(), parsed);
    }
}

fn parsed(project: &Project, guid: &str) -> Result<(Parsed, Option<Keyframes>), String> {
    let (docs, keyframes) = match Clip::split(project, guid) {
        Some((doc, keyframes)) => (Some(vec![doc]), Some(keyframes)),
        None => (project.documents(guid)?, None),
    };
    let parsed = docs.map(|docs| {
        let ids = docs.iter().enumerate();
        let index = ids.map(|(i, d)| (d.file_id, i)).collect();
        (docs, index)
    });
    Ok((parsed, keyframes))
}

/// Textures imported at a time: a large one takes hundreds of MB.
const TEXTURE_IMPORTS: usize = 4;
/// Shaders built at a time. Their variants share the PC's threads; with several shaders, the last
/// slow variants of one don't leave the other threads idle.
const SHADER_BUILDS: usize = 4;

/// YAML assets at least this large have their objects cached as the pack wrote them
/// ([`Source::packed`]; meshes with blend shapes, chiefly: parsing, converting and writing one
/// takes seconds, reading the bytes back milliseconds).
pub const OBJECT_CACHE_MIN: usize = 1 << 20;

/// Bump when YAML conversion ([`crate::to_value`]) or the record layout changes. The key also
/// holds [`PACKED_VERSION`], for changes on the pack's side.
const OBJECT_CACHE_VERSION: &[u8] = b"pack-object-cache-2";

/// Record: version, class ID (i32 LE), the class tree's [`type_tree_hash`], then the object
/// serialized with that tree.
fn encode_object(class_id: i32, tree_hash: &[u8; 16], value: &[u8]) -> Vec<u8> {
    let mut out = OBJECT_CACHE_VERSION.to_vec();
    out.extend_from_slice(&class_id.to_le_bytes());
    out.extend_from_slice(tree_hash);
    out.extend_from_slice(value);
    out
}

/// File ID of the Texture2D a texture importer makes.
const TEXTURE_FILE_ID: i64 = 2_800_000;
/// File ID of the Cubemap a texture importer makes.
const CUBEMAP_FILE_ID: i64 = 8_900_000;
/// File ID of the Shader a shader importer makes.
const SHADER_FILE_ID: i64 = 4_800_000;

impl PackageSource<'_> {
    /// Where object `path_id` of `guid` would be cached: only for large YAML assets.
    fn object_record(&mut self, guid: &str, path_id: i64) -> Option<PathBuf> {
        let dir = self.object_cache.clone()?;
        let data_hash = match self.data_hashes.get(guid) {
            Some(h) => *h,
            None => {
                let data = self.project.assets.get(guid)?.data.as_deref()?;
                if data.len() < OBJECT_CACHE_MIN || !data.starts_with(b"%YAML") {
                    return None;
                }
                let mut h = Md4::new();
                h.update(data);
                let h = h.finish();
                self.data_hashes.insert(guid.to_owned(), h);
                h
            }
        };
        let mut h = Md4::new();
        for part in [
            OBJECT_CACHE_VERSION,
            PACKED_VERSION,
            &data_hash,
            &path_id.to_le_bytes(),
        ] {
            h.update(&(part.len() as u64).to_le_bytes());
            h.update(part);
        }
        let name: String = h.finish().iter().map(|b| format!("{b:02x}")).collect();
        Some(dir.join(format!("{name}.bin")))
    }

    /// A cached object, if the record is valid for the current type trees.
    fn read_object_record(&self, record: &Path) -> Option<Loaded> {
        let mut bytes = std::fs::read(record).ok()?;
        let b = bytes.strip_prefix(OBJECT_CACHE_VERSION)?;
        let (class_id, b) = b.split_first_chunk::<4>()?;
        let class_id = i32::from_le_bytes(*class_id);
        let (hash, _) = b.split_first_chunk::<16>()?;
        let tree = self.project.trees().class(class_id)?;
        if type_tree_hash(tree.nodes()) != *hash {
            return None;
        }
        bytes.drain(..OBJECT_CACHE_VERSION.len() + 4 + 16);
        Some(Loaded::Packed {
            class_id,
            data: bytes,
        })
    }

    /// Caches an object as the pack wrote it; a failed write only costs a conversion next
    /// time.
    fn write_object_record(&self, record: &Path, class_id: i32, data: &[u8]) {
        let Some(tree) = self.project.trees().class(class_id) else {
            return;
        };
        let out = encode_object(class_id, &type_tree_hash(tree.nodes()), data);
        let tmp = record.with_extension(format!("{}.tmp", std::process::id()));
        if let Some(dir) = record.parent()
            && std::fs::create_dir_all(dir).is_ok()
            && builder::files::write(&tmp, &out).is_ok()
            && std::fs::rename(&tmp, record).is_err()
        {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    /// The MonoScript a DLL script's file ID names, when its class has a tree.
    fn mono_script(&self, file_id: i64) -> Option<Loaded> {
        self.project
            .trees()
            .scripts()
            .iter()
            .find(|s| file_id == i64::from(script_file_id(&s.namespace, &s.class_name)))
            .map(|s| Loaded::MonoScript {
                script: s.class_name.clone(),
            })
    }

    fn texture_settings(&self, guid: &str) -> Result<ImportSettings, String> {
        let a = &self.project.assets[guid];
        let meta = a.meta.as_deref();
        ImportSettings::from_meta(meta.ok_or_else(|| format!("{}: no .meta", a.path))?)
    }

    fn import_texture(&self, guid: &str) -> Result<Imported2D, String> {
        let a = &self.project.assets[guid];
        let path = &a.path;
        let settings = self.texture_settings(guid)?;
        let data = a.data.as_deref();
        let data = data.ok_or_else(|| format!("{path}: no data"))?;
        texture::import_2d_pc_cached(data, &settings, self.texture_cache.as_deref())
            .map_err(|e| format!("{path}: {e}"))
    }

    /// A texture file imported for PC as a Texture2D or Cubemap.
    fn texture(&mut self, guid: &str, path: &str) -> Result<Loaded, String> {
        let ready = self.textures.remove(guid);
        let t = ready.unwrap_or_else(|| self.import_texture(guid))?;
        let settings = self.texture_settings(guid)?;
        let value = builder::texture::texture_2d(
            self.project.trees(),
            &builder::texture::Texture2DDesc {
                name: stem(path),
                width: t.width,
                height: t.height,
                format: t.format,
                cube: settings.cubemap,
                levels: &t.levels,
                srgb: settings.srgb,
                filter: settings.filter as i32,
                aniso: settings.aniso,
                mip_bias: settings.mip_bias,
                wrap: settings.wrap.map(|w| w.max(0)),
            },
        )?;
        Ok(Loaded::Object {
            class_id: if settings.cubemap {
                builder::texture::CUBEMAP
            } else {
                builder::texture::TEXTURE_2D
            },
            value,
        })
    }

    /// Sprite `path_id` of a texture file.
    fn sprite(&mut self, guid: &str, path: &str, path_id: i64) -> Result<Option<Value>, String> {
        let texture = Value::Object(Object {
            type_name: "PPtr<Texture2D>".into(),
            fields: vec![
                ("m_FileID".into(), Value::Int(self.project.file_id_of(guid))),
                ("m_PathID".into(), Value::Int(TEXTURE_FILE_ID)),
            ],
        });
        let a = &self.project.assets[guid];
        let (Some(file), Some(meta)) = (a.data.as_deref(), a.meta.as_deref()) else {
            return Err(format!("{path}: no data or .meta"));
        };
        let id = (guid, path_id);
        crate::sprite::sprite(self.project.trees(), (file, meta), id, stem(path), texture)
            .map_err(|e| format!("{path}: {e}"))
    }

    /// A sound file as an AudioClip.
    fn audio(&self, guid: &str, path: &str) -> Result<Loaded, String> {
        let a = &self.project.assets[guid];
        let settings = match &a.meta {
            Some(m) => crate::audio::ImportSettings::from_meta(m)?,
            None => Default::default(),
        };
        let data = a.data.as_deref().ok_or("no data")?;
        let ext = path.rsplit('.').next().unwrap_or("");
        let clip = crate::audio::import(data, ext, &settings)?;
        Ok(Loaded::Resource {
            class_id: builder::audio::AUDIO_CLIP,
            value: builder::audio::audio_clip(
                self.project.trees(),
                stem(path),
                &clip,
                settings.load,
                settings.preload,
            )?,
            data: builder::audio::bank(&clip)?,
        })
    }

    /// The `.shader` file of a shader asset, where [`Self::with_shaders`] can build it.
    fn shader_file(&self, guid: &str, path_id: i64) -> Option<PathBuf> {
        let dirs = self.shaders.as_ref()?;
        if guid == BUILTIN_EXTRA_GUID {
            let name = builder::builtin_shaders::shader_name(path_id)?;
            return dirs.library.get(name).map(Path::to_path_buf);
        }
        Some(dirs.project_root.join(&self.project.assets.get(guid)?.path))
    }

    fn shader_to_build(&self, s: &ShaderRequest) -> Result<(&ShaderDirs, PathBuf), String> {
        let dirs = self.shaders.as_ref().ok_or("shader building is off")?;
        let file = self
            .shader_file(&s.guid, s.path_id)
            .ok_or_else(|| format!("shader {}:{} is not in the package", s.guid, s.path_id))?;
        Ok((dirs, file))
    }

    /// The shader asset called `name`, as (GUID, file ID): the package's, else Unity's.
    fn shader_by_name(&self, name: &str) -> Option<(String, i64)> {
        let file = self.shaders.as_ref()?.library.get(name)?;
        let root = &self.shaders.as_ref()?.project_root;
        if let Ok(path) = file.strip_prefix(root) {
            let path = path.to_string_lossy().replace('\\', "/");
            return Some((self.project.guid_of(&path)?.to_owned(), SHADER_FILE_ID));
        }
        let text = std::fs::read_to_string(file).ok()?;
        let id = builder::builtin_shaders::shader_id(&shader_name(&text)?)?;
        Some((BUILTIN_EXTRA_GUID.to_owned(), id))
    }
}

/// The file name without its extension.
fn stem(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rsplit_once('.').map_or(file, |(n, _)| n)
}

/// What a binary (non-YAML) asset is, from its extension.
fn binary_kind(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "fbx" | "obj" | "blend" | "dae" => {
            "only the meshes, materials and avatars of model files are packed"
        }
        "shader" => "shaders are built only with PackageSource::with_shaders",
        "cginc" => "include files are not assets",
        _ => "binary assets are not packed yet",
    }
}

impl Source for PackageSource<'_> {
    fn prepare(&mut self, next: &[(&str, i64)]) {
        let mut textures: Vec<&str> = Vec::new();
        let mut documents: Vec<&str> = Vec::new();
        let mut seen = HashSet::new();
        for (guid, path_id) in next {
            let Some(asset) = self.project.assets.get(*guid) else {
                continue;
            };
            let is_texture = texture::is_texture(&asset.path.to_ascii_lowercase());
            let is_imported = matches!(*path_id, TEXTURE_FILE_ID | CUBEMAP_FILE_ID);
            let len = asset.data.as_ref().map_or(0, |d| d.len());
            let list = match (is_texture, is_imported) {
                (true, true) => &mut textures,
                (true, false) => continue,
                // A larger one may be cached, and takes a lot of memory if it isn't.
                _ if len >= OBJECT_CACHE_MIN || self.docs.contains_key(*guid) => continue,
                _ => &mut documents,
            };
            if seen.insert(*guid) {
                list.push(guid);
            }
        }
        let imported = work::map_on(TEXTURE_IMPORTS, &textures, |g| self.import_texture(g));
        let textures = textures.into_iter().map(str::to_owned);
        self.textures.extend(textures.zip(imported));
        let parsed = work::map(&documents, |g| parsed(self.project, g));
        for (guid, parsed) in documents.into_iter().zip(parsed) {
            // One that can't be parsed says so when it is loaded.
            if let Ok((parsed, keyframes)) = parsed {
                self.keep_parsed(guid, parsed, keyframes);
            }
        }
    }

    fn load(&mut self, guid: &str, path_id: i64) -> Result<Option<Loaded>, String> {
        let Some(asset) = self.project.assets.get(guid) else {
            if guid == BUILTIN_EXTRA_GUID {
                let loaded = crate::builtin::load(self.project.trees(), path_id)?;
                return Ok(Some(match loaded {
                    Some(Loaded::Shader) if self.shader_file(guid, path_id).is_none() => {
                        Loaded::Unsupported(format!(
                            "Unity's built-in shader {path_id}: its source is not in the built-in shaders folder"
                        ))
                    }
                    Some(l) => l,
                    None => Loaded::Unsupported(format!(
                        "Unity's built-in asset {path_id} is not packed yet"
                    )),
                }));
            }
            // A script in a DLL (the SDK's, chiefly): its file ID names the class.
            if let Some(script) = self.mono_script(path_id) {
                return Ok(Some(script));
            }
            return Ok(Some(Loaded::Unsupported(format!(
                "asset {guid} is not in the package"
            ))));
        };
        let path = asset.path.clone();
        let cached = self.object_record(guid, path_id);
        if let Some(record) = &cached
            && let Some(loaded) = self.read_object_record(record)
        {
            return Ok(Some(loaded));
        }
        self.parse(guid)?;
        let Some((docs, index)) = &self.docs[guid] else {
            let lower = path.to_ascii_lowercase();
            if crate::texture::is_texture(&lower)
                && matches!(path_id, TEXTURE_FILE_ID | CUBEMAP_FILE_ID)
            {
                // One bad file must not keep the avatar from being built.
                return Ok(Some(match self.texture(guid, &path) {
                    Ok(t) => t,
                    Err(e) => Loaded::Unsupported(format!("texture not packed: {e}")),
                }));
            }
            if crate::texture::is_texture(&lower) {
                return Ok(Some(match self.sprite(guid, &path, path_id) {
                    Ok(Some(value)) => Loaded::Object {
                        class_id: crate::sprite::SPRITE,
                        value,
                    },
                    Ok(None) => Loaded::Unsupported(format!("{path} has no object {path_id}")),
                    Err(e) => Loaded::Unsupported(format!("sprite not packed: {e}")),
                }));
            }
            let ext = lower.rsplit('.').next().unwrap_or("");
            if crate::audio::EXTENSIONS.contains(&ext) && path_id == crate::audio::AUDIO_FILE_ID {
                return Ok(Some(match self.audio(guid, &path) {
                    Ok(a) => a,
                    Err(e) => Loaded::Unsupported(format!("sound not packed: {path}: {e}")),
                }));
            }
            if lower.ends_with(".shader") && path_id == SHADER_FILE_ID && self.shaders.is_some() {
                return Ok(Some(Loaded::Shader));
            }
            if lower.ends_with(".dll")
                && let Some(script) = self.mono_script(path_id)
            {
                return Ok(Some(script));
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
        let docs_len_one = docs.len() == 1;
        let doc = if docs_len_one {
            match self.docs.remove(guid) {
                Some(Some((mut docs, _))) => docs.swap_remove(0),
                _ => unreachable!("parsed above"),
            }
        } else {
            docs[i].clone()
        };
        if doc.stripped {
            return Ok(Some(Loaded::Unsupported(
                "it belongs to a prefab that isn't in the package".into(),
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
        if doc.class_id == 74 {
            let keyframes = self.keyframes.remove(guid);
            return Ok(Some(
                match crate::clip_build::build_document(self.project, &doc, keyframes) {
                    Ok(value) => Loaded::Object {
                        class_id: 74,
                        value,
                    },
                    Err(e) => Loaded::Unsupported(format!("clip not compiled: {path}: {e}")),
                },
            ));
        }
        if doc.class_id == 91 {
            let (docs, _) = self.docs[guid].as_ref().expect("a controller isn't a clip");
            return Ok(Some(
                match crate::controller_build::build_documents(self.project, guid, docs) {
                    Ok(value) => Loaded::Object {
                        class_id: 91,
                        value,
                    },
                    Err(e) => Loaded::Unsupported(format!("controller not compiled: {path}: {e}")),
                },
            ));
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

    fn packed(&mut self, guid: &str, path_id: i64, class_id: i32, data: &[u8]) {
        if let Some(record) = self.object_record(guid, path_id) {
            self.write_object_record(&record, class_id, data);
        }
    }

    fn shader_fallbacks(&mut self, guid: &str, path_id: i64) -> Vec<(String, i64)> {
        let mut chain: Vec<(String, i64)> = Vec::new();
        let mut at = (guid.to_owned(), path_id);
        loop {
            let name = self
                .shader_file(&at.0, at.1)
                .and_then(|f| std::fs::read_to_string(f).ok())
                .and_then(|t| shaderlab::parse(&t).ok())
                .and_then(|s| s.fallback);
            let Some(name) = name else { break };
            // A name nothing has is no fallback, as in Unity.
            let Some(next) = self.shader_by_name(&name) else {
                break;
            };
            if next == (guid.to_owned(), path_id) || chain.contains(&next) {
                break;
            }
            chain.push(next.clone());
            at = next;
        }
        chain
    }

    fn build_shaders(&mut self, shaders: &[ShaderRequest]) -> Vec<Result<ShaderBuild, String>> {
        work::map_on(SHADER_BUILDS, shaders, |s| {
            let (dirs, file) = self.shader_to_build(s)?;
            let path = file.strip_prefix(&dirs.project_root).unwrap_or(&file);
            build_shader_job(
                dirs,
                &ShaderJob {
                    path: path.to_string_lossy().replace('\\', "/"),
                    material_keywords: s.material_keywords.clone(),
                },
            )
        })
    }

    fn textures_read(
        &mut self,
        shader: &ShaderRequest,
        textures: &BTreeSet<String>,
    ) -> Result<BTreeSet<String>, String> {
        let (dirs, file) = self.shader_to_build(shader)?;
        textures_read(dirs, &file, &shader.material_keywords, textures)
    }
}

#[cfg(windows)]
fn build_shader_file(
    dirs: &ShaderDirs,
    file: &Path,
    material_keywords: &[Vec<String>],
) -> Result<ShaderBuild, String> {
    let (text, opts) = shader_source(dirs, file, material_keywords)?;
    let built = builder::shader::build_shader(&text, &opts)?;
    Ok(ShaderBuild {
        json: built.json,
        textures: built.textures,
        warnings: built.warnings,
    })
}

#[cfg(windows)]
fn textures_read(
    dirs: &ShaderDirs,
    file: &Path,
    material_keywords: &[Vec<String>],
    textures: &BTreeSet<String>,
) -> Result<BTreeSet<String>, String> {
    let (text, opts) = shader_source(dirs, file, material_keywords)?;
    builder::shader::textures_read(&text, &opts, textures)
}

#[cfg(windows)]
fn shader_source(
    dirs: &ShaderDirs,
    file: &Path,
    material_keywords: &[Vec<String>],
) -> Result<(String, builder::shader::ShaderOptions), String> {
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
        library: dirs.library.clone(),
        stop: dirs.stop.clone(),
    };
    Ok((text, opts))
}

#[cfg(not(windows))]
const NEEDS_WINDOWS: &str = "building shaders needs Windows (d3dcompiler_47.dll)";

#[cfg(not(windows))]
fn build_shader_file(_: &ShaderDirs, _: &Path, _: &[Vec<String>]) -> Result<ShaderBuild, String> {
    Err(NEEDS_WINDOWS.into())
}

#[cfg(not(windows))]
fn textures_read(
    _: &ShaderDirs,
    _: &Path,
    _: &[Vec<String>],
    _: &BTreeSet<String>,
) -> Result<BTreeSet<String>, String> {
    Err(NEEDS_WINDOWS.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unitypackage::PackageAsset;
    use unity_assets::value::Value;

    #[test]
    fn packed_large_yaml_objects_are_cached_and_read_back_equal() {
        let dir = std::env::temp_dir().join(format!("unbound-objects-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let yaml = format!(
            "%YAML 1.1\n%TAG !u! tag:unity3d.com,2011:\n--- !u!43 &4300000\nMesh:\n  m_Name: Big\n  m_IndexBuffer: {}\n",
            "0100".repeat(OBJECT_CACHE_MIN / 4 + 1)
        );
        let asset = PackageAsset {
            path: "Assets/Big.asset".into(),
            data: Some(yaml.into_bytes().into()),
            meta: None,
        };
        let mut project = Project::from_assets([("m".to_string(), asset)].into());
        let mut source = PackageSource::new(&mut project).with_object_cache(&dir);
        let Some(Loaded::Object { class_id, value }) = source.load("m", 4_300_000).unwrap() else {
            panic!("not an object");
        };
        assert_eq!(class_id, 43);
        assert!(matches!(value.get("m_Name"), Some(Value::String(n)) if n == "Big"));
        // What the pack would write; nothing is cached until it hands it back.
        let tree = source.project.trees().class(43).unwrap();
        let data = unity_assets::write::write_value(tree, &value).unwrap();
        assert!(!dir.exists());
        source.packed("m", 4_300_000, 43, &data);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let mut source = PackageSource::new(&mut project).with_object_cache(&dir);
        match source.load("m", 4_300_000).unwrap() {
            Some(Loaded::Packed { class_id, data: d }) => {
                assert_eq!(class_id, 43);
                assert_eq!(d, data);
            }
            other => panic!("not cached: {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shader_jobs_group_materials_by_package_shader() {
        let asset = |path: &str| PackageAsset {
            path: path.into(),
            data: Some([].into()),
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
