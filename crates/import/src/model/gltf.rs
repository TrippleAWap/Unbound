//! glTF 2.0 files (`.glb`, `.gltf`) and the characters made with them (`.vrm`, 0.x and 1.0).

use std::collections::{HashMap, HashSet};

use serde_json::Value as Json;

use super::character::{Character, Collider, Expression, Face, ShapeUse, Spring};
use super::settings::HumanBone;
use super::{
    Corner, Face as Polygon, Files, Frame, Geometry, Material, Model, Node, Shape, Skin, Texture,
    TextureRef, Toon, Transform,
};
use crate::body::mat_to_quat;
use crate::math::{Quat, Vec3, cross, dot, normalize, qnorm, scale};

/// Reads a model; `files` finds the pictures and buffers it keeps outside.
pub fn read(data: &[u8], files: &Files) -> Result<Model, String> {
    let (json, binary) = split(data)?;
    let json: Json = serde_json::from_slice(json).map_err(|e| format!("glTF: {e}"))?;
    let buffers = list(&json, "buffers")
        .iter()
        .enumerate()
        .map(|(i, b)| match b["uri"].as_str() {
            Some(uri) => load(uri, files).ok_or_else(|| format!("glTF: {uri} is missing")),
            None if i == 0 => Ok(binary.unwrap_or_default().to_vec()),
            None => Err("glTF: a buffer has no content".to_owned()),
        })
        .collect::<Result<Vec<_>, _>>()?;
    // Unity's space is left-handed, so one axis is mirrored: VRM 0 characters look along -Z,
    // the others along +Z, and in Unity both are to look along +Z.
    let is_vrm0 = json["extensions"]["VRM"].is_object();
    let mut reader = Reader {
        mirror: if is_vrm0 {
            [1.0, 1.0, -1.0]
        } else {
            [-1.0, 1.0, 1.0]
        },
        json: &json,
        buffers,
        files,
        model: Model::default(),
        node_of: HashMap::new(),
        mesh_of: HashMap::new(),
        texture_of: HashMap::new(),
    };
    reader.read_nodes()?;
    reader.read_materials();
    reader.read_meshes()?;
    if is_vrm0 {
        reader.read_vrm0();
    } else if json["extensions"]["VRMC_vrm"].is_object() {
        reader.read_vrm1();
    }
    Ok(reader.model)
}

/// The JSON and binary parts of a file.
fn split(data: &[u8]) -> Result<(&[u8], Option<&[u8]>), String> {
    const JSON: u32 = 0x4e4f_534a;
    const BINARY: u32 = 0x004e_4942;
    const CUT_SHORT: &str = "glTF: the file is cut short";
    if !data.starts_with(b"glTF") {
        return Ok((data, None));
    }
    let mut rest = data.get(12..).ok_or(CUT_SHORT)?;
    let (mut json, mut binary) = (None, None);
    while let Some((head, body)) = rest.split_first_chunk::<8>() {
        let [a, b, c, d, kind @ ..] = *head;
        let size = u32::from_le_bytes([a, b, c, d]) as usize;
        let (chunk, after) = body.split_at_checked(size).ok_or(CUT_SHORT)?;
        match u32::from_le_bytes(kind) {
            JSON => json = json.or(Some(chunk)),
            BINARY => binary = binary.or(Some(chunk)),
            _ => {}
        }
        rest = after;
    }
    Ok((json.ok_or("glTF: no JSON in the file")?, binary))
}

fn load(uri: &str, files: &Files) -> Option<Vec<u8>> {
    match uri.strip_prefix("data:") {
        Some(data) => base64(data.split_once(";base64,")?.1),
        None => files(&percent_decoded(uri)),
    }
}

fn percent_decoded(uri: &str) -> String {
    let mut out = Vec::with_capacity(uri.len());
    let mut bytes = uri.as_bytes();
    while let Some((&b, rest)) = bytes.split_first() {
        let code = rest.get(..2).and_then(|h| std::str::from_utf8(h).ok());
        match code.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(c) if b == b'%' => {
                out.push(c);
                bytes = &rest[2..];
            }
            _ => {
                out.push(b);
                bytes = rest;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    for c in text.bytes().filter(|c| *c != b'=') {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Some(out)
}

fn list<'a>(json: &'a Json, key: &str) -> &'a [Json] {
    json[key].as_array().map_or(&[], Vec::as_slice)
}

fn index(json: &Json) -> Option<usize> {
    json.as_u64().and_then(|i| usize::try_from(i).ok())
}

fn number(json: &Json, or: f32) -> f32 {
    json.as_f64().map_or(or, |v| v as f32)
}

fn numbers<const N: usize>(json: &Json, or: [f32; N]) -> [f32; N] {
    std::array::from_fn(|i| number(&json[i], or[i]))
}

/// `{"x": …, "y": …, "z": …}`, as VRM 0 writes points: already in Unity's space.
fn unity_point(json: &Json) -> Vec3 {
    ["x", "y", "z"].map(|k| number(&json[k], 0.0))
}

/// A linear color as Unity's materials hold it.
fn gamma(linear: Vec3) -> Vec3 {
    linear.map(|c| {
        if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        }
    })
}

