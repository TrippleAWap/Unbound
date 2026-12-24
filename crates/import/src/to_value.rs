//! Unity YAML objects → [`Value`] trees, typed by the class's type tree, so the same decoders
//! (meshes, materials, renderers) and the bundle writer work on imported assets.
//!
//! Unity's YAML differs from a type-tree dump in a few ways handled here:
//! - Arrays of numbers are often one hex string of their little-endian bytes
//!   (`m_IndexBuffer`, `_typelessdata`, `m_BoneNameHashes`).
//! - PPtrs are `{fileID, guid, type}`; the guid is turned into a file index by the caller
//!   (`m_FileID`), `fileID` becomes `m_PathID`.
//! - Maps are written as block mappings (`stringTagMap`), as lists of one-key mappings
//!   (`m_TexEnvs: - _MainTex: …`) or as lists of `first`/`second` pairs.
//! - `TypelessData` (vertex data) is the `_typelessdata` hex field.
//! - A key whose type is a one-field class (`FastPropertyName`) is written as that field.
//!
//! Fields missing from the YAML get a warning and the value the object is constructed with: a
//! script's C# field initializer ([`Ctx::defaults`]) or else zero (assets saved by another Unity
//! or SDK version may lack or rename fields).

use std::collections::HashMap;

use builder::typetrees::FieldDefault;
use unity_assets::typetree::TypeTree;
use unity_assets::value::{Object, Value};
use unity_assets::write::default_value_at;

use crate::yaml::Node;

/// Conversion state: GUID → file index, and collected warnings.
pub struct Ctx<'a> {
    /// Maps a referenced asset GUID to the `m_FileID` stored in PPtrs.
    pub file_index: &'a mut dyn FnMut(&str) -> i32,
    /// Paths of fields that were missing or unreadable.
    pub warnings: Vec<String>,
    /// Constructor values of a script's leaf nodes, used for fields missing from the YAML.
    pub defaults: Option<&'a HashMap<usize, FieldDefault>>,
}

const MAX_WARNINGS: usize = 64;

impl Ctx<'_> {
    fn warn(&mut self, msg: String) {
        if self.warnings.len() < MAX_WARNINGS {
            self.warnings.push(msg);
        }
    }
}

/// Converts a document body to a value of `tree`'s root type.
pub fn value_from_yaml(tree: &TypeTree, body: &Node, ctx: &mut Ctx<'_>) -> Value {
    node(
        tree,
        0,
        body,
        &Path {
            parent: None,
            name: "",
        },
        ctx,
    )
}

/// A field's path for warnings (`.Mesh.m_SubMeshes.Array`), built only when one is written:
/// most values convert without a warning, and formatting a path per array element dominated
/// the conversion of large meshes.
struct Path<'a> {
    parent: Option<&'a Path<'a>>,
    name: &'a str,
}

impl std::fmt::Display for Path<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.parent {
            Some(p) => write!(f, "{p}.{}", self.name),
            None => f.write_str(self.name),
        }
    }
}

fn elem_size(type_name: &str) -> Option<usize> {
    Some(match type_name {
        "UInt8" | "SInt8" | "char" | "bool" => 1,
        "UInt16" | "SInt16" | "short" | "unsigned short" => 2,
        "int" | "SInt32" | "UInt32" | "unsigned int" | "float" | "Type*" => 4,
        "SInt64" | "UInt64" | "long long" | "unsigned long long" | "double" | "FileSize" => 8,
        _ => return None,
    })
}

/// The bytes of a hex field, as Unity writes them.
pub fn hex(text: &str) -> Option<Vec<u8>> {
    let b = text.as_bytes();
    if !b.len().is_multiple_of(2) {
        return None;
    }
    // Unity writes the top nibble of a negative 32-bit element with a signed shift, as
    // `'0' + (nibble - 16)`: `(` … `/` stand for 8 … 15 (e.g. -1 is `ffffff/f`).
    let digit = |c: u8| match c {
        b'('..=b'/' => Some(c - b'(' + 8),
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    };
    b.as_chunks::<2>()
        .0
        .iter()
        .map(|p| Some(digit(p[0])? << 4 | digit(p[1])?))
        .collect()
}

