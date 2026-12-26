//! A model file as Unity assets: the objects of its prefab, and its meshes, materials,
//! pictures and avatar as assets of their own.

use std::collections::{HashMap, HashSet};

use unity_assets::classes::Aabb;
use unity_assets::typehash::Md4;

use super::settings::{AssetRef, FileIds, Rig, Settings};
use super::{Material, Model, TextureRef, Toon, avatar, fbx, ids};
use crate::flatten::native_asset;
use crate::mesh_yaml::{MESH_FILE_ID, skinned_bounds};
use crate::parallel;
use crate::project::Project;
use crate::unitypackage::PackageAsset;
use crate::yaml::{Document, Node as Yaml};
use crate::yaml_edit::{YamlFile, asset_ref, color, flag, float, local_ref, map_of, text, vector};

pub const AVATAR_FILE_ID: i64 = 9_000_000;
pub const MATERIAL_FILE_ID: i64 = 2_100_000;
const TEXTURE_FILE_ID: i64 = 2_800_000;

/// A model file brought into the project.
pub struct Imported {
    /// The objects of the model's prefab.
    pub objects: Vec<Document>,
    /// New assets, by GUID.
    pub assets: Vec<(String, PackageAsset)>,
    /// The new asset for each asset ID of the model file.
    pub ids: HashMap<i64, AssetRef>,
    pub warnings: Vec<String>,
}

/// A model and what it is called in the project.
pub struct Source<'a> {
    pub project: &'a Project,
    pub model: &'a Model,
    pub settings: &'a Settings,
    pub path: &'a str,
    pub guid: &'a str,
}

/// Whether a file is a model Unity imports by itself, so that prefabs refer to it.
pub fn is_model(path: &str) -> bool {
    let extension = path.rsplit('.').next().unwrap_or_default();
    extension.eq_ignore_ascii_case("fbx")
}

/// The file name without folders and extension.
pub(crate) fn stem(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rsplit_once('.').map_or(file, |(n, _)| n)
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(f, _)| f)
}

/// Imports the model file `guid` of the project.
pub fn import(project: &Project, guid: &str) -> Result<Imported, String> {
    let asset = project.assets.get(guid).ok_or("not in the package")?;
    let data = asset.data.as_deref().ok_or("the file has no content")?;
    let settings = match &asset.meta {
        Some(meta) => {
            let text = std::str::from_utf8(meta).map_err(|e| format!(".meta: {e}"))?;
            Settings::from_meta(text)?
        }
        None => Settings::default(),
    };
    let mut model = fbx::read(data, &settings)?;
    model.nodes[0].name = stem(&asset.path).to_owned();
    Ok(convert(&Source {
        project,
        model: &model,
        settings: &settings,
        path: &asset.path,
        guid,
    }))
}

/// Makes a model's assets and objects.
pub fn convert(source: &Source) -> Imported {
    let mut maker = Maker {
        project: source.project,
        model: source.model,
        settings: source.settings,
        path: source.path,
        guid: source.guid,
        files: HashSet::new(),
        out: Imported {
            objects: Vec::new(),
            assets: Vec::new(),
            ids: HashMap::new(),
            warnings: source.model.warnings.clone(),
        },
    };
    maker.make();
    maker.out
}

struct Maker<'a> {
    project: &'a Project,
    model: &'a Model,
    settings: &'a Settings,
    path: &'a str,
    guid: &'a str,
    /// Paths of the new assets in lower case.
    files: HashSet<String>,
    out: Imported,
}

