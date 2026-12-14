//! Bundle-level loading: SerializedFiles, resources and PPtr resolution (spec §7).

use crate::bundle::{BundleHeader, UnityFsBundle};
use crate::classes::{
    shader_name, AssetBundleManifest, GameObject, Material, MeshFilter, MeshRenderer, PPtr,
    SkinnedMeshRenderer, StreamingInfo, Transform,
};
use crate::error::{Error, Result};
use crate::lighting::{
    Light, LightProbes, LightmapSettings, ReflectionProbe, RenderSettings, Skybox,
};
use crate::mesh::Mesh;
use crate::particles::{
    ParticleSystem, ParticleSystemRenderer, CLASS_PARTICLE_SYSTEM, CLASS_PARTICLE_SYSTEM_RENDERER,
};
use crate::serialized::{basename, class_id, is_serialized_file, ObjectInfo, SerializedFile};
use crate::texture::{Cubemap, RgbaImage, Texture2D};
use crate::value::{ReadLimits, Value};
use crate::version::UnityVersion;
use crate::LoadOptions;

/// A reference to an object inside a [`LoadedBundle`]: file index plus path ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectRef {
    /// Index into [`LoadedBundle::files`].
    pub file: usize,
    /// Path ID within that file.
    pub path_id: i64,
}

/// A SerializedFile together with its directory node name.
#[derive(Debug)]
pub struct NamedFile {
    /// Node path, e.g. `"CAB-<hash>"`.
    pub name: String,
    /// Parsed file.
    pub file: SerializedFile,
}

/// A fully loaded bundle: all SerializedFiles parsed, raw resources kept in memory.
#[derive(Debug)]
pub struct LoadedBundle {
    header: BundleHeader,
    engine: Option<UnityVersion>,
    files: Vec<NamedFile>,
    resources: Vec<(String, Vec<u8>)>,
    limits: ReadLimits,
}

impl LoadedBundle {
    /// Parses a UnityFS bundle from memory and loads every node.
    pub fn from_bytes(data: Vec<u8>, opts: &LoadOptions) -> Result<Self> {
        let bundle = UnityFsBundle::parse(data, opts)?;
        Self::from_bundle(&bundle, opts)
    }

    /// Loads every node of an already parsed bundle.
    pub fn from_bundle(bundle: &UnityFsBundle, opts: &LoadOptions) -> Result<Self> {
        let datas = bundle.read_all_nodes()?;
        let mut files = Vec::new();
        let mut resources = Vec::new();
        for (node, data) in bundle.nodes().iter().zip(datas) {
            if is_serialized_file(&data) {
                files.push(NamedFile {
                    name: node.path.clone(),
                    file: SerializedFile::parse(data)?,
                });
                continue;
            }
            if node.is_serialized_file_flag() {
                // SPEC-GAP: §2.3/§9 flag 0x4 reliability unknown; flagged nodes failing the
                // sanity check are still tried, and kept as raw resources if parsing fails.
                match SerializedFile::parse(data.clone()) {
                    Ok(file) => {
                        files.push(NamedFile {
                            name: node.path.clone(),
                            file,
                        });
                        continue;
                    }
                    Err(e) => {
                        tracing::warn!(node = %node.path, error = %e, "flagged SerializedFile failed to parse; kept as resource");
                    }
                }
            }
            resources.push((node.path.clone(), data));
        }
        let engine = UnityVersion::parse(&bundle.header().unity_revision).or_else(|| {
            files
                .first()
                .and_then(|f| UnityVersion::parse(&f.file.unity_version))
        });
        Ok(Self {
            header: bundle.header().clone(),
            engine,
            files,
            resources,
            limits: opts.read_limits(),
        })
    }

    /// The bundle header.
    pub fn header(&self) -> &BundleHeader {
        &self.header
    }

    /// Engine version, when parsable.
    pub fn engine_version(&self) -> Option<UnityVersion> {
        self.engine
    }

    /// Parsed SerializedFiles.
    pub fn files(&self) -> &[NamedFile] {
        &self.files
    }

    /// Raw resource nodes (`.resS`, `.resource`, ...).
    pub fn resources(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.resources
            .iter()
            .map(|(n, d)| (n.as_str(), d.as_slice()))
    }

    /// Finds a resource node by path, matching the basename case-insensitively and trying the
    /// `.resS` / `.resource` / `.assets.resS` variants (spec §6.9).
    pub fn resource(&self, path: &str) -> Option<&[u8]> {
        let base = basename(path);
        let stem = [".assets.resS", ".resS", ".resource"]
            .iter()
            .find_map(|ext| {
                base.len()
                    .checked_sub(ext.len())
                    .filter(|&i| base.is_char_boundary(i) && base[i..].eq_ignore_ascii_case(ext))
                    .map(|i| &base[..i])
            })
            .unwrap_or(base);
        let mut candidates = vec![base.to_owned()];
        for ext in [".resS", ".resource", ".assets.resS"] {
            candidates.push(format!("{stem}{ext}"));
        }
        candidates.iter().find_map(|c| {
            self.resources
                .iter()
                .find(|(n, _)| basename(n).eq_ignore_ascii_case(c))
                .map(|(_, d)| d.as_slice())
        })
    }

