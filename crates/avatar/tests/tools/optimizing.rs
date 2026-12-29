//! Optimizing: what is always shown together becomes one mesh, and nothing else changes.

use avatar::ToggleShape;
#[cfg(windows)]
use avatar::bundle::{self, BuildOptions};
use avatar::tools::{Cost, OptimizeFor, optimize};
#[cfg(windows)]
use unity_assets::{
    LoadOptions, bundle::UnityFsBundle, serialized::SerializedFile, value::ReadLimits,
};

use super::*;

const SOLID: &str = "88888888888888888888888888888888";
const SEE_THROUGH: &str = "99999999999999999999999999999999";

fn shader(name: &str, queue: &str) -> PackageAsset {
    let text = format!(
        "Shader \"{name}\" {{ SubShader {{ Tags {{ \"Queue\"=\"{queue}\" }} Pass {{ Color (1,1,1,1) }} }} }}"
    );
    asset(&format!("Assets/{name}.shader"), text.into_bytes())
}

/// Red is opaque, blue is not.
fn with_shaders(mut assets: Assets) -> Assets {
    for (material, id, shader) in [
        (RED, SOLID, shader("Solid", "Geometry")),
        (BLUE, SEE_THROUGH, shader("SeeThrough", "Transparent")),
    ] {
        let asset = assets.get_mut(material).unwrap();
        let text = String::from_utf8(asset.data.as_deref().unwrap().to_vec()).unwrap();
        let reference = format!(
            "m_Shader: {{fileID: 4800000, guid: {id}, type: 3}}\n  m_CustomRenderQueue: -1"
        );
        let text = text.replace("m_Shader: {fileID: 0}", &reference);
        asset.data = Some(text.into_bytes().into());
        assets.insert(id.into(), shader);
    }
    assets
}

#[test]
fn animations_it_cannot_read_stop_it() {
    let mut w = Wardrobe::new();
    w.wear("Skin");
    let project = Project::from_assets(with_shaders(assets(PREFAB, &w.prefab)));
    let mut s = Session::new(project, Path::new("x"), PREFAB, None).unwrap();
    s.apply(Op::AddToggle(toggle("Hero", &["Skin"]))).unwrap();
    let mut project = Project::clone(s.project());
    let clip = project.assets.values_mut();
    for a in clip.filter(|a| a.path.ends_with(".anim")) {
        a.path = a.path.replace(".anim", ".asset");
    }
    let optimized = optimize(&project, PREFAB, None, OptimizeFor::Rendering).unwrap();
    assert_eq!(optimized.before, optimized.after);
    assert!(
        optimized.notes[0].contains(".asset"),
        "{:?}",
        optimized.notes
    );
}

struct Wardrobe {
    prefab: Prefab,
    bones: [usize; 2],
}

impl Wardrobe {
    fn new() -> Wardrobe {
        let mut prefab = Prefab::avatar();
        let hips = prefab.add("Hips", Some(1), [0.0, 1.0, 0.0]);
        let spine = prefab.add("Spine", Some(hips), [0.0, 0.2, 0.0]);
        Wardrobe {
            prefab,
            bones: [hips, spine],
        }
    }

    /// Hangs a triangle on the bones. Returns its object.
    fn wear(&mut self, name: &str) -> usize {
        let n = self.prefab.add(name, Some(1), [0.0; 3]);
        self.prefab.mesh(n, &self.bones);
        n
    }

    fn fields(&mut self, n: usize) -> &mut String {
        &mut self.prefab.objects[n - 1].components[0].2
    }

    fn optimized(&self, toggles: Vec<Toggle>) -> (Built, Cost, Cost) {
        let assets = with_shaders(assets(PREFAB, &self.prefab));
        let project = Project::from_assets(assets);
        let mut session = Session::new(project, Path::new("x"), PREFAB, None).unwrap();
        for toggle in toggles {
            session.apply(Op::AddToggle(toggle)).unwrap();
        }
        let goal = OptimizeFor::Rendering;
        let optimized = optimize(session.project(), PREFAB, None, goal).unwrap();
        let session = Session::new(optimized.project, Path::new("x"), PREFAB, None).unwrap();
        let descriptor = session.descriptor().unwrap().clone();
        let player = Player::load(
            &mut Project::clone(session.project()),
            session.avatar(),
            &descriptor,
            session.parameters(),
            &mut Clips::default(),
        );
        let built = Built {
            session,
            player,
            notes: Vec::new(),
        };
        (built, optimized.before, optimized.after)
    }
}