/// A primitive from little-endian bytes.
fn primitive_from_le(type_name: &str, b: &[u8]) -> Value {
    let mut buf = [0u8; 8];
    buf[..b.len()].copy_from_slice(b);
    let u = u64::from_le_bytes(buf);
    match type_name {
        "SInt8" => Value::Int(i64::from(b[0] as i8)),
        "SInt16" | "short" => Value::Int(i64::from(u as u16 as i16)),
        "int" | "SInt32" => Value::Int(i64::from(u as u32 as i32)),
        "SInt64" | "long long" => Value::Int(u as i64),
        "float" => Value::Float(f32::from_bits(u as u32)),
        "double" => Value::Double(f64::from_bits(u)),
        "bool" => Value::Bool(b[0] != 0),
        _ => Value::UInt(u),
    }
}

pub(crate) fn parse_float(s: &str) -> Option<f64> {
    match s {
        "Infinity" | "inf" => Some(f64::INFINITY),
        "-Infinity" | "-inf" => Some(f64::NEG_INFINITY),
        "NaN" | "nan" => Some(f64::NAN),
        _ => s.parse().ok(),
    }
}

fn scalar_text(yaml: &Node) -> Option<&str> {
    match yaml {
        Node::Scalar(s) => Some(s),
        _ => None,
    }
}

fn node(tree: &TypeTree, i: usize, yaml: &Node, path: &Path<'_>, ctx: &mut Ctx<'_>) -> Value {
    let nodes = tree.nodes();
    let n = &nodes[i];
    let path = Path {
        parent: Some(path),
        name: &n.name,
    };
    let first_child = tree.children(i).next();
    let ty = n.type_name.as_str();
    let bad = |ctx: &mut Ctx<'_>, what: &str| {
        ctx.warn(format!("{path}: {what}"));
        default_value_at(tree, i)
    };
    match ty {
        "SInt8" | "short" | "SInt16" | "int" | "SInt32" | "long long" | "SInt64" => {
            match scalar_text(yaml).and_then(|s| s.parse::<i64>().ok()) {
                Some(v) => Value::Int(v),
                None => bad(ctx, "expected an integer"),
            }
        }
        "UInt8" | "char" | "UInt16" | "unsigned short" | "UInt32" | "unsigned int" | "Type*"
        | "UInt64" | "unsigned long long" | "FileSize" => {
            let text = scalar_text(yaml);
            match text.and_then(|s| {
                s.parse::<u64>()
                    .ok()
                    .or_else(|| s.parse::<i64>().ok().map(|v| v as u64))
            }) {
                Some(v) => Value::UInt(v),
                None => bad(ctx, "expected an unsigned integer"),
            }
        }
        "float" => match scalar_text(yaml).and_then(parse_float) {
            Some(v) => Value::Float(v as f32),
            None => bad(ctx, "expected a number"),
        },
        "double" => match scalar_text(yaml).and_then(parse_float) {
            Some(v) => Value::Double(v),
            None => bad(ctx, "expected a number"),
        },
        "bool" => match scalar_text(yaml) {
            Some("1" | "true" | "True") => Value::Bool(true),
            Some("0" | "false" | "False" | "") => Value::Bool(false),
            _ => bad(ctx, "expected a bool"),
        },
        "string" => match yaml {
            Node::Scalar(s) => Value::String(s.clone()),
            _ => bad(ctx, "expected a string"),
        },
        "TypelessData" => match scalar_text(yaml).and_then(hex) {
            Some(b) => Value::Bytes(b),
            None => bad(ctx, "expected hex data"),
        },
        "map" => map(tree, i, yaml, &path, ctx),
        "Array" => array(tree, i, yaml, &path, ctx),
        _ if ty.starts_with("PPtr<") => pptr(tree, i, yaml, &path, ctx),
        _ => match first_child {
            Some(c) if nodes[c].type_name == "Array" => array(tree, c, yaml, &path, ctx),
            Some(_) => object(tree, i, yaml, &path, ctx),
            None if n.byte_size > 0 => bad(ctx, "opaque fixed-size field"),
            None => Value::Object(Object {
                type_name: n.type_name.clone(),
                fields: Vec::new(),
            }),
        },
    }
}

