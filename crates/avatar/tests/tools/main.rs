//! Modular Avatar's and VRCFury's components on made-up avatars: what the applied avatar looks
//! like and how it plays.

mod cutting;
mod motion;
mod optimizing;
mod placing;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use avatar::bundle::{Dirs, apply_tools};
use avatar::tools::{Applied, Package, apply, as_built, replace_built};
use avatar::{Changes, Op, Session, Toggle, ToolHost};
use import::controller::ExpressionParameter;
use import::menu::MenuTree;
use import::mesh_yaml;
use import::pack_source::ShaderDirs;
use import::project::Project;
use import::unitypackage::PackageAsset;
use renderer::animate::AnimState;
use renderer::preview::{Clips, Player};
use unity_assets::classes::Aabb;
use unity_assets::mesh::{
    BlendShapeChannel, BlendShapeData, BlendShapeVertex, IndexFormat, Mesh, MeshBlendShape,
    SubMesh, Topology,
};

const PREFAB: &str = "Assets/Bot.prefab";
const SDK: &str = "67cc4cb7839cd3741b63733d5adf0442";
const PHYSBONE: &str = "{fileID: 1661641543, guid: 2a2c05204084d904aa4945ccff20d8e5, type: 3}";
const VRCFURY: &str = "d9e94e501a2d4c95bff3d5601013d923";
const MESH: &str = "44444444444444444444444444444444";
const RED: &str = "55555555555555555555555555555555";
const BLUE: &str = "66666666666666666666666666666666";

const WAVE: &str = "77777777777777777777777777777777";
const WAVE_CLIP: &str = "%YAML 1.1
%TAG !u! tag:unity3d.com,2011:
--- !u!74 &7400000
AnimationClip:
  m_Name: Wave
  m_RotationCurves: []
  m_CompressedRotationCurves: []
  m_EulerCurves: []
  m_PositionCurves:
  - curve:
      serializedVersion: 2
      m_Curve:
      - serializedVersion: 3
        time: 0
        value: {x: 0, y: 5, z: 0}
        inSlope: {x: 0, y: 0, z: 0}
        outSlope: {x: 0, y: 0, z: 0}
      m_PreInfinity: 2
      m_PostInfinity: 2
      m_RotationOrder: 4
    path: Body
  m_ScaleCurves: []
  m_FloatCurves:
  - curve:
      serializedVersion: 2
      m_Curve:
      - serializedVersion: 3
        time: 0
        value: 60
        inSlope: 0
        outSlope: 0
      m_PreInfinity: 2
      m_PostInfinity: 2
      m_RotationOrder: 4
    attribute: blendShape.Shrink
    path: Body
    classID: 137
    script: {fileID: 0}
  m_PPtrCurves: []
  m_SampleRate: 60
  m_AnimationClipSettings:
    m_StartTime: 0
    m_StopTime: 0
    m_LoopTime: 0
";

const DESCRIPTOR: &str = "  m_Script: {fileID: 542108242, guid: SDK, type: 3}
  customExpressions: 0
  expressionsMenu: {fileID: 0}
  expressionParameters: {fileID: 0}
  customizeAnimationLayers: 0
  baseAnimationLayers:
  - isEnabled: 0
    type: 0
    animatorController: {fileID: 0}
    mask: {fileID: 0}
    isDefault: 1
  - isEnabled: 0
    type: 2
    animatorController: {fileID: 0}
    mask: {fileID: 0}
    isDefault: 1
  - isEnabled: 0
    type: 3
    animatorController: {fileID: 0}
    mask: {fileID: 0}
    isDefault: 1
  - isEnabled: 0
    type: 4
    animatorController: {fileID: 0}
    mask: {fileID: 0}
    isDefault: 1
  - isEnabled: 0
    type: 5
    animatorController: {fileID: 0}
    mask: {fileID: 0}
    isDefault: 1
  specialAnimationLayers:
  - isEnabled: 0
    type: 6
    animatorController: {fileID: 0}
    mask: {fileID: 0}
    isDefault: 1
  - isEnabled: 0
    type: 7
    animatorController: {fileID: 0}
    mask: {fileID: 0}
    isDefault: 1
  - isEnabled: 0
    type: 8
    animatorController: {fileID: 0}
    mask: {fileID: 0}
    isDefault: 1
";

/// A prefab written object by object. Object `n` has the file IDs `n0` (GameObject) and `n1`
/// (Transform); its components `n2` on.
#[derive(Default)]
struct Prefab {
    objects: Vec<Object>,
}

struct Object {
    name: String,
    parent: Option<usize>,
    position: [f32; 3],
    active: bool,
    tag: &'static str,
    /// Class ID, type name and fields.
    components: Vec<(i32, &'static str, String)>,
}

impl Prefab {
    fn avatar() -> Prefab {
        let mut p = Prefab::default();
        let root = p.add("Bot", None, [0.0; 3]);
        p.script(root, &DESCRIPTOR.replace("SDK", SDK));
        p
    }

    fn add(&mut self, name: &str, parent: Option<usize>, position: [f32; 3]) -> usize {
        self.objects.push(Object {
            name: name.into(),
            parent,
            position,
            active: true,
            tag: "Untagged",
            components: Vec::new(),
        });
        self.objects.len()
    }

