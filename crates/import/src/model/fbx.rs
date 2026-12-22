//! FBX files.

use std::collections::HashMap;

use super::settings::Settings;
use super::{
    Corner, Face, Frame, Geometry, Material, Model, Node, Shape, Skin, Texture, TextureRef,
    Transform,
};
use crate::math::{Vec3, normalize};

/// Reads an FBX file (binary or text).
pub fn read(data: &[u8], settings: &Settings) -> Result<Model, String> {
    let options = ufbx::LoadOpts {
        target_axes: ufbx::CoordinateAxes::right_handed_y_up(),
        space_conversion: ufbx::SpaceConversion::AdjustTransforms,
        geometry_transform_handling: ufbx::GeometryTransformHandling::ModifyGeometry,
        node_depth_limit: MAX_DEPTH,
        ..Default::default()
    };
    let scene = ufbx::load_memory(data, options).map_err(|e| format!("FBX: {}", e.description))?;
    let unit = scene.settings.unit_meters as f32;
    let file_scale = match (settings.file_scale, settings.file_units) {
        (true, _) => unit,
        (false, true) => 1.0,
        (false, false) => unit * 100.0,
    };
    let current = current_take(data);
    let mut takes = scene.anim_stacks.iter();
    let take = takes.find(|t| current == Some(t.element.name.as_bytes()));
    let mut reader = Reader {
        scene: &scene,
        take: take.or(scene.anim_stacks.first()).map(|t| &**t),
        settings,
        scale: file_scale * settings.global_scale,
        model: Model::default(),
        node_of: HashMap::new(),
        mesh_of: HashMap::new(),
    };
    reader.read();
    Ok(reader.model)
}

const MAX_DEPTH: u32 = 512;

/// The name of the take the file was saved with, which ufbx does not report.
fn current_take(data: &[u8]) -> Option<&[u8]> {
    const PROPERTY: &[u8] = b"ActiveAnimStackName";
    let at = data.windows(PROPERTY.len()).position(|w| w == PROPERTY)?;
    let mut rest = &data[at + PROPERTY.len()..];
    if rest.first() == Some(&b'"') {
        // `P: "ActiveAnimStackName", "KString", "", "", "name"`
        return rest.split(|b| *b == b'"').nth(8);
    }
    let mut value = None;
    for _type_label_flags_value in 0..4 {
        let (tag, after) = rest.split_first_chunk::<5>()?;
        let [b'S', length @ ..] = tag else {
            return None;
        };
        let (string, after) = after.split_at_checked(u32::from_le_bytes(*length) as usize)?;
        value = Some(string);
        rest = after;
    }
    value
}

struct Reader<'a> {
    scene: &'a ufbx::Scene,
    /// The animation the file was saved with.
    take: Option<&'a ufbx::AnimStack>,
    settings: &'a Settings,
    scale: f32,
    model: Model,
    /// Our node for each of the file's, by element ID.
    node_of: HashMap<u32, usize>,
    /// Our mesh for each of the file's, by element ID, and the materials its submeshes use.
    mesh_of: HashMap<u32, (usize, Vec<usize>)>,
}

