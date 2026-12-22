//! PMX 2.0/2.1 files (MikuMikuDance models).
//!
//! Their space is left-handed and Y-up like Unity's, but characters look along -Z and a unit
//! is about 8 cm.

use std::collections::{HashMap, HashSet};

use super::character::{Character, Expression, Face, ShapeUse};
use super::settings::HumanBone;
use super::{
    Corner, Face as Polygon, Frame, Geometry, Material, Model, Node, Shape, Skin, TextureRef, Toon,
    Transform,
};
use crate::math::{Vec3, normalize, scale, sub};

const METERS_PER_UNIT: f32 = 0.08;

pub fn read(data: &[u8]) -> Result<Model, String> {
    let mut r = Reader { data, at: 0 };
    r.model().map_err(|()| {
        format!(
            "PMX: the file is damaged or not a PMX model (at byte {})",
            r.at
        )
    })
}

/// Turns a point around so that the character looks along +Z.
fn turned([x, y, z]: Vec3) -> Vec3 {
    [-x, y, -z]
}

fn place(v: Vec3) -> Vec3 {
    scale(turned(v), METERS_PER_UNIT)
}

type Result2<T> = Result<T, ()>;

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

/// Sizes the file's header sets.
struct Sizes {
    utf8: bool,
    extra_uvs: usize,
    vertex: u8,
    texture: u8,
    material: u8,
    bone: u8,
    morph: u8,
    /// Of physics bodies.
    body: u8,
}

struct Bone {
    name: String,
    position: Vec3,
    parent: Option<usize>,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result2<&[u8]> {
        let end = self.at.checked_add(n).ok_or(())?;
        let part = self.data.get(self.at..end).ok_or(())?;
        self.at = end;
        Ok(part)
    }

    fn array<const N: usize>(&mut self) -> Result2<[u8; N]> {
        self.take(N)?.try_into().map_err(|_| ())
    }

    fn u8(&mut self) -> Result2<u8> {
        self.array().map(|[b]| b)
    }

    fn u16(&mut self) -> Result2<u16> {
        self.array().map(u16::from_le_bytes)
    }

    fn float(&mut self) -> Result2<f32> {
        self.array().map(f32::from_le_bytes)
    }

    fn floats<const N: usize>(&mut self) -> Result2<[f32; N]> {
        let mut out = [0.0; N];
        for v in &mut out {
            *v = self.float()?;
        }
        Ok(out)
    }

    /// A count of things that take at least `size` bytes each.
    fn count(&mut self, size: usize) -> Result2<usize> {
        let n = usize::try_from(i32::from_le_bytes(self.array()?)).map_err(|_| ())?;
        let left = self.data.len() - self.at;
        (n <= left / size).then_some(n).ok_or(())
    }

    fn text(&mut self, utf8: bool) -> Result2<String> {
        let n = self.count(1)?;
        let bytes = self.take(n)?;
        Ok(if utf8 {
            String::from_utf8_lossy(bytes).into_owned()
        } else {
            let units = bytes.as_chunks::<2>().0.iter();
            let units: Vec<u16> = units.map(|u| u16::from_le_bytes(*u)).collect();
            String::from_utf16_lossy(&units)
        })
    }

    /// An index of a thing other than a vertex: signed, negative for none.
    fn index(&mut self, size: u8) -> Result2<Option<usize>> {
        let i = match size {
            1 => i32::from(self.u8()? as i8),
            2 => i32::from(self.u16()? as i16),
            4 => i32::from_le_bytes(self.array()?),
            _ => return Err(()),
        };
        Ok(usize::try_from(i).ok())
    }

    fn vertex_index(&mut self, size: u8) -> Result2<u32> {
        Ok(match size {
            1 => u32::from(self.u8()?),
            2 => u32::from(self.u16()?),
            4 => u32::from_le_bytes(self.array()?),
            _ => return Err(()),
        })
    }