fn toggle(name: &str, objects: &[&str]) -> Toggle {
    Toggle {
        name: name.into(),
        objects: objects.iter().map(|o| o.to_string()).collect(),
        ..Toggle::default()
    }
}

/// The objects with a mesh, and its triangles.
fn drawn(b: &Built) -> Vec<(&str, usize)> {
    let av = b.session.avatar();
    let drawn = av.renderers.iter().map(|r| {
        let mesh = &av.meshes[&r.mesh.as_ref().unwrap().0];
        (av.nodes[r.node].name.as_str(), mesh.indices.len() / 3)
    });
    drawn.collect()
}

fn mesh_of<'a>(b: &'a Built, name: &str) -> &'a Mesh {
    let av = b.session.avatar();
    let n = b.node(name);
    let r = av.renderers.iter().find(|r| r.node == n).unwrap();
    &av.meshes[&r.mesh.as_ref().unwrap().0]
}

#[test]
fn meshes_shown_together_become_one() {
    let mut w = Wardrobe::new();
    for name in ["Skin", "Shoes", "Hat", "Scarf", "Cape"] {
        w.wear(name);
    }
    let toggles = vec![
        toggle("Winter", &["Hat", "Scarf"]),
        toggle("Hero", &["Cape"]),
    ];
    let (mut b, before, after) = w.optimized(toggles);
    assert_eq!(drawn(&b), [("Skin", 2), ("Hat", 2), ("Cape", 1)]);
    assert_eq!((before.meshes, before.material_slots), (5, 5));
    assert_eq!((after.meshes, after.material_slots), (3, 3));
    assert_eq!(before.vertices, after.vertices);

    let state = b.play(&[("Winter", 1.0)]);
    assert!(b.shown(&state, "Hat") && !b.shown(&state, "Cape"));
    let state = b.play(&[("Winter", 0.0), ("Hero", 1.0)]);
    assert!(!b.shown(&state, "Hat") && b.shown(&state, "Cape"));
}

#[test]
fn what_nothing_can_show_leaves() {
    let mut w = Wardrobe::new();
    w.wear("Skin");
    let ghost = w.wear("Ghost");
    let hidden = w.wear("Hidden");
    for n in [ghost, hidden] {
        w.prefab.objects[n - 1].active = false;
    }
    let (b, ..) = w.optimized(vec![toggle("Reveal", &["Hidden"])]);
    assert_eq!(drawn(&b), [("Skin", 1), ("Hidden", 1)]);
}

#[test]
fn see_through_meshes_keep_their_order() {
    let mut w = Wardrobe::new();
    w.wear("Skin");
    for name in ["Glasses", "Visor"] {
        let n = w.wear(name);
        let fields = w.fields(n);
        *fields = fields.replace(RED, BLUE);
    }
    let (b, ..) = w.optimized(Vec::new());
    assert_eq!(drawn(&b), [("Skin", 1), ("Glasses", 1), ("Visor", 1)]);
}

#[test]
fn meshes_in_the_space_of_their_own_object_stay_apart() {
    let mut w = Wardrobe::new();
    let root_bone = format!("m_RootBone: {{fileID: {}1}}", w.bones[0]);
    for name in ["Skin", "Shoes"] {
        let n = w.wear(name);
        let fields = w.fields(n);
        *fields = fields.replace(&root_bone, "m_RootBone: {fileID: 0}");
    }
    let (b, ..) = w.optimized(Vec::new());
    assert_eq!(drawn(&b).len(), 2);
}

