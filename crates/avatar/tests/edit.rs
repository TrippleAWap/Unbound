//! Edits on a small made-up avatar: what lands in the YAML, undo, and the recipe file.

use std::collections::BTreeMap;
use std::path::Path;

use avatar::{Op, PropertyValue, Session, Toggle};
use import::avatar::load;
use import::controller::{Controller, ExpressionParameter, descriptor, expression_parameters};
use import::menu::{ControlType, Menu, MenuControl, expressions_menu};
use import::project::Project;
use import::unitypackage::PackageAsset;
use serde_json::{Value, json};

const PREFAB: &str = "Assets/Bot.prefab";
const PREFAB_GUID: &str = "11111111111111111111111111111111";
const SDK: &str = "67cc4cb7839cd3741b63733d5adf0442";

/// A root with the descriptor (default layers), `Armature/Hips`, `Hat` and `Hair` with a
/// PhysBone rooted at the hips.
fn prefab() -> String {
    let object = |go: i64, tr: i64, name: &str, comps: &str| {
        format!(
            "--- !u!1 &{go}\nGameObject:\n  m_Component:\n  - component: {{fileID: {tr}}}\n{comps}  m_Name: {name}\n  m_IsActive: 1\n"
        )
    };
    let transform = |tr: i64, go: i64, father: i64, children: &[i64]| {
        let list: String = children
            .iter()
            .map(|c| format!("\n  - {{fileID: {c}}}"))
            .collect();
        let list = if list.is_empty() { " []".into() } else { list };
        format!(
            "--- !u!4 &{tr}\nTransform:\n  m_GameObject: {{fileID: {go}}}\n  m_LocalRotation: {{x: 0, y: 0, z: 0, w: 1}}\n  m_LocalPosition: {{x: 0, y: 0, z: 0}}\n  m_LocalScale: {{x: 1, y: 1, z: 1}}\n  m_Children:{list}\n  m_Father: {{fileID: {father}}}\n"
        )
    };
    [
        "%YAML 1.1\n%TAG !u! tag:unity3d.com,2011:\n".to_string(),
        object(10, 11, "Bot", "  - component: {fileID: 12}\n"),
        transform(11, 10, 0, &[21, 41, 51]),
        format!(
            "--- !u!114 &12\nMonoBehaviour:\n  m_GameObject: {{fileID: 10}}\n  m_Enabled: 1\n  m_Script: {{fileID: 542108242, guid: {SDK}, type: 3}}\n  m_Name: \n  customExpressions: 0\n  expressionsMenu: {{fileID: 0}}\n  expressionParameters: {{fileID: 0}}\n  customizeAnimationLayers: 0\n  baseAnimationLayers:\n  - isEnabled: 0\n    type: 0\n    animatorController: {{fileID: 0}}\n    mask: {{fileID: 0}}\n    isDefault: 1\n  - isEnabled: 0\n    type: 5\n    animatorController: {{fileID: 0}}\n    mask: {{fileID: 0}}\n    isDefault: 1\n  specialAnimationLayers: []\n"
        ),
        object(20, 21, "Armature", ""),
        transform(21, 20, 11, &[31]),
        object(30, 31, "Hips", ""),
        transform(31, 30, 21, &[]),
        object(40, 41, "Hat", ""),
        transform(41, 40, 11, &[]),
        object(50, 51, "Hair", "  - component: {fileID: 52}\n"),
        transform(51, 50, 11, &[]),
        "--- !u!114 &52\nMonoBehaviour:\n  m_GameObject: {fileID: 50}\n  m_Enabled: 1\n  m_Script: {fileID: 1661641543, guid: 2a2c05204084d904aa4945ccff20d8e5, type: 3}\n  m_Name: \n  rootTransform: {fileID: 31}\n  pull: 0.3\n  limitRotation: {x: 1, y: 2, z: 3}\n  colliders: []\n".to_string(),
    ]
    .concat()
}

const MATERIAL: &str = "%YAML 1.1
%TAG !u! tag:unity3d.com,2011:
--- !u!21 &2100000
Material:
  serializedVersion: 8
  m_Name: Red
  m_Shader: {fileID: 4800000, guid: 33333333333333333333333333333333, type: 3}
  m_ValidKeywords: []
  m_CustomRenderQueue: -1
  m_SavedProperties:
    serializedVersion: 3
    m_TexEnvs: []
    m_Ints: []
    m_Floats:
    - _Gloss: 0.5
    m_Colors:
    - _Color: {r: 1, g: 0, b: 0, a: 1}