    fn model(&mut self) -> Result2<Model> {
        if self.take(4)? != b"PMX " {
            return Err(());
        }
        let _version = self.float()?;
        let settings = usize::from(self.u8()?);
        let &[
            encoding,
            extra_uvs,
            vertex,
            texture,
            material,
            bone,
            morph,
            body,
            ..,
        ] = self.take(settings)?
        else {
            return Err(());
        };
        let sizes = Sizes {
            utf8: encoding == 1,
            extra_uvs: usize::from(extra_uvs),
            vertex,
            texture,
            material,
            bone,
            morph,
            body,
        };
        for _name_and_comment in 0..4 {
            self.text(sizes.utf8)?;
        }

        let mut g = Geometry {
            name: "Body".into(),
            has_normals: true,
            uv_count: 1,
            ..Geometry::default()
        };
        let vertices = self.vertices(&sizes, &mut g.positions)?;
        let corners = self.count(usize::from(sizes.vertex.max(1)))?;
        let mut order = Vec::with_capacity(corners);
        for _ in 0..corners {
            let v = self.vertex_index(sizes.vertex)?;
            order.push(v);
            let vertex = vertices.get(v as usize).ok_or(())?;
            g.corners.push(vertex.corner);
        }
        let textures = self.count(4)?;
        let textures = (0..textures)
            .map(|_| Ok(self.text(sizes.utf8)?.replace('\\', "/")))
            .collect::<Result2<Vec<String>>>()?;

        let mut model = Model::default();
        let count = self.count(1)?;
        let mut first = 0;
        for submesh in 0..count {
            let (m, corners) = self.material(&sizes, &textures)?;
            model.materials.push(m);
            let end = corners.checked_add(first).filter(|e| *e <= g.corners.len());
            let end = end.ok_or(())?;
            g.faces.extend((first..end).step_by(3).map(|c| Polygon {
                first: c as u32,
                count: 3.min(end - c) as u32,
                submesh: submesh as u32,
                smoothing: 1,
            }));
            first = end;
        }
        g.submeshes = count;

        let bones = self.bones(&sizes)?;
        let mut skin = Skin {
            weights: vertices.into_iter().map(|v| v.weights).collect(),
            ..Skin::default()
        };
        let mut character = Character::default();
        add_bones(bones, &mut model, &mut skin, &mut character);
        g.skin = Some(skin);
        self.morphs(&sizes, &mut g, &mut character)?;

        let materials = (0..count).map(Some).collect();
        let body = model.nodes.len();
        model.nodes[0].children.push(body);
        model.nodes.push(Node {
            mesh: Some(0),
            materials,
            ..Node::new("Body", Some(0))
        });
        model.meshes.push(g);
        model.character = Some(character);
        Ok(model)
    }

    fn vertices(&mut self, s: &Sizes, positions: &mut Vec<Vec3>) -> Result2<Vec<Vertex>> {
        const SMALLEST: usize = 38;
        let count = self.count(SMALLEST)?;
        let mut out = Vec::with_capacity(count);
        for point in 0..count {
            positions.push(place(self.floats()?));
            let normal = normalize(turned(self.floats()?));
            let [u, v] = self.floats()?;
            self.take(s.extra_uvs * 16)?;
            let kind = self.u8()?;
            let bones = match kind {
                0 => 1,
                1 | 3 => 2,
                2 | 4 => 4,
                _ => return Err(()),
            };
            let mut used = [None; 4];
            for b in &mut used[..bones] {
                *b = self.index(s.bone)?;
            }
            let shares = match bones {
                1 => [1.0, 0.0, 0.0, 0.0],
                2 => {
                    let w = self.float()?;
                    [w, 1.0 - w, 0.0, 0.0]
                }
                _ => self.floats()?,
            };
            if kind == 3 {
                // The centers spherical blending turns around.
                self.take(3 * 12)?;
            }
            let _outline_scale = self.float()?;
            let weights = used.iter().zip(shares);
            let weights = weights.filter_map(|(b, w)| Some(((*b)? as u32, w)));
            out.push(Vertex {
                corner: Corner {
                    point: point as u32,
                    normal,
                    uvs: [[u, 1.0 - v], [0.0; 2], [0.0; 2], [0.0; 2]],
                    color: [1.0; 4],
                },
                weights: weights.filter(|(_, w)| *w > 0.0).collect(),
            });
        }
        Ok(out)
    }