    fn script(&mut self, n: usize, fields: &str) -> i64 {
        let list = &mut self.objects[n - 1].components;
        list.push((114, "MonoBehaviour", fields.into()));
        (n * 10 + 1 + list.len()) as i64
    }

    /// A component of a tool.
    fn tool(&mut self, n: usize, guid: &str, fields: &str) -> i64 {
        let script = format!("  m_Script: {{fileID: 11500000, guid: {guid}, type: 3}}\n");
        self.script(n, &(script + fields))
    }

    /// Gives an object something to be there for: Modular Avatar removes those without a use.
    fn keep(&mut self, n: usize) {
        let list = &mut self.objects[n - 1].components;
        list.push((33, "MeshFilter", "  m_Mesh: {fileID: 0}\n".into()));
    }

    fn mesh(&mut self, n: usize, bones: &[usize]) {
        let list: String = bones
            .iter()
            .map(|b| format!("  - {{fileID: {b}1}}\n"))
            .collect();
        let fields = format!(
            "  serializedVersion: 2\n  m_Materials:\n  - {{fileID: 2100000, guid: {RED}, type: 2}}\n  m_Mesh: {{fileID: 4300000, guid: {MESH}, type: 2}}\n  m_Bones:\n{list}  m_BlendShapeWeights:\n  - 0\n  - 0\n  m_RootBone: {{fileID: {}1}}\n",
            bones[0]
        );
        let list = &mut self.objects[n - 1].components;
        list.push((137, "SkinnedMeshRenderer", fields));
    }