/// What every object in a prefab starts with.
fn object(fields: impl IntoIterator<Item = (&'static str, Yaml)>) -> Yaml {
    let none = |k: &str| (k.to_owned(), local_ref(0));
    let mut all = vec![
        ("m_ObjectHideFlags".to_owned(), text(0)),
        none("m_CorrespondingSourceObject"),
        none("m_PrefabInstance"),
        none("m_PrefabAsset"),
    ];
    all.extend(fields.into_iter().map(|(k, v)| (k.to_owned(), v)));
    Yaml::Map(all)
}

impl Maker<'_> {
    fn make(&mut self) {
        let materials = self.materials();
        let meshes = self.meshes();
        let avatar = self.avatar();
        self.objects(&materials, &meshes, avatar);
    }

    /// Adds an asset file next to the model, in a folder named like it.
    fn add(&mut self, name: &str, extension: &str, main: i64, data: Vec<u8>) -> AssetRef {
        let (path, guid) = self.free_file(name, extension);
        let asset = native_asset(path, &guid, main, data);
        self.out.assets.push((guid.clone(), asset));
        AssetRef {
            guid,
            file_id: main,
        }
    }

    fn free_file(&mut self, name: &str, extension: &str) -> (String, String) {
        let name: String = name
            .chars()
            .map(|c| {
                if c.is_control() || r#"/\:*?"<>|"#.contains(c) {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        let name = match name.trim().trim_end_matches('.') {
            "" => "Unnamed",
            n => n,
        };
        let base = format!("{}/{}", folder(self.path), stem(self.path));
        let path = (0..)
            .map(|n| match n {
                0 => format!("{base}/{name}.{extension}"),
                n => format!("{base}/{name} {n}.{extension}"),
            })
            .find(|p| self.files.insert(p.to_lowercase()))
            .expect("some name is free");
        let mut h = Md4::new();
        for part in ["unbound-model", self.guid, &path[base.len()..]] {
            h.update(part.as_bytes());
            h.update(&[0]);
        }
        let guid = h.finish().iter().map(|b| format!("{b:02x}")).collect();
        (path, guid)
    }

    fn yaml(
        &mut self,
        class: (i32, &str),
        name: &str,
        extension: &str,
        id: i64,
        body: &Yaml,
    ) -> Option<AssetRef> {
        let mut file = YamlFile::new();
        if let Err(e) = file.push(class.0, id, class.1, body) {
            self.out.warnings.push(format!("{name}: {e}"));
            return None;
        }
        Some(self.add(name, extension, id, file.to_bytes()))
    }

    /// The model file's own ID of an asset or of the `path`'s object.
    fn id_in_file(&self, class: (i32, &str), name: &str, hashed: i64) -> i64 {
        match &self.settings.file_ids {
            FileIds::Hashed => hashed,
            FileIds::Listed(ids) => {
                let id = ids.get(&(class.0, name.to_owned()));
                id.copied().unwrap_or(hashed)
            }
        }
    }

    fn meshes(&mut self) -> Vec<AssetRef> {
        let mut copies: HashMap<&str, u32> = HashMap::new();
        let model = self.model;
        let mut out = Vec::with_capacity(model.meshes.len());
        let indices: Vec<usize> = (0..model.meshes.len()).collect();
        let made = parallel::map(&indices, |&i| {
            crate::mesh_cache::encode(&model.build_mesh(i, &self.settings.build))
        });
        for (g, data) in model.meshes.iter().zip(made) {
            let to = self.add(&g.name, "asset", MESH_FILE_ID, data);
            let copy = copies.entry(&g.name).or_insert(0);
            let hashed = ids::asset_id("Mesh", &g.name, *copy);
            *copy += 1;
            let id = self.id_in_file((43, "Mesh"), &g.name, hashed);
            self.out.ids.insert(id, to.clone());
            out.push(to);
        }
        out
    }

    fn avatar(&mut self) -> Option<AssetRef> {
        if self.settings.rig != Rig::Humanoid {
            return None;
        }
        if let Some(borrowed) = &self.settings.borrowed_avatar
            && borrowed.guid != self.guid
        {
            return Some(borrowed.clone());
        }
        let described = if self.settings.human.bones.is_empty() {
            avatar::describe(self.model)
        } else {
            Ok(self.settings.human.clone())
        };
        let body = match described.and_then(|d| avatar::build(self.model, Some(&d))) {
            Ok(b) => b,
            Err(e) => {
                let warning = format!("{}: no humanoid avatar: {e}", self.path);
                self.out.warnings.push(warning);
                return None;
            }
        };
        let name = format!("{}Avatar", self.model.nodes[0].name);
        let to = self.yaml((90, "Avatar"), &name, "asset", AVATAR_FILE_ID, &body)?;
        self.out.ids.insert(AVATAR_FILE_ID, to.clone());
        Some(to)
    }

    /// The material each of the model's stands for.
    fn materials(&mut self) -> Vec<Option<AssetRef>> {
        if !self.settings.materials {
            return self.model.materials.iter().map(|_| None).collect();
        }
        let mut textures: Vec<Option<AssetRef>> = vec![None; self.model.textures.len()];
        let model = self.model;
        let used: HashSet<usize> = {
            let of_nodes = model.nodes.iter().flat_map(|n| &n.materials);
            of_nodes.flatten().copied().collect()
        };
        let mut out = Vec::with_capacity(model.materials.len());
        for (i, m) in model.materials.iter().enumerate() {
            let hashed = ids::asset_id("Material", &m.name, 0);
            let id = self.id_in_file((21, "Material"), &m.name, hashed);
            let to = match self.replacement(m) {
                Some(r) => Some(r),
                None if used.contains(&i) => self.material(m, &mut textures),
                None => None,
            };
            if let Some(to) = &to {
                self.out.ids.insert(id, to.clone());
            }
            out.push(to);
        }
        out
    }

    /// The project's material for one of the model's.
    fn replacement(&self, m: &Material) -> Option<AssetRef> {
        if let Some(r) = self.settings.material(&m.name) {
            return Some(r.clone());
        }
        if !self.settings.search_materials {
            return None;
        }
        let texture = match &m.main_texture {
            Some(TextureRef::File(f)) => Some(stem(f).to_owned()),
            _ => None,
        };
        let names = [
            Some(m.name.clone()),
            texture,
            Some(format!("{}-{}", stem(self.path), m.name)),
        ];
        let mut names = names.into_iter().flatten();
        let guid = names.find_map(|n| self.nearest(&format!("{n}.mat")))?;
        Some(AssetRef {
            guid,
            file_id: MATERIAL_FILE_ID,
        })
    }

    /// The GUID of the file called `name` whose folder is closest to the model's.
    fn nearest(&self, name: &str) -> Option<String> {
        let here: Vec<&str> = folder(self.path).split('/').collect();
        let distance = |path: &str| {
            let there: Vec<&str> = folder(path).split('/').collect();
            let shared = here.iter().zip(&there).take_while(|(a, b)| a == b).count();
            here.len() + there.len() - 2 * shared
        };
        let assets = self.project.assets.iter();
        let named = assets.filter(|(_, a)| {
            let file = a.path.rsplit('/').next().unwrap_or_default();
            file.eq_ignore_ascii_case(name)
        });
        let nearest = named.min_by_key(|(_, a)| (distance(&a.path), a.path.as_str()));
        nearest.map(|(g, _)| g.clone())
    }

    fn texture(
        &mut self,
        r: &TextureRef,
        normal_map: bool,
        made: &mut [Option<AssetRef>],
    ) -> Option<AssetRef> {
        let i = match r {
            TextureRef::File(name) => {
                return self.nearest(name).map(|guid| AssetRef {
                    guid,
                    file_id: TEXTURE_FILE_ID,
                });
            }
            TextureRef::Embedded(i) => *i,
        };
        if let Some(t) = &made[i] {
            return Some(t.clone());
        }
        let t = &self.model.textures[i];
        let (path, guid) = self.free_file(&t.name, &t.extension);
        let meta = format!(
            "fileFormatVersion: 2\nguid: {guid}\nTextureImporter:\n  mipmaps:\n    \
             enableMipMap: 1\n    sRGBTexture: {}\n  textureType: {}\n  \
             alphaIsTransparency: 1\n  maxTextureSize: 4096\n",
            u8::from(!normal_map),
            u8::from(normal_map),
        );
        let asset = PackageAsset {
            path,
            data: Some(t.data.clone().into()),
            meta: Some(meta.into_bytes().into()),
        };
        self.out.assets.push((guid.clone(), asset));
        made[i] = Some(AssetRef {
            guid,
            file_id: TEXTURE_FILE_ID,
        });
        made[i].clone()
    }

    fn material(&mut self, m: &Material, made: &mut [Option<AssetRef>]) -> Option<AssetRef> {
        let mut slot = |r: &Option<TextureRef>, normal_map| {
            r.as_ref().and_then(|r| self.texture(r, normal_map, made))
        };
        let textures = [
            ("_MainTex", slot(&m.main_texture, false)),
            ("_BumpMap", slot(&m.normal_texture, true)),
            ("_EmissionMap", slot(&m.emission_texture, false)),
        ];
        let body = match &m.toon {
            Some(toon) => {
                let more = [
                    ("_ShadeTexture", slot(&toon.shade_texture, false)),
                    ("_OutlineWidthTexture", slot(&toon.outline_texture, false)),
                    ("_SphereMap", slot(&toon.sphere, false)),
                ];
                let textures: Vec<TextureSlot> = textures.into_iter().chain(more).collect();
                let shader = self.toon_shader(toon.outline > 0.0);
                toon_material(m, toon, shader, &textures)
            }
            None => standard_material(m, &textures),
        };
        self.yaml((21, "Material"), &m.name, "mat", MATERIAL_FILE_ID, &body)
    }

    /// Our toon shader, added to the project when a material first uses it.
    fn toon_shader(&mut self, with_outline: bool) -> Yaml {
        const INCLUDE: ShaderFile = (
            "Toon.cginc",
            "b0f4d1a7c2e94d3f8a6b5c1e7d902f10",
            include_str!("../../assets/toon/Toon.cginc"),
        );
        const PLAIN: ShaderFile = (
            "Toon.shader",
            "b0f4d1a7c2e94d3f8a6b5c1e7d902f11",
            include_str!("../../assets/toon/Toon.shader"),
        );
        const OUTLINED: ShaderFile = (
            "ToonOutline.shader",
            "b0f4d1a7c2e94d3f8a6b5c1e7d902f12",
            include_str!("../../assets/toon/ToonOutline.shader"),
        );
        const SHADER_FILE_ID: i64 = 4_800_000;
        let shader = if with_outline { OUTLINED } else { PLAIN };
        for (name, guid, source) in [INCLUDE, shader] {
            if self.out.assets.iter().any(|(g, _)| g == guid) {
                continue;
            }
            let asset = PackageAsset {
                path: format!("Assets/Unbound/Toon/{name}"),
                data: Some(source.as_bytes().to_vec().into()),
                meta: Some(shader_meta(name, guid).into_bytes().into()),
            };
            self.out.assets.push((guid.to_owned(), asset));
        }
        asset_ref(SHADER_FILE_ID, shader.1, 3)
    }

    fn objects(
        &mut self,
        materials: &[Option<AssetRef>],
        meshes: &[AssetRef],
        avatar: Option<AssetRef>,
    ) {
        let model = self.model;
        let mut taken: HashSet<i64> = HashSet::new();
        let mut free = |mut id: i64| {
            while id == 0 || !taken.insert(id) {
                id = id.wrapping_add(1);
            }
            id
        };
        let paths: Vec<String> = (0..model.nodes.len()).map(|n| model.path(n)).collect();
        let listed = |n: usize| match n {
            0 => "//RootNode",
            _ => model.nodes[n].name.as_str(),
        };
        let mut component = |maker: &Self, n: usize, class: (i32, &str)| {
            let hashed = ids::component_id(&paths[n], class.1);
            free(maker.id_in_file(class, listed(n), hashed))
        };
        let transforms: Vec<i64> = (0..model.nodes.len())
            .map(|n| component(self, n, (4, "Transform")))
            .collect();
        for (n, node) in model.nodes.iter().enumerate() {
            let object_id = {
                let hashed = ids::object_id(&paths[n]);
                self.id_in_file((1, "GameObject"), listed(n), hashed)
            };
            let mut parts = vec![transforms[n]];
            let mut documents = vec![document(
                (4, "Transform"),
                transforms[n],
                object([
                    ("m_GameObject", local_ref(object_id)),
                    ("serializedVersion", text(2)),
                    ("m_LocalRotation", vector(&node.local.rotation)),
                    ("m_LocalPosition", vector(&node.local.position)),
                    ("m_LocalScale", vector(&node.local.scale)),
                    ("m_ConstrainProportionsScale", text(0)),
                    (
                        "m_Children",
                        Yaml::Seq(
                            node.children
                                .iter()
                                .map(|&c| local_ref(transforms[c]))
                                .collect(),
                        ),
                    ),
                    (
                        "m_Father",
                        local_ref(node.parent.map_or(0, |p| transforms[p])),
                    ),
                    ("m_LocalEulerAnglesHint", vector(&[0.0; 3])),
                ]),
            )];
            if n == 0 && self.settings.rig != Rig::None {
                let id = component(self, n, (95, "Animator"));
                parts.push(id);
                let avatar = avatar.as_ref();
                let avatar =
                    avatar.map_or_else(|| local_ref(0), |a| asset_ref(a.file_id, &a.guid, 2));
                documents.push(document((95, "Animator"), id, animator(object_id, avatar)));
            }
            if let Some(mesh) = node.mesh {
                let g = &model.meshes[mesh];
                let mesh_ref = asset_ref(MESH_FILE_ID, &meshes[mesh].guid, 2);
                let slots = node.materials.iter().map(|m| {
                    let of = m.and_then(|m| materials[m].as_ref());
                    of.map_or_else(|| local_ref(0), |m| asset_ref(m.file_id, &m.guid, 2))
                });
                let slots = Yaml::Seq(slots.collect());
                if g.skin.is_some() || !g.shapes.is_empty() {
                    let class = (137, "SkinnedMeshRenderer");
                    let id = component(self, n, class);
                    parts.push(id);
                    let mut fields = renderer(object_id, node.visible, slots);
                    fields.extend(self.skinned(mesh, mesh_ref, &transforms));
                    documents.push(document(class, id, object(fields)));
                } else {
                    let class = (33, "MeshFilter");
                    let id = component(self, n, class);
                    parts.push(id);
                    let fields = [("m_GameObject", local_ref(object_id)), ("m_Mesh", mesh_ref)];
                    documents.push(document(class, id, object(fields)));
                    let class = (23, "MeshRenderer");
                    let id = component(self, n, class);
                    parts.push(id);
                    let mut fields = renderer(object_id, node.visible, slots);
                    fields.push(("m_AdditionalVertexStreams", local_ref(0)));
                    documents.push(document(class, id, object(fields)));
                }
            }
            let entry = |c| map_of([("component", local_ref(c))]);
            let fields = [
                ("serializedVersion", text(6)),
                (
                    "m_Component",
                    Yaml::Seq(parts.into_iter().map(entry).collect()),
                ),
                ("m_Layer", text(0)),
                ("m_Name", text(&node.name)),
                ("m_TagString", text("Untagged")),
                ("m_Icon", local_ref(0)),
                ("m_NavMeshLayer", text(0)),
                ("m_StaticEditorFlags", text(0)),
                ("m_IsActive", flag(true)),
            ];
            let class = (1, "GameObject");
            self.out
                .objects
                .push(document(class, object_id, object(fields)));
            self.out.objects.append(&mut documents);
        }
    }

    /// What a SkinnedMeshRenderer has besides other renderers' fields.
    fn skinned(
        &self,
        mesh: usize,
        mesh_ref: Yaml,
        transforms: &[i64],
    ) -> [(&'static str, Yaml); 9] {
        let model = self.model;
        let g = &model.meshes[mesh];
        let positions = unity_assets::mesh::Mesh {
            positions: g.positions.clone(),
            ..Default::default()
        };
        let (bones, root, bounds) = match &g.skin {
            Some(skin) => {
                let root = model.root_bone(skin);
                let bind = skin.bones.iter().position(|&b| b == root);
                let bounds = bind.map_or_else(Aabb::default, |b| {
                    skinned_bounds(&positions, &skin.bind_poses[b])
                });
                let bones = skin.bones.iter().map(|&b| local_ref(transforms[b]));
                (bones.collect(), transforms[root], bounds)
            }
            None => (Vec::new(), 0, super::bounds(g.positions.iter().copied())),
        };
        [
            ("serializedVersion", text(2)),
            ("m_Quality", text(0)),
            ("m_UpdateWhenOffscreen", text(0)),
            ("m_SkinnedMotionVectors", text(1)),
            ("m_Mesh", mesh_ref),
            ("m_Bones", Yaml::Seq(bones)),
            (
                "m_BlendShapeWeights",
                Yaml::Seq(g.shapes.iter().map(|_| text(0)).collect()),
            ),
            ("m_RootBone", local_ref(root)),
            (
                "m_AABB",
                map_of([
                    ("m_Center", vector(&bounds.center)),
                    ("m_Extent", vector(&bounds.extent)),
                ]),
            ),
        ]
    }
}

fn document(class: (i32, &str), file_id: i64, body: Yaml) -> Document {
    Document {
        class_id: class.0,
        file_id,
        stripped: false,
        type_name: class.1.into(),
        body,
    }
}

fn animator(object_id: i64, avatar: Yaml) -> Yaml {
    object([
        ("serializedVersion", text(5)),
        ("m_GameObject", local_ref(object_id)),
        ("m_Enabled", flag(true)),
        ("m_Avatar", avatar),
        ("m_Controller", local_ref(0)),
        ("m_CullingMode", text(1)),
        ("m_UpdateMode", text(0)),
        ("m_ApplyRootMotion", text(1)),
        ("m_LinearVelocityBlending", text(0)),
        ("m_StabilizeFeet", text(0)),
        ("m_WarningMessage", text("")),
        ("m_HasTransformHierarchy", text(1)),
        ("m_AllowConstantClipSamplingOptimization", text(1)),
        ("m_KeepAnimatorStateOnDisable", text(0)),
        ("m_WriteDefaultValuesOnDisable", text(0)),
    ])
}

fn renderer(object_id: i64, enabled: bool, materials: Yaml) -> Vec<(&'static str, Yaml)> {
    let numbers = |list: &[(&'static str, i32)]| -> Vec<(&'static str, Yaml)> {
        list.iter().map(|(k, v)| (*k, text(v))).collect()
    };
    let mut fields = vec![
        ("m_GameObject", local_ref(object_id)),
        ("m_Enabled", flag(enabled)),
    ];
    fields.extend(numbers(&[
        ("m_CastShadows", 1),
        ("m_ReceiveShadows", 1),
        ("m_DynamicOccludee", 1),
        ("m_StaticShadowCaster", 0),
        ("m_MotionVectors", 1),
        ("m_LightProbeUsage", 1),
        ("m_ReflectionProbeUsage", 1),
        ("m_RayTracingMode", 3),
        ("m_RayTraceProcedural", 0),
        ("m_RenderingLayerMask", 1),
        ("m_RendererPriority", 0),
    ]));
    fields.extend([
        ("m_Materials", materials),
        (
            "m_StaticBatchInfo",
            map_of([("firstSubMesh", text(0)), ("subMeshCount", text(0))]),
        ),
        ("m_StaticBatchRoot", local_ref(0)),
        ("m_ProbeAnchor", local_ref(0)),
        ("m_LightProbeVolumeOverride", local_ref(0)),
    ]);
    fields.extend(numbers(&[
        ("m_ScaleInLightmap", 1),
        ("m_ReceiveGI", 1),
        ("m_PreserveUVs", 0),
        ("m_IgnoreNormalsForChartDetection", 0),
        ("m_ImportantGI", 0),
        ("m_StitchLightmapSeams", 1),
        ("m_SelectedEditorRenderState", 3),
        ("m_MinimumChartSize", 4),
        ("m_AutoUVMaxDistance", 0),
        ("m_AutoUVMaxAngle", 89),
    ]));
    fields.push(("m_LightmapParameters", local_ref(0)));
    fields.extend(numbers(&[
        ("m_SortingLayerID", 0),
        ("m_SortingLayer", 0),
        ("m_SortingOrder", 0),
    ]));
    fields
}

/// How a material blends with what is behind it, in the Standard shader's terms.
struct Blending {
    mode: i32,
    queue: i32,
    render_type: Option<&'static str>,
    keyword: Option<&'static str>,
    source: i32,
    destination: i32,
    writes_depth: bool,
}

impl Blending {
    fn of(m: &Material) -> Self {
        if m.transparent {
            Blending {
                mode: 2,
                queue: 3000,
                render_type: Some("Transparent"),
                keyword: Some("_ALPHABLEND_ON"),
                source: 5,
                destination: 10,
                writes_depth: false,
            }
        } else if m.cutoff.is_some() {
            Blending {
                mode: 1,
                queue: 2450,
                render_type: Some("TransparentCutout"),
                keyword: Some("_ALPHATEST_ON"),
                source: 1,
                destination: 0,
                writes_depth: true,
            }
        } else {
            Blending {
                mode: 0,
                queue: -1,
                render_type: None,
                keyword: None,
                source: 1,
                destination: 0,
                writes_depth: true,
            }
        }
    }
}

/// Name, GUID and content.
type ShaderFile = (&'static str, &'static str, &'static str);

fn shader_meta(name: &str, guid: &str) -> String {
    let importer = if name.ends_with(".cginc") {
        "ShaderInclude"
    } else {
        "Shader"
    };
    format!(
        "fileFormatVersion: 2\nguid: {guid}\n{importer}Importer:\n  externalObjects: {{}}\n  \
         userData: \n  assetBundleName: \n  assetBundleVariant: \n"
    )
}

type TextureSlot = (&'static str, Option<AssetRef>);

fn texture_yaml((name, texture): &TextureSlot) -> Yaml {
    let texture = texture
        .as_ref()
        .map_or_else(|| local_ref(0), |t| asset_ref(t.file_id, &t.guid, 3));
    map_of([(
        name,
        map_of([
            ("m_Texture", texture),
            ("m_Scale", vector(&[1.0, 1.0])),
            ("m_Offset", vector(&[0.0, 0.0])),
        ]),
    )])
}

/// What a material sets on its shader.
struct Settled<'a> {
    keywords: &'a [&'a str],
    queue: i32,
    render_type: Option<&'a str>,
    textures: &'a [TextureSlot],
    floats: &'a [(&'a str, f32)],
    colors: &'a [(&'a str, [f32; 4])],
}