    /// A material and how many corners it covers.
    fn material(&mut self, s: &Sizes, textures: &[String]) -> Result2<(Material, usize)> {
        const DOUBLE_SIDED: u8 = 1;
        const HAS_OUTLINE: u8 = 16;
        let name = self.text(s.utf8)?;
        self.text(s.utf8)?;
        let color: [f32; 4] = self.floats()?;
        let _specular: [f32; 4] = self.floats()?;
        let ambient: Vec3 = self.floats()?;
        let flags = self.u8()?;
        let [r, g, b, _]: [f32; 4] = self.floats()?;
        let width = self.float()?;
        let mut texture = || -> Result2<Option<TextureRef>> {
            let i = self.index(s.texture)?;
            let file = i.and_then(|i| textures.get(i));
            Ok(file.map(|f| TextureRef::File(f.clone())))
        };
        let main_texture = texture()?;
        let sphere = texture()?;
        let sphere_mode = self.u8()?;
        let uses_common_ramp = self.u8()? == 1;
        if uses_common_ramp {
            self.u8()?;
        } else {
            self.index(s.texture)?;
        }
        self.text(s.utf8)?;
        let corners = self.count(1)?;
        const OUTLINE_UNIT: f32 = 0.001;
        let brightness = |k: usize| (color[k] + ambient[k]).min(1.0);
        let m = Material {
            name,
            color: [brightness(0), brightness(1), brightness(2), color[3]],
            main_texture,
            transparent: color[3] < 1.0,
            // Hair and lashes are cut out by their texture's alpha.
            cutoff: (color[3] >= 1.0).then_some(0.5),
            double_sided: flags & DOUBLE_SIDED != 0,
            toon: Some(Toon {
                shade: [0.8, 0.75, 0.8],
                edge: [-0.05, 0.1],
                outline: if flags & HAS_OUTLINE != 0 {
                    width * OUTLINE_UNIT
                } else {
                    0.0
                },
                outline_color: [r, g, b],
                sphere: sphere.filter(|_| matches!(sphere_mode, 1 | 2)),
                sphere_multiplies: sphere_mode == 1,
                ..Toon::default()
            }),
            ..Material::default()
        };
        Ok((m, corners))
    }

    fn bones(&mut self, s: &Sizes) -> Result2<Vec<Bone>> {
        const TAIL_IS_BONE: u16 = 0x0001;
        const IK: u16 = 0x0020;
        const COPIES_ROTATION: u16 = 0x0100;
        const COPIES_MOVE: u16 = 0x0200;
        const FIXED_AXIS: u16 = 0x0400;
        const LOCAL_AXES: u16 = 0x0800;
        const OUTSIDE_PARENT: u16 = 0x2000;
        let count = self.count(28)?;
        let mut out: Vec<Bone> = Vec::with_capacity(count);
        for _ in 0..count {
            let name = self.text(s.utf8)?;
            self.text(s.utf8)?;
            let position = place(self.floats()?);
            let mut parent = self.index(s.bone)?;
            let _layer: [u8; 4] = self.array()?;
            let flags = self.u16()?;
            if flags & TAIL_IS_BONE != 0 {
                self.index(s.bone)?;
            } else {
                self.take(12)?;
            }
            if flags & (COPIES_ROTATION | COPIES_MOVE) != 0 {
                let from = self.index(s.bone)?;
                let share = self.float()?;
                // A bone that turns just like another one can hang from it.
                if flags & COPIES_ROTATION != 0 && share == 1.0 && from.is_some() {
                    parent = from;
                }
            }
            if flags & FIXED_AXIS != 0 {
                self.take(12)?;
            }
            if flags & LOCAL_AXES != 0 {
                self.take(24)?;
            }
            if flags & OUTSIDE_PARENT != 0 {
                self.take(4)?;
            }
            if flags & IK != 0 {
                self.index(s.bone)?;
                self.take(8)?;
                let links = self.count(usize::from(s.bone.max(1)))?;
                for _ in 0..links {
                    self.index(s.bone)?;
                    if self.u8()? != 0 {
                        self.take(24)?;
                    }
                }
            }
            out.push(Bone {
                name,
                position,
                parent: parent.filter(|p| *p < count),
            });
        }
        Ok(out)
    }

