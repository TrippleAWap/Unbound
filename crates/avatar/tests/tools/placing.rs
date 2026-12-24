//! Components that move, scale and replace things, and those of colliders and contacts.

use avatar::bundle::PackOptions;
use builder::pack::pack;
use import::humanoid::Humanoid;
use import::model::settings::{HumanBone, HumanDescription};
use import::model::{Model, Node as ModelNode, avatar as model_avatar};
use import::pack_source::PackageSource;
use import::yaml::Node;
use import::yaml_edit::YamlFile;

use unity_assets::{LoadOptions, LoadedBundle, PPtr};

use super::*;

const HUMAN: &str = "88888888888888888888888888888888";

/// Name, bone above and position of a small body's bones, whose names are the human ones.
const BONES: [(&str, &str, [f32; 3]); 15] = [
    ("Hips", "", [0.0, 1.0, 0.0]),
    ("Spine", "Hips", [0.0, 0.2, 0.0]),
    ("Head", "Spine", [0.0, 0.4, 0.0]),
    ("LeftUpperArm", "Spine", [-0.2, 0.25, 0.0]),
    ("LeftLowerArm", "LeftUpperArm", [-0.3, 0.0, 0.0]),
    ("LeftHand", "LeftLowerArm", [-0.3, 0.0, 0.0]),
    ("RightUpperArm", "Spine", [0.2, 0.25, 0.0]),
    ("RightLowerArm", "RightUpperArm", [0.3, 0.0, 0.0]),
    ("RightHand", "RightLowerArm", [0.3, 0.0, 0.0]),
    ("LeftUpperLeg", "Hips", [-0.1, -0.05, 0.0]),
    ("LeftLowerLeg", "LeftUpperLeg", [0.0, -0.45, 0.0]),
    ("LeftFoot", "LeftLowerLeg", [0.0, -0.45, 0.0]),
    ("RightUpperLeg", "Hips", [0.1, -0.05, 0.0]),
    ("RightLowerLeg", "RightUpperLeg", [0.0, -0.45, 0.0]),
    ("RightFoot", "RightLowerLeg", [0.0, -0.45, 0.0]),
];

/// The Avatar asset for the objects a prefab has now.
fn humanoid(p: &Prefab) -> Vec<u8> {
    let mut model = Model::default();
    for (i, o) in p.objects.iter().enumerate() {
        let mut node = ModelNode::new(&o.name, o.parent.map(|n| n - 1));
        node.local.position = o.position;
        if let Some(parent) = node.parent {
            model.nodes[parent].children.push(i);
        }
        model.nodes.push(node);
    }
    let bones = BONES.iter().map(|(name, _, _)| HumanBone {
        human: name.to_string(),
        bone: name.to_string(),
        limit: None,
    });
    let description = HumanDescription {
        bones: bones.collect(),
        ..HumanDescription::default()
    };
    let avatar = model_avatar::build(&model, Some(&description)).unwrap();
    let mut file = YamlFile::new();
    file.push(90, 9_000_000, "Avatar", &avatar).unwrap();
    file.to_bytes()
}

/// A humanoid with a mesh on its arm.
struct Person {
    prefab: Prefab,
    human: Vec<u8>,
}

impl Person {
    fn new() -> Person {
        let mut p = Prefab::avatar();
        let armature = p.add("Armature", Some(1), [0.0; 3]);
        let mut at = BTreeMap::from([("", armature)]);
        for (name, above, position) in BONES {
            at.insert(name, p.add(name, Some(at[above]), position));
        }
        let human = humanoid(&p);
        let animator = format!("  m_Avatar: {{fileID: 9000000, guid: {HUMAN}, type: 2}}\n");
        let root = &mut p.objects[0].components;
        root.push((95, "Animator", animator));
        let body = p.add("Body", Some(1), [0.0; 3]);
        p.mesh(body, &[at["LeftUpperArm"], at["LeftLowerArm"]]);
        Person { prefab: p, human }
    }

    fn bone(&self, name: &str) -> usize {
        let all = &self.prefab.objects;
        all.iter().position(|o| o.name == name).unwrap() + 1
    }

    fn build(&self) -> Built {
        let mut all = assets(PREFAB, &self.prefab);
        all.insert(
            HUMAN.into(),
            asset("Assets/Human.asset", self.human.clone()),
        );
        build(all)
    }
}

fn human(b: &Built) -> Humanoid {
    let guid = b.session.avatar().animator_avatar.clone().unwrap();
    assert_ne!(guid, HUMAN);
    let mut project = Project::clone(b.session.project());
    Humanoid::load(&mut project, &guid).unwrap()
}