fn object(tree: &TypeTree, i: usize, yaml: &Node, path: &Path<'_>, ctx: &mut Ctx<'_>) -> Value {
    let nodes = tree.nodes();
    let children: Vec<usize> = tree.children(i).collect();
    let fields = match yaml {
        Node::Map(_) => children
            .iter()
            .map(|&c| {
                let name = &nodes[c].name;
                // Type trees call the bytes `m_DataSize`; YAML writes `m_DataSize: <length>`
                // and the bytes as `_typelessdata`.
                let field = match nodes[c].type_name.as_str() {
                    "TypelessData" => yaml.get("_typelessdata").or_else(|| yaml.get(name)),
                    _ => yaml.get(name),
                };
                let v = match field {
                    Some(v) => node(tree, c, v, path, ctx),
                    None => {
                        ctx.warn(format!("{path}.{name}: missing"));
                        constructed(tree, c, ctx.defaults)
                    }
                };
                (name.clone(), v)
            })
            .collect(),
        // A one-field class written as its field (`FastPropertyName` keys).
        Node::Scalar(_) if children.len() == 1 => {
            vec![(
                nodes[children[0]].name.clone(),
                node(tree, children[0], yaml, path, ctx),
            )]
        }
        _ => {
            ctx.warn(format!("{path}: expected a mapping"));
            return default_value_at(tree, i);
        }
    };
    Value::Object(Object {
        type_name: nodes[i].type_name.clone(),
        fields,
    })
}

/// A field's value as the object's constructor leaves it: [`default_value_at`] with the leaves
/// that have a constructor value replaced by it.
fn constructed(
    tree: &TypeTree,
    i: usize,
    defaults: Option<&HashMap<usize, FieldDefault>>,
) -> Value {
    let Some(d) = defaults.filter(|d| (i..tree.subtree_end(i)).any(|n| d.contains_key(&n))) else {
        return default_value_at(tree, i);
    };
    let nodes = tree.nodes();
    let ty = nodes[i].type_name.as_str();
    match d.get(&i) {
        Some(FieldDefault::Number(x)) => {
            let x = *x;
            return match ty {
                "float" => Value::Float(x as f32),
                "double" => Value::Double(x),
                "bool" => Value::Bool(x != 0.0),
                "SInt8" | "short" | "SInt16" | "int" | "SInt32" | "long long" | "SInt64" => {
                    Value::Int(x as i64)
                }
                // Unsigned fields store the C# bits (`uint x = -1` can't occur; enums are `int`).
                _ => Value::UInt(x as i64 as u64),
            };
        }
        Some(FieldDefault::Text(t)) if ty == "string" => return Value::String(t.clone()),
        _ => {}
    }
    let mut v = default_value_at(tree, i);
    if let Value::Object(o) = &mut v {
        for (c, (_, f)) in tree.children(i).zip(o.fields.iter_mut()) {
            *f = constructed(tree, c, Some(d));
        }
    }
    v
}

fn pptr(tree: &TypeTree, i: usize, yaml: &Node, path: &Path<'_>, ctx: &mut Ctx<'_>) -> Value {
    let path_id = yaml.get("fileID").and_then(Node::as_i64);
    let Some(path_id) = path_id else {
        ctx.warn(format!("{path}: expected a {{fileID}} reference"));
        return default_value_at(tree, i);
    };
    let file_id = match yaml.get("guid").and_then(Node::as_str) {
        Some(g) if path_id != 0 => (ctx.file_index)(g),
        _ => 0,
    };
    Value::Object(Object {
        type_name: tree.nodes()[i].type_name.clone(),
        fields: vec![
            ("m_FileID".into(), Value::Int(i64::from(file_id))),
            ("m_PathID".into(), Value::Int(path_id)),
        ],
    })
}