    fn morphs(&mut self, s: &Sizes, g: &mut Geometry, c: &mut Character) -> Result2<()> {
        let count = self.count(1)?;
        let mut names = HashSet::new();
        for _ in 0..count {
            let name = self.text(s.utf8)?;
            self.text(s.utf8)?;
            let _panel = self.u8()?;
            let kind = self.u8()?;
            const VERTICES: u8 = 1;
            let entry = match kind {
                0 | 9 => usize::from(s.morph) + 4,
                VERTICES => usize::from(s.vertex) + 12,
                2 => usize::from(s.bone) + 28,
                3..=7 => usize::from(s.vertex) + 16,
                8 => usize::from(s.material) + 1 + 28 * 4,
                10 => usize::from(s.body) + 1 + 24,
                _ => return Err(()),
            };
            let entries = self.count(entry)?;
            if kind != VERTICES {
                self.take(entry * entries)?;
                continue;
            }
            let mut frame = Frame {
                weight: 100.0,
                ..Frame::default()
            };
            for _ in 0..entries {
                let v = self.vertex_index(s.vertex)?;
                let offset = place(self.floats()?);
                if (v as usize) < g.positions.len() && offset != [0.0; 3] {
                    frame.offsets.push((v, offset));
                }
            }
            if let Some(face) = face(&name) {
                c.expressions.push(Expression {
                    face,
                    parts: vec![ShapeUse {
                        mesh: 0,
                        shape: g.shapes.len(),
                        weight: 1.0,
                    }],
                });
            }
            g.shapes.push(Shape {
                name: super::free_name(&name, &mut names),
                frames: vec![frame],
            });
        }
        Ok(())
    }
}

struct Vertex {
    corner: Corner,
    weights: Vec<(u32, f32)>,
}

fn face(name: &str) -> Option<Face> {
    Some(match name {
        "あ" => Face::A,
        "い" => Face::I,
        "う" => Face::U,
        "え" => Face::E,
        "お" => Face::O,
        "まばたき" => Face::Blink,
        _ => return None,
    })
}

const HIPS: &str = "下半身";
const SPINE: &str = "上半身";

/// Adds the bones as nodes, parents first, and names the human's.
fn add_bones(mut bones: Vec<Bone>, model: &mut Model, skin: &mut Skin, c: &mut Character) {
    let find = |bones: &[Bone], name: &str| bones.iter().position(|b| b.name == name);
    // Upper and lower body hang side by side; a human's spine grows out of the hips.
    if let (Some(hips), Some(spine)) = (find(&bones, HIPS), find(&bones, SPINE)) {
        bones[spine].parent = Some(hips);
    }
    model.nodes.push(Node::new("", None));
    model.nodes.push(Node::new("Armature", Some(0)));
    model.nodes[0].children.push(1);
    const ARMATURE: usize = 1;

    let mut children: Vec<Vec<usize>> = vec![Vec::new(); bones.len()];
    let mut roots = Vec::new();
    for (i, b) in bones.iter().enumerate() {
        match b.parent {
            Some(p) if p != i => children[p].push(i),
            _ => roots.push(i),
        }
    }
    let mut node_of: Vec<Option<usize>> = vec![None; bones.len()];
    let mut names = HashSet::from(["Armature".to_owned(), "Body".to_owned()]);
    let mut next = 0;
    loop {
        let mut stack: Vec<(usize, usize)> = roots.drain(..).rev().map(|r| (r, ARMATURE)).collect();
        while let Some((i, parent)) = stack.pop() {
            if node_of[i].is_some() {
                continue;
            }
            let at = model.nodes.len();
            node_of[i] = Some(at);
            let from = bones[i].parent.filter(|_| parent != ARMATURE);
            let from = from.map_or([0.0; 3], |p| bones[p].position);
            let name = super::free_name(&bones[i].name.replace('/', "_"), &mut names);
            model.nodes.push(Node {
                local: Transform {
                    position: sub(bones[i].position, from),
                    ..Transform::IDENTITY
                },
                ..Node::new(name, Some(parent))
            });
            model.nodes[parent].children.push(at);
            stack.extend(children[i].iter().rev().map(|&k| (k, at)));
        }
        // Bones that hang from each other in a circle: cut it at the first.
        while next < bones.len() && node_of[next].is_some() {
            next += 1;
        }
        if next == bones.len() {
            break;
        }
        roots.push(next);
    }

    for (b, node) in bones.iter().zip(&node_of) {
        skin.bones.push(node.unwrap_or(ARMATURE));
        let [x, y, z] = b.position;
        skin.bind_poses.push([
            1.0, 0.0, 0.0, -x, 0.0, 1.0, 0.0, -y, 0.0, 0.0, 1.0, -z, 0.0, 0.0, 0.0, 1.0,
        ]);
    }
    let used = |i: u32| (i as usize) < bones.len();
    for w in &mut skin.weights {
        w.retain(|(b, _)| used(*b));
    }

    let node_named: HashMap<&str, usize> = {
        let named = bones.iter().zip(&node_of).rev();
        named
            .filter_map(|(b, n)| Some((b.name.as_str(), (*n)?)))
            .collect()
    };
    for (human, names) in human_bones() {
        let node = names.iter().find_map(|n| node_named.get(n.as_str()));
        if let Some(&n) = node {
            c.bones.push(HumanBone {
                human,
                bone: model.nodes[n].name.clone(),
                limit: None,
            });
        }
    }
}