/// An accessor's numbers, `width` per element.
struct Elements {
    width: usize,
    values: Vec<f32>,
}

impl Elements {
    /// Element `i`; what it lacks is zero.
    fn get<const N: usize>(&self, i: usize) -> [f32; N] {
        let start = i * self.width;
        let row = self.values.get(start..start + self.width);
        let row = row.unwrap_or_default();
        std::array::from_fn(|k| row.get(k).copied().unwrap_or_default())
    }

    fn len(&self) -> usize {
        self.values.len() / self.width
    }
}

/// How an accessor's numbers are stored.
#[derive(Clone, Copy)]
struct Layout {
    /// glTF's number for the type.
    component: u64,
    width: usize,
    count: usize,
    normalized: bool,
}

struct Reader<'a> {
    json: &'a Json,
    buffers: Vec<Vec<u8>>,
    files: &'a Files<'a>,
    /// Signs of the axes between glTF's and Unity's space.
    mirror: Vec3,
    model: Model,
    node_of: HashMap<usize, usize>,
    /// Our mesh for each of the file's with a skin.
    mesh_of: HashMap<(usize, Option<usize>), usize>,
    /// Our texture for each of the file's pictures.
    texture_of: HashMap<usize, usize>,
}

impl Reader<'_> {
    fn point(&self, v: Vec3) -> Vec3 {
        std::array::from_fn(|a| v[a] * self.mirror[a])
    }

    fn rotation(&self, [x, y, z, w]: Quat) -> Quat {
        // Mirroring an axis turns rotations around the other two backwards.
        let [mx, my, mz] = self.mirror;
        qnorm([x * my * mz, y * mx * mz, z * mx * my, w])
    }

    fn read_nodes(&mut self) -> Result<(), String> {
        let nodes = list(self.json, "nodes");
        self.model.nodes.push(Node::new("", None));
        let scene = &self.json["scenes"][index(&self.json["scene"]).unwrap_or(0)];
        let mut names = HashSet::new();
        // Reversed so that nodes are visited in order.
        let roots = list(scene, "nodes").iter().rev();
        let mut stack: Vec<(usize, usize)> = roots.filter_map(|n| Some((index(n)?, 0))).collect();
        while let Some((n, parent)) = stack.pop() {
            let json = nodes.get(n).ok_or("glTF: a node is missing")?;
            let at = self.model.nodes.len();
            if self.node_of.insert(n, at).is_some() {
                return Err("glTF: a node has two parents".into());
            }
            let given = json["name"].as_str().unwrap_or("Node").replace('/', "_");
            self.model.nodes.push(Node {
                local: self.transform(json),
                ..Node::new(super::free_name(&given, &mut names), Some(parent))
            });
            self.model.nodes[parent].children.push(at);
            let children = list(json, "children").iter().rev();
            stack.extend(children.filter_map(|c| Some((index(c)?, at))));
        }
        Ok(())
    }

    fn transform(&self, node: &Json) -> Transform {
        if !node["matrix"].is_array() {
            return Transform {
                position: self.point(numbers(&node["translation"], [0.0; 3])),
                rotation: self.rotation(numbers(&node["rotation"], [0.0, 0.0, 0.0, 1.0])),
                scale: numbers(&node["scale"], [1.0; 3]),
            };
        }
        let m: [f32; 16] = numbers(&node["matrix"], [0.0; 16]);
        let column = |c: usize| [m[c * 4], m[c * 4 + 1], m[c * 4 + 2]];
        let [x, y, z] = [column(0), column(1), column(2)];
        let size = |v: Vec3| dot(v, v).sqrt();
        let is_mirrored = dot(cross(x, y), z) < 0.0;
        let sign = if is_mirrored { -1.0 } else { 1.0 };
        let turned = mat_to_quat(normalize(scale(x, sign)), normalize(y), normalize(z));
        Transform {
            position: self.point(column(3)),
            rotation: self.rotation(turned),
            scale: [size(x) * sign, size(y), size(z)],
        }
    }

    /// A buffer view's bytes and the distance between its elements (0 when they are packed).
    fn view(&self, i: usize) -> Option<(&[u8], usize)> {
        let view = &self.json["bufferViews"][i];
        let start = index(&view["byteOffset"]).unwrap_or(0);
        let end = start.checked_add(index(&view["byteLength"])?)?;
        let data = self.buffers.get(index(&view["buffer"])?)?.get(start..end)?;
        Some((data, index(&view["byteStride"]).unwrap_or(0)))
    }

    /// The numbers `source` (an accessor or a part of a sparse one) points at.
    fn components(&self, source: &Json, l: Layout) -> Option<Vec<f32>> {
        let (data, stride) = self.view(index(&source["bufferView"])?)?;
        let data = data.get(index(&source["byteOffset"]).unwrap_or(0)..)?;
        let size = match l.component {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return None,
        };
        let row = l.width * size;
        let stride = if stride == 0 { row } else { stride };
        let needed = match l.count {
            0 => 0,
            n => (n - 1).checked_mul(stride)?.checked_add(row)?,
        };
        let data = data.get(..needed)?;
        let scaled = |v: f32, largest: f32| {
            if l.normalized {
                (v / largest).max(-1.0)
            } else {
                v
            }
        };
        let read = |b: &[u8]| match (l.component, b) {
            (5120, [a]) => scaled(f32::from(*a as i8), 127.0),
            (5121, [a]) => scaled(f32::from(*a), 255.0),
            (5122, [a, b]) => scaled(f32::from(i16::from_le_bytes([*a, *b])), 32767.0),
            (5123, [a, b]) => scaled(f32::from(u16::from_le_bytes([*a, *b])), 65535.0),
            (5126, [a, b, c, d]) => f32::from_le_bytes([*a, *b, *c, *d]),
            // Indices: exact below 2^24, more vertices than a mesh here has.
            (_, [a, b, c, d]) => u32::from_le_bytes([*a, *b, *c, *d]) as f32,
            _ => 0.0,
        };
        let rows = (0..l.count).map(|i| &data[i * stride..][..row]);
        Some(rows.flat_map(|r| r.chunks(size)).map(read).collect())
    }

    fn accessor(&self, i: &Json) -> Option<Elements> {
        /// Most elements an accessor may claim without data behind them.
        const MAX_WITHOUT_DATA: usize = 1 << 24;
        let a = &self.json["accessors"][index(i)?];
        let width = match a["type"].as_str()? {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" | "MAT2" => 4,
            "MAT3" => 9,
            "MAT4" => 16,
            _ => return None,
        };
        let layout = Layout {
            component: a["componentType"].as_u64()?,
            width,
            count: index(&a["count"])?,
            normalized: a["normalized"].as_bool().unwrap_or(false),
        };
        let mut values = if !a["bufferView"].is_null() {
            self.components(a, layout)?
        } else if layout.count <= MAX_WITHOUT_DATA {
            vec![0.0; layout.count * width]
        } else {
            return None;
        };
        let sparse = &a["sparse"];
        if let Some(count) = index(&sparse["count"]) {
            let places = Layout {
                component: sparse["indices"]["componentType"].as_u64()?,
                width: 1,
                count,
                normalized: false,
            };
            let places = self.components(&sparse["indices"], places)?;
            let changed = self.components(&sparse["values"], Layout { count, ..layout })?;
            for (at, row) in places.iter().zip(changed.chunks(width)) {
                let start = *at as usize * width;
                values.get_mut(start..start + width)?.copy_from_slice(row);
            }
        }
        Some(Elements { width, values })
    }

    fn read_meshes(&mut self) -> Result<(), String> {
        for (n, json) in list(self.json, "nodes").iter().enumerate() {
            let (Some(mesh), Some(&node)) = (index(&json["mesh"]), self.node_of.get(&n)) else {
                continue;
            };
            let key = (mesh, index(&json["skin"]));
            if !self.mesh_of.contains_key(&key) {
                let geometry = self.read_mesh(key.0, key.1, &self.model.nodes[node].name)?;
                self.mesh_of.insert(key, self.model.meshes.len());
                self.model.meshes.push(geometry);
            }
            let slots = self.primitives(mesh).map(|p| index(&p["material"]));
            let slots = slots.collect();
            let node = &mut self.model.nodes[node];
            node.mesh = Some(self.mesh_of[&key]);
            node.materials = slots;
        }
        Ok(())
    }

    /// The parts of a mesh drawn as triangles.
    fn primitives(&self, mesh: usize) -> impl Iterator<Item = &Json> {
        const TRIANGLES: u64 = 4;
        let all = list(&self.json["meshes"][mesh], "primitives").iter();
        all.filter(|p| p["mode"].as_u64().is_none_or(|m| m == TRIANGLES))
    }

    fn read_mesh(
        &self,
        mesh: usize,
        skin: Option<usize>,
        fallback_name: &str,
    ) -> Result<Geometry, String> {
        let json = &self.json["meshes"][mesh];
        let name = json["name"].as_str().unwrap_or(fallback_name);
        let broken = || format!("glTF: mesh {name} is damaged");
        let mut g = Geometry {
            name: name.to_owned(),
            has_normals: true,
            ..Geometry::default()
        };
        let mut skin = skin.map(|s| self.read_skin(s));
        // Parts often share one list of points; its first point by what describes it.
        let mut shared: HashMap<String, u32> = HashMap::new();
        for p in self.primitives(mesh) {
            let attributes = &p["attributes"];
            let positions = self.accessor(&attributes["POSITION"]).ok_or_else(broken)?;
            let count = positions.len();
            let first = *shared
                .entry(format!("{attributes} {}", p["targets"]))
                .or_insert_with(|| {
                    let first = g.positions.len() as u32;
                    let points = (0..count).map(|i| self.point(positions.get(i)));
                    g.positions.extend(points);
                    if let Some(s) = &mut skin {
                        self.read_weights(attributes, count, s);
                    }
                    self.read_shapes(p, json, (first, count), &mut g.shapes);
                    first
                });
            self.read_triangles(p, (first, count), &mut g)
                .ok_or_else(broken)?;
        }
        g.skin = skin;
        Ok(g)
    }

    /// Adds a part of a mesh as a submesh; its points are the `count` from `first`.
    fn read_triangles(
        &self,
        part: &Json,
        (first, count): (u32, usize),
        g: &mut Geometry,
    ) -> Option<()> {
        let attributes = &part["attributes"];
        let normals = self.accessor(&attributes["NORMAL"]);
        let colors = self.accessor(&attributes["COLOR_0"]);
        let uvs: Vec<Elements> = (0..4)
            .map_while(|k| self.accessor(&attributes[format!("TEXCOORD_{k}")]))
            .collect();
        g.has_normals &= normals.is_some();
        g.has_colors |= colors.is_some();
        g.uv_count = g.uv_count.max(uvs.len());
        let order: Vec<usize> = match &part["indices"] {
            Json::Null => (0..count).collect(),
            i => self
                .accessor(i)?
                .values
                .iter()
                .map(|v| *v as usize)
                .collect(),
        };
        if order.iter().any(|v| *v >= count) {
            return None;
        }
        let corner = |v: usize| {
            let mut c = Corner {
                point: first + v as u32,
                color: [1.0; 4],
                ..Corner::default()
            };
            if let Some(n) = &normals {
                c.normal = normalize(self.point(n.get(v)));
            }
            for (to, uv) in c.uvs.iter_mut().zip(&uvs) {
                let [u, v] = uv.get(v);
                *to = [u, 1.0 - v];
            }
            if let Some(k) = &colors {
                let [r, g, b, a] = k.get(v);
                c.color = [r, g, b, if k.width == 4 { a } else { 1.0 }];
            }
            c
        };
        for [a, b, c] in order.as_chunks::<3>().0 {
            g.faces.push(Polygon {
                first: g.corners.len() as u32,
                count: 3,
                submesh: g.submeshes as u32,
                smoothing: 1,
            });
            // Mirroring turns triangles inside out.
            g.corners.extend([*a, *c, *b].map(corner));
        }
        g.submeshes += 1;
        Some(())
    }

    fn read_skin(&self, skin: usize) -> Skin {
        let json = &self.json["skins"][skin];
        let inverse = self.accessor(&json["inverseBindMatrices"]);
        let sign = |a: usize| self.mirror.get(a).copied().unwrap_or(1.0);
        let mut out = Skin::default();
        for (i, joint) in list(json, "joints").iter().enumerate() {
            // Weights name bones by their place in the list, so a missing one keeps its place.
            out.bones.push(self.node(joint).unwrap_or(0));
            let m: [f32; 16] = match inverse.as_ref().filter(|m| i < m.len()) {
                Some(m) => m.get(i),
                None => std::array::from_fn(|k| if k % 5 == 0 { 1.0 } else { 0.0 }),
            };
            out.bind_poses.push(std::array::from_fn(|k| {
                let (row, column) = (k / 4, k % 4);
                m[column * 4 + row] * sign(row) * sign(column)
            }));
        }
        out
    }

    fn read_weights(&self, attributes: &Json, count: usize, skin: &mut Skin) {
        let first = skin.weights.len();
        skin.weights.resize(first + count, Vec::new());
        for set in 0..2 {
            let joints = self.accessor(&attributes[format!("JOINTS_{set}")]);
            let weights = self.accessor(&attributes[format!("WEIGHTS_{set}")]);
            let (Some(joints), Some(weights)) = (joints, weights) else {
                return;
            };
            for (v, to) in skin.weights[first..].iter_mut().enumerate() {
                let (j, w): ([f32; 4], [f32; 4]) = (joints.get(v), weights.get(v));
                let used = j
                    .into_iter()
                    .zip(w)
                    .filter(|(j, w)| *w > 0.0 && (*j as usize) < skin.bones.len());
                to.extend(used.map(|(j, w)| (j as u32, w)));
            }
        }
    }

    fn read_shapes(
        &self,
        part: &Json,
        mesh: &Json,
        (first, count): (u32, usize),
        shapes: &mut Vec<Shape>,
    ) {
        let names = [&mesh["extras"], &part["extras"]]
            .into_iter()
            .map(|e| list(e, "targetNames"))
            .find(|n| !n.is_empty())
            .unwrap_or_default();
        for (i, target) in list(part, "targets").iter().enumerate() {
            if shapes.len() <= i {
                let given = names.get(i).and_then(Json::as_str);
                shapes.push(Shape {
                    name: given.map_or_else(|| format!("shape {i}"), str::to_owned),
                    frames: vec![Frame {
                        weight: 100.0,
                        ..Frame::default()
                    }],
                });
            }
            let frame = &mut shapes[i].frames[0];
            let Some(moved) = self.accessor(&target["POSITION"]) else {
                continue;
            };
            let turned = self.accessor(&target["NORMAL"]);
            for v in 0..count.min(moved.len()) {
                let offset = self.point(moved.get(v));
                let normal = turned.as_ref().map(|n| self.point(n.get(v)));
                let normal = normal.unwrap_or_default();
                if offset != [0.0; 3] || normal != [0.0; 3] {
                    frame.offsets.push((first + v as u32, offset));
                    frame.normals.push(normal);
                }
            }
        }
    }

    /// The texture `{"index": …}` refers to.
    fn texture(&mut self, reference: &Json) -> Option<TextureRef> {
        let texture = &self.json["textures"][index(&reference["index"])?];
        let image = index(&texture["source"])?;
        if let Some(t) = self.texture_of.get(&image) {
            return Some(TextureRef::Embedded(*t));
        }
        let json = &self.json["images"][image];
        let uri = json["uri"].as_str();
        let data = match uri {
            Some(uri) => load(uri, self.files)?,
            None => self.view(index(&json["bufferView"])?)?.0.to_vec(),
        };
        let name = json["name"].as_str().filter(|n| !n.is_empty());
        let name = name.or_else(|| {
            let file = uri.filter(|u| !u.starts_with("data:"))?;
            let file = file.rsplit('/').next()?;
            Some(file.rsplit_once('.').map_or(file, |(n, _)| n))
        });
        let is_jpeg = data.starts_with(b"\xff\xd8");
        self.model.textures.push(Texture {
            name: name.map_or_else(|| format!("texture {image}"), str::to_owned),
            extension: if is_jpeg { "jpg" } else { "png" }.into(),
            data,
        });
        let at = self.model.textures.len() - 1;
        self.texture_of.insert(image, at);
        Some(TextureRef::Embedded(at))
    }

    fn read_materials(&mut self) {
        for (i, json) in list(self.json, "materials").iter().enumerate() {
            let pbr = &json["pbrMetallicRoughness"];
            let [r, g, b, a] = numbers(&pbr["baseColorFactor"], [1.0; 4]);
            let [r, g, b] = gamma([r, g, b]);
            let brightness = &json["extensions"]["KHR_materials_emissive_strength"];
            let brightness = number(&brightness["emissiveStrength"], 1.0);
            let emission = gamma(numbers(&json["emissiveFactor"], [0.0; 3]));
            let mode = json["alphaMode"].as_str().unwrap_or("OPAQUE");
            let cutoff = number(&json["alphaCutoff"], 0.5);
            let name = json["name"].as_str();
            let mut m = Material {
                name: name.map_or_else(|| format!("material {i}"), str::to_owned),
                color: [r, g, b, a],
                emission: emission.map(|c| c * brightness),
                main_texture: self.texture(&pbr["baseColorTexture"]),
                normal_texture: self.texture(&json["normalTexture"]),
                emission_texture: self.texture(&json["emissiveTexture"]),
                cutoff: (mode == "MASK").then_some(cutoff),
                transparent: mode == "BLEND",
                double_sided: json["doubleSided"].as_bool().unwrap_or(false),
                toon: None,
            };
            let mtoon = &json["extensions"]["VRMC_materials_mtoon"];
            let vrm0 = &self.json["extensions"]["VRM"]["materialProperties"][i];
            if mtoon.is_object() {
                m.toon = Some(self.toon1(mtoon));
            } else if vrm0["shader"].as_str() == Some("VRM/MToon") {
                self.toon0(vrm0, &mut m);
            } else if json["extensions"]["KHR_materials_unlit"].is_object() {
                m.toon = Some(Toon::default());
            }
            self.model.materials.push(m);
        }
    }

    /// VRM 1's toon shading.
    fn toon1(&mut self, json: &Json) -> Toon {
        let sharpness = number(&json["shadingToonyFactor"], 0.9);
        let shift = number(&json["shadingShiftFactor"], 0.0);
        let color = |key: &str, or: f32| gamma(numbers(&json[key], [or; 3]));
        let has_outline = json["outlineWidthMode"]
            .as_str()
            .is_some_and(|m| m != "none");
        Toon {
            shade: color("shadeColorFactor", 1.0),
            shade_texture: self.texture(&json["shadeMultiplyTexture"]),
            edge: [sharpness - 1.0 - shift, 1.0 - sharpness - shift],
            outline: match has_outline {
                true => number(&json["outlineWidthFactor"], 0.0),
                false => 0.0,
            },
            outline_color: color("outlineColorFactor", 0.0),
            outline_texture: self.texture(&json["outlineWidthMultiplyTexture"]),
            rim: color("parametricRimColorFactor", 0.0),
            rim_power: number(&json["parametricRimFresnelPowerFactor"], 5.0),
            sphere: self.texture(&json["matcapTexture"]),
            sphere_multiplies: false,
        }
    }

    /// VRM 0's toon shading: the values of a Unity material.
    fn toon0(&mut self, json: &Json, m: &mut Material) {
        const CENTIMETER: f32 = 0.01;
        let value = |key: &str, or: f32| number(&json["floatProperties"][key], or);
        let color =
            |key: &str, or: f32| -> Vec3 { numbers(&json["vectorProperties"][key], [or; 3]) };
        let mut texture = |key: &str| {
            let reference = serde_json::json!({ "index": json["textureProperties"][key] });
            self.texture(&reference)
        };
        let (shift, sharpness) = (value("_ShadeShift", 0.0), value("_ShadeToony", 0.9));
        m.color = numbers(&json["vectorProperties"]["_Color"], m.color);
        m.emission = color("_EmissionColor", 0.0);
        m.main_texture = texture("_MainTex");
        m.normal_texture = texture("_BumpMap");
        m.emission_texture = texture("_EmissionMap");
        let blending = value("_BlendMode", 0.0);
        m.cutoff = (blending == 1.0).then(|| value("_Cutoff", 0.5));
        m.transparent = blending >= 2.0;
        m.double_sided = value("_CullMode", 2.0) == 0.0;
        let has_outline = value("_OutlineWidthMode", 0.0) != 0.0;
        m.toon = Some(Toon {
            shade: color("_ShadeColor", 1.0),
            shade_texture: texture("_ShadeTexture"),
            edge: [shift, 1.0 + (shift - 1.0) * sharpness],
            outline: match has_outline {
                true => value("_OutlineWidth", 0.0) * CENTIMETER,
                false => 0.0,
            },
            outline_color: color("_OutlineColor", 0.0),
            outline_texture: texture("_OutlineWidthTexture"),
            rim: color("_RimColor", 0.0),
            rim_power: value("_RimFresnelPower", 1.0),
            sphere: texture("_SphereAdd"),
            sphere_multiplies: false,
        });
    }

    fn node(&self, json: &Json) -> Option<usize> {
        self.node_of.get(&index(json)?).copied()
    }

    /// `name` as the file has it, `leftUpperArm`.
    fn human_bone(&self, name: &str, node: &Json) -> Option<HumanBone> {
        let mut human = name.to_owned();
        human.get_mut(..1)?.make_ascii_uppercase();
        Some(HumanBone {
            human,
            bone: self.model.nodes[self.node(node)?].name.clone(),
            limit: None,
        })
    }

    fn read_vrm0(&mut self) {
        let vrm = &self.json["extensions"]["VRM"];
        let mut c = Character::default();
        for b in list(&vrm["humanoid"], "humanBones") {
            let name = b["bone"].as_str().unwrap_or("");
            c.bones.extend(self.human_bone(name, &b["node"]));
        }
        let view = unity_point(&vrm["firstPerson"]["firstPersonBoneOffset"]);
        c.view = Some(view).filter(|v| *v != [0.0; 3]);
        for g in list(&vrm["blendShapeMaster"], "blendShapeGroups") {
            let Some(face) = g["presetName"].as_str().and_then(face) else {
                continue;
            };
            let parts = list(g, "binds").iter().filter_map(|b| {
                let mesh = index(&b["mesh"])?;
                let ours = self.mesh_of.iter().find(|((m, _), _)| *m == mesh)?;
                Some(ShapeUse {
                    mesh: *ours.1,
                    shape: index(&b["index"])?,
                    weight: number(&b["weight"], 0.0) / 100.0,
                })
            });
            let parts = parts.collect();
            c.expressions.push(Expression { face, parts });
        }
        let swaying = &vrm["secondaryAnimation"];
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for g in list(swaying, "colliderGroups") {
            let first = c.colliders.len();
            if let Some(node) = self.node(&g["node"]) {
                let spheres = list(g, "colliders").iter().map(|s| Collider {
                    node,
                    center: unity_point(&s["offset"]),
                    tail: None,
                    radius: number(&s["radius"], 0.0),
                });
                c.colliders.extend(spheres);
            }
            groups.push((first..c.colliders.len()).collect());
        }
        for g in list(swaying, "boneGroups") {
            let settings = SpringSettings {
                stiffness: number(&g["stiffiness"], 1.0),
                gravity: number(&g["gravityPower"], 0.0),
                drag: number(&g["dragForce"], 0.4),
                radius: number(&g["hitRadius"], 0.0),
            };
            let colliders = members(&groups, list(g, "colliderGroups"));
            let roots = list(g, "bones").iter().filter_map(|b| self.node(b));
            c.springs
                .extend(roots.map(|root| settings.spring(root, colliders.clone())));
        }
        self.model.character = Some(c);
    }

    fn read_vrm1(&mut self) {
        let vrm = &self.json["extensions"]["VRMC_vrm"];
        let mut c = Character::default();
        let bones = vrm["humanoid"]["humanBones"].as_object();
        for (name, b) in bones.into_iter().flatten() {
            // Unity calls each of the thumb's bones like the next one in.
            let unity = match name.as_str() {
                "leftThumbProximal" => "leftThumbIntermediate",
                "leftThumbMetacarpal" => "leftThumbProximal",
                "rightThumbProximal" => "rightThumbIntermediate",
                "rightThumbMetacarpal" => "rightThumbProximal",
                n => n,
            };
            c.bones.extend(self.human_bone(unity, &b["node"]));
        }
        let view = &vrm["lookAt"]["offsetFromHeadBone"];
        c.view = (view.is_array()).then(|| self.point(numbers(view, [0.0; 3])));
        let presets = vrm["expressions"]["preset"].as_object();
        for (name, e) in presets.into_iter().flatten() {
            let Some(face) = face(name) else {
                continue;
            };
            let parts = list(e, "morphTargetBinds").iter().filter_map(|b| {
                Some(ShapeUse {
                    mesh: self.model.nodes[self.node(&b["node"])?].mesh?,
                    shape: index(&b["index"])?,
                    weight: number(&b["weight"], 0.0),
                })
            });
            let parts = parts.collect();
            c.expressions.push(Expression { face, parts });
        }
        self.read_springs1(&mut c);
        self.model.character = Some(c);
    }

    fn read_springs1(&self, c: &mut Character) {
        let springs = &self.json["extensions"]["VRMC_springBone"];
        // Groups count colliders by their place in the file's list; `None` for ones left out.
        let mut ours: Vec<Option<usize>> = Vec::new();
        for s in list(springs, "colliders") {
            let (sphere, capsule) = (&s["shape"]["sphere"], &s["shape"]["capsule"]);
            let shape = if capsule.is_object() { capsule } else { sphere };
            let point = |key: &str| self.point(numbers(&shape[key], [0.0; 3]));
            ours.push(self.node(&s["node"]).map(|node| {
                c.colliders.push(Collider {
                    node,
                    center: point("offset"),
                    tail: capsule.is_object().then(|| point("tail")),
                    radius: number(&shape["radius"], 0.0),
                });
                c.colliders.len() - 1
            }));
        }
        let groups = list(springs, "colliderGroups").iter().map(|g| {
            let listed = list(g, "colliders").iter();
            listed.filter_map(|i| *ours.get(index(i)?)?).collect()
        });
        let groups: Vec<Vec<usize>> = groups.collect();
        for s in list(springs, "springs") {
            let joints = list(s, "joints");
            let Some(root) = joints.first().and_then(|j| self.node(&j["node"])) else {
                continue;
            };
            let mean = |key: &str, or: f32| {
                let sum: f32 = joints.iter().map(|j| number(&j[key], or)).sum();
                sum / joints.len() as f32
            };
            let settings = SpringSettings {
                stiffness: mean("stiffness", 1.0),
                gravity: mean("gravityPower", 0.0),
                drag: mean("dragForce", 0.5),
                radius: mean("hitRadius", 0.0),
            };
            let colliders = members(&groups, list(s, "colliderGroups"));
            c.springs.push(settings.spring(root, colliders));
        }
    }
}