    fn yaml(&self) -> String {
        let mut out = String::from("%YAML 1.1\n%TAG !u! tag:unity3d.com,2011:\n");
        for (i, o) in self.objects.iter().enumerate() {
            let n = i + 1;
            let parts: String = (0..o.components.len())
                .map(|c| format!("  - component: {{fileID: {}}}\n", n * 10 + 2 + c))
                .collect();
            out += &format!(
                "--- !u!1 &{n}0\nGameObject:\n  serializedVersion: 6\n  m_Component:\n  - component: {{fileID: {n}1}}\n{parts}  m_Name: {}\n  m_TagString: {}\n  m_IsActive: {}\n",
                o.name,
                o.tag,
                u8::from(o.active)
            );
            let children: String = self
                .objects
                .iter()
                .enumerate()
                .filter(|(_, c)| c.parent == Some(n))
                .map(|(c, _)| format!("\n  - {{fileID: {}1}}", c + 1))
                .collect();
            let children = match children.as_str() {
                "" => " []",
                c => c,
            };
            let father = o.parent.map_or("0".into(), |p| format!("{p}1"));
            let [x, y, z] = o.position;
            out += &format!(
                "--- !u!4 &{n}1\nTransform:\n  m_GameObject: {{fileID: {n}0}}\n  m_LocalRotation: {{x: 0, y: 0, z: 0, w: 1}}\n  m_LocalPosition: {{x: {x}, y: {y}, z: {z}}}\n  m_LocalScale: {{x: 1, y: 1, z: 1}}\n  m_Children:{children}\n  m_Father: {{fileID: {father}}}\n"
            );
            for (c, (class_id, type_name, fields)) in o.components.iter().enumerate() {
                out += &format!(
                    "--- !u!{class_id} &{}\n{type_name}:\n  m_GameObject: {{fileID: {n}0}}\n  m_Enabled: 1\n{fields}",
                    n * 10 + 2 + c
                );
            }
        }
        out
    }
}

/// Two bones' worth of triangle with the shapes Smile and Shrink.
fn mesh() -> Mesh {
    let shape = |n: u32| MeshBlendShape {
        first_vertex: n,
        vertex_count: 1,
        has_normals: false,
        has_tangents: false,
    };
    let channel = |name: &str, i| BlendShapeChannel {
        name: name.into(),
        name_hash: import::clip_build::crc32(name.as_bytes()),
        frame_index: i,
        frame_count: 1,
    };
    let vertex = BlendShapeVertex {
        vertex: [0.0, 0.1, 0.0],
        normal: [0.0; 3],
        tangent: [0.0; 3],
        index: 0,
    };
    let identity = std::array::from_fn(|i| f32::from(u8::from(i % 5 == 0)));
    Mesh {
        name: "Triangle".into(),
        submeshes: vec![SubMesh {
            first_byte: 0,
            index_count: 3,
            topology: Topology::Triangles,
            base_vertex: 0,
            first_vertex: 0,
            vertex_count: 3,
            local_aabb: Aabb::default(),
        }],
        index_format: Some(IndexFormat::UInt16),
        indices: vec![0, 1, 2],
        vertex_count: 3,
        positions: vec![[0.0; 3], [0.1, 0.0, 0.0], [0.0, 0.1, 0.0]],
        bone_weights: vec![Default::default(); 3],
        bind_poses: vec![identity; 2],
        bone_name_hashes: vec![1, 2],
        blend_shapes: BlendShapeData {
            vertices: vec![vertex; 2],
            shapes: vec![shape(0), shape(1)],
            channels: vec![channel("Smile", 0), channel("Shrink", 1)],
            full_weights: vec![100.0; 2],
        },
        ..Mesh::default()
    }
}

fn asset(path: &str, data: Vec<u8>) -> PackageAsset {
    PackageAsset {
        path: path.into(),
        data: Some(data.into()),
        meta: None,
    }
}

type Assets = BTreeMap<String, PackageAsset>;

fn assets(path: &str, prefab: &Prefab) -> Assets {
    let material = |name: &str| {
        let text = format!(
            "%YAML 1.1\n%TAG !u! tag:unity3d.com,2011:\n--- !u!21 &2100000\nMaterial:\n  serializedVersion: 8\n  m_Name: {name}\n  m_Shader: {{fileID: 0}}\n  m_SavedProperties:\n    serializedVersion: 3\n    m_TexEnvs: []\n    m_Floats:\n    - _Glow: 0.25\n    m_Colors: []\n"
        );
        asset(&format!("Assets/{name}.mat"), text.into_bytes())
    };
    BTreeMap::from([
        ("1".repeat(32), asset(path, prefab.yaml().into_bytes())),
        (
            MESH.into(),
            asset("Assets/Triangle.asset", mesh_yaml::file(&mesh())),
        ),
        (RED.into(), material("Red")),
        (BLUE.into(), material("Blue")),
    ])
}

/// What an outfit's maker ships for a toggle of its shirt: a controller with its clips, a menu
/// and parameters. `(controller, menu, parameters, assets)`.
fn shirt_toggle() -> (String, String, String, Assets) {
    let mut p = Prefab::avatar();
    p.add("Shirt", Some(1), [0.0; 3]);
    let project = Project::from_assets(assets("Assets/Shirt.prefab", &p));
    let mut s = Session::new(project, Path::new("x"), "Assets/Shirt.prefab", None).unwrap();
    s.apply(Op::AddToggle(Toggle {
        name: "Open".into(),
        objects: vec!["Shirt".into()],
        default_on: true,
        synced: true,
        saved: true,
        ..Toggle::default()
    }))
    .unwrap();
    let d = s.descriptor().unwrap();
    let fx = d.layers.iter().find(|l| l.ty == 5).unwrap();
    let own = |a: &PackageAsset| a.path.contains("/Unbound/");
    (
        fx.controller.clone().unwrap(),
        d.expressions_menu.clone().unwrap(),
        d.expression_parameters.clone().unwrap(),
        s.project()
            .assets
            .iter()
            .filter(|(_, a)| own(a))
            .map(|(g, a)| (g.clone(), a.clone()))
            .collect(),
    )
}

/// The avatar after its tools ran, playing.
struct Built {
    session: Session,
    player: Player,
    notes: Vec<String>,
}

/// Names folders of the real packages, `;` between them, to hold them to the same tests as ours.
const REAL_PACKAGES: &str = "UNBOUND_TEST_TOOLS";

fn real_packages_run() -> bool {
    std::env::var_os(REAL_PACKAGES).is_some()
}

fn is_real(package: Package) -> bool {
    let folders = std::env::var(REAL_PACKAGES).unwrap_or_default();
    let host = ToolHost::new(folders.split(';').map(Into::into).collect(), PathBuf::new());
    host.is_some_and(|h| h.packages().iter().any(|name| name == package.id()))
}

fn applied(project: &Project) -> Applied {
    let Ok(folders) = std::env::var(REAL_PACKAGES) else {
        return apply(project, PREFAB, None, &[]).unwrap().expect("tools");
    };
    let kept = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let sources = kept.join(format!("{:?}", std::thread::current().id()));
    let cg_includes = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/large/builtin_shaders-2022.3.22f1/CGIncludes");
    let dirs = Dirs {
        shaders: ShaderDirs::new(project, sources, cg_includes, Some(kept.join("shaders"))),
        textures: kept.join("textures"),
        objects: kept.join("objects"),
        meshes: kept.join("meshes"),
        tools: ToolHost::new(
            folders.split(';').map(Into::into).collect(),
            kept.join("compiled"),
        ),
    };
    let applied = apply_tools(project, PREFAB, &dirs).unwrap();
    let is_ours = |n: &String| n.contains("so ours was used");
    assert!(!applied.notes.iter().any(is_ours), "{:?}", applied.notes);
    applied
}

fn build(assets: Assets) -> Built {
    let project = Project::from_assets(assets);
    let Applied { project, notes } = applied(&project);
    let session = Session::new(project, Path::new("x"), PREFAB, None).unwrap();
    assert!(session.avatar().warnings.is_empty());
    for c in session.components() {
        let left = ["Unknown", "Modular", "VRCFury"].map(|t| c.kind.starts_with(t));
        assert_eq!(left, [false; 3], "{}", c.kind);
    }
    let descriptor = session.descriptor().unwrap().clone();
    let mut project = Project::clone(session.project());
    let player = Player::load(
        &mut project,
        session.avatar(),
        &descriptor,
        session.parameters(),
        &mut Clips::default(),
    );
    assert!(player.warnings.is_empty(), "{:?}", player.warnings);
    Built {
        session,
        player,
        notes,
    }
}

impl Built {
    fn play(&mut self, values: &[(&str, f32)]) -> AnimState {
        for (p, v) in values {
            self.player.set(p, *v);
        }
        let mut state = None;
        for _ in 0..6 {
            state = self.player.step(self.session.avatar(), 0.1);
        }
        state.unwrap()
    }