/// Unity's human bones with the names MikuMikuDance models give them, the usual one first.
fn human_bones() -> Vec<(String, Vec<String>)> {
    const CENTER: [(&str, &str); 5] = [
        ("Hips", HIPS),
        ("Spine", SPINE),
        ("Chest", "上半身2"),
        ("Neck", "首"),
        ("Head", "頭"),
    ];
    const SIDES: [(&str, &[&str]); 10] = [
        ("Shoulder", &["肩"]),
        ("UpperArm", &["腕"]),
        ("LowerArm", &["ひじ"]),
        ("Hand", &["手首"]),
        ("UpperLeg", &["足"]),
        ("LowerLeg", &["ひざ"]),
        ("Foot", &["足首"]),
        ("Toes", &["足先EX", "つま先"]),
        ("Eye", &["目"]),
        ("ThumbProximal", &["親指０", "親指0", "親指１"]),
    ];
    const FINGERS: [(&str, &str); 4] = [
        ("Index", "人指"),
        ("Middle", "中指"),
        ("Ring", "薬指"),
        ("Little", "小指"),
    ];
    let mut out: Vec<(String, Vec<String>)> = CENTER
        .iter()
        .map(|(h, n)| (h.to_string(), vec![n.to_string()]))
        .collect();
    for (side, prefix) in [("Left", "左"), ("Right", "右")] {
        let names = |list: &[&str]| list.iter().map(|n| format!("{prefix}{n}")).collect();
        for (h, n) in SIDES {
            out.push((format!("{side}{h}"), names(n)));
        }
        out.push((
            format!("{side}ThumbIntermediate"),
            names(&["親指１", "親指1"]),
        ));
        out.push((format!("{side}ThumbDistal"), names(&["親指２", "親指2"])));
        for (h, n) in FINGERS {
            let joints = [
                ("Proximal", "１", "1"),
                ("Intermediate", "２", "2"),
                ("Distal", "３", "3"),
            ];
            for (joint, wide, narrow) in joints {
                let (wide, narrow) = (format!("{n}{wide}"), format!("{n}{narrow}"));
                out.push((format!("{side}{h}{joint}"), names(&[&wide, &narrow])));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Writer(Vec<u8>);

    impl Writer {
        fn text(&mut self, s: &str) -> &mut Self {
            let bytes: Vec<u8> = s.encode_utf16().flat_map(u16::to_le_bytes).collect();
            self.int(bytes.len() as i32).bytes(&bytes)
        }
        fn int(&mut self, v: i32) -> &mut Self {
            self.bytes(&v.to_le_bytes())
        }
        fn bytes(&mut self, b: &[u8]) -> &mut Self {
            self.0.extend(b);
            self
        }
        fn floats(&mut self, v: &[f32]) -> &mut Self {
            v.iter().for_each(|f| self.0.extend(f.to_le_bytes()));
            self
        }
        fn bone(&mut self, name: &str, position: Vec3, parent: i8) -> &mut Self {
            self.text(name)
                .text("")
                .floats(&position)
                .bytes(&[parent as u8]);
            self.int(0).bytes(&[0, 0]).floats(&[0.0; 3])
        }
    }

    fn sample() -> Vec<u8> {
        let mut w = Writer::default();
        w.bytes(b"PMX ")
            .floats(&[2.0])
            .bytes(&[8, 0, 0, 1, 1, 1, 1, 1, 1]);
        for _ in 0..4 {
            w.text("");
        }
        w.int(3);
        for x in [0.0, 1.0, 2.0] {
            w.floats(&[x, 10.0, 0.0, 0.0, 0.0, -1.0, 0.25, 0.25]);
            w.bytes(&[1, 1, 2]).floats(&[0.75, 1.0]);
        }
        w.int(3).bytes(&[0, 1, 2]);
        w.int(1).text("tex\\a.png");
        w.int(1).text("肌").text("").floats(&[0.5, 0.5, 0.5, 1.0]);
        w.floats(&[0.0; 4]).floats(&[0.5; 3]).bytes(&[17]);
        w.floats(&[0.0, 0.0, 0.0, 1.0, 1.0])
            .bytes(&[0, 255, 0, 1, 0]);
        w.text("").int(3);
        // The upper body comes before the center it hangs from.
        w.int(3).bone(SPINE, [0.0, 11.0, 0.0], 1);
        w.bone("センター", [0.0, 8.0, 0.0], -1);
        w.bone(HIPS, [0.0, 10.0, 1.0], 1);
        w.int(2).text("あ").text("").bytes(&[3, 1]);
        w.int(1).bytes(&[1]).floats(&[0.0, 1.0, 0.0]);
        w.text("材質")
            .text("")
            .bytes(&[4, 0])
            .int(1)
            .bytes(&[0])
            .floats(&[1.0]);
        w.0
    }

    #[test]
    fn reads_a_model() {
        let m = read(&sample()).unwrap();
        let names: Vec<String> = (0..m.nodes.len()).map(|n| m.path(n)).collect();
        assert_eq!(
            names,
            [
                "",
                "Armature",
                "Armature/センター",
                "Armature/センター/下半身",
                "Armature/センター/下半身/上半身",
                "Body",
            ]
        );
        let near = |a: Vec3, b: Vec3| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6);
        assert!(near(m.nodes[4].local.position, [0.0, 0.08, 0.08]));
        let g = &m.meshes[0];
        assert!(near(g.positions[1], [-0.08, 0.8, 0.0]));
        assert_eq!(g.corners[0].normal, [0.0, 0.0, 1.0]);
        assert_eq!(g.corners[0].uvs[0], [0.25, 0.75]);
        let skin = g.skin.as_ref().unwrap();
        assert_eq!(skin.bones, [4, 2, 3]);
        assert_eq!(skin.weights[0], [(1, 0.75), (2, 0.25)]);
        assert_eq!((g.shapes.len(), &*g.shapes[0].name), (1, "あ"));
        let material = &m.materials[0];
        assert_eq!(
            material.main_texture,
            Some(TextureRef::File("tex/a.png".into()))
        );
        assert!(material.double_sided && material.toon.is_some());
        let c = m.character.unwrap();
        assert_eq!(c.bones[0].human, "Hips");
        assert_eq!(c.expressions[0].face, Face::A);
    }

    #[test]
    fn damaged_files_are_refused() {
        let file = sample();
        for n in [3, 20, 60, 200, file.len() - 3] {
            assert!(read(&file[..n]).is_err(), "{n}");
        }
    }
}