fn array(tree: &TypeTree, array: usize, yaml: &Node, path: &Path<'_>, ctx: &mut Ctx<'_>) -> Value {
    let Some(elem) = tree.children(array).nth(1) else {
        ctx.warn(format!("{path}: Array without data node"));
        return Value::Array(Vec::new());
    };
    let elem_ty = tree.nodes()[elem].type_name.as_str();
    let bytes_elem = matches!(elem_ty, "UInt8" | "SInt8");
    match yaml {
        Node::Seq(items) if bytes_elem => Value::Bytes(
            items
                .iter()
                .map(|e| e.as_i64().unwrap_or(0) as u8)
                .collect(),
        ),
        Node::Seq(items) => Value::Array(
            items
                .iter()
                .map(|e| node(tree, elem, e, path, ctx))
                .collect(),
        ),
        // Packed little-endian numbers.
        Node::Scalar(s) => {
            let Some(size) = elem_size(elem_ty) else {
                if !s.is_empty() {
                    ctx.warn(format!("{path}: scalar for an array of {elem_ty}"));
                }
                return Value::Array(Vec::new());
            };
            let Some(b) = hex(s).filter(|b| b.len().is_multiple_of(size)) else {
                ctx.warn(format!("{path}: bad hex array"));
                return if bytes_elem {
                    Value::Bytes(Vec::new())
                } else {
                    Value::Array(Vec::new())
                };
            };
            if bytes_elem {
                Value::Bytes(b)
            } else {
                Value::Array(
                    b.chunks_exact(size)
                        .map(|c| primitive_from_le(elem_ty, c))
                        .collect(),
                )
            }
        }
        // `key: {}` written for an empty list.
        Node::Map(m) if m.is_empty() => {
            if bytes_elem {
                Value::Bytes(Vec::new())
            } else {
                Value::Array(Vec::new())
            }
        }
        Node::Map(_) => {
            ctx.warn(format!("{path}: mapping for an array"));
            Value::Array(Vec::new())
        }
    }
}