#[test]
fn unmoved_shapes_go_into_the_mesh() {
    let mut w = Wardrobe::new();
    let skin = w.wear("Skin");
    let fields = w.fields(skin);
    *fields = fields.replacen("  - 0\n  - 0\n", "  - 50\n  - 0\n", 1);
    let (b, before, after) = w.optimized(Vec::new());
    assert_eq!((before.blend_shapes, after.blend_shapes), (2, 0));
    let y = mesh_of(&b, "Skin").positions[0][1];
    assert!((y - 0.05).abs() < 1e-6, "{y}");
}

#[test]
fn shapes_move_with_their_mesh() {
    let mut w = Wardrobe::new();
    w.wear("Skin");
    w.wear("Shoes");
    let heels = Toggle {
        shapes: vec![ToggleShape {
            object: "Shoes".into(),
            shape: "Shrink".into(),
            off: 0.0,
            on: 80.0,
        }],
        ..toggle("Heels", &[])
    };
    let (mut b, ..) = w.optimized(vec![heels]);
    assert_eq!(drawn(&b), [("Skin", 2)]);
    let shapes = &mesh_of(&b, "Skin").blend_shapes;
    let names: Vec<&str> = shapes.channels.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Shrink"]);
    let moved: Vec<u32> = shapes.vertices.iter().map(|v| v.index).collect();
    assert_eq!(moved, [3], "only the shoes' first vertex");
    let state = b.play(&[("Heels", 1.0)]);
    assert_eq!(b.weights(&state, "Skin"), [80.0]);
}

#[test]
fn shapes_of_one_name_that_move_apart_stay_apart() {
    let mut w = Wardrobe::new();
    let shape = |object: &str| Toggle {
        shapes: vec![ToggleShape {
            object: object.into(),
            shape: "Shrink".into(),
            off: 0.0,
            on: 100.0,
        }],
        ..toggle(object, &[])
    };
    for name in ["Skin", "Shoes"] {
        w.wear(name);
    }
    let (mut b, ..) = w.optimized(vec![shape("Skin"), shape("Shoes")]);
    assert_eq!(drawn(&b), [("Skin", 1), ("Shoes", 1)]);
    let state = b.play(&[("Shoes", 1.0)]);
    assert_eq!(b.weights(&state, "Skin"), [0.0]);
    assert_eq!(b.weights(&state, "Shoes"), [100.0]);
}

#[test]
fn visemes_stay_where_the_descriptor_looks() {
    let mut w = Wardrobe::new();
    let hat = w.wear("Hat");
    let head = w.wear("Head");
    w.prefab.objects[0].components[0].2 += &format!(
        "  lipSync: 3\n  VisemeSkinnedMesh: {{fileID: {head}2}}\n  VisemeBlendShapes:\n  - Smile\n"
    );
    let (b, ..) = w.optimized(Vec::new());
    assert!(hat < head, "the mesh with the visemes isn't first");
    assert_eq!(drawn(&b), [("Head", 2)]);
    let shapes = &mesh_of(&b, "Head").blend_shapes;
    assert_eq!(shapes.channels.len(), 1);
    assert_eq!(shapes.channels[0].name, "Smile");
}

/// An avatar whose only mesh has the red material, which uses the first of `shaders`, and a toggle
/// for it. The material's `_Glow` is 0.25.
fn glowing_avatar(shaders: &[(&str, &str)]) -> Project {
    let mut w = Wardrobe::new();
    w.wear("Skin");
    let mut all = with_shaders(assets(PREFAB, &w.prefab));
    for (i, (name, text)) in shaders.iter().enumerate() {
        let guid = if i == 0 {
            SOLID.into()
        } else {
            format!("{i:032}")
        };
        let path = format!("Assets/{name}.shader");
        all.insert(guid, asset(&path, text.as_bytes().to_vec()));
    }
    let mut s = Session::new(Project::from_assets(all), Path::new("x"), PREFAB, None).unwrap();
    let toggle = Toggle {
        default_on: true,
        ..toggle("Shine", &["Skin"])
    };
    s.apply(Op::AddToggle(toggle)).unwrap();
    Project::clone(s.project())
}

fn text_of(asset: &PackageAsset) -> String {
    String::from_utf8(asset.data.as_deref().unwrap().to_vec()).unwrap()
}

