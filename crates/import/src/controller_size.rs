//! `AnimatorController.m_ControllerSize`: the bytes the player reserves for the
//! `ControllerConstant` before reading it, which is what `BlobWrite` writes for the in-memory
//! layout (`AnimatorController::BuildAsset`, editor `0x142996860`: `BlobWrite` with target
//! platform -2, whose `OffsetPtr`s carry a cached pointer next to the offset).
//!
//! The constant is laid out as C++ structs on x86-64: a `vector` field is a `u32` count and an
//! `OffsetPtr`, an `OffsetPtr` is 16 bytes, structs are padded to their alignment. Pointed-to
//! data is appended depth first, in field order, each block aligned to its element type;
//! empty arrays and unused pointers ([`is_null`]) allocate nothing.

use unity_assets::value::Value;

const PTR: (usize, usize) = (16, 8);

/// Size and alignment of a value stored inline.
fn layout(v: &Value) -> (usize, usize) {
    match v {
        Value::Bool(_) => (1, 1),
        Value::Int(_) | Value::UInt(_) | Value::Float(_) => (4, 4),
        Value::Double(_) => (8, 8),
        Value::Array(_) | Value::Bytes(_) | Value::Map(_) | Value::String(_) => (24, 8),
        Value::Object(o) if o.type_name == "OffsetPtr" => PTR,
        Value::Object(o) => {
            let (mut size, mut align) = (0usize, 1usize);
            for (_, f) in &o.fields {
                // A vector member is a u32 count, then an OffsetPtr.
                let parts: &[(usize, usize)] = match f {
                    Value::Array(_) | Value::Bytes(_) | Value::Map(_) | Value::String(_) => {
                        &[(4, 4), PTR]
                    }
                    _ => &[layout(f)],
                };
                for &(s, a) in parts {
                    size = size.next_multiple_of(a) + s;
                    align = align.max(a);
                }
            }
            (size.next_multiple_of(align), align)
        }
    }
}

/// Pointers the in-memory constant leaves null: the skeleton mask of a layer without one, and
/// the blend data of a clip node or of another blend type than the node's.
fn is_null(parent: &Value, name: &str, data: &Value) -> bool {
    let uint = |f: &str| match parent.get(f) {
        Some(&Value::UInt(x)) => x,
        _ => 0,
    };
    let tree_of = |types: &[u64]| {
        uint("m_ClipID") == u64::from(u32::MAX) && types.contains(&uint("m_BlendType"))
    };
    match name {
        "m_SkeletonMask" => matches!(data.get("m_Data"), Some(Value::Array(a)) if a.is_empty()),
        "m_Blend1dData" => !tree_of(&[0]),
        "m_Blend2dData" => !tree_of(&[1, 2, 3]),
        "m_BlendDirectData" => !tree_of(&[4]),
        _ => false,
    }
}

/// Appends a block of `items` (one element type) and what they point to.
fn block(size: &mut usize, items: &[&Value]) {
    let Some(first) = items.first() else { return };
    let (s, a) = layout(first);
    *size = size.next_multiple_of(a) + s * items.len();
    for v in items {
        pointees(size, v);
    }
}

/// Appends what `v` (stored inline) points to.
fn pointees(size: &mut usize, v: &Value) {
    match v {
        Value::Array(items) => block(size, &items.iter().collect::<Vec<_>>()),
        Value::Object(o) if o.type_name == "OffsetPtr" => {
            if let Some(d) = v.get("data") {
                block(size, &[d]);
            }
        }
        Value::Object(o) => {
            for (name, f) in &o.fields {
                if let Value::Object(p) = f
                    && p.type_name == "OffsetPtr"
                    && let Some(d) = f.get("data")
                {
                    if !is_null(v, name, d) {
                        block(size, &[d]);
                    }
                    continue;
                }
                pointees(size, f);
            }
        }
        _ => {}
    }
}

/// `m_ControllerSize` of a compiled `ControllerConstant`.
pub fn size(constant: &Value) -> u32 {
    let mut size = 0usize;
    block(&mut size, &[constant]);
    size as u32
}