fn members(groups: &[Vec<usize>], used: &[Json]) -> Vec<usize> {
    let used = used.iter().filter_map(|g| groups.get(index(g)?));
    used.flatten().copied().collect()
}

/// The faces VRChat moves, by their VRM 0 and 1 names.
fn face(preset: &str) -> Option<Face> {
    Some(match preset.to_ascii_lowercase().as_str() {
        "a" | "aa" => Face::A,
        "i" | "ih" => Face::I,
        "u" | "ou" => Face::U,
        "e" | "ee" => Face::E,
        "o" | "oh" => Face::O,
        "blink" => Face::Blink,
        "lookup" => Face::LookUp,
        "lookdown" => Face::LookDown,
        _ => return None,
    })
}

/// A VRM spring's own numbers.
struct SpringSettings {
    /// 0–4.
    stiffness: f32,
    gravity: f32,
    /// 0–1.
    drag: f32,
    radius: f32,
}

impl SpringSettings {
    /// PhysBones move by other rules; this comes close in how fast hair settles and how far it
    /// hangs.
    fn spring(&self, root: usize, colliders: Vec<usize>) -> Spring {
        const STIFFEST: f32 = 4.0;
        Spring {
            root,
            pull: (0.1 + 0.4 * self.stiffness / STIFFEST).clamp(0.05, 1.0),
            momentum: (0.8 * (1.0 - self.drag)).clamp(0.0, 1.0),
            gravity: (self.gravity * 0.5).clamp(0.0, 1.0),
            radius: self.radius,
            colliders,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A triangle at x 0–1 with one shape and one bone, as a self-contained file.
    fn triangle(extensions: Json) -> Vec<u8> {
        let floats: [f32; 9 + 9] = [
            0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 2.0, // positions
            0.0, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, // shape
        ];
        let mut data: Vec<u8> = floats.iter().flat_map(|f| f.to_le_bytes()).collect();
        data.extend([0, 1, 2, 0]);
        let view = |offset: usize, size: usize| json!({"buffer": 0, "byteOffset": offset, "byteLength": size});
        let vec3 =
            |v: usize| json!({"bufferView": v, "componentType": 5126, "count": 3, "type": "VEC3"});
        let json = json!({
            "asset": {"version": "2.0"},
            "scenes": [{"nodes": [0]}],
            "nodes": [
                {"name": "Body", "mesh": 0, "translation": [1, 2, 3], "children": [1]},
                {"name": "Body", "rotation": [0, 0.6, 0, 0.8]},
            ],
            "meshes": [{"primitives": [{
                "attributes": {"POSITION": 0}, "indices": 2, "targets": [{"POSITION": 1}],
            }], "extras": {"targetNames": ["Smile"]}}],
            "accessors": [vec3(0), vec3(1),
                {"bufferView": 2, "componentType": 5121, "count": 3, "type": "SCALAR"}],
            "bufferViews": [view(0, 36), view(36, 36), view(72, 4)],
            "buffers": [{"byteLength": 76}],
            "extensions": extensions,
        });
        let mut json = json.to_string().into_bytes();
        json.resize(json.len().next_multiple_of(4), b' ');
        let total = 12 + 8 + json.len() + 8 + data.len();
        let mut out = b"glTF\x02\0\0\0".to_vec();
        out.extend((total as u32).to_le_bytes());
        for (kind, part) in [(b"JSON", &json), (b"BIN\0", &data)] {
            out.extend((part.len() as u32).to_le_bytes());
            out.extend(kind);
            out.extend(part);
        }
        out
    }

    #[test]
    fn meshes_come_out_mirrored() {
        let m = read(&triangle(json!({})), &|_| None).unwrap();
        let names: Vec<&str> = m.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["", "Body", "Body 1"]);
        assert_eq!(m.nodes[1].local.position, [-1.0, 2.0, 3.0]);
        assert_eq!(m.nodes[2].local.rotation, [0.0, -0.6, 0.0, 0.8]);
        let g = &m.meshes[0];
        assert_eq!(g.positions[1], [-1.0, 0.0, 0.0]);
        let points: Vec<u32> = g.corners.iter().map(|c| c.point).collect();
        assert_eq!(points, [0, 2, 1]);
        assert_eq!(g.shapes[0].name, "Smile");
        assert_eq!(g.shapes[0].frames[0].offsets, [(1, [0.0, 0.5, 0.0])]);
    }

    #[test]
    fn vrm0_characters_turn_around() {
        let vrm = json!({"VRM": {
            "humanoid": {"humanBones": [{"bone": "hips", "node": 1}]},
            "blendShapeMaster": {"blendShapeGroups": [
                {"presetName": "blink", "binds": [{"mesh": 0, "index": 0, "weight": 50}]},
            ]},
            "secondaryAnimation": {
                "boneGroups": [{"bones": [1], "dragForce": 1, "colliderGroups": [0]}],
                "colliderGroups": [{"node": 0, "colliders": [
                    {"offset": {"x": 1, "y": 2, "z": 3}, "radius": 0.5},
                ]}],
            },
        }});
        let m = read(&triangle(vrm), &|_| None).unwrap();
        assert_eq!(m.meshes[0].positions[2], [0.0, 1.0, -2.0]);
        let c = m.character.unwrap();
        assert_eq!((&*c.bones[0].human, &*c.bones[0].bone), ("Hips", "Body 1"));
        assert_eq!(c.expressions[0].face, Face::Blink);
        assert_eq!(c.expressions[0].parts[0].weight, 0.5);
        assert_eq!((c.springs[0].root, &*c.springs[0].colliders), (2, &[0][..]));
        assert_eq!(c.colliders[0].center, [1.0, 2.0, 3.0]);
    }

    #[test]
    fn data_uris_are_decoded() {
        let none = |_: &str| None;
        assert_eq!(load("data:x;base64,SGVsbG8=", &none).unwrap(), b"Hello");
        let echo = |f: &str| Some(f.as_bytes().to_vec());
        assert_eq!(load("a%20b.png", &echo).unwrap(), b"a b.png");
    }

    #[test]
    fn damaged_files_are_refused() {
        let mut file = triangle(json!({}));
        file.truncate(file.len() - 8);
        assert!(read(&file, &|_| None).is_err());
    }
}