fn replace(asset: &mut PackageAsset, changes: &[(&str, &str)]) {
    let mut text = text_of(asset);
    for (from, to) in changes {
        assert!(text.contains(from), "no {from:?} in {text}");
        text = text.replace(from, to);
    }
    asset.data = Some(text.into_bytes().into());
}

/// The shaders that the optimizer makes for [`glowing_avatar`], and for how many materials.
fn optimized_shaders(shaders: &[(&str, &str)], animates_glow: bool) -> (usize, Vec<String>) {
    let mut project = glowing_avatar(shaders);
    let clips = project.assets.values_mut();
    for clip in clips.filter(|a| animates_glow && a.path.ends_with(".anim")) {
        let of_material = [
            ("m_IsActive", "material._Glow"),
            ("classID: 1\n", "classID: 137\n"),
        ];
        replace(clip, &of_material);
    }
    let optimized = optimize(&project, PREFAB, None, OptimizeFor::Rendering).unwrap();
    let assets = optimized.project.assets.values();
    let made = assets.filter(|a| a.path.ends_with(".shader"));
    let made = made.map(text_of);
    let made = made.filter(|text| !shaders.iter().any(|(_, known)| known == text));
    (
        optimized.simplified_materials,
        made.filter(|text| text.contains("CGPROGRAM") || text.contains("UsePass"))
            .collect(),
    )
}

fn glowing(name: &str, passes: &str) -> String {
    format!(
        "Shader \"{name}\" {{ Properties {{ _Glow (\"\", Float) = 0\n _Dim (\"\", Float) = 2\n \
         [PerRendererData] _Own (\"\", Float) = 3 }} SubShader {{ {passes} }} }}"
    )
}

const PASS: &str = "Pass { Name \"MAIN\"\nCGPROGRAM\n#pragma vertex vert\nENDCG\n}";

#[test]
fn values_nothing_animates_become_part_of_the_shader() {
    let glow = glowing("Glow", PASS);
    let (count, made) = optimized_shaders(&[("Glow", &glow)], false);
    assert_eq!((count, made.len()), (1, 1));
    assert!(made[0].contains("#pragma unbound_constant _Glow 0.25\n"));
    assert!(made[0].contains("#pragma unbound_constant _Dim 2.0\n"));
    assert!(!made[0].contains("_constant _Own"));

    let (_, made) = optimized_shaders(&[("Glow", &glow)], true);
    assert!(!made[0].contains("_constant _Glow"));
    assert!(made[0].contains("#pragma unbound_constant _Dim 2.0\n"));
}

const CONTROLLER: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OVERRIDES: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const GLOW_CLIP: &str = "cccccccccccccccccccccccccccccccc";

