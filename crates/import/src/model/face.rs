//! The blend shapes VRChat moves a face with: found by name, or mixed from the vowels a
//! character has.

use std::collections::{BTreeMap, HashMap};

use super::character::{Expression, Face, ShapeUse};
use super::{Frame, Geometry, Model, Shape};
use crate::math::{Vec3, add, scale};

/// VRChat's mouth shapes, in its order.
pub const VISEMES: [&str; 15] = [
    "sil", "PP", "FF", "TH", "DD", "kk", "CH", "SS", "nn", "RR", "aa", "E", "ih", "oh", "ou",
];

/// What a viseme without a shape is set to.
const NO_SHAPE: &str = "-none-";

/// A mouth shape as a mix of vowels.
fn vowels(viseme: &str) -> &'static [(Face, f32)] {
    match viseme {
        "PP" => &[(Face::O, 0.05)],
        "FF" => &[(Face::A, 0.1), (Face::I, 0.3)],
        "TH" => &[(Face::A, 0.3), (Face::O, 0.15)],
        "DD" => &[(Face::A, 0.3), (Face::I, 0.35)],
        "kk" => &[(Face::A, 0.35), (Face::E, 0.3)],
        "CH" => &[(Face::I, 0.6), (Face::U, 0.3)],
        "SS" => &[(Face::I, 0.7)],
        "nn" => &[(Face::A, 0.2), (Face::I, 0.4)],
        "RR" => &[(Face::I, 0.3), (Face::O, 0.3)],
        "aa" => &[(Face::A, 1.0)],
        "E" => &[(Face::E, 1.0)],
        "ih" => &[(Face::I, 1.0)],
        "oh" => &[(Face::O, 1.0)],
        "ou" => &[(Face::U, 1.0)],
        _ => &[],
    }
}

/// The shapes a face is moved with.
#[derive(Debug, Default, PartialEq)]
pub struct Faces {
    /// A mesh and its shape for each of [`VISEMES`].
    pub mouth: Option<(usize, Vec<String>)>,
    /// A mesh and its shapes for blinking, looking up and looking down.
    pub eyelids: Option<(usize, [Option<usize>; 3])>,
}

/// Finds the shapes, adding mixed ones to the model where it lacks them.
pub fn prepare(model: &mut Model) -> Faces {
    let told = model.character.as_ref().map(|c| c.expressions.clone());
    let expressions = match told {
        Some(e) if !e.is_empty() => e,
        _ => guess(model),
    };
    Faces {
        mouth: mouth(model, &expressions),
        eyelids: eyelids(model, &expressions),
    }
}

/// Expressions by the usual names of their shapes.
fn guess(model: &Model) -> Vec<Expression> {
    let mut parts: HashMap<(usize, Face), Vec<ShapeUse>> = HashMap::new();
    for (mesh, g) in model.meshes.iter().enumerate() {
        for (shape, s) in g.shapes.iter().enumerate() {
            let Some((face, one_side)) = named(&s.name) else {
                continue;
            };
            let of_face = parts.entry((mesh, face)).or_default();
            // Shapes for one eye are used only without one for both.
            if of_face.is_empty() || (one_side && of_face.len() == 1) {
                of_face.push(ShapeUse {
                    mesh,
                    shape,
                    weight: 1.0,
                });
            }
        }
    }
    let mut all: Vec<_> = parts.into_iter().collect();
    all.sort_by_key(|((mesh, face), _)| (*mesh, *face as usize));
    all.into_iter()
        .map(|((_, face), parts)| Expression { face, parts })
        .collect()
}

/// The face a shape is named after, and whether it moves one eye only.
fn named(name: &str) -> Option<(Face, bool)> {
    let last = name.rsplit('.').next().unwrap_or(name).to_lowercase();
    let plain: String = last.chars().filter(|c| !"_- ".contains(*c)).collect();
    Some(match plain.as_str() {
        "a" | "aa" | "あ" | "moutha" | "fclmtha" => (Face::A, false),
        "i" | "ih" | "い" | "mouthi" | "fclmthi" => (Face::I, false),
        "u" | "ou" | "う" | "mouthu" | "fclmthu" => (Face::U, false),
        "e" | "ee" | "え" | "mouthe" | "fclmthe" => (Face::E, false),
        "o" | "oh" | "お" | "moutho" | "fclmtho" => (Face::O, false),
        "blink" | "blinkboth" | "まばたき" | "eyeclose" | "eyesclosed" | "fcleyeclose" => {
            (Face::Blink, false)
        }
        "blinkl" | "blinkr" | "blinkleft" | "blinkright" | "eyeblinkleft" | "eyeblinkright" => {
            (Face::Blink, true)
        }
        "lookingup" | "lookup" => (Face::LookUp, false),
        "lookingdown" | "lookdown" => (Face::LookDown, false),
        _ => return None,
    })
}

