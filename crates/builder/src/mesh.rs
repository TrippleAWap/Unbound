//! Mesh data Unity derives at build time.

use unity_assets::mesh::Mesh;

/// A bind-space bounding box: `(min, max)`; a bone no vertex uses is `(+inf, −inf)`.
pub type Aabb = ([f32; 3], [f32; 3]);

/// `m_BonesAABB`: each bone's bounds in its bind space, as the 2022.3 editor computes them
/// when it serializes a skinned mesh (`Mesh::UpdateCachedBonesBounds` →
/// `CalculateBoneBindPoseBounds`):
///
/// - Every vertex gets a box: its position, grown per axis by the position plus each blend
///   shape delta that targets it (all frames, at full weight).
/// - A bone's vertices are those with a weight > 0 for it. The box's min and max corners
///   (only those two points) go through the bone's bind pose, and the bone's bounds grow to
///   take them.
///
/// The bind pose product is `((y·m01 + x·m00) + z·m02) + m03` per row, Unity's order, so the
/// results are bit-identical.
pub fn bones_aabb(m: &Mesh) -> Vec<Aabb> {
    let mut lo = m.positions.clone();
    let mut hi = m.positions.clone();
    for d in &m.blend_shapes.vertices {
        let i = d.index as usize;
        let Some(&p) = m.positions.get(i) else {
            continue;
        };
        for k in 0..3 {
            let v = p[k] + d.vertex[k];
            if v < lo[i][k] {
                lo[i][k] = v;
            }
            if v > hi[i][k] {
                hi[i][k] = v;
            }
        }
    }
    let n = m.bind_poses.len();
    let mut out = vec![([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]); n];
    let xf = |b: &[f32; 16], p: [f32; 3]| -> [f32; 3] {
        std::array::from_fn(|r| {
            p[1] * b[r * 4 + 1] + p[0] * b[r * 4] + p[2] * b[r * 4 + 2] + b[r * 4 + 3]
        })
    };
    for (i, w) in m.bone_weights.iter().enumerate() {
        for j in 0..4 {
            let b = w.indices[j] as usize;
            if w.weights[j] > 0.0 && b < n {
                for p in [xf(&m.bind_poses[b], lo[i]), xf(&m.bind_poses[b], hi[i])] {
                    let (bl, bh) = &mut out[b];
                    for k in 0..3 {
                        if p[k] < bl[k] {
                            bl[k] = p[k];
                        }
                        if p[k] > bh[k] {
                            bh[k] = p[k];
                        }
                    }
                }
            }
        }
    }
    out
}

/// Replaces a Mesh value's `m_BonesAABB` with [`bones_aabb`] (skinned meshes only).
pub fn update_bones_aabb(v: &mut unity_assets::value::Value) -> Result<(), String> {
    use unity_assets::value::{Object, Value};
    let m = Mesh::from_value(v, unity_assets::reader::Endian::Little, None)
        .map_err(|e| format!("mesh: {e}"))?;
    if m.bind_poses.is_empty() {
        return Ok(());
    }
    let v3 = |p: [f32; 3]| {
        Value::Object(Object {
            type_name: "Vector3f".into(),
            fields: vec![
                ("x".into(), Value::Float(p[0])),
                ("y".into(), Value::Float(p[1])),
                ("z".into(), Value::Float(p[2])),
            ],
        })
    };
    let boxes = bones_aabb(&m)
        .into_iter()
        .map(|(lo, hi)| {
            Value::Object(Object {
                type_name: "MinMaxAABB".into(),
                fields: vec![("m_Min".into(), v3(lo)), ("m_Max".into(), v3(hi))],
            })
        })
        .collect();
    v.set("m_BonesAABB", Value::Array(boxes))
        .map_err(|e| format!("m_BonesAABB: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use unity_assets::mesh::{BlendShapeVertex, BoneWeights4};

    #[test]
    fn bounds_follow_unity_rules() {
        let id = |t: [f32; 3]| -> [f32; 16] {
            [
                1.0, 0.0, 0.0, t[0], 0.0, 1.0, 0.0, t[1], 0.0, 0.0, 1.0, t[2], 0.0, 0.0, 0.0, 1.0,
            ]
        };
        let w = |b: u32, wt: f32| BoneWeights4 {
            weights: [wt, 0.0, 0.0, 0.0],
            indices: [b, 2, 0, 0],
        };
        let mut m = Mesh {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 2.0, 3.0]],
            bone_weights: vec![w(0, 1.0), w(1, 1.0)],
            // Bone 2 appears only with weight 0: no vertices.
            bind_poses: vec![id([0.0; 3]), id([10.0, 0.0, 0.0]), id([0.0; 3])],
            ..Mesh::default()
        };
        // Two shapes moving vertex 0 along different axes: its box spans both, and only the
        // box's two corners are taken (here they are the box's min and max anyway).
        for d in [[1.0, 0.0, 0.0], [0.0, -2.0, 0.0]] {
            m.blend_shapes.vertices.push(BlendShapeVertex {
                vertex: d,
                normal: [0.0; 3],
                tangent: [0.0; 3],
                index: 0,
            });
        }
        let b = bones_aabb(&m);
        assert_eq!(b[0], ([0.0, -2.0, 0.0], [1.0, 0.0, 0.0]));
        assert_eq!(b[1], ([11.0, 2.0, 3.0], [11.0, 2.0, 3.0]));
        assert_eq!(b[2], ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]));
    }
}