/// An avatar with a pet that has a `component` of its own, and what that may play: a controller, an
/// override of an empty one, and a clip. All of them end in the clip, which animates `_Glow`.
fn avatar_with_pet(component: (i32, &'static str, &str)) -> Project {
    let (class_id, type_name, fields) = component;
    let mut w = Wardrobe::new();
    w.wear("Skin");
    let pet = w.wear("Pet");
    let parts = &mut w.prefab.objects[pet - 1].components;
    parts.push((class_id, type_name, fields.into()));

    let mut all = with_shaders(assets(PREFAB, &w.prefab));
    all.insert(
        SOLID.into(),
        asset("Assets/Glow.shader", glowing("Glow", PASS).into_bytes()),
    );
    let yaml = |path: &str, body: String| {
        let head = "%YAML 1.1\n%TAG !u! tag:unity3d.com,2011:\n";
        asset(path, format!("{head}{body}").into_bytes())
    };
    let clip = format!("{{fileID: 7400000, guid: {GLOW_CLIP}, type: 2}}");
    let state = format!(
        "--- !u!91 &9100000\nAnimatorController:\n  m_Name: Pet\n--- !u!1102 &1\nAnimatorState:\n  m_Motion: {clip}\n"
    );
    let overrides = format!(
        "--- !u!221 &22100000\nAnimatorOverrideController:\n  m_Controller: {{fileID: 0}}\n  m_Clips:\n  - m_OriginalClip: {{fileID: 0}}\n    m_OverrideClip: {clip}\n"
    );
    let glow = WAVE_CLIP.replace("blendShape.Shrink", "material._Glow");
    let glow = glow.replace("path: Body", "path: ");
    all.extend([
        (CONTROLLER.into(), yaml("Assets/Pet.controller", state)),
        (
            OVERRIDES.into(),
            yaml("Assets/Pet.overrideController", overrides),
        ),
        (
            GLOW_CLIP.into(),
            asset("Assets/Glow.anim", glow.into_bytes()),
        ),
    ]);
    Project::from_assets(all)
}

fn shaders_with_values(project: &Project) -> Vec<String> {
    let shaders = project.assets.values();
    let shaders = shaders.filter(|a| a.path.ends_with(".shader")).map(text_of);
    shaders.filter(|t| t.contains("unbound_constant")).collect()
}

/// Up to 0.0.6 only the animations of the avatar's descriptor counted. What an object inside the
/// avatar animated by itself, such as the glow of a pet, became a constant and stood still.
#[test]
fn values_that_an_object_animates_by_itself_stay() {
    let plays = |field: &str, file_id: i64, guid: &str| {
        format!("  {field}{{fileID: {file_id}, guid: {guid}, type: 2}}\n")
    };
    let animations = "m_Animations:\n  - ";
    let components = [
        (95, "Animator", plays("m_Controller: ", 9100000, CONTROLLER)),
        (95, "Animator", plays("m_Controller: ", 22100000, OVERRIDES)),
        (111, "Animation", plays("m_Animation: ", 7400000, GLOW_CLIP)),
        (111, "Animation", plays(animations, 7400000, GLOW_CLIP)),
    ];
    for (class_id, type_name, fields) in &components {
        let project = avatar_with_pet((*class_id, type_name, fields));
        for goal in OptimizeFor::ALL {
            let optimized = optimize(&project, PREFAB, None, goal).unwrap();
            assert_eq!(optimized.after.meshes, 2, "the pet is a part of the skin");
            let made = shaders_with_values(&optimized.project);
            assert!(!made.is_empty(), "{fields}{goal:?}");
            for text in made {
                assert!(text.contains("_constant _Dim 2.0\n"));
                assert!(!text.contains("_constant _Glow"), "{fields}{goal:?}");
            }
        }
    }
}

/// VRChat plays the descriptor's controllers in place of this one, which is often a leftover.
#[test]
fn the_controller_of_the_avatars_own_animator_does_not_count() {
    let mut project = avatar_with_pet((95, "Animator", "  m_Controller: {fileID: 0}\n"));
    let prefab = project.assets.values_mut().find(|a| a.path == PREFAB);
    let on_root = format!(
        "--- !u!95 &19\nAnimator:\n  m_GameObject: {{fileID: 10}}\n  m_Enabled: 1\n  m_Controller: {{fileID: 9100000, guid: {CONTROLLER}, type: 2}}\n--- !u!4 &11\n"
    );
    let listed = "  - component: {fileID: 12}\n";
    let both = format!("{listed}  - component: {{fileID: 19}}\n");
    replace(
        prefab.unwrap(),
        &[(listed, &both), ("--- !u!4 &11\n", &on_root)],
    );
    let optimized = optimize(&project, PREFAB, None, OptimizeFor::Rendering).unwrap();
    let made = shaders_with_values(&optimized.project);
    assert!(made.iter().any(|t| t.contains("_constant _Glow 0.25\n")));
}

#[test]
fn shaders_whose_passes_another_uses_get_the_values_too() {
    let user = glowing("User", "UsePass \"Library/MAIN\"");
    let library = glowing("Library", PASS);
    let (count, made) = optimized_shaders(&[("User", &user), ("Library", &library)], false);
    assert_eq!((count, made.len()), (1, 2));
    let library = made.iter().find(|s| s.contains(PASS_START)).unwrap();
    let name = library.split('"').nth(1).unwrap();
    assert!(name.starts_with("Library "), "{name}");
    let user = made.iter().find(|s| s.contains("UsePass")).unwrap();
    assert!(user.contains(&format!("UsePass \"{name}/MAIN\"")), "{user}");
}

const PASS_START: &str = "CGPROGRAM\n#pragma unbound_constant _Glow 0.25\n";

#[test]
fn locked_and_surface_shaders_stay() {
    let locked = glowing("Hidden/Locked/Glow", PASS);
    let surface = glowing("Glow", &PASS.replace("vertex vert", "surface surf Lambert"));
    for text in [locked, surface] {
        assert_eq!(optimized_shaders(&[("Glow", &text)], false), (0, vec![]));
    }
}

/// Shows the blue material on the mesh, in place of the red one.
const SWAP: &str = "m_PPtrCurves:
  - curve:
    - time: 0
      value: {fileID: 2100000, guid: 66666666666666666666666666666666, type: 2}
    attribute: m_Materials.Array.data[0]
    path: Skin
    classID: 137
    script: {fileID: 0}
";

/// An avatar whose mesh has the red material until an animation shows the blue one. Both use a
/// shader with `passes`, with a `_Glow` of 0.25 and 0.5. If blue is a variant of red, it can't get
/// another shader.
fn red_and_blue(passes: &str, blue_is_variant: bool) -> Project {
    let mut project = glowing_avatar(&[("Glow", &glowing("Glow", passes))]);
    let mut clips = project.assets.values_mut();
    let clip = clips.find(|a| a.path.ends_with(".anim")).unwrap();
    replace(clip, &[("m_PPtrCurves: []\n", SWAP)]);
    let blue = project.assets.get_mut(BLUE).unwrap();
    replace(blue, &[("_Glow: 0.25", "_Glow: 0.5"), (SEE_THROUGH, SOLID)]);
    if blue_is_variant {
        let parent = format!("  m_Parent: {{fileID: 2100000, guid: {RED}, type: 2}}\n  m_Shader");
        replace(blue, &[("  m_Shader", &parent)]);
    }
    project
}

/// The shaders that the materials of [`red_and_blue`] end up with.
fn shaders_of_red_and_blue(goal: OptimizeFor, blue_is_variant: bool) -> [String; 2] {
    let project = red_and_blue(PASS, blue_is_variant);
    let optimized = optimize(&project, PREFAB, None, goal).unwrap();
    let assets = &optimized.project.assets;
    [RED, BLUE].map(|material| {
        let text = text_of(&assets[material]);
        let shader = text.split("m_Shader:").nth(1).unwrap();
        let guid = shader.split("guid: ").nth(1).unwrap();
        text_of(&assets[&guid[..32]])
    })
}

/// Up to 0.0.5 only the materials on meshes got a shader with their values. An avatar with other
/// faces to swap in kept the original for those, several MB beside all the copies.
#[test]
fn materials_that_only_animations_show_get_their_own_shader_too() {
    let [red, blue] = shaders_of_red_and_blue(OptimizeFor::Rendering, false);
    assert!(red.contains("#pragma unbound_constant _Glow 0.25\n"));
    assert!(blue.contains("#pragma unbound_constant _Glow 0.5\n"));
}

/// A shader is up to 2 MB, however little of it a material uses, so one for each material makes an
/// avatar bigger than it was. In December 2026 one of 3.7 MB had 6.2 MB after it was optimized.
#[test]
fn for_size_materials_share_a_shader() {
    let [red, blue] = shaders_of_red_and_blue(OptimizeFor::Size, false);
    assert_eq!(red, blue);
    assert!(red.contains("#pragma unbound_constant _Dim 2.0\n"));
    assert!(!red.contains("_constant _Glow"), "they have different ones");
}

/// The copy would be in the file as well as the original, which the variant still needs.
#[test]
fn for_size_a_shader_that_has_to_stay_is_not_copied() {
    let original = glowing("Glow", PASS);
    let made = shaders_of_red_and_blue(OptimizeFor::Size, true);
    assert_eq!(made, [original.clone(), original.clone()]);
    let [red, blue] = shaders_of_red_and_blue(OptimizeFor::Rendering, true);
    assert!(red != original && blue == original);
}

/// Reads `_Sparkle` only with a `_Glow` of more than 0.3, and needs none of Unity's shader files.
#[cfg(windows)]
const SPARKLING: &str = "Pass {
HLSLPROGRAM
#pragma vertex vert
#pragma fragment frag
Texture2D _Sparkle;
SamplerState sampler_Sparkle;
float _Glow;
float4 vert(float4 at : POSITION) : SV_Position { return at; }
float4 frag(float4 at : SV_Position) : SV_Target {
    return _Glow > 0.3 ? _Sparkle.Sample(sampler_Sparkle, at.xy) : 1;
}
ENDHLSL
}";