/// The start of a component of the SDK's.
fn sdk_script(class: &str, assembly: &str) -> String {
    let project = Project::from_assets(BTreeMap::new());
    let script = import::sdk::script_ref(project.trees(), class, assembly).unwrap();
    let id = script.get("fileID").and_then(Node::as_i64).unwrap();
    format!("  m_Script: {{fileID: {id}, guid: {assembly}, type: 3}}\n")
}

/// The fields of the avatar's components of a class.
pub(super) fn parts(b: &Built, class: &str) -> Vec<Node> {
    let all = b.session.components().iter();
    all.filter(|c| c.kind == class)
        .map(|c| c.body.clone())
        .collect()
}

pub(super) fn number(n: &Node, path: &str) -> f32 {
    let found = path.split('.').try_fold(n, |n, field| n.get(field));
    let found = found.and_then(Node::as_str);
    found
        .unwrap_or_else(|| panic!("no {path}"))
        .parse()
        .unwrap()
}

#[test]
fn a_scaled_bone_leaves_those_below_alone() {
    let mut person = Person::new();
    let [upper, lower] = ["LeftUpperArm", "LeftLowerArm"].map(|n| person.bone(n));
    let scale = "  m_Scale: {x: 2, y: 1, z: 1}\n";
    let guid = "09a660aa9d4e47d992adcac5a05dd808";
    person.prefab.tool(upper, guid, scale);
    // Where Modular Avatar's editor puts the bone below when one is stretched.
    person.prefab.objects[lower - 1].position[0] = -0.6;
    let b = person.build();
    assert!(b.notes.is_empty(), "{:?}", b.notes);

    let av = b.session.avatar();
    let body = av.renderers.iter().find(|r| r.skinned).unwrap();
    let bones: Vec<&str> = body
        .bones
        .iter()
        .map(|b| av.nodes[b.unwrap()].name.as_str())
        .collect();
    assert_eq!(bones, ["ScaleProxy", "LeftLowerArm"]);
    assert_eq!(av.nodes[b.node("ScaleProxy")].scale, [2.0, 1.0, 1.0]);
    assert_eq!(av.nodes[b.node("LeftUpperArm")].scale, [1.0; 3]);

    let arm = import::humanoid::bone_index("LeftLowerArm").unwrap();
    let arm = human(&b).bones[arm].clone().unwrap();
    assert_eq!(arm.local_position, Some([-0.6, 0.0, 0.0]));
    assert!((arm.t_pose[0] + 0.8).abs() < 1e-5);
}

#[test]
fn a_floor_adjuster_lowers_the_body() {
    let mut person = Person::new();
    let guid = "ba18e6eae93342fd8774b3f3f132928a";
    let soles = person.prefab.add("Soles", Some(1), [0.3, -0.1, 0.2]);
    person.prefab.tool(soles, guid, "");
    let other = person.prefab.add("Barefoot", Some(1), [0.0, 0.5, 0.0]);
    person.prefab.tool(other, guid, "");
    person.prefab.objects[other - 1].active = false;
    let descriptor = &mut person.prefab.objects[0].components[0].2;
    descriptor.push_str("  ViewPosition: {x: 0, y: 1.6, z: 0.1}\n");
    let b = person.build();
    assert!(b.notes.is_empty(), "{:?}", b.notes);
    assert_eq!(world(&b.session, "Hips"), [0.0, 1.1, 0.0]);
    let hips = human(&b).bones[0].clone().unwrap();
    assert!((hips.t_pose[1] - 1.1).abs() < 1e-5);
    let descriptor = &parts(&b, "VRCAvatarDescriptor")[0];
    assert!((number(descriptor, "ViewPosition.y") - 1.7).abs() < 1e-5);
}

