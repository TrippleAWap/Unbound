//! Meshes that pack smaller: normals, tangents, UVs and blend shapes in whole steps, far finer than
//! can be seen. The last digits of a float are noise that hardly packs. Vertices stay exactly where
//! they are: moving one by even a hundredth of a millimeter changes pixels at edges.

use unity_assets::mesh::{ChannelInfo, channel, parse_channels, stream_layout};
use unity_assets::value::Value;

/// A mesh is this many steps of a blend shape large. For an avatar one is about a hundredth of a
/// millimeter.
const OFFSET_STEPS: f32 = (1 << 17) as f32;
/// Of a normal's or tangent's length; a third of a tenth of a degree.
const DIRECTION_STEP: f32 = 1.0 / (1 << 11) as f32;
/// A sixteenth of a texel of a 4096 texture.
const UV_STEP: f32 = 1.0 / (1 << 16) as f32;
/// UV sets that place textures. What scripts put in others can be anything.
const UV_SETS: usize = 2;

const FLOAT: u8 = 0;

pub(super) fn shrink(mesh: &mut Value) -> Result<bool, String> {
    let text = |e: unity_assets::Error| e.to_string();
    let Some(vertices) = mesh.get("m_VertexData") else {
        return Ok(false);
    };
    let count = vertices.get("m_VertexCount").and_then(Value::as_u64);
    let count = count.unwrap_or_default() as usize;
    let channels = parse_channels(vertices).map_err(text)?;
    let streams = stream_layout(&channels, count).map_err(text)?;
    let data = mesh.get_mut("m_VertexData");
    let Some(Value::Bytes(data)) = data.and_then(|v| v.get_mut("m_DataSize")) else {
        return Ok(false);
    };
    if count == 0 || data.is_empty() {
        return Ok(false);
    }
    let mut each = |channel: usize, change: &mut dyn FnMut(f32) -> f32| {
        let Some(c) = channels.get(channel).filter(|c| is_float(c)) else {
            return;
        };
        let (start, stride) = streams[usize::from(c.stream)];
        for vertex in 0..count {
            let at = start + vertex * stride + usize::from(c.offset);
            let floats = data.get_mut(at..at + usize::from(c.dimension) * 4);
            for float in floats.unwrap_or_default().as_chunks_mut::<4>().0 {
                *float = change(f32::from_le_bytes(*float)).to_le_bytes();
            }
        }
    };
    let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
    each(channel::VERTEX, &mut |v| {
        (low, high) = (low.min(v), high.max(v));
        v
    });
    let size = high - low;
    if !size.is_finite() || size <= 0.0 {
        return Ok(false);
    }
    // A power of two, so that whole steps are floats that end in zeros.
    let offset_step = (size / OFFSET_STEPS).log2().floor().exp2();
    for channel in [channel::NORMAL, channel::TANGENT] {
        each(channel, &mut |v| in_steps(v, DIRECTION_STEP));
    }
    for uv in 0..UV_SETS {
        each(channel::TEXCOORD0 + uv, &mut |v| in_steps(v, UV_STEP));
    }
    if let Some(shapes) = mesh.get_mut("m_Shapes") {
        shrink_shapes(shapes, offset_step)?;
    }
    crate::mesh::update_bones_aabb(mesh)?;
    Ok(true)
}

fn is_float(c: &ChannelInfo) -> bool {
    c.format == FLOAT && c.dimension > 0
}

fn in_steps(v: f32, step: f32) -> f32 {
    let rounded = (v / step).round() * step;
    // One that is too large for whole steps, or not a number, stays. Adding 0 makes -0 a 0.
    if rounded.is_finite() {
        rounded + 0.0
    } else {
        v
    }
}