/// Gives `material` a `_Sparkle` of one shade, called `name`.
#[cfg(windows)]
fn add_sparkle(project: &mut Project, material: &str, name: &str, shade: u8) {
    const TGA_4X4: [u8; 18] = [0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 0, 4, 0, 24, 0];
    let guid = format!("{shade:032}");
    let slot = format!(
        "m_TexEnvs:\n    - _Sparkle:\n        m_Texture: {{fileID: 2800000, guid: {guid}, type: 3}}\n        \
         m_Scale: {{x: 1, y: 1}}\n        m_Offset: {{x: 0, y: 0}}"
    );
    let material = project.assets.get_mut(material).unwrap();
    replace(material, &[("m_TexEnvs: []", &slot)]);
    let image = [&TGA_4X4[..], &[shade; 4 * 4 * 3]].concat();
    let meta = b"TextureImporter:\n  textureType: 0\n".to_vec();
    let texture = PackageAsset {
        meta: Some(meta.into()),
        ..asset(&format!("Assets/{name}.tga"), image)
    };
    project.assets.insert(guid, texture);
}

/// The names of the textures in the avatar's file.
#[cfg(windows)]
fn textures_in_file(project: &Project, optimize: Option<OptimizeFor>) -> Vec<String> {
    const TEXTURE_2D: i32 = 28;
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("sparkling-{optimize:?}"));
    let sources = folder.join("sources");
    project.write_shader_sources(&sources).unwrap();
    let dirs = Dirs {
        shaders: ShaderDirs::new(project, sources, PathBuf::new(), None),
        textures: folder.join("textures"),
        objects: folder.join("objects"),
        meshes: folder.join("meshes"),
        tools: None,
    };
    let options = BuildOptions {
        optimize,
        ..BuildOptions::default()
    };
    let packed = bundle::build(project, PREFAB, &dirs, &options).unwrap();
    assert_eq!(packed.warnings, [""; 0]);
    let bundle = UnityFsBundle::parse(packed.bytes, &LoadOptions::default()).unwrap();
    let file = bundle.read_node(&bundle.nodes()[0].clone()).unwrap();
    let file = SerializedFile::parse(file).unwrap();
    let textures = file.objects.iter().filter(|o| o.class_id == TEXTURE_2D);
    let names = textures.map(|texture| {
        let texture = file.read_value(texture, &ReadLimits::default()).unwrap();
        texture.get("m_Name").unwrap().as_str().unwrap().to_string()
    });
    let mut names: Vec<_> = names.collect();
    names.sort();
    names
}

/// One texture can be bigger than ten shaders. Those of features that are switched off are left
/// out, and must not come back because another material with the same shader uses the feature.
#[cfg(windows)]
#[test]
fn textures_that_a_material_never_shows_are_left_out() {
    for blue_is_variant in [false, true] {
        let mut project = red_and_blue(SPARKLING, blue_is_variant);
        add_sparkle(&mut project, RED, "Unseen", 40);
        add_sparkle(&mut project, BLUE, "Seen", 200);
        assert_eq!(textures_in_file(&project, None), ["Seen", "Unseen"]);
        for goal in OptimizeFor::ALL {
            let left = textures_in_file(&project, Some(goal));
            assert_eq!(left, ["Seen"], "{goal:?}, {blue_is_variant}");
        }
    }
}