/// A Material document.
fn material_yaml(name: &str, shader: Yaml, s: &Settled) -> Yaml {
    let tags = s.render_type.map(|t| ("RenderType".to_owned(), text(t)));
    object([
        ("serializedVersion", text(8)),
        ("m_Name", text(name)),
        ("m_Shader", shader),
        ("m_Parent", local_ref(0)),
        ("m_ModifiedSerializedProperties", text(0)),
        (
            "m_ValidKeywords",
            Yaml::Seq(s.keywords.iter().map(text).collect()),
        ),
        ("m_InvalidKeywords", Yaml::Seq(Vec::new())),
        ("m_LightmapFlags", text(4)),
        ("m_EnableInstancingVariants", text(0)),
        ("m_DoubleSidedGI", text(0)),
        ("m_CustomRenderQueue", text(s.queue)),
        ("stringTagMap", Yaml::Map(tags.into_iter().collect())),
        ("disabledShaderPasses", Yaml::Seq(Vec::new())),
        ("m_LockedProperties", text("")),
        (
            "m_SavedProperties",
            map_of([
                ("serializedVersion", text(3)),
                (
                    "m_TexEnvs",
                    Yaml::Seq(s.textures.iter().map(texture_yaml).collect()),
                ),
                ("m_Ints", Yaml::Seq(Vec::new())),
                (
                    "m_Floats",
                    Yaml::Seq(
                        s.floats
                            .iter()
                            .map(|(k, v)| map_of([(k, float(*v))]))
                            .collect(),
                    ),
                ),
                (
                    "m_Colors",
                    Yaml::Seq(
                        s.colors
                            .iter()
                            .map(|(k, v)| map_of([(k, color(v))]))
                            .collect(),
                    ),
                ),
            ]),
        ),
        ("m_BuildTextureStacks", Yaml::Seq(Vec::new())),
    ])
}