    fn node(&self, name: &str) -> usize {
        find(&self.session, name)
    }

    /// Without what the real packages put around the bones they move.
    fn path(&self, node: usize) -> String {
        let path = self.session.avatar().path(node);
        let is_wrapper = |name: &&str| name.starts_with("[VF") || *name == "Original Object";
        let kept = path.split('/').filter(|name| !is_wrapper(name));
        kept.map(without_id).collect::<Vec<_>>().join("/")
    }

    fn shown(&self, state: &AnimState, name: &str) -> bool {
        state.pose.active[self.node(name)]
    }

    fn weights(&self, state: &AnimState, name: &str) -> Vec<f32> {
        let n = self.node(name);
        let renderers = &self.session.avatar().renderers;
        let r = renderers.iter().position(|r| r.node == n).unwrap();
        state.blend_weights[r].clone()
    }

    fn material(&self, state: &AnimState, name: &str) -> String {
        let n = self.node(name);
        let renderers = &self.session.avatar().renderers;
        let r = renderers.iter().position(|r| r.node == n).unwrap();
        state.materials[r][0].clone().unwrap()
    }

    fn parameter(&self, name: &str) -> &ExpressionParameter {
        let all = self.session.parameters();
        let found = all.iter().find(|p| p.name == name);
        found.unwrap_or_else(|| panic!("no {name} among {all:?}"))
    }