#[test]
fn objects_stay_in_the_world() {
    let mut p = Prefab::avatar();
    let hand = p.add("Hand", Some(1), [1.0, 1.0, 0.0]);
    let bag = p.add("Bag", Some(hand), [0.0, 0.5, 0.0]);
    let item = p.add("Item", Some(bag), [0.0, 0.0, 0.25]);
    p.tool(item, "0e2d9f1d69e34b92a96e6cc162770fad", "");
    p.keep(item);
    let sign = p.add("Sign", Some(1), [0.0; 3]);
    p.tool(sign, "e113c01563a14226b5e863befe6fe769", "");
    p.keep(sign);
    let switch = p.add("Switch", Some(1), [0.0; 3]);
    let toggle = format!(
        "  m_objects:\n  - Object: {}\n    Active: 0\n",
        to("Hand/Bag", bag)
    );
    p.tool(switch, "a162bb8ec7e24a5abcf457887f1df3fa", &toggle);
    let item_guid = "3b29d45007c5493d926d2cd45a489529";
    let control = "  Control:\n    type: 102\n    parameter: {name: Drop}\n    value: 1\n";
    p.tool(switch, item_guid, control);
    let mut b = build(assets(PREFAB, &p));
    assert!(b.notes.is_empty(), "{:?}", b.notes);

    let av = b.session.avatar();
    let item = b.node("Item");
    let above: Vec<&str> = std::iter::successors(av.nodes[item].parent, |&n| av.nodes[n].parent)
        .map(|n| without_id(&av.nodes[n].name))
        .collect();
    // The real one leaves out parents that nothing switches.
    let kept: &[&str] = if is_real(Package::ModularAvatar) {
        &["Bag"]
    } else {
        &["Bag", "Hand"]
    };
    assert_eq!(above, [kept, &["(MA WorldFixedRoot)", "Bot"]].concat());
    assert_eq!(world(&b.session, "Item"), [1.0, 1.5, 0.25]);
    let bag = av.nodes[item].parent.unwrap();
    for (dropped, shown) in [(0.0, true), (1.0, false)] {
        let s = b.play(&[("Drop", dropped)]);
        assert_eq!(s.pose.active[bag], shown);
    }

    let mut project = Project::clone(b.session.project());
    let trees = project.trees().clone();
    let mut source = PackageSource::new(&mut project);
    let (guid, root) = source.prefab_root(PREFAB).unwrap();
    let options = PackOptions::default();
    let packed = pack(&trees, &mut source, (&guid, root), &options).unwrap();
    assert!(packed.warnings.is_empty(), "{:?}", packed.warnings);
    let bundle = LoadedBundle::from_bytes(packed.bytes, &LoadOptions::default()).unwrap();
    let mut constrained = 0;
    for r in bundle.objects_of_class(114) {
        let script = bundle.read_value(r).unwrap();
        let Some(source) = script.path("Sources.source0.SourceTransform") else {
            continue;
        };
        let transform = bundle.resolve(r.file, PPtr::from_value(source).unwrap());
        assert_eq!(bundle.class_id(transform.unwrap()), Some(4));
        constrained += 1;
    }
    assert_eq!(constrained, 2);

    if is_real(Package::ModularAvatar) {
        return;
    }
    let fixed = b
        .session
        .project()
        .guid_of("Assets/Unbound/Bot/Build/Fixed.prefab");
    for class in ["VRCParentConstraint", "VRCScaleConstraint"] {
        let [constraint] = &parts(&b, class)[..] else {
            panic!("one {class}");
        };
        let sources = constraint.get("Sources").unwrap();
        assert_eq!(number(sources, "totalLength"), 1.0);
        let source = sources.get("source0").unwrap().get("SourceTransform");
        assert_eq!(source.unwrap().get("guid").and_then(Node::as_str), fixed);
    }
}

#[test]
fn an_object_takes_anothers_place() {
    let mut p = Prefab::avatar();
    let head = p.add("Head", Some(1), [0.0, 1.0, 0.0]);
    let tail = p.add("Tail", Some(1), [0.0, 0.5, 0.0]);
    p.add("Ribbon", Some(tail), [0.0, 0.0, 0.1]);
    let last = p.add("Last", Some(1), [0.0; 3]);
    let outfit = p.add("Outfit", Some(1), [0.0; 3]);
    for n in [last, outfit] {
        p.keep(n);
    }
    let fluffy = p.add("Fluffy", Some(outfit), [0.0, 0.6, 0.0]);
    let collider = sdk_script("VRCPhysBoneCollider", import::sdk::PHYSBONE);
    let old_collider = p.script(tail, &collider);
    let new_collider = p.script(fluffy, &collider);
    let fields = format!(
        "  m_Script: {PHYSBONE}\n  rootTransform: {{fileID: {tail}1}}\n  colliders:\n  - {{fileID: {old_collider}}}\n"
    );
    p.script(head, &fields);
    let target = format!("  targetObject: {}\n", to("Tail", tail));
    p.tool(fluffy, "7e949680c0864ee7b441d9b2c93b890b", &target);
    let b = build(assets(PREFAB, &p));
    assert!(b.notes.is_empty(), "{:?}", b.notes);

    let av = b.session.avatar();
    assert!(b.session.find_object("Tail").is_err());
    let names = |n: usize| -> Vec<&str> {
        let below = av.nodes.iter().filter(|c| c.parent == Some(n));
        below.map(|c| c.name.as_str()).collect()
    };
    assert_eq!(names(0), ["Head", "Fluffy", "Last", "Outfit"]);
    assert_eq!(names(b.node("Fluffy")), ["Ribbon"]);
    assert_eq!(world(&b.session, "Fluffy"), [0.0, 0.6, 0.0]);
    assert_eq!(world(&b.session, "Ribbon"), [0.0, 0.5, 0.1]);
    let bone = &parts(&b, "VRCPhysBone")[0];
    assert_eq!(
        number(bone, "rootTransform.fileID"),
        (fluffy * 10 + 1) as f32
    );
    let used = bone.get("colliders").unwrap().items();
    assert_eq!(number(&used[0], "fileID"), new_collider as f32);
}