/// What `face` uses of `mesh`.
fn parts_on(expressions: &[Expression], face: Face, mesh: usize) -> Vec<ShapeUse> {
    let of_face = expressions.iter().filter(|e| e.face == face);
    let parts = of_face.flat_map(|e| &e.parts);
    parts
        .filter(|p| p.mesh == mesh && p.weight != 0.0)
        .copied()
        .collect()
}

/// The mesh most of these faces move.
fn busiest_mesh(expressions: &[Expression], faces: &[Face]) -> Option<usize> {
    let mut uses: BTreeMap<usize, usize> = BTreeMap::new();
    let wanted = expressions.iter().filter(|e| faces.contains(&e.face));
    for part in wanted.flat_map(|e| &e.parts) {
        *uses.entry(part.mesh).or_default() += 1;
    }
    let most = uses.values().max()?;
    uses.iter().find(|(_, n)| *n == most).map(|(m, _)| *m)
}

/// Each viseme's own shape on a mesh, by the names other tools give them.
fn own_visemes(g: &Geometry) -> [Option<&str>; 15] {
    let mut found = [None; 15];
    for s in &g.shapes {
        let name = s.name.to_ascii_lowercase();
        let viseme = ["vrc.v_", "v_", "viseme_"]
            .iter()
            .find_map(|prefix| name.strip_prefix(prefix));
        let viseme = match viseme {
            Some("i") => "ih",
            Some("o") => "oh",
            Some("u") => "ou",
            Some(v) => v,
            None => continue,
        };
        let at = VISEMES.iter().position(|v| v.eq_ignore_ascii_case(viseme));
        if let Some(at) = at {
            found[at].get_or_insert(s.name.as_str());
        }
    }
    found
}

fn mouth(model: &mut Model, expressions: &[Expression]) -> Option<(usize, Vec<String>)> {
    const VOWELS: [Face; 5] = [Face::A, Face::I, Face::U, Face::E, Face::O];
    let counted = model.meshes.iter().map(|g| {
        let own = own_visemes(g);
        own.iter().flatten().count()
    });
    let (mesh, ready) = counted
        .enumerate()
        .max_by_key(|(i, n)| (*n, usize::MAX - i))?;
    let mesh = if ready > 0 {
        mesh
    } else {
        busiest_mesh(expressions, &VOWELS)?
    };
    let own = own_visemes(&model.meshes[mesh]).map(|n| n.map(str::to_owned));
    let speaks = VOWELS
        .iter()
        .any(|f| !parts_on(expressions, *f, mesh).is_empty());
    let shapes = VISEMES.iter().zip(own).map(|(viseme, own)| {
        if let Some(name) = own {
            return name;
        }
        if !speaks {
            return NO_SHAPE.to_owned();
        }
        let mix: Vec<ShapeUse> = vowels(viseme)
            .iter()
            .flat_map(|(face, share)| {
                let parts = parts_on(expressions, *face, mesh);
                parts.into_iter().map(move |p| ShapeUse {
                    weight: p.weight * share,
                    ..p
                })
            })
            .collect();
        let g = &mut model.meshes[mesh];
        let at = mixed(g, &format!("vrc.v_{}", viseme.to_ascii_lowercase()), &mix);
        g.shapes[at].name.clone()
    });
    Some((mesh, shapes.collect()))
}

fn eyelids(model: &mut Model, expressions: &[Expression]) -> Option<(usize, [Option<usize>; 3])> {
    const LIDS: [(Face, &str); 3] = [
        (Face::Blink, "vrc.blink"),
        (Face::LookUp, "vrc.looking_up"),
        (Face::LookDown, "vrc.looking_down"),
    ];
    let mesh = busiest_mesh(expressions, &[Face::Blink])?;
    let shapes = LIDS.map(|(face, name)| {
        let parts = parts_on(expressions, face, mesh);
        (!parts.is_empty()).then(|| mixed(&mut model.meshes[mesh], name, &parts))
    });
    Some((mesh, shapes))
}