    /// Reads the bytes a [`StreamingInfo`] points at.
    pub fn read_stream(&self, s: &StreamingInfo) -> Result<&[u8]> {
        let data = self
            .resource(&s.path)
            .ok_or_else(|| Error::ResourceNotFound(s.path.clone()))?;
        let start = usize::try_from(s.offset).map_err(|_| Error::limit("stream offset"))?;
        let end = start
            .checked_add(s.size as usize)
            .filter(|&e| e <= data.len())
            .ok_or_else(|| {
                Error::malformed(format!("stream range outside resource {:?}", s.path))
            })?;
        Ok(&data[start..end])
    }

    /// Resolves a PPtr seen in file `from` (spec §1). Returns `None` for null references and for
    /// files not present in this bundle (e.g. Unity built-in resources).
    pub fn resolve(&self, from: usize, p: PPtr) -> Option<ObjectRef> {
        if p.is_null() {
            return None;
        }
        let file = if p.file_id == 0 {
            from
        } else {
            let ext = self
                .files
                .get(from)?
                .file
                .externals
                .get(usize::try_from(p.file_id.checked_sub(1)?).ok()?)?;
            let name = ext.file_name();
            self.files
                .iter()
                .position(|f| basename(&f.name).eq_ignore_ascii_case(name))?
        };
        self.files.get(file)?.file.object(p.path_id)?;
        Some(ObjectRef {
            file,
            path_id: p.path_id,
        })
    }

    /// Like [`resolve`](Self::resolve) but errors when the target is missing.
    pub fn resolve_required(&self, from: usize, p: PPtr) -> Result<ObjectRef> {
        self.resolve(from, p).ok_or(Error::UnresolvedPPtr {
            file_id: p.file_id,
            path_id: p.path_id,
        })
    }

    /// Object table entry for a reference.
    pub fn object_info(&self, r: ObjectRef) -> Option<&ObjectInfo> {
        self.files.get(r.file)?.file.object(r.path_id)
    }

    /// ClassID of a referenced object.
    pub fn class_id(&self, r: ObjectRef) -> Option<i32> {
        self.object_info(r).map(|o| o.class_id)
    }