fn map(tree: &TypeTree, i: usize, yaml: &Node, path: &Path<'_>, ctx: &mut Ctx<'_>) -> Value {
    let Some(array) = tree.children(i).next() else {
        return Value::Map(Vec::new());
    };
    let Some(pair) = tree.children(array).nth(1) else {
        return Value::Map(Vec::new());
    };
    let mut pc = tree.children(pair);
    let (Some(k), Some(v)) = (pc.next(), pc.next()) else {
        return Value::Map(Vec::new());
    };
    let mut out = Vec::new();
    let mut entry = |key: &Node, value: &Node, ctx: &mut Ctx<'_>| {
        out.push((
            node(tree, k, key, path, ctx),
            node(tree, v, value, path, ctx),
        ));
    };
    match yaml {
        Node::Map(m) => {
            for (key, value) in m {
                entry(&Node::Scalar(key.clone()), value, ctx);
            }
        }
        Node::Seq(items) => {
            for item in items {
                match item {
                    Node::Map(m) if m.len() == 2 && m[0].0 == "first" && m[1].0 == "second" => {
                        entry(&m[0].1, &m[1].1, ctx)
                    }
                    Node::Map(m) if m.len() == 1 => {
                        entry(&Node::Scalar(m[0].0.clone()), &m[0].1, ctx)
                    }
                    _ => ctx.warn(format!("{path}: unreadable map entry")),
                }
            }
        }
        Node::Scalar(s) if s.is_empty() => {}
        Node::Scalar(_) => ctx.warn(format!("{path}: scalar for a map")),
    }
    Value::Map(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::yaml;
    use builder::typetrees::TypeTrees;

    const MESH: &str = "--- !u!43 &4300000
Mesh:
  m_Name: Tri
  m_SubMeshes:
  - serializedVersion: 2
    firstByte: 0
    indexCount: 3
    topology: 0
    baseVertex: 0
    firstVertex: 0
    vertexCount: 3
    localAABB:
      m_Center: {x: 0, y: 0, z: 0}
      m_Extent: {x: 1, y: 1, z: 0}
  m_IndexFormat: 0
  m_IndexBuffer: 000001000200
  m_BoneNameHashes: 0100000002000000
  m_VertexData:
    serializedVersion: 3
    m_VertexCount: 3
    m_Channels:
    - stream: 0
      offset: 0
      format: 0
      dimension: 3
@CHANNELS@    m_DataSize: 36
    _typelessdata: 00000000000000000000000000000000000080bf000000000000803f0000000000000000
";

    #[test]
    fn hex_with_signed_top_nibble() {
        // -1, then 0x994e43b3 written as `b3434e)9`.
        assert_eq!(
            hex("ffffff/fb3434e)9").unwrap(),
            [0xff, 0xff, 0xff, 0xff, 0xb3, 0x43, 0x4e, 0x99]
        );
    }

    #[test]
    fn missing_script_fields_get_constructor_values() {
        let trees = TypeTrees::unity_2022_3_22f1();
        let script = trees.script("VRCContactReceiver").unwrap();
        // A receiver saved before `size` existed: only a few fields written.
        let doc = &yaml::parse("--- !u!114 &1\nMonoBehaviour:\n  m_Enabled: 1\n  radius: 0.25\n")
            .unwrap()[0];
        let mut index = |_: &str| 1;
        let mut ctx = Ctx {
            file_index: &mut index,
            warnings: Vec::new(),
            defaults: Some(&script.defaults),
        };
        let v = value_from_yaml(&script.tree, &doc.body, &mut ctx);
        let f = |p: &str| v.path(p).and_then(Value::as_f32);
        assert_eq!(
            (f("size.x"), f("size.y"), f("size.z")),
            (Some(1.0), Some(1.0), Some(1.0))
        );
        assert_eq!(f("radius"), Some(0.25));
        assert_eq!(v.path("allowSelf").and_then(Value::as_u64), Some(1));
        // Without constructor values (built-in classes), missing fields are zero.
        ctx.defaults = None;
        let v = value_from_yaml(&script.tree, &doc.body, &mut ctx);
        assert_eq!(v.path("size.x").and_then(Value::as_f32), Some(0.0));
    }

    #[test]
    fn mesh_yaml_decodes() {
        let trees = TypeTrees::unity_2022_3_22f1();
        // Position plus the 13 other (unused) channels of the 2018+ layout.
        let unused = "    - stream: 0\n      offset: 0\n      format: 0\n      dimension: 0\n";
        let text = MESH.replace("@CHANNELS@", &unused.repeat(13));
        let doc = &yaml::parse(&text).unwrap()[0];
        let mut index = |_: &str| 1;
        let mut ctx = Ctx {
            file_index: &mut index,
            warnings: Vec::new(),
            defaults: None,
        };
        let v = value_from_yaml(trees.class(43).unwrap(), &doc.body, &mut ctx);
        assert!(v.path("m_IndexBuffer").and_then(Value::as_bytes) == Some(&[0, 0, 1, 0, 2, 0][..]));
        let hashes = v
            .path("m_BoneNameHashes")
            .and_then(Value::as_array)
            .unwrap();
        assert_eq!(hashes, &[Value::UInt(1), Value::UInt(2)]);
        let mesh =
            unity_assets::mesh::Mesh::from_value(&v, unity_assets::reader::Endian::Little, None)
                .unwrap();
        assert_eq!(mesh.name, "Tri");
        assert_eq!(mesh.submesh_indices(0).unwrap(), &[0, 1, 2]);
        assert_eq!(mesh.positions[1], [0.0, -1.0, 0.0]);
        // Fields absent from this sample are reported, not fatal.
        assert!(ctx.warnings.iter().any(|w| w.contains("m_BindPose")));
    }
}