impl Reader<'_> {
    fn read(&mut self) {
        let root = &*self.scene.root_node;
        let only =
            (!self.settings.keep_hierarchy && root.children.len() == 1).then(|| &root.children[0]);
        self.add_node(only.unwrap_or(root), None);
        self.node_of.insert(root.element.element_id, 0);
        self.read_materials();
        self.read_meshes();
    }

    fn add_node(&mut self, node: &ufbx::Node, parent: Option<usize>) {
        // Unity leaves the nodes where the file's current take starts.
        let t = match self.take {
            Some(take) if !node.is_root => ufbx::evaluate_transform(&take.anim, node, 0.0),
            _ => node.local_transform,
        };
        let index = self.model.nodes.len();
        let r = t.rotation;
        self.model.nodes.push(Node {
            local: Transform {
                position: self.point(t.translation),
                rotation: [r.x as f32, -r.y as f32, -r.z as f32, r.w as f32],
                scale: [t.scale.x, t.scale.y, t.scale.z].map(|v| v as f32),
            },
            visible: node.visible || !self.settings.visibility,
            ..Node::new(node.element.name.to_string(), parent)
        });
        if let Some(p) = parent {
            self.model.nodes[p].children.push(index);
        }
        self.node_of.insert(node.element.element_id, index);
        let mut children: Vec<&ufbx::Node> = node.children.iter().map(|n| &**n).collect();
        if self.settings.sort_nodes {
            children.sort_by_cached_key(|n| n.element.name.to_lowercase());
        }
        for c in children {
            self.add_node(c, Some(index));
        }
    }

    fn point(&self, v: ufbx::Vec3) -> Vec3 {
        let [x, y, z] = [v.x, v.y, v.z].map(|c| c as f32 * self.scale);
        [-x, y, z]
    }

    fn read_materials(&mut self) {
        let mut textures = HashMap::new();
        for m in &self.scene.materials {
            let maps = &m.fbx;
            let color = |map: &ufbx::MaterialMap, factor: &ufbx::MaterialMap| -> Vec3 {
                let f = if factor.has_value {
                    factor.value_vec4.x
                } else {
                    1.0
                };
                let v = map.value_vec4;
                [v.x, v.y, v.z].map(|c| (c * f) as f32)
            };
            let [r, g, b] = color(&maps.diffuse_color, &maps.diffuse_factor);
            let opacity = &m.pbr.opacity;
            let alpha = if opacity.has_value {
                opacity.value_vec4.x as f32
            } else {
                1.0
            };
            let model = &mut self.model;
            let mut texture = |map: &ufbx::MaterialMap| {
                let t = map.texture.as_deref()?;
                let stored = textures
                    .entry(t.element.element_id)
                    .or_insert_with(|| read_texture(t, &mut model.textures));
                stored.clone()
            };
            let normal = texture(&maps.normal_map).or_else(|| texture(&maps.bump));
            let material = Material {
                name: m.element.name.to_string(),
                color: [r, g, b, alpha],
                emission: color(&maps.emission_color, &maps.emission_factor),
                main_texture: texture(&maps.diffuse_color),
                normal_texture: normal,
                emission_texture: texture(&maps.emission_color),
                cutoff: None,
                transparent: alpha < 1.0,
                double_sided: false,
                toon: None,
            };
            self.model.materials.push(material);
        }
    }

    fn read_meshes(&mut self) {
        let scene = self.scene;
        for node in &scene.nodes {
            let Some(mesh) = node.mesh.as_deref() else {
                continue;
            };
            if mesh.num_faces == 0 {
                continue;
            }
            let id = mesh.element.element_id;
            if !self.mesh_of.contains_key(&id) {
                let (geometry, slots) = self.read_mesh(node, mesh);
                self.mesh_of.insert(id, (self.model.meshes.len(), slots));
                self.model.meshes.push(geometry);
            }
            let (index, slots) = &self.mesh_of[&id];
            let to = &mut self.model.nodes[self.node_of[&node.element.element_id]];
            to.mesh = Some(*index);
            to.materials = slots
                .iter()
                .map(|&s| {
                    let m = node.materials.get(s)?;
                    Some(m.element.typed_id as usize)
                })
                .collect();
        }
    }

    /// The mesh, and which of the node's materials each submesh uses.
    fn read_mesh(&mut self, node: &ufbx::Node, mesh: &ufbx::Mesh) -> (Geometry, Vec<usize>) {
        let mut submesh_of: Vec<Option<u32>> = vec![None; node.materials.len().max(1)];
        let material_of = |face: usize| {
            let m = mesh.face_material.get(face).map_or(0, |m| *m as usize);
            m.min(submesh_of.len() - 1)
        };
        let materials: Vec<usize> = (0..mesh.num_faces).map(material_of).collect();
        for &m in &materials {
            submesh_of[m] = Some(0);
        }
        let mut slots = Vec::new();
        for (m, submesh) in submesh_of.iter_mut().enumerate() {
            if let Some(s) = submesh {
                *s = slots.len() as u32;
                slots.push(m);
            }
        }
        let faces = mesh
            .faces
            .iter()
            .zip(materials)
            .enumerate()
            .map(|(i, (f, m))| Face {
                first: f.index_begin,
                count: f.num_indices,
                submesh: submesh_of[m].unwrap_or_default(),
                smoothing: match (mesh.face_smoothing_mask.get(i), mesh.face_smoothing.get(i)) {
                    (Some(mask), _) => *mask,
                    (None, Some(smooth)) => u32::from(*smooth),
                    (None, None) => 1,
                },
            });
        let uv_count = mesh.uv_sets.len().min(4);
        let has_colors = mesh.vertex_color.exists;
        let has_normals = mesh.vertex_normal.exists;
        // Mirroring turns polygons inside out: walk them backwards from their first corner.
        let mut order: Vec<usize> = (0..mesh.num_indices).collect();
        for f in &mesh.faces {
            let first = f.index_begin as usize;
            order[first..first + f.num_indices as usize][1..].reverse();
        }
        let corners = order.into_iter().map(|i| {
            let mut c = Corner {
                point: mesh.vertex_indices[i],
                ..Corner::default()
            };
            if has_normals {
                let n = mesh.vertex_normal.values[mesh.vertex_normal.indices[i] as usize];
                c.normal = normalize([-n.x as f32, n.y as f32, n.z as f32]);
            }
            for (to, set) in c.uvs.iter_mut().zip(&mesh.uv_sets) {
                let uv = set.vertex_uv.values[set.vertex_uv.indices[i] as usize];
                *to = [uv.x as f32, uv.y as f32];
            }
            if has_colors {
                let v = mesh.vertex_color.values[mesh.vertex_color.indices[i] as usize];
                c.color = [v.x, v.y, v.z, v.w].map(|v| v as f32);
            }
            c
        });
        let mut g = Geometry {
            name: node.element.name.to_string(),
            positions: mesh.vertices.iter().map(|v| self.point(*v)).collect(),
            corners: corners.collect(),
            faces: faces.collect(),
            uv_count,
            has_colors,
            has_normals,
            submeshes: slots.len(),
            skin: None,
            shapes: Vec::new(),
        };
        g.skin = mesh
            .skin_deformers
            .first()
            .and_then(|s| self.read_skin(s, mesh));
        if self.settings.blend_shapes {
            g.shapes = mesh
                .blend_deformers
                .iter()
                .flat_map(|d| &d.channels)
                .map(|c| self.read_shape(c))
                .collect();
        }
        (g, slots)
    }

    fn read_skin(&self, skin: &ufbx::SkinDeformer, mesh: &ufbx::Mesh) -> Option<Skin> {
        let mut out = Skin {
            weights: vec![Vec::new(); mesh.num_vertices],
            ..Skin::default()
        };
        for c in &skin.clusters {
            let Some(&bone) = c
                .bone_node
                .as_deref()
                .and_then(|b| self.node_of.get(&b.element.element_id))
            else {
                continue;
            };
            let index = out.bones.len() as u32;
            out.bones.push(bone);
            out.bind_poses.push(self.bind_pose(&c.geometry_to_bone));
            for (v, w) in c.vertices.iter().zip(&c.weights) {
                if let Some(to) = out.weights.get_mut(*v as usize) {
                    to.push((index, *w as f32));
                }
            }
        }
        (!out.bones.is_empty()).then_some(out)
    }

    /// Mirrors X and brings the translation to meters.
    fn bind_pose(&self, m: &ufbx::Matrix) -> [f32; 16] {
        let s = self.scale as f64;
        [
            m.m00,
            -m.m01,
            -m.m02,
            -m.m03 * s,
            -m.m10,
            m.m11,
            m.m12,
            m.m13 * s,
            -m.m20,
            m.m21,
            m.m22,
            m.m23 * s,
            0.0,
            0.0,
            0.0,
            1.0,
        ]
        .map(|v| v as f32)
    }

    fn read_shape(&self, channel: &ufbx::BlendChannel) -> Shape {
        let frames = channel.keyframes.iter().map(|k| {
            let s = &k.shape;
            let has_normals = s
                .normal_offsets
                .iter()
                .any(|n| n.x != 0.0 || n.y != 0.0 || n.z != 0.0);
            let normals = s.normal_offsets.iter().filter(|_| has_normals);
            Frame {
                weight: (k.target_weight * 100.0) as f32,
                offsets: s
                    .offset_vertices
                    .iter()
                    .zip(&s.position_offsets)
                    .map(|(v, d)| (*v, self.point(*d)))
                    .collect(),
                normals: normals
                    .map(|n| [-n.x as f32, n.y as f32, n.z as f32])
                    .collect(),
            }
        });
        Shape {
            name: channel.element.name.to_string(),
            frames: frames.collect(),
        }
    }
}