#[test]
fn colliders_become_global() {
    const GLOBAL: &str = "49bb23f95a7baca4186efa68bc5891b6";
    let mut p = Prefab::avatar();
    let descriptor = &mut p.objects[0].components[0].2;
    descriptor.push_str(
        "  collider_handR:\n    isMirrored: 1\n    state: 0\n    transform: {fileID: 0}\n    radius: 0.3\n    height: 1\n",
    );
    let shape = |root: usize| {
        format!(
            "  m_rootTransform: {}\n  m_radius: 0.1\n  m_height: 0.4\n  m_position: {{x: 0, y: 1, z: 0}}\n  m_rotation: {{x: 0, y: 0, z: 0, w: 1}}\n",
            to("Tail", root)
        )
    };
    let tail = p.add("Tail", Some(1), [0.0, 0.5, 0.0]);
    let manual = "  m_manualRemap: 1\n  m_colliderToHijack: 2\n".to_string() + &shape(tail);
    p.tool(tail, GLOBAL, &manual);
    for _ in 0..4 {
        p.tool(tail, GLOBAL, &shape(tail));
    }
    let fury = "  radius: 0.2\n  height: 0\n  rootTransform: {fileID: 0}\n";
    p.tool(tail, "8028d33728ef49f5b9d44b564480aeff", fury);
    let b = build(assets(PREFAB, &p));
    assert!(b.notes.is_empty(), "{:?}", b.notes);

    let colliders = parts(&b, "VRCPhysBoneCollider");
    assert_eq!(colliders.len(), 4);
    // Packages that run themselves come after what we apply, and the real ones have other fingers
    // in mind for those that are too many.
    let of_fury = |c: &&Node| number(c, "radius") == 0.2;
    let first_come = usize::from(is_real(Package::ModularAvatar) && !is_real(Package::VrcFury));
    assert_eq!(colliders.iter().filter(of_fury).count(), first_come);
    for c in colliders.iter().filter(|c| !of_fury(c)) {
        let fields = ["globalCollision", "shapeType", "radius", "height"];
        assert_eq!(fields.map(|f| number(c, f)), [1.0, 1.0, 0.1, 0.4]);
        assert_eq!(number(c, "rootTransform.fileID"), (tail * 10 + 1) as f32);
    }
    let descriptor = &parts(&b, "VRCAvatarDescriptor")[0];
    let left = descriptor.get("collider_handL").unwrap();
    assert_eq!(number(left, "state"), 1.0);
    assert_eq!(number(left, "position.y"), 1.0);
    assert_eq!(number(descriptor, "collider_handR.isMirrored"), 0.0);
    if real_packages_run() {
        return;
    }
    let ring = descriptor.get("collider_fingerRingL").unwrap();
    assert_eq!(number(ring, "radius"), 0.2);
    let tip = &b.session.avatar().nodes[b.node("GlobalColliderTip")];
    assert_eq!(number(ring, "transform.fileID"), tip.transform_id as f32);
}

#[test]
fn contacts_go_by_other_tags() {
    const RENAME: &str = "04802bf95b218724a9f4b97003067857";
    let mut p = Prefab::avatar();
    let outfit = p.add("Outfit", Some(1), [0.0; 3]);
    let config = |name: &str, auto: u8, to: &str| {
        format!("  - name: {name}\n    autoRename: {auto}\n    renameTo: {to}\n")
    };
    let outer = "  configs:\n".to_string() + &config("Middle", 0, "Outer");
    p.tool(outfit, RENAME, &outer);
    let hand = p.add("Hand", Some(outfit), [0.0; 3]);
    let inner = "  configs:\n".to_string() + &config("In", 0, "Middle") + &config("Own", 1, "");
    p.tool(hand, RENAME, &inner);
    let sender = sdk_script("VRCContactSender", import::sdk::CONTACT);
    let tags = "  collisionTags:\n  - In\n  - Middle\n  - Own\n  - Head\n";
    p.script(hand, &(sender + tags));
    let b = build(assets(PREFAB, &p));
    let sender = &parts(&b, "VRCContactSender")[0];
    let tags: Vec<&str> = sender
        .get("collisionTags")
        .unwrap()
        .items()
        .iter()
        .filter_map(Node::as_str)
        .collect();
    let [outer, own, head] = tags[..] else {
        panic!("{tags:?}");
    };
    assert_eq!([outer, head], ["Outer", "Head"]);
    assert!(own.starts_with("Own$"));
}
