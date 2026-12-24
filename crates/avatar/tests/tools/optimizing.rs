//! Optimizing: what is always shown together becomes one mesh, and nothing else changes.

use avatar::ToggleShape;
use avatar::tools::{Cost, optimize};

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
    let optimized = optimize(&project, PREFAB, None).unwrap();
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
        let optimized = optimize(session.project(), PREFAB, None).unwrap();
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