/// The material on Unity's Standard shader, as its importer makes it.
fn standard_material(m: &Material, textures: &[TextureSlot]) -> Yaml {
    const STANDARD: (i64, &str) = (46, "0000000000000000f000000000000000");
    let b = Blending::of(m);
    let has = |slot: &str| textures.iter().any(|(n, t)| *n == slot && t.is_some());
    let glows = has("_EmissionMap") || m.emission.iter().any(|c| *c > 0.0);
    let mut keywords: Vec<&str> = b.keyword.into_iter().collect();
    if has("_BumpMap") {
        keywords.push("_NORMALMAP");
    }
    if glows {
        keywords.push("_EMISSION");
    }
    keywords.sort_unstable();
    let [r, g, blue] = m.emission;
    material_yaml(
        &m.name,
        asset_ref(STANDARD.0, STANDARD.1, 0),
        &Settled {
            keywords: &keywords,
            queue: b.queue,
            render_type: b.render_type,
            textures,
            floats: &[
                ("_BumpScale", 1.0),
                ("_Cutoff", m.cutoff.unwrap_or(0.5)),
                ("_DetailNormalMapScale", 1.0),
                ("_DstBlend", b.destination as f32),
                ("_GlossMapScale", 1.0),
                ("_Glossiness", 0.0),
                ("_GlossyReflections", 1.0),
                ("_Metallic", 0.0),
                ("_Mode", b.mode as f32),
                ("_OcclusionStrength", 1.0),
                ("_Parallax", 0.02),
                ("_SmoothnessTextureChannel", 0.0),
                ("_SpecularHighlights", 1.0),
                ("_SrcBlend", b.source as f32),
                ("_UVSec", 0.0),
                ("_ZWrite", f32::from(u8::from(b.writes_depth))),
            ],
            colors: &[("_Color", m.color), ("_EmissionColor", [r, g, blue, 1.0])],
        },
    )
}