/// Blend shapes in whole steps, without the vertices that then stay where they are.
fn shrink_shapes(shapes: &mut Value, offset_step: f32) -> Result<(), String> {
    let Some(Value::Array(vertices)) = shapes.get_mut("vertices") else {
        return Ok(());
    };
    let mut stays = Vec::with_capacity(vertices.len());
    for vertex in vertices.iter_mut() {
        let mut moves = false;
        for (field, step) in [
            ("vertex", offset_step),
            ("normal", DIRECTION_STEP),
            ("tangent", DIRECTION_STEP),
        ] {
            let Some(Value::Object(delta)) = vertex.get_mut(field) else {
                continue;
            };
            for (_, v) in &mut delta.fields {
                if let Value::Float(v) = v {
                    *v = in_steps(*v, step);
                    moves |= *v != 0.0;
                }
            }
        }
        stays.push(moves);
    }
    // How many of the vertices before each stay.
    let mut before = vec![0; stays.len() + 1];
    for (i, stay) in stays.iter().enumerate() {
        before[i + 1] = before[i] + u64::from(*stay);
    }
    let mut stay = stays.into_iter();
    vertices.retain(|_| stay.next().unwrap_or(true));
    let Some(Value::Array(frames)) = shapes.get_mut("shapes") else {
        return Ok(());
    };
    for frame in frames {
        let int = |field: &str| frame.get(field).and_then(Value::as_u64).unwrap_or_default();
        let (first, count) = (int("firstVertex") as usize, int("vertexCount") as usize);
        let kept = |at: usize| before[at.min(before.len() - 1)];
        let (start, end) = (kept(first), kept(first + count));
        for (field, v) in [("firstVertex", start), ("vertexCount", end - start)] {
            frame
                .set(field, Value::UInt(v))
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use unity_assets::write::default_value;

    use crate::assetbundle::class;
    use crate::typetrees::TypeTrees;

    #[test]
    fn steps_are_exact_and_keep_what_has_none() {
        assert_eq!(in_steps(0.300_01, 0.25), 0.25);
        assert_eq!(in_steps(-0.01, 0.25).to_bits(), 0.0f32.to_bits());
        assert_eq!(in_steps(f32::MAX, 1e-3), f32::MAX);
        assert!(in_steps(f32::NAN, 0.25).is_nan());
    }

    #[test]
    fn shapes_lose_vertices_that_stay() {
        let trees = TypeTrees::unity_2022_3_22f1();
        let tree = trees.class(class::MESH).unwrap();
        let mut mesh = default_value(tree);
        let shapes = mesh.get_mut("m_Shapes").unwrap();
        let object = |fields: Vec<(&str, Value)>| {
            Value::Object(unity_assets::value::Object {
                type_name: String::new().into(),
                fields: fields.into_iter().map(|(k, v)| (k.into(), v)).collect(),
            })
        };
        let vector = |x: f32| {
            object(vec![
                ("x", Value::Float(x)),
                ("y", Value::Float(0.0)),
                ("z", Value::Float(0.0)),
            ])
        };
        let vertex = |x: f32, index: u64| {
            object(vec![
                ("vertex", vector(x)),
                ("normal", vector(0.0)),
                ("tangent", vector(0.0)),
                ("index", Value::UInt(index)),
            ])
        };
        let frame = |first: u64, count: u64| {
            object(vec![
                ("firstVertex", Value::UInt(first)),
                ("vertexCount", Value::UInt(count)),
            ])
        };
        let vertices = [(0.01, 0), (1.0, 1), (0.02, 2), (2.01, 3), (0.0, 4)];
        let vertices = vertices.map(|(x, i)| vertex(x, i)).to_vec();
        shapes.set("vertices", Value::Array(vertices)).unwrap();
        let frames = vec![frame(0, 2), frame(2, 1), frame(3, 2)];
        shapes.set("shapes", Value::Array(frames)).unwrap();

        shrink_shapes(shapes, 0.25).unwrap();

        let list = |field: &str| match shapes.get(field) {
            Some(Value::Array(items)) => items.clone(),
            _ => panic!("no {field}"),
        };
        let int = |v: &Value, field: &str| v.get(field).and_then(Value::as_u64).unwrap();
        let left: Vec<u64> = list("vertices").iter().map(|v| int(v, "index")).collect();
        assert_eq!(left, [1, 3]);
        let ranges = list("shapes");
        let ranges = ranges
            .iter()
            .map(|f| (int(f, "firstVertex"), int(f, "vertexCount")));
        assert_eq!(ranges.collect::<Vec<_>>(), [(0, 1), (1, 0), (1, 1)]);
    }
}