fn read_texture(t: &ufbx::Texture, stored: &mut Vec<Texture>) -> Option<TextureRef> {
    let path = [&t.relative_filename, &t.filename, &t.absolute_filename]
        .into_iter()
        .find(|p| !p.is_empty())?;
    let file = path.rsplit(['/', '\\']).next()?;
    let content = match t.video.as_deref() {
        Some(v) if t.content.is_empty() => &v.content,
        _ => &t.content,
    };
    if content.is_empty() {
        return Some(TextureRef::File(file.into()));
    }
    let (name, extension) = file.rsplit_once('.').unwrap_or((file, "png"));
    stored.push(Texture {
        name: name.into(),
        extension: extension.to_lowercase(),
        data: content.to_vec(),
    });
    Some(TextureRef::Embedded(stored.len() - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_current_take() {
        let text = br#"P: "ActiveAnimStackName", "KString", "", "", "Walk""#;
        assert_eq!(current_take(text), Some(&b"Walk"[..]));
        let mut binary = b"S\x13\0\0\0ActiveAnimStackName".to_vec();
        for s in ["KString", "", "", "Run"] {
            binary.push(b'S');
            binary.extend((s.len() as u32).to_le_bytes());
            binary.extend(s.as_bytes());
        }
        assert_eq!(current_take(&binary), Some(&b"Run"[..]));
        assert_eq!(current_take(&binary[..40]), None);
    }
}