    /// Menu labels as paths, with the parameter each control sets.
    fn menu(&self) -> Vec<(String, String)> {
        fn walk(t: &MenuTree, menu: usize, at: &str, out: &mut Vec<(String, String)>) {
            for c in &t.menus[menu].controls {
                let path = format!("{at}{}", c.name);
                match c.sub_menu {
                    Some(s) => walk(t, s, &format!("{path}/"), out),
                    None if c.parameter.is_empty() => out.push((path, c.sub_parameters.join(","))),
                    None => out.push((path, c.parameter.clone())),
                }
            }
        }
        let t = self.session.menu();
        let mut out = Vec::new();
        walk(t, t.root, "", &mut out);
        out
    }
}

/// A body on two bones and an outfit with its own copy of them, a skirt of its own, and a
/// shirt.
fn dressed() -> (Prefab, [usize; 5]) {
    let mut p = Prefab::avatar();
    let armature = p.add("Armature", Some(1), [0.0; 3]);
    let hips = p.add("Hips", Some(armature), [0.0, 1.0, 0.0]);
    let spine = p.add("Spine", Some(hips), [0.0, 0.2, 0.0]);
    let body = p.add("Body", Some(1), [0.0; 3]);
    p.mesh(body, &[hips, spine]);
    let outfit = p.add("Outfit", Some(1), [0.0; 3]);
    let bones = p.add("Bones", Some(outfit), [0.0; 3]);
    let outfit_hips = p.add("Hips.x", Some(bones), [0.0, 1.0, 0.0]);
    // Off by a centimetre: it can't be replaced by the avatar's.
    let outfit_spine = p.add("Spine.x", Some(outfit_hips), [0.0, 0.21, 0.0]);
    let skirt = p.add("Skirt", Some(outfit_hips), [0.0, -0.1, 0.0]);
    let shirt = p.add("Shirt", Some(outfit), [0.0; 3]);
    p.mesh(shirt, &[outfit_hips, outfit_spine]);
    p.script(
        skirt,
        &format!("  m_Script: {PHYSBONE}\n  rootTransform: {{fileID: 0}}\n  parameter: Skirt\n"),
    );
    // The avatar's own PhysBone, which must leave the outfit alone.
    p.script(
        1,
        &format!("  m_Script: {PHYSBONE}\n  rootTransform: {{fileID: {hips}1}}\n"),
    );
    (p, [hips, body, outfit, bones, shirt])
}

/// An `AvatarObjectReference` in a list or field.
fn to(path: &str, object: usize) -> String {
    format!("{{referencePath: {path}, targetObject: {{fileID: {object}0}}}}")
}

/// The real Modular Avatar names what it moved `<name>$<id>`.
fn without_id(name: &str) -> &str {
    name.split_once('$').map_or(name, |(name, _)| name)
}

fn find(s: &Session, name: &str) -> usize {
    let nodes = &s.avatar().nodes;
    s.find_object(name)
        .or_else(|e| {
            let moved = |n: &import::avatar::Node| without_id(&n.name) == name;
            nodes.iter().position(moved).ok_or(e)
        })
        .unwrap()
}

fn world(s: &Session, name: &str) -> [f32; 3] {
    let av = s.avatar();
    let n = find(s, name);
    let m = renderer::pose::Pose::rest(av).world_matrices(av)[n];
    [0, 1, 2].map(|i| (m[i][3] * 1e4).round() / 1e4)
}

fn assert_joined(b: &Built) {
    let av = b.session.avatar();
    let skirt = b.node("Skirt");
    assert_eq!(b.path(skirt), "Armature/Hips/Skirt");
    assert_eq!(world(&b.session, "Skirt"), [0.0, 0.9, 0.0]);
    let shirt = b.node("Shirt");
    let r = av.renderers.iter().find(|r| r.node == shirt).unwrap();
    for bone in [r.bones[0], r.root_bone] {
        let bone = bone.unwrap();
        assert_eq!(b.path(bone), "Armature/Hips", "an identical bone");
        if !real_packages_run() {
            assert_eq!(bone, b.node("Armature/Hips"), "is the avatar's");
        }
    }
    let spine = r.bones[1].unwrap();
    // The real one hangs the mesh from the avatar's bone and corrects its bind pose instead.
    let is_moved = b.path(spine) == "Armature/Hips/Spine" && real_packages_run();
    if is_moved {
        let mesh = &av.meshes[&r.mesh.as_ref().unwrap().0];
        let offset = mesh.bind_poses[1][7];
        assert!((offset - 0.01).abs() < 1e-5, "{offset}");
    } else {
        assert_eq!(b.path(spine), "Armature/Hips/Spine/Spine.x");
    }
    assert!(b.session.find_object("Hips.x").is_err());
    // Both the skirt and the leftover spine are kept from the avatar's chain.
    let all = b.session.components().iter();
    let own = all.filter(|c| c.kind == "VRCPhysBone" && c.node == 0);
    let own = own.map(|c| c.id).next().unwrap();
    let fields = b.session.component_fields(own).unwrap();
    let ignored = fields.iter().find(|f| f.name == "ignoreTransforms");
    let ignored = ignored.unwrap().value.to_string();
    let has_skirt = ignored.contains("Skirt") || ignored.contains("] Hips.x from Bones");
    assert!(has_skirt && (is_moved || ignored.contains("Spine.x")));
}

#[test]
fn an_avatar_without_tools_is_left_alone() {
    let (p, _) = dressed();
    let project = Project::from_assets(assets(PREFAB, &p));
    assert!(apply(&project, PREFAB, None, &[]).unwrap().is_none());
}

#[test]
fn editor_only_objects_stay_out() {
    let (mut p, [_, _, outfit, ..]) = dressed();
    p.objects[outfit - 1].tag = "EditorOnly";
    let project = Project::from_assets(assets(PREFAB, &p));
    let applied = apply(&project, PREFAB, None, &[]).unwrap().unwrap();
    let s = Session::new(applied.project, Path::new("x"), PREFAB, None).unwrap();
    assert_eq!(s.avatar().nodes.len(), 5);
    assert!(s.find_object("Shirt").is_err());
}

#[test]
fn modular_avatar_dresses_the_avatar() {
    let (mut p, [hips, body, outfit, bones, shirt]) = dressed();
    let (controller, menu, _, extra) = shirt_toggle();
    p.tool(
        bones,
        "2df373bf91cf30b4bbd495e11cb1a2ec",
        "  mergeTarget:\n    referencePath: Armature\n    targetObject: {fileID: 0}\n  prefix: \n  suffix: .x\n  mangleNames: 1\n",
    );
    p.tool(
        outfit,
        "1bb122659f724ebf85fe095ac02dc339",
        &format!(
            "  animator: {{fileID: 9100000, guid: {controller}, type: 2}}\n  layerType: 5\n  deleteAttachedAnimator: 1\n  pathMode: 0\n  matchAvatarWriteDefaults: 1\n  relativePathRoot: {{referencePath: , targetObject: {{fileID: 0}}}}\n  layerPriority: 0\n  mergeAnimatorMode: 0\n"
        ),
    );
    p.tool(
        outfit,
        "71a96d4ea0c344f39e277d82035bf9bd",
        "  parameters:\n  - nameOrPrefix: Open\n    remapTo: Outfit/Open\n    internalParameter: 0\n    isPrefix: 0\n    syncType: 3\n    localOnly: 0\n    defaultValue: 1\n    saved: 1\n    hasExplicitDefaultValue: 1\n  - nameOrPrefix: Skirt\n    remapTo: Outfit/Skirt\n    internalParameter: 0\n    isPrefix: 1\n    syncType: 0\n    localOnly: 0\n    defaultValue: 0\n    saved: 0\n    hasExplicitDefaultValue: 0\n",
    );
    p.tool(
        outfit,
        "7ef83cb0c23d4d7c9d41021e544a1978",
        &format!("  menuToAppend: {{fileID: 11400000, guid: {menu}, type: 2}}\n  installTargetMenu: {{fileID: 0}}\n"),
    );
    p.tool(
        shirt,
        "6fd7cab7d93b403280f2f9da978d8a4f",
        &format!(
            "  Bindings:\n  - ReferenceMesh: {}\n    Blendshape: Smile\n    LocalBlendshape: \n",
            to("Body", body)
        ),
    );
    // Two hats on the hips, one at a time; choosing the second shrinks and recolours the body.
    let hats = p.add("Hats", Some(1), [0.0; 3]);
    p.tool(
        hats,
        "3b29d45007c5493d926d2cd45a489529",
        "  Control:\n    name: \n    icon: {fileID: 0}\n    type: 103\n    parameter:\n      name: \n    value: 1\n    subMenu: {fileID: 0}\n    subParameters: []\n    labels: []\n  MenuSource: 1\n  menuSource_otherObjectChildren: {fileID: 0}\n",
    );
    p.tool(
        hats,
        "7ef83cb0c23d4d7c9d41021e544a1978",
        "  menuToAppend: {fileID: 0}\n  installTargetMenu: {fileID: 0}\n",
    );
    for (name, is_default) in [("Cap", 1), ("Crown", 0), ("Halo", 0)] {
        let hat = p.add(&format!("{name} Model"), Some(1), [0.0, 2.0, 0.0]);
        p.objects[hat - 1].active = false;
        p.tool(
            hat,
            "42581d8044b64899834d3d515ab3a144",
            "  boneReference: 55\n  subPath: Armature/Hips\n  attachmentMode: 2\n  matchScale: 0\n",
        );
        let item = p.add(name, Some(hats), [0.0; 3]);
        p.tool(
            item,
            "3b29d45007c5493d926d2cd45a489529",
            &format!("  Control:\n    name: \n    icon: {{fileID: 0}}\n    type: 102\n    parameter:\n      name: Hat\n    value: 1\n    subMenu: {{fileID: 0}}\n    subParameters: []\n    labels: []\n  MenuSource: 0\n  isSynced: 1\n  isSaved: 1\n  isDefault: {is_default}\n  automaticValue: 1\n  label: \n"),
        );
        p.tool(
            item,
            "a162bb8ec7e24a5abcf457887f1df3fa",
            &format!(
                "  m_inverted: 0\n  m_objects:\n  - Object: {}\n    Active: 1\n",
                to("x", hat)
            ),
        );
        if name == "Crown" {
            // On the crown itself: applies while the crown shows.
            p.tool(
                hat,
                "2db441f589c3407bb6fb5f02ff8ab541",
                &format!(
                    "  m_inverted: 0\n  m_shapes:\n  - Object: {}\n    ShapeName: Shrink\n    ChangeType: 1\n    Value: 70\n",
                    to("Body", body)
                ),
            );
            p.tool(
                hat,
                "0adf335711644e34b6c635e94ae61fa7",
                &format!(
                    "  m_inverted: 0\n  m_objects:\n  - Object: {}\n    Material: {{fileID: 2100000, guid: {BLUE}, type: 2}}\n    MaterialIndex: 0\n",
                    to("Body", body)
                ),
            );
        }
    }
    // The body smiles while the shirt is open: something the shirt has to copy.
    p.tool(
        shirt,
        "2db441f589c3407bb6fb5f02ff8ab541",
        &format!(
            "  m_inverted: 0\n  m_shapes:\n  - Object: {}\n    ShapeName: Smile\n    ChangeType: 1\n    Value: 40\n",
            to("Body", body)
        ),
    );
    let _ = hips;
    let mut all = assets(PREFAB, &p);
    all.extend(extra);
    let mut b = build(all);
    assert!(b.notes.is_empty(), "{:?}", b.notes);

    assert_joined(&b);
    assert_eq!(world(&b.session, "Cap Model"), [0.0, 2.0, 0.0]);
    let cap = b.node("Cap Model");
    assert_eq!(
        b.path(cap),
        "Armature/Hips/Cap Model",
        "a bone proxy moves its object"
    );
    let physbone = b.session.components().iter();
    let skirt = b.node("Skirt");
    let physbone = physbone.filter(|c| c.node == skirt).map(|c| c.id).next();
    let fields = b.session.component_fields(physbone.unwrap()).unwrap();
    let parameter = fields.iter().find(|f| f.name == "parameter").unwrap();
    assert_eq!(parameter.value, "Outfit/Skirt");

    let open = b.parameter("Outfit/Open");
    assert_eq!((open.value_type, open.default, open.saved), (2, 1.0, true));
    let hat = b.parameter("Hat");
    assert_eq!((hat.value_type, hat.default), (0, 0.0));
    let mut menu = b.menu();
    menu.sort();
    let entry = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(
        menu,
        [
            entry("Hats/Cap", "Hat"),
            entry("Hats/Crown", "Hat"),
            entry("Hats/Halo", "Hat"),
            entry("Open", "Outfit/Open"),
        ]
    );

    let rest = AnimState::rest(b.session.avatar());
    assert!(b.shown(&rest, "Cap Model"), "the default hat is on already");
    let s = b.play(&[]);
    let hats = |b: &Built, s: &AnimState| {
        ["Cap Model", "Crown Model", "Halo Model"].map(|h| b.shown(s, h))
    };
    assert_eq!(hats(&b, &s), [true, false, false]);
    assert!(b.shown(&s, "Shirt"));
    assert_eq!(b.weights(&s, "Body"), [40.0, 0.0]);
    assert_eq!(b.weights(&s, "Shirt")[0], 40.0, "the shirt follows");
    assert_eq!(b.material(&s, "Body"), RED);

    let s = b.play(&[("Hat", 1.0), ("Outfit/Open", 0.0)]);
    assert_eq!(hats(&b, &s), [false, true, false]);
    assert!(!b.shown(&s, "Shirt"));
    assert_eq!(b.weights(&s, "Body"), [0.0, 70.0]);
    assert_eq!(b.weights(&s, "Shirt")[0], 0.0);
    assert_eq!(b.material(&s, "Body"), BLUE);

    let s = b.play(&[("Hat", 2.0)]);
    assert_eq!(hats(&b, &s), [false, false, true]);
    assert_eq!(b.weights(&s, "Body"), [0.0, 0.0]);
    assert_eq!(b.material(&s, "Body"), RED);
}

#[test]
fn tool_components_have_names() {
    let (mut p, [_, _, outfit, bones, _]) = dressed();
    p.tool(bones, "2df373bf91cf30b4bbd495e11cb1a2ec", "  suffix: .x\n");
    p.tool(outfit, VRCFURY, &fury("ArmatureLink", "", &[]));
    p.tool(outfit, &"9".repeat(32), "");
    let project = Project::from_assets(assets(PREFAB, &p));
    let s = Session::new(project, Path::new("x"), PREFAB, None).unwrap();
    let named = |n: &str| s.components().iter().filter(|c| c.kind == n).count();
    assert_eq!(named("Modular Avatar Merge Armature"), 1);
    assert_eq!(named("VRCFury ArmatureLink"), 1);
    assert_eq!(named("Unknown script"), 1);
}

/// A VRCFury component with one feature and its actions.
fn fury(class: &str, fields: &str, actions: &[(&str, String)]) -> String {
    let mut out = format!(
        "  version: 3\n  config:\n    features: []\n  content:\n    rid: 1000\n  references:\n    version: 2\n    RefIds:\n    - rid: 1000\n      type: {{class: {class}, ns: VF.Model.Feature, asm: VRCFury}}\n      data:\n{fields}"
    );
    for (i, (class, fields)) in actions.iter().enumerate() {
        let is_versioned = ["ObjectToggleAction", "MaterialPropertyAction"].contains(class);
        let version = u8::from(is_versioned);
        out += &format!(
            "    - rid: {}\n      type: {{class: {class}, ns: VF.Model.StateAction, asm: VRCFury}}\n      data:\n        version: {version}\n{fields}",
            1001 + i
        );
    }
    out
}

fn state(actions: std::ops::Range<usize>) -> String {
    let list: String = actions
        .map(|i| format!("          - rid: {}\n", 1001 + i))
        .collect();
    format!("        state:\n          actions:\n{list}")
}

#[test]
fn vrcfury_dresses_the_avatar() {
    let (mut p, [_, body, outfit, bones, shirt]) = dressed();
    let (controller, menu, parameters, extra) = shirt_toggle();
    p.tool(
        outfit,
        VRCFURY,
        &fury(
            "ArmatureLink",
            &format!(
                "        version: 7\n        propBone: {{fileID: {bones}0}}\n        linkTo:\n        - useBone: 0\n          bone: 0\n          useObj: 0\n          obj: {{fileID: 0}}\n          offset: Armature\n        removeBoneSuffix: .x\n        recursive: 1\n        alignPosition: 0\n        alignRotation: 0\n        alignScale: 0\n        autoScaleFactor: 1\n        scalingFactorPowersOf10Only: 1\n        skinRewriteScalingFactor: 1\n"
            ),
            &[],
        ),
    );
    let wrapped = |guid: &str, id: i64| {
        format!("{{objRef: {{fileID: {id}, guid: {guid}, type: 2}}, id: {guid}|x}}")
    };
    p.tool(
        outfit,
        VRCFURY,
        &fury(
            "FullController",
            &format!(
                "        version: 4\n        controllers:\n        - controller: {}\n          type: 5\n        menus:\n        - menu: {}\n          prefix: Clothes/Shirt\n        prms:\n        - parameters: {}\n        globalParams: []\n",
                wrapped(&controller, 9_100_000),
                wrapped(&menu, 11_400_000),
                wrapped(&parameters, 11_400_000)
            ),
            &[],
        ),
    );
    // A toggle that shares the name of the outfit's parameter.
    let on = |o: usize, mode: u8| {
        (
            "ObjectToggleAction",
            format!("        obj: {{fileID: {o}0}}\n        mode: {mode}\n"),
        )
    };
    let hat = p.add("Hat", Some(1), [0.0; 3]);
    let wig = p.add("Wig", Some(1), [0.0; 3]);
    let toggle = |name: &str, more: &str| {
        format!("        version: 3\n        name: {name}\n        saved: 1\n{more}")
    };
    p.tool(
        1,
        VRCFURY,
        &fury(
            "Toggle",
            &(toggle(
                "Clothes/Hat",
                "        useGlobalParam: 1\n        globalParam: Open\n        enableExclusiveTag: 1\n        exclusiveTag: head\n",
            ) + &state(0..5)),
            &[
                on(hat, 0),
                on(wig, 1),
                (
                    "MaterialPropertyAction",
                    format!("        renderer2: {{fileID: {body}0}}\n        affectAllMeshes: 0\n        propertyName: _Glow\n        propertyType: 0\n        value: 2\n"),
                ),
                (
                    "ScaleAction",
                    format!("        obj: {{fileID: {body}0}}\n        scale: 3\n"),
                ),
                (
                    "AnimationClipAction",
                    format!("        clip: {{objRef: {{fileID: 7400000, guid: {WAVE}, type: 2}}, id: {WAVE}|x}}\n"),
                ),
            ],
        ),
    );
    let halo = p.add("Halo", Some(1), [0.0; 3]);
    p.tool(
        1,
        VRCFURY,
        &fury(
            "Toggle",
            &(toggle(
                "Clothes/Halo",
                "        defaultOn: 1\n        enableExclusiveTag: 1\n        exclusiveTag: head\n",
            ) + &state(0..2)),
            &[on(halo, 0), ("SmoothLoopAction", String::new())],
        ),
    );
    p.tool(
        1,
        VRCFURY,
        &fury(
            "Toggle",
            &(toggle(
                "Smile",
                "        slider: 1\n        defaultSliderValue: 0.5\n",
            ) + &state(0..1)),
            &[(
                "BlendShapeAction",
                format!("        blendShape: Smile\n        blendShapeValue: 80\n        renderer: {{fileID: {body}2}}\n        allRenderers: 0\n"),
            )],
        ),
    );
    p.tool(
        1,
        VRCFURY,
        &fury(
            "BlendShapeLink",
            &format!(
                "        version: 1\n        linkSkins:\n        - renderer: {{fileID: {shirt}2}}\n        baseObj: Body\n        includeAll: 1\n        exactMatch: 0\n        excludes: []\n        includes: []\n"
            ),
            &[],
        ),
    );
    let mut all = assets(PREFAB, &p);
    all.extend(extra);
    all.insert(WAVE.into(), asset("Assets/Wave.anim", WAVE_CLIP.into()));
    let mut b = build(all);
    if is_real(Package::VrcFury) {
        assert!(b.notes.is_empty(), "{:?}", b.notes);
    } else {
        assert_eq!(b.notes.len(), 1, "{:?}", b.notes);
        assert!(b.notes[0].contains("SmoothLoop"));
    }

    assert_joined(&b);
    let menu = b.menu();
    let parameter_of = |label: &str| {
        let control = menu.iter().find(|(path, _)| path == label);
        control
            .unwrap_or_else(|| panic!("no {label} in {menu:?}"))
            .1
            .as_str()
    };
    let open = parameter_of("Clothes/Shirt/Open");
    assert_eq!(b.parameter(open).default, 1.0);
    assert_eq!(parameter_of("Clothes/Hat"), "Open");
    assert_ne!(open, "Open", "the outfit's parameter is its own");
    let (halo, smile) = (parameter_of("Clothes/Halo"), parameter_of("Smile"));
    assert_eq!(b.parameter(smile).default, 0.5);

    let s = b.play(&[]);
    let heads = |b: &Built, s: &AnimState| ["Hat", "Wig", "Halo"].map(|h| b.shown(s, h));
    assert_eq!(heads(&b, &s), [false, true, true]);
    assert!(b.shown(&s, "Shirt"));
    assert!((b.weights(&s, "Body")[0] - 40.0).abs() < 0.1);
    assert!((b.weights(&s, "Shirt")[0] - 40.0).abs() < 0.1);
    let glow = |b: &Built, s: &AnimState| {
        let n = b.node("Body");
        let all = &b.session.avatar().renderers;
        let r = all.iter().position(|r| r.node == n).unwrap();
        s.material_props[r].get("_Glow").and_then(|v| v[0])
    };
    assert_eq!(glow(&b, &s), Some(0.25));
    let moved = |b: &Built, s: &AnimState| {
        let n = b.node("Body");
        (s.pose.scale[n], s.pose.position[n], b.weights(s, "Body")[1])
    };
    assert_eq!(moved(&b, &s), ([1.0; 3], [0.0; 3], 0.0));

    let s = b.play(&[("Open", 1.0), (smile, 1.0), (open, 0.0)]);
    assert_eq!(heads(&b, &s), [true, false, false], "the hat ends the halo");
    assert!(!b.shown(&s, "Shirt"));
    assert!((b.weights(&s, "Body")[0] - 80.0).abs() < 0.1);
    assert_eq!(glow(&b, &s), Some(2.0));
    assert_eq!(moved(&b, &s), ([3.0; 3], [0.0, 5.0, 0.0], 60.0));

    let s = b.play(&[(halo, 1.0)]);
    assert_eq!(
        heads(&b, &s),
        [false, true, true],
        "and the other way round"
    );
    assert_eq!(glow(&b, &s), Some(0.25));
    assert_eq!(moved(&b, &s), ([1.0; 3], [0.0; 3], 0.0));
}

#[test]
fn a_preview_learns_what_the_built_avatar_changes() {
    let (mut p, _) = dressed();
    let (plain, _) = dressed();
    let session = |p: &Prefab| {
        let project = Project::from_assets(assets(PREFAB, p));
        Session::new(project, Path::new("x"), PREFAB, None).unwrap()
    };
    let built = |s: &Session| as_built(s.project(), s.package(), PREFAB, None).unwrap();
    assert!(built(&session(&plain)).is_none());

    let hidden = p.add("Notes", Some(1), [0.0; 3]);
    p.objects[hidden - 1].tag = "EditorOnly";
    let mut edited = session(&p);
    let mut shown = None;
    let new = built(&edited);
    replace_built(&mut edited, &mut shown, new);
    let changes = shown.as_mut().unwrap().session.take_changes();
    assert!(changes.pose && !changes.rebuild, "{changes:?}");

    let again = built(&edited);
    replace_built(&mut edited, &mut shown, again);
    let changes = shown.as_mut().unwrap().session.take_changes();
    assert_eq!(changes, Changes::default());

    replace_built(&mut edited, &mut shown, None);
    assert!(edited.take_changes().pose);
}