";

const SHADER: &str = "Shader \"Test\" {
Properties {
  _MainTex (\"Texture\", 2D) = \"white\" {}
  _Color (\"Color\", Color) = (1,1,1,1)
  _Gloss (\"Gloss\", Range(0, 1)) = 0.5
  [Toggle(_GLOW)] _Glow (\"Glow\", Float) = 0
}
SubShader { Pass { } }
}";

fn asset(path: &str, data: &str) -> PackageAsset {
    PackageAsset {
        path: path.into(),
        data: Some(data.as_bytes().into()),
        meta: None,
    }
}

fn open_at(package: &Path) -> Session {
    let assets = BTreeMap::from([
        (PREFAB_GUID.to_string(), asset(PREFAB, &prefab())),
        ("2".repeat(32), asset("Assets/Red.mat", MATERIAL)),
        ("3".repeat(32), asset("Assets/Test.shader", SHADER)),
    ]);
    Session::new(Project::from_assets(assets), package, PREFAB, None).unwrap()
}

fn open() -> Session {
    open_at(Path::new("nowhere/Bot.unitypackage"))
}

/// The prefab as the bundle builder and the preview read it.
fn reread(s: &Session) -> import::avatar::Avatar {
    load(&mut Project::clone(s.project()), PREFAB).unwrap()
}

fn field(s: &Session, component: i64, name: &str) -> Value {
    let fields = s.component_fields(component).unwrap();
    fields.into_iter().find(|f| f.name == name).unwrap().value
}

fn bytes(s: &Session) -> Vec<u8> {
    s.project().assets[PREFAB_GUID]
        .data
        .as_deref()
        .unwrap()
        .to_vec()
}

#[test]
fn object_edits_land_in_the_prefab() {
    let mut s = open();
    let hips = "Armature/Hips".to_string();
    s.apply(Op::SetActive {
        object: "Hat".into(),
        active: false,
    })
    .unwrap();
    s.apply(Op::SetTransform {
        object: hips.clone(),
        position: Some([0.0, 1.5, -0.25]),
        rotation: None,
        scale: Some([2.0; 3]),
    })
    .unwrap();
    let av = reread(&s);
    assert_eq!(av.nodes, s.avatar().nodes);
    let n = s.find_object(&hips).unwrap();
    assert_eq!(av.nodes[n].position, [0.0, 1.5, -0.25]);
    assert_eq!(av.nodes[n].scale, [2.0; 3]);
    assert!(!av.nodes[s.find_object("Hat").unwrap()].active);
    let bad = Op::SetActive {
        object: "Nope".into(),
        active: true,
    };
    assert!(s.apply(bad).is_err());
}

#[test]
fn undo_restores_bytes_and_a_drag_is_one_step() {
    let mut s = open();
    let start = bytes(&s);
    for x in 1..=5 {
        s.apply_live(Op::SetTransform {
            object: "Hat".into(),
            position: Some([x as f32, 0.0, 0.0]),
            rotation: None,
            scale: None,
        })
        .unwrap();
    }
    s.seal();
    assert_eq!(s.ops().len(), 1);
    let moved = bytes(&s);
    s.apply(Op::SetTransform {
        object: "Hat".into(),
        position: Some([9.0; 3]),
        rotation: None,
        scale: None,
    })
    .unwrap();
    assert_eq!(s.ops().len(), 2, "sealed gestures don't join");
    assert!(s.undo());
    assert_eq!(bytes(&s), moved);
    assert!(s.undo());
    assert_eq!(bytes(&s), start);
    assert!(!s.dirty());
    assert!(!s.undo());
    assert!(s.redo() && s.redo());
    assert_eq!(s.avatar().nodes, reread(&s).nodes);
    assert_eq!(
        s.avatar().nodes[s.find_object("Hat").unwrap()].position,
        [9.0; 3]
    );
}

#[test]
fn component_fields_are_typed() {
    let mut s = open();
    let set = |s: &mut Session, component, field: &str, value: Value| {
        s.apply(Op::SetField {
            component,
            field: field.into(),
            value,
        })
    };
    assert_eq!(field(&s, 52, "pull"), json!(0.3));
    assert_eq!(
        field(&s, 52, "rootTransform"),
        json!({"object": "Armature/Hips"})
    );
    // Not in the YAML: the script's own default.
    assert_eq!(field(&s, 52, "spring"), json!(0.2));
    set(&mut s, 52, "pull", json!(0.7)).unwrap();
    set(&mut s, 52, "limitRotation.y", json!(45)).unwrap();
    set(&mut s, 52, "rootTransform", json!("Hat")).unwrap();
    set(&mut s, 52, "isAnimated", json!(true)).unwrap();
    assert_eq!(
        field(&s, 52, "limitRotation"),
        json!({"x": 1.0, "y": 45.0, "z": 3.0})
    );
    assert_eq!(field(&s, 52, "rootTransform"), json!({"object": "Hat"}));
    let before = bytes(&s);
    for (f, v) in [
        ("pull", json!("lots")),
        ("nonsense", json!(1)),
        ("rootTransform", json!("Nope")),
        ("colliders", json!(["Hat"])),
        ("m_Script", json!(null)),
    ] {
        assert!(set(&mut s, 52, f, v).is_err(), "{f}");
    }
    assert_eq!(bytes(&s), before);
}

/// Every value a reference field is offered must be one it takes.
#[test]
fn reference_options_can_be_set() {
    let mut s = open();
    let hair = s.find_object("Hair").unwrap();
    let bone = s.components().iter().find(|c| c.node == hair).unwrap().id;
    let options = s.reference_options("Transform");
    assert_eq!(options.len(), s.avatar().nodes.len());
    for (label, value) in options {
        s.apply(Op::SetField {
            component: bone,
            field: "rootTransform".into(),
            value: value.clone(),
        })
        .unwrap_or_else(|e| panic!("{label}: {e}"));
        assert_eq!(field(&s, bone, "rootTransform")["object"], value["object"]);
    }
    let materials = s.reference_options("Material");
    assert!(!materials.is_empty());
    assert!(materials.iter().all(|(l, _)| l.ends_with(".mat")));
}

#[test]
fn components_are_added_linked_and_removed() {
    let mut s = open();
    let start = bytes(&s);
    s.apply(Op::AddComponent {
        object: "Armature/Hips".into(),
        kind: "VRCPhysBoneCollider".into(),
        fields: json!({"radius": 0.1, "height": 1})
            .as_object()
            .unwrap()
            .clone(),
        id: None,
    })
    .unwrap();
    let collider = s
        .components()
        .iter()
        .find(|c| c.kind == "VRCPhysBoneCollider")
        .unwrap()
        .id;
    s.apply(Op::SetField {
        component: 52,
        field: "colliders".into(),
        value: json!(["Armature/Hips"]),
    })
    .unwrap();
    assert_eq!(
        field(&s, 52, "colliders"),
        json!([{"object": "Armature/Hips", "component": collider}])
    );
    let text = String::from_utf8(bytes(&s)).unwrap();
    assert!(text.contains(&format!("- component: {{fileID: {collider}}}")));
    assert!(text.contains(
        "m_Script: {fileID: -1631200402, guid: 2a2c05204084d904aa4945ccff20d8e5, type: 3}"
    ));
    s.apply(Op::RemoveComponent {
        component: collider,
    })
    .unwrap();
    assert_eq!(field(&s, 52, "colliders"), json!([null]));
    assert!(
        !String::from_utf8(bytes(&s))
            .unwrap()
            .contains(&collider.to_string())
    );
    while s.undo() {}
    assert_eq!(bytes(&s), start);
    assert_eq!(s.components().len(), 2);
}

#[test]
fn objects_are_deleted_with_their_references() {
    let mut s = open();
    let notes = s
        .apply(Op::RemoveObject {
            object: "Armature".into(),
        })
        .unwrap();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(s.avatar().nodes.len(), 3);
    assert_eq!(field(&s, 52, "rootTransform"), Value::Null);
    let root = s.apply(Op::RemoveObject { object: "".into() });
    assert!(root.is_err());
    s.undo();
    assert_eq!(s.avatar().nodes.len(), 5);
    assert_eq!(
        field(&s, 52, "rootTransform"),
        json!({"object": "Armature/Hips"})
    );
}

#[test]
fn material_properties_follow_the_shader() {
    let mut s = open();
    let guid = "2".repeat(32);
    let set = |s: &mut Session, property: &str, value| {
        s.apply(Op::SetMaterialProperty {
            material: "Assets/Red.mat".into(),
            property: property.into(),
            value,
        })
    };
    set(
        &mut s,
        "_Color",
        PropertyValue::Vector([0.0, 0.5, 1.0, 1.0]),
    )
    .unwrap();
    set(&mut s, "_Gloss", PropertyValue::Number(0.1)).unwrap();
    set(&mut s, "_Glow", PropertyValue::Number(1.0)).unwrap();
    assert!(set(&mut s, "_Color", PropertyValue::Number(1.0)).is_err());
    assert!(set(&mut s, "_Nope", PropertyValue::Number(1.0)).is_err());
    let m = import::avatar::load_material(&mut Project::clone(s.project()), &guid).unwrap();
    assert_eq!(m.material.color("_Color"), Some([0.0, 0.5, 1.0, 1.0]));
    assert_eq!(m.material.float("_Gloss"), Some(0.1));
    assert_eq!(m.material.float("_Glow"), Some(1.0));
    assert_eq!(m.material.valid_keywords, ["_GLOW"]);
    set(&mut s, "_Glow", PropertyValue::Number(0.0)).unwrap();
    let m = import::avatar::load_material(&mut Project::clone(s.project()), &guid).unwrap();
    assert!(m.material.valid_keywords.is_empty());
}

fn param(name: &str, value_type: i32) -> ExpressionParameter {
    ExpressionParameter {
        name: name.into(),
        value_type,
        default: 0.0,
        synced: true,
        saved: true,
    }
}

#[test]
fn parameters_and_menus_get_assets() {
    let mut s = open();
    s.apply(Op::SetParameters {
        parameters: vec![param("Hue", 1), param("Hat", 2)],
    })
    .unwrap();
    let guid = s
        .descriptor()
        .unwrap()
        .expression_parameters
        .clone()
        .unwrap();
    assert_eq!(
        expression_parameters(s.project(), &guid).unwrap(),
        s.parameters()
    );
    let twice = vec![param("A", 2), param("A", 2)];
    assert!(s.apply(Op::SetParameters { parameters: twice }).is_err());
    let many = (0..33).map(|i| param(&format!("P{i}"), 1)).collect();
    assert!(s.apply(Op::SetParameters { parameters: many }).is_err());
    assert_eq!(s.parameters().len(), 2);

    // A sub-menu made in the editor, and one nothing opens.
    let mut t = s.menu().clone();
    for name in ["Colors", "Unused"] {
        t.menus.push(Menu {
            guid: None,
            name: name.into(),
            controls: Vec::new(),
        });
    }
    let mut sub = MenuControl::new(ControlType::SubMenu, "Colors");
    sub.sub_menu = Some(1);
    t.menus[0].controls.push(sub);
    let mut hue = MenuControl::new(ControlType::RadialPuppet, "Hue: fine");
    hue.sub_parameters[0] = "Hue".into();
    t.menus[1].controls.push(hue);
    s.apply(Op::SetMenus { menus: t }).unwrap();
    assert_eq!(s.menu().menus.len(), 2);
    let root = descriptor(s.project(), PREFAB_GUID)
        .unwrap()
        .unwrap()
        .expressions_menu
        .unwrap();
    let back = expressions_menu(s.project(), &root).unwrap();
    assert_eq!(back.menus, s.menu().menus);

    // Moving a control keeps what the editor doesn't know about.
    let sub_guid = s.menu().menus[1].guid.clone().unwrap();
    let mut t = s.menu().clone();
    t.menus[1]
        .controls
        .insert(0, MenuControl::new(ControlType::Button, "New"));
    s.apply(Op::SetMenus { menus: t }).unwrap();
    let back = expressions_menu(s.project(), &sub_guid).unwrap();
    assert_eq!(back.menus[0].controls.len(), 2);
    assert_eq!(back.menus[0].controls[1].sub_parameters, ["Hue"]);
}

#[test]
fn a_toggle_compiles_and_replays() {
    let dir = std::env::temp_dir().join(format!("unbound-toggle-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let package = dir.join("Bot.unitypackage");
    let mut s = open_at(&package);
    s.apply(Op::AddToggle(Toggle {
        name: "Hat".into(),
        objects: vec!["Hat".into()],
        hide: vec!["Hair".into()],
        saved: true,
        synced: true,
        ..Toggle::default()
    }))
    .unwrap();
    let av = reread(&s);
    assert!(!av.nodes[s.find_object("Hat").unwrap()].active);
    assert!(av.nodes[s.find_object("Hair").unwrap()].active);
    let d = s.descriptor().unwrap();
    let fx = d
        .layers
        .iter()
        .find(|l| l.ty == 5)
        .unwrap()
        .controller
        .clone()
        .unwrap();
    // The other layers stay on VRChat's defaults.
    assert!(d.layers.iter().find(|l| l.ty == 0).unwrap().is_default);
    let c = Controller::load(s.project(), &fx).unwrap();
    assert_eq!(c.layers[0].name, "Hat");
    assert_eq!(c.states.len(), 2);
    // Unity's own compile steps accept what was written.
    let mut p = Project::clone(s.project());
    import::controller_build::build(&mut p, &fx).unwrap();
    let clips = c.clips();
    assert_eq!(clips.len(), 2);
    for g in &clips {
        import::clip_build::build(&mut p, g).unwrap();
        let clip = import::clip::Clip::load(&mut p, g).unwrap();
        assert_eq!(clip.floats.len(), 2, "both objects are animated");
    }
    assert_eq!(s.menu().menus[0].controls[0].parameter, "Hat");

    // A second one of the same name gets its own everything.
    s.apply(Op::AddToggle(Toggle {
        name: "Hat".into(),
        objects: vec!["Armature".into()],
        default_on: true,
        ..Toggle::default()
    }))
    .unwrap();
    assert_eq!(s.parameters()[1].name, "Hat 2");

    // The recipe file rebuilds the same bytes.
    assert!(s.dirty());
    s.save_recipe().unwrap();
    assert!(!s.dirty());
    let mut again = open_at(&package);
    assert_eq!(again.load_recipe().unwrap(), Vec::<String>::new());
    assert!(!again.dirty());
    assert!(again.project().assets == s.project().assets);

    // Someone else's save is picked up under the edits here, and undone like them.
    again
        .apply(Op::SetActive {
            object: "Hair".into(),
            active: false,
        })
        .unwrap();
    again.save_recipe().unwrap();
    s.apply(Op::SetActive {
        object: "Armature".into(),
        active: false,
    })
    .unwrap();
    assert_eq!(s.save_recipe().unwrap().1, Vec::<String>::new());
    assert_eq!(s.ops().len(), again.ops().len() + 1);
    assert_eq!(again.sync_recipe().unwrap(), Some(Vec::new()));
    assert!(again.project().assets == s.project().assets);
    assert!(!s.dirty() && !again.dirty());
    while s.undo() {}
    assert_eq!(s.project().assets.len(), 3);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Two sessions on one package, as the editor and an MCP client are.
#[test]
fn unsaved_edits_survive_someone_elses_save() {
    let dir = std::env::temp_dir().join(format!("unbound-merge-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let package = dir.join("Bot.unitypackage");
    let show = |object: &str, active| Op::SetActive {
        object: object.into(),
        active,
    };
    let collider = || Op::AddComponent {
        object: "Hat".into(),
        kind: "VRCPhysBoneCollider".into(),
        fields: Default::default(),
        id: None,
    };
    let radius = |s: &Session, id: i64| {
        let c = s.component(id).unwrap();
        c.body
            .get("radius")
            .map(|r| r.as_str().unwrap().to_string())
    };
    let new_collider = |s: &Session| {
        let c = s.components().iter();
        c.filter(|c| c.kind == "VRCPhysBoneCollider")
            .map(|c| c.id)
            .collect::<Vec<_>>()
    };

    // Saved and reopened, so the first edit is older than any undo step.
    let mut a = open_at(&package);
    a.apply(show("Hair", false)).unwrap();
    a.save_recipe().unwrap();
    let (mut a, mut b) = (open_at(&package), open_at(&package));
    a.load_recipe().unwrap();
    b.load_recipe().unwrap();
    assert_eq!(b.sync_recipe().unwrap(), None);

    // Both add the same kind of component to the same object, and both hide the hat.
    a.apply(collider()).unwrap();
    let id = new_collider(&a)[0];
    let set = |id, v: f32| Op::SetField {
        component: id,
        field: "radius".into(),
        value: json!(v),
    };
    a.apply(set(id, 0.25)).unwrap();
    a.apply(show("Hat", false)).unwrap();
    b.apply(collider()).unwrap();
    assert_eq!(new_collider(&b), [id]);
    b.apply(set(id, 0.75)).unwrap();
    b.apply(show("Hat", true)).unwrap();
    a.save_recipe().unwrap();
    let notes = b.sync_recipe().unwrap().unwrap();
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(b.dirty());
    let ids = new_collider(&b);
    assert_eq!(ids.len(), 2);
    let radii: Vec<_> = ids.iter().map(|&i| radius(&b, i)).collect();
    assert_eq!(radii, [Some("0.25".into()), Some("0.75".into())]);

    // A menu rewritten here keeps the toggle made there.
    b.save_recipe().unwrap();
    a.sync_recipe().unwrap();
    a.apply(Op::AddToggle(Toggle {
        name: "Hat".into(),
        objects: vec!["Hat".into()],
        ..Toggle::default()
    }))
    .unwrap();
    a.save_recipe().unwrap();
    let mut menus = b.menu().clone();
    menus.menus[0]
        .controls
        .push(MenuControl::new(ControlType::Button, "Wave"));
    b.apply(Op::SetMenus { menus }).unwrap();
    b.save_recipe().unwrap();
    let names: Vec<&str> = b.menu().menus[0]
        .controls
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(names, ["Wave", "Hat"]);
    a.sync_recipe().unwrap();
    assert!(a.project().assets == b.project().assets);

    // Taking back an edit from before the package was opened reaches the others too.
    let first = a.ops()[0].clone();
    assert_eq!(*first, show("Hair", false));
    let file = std::fs::read_to_string(a.recipe_path()).unwrap();
    let mut v: Value = serde_json::from_str(&file).unwrap();
    v["prefabs"][PREFAB].as_array_mut().unwrap().remove(0);
    std::fs::write(a.recipe_path(), v.to_string()).unwrap();
    a.sync_recipe().unwrap();
    let hair = a.find_object("Hair").unwrap();
    assert!(a.avatar().nodes[hair].active);
    assert!(!a.dirty());

    // The avatar ID an upload got is kept at once, without the unsaved edits.
    a.apply(show("Hair", false)).unwrap();
    assert_eq!(a.blueprint(), None);
    a.set_blueprint("avtr_1").unwrap();
    assert!(a.dirty());
    assert_eq!(b.blueprint(), None);
    b.sync_recipe().unwrap();
    assert_eq!(b.blueprint(), Some("avtr_1"));
    let hair = b.find_object("Hair").unwrap();
    assert!(b.avatar().nodes[hair].active);

    // A file from before added components had IDs opens unchanged.
    let file = std::fs::read_to_string(a.recipe_path()).unwrap();
    let mut v: Value = serde_json::from_str(&file).unwrap();
    for op in v["prefabs"][PREFAB].as_array_mut().unwrap() {
        op.as_object_mut().unwrap().remove("id");
    }
    std::fs::write(a.recipe_path(), v.to_string()).unwrap();
    let mut old = open_at(&package);
    assert_eq!(old.load_recipe().unwrap(), Vec::<String>::new());
    assert!(!old.dirty());

    // Deleting the file leaves what is open as it is, unsaved.
    std::fs::remove_file(b.recipe_path()).unwrap();
    assert_eq!(b.sync_recipe().unwrap(), None);
    assert!(b.dirty());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `Assets/Set.asset` holds two materials; the hat has the second one, then the first.
fn open_with_materials_in_one_file() -> Session {
    let set = MATERIAL.replace("&2100000", "&100").replace("Red", "First")
        + &MATERIAL[MATERIAL.find("---").unwrap()..]
            .replace("&2100000", "&200")
            .replace("Red", "Second");
    let set_guid = "4".repeat(32);
    let renderer = format!(
        "--- !u!23 &42\nMeshRenderer:\n  m_GameObject: {{fileID: 40}}\n  m_Enabled: 1\n  m_Materials:\n  - {{fileID: 200, guid: {set_guid}, type: 2}}\n  - {{fileID: 100, guid: {set_guid}, type: 2}}\n"
    );
    let assets = BTreeMap::from([
        (
            PREFAB_GUID.to_string(),
            asset(PREFAB, &(prefab() + &renderer)),
        ),
        (set_guid, asset("Assets/Set.asset", &set)),
        ("3".repeat(32), asset("Assets/Test.shader", SHADER)),
    ]);
    let package = Path::new("nowhere/Bot.unitypackage");
    Session::new(Project::from_assets(assets), package, PREFAB, None).unwrap()
}

fn hat_materials(s: &Session) -> Vec<(String, Option<f32>)> {
    let av = s.avatar();
    let of_slot = |key: &Option<String>| {
        let m = &av.materials[key.as_ref().unwrap()].material;
        (m.name.clone(), m.float("_Gloss"))
    };
    av.renderers[0].materials.iter().map(of_slot).collect()
}

#[test]
fn materials_that_share_a_file_stay_apart() {
    let mut s = open_with_materials_in_one_file();
    let named = |name: &str, gloss| (name.to_string(), Some(gloss));
    assert_eq!(
        hat_materials(&s),
        [named("Second", 0.5), named("First", 0.5)]
    );

    s.apply(Op::SetMaterialProperty {
        material: "Assets/Set.asset:200".into(),
        property: "_Gloss".into(),
        value: PropertyValue::Number(0.25),
    })
    .unwrap();
    assert_eq!(
        hat_materials(&s),
        [named("Second", 0.25), named("First", 0.5)]
    );

    s.apply(Op::SetMaterialSlot {
        object: "Hat".into(),
        slot: 1,
        material: "Assets/Set.asset:200".into(),
    })
    .unwrap();
    assert_eq!(
        hat_materials(&s),
        [named("Second", 0.25), named("Second", 0.25)]
    );
    assert_eq!(reread(&s).renderers, s.avatar().renderers);
}

/// As Modular Avatar leaves it: the parameters and two menus in one file.
#[test]
fn menus_that_share_a_file_stay_apart() {
    let menu = |id: i64, name: &str, sub: &str| {
        format!(
            "--- !u!114 &{id}\nMonoBehaviour:\n  m_Name: {name}\n  controls:\n  - name: {name} control\n    type: {}\n    parameter: {{name: }}\n    value: 1\n    subMenu: {sub}\n",
            if sub.contains("fileID: 0") { 101 } else { 103 }
        )
    };
    let file = "5".repeat(32);
    let assets = BTreeMap::from([
        (
            PREFAB_GUID.to_string(),
            asset(
                PREFAB,
                &prefab().replace(
                    "expressionsMenu: {fileID: 0}",
                    &format!("expressionsMenu: {{fileID: 7, guid: {file}, type: 2}}"),
                ),
            ),
        ),
        (
            file.clone(),
            asset(
                "Assets/All.asset",
                &[
                    "%YAML 1.1\n",
                    &menu(8, "Hats", "{fileID: 0}"),
                    &menu(7, "Root", "{fileID: 8}"),
                ]
                .concat(),
            ),
        ),
    ]);
    let package = Path::new("nowhere/Bot.unitypackage");
    let mut s = Session::new(Project::from_assets(assets), package, PREFAB, None).unwrap();
    let names = |t: &import::menu::MenuTree| -> Vec<String> {
        t.menus.iter().map(|m| m.name.clone()).collect()
    };
    assert_eq!(names(s.menu()), ["Root", "Hats"]);
    assert_eq!(s.menu().menus[0].controls[0].sub_menu, Some(1));

    let mut t = s.menu().clone();
    let mut back = MenuControl::new(ControlType::SubMenu, "Back");
    back.sub_menu = Some(0);
    t.menus[1].controls.push(back);
    s.apply(Op::SetMenus { menus: t }).unwrap();
    let read = expressions_menu(s.project(), &format!("{file}:7")).unwrap();
    assert_eq!(names(&read), ["Root", "Hats"]);
    assert_eq!(read.menus[0].controls.len(), 1);
    assert_eq!(read.menus[1].controls[1].sub_menu, Some(0));
}
