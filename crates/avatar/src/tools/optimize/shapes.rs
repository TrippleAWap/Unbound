//! Blend shapes that nothing moves: their weights go into the mesh.

use unity_assets::mesh::{BlendShapeData, Mesh, apply_blend_shapes};

const FULL_WEIGHT: f32 = 100.0;

/// The mesh and its weights without the shapes that `is_used` turns down by index and name. `None`
/// if it uses all.
pub(super) fn without_unused(
    mesh: &Mesh,
    weights: &[f32],
    is_used: &dyn Fn(usize, &str) -> bool,
) -> Option<(Mesh, Vec<f32>)> {
    let channels = &mesh.blend_shapes.channels;
    let numbered = channels.iter().enumerate();
    let used: Vec<bool> = numbered.map(|(i, c)| is_used(i, &c.name)).collect();
    if !used.contains(&false) {
        return None;
    }
    let still = weights.iter().zip(&used);
    let still: Vec<f32> = still
        .map(|(w, used)| if *used { 0.0 } else { *w })
        .collect();
    let mut out = Mesh {
        blend_shapes: BlendShapeData::default(),
        ..mesh.clone()
    };
    apply_blend_shapes(
        mesh,
        &still,
        &mut out.positions,
        &mut out.normals,
        &mut out.tangents,
    );
    let kept = channels.iter().zip(&used).filter(|(_, used)| **used);
    for (channel, _) in kept {
        let mut channel = channel.clone();
        let first = channel.frame_index.max(0) as usize;
        channel.frame_index = out.blend_shapes.shapes.len() as i32;
        for f in first..first + channel.frame_count.max(0) as usize {
            append_frame(&mut out.blend_shapes, &mesh.blend_shapes, f, 0);
        }
        out.blend_shapes.channels.push(channel);
    }
    let kept = weights.iter().zip(&used).filter(|(_, used)| **used);
    Some((out, kept.map(|(w, _)| *w).collect()))
}

/// Copies a frame, whose vertices are now `offset` further on.
pub(super) fn append_frame(
    to: &mut BlendShapeData,
    from: &BlendShapeData,
    frame: usize,
    offset: u32,
) {
    let mut shape = from.shapes[frame];
    let deltas = &from.vertices[shape.first_vertex as usize..][..shape.vertex_count as usize];
    shape.first_vertex = to.vertices.len() as u32;
    to.vertices.extend(deltas.iter().map(|d| {
        let mut d = *d;
        d.index += offset;
        d
    }));
    to.shapes.push(shape);
    to.full_weights.push(full_weight(from, frame));
}

/// The weight at which a frame is fully there.
pub(super) fn full_weight(shapes: &BlendShapeData, frame: usize) -> f32 {
    shapes
        .full_weights
        .get(frame)
        .copied()
        .unwrap_or(FULL_WEIGHT)
}