    /// All objects of a class across all files.
    pub fn objects_of_class(&self, class: i32) -> impl Iterator<Item = ObjectRef> + '_ {
        self.files.iter().enumerate().flat_map(move |(fi, f)| {
            f.file
                .objects
                .iter()
                .filter(move |o| o.class_id == class)
                .map(move |o| ObjectRef {
                    file: fi,
                    path_id: o.path_id,
                })
        })
    }

    /// The first object of a class (file order, then object-table order), e.g. a scene's
    /// RenderSettings or LightmapSettings.
    pub fn first_of_class(&self, class: i32) -> Option<ObjectRef> {
        self.objects_of_class(class).next()
    }

    /// Decodes any object through its type tree.
    pub fn read_value(&self, r: ObjectRef) -> Result<Value> {
        let f = &self
            .files
            .get(r.file)
            .ok_or(Error::UnresolvedPPtr {
                file_id: -1,
                path_id: r.path_id,
            })?
            .file;
        let info = f.object(r.path_id).ok_or(Error::UnresolvedPPtr {
            file_id: 0,
            path_id: r.path_id,
        })?;
        f.read_value(info, &self.limits)
    }

    fn typed(&self, r: ObjectRef, classes: &[i32]) -> Result<Value> {
        let actual = self.class_id(r).ok_or(Error::UnresolvedPPtr {
            file_id: 0,
            path_id: r.path_id,
        })?;
        if !classes.contains(&actual) {
            return Err(Error::WrongClass {
                expected: classes[0],
                actual,
            });
        }
        self.read_value(r)
    }

    /// Reads a GameObject.
    pub fn game_object(&self, r: ObjectRef) -> Result<GameObject> {
        GameObject::from_value(&self.typed(r, &[class_id::GAME_OBJECT])?)
    }

    /// Reads a Transform or RectTransform.
    pub fn transform(&self, r: ObjectRef) -> Result<Transform> {
        Transform::from_value(&self.typed(r, &[class_id::TRANSFORM, class_id::RECT_TRANSFORM])?)
    }

    /// Reads a MeshFilter.
    pub fn mesh_filter(&self, r: ObjectRef) -> Result<MeshFilter> {
        MeshFilter::from_value(&self.typed(r, &[class_id::MESH_FILTER])?)
    }

    /// Reads a MeshRenderer.
    pub fn mesh_renderer(&self, r: ObjectRef) -> Result<MeshRenderer> {
        MeshRenderer::from_value(&self.typed(r, &[class_id::MESH_RENDERER])?)
    }

    /// Reads a SkinnedMeshRenderer.
    pub fn skinned_mesh_renderer(&self, r: ObjectRef) -> Result<SkinnedMeshRenderer> {
        SkinnedMeshRenderer::from_value(&self.typed(r, &[class_id::SKINNED_MESH_RENDERER])?)
    }

    /// Reads a Material.
    pub fn material(&self, r: ObjectRef) -> Result<Material> {
        Material::from_value(&self.typed(r, &[class_id::MATERIAL])?)
    }

    /// Shader name for a Shader object (spec §6.11).
    pub fn shader_name(&self, r: ObjectRef) -> Result<Option<String>> {
        Ok(shader_name(&self.typed(r, &[class_id::SHADER])?))
    }

    /// Reads and decodes a Mesh, resolving streamed vertex data from `.resS` nodes.
    pub fn mesh(&self, r: ObjectRef) -> Result<Mesh> {
        let v = self.typed(r, &[class_id::MESH])?;
        let endian = self.files[r.file].file.header.endian;
        let ext = match Mesh::stream_info(&v) {
            Some(s) if s.size > 0 => Some(self.read_stream(&s)?),
            _ => None,
        };
        Mesh::from_value(&v, endian, ext)
    }

    /// Reads Texture2D metadata.
    pub fn texture2d(&self, r: ObjectRef) -> Result<Texture2D> {
        Texture2D::from_value(&self.typed(r, &[class_id::TEXTURE_2D])?)
    }

    /// Raw pixel bytes (all mips) of a texture, inline or streamed.
    pub fn texture_data<'a>(&'a self, t: &'a Texture2D) -> Result<&'a [u8]> {
        if !t.image_data.is_empty() {
            return Ok(&t.image_data);
        }
        match &t.stream_data {
            Some(s) => self.read_stream(s),
            None => Ok(&[]),
        }
    }

    /// Reads a Texture2D and decodes its first mip to RGBA8.
    pub fn texture_rgba(&self, r: ObjectRef) -> Result<RgbaImage> {
        let t = self.texture2d(r)?;
        let data = self.texture_data(&t)?;
        t.decode_mip0(data, self.engine)
    }

    /// Reads Cubemap metadata (class 89). Its pixel bytes, six faces each with all their mips, come
    /// from [`texture_data`](Self::texture_data) on [`Cubemap::texture`], inline or streamed.
    pub fn cubemap(&self, r: ObjectRef) -> Result<Cubemap> {
        Cubemap::from_value(&self.typed(r, &[class_id::CUBEMAP])?)
    }

    /// The AssetBundle manifest object (class 142), if present.
    pub fn manifest(&self) -> Result<Option<(ObjectRef, AssetBundleManifest)>> {
        let Some(r) = self.objects_of_class(class_id::ASSET_BUNDLE).next() else {
            return Ok(None);
        };
        let v = self.read_value(r)?;
        Ok(Some((r, AssetBundleManifest::from_value(&v)?)))
    }

    /// Reads LightmapSettings (class 157).
    pub fn lightmap_settings(&self, r: ObjectRef) -> Result<LightmapSettings> {
        LightmapSettings::from_value(&self.typed(r, &[class_id::LIGHTMAP_SETTINGS])?)
    }

    /// Reads RenderSettings (class 104).
    pub fn render_settings(&self, r: ObjectRef) -> Result<RenderSettings> {
        RenderSettings::from_value(&self.typed(r, &[class_id::RENDER_SETTINGS])?)
    }

    /// Reads LightProbes (class 258, or Unity 4's class 197).
    pub fn light_probes(&self, r: ObjectRef) -> Result<LightProbes> {
        LightProbes::from_value(
            &self.typed(r, &[class_id::LIGHT_PROBES, class_id::LIGHT_PROBES_LEGACY])?,
        )
    }

    /// Reads a Light (class 108).
    pub fn light(&self, r: ObjectRef) -> Result<Light> {
        Light::from_value(&self.typed(r, &[class_id::LIGHT])?)
    }

    /// Reads a ReflectionProbe (class 215).
    pub fn reflection_probe(&self, r: ObjectRef) -> Result<ReflectionProbe> {
        ReflectionProbe::from_value(&self.typed(r, &[class_id::REFLECTION_PROBE])?)
    }

    /// Reads a Skybox component (class 45).
    pub fn skybox(&self, r: ObjectRef) -> Result<Skybox> {
        Skybox::from_value(&self.typed(r, &[class_id::SKYBOX])?)
    }

    /// Reads a ParticleSystem (class 198).
    pub fn particle_system(&self, r: ObjectRef) -> Result<ParticleSystem> {
        ParticleSystem::from_value(&self.typed(r, &[CLASS_PARTICLE_SYSTEM])?)
    }

    /// Reads a ParticleSystemRenderer (class 199).
    pub fn particle_system_renderer(&self, r: ObjectRef) -> Result<ParticleSystemRenderer> {
        ParticleSystemRenderer::from_value(&self.typed(r, &[CLASS_PARTICLE_SYSTEM_RENDERER])?)
    }

    /// Reads a LineRenderer (class 120).
    pub fn line_renderer(&self, r: ObjectRef) -> Result<crate::lines::LineRenderer> {
        crate::lines::LineRenderer::from_value(
            &self.typed(r, &[crate::lines::CLASS_LINE_RENDERER])?,
        )
    }
}