/// The shape that moves like `parts` together; a new one unless one of the mesh's does.
fn mixed(g: &mut Geometry, name: &str, parts: &[ShapeUse]) -> usize {
    if let [only] = parts
        && only.weight == 1.0
    {
        return only.shape;
    }
    let mut points: BTreeMap<u32, (Vec3, Vec3)> = BTreeMap::new();
    let mut has_normals = true;
    let used = parts
        .iter()
        .filter_map(|p| Some((g.shapes.get(p.shape)?.frames.last()?, p.weight)));
    for (frame, weight) in used {
        has_normals &= frame.normals.len() == frame.offsets.len();
        for (i, (point, offset)) in frame.offsets.iter().enumerate() {
            let normal = frame.normals.get(i).copied().unwrap_or_default();
            let sum = points.entry(*point).or_default();
            sum.0 = add(sum.0, scale(*offset, weight));
            sum.1 = add(sum.1, scale(normal, weight));
        }
    }
    let normals = points.values().map(|(_, n)| *n);
    let normals = if has_normals {
        normals.collect()
    } else {
        Vec::new()
    };
    g.shapes.push(Shape {
        name: name.to_owned(),
        frames: vec![Frame {
            weight: 100.0,
            offsets: points.iter().map(|(p, (o, _))| (*p, *o)).collect(),
            normals,
        }],
    });
    g.shapes.len() - 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(shapes: &[&str]) -> Model {
        let shape = |(i, name): (usize, &&str)| Shape {
            name: (*name).to_owned(),
            frames: vec![Frame {
                weight: 100.0,
                offsets: vec![(i as u32, [1.0, 0.0, 0.0])],
                normals: Vec::new(),
            }],
        };
        let face = Geometry {
            shapes: shapes.iter().enumerate().map(shape).collect(),
            ..Geometry::default()
        };
        Model {
            meshes: vec![Geometry::default(), face],
            ..Model::default()
        }
    }

    #[test]
    fn visemes_are_mixed_from_vowels() {
        let mut m = model(&[
            "Fcl_MTH_A",
            "Fcl_MTH_I",
            "Fcl_MTH_U",
            "Fcl_MTH_E",
            "Fcl_MTH_O",
        ]);
        let (mesh, shapes) = prepare(&mut m).mouth.unwrap();
        assert_eq!((mesh, &*shapes[10]), (1, "Fcl_MTH_A"));
        assert_eq!(shapes[4], "vrc.v_dd");
        let g = &m.meshes[1];
        let dd = g.shapes.iter().find(|s| s.name == "vrc.v_dd").unwrap();
        let expected = [(0, [0.3, 0.0, 0.0]), (1, [0.35, 0.0, 0.0])];
        assert_eq!(dd.frames[0].offsets, expected);
        let silent = g.shapes.iter().find(|s| s.name == "vrc.v_sil").unwrap();
        assert!(silent.frames[0].offsets.is_empty());
    }

    #[test]
    fn a_faces_own_visemes_are_kept() {
        let mut m = model(&["vrc.v_aa", "vrc.v_oh", "smile"]);
        let faces = prepare(&mut m);
        let (_, shapes) = faces.mouth.unwrap();
        let named = [&*shapes[0], &*shapes[10], &*shapes[13]];
        assert_eq!(named, [NO_SHAPE, "vrc.v_aa", "vrc.v_oh"]);
        assert_eq!(m.meshes[1].shapes.len(), 3);
        assert_eq!(faces.eyelids, None);
    }

    #[test]
    fn both_eyes_blink_together() {
        let mut m = model(&["eyeBlinkLeft", "eyeBlinkRight"]);
        let (mesh, [blink, up, _]) = prepare(&mut m).eyelids.unwrap();
        assert_eq!((mesh, blink, up), (1, Some(2), None));
        assert_eq!(m.meshes[1].shapes[2].frames[0].offsets.len(), 2);
    }

    #[test]
    fn faces_without_shapes_stay_still() {
        assert_eq!(prepare(&mut model(&["smile"])), Faces::default());
    }
}