fn toon_material(m: &Material, toon: &Toon, shader: Yaml, textures: &[TextureSlot]) -> Yaml {
    const CULL_BACK: f32 = 2.0;
    let b = Blending::of(m);
    let keywords: Vec<&str> = b.keyword.into_iter().collect();
    let opaque = |[r, g, b]: [f32; 3]| [r, g, b, 1.0];
    material_yaml(
        &m.name,
        shader,
        &Settled {
            keywords: &keywords,
            queue: b.queue,
            render_type: b.render_type,
            textures,
            floats: &[
                ("_BumpScale", 1.0),
                ("_Cull", if m.double_sided { 0.0 } else { CULL_BACK }),
                ("_Cutoff", m.cutoff.unwrap_or(0.5)),
                ("_DstBlend", b.destination as f32),
                ("_LitEdge", toon.edge[1]),
                ("_OutlineWidth", toon.outline),
                ("_RimPower", toon.rim_power),
                ("_ShadeEdge", toon.edge[0]),
                (
                    "_SphereMultiplies",
                    f32::from(u8::from(toon.sphere_multiplies)),
                ),
                ("_SrcBlend", b.source as f32),
                ("_ZWrite", f32::from(u8::from(b.writes_depth))),
            ],
            colors: &[
                ("_Color", m.color),
                ("_EmissionColor", opaque(m.emission)),
                ("_OutlineColor", opaque(toon.outline_color)),
                ("_RimColor", opaque(toon.rim)),
                ("_ShadeColor", opaque(toon.shade)),
            ],
        },
    )
}
