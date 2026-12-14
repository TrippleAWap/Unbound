//! Dynamic value tree produced by the TypeTree-driven reader (spec Â§4).

use crate::error::{Error, Result};
use crate::reader::Reader;
use crate::typetree::TypeTree;

/// A decoded field value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// `bool`.
    Bool(bool),
    /// Any signed integer type.
    Int(i64),
    /// Any unsigned integer type.
    UInt(u64),
    /// `float`.
    Float(f32),
    /// `double`.
    Double(f64),
    /// `string`.
    String(String),
    /// Byte arrays (`vector<UInt8>`, `TypelessData`), read as one slice (spec Â§4.3).
    Bytes(Vec<u8>),
    /// Any other array.
    Array(Vec<Value>),
    /// `map` entries in order.
    Map(Vec<(Value, Value)>),
    /// A class with named fields in declaration order.
    Object(Object),
}

/// A class instance: its type name and ordered fields.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Object {
    /// TypeTree type name, e.g. `"Transform"`.
    pub type_name: String,
    /// Fields in order.
    pub fields: Vec<(String, Value)>,
}

impl Object {
    /// Looks a field up by name.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.fields.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }
}

impl Value {
    /// Field lookup for objects; `None` for other variants.
    pub fn get(&self, name: &str) -> Option<&Value> {
        match self {
            Value::Object(o) => o.get(name),
            _ => None,
        }
    }

    /// Nested lookup by a `.`-separated path.
    pub fn path(&self, path: &str) -> Option<&Value> {
        path.split('.').try_fold(self, |v, p| v.get(p))
    }

    /// Integer view (bools and unsigned values that fit are converted).
    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Value::Int(v) => Some(v),
            Value::UInt(v) => i64::try_from(v).ok(),
            Value::Bool(b) => Some(i64::from(b)),
            _ => None,
        }
    }

    /// Unsigned view (non-negative signed values are converted).
    pub fn as_u64(&self) -> Option<u64> {
        match *self {
            Value::UInt(v) => Some(v),
            Value::Int(v) => u64::try_from(v).ok(),
            Value::Bool(b) => Some(u64::from(b)),
            _ => None,
        }
    }

    /// Float view (integers are converted).
    pub fn as_f32(&self) -> Option<f32> {
        match *self {
            Value::Float(v) => Some(v),
            Value::Double(v) => Some(v as f32),
            Value::Int(v) => Some(v as f32),
            Value::UInt(v) => Some(v as f32),
            _ => None,
        }
    }

    /// Bool view (integers: non-zero = true).
    pub fn as_bool(&self) -> Option<bool> {
        match *self {
            Value::Bool(b) => Some(b),
            Value::Int(v) => Some(v != 0),
            Value::UInt(v) => Some(v != 0),
            _ => None,
        }
    }

    /// String view.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }

    /// Byte-array view.
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Value::Bytes(b) => Some(b),
            _ => None,
        }
    }

    /// Array view.
    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(a) => Some(a),
            _ => None,
        }
    }

    /// Object view.
    pub fn as_object(&self) -> Option<&Object> {
        match self {
            Value::Object(o) => Some(o),
            _ => None,
        }
    }

    /// Key/value pairs from either a `map` or an array of `pair { first; second }` objects.
    pub fn as_pairs(&self) -> Option<Vec<(&Value, &Value)>> {
        match self {
            Value::Map(m) => Some(m.iter().map(|(k, v)| (k, v)).collect()),
            Value::Array(a) => a
                .iter()
                .map(|e| Some((e.get("first")?, e.get("second")?)))
                .collect(),
            _ => None,
        }
    }
}

/// Limits applied while walking a TypeTree.
#[derive(Debug, Clone, Copy)]
pub struct ReadLimits {
    /// Maximum element count for any single array.
    pub max_array_len: usize,
    /// Maximum nesting depth.
    pub max_depth: usize,
}

impl Default for ReadLimits {
    fn default() -> Self {
        Self {
            max_array_len: 1 << 26,
            max_depth: 128,
        }
    }
}

/// Reads one object described by `tree` from `r` (spec Â§4). The reader's position must be at the
/// object's `byteStart`; alignment is relative to the reader's slice start.
pub fn read_object(tree: &TypeTree, r: &mut Reader<'_>, limits: &ReadLimits) -> Result<Value> {
    if tree.nodes().is_empty() {
        return Err(Error::malformed("empty type tree"));
    }
    read_node(tree, 0, r, limits, 0)
}

fn is_byte_type(t: &str) -> bool {
    matches!(t, "UInt8" | "SInt8")
}

fn read_node(
    tree: &TypeTree,
    i: usize,
    r: &mut Reader<'_>,
    limits: &ReadLimits,
    depth: usize,
) -> Result<Value> {
    if depth > limits.max_depth {
        return Err(Error::limit("type tree recursion too deep"));
    }
    let nodes = tree.nodes();
    let node = &nodes[i];
    let mut align = node.aligns();
    let first_child = tree.children(i).next();
    let value = match node.type_name.as_str() {
        "SInt8" => Value::Int(i64::from(r.i8()?)),
        "UInt8" => Value::UInt(u64::from(r.u8()?)),
        "char" => {
            // SPEC-GAP: Â§4.1 AS reads `char` as 2 bytes; trust the node's byteSize when it is 1.
            if node.byte_size == 1 {
                Value::UInt(u64::from(r.u8()?))
            } else {
                Value::UInt(u64::from(r.u16()?))
            }
        }
        "short" | "SInt16" => Value::Int(i64::from(r.i16()?)),
        "UInt16" | "unsigned short" => Value::UInt(u64::from(r.u16()?)),
        "int" | "SInt32" => Value::Int(i64::from(r.i32()?)),
        "UInt32" | "unsigned int" | "Type*" => Value::UInt(u64::from(r.u32()?)),
        "long long" | "SInt64" => Value::Int(r.i64()?),
        "UInt64" | "unsigned long long" | "FileSize" => Value::UInt(r.u64()?),
        "float" => Value::Float(r.f32()?),
        "double" => Value::Double(r.f64()?),
        "bool" => Value::Bool(r.bool()?),
        "string" => {
            // The string's inner Array node may carry the align flag; aligned_string aligns anyway.
            Value::String(r.aligned_string()?)
        }
        "TypelessData" => {
            let n = r.count(1)?;
            Value::Bytes(r.bytes(n)?.to_vec())
        }
        "map" => {
            let array = first_child.ok_or_else(|| Error::malformed("map without Array child"))?;
            if nodes[array].aligns() {
                align = true;
            }
            let mut ac = tree.children(array);
            let _size = ac.next();
            let pair = ac
                .next()
                .ok_or_else(|| Error::malformed("map without pair node"))?;
            let mut pc = tree.children(pair);
            let first = pc
                .next()
                .ok_or_else(|| Error::malformed("map pair without first"))?;
            let second = pc
                .next()
                .ok_or_else(|| Error::malformed("map pair without second"))?;
            let min = min_size(tree, first, 0) + min_size(tree, second, 0);
            let n = r.count(min)?;
            check_len(n, limits)?;
            if min == 0 && n > ZERO_SIZE_ELEM_LIMIT {
                return Err(Error::limit(format!("{n} zero-sized map entries")));
            }
            let mut out = Vec::with_capacity(n.min(r.remaining()));
            for _ in 0..n {
                let k = read_node(tree, first, r, limits, depth + 1)?;
                let v = read_node(tree, second, r, limits, depth + 1)?;
                out.push((k, v));
            }
            Value::Map(out)
        }
        "Array" => read_array(tree, i, r, limits, depth)?,
        _ => match first_child {
            Some(c) if nodes[c].type_name == "Array" => {
                if nodes[c].aligns() {
                    align = true;
                }
                read_array(tree, c, r, limits, depth)?
            }
            Some(_) => {
                let mut fields = Vec::new();
                for c in tree.children(i) {
                    let v = read_node(tree, c, r, limits, depth + 1)?;
                    fields.push((nodes[c].name.clone(), v));
                }
                Value::Object(Object {
                    type_name: node.type_name.clone(),
                    fields,
                })
            }
            None => {
                // Unknown leaf type: consume its declared size so the stream stays in sync.
                if node.byte_size > 0 {
                    tracing::debug!(t = %node.type_name, "unknown leaf type read as bytes");
                    Value::Bytes(r.bytes(node.byte_size as usize)?.to_vec())
                } else {
                    Value::Object(Object {
                        type_name: node.type_name.clone(),
                        fields: Vec::new(),
                    })
                }
            }
        },
    };
    if align {
        r.align(4)?;
    }
    Ok(value)
}

fn check_len(n: usize, limits: &ReadLimits) -> Result<()> {
    if n > limits.max_array_len {
        return Err(Error::limit(format!(
            "array of {n} elements exceeds max_array_len"
        )));
    }
    Ok(())
}

const ZERO_SIZE_ELEM_LIMIT: usize = 1 << 16;

/// Lower bound on the serialized size of the subtree at `i`, used to validate counts before
/// allocating (spec §7 safety limits).
fn min_size(tree: &TypeTree, i: usize, depth: usize) -> usize {
    let node = &tree.nodes()[i];
    if depth > 64 {
        return 0;
    }
    match node.type_name.as_str() {
        "string" | "TypelessData" | "map" | "Array" => 4,
        _ => {
            let mut children = tree.children(i).peekable();
            match children.peek() {
                None => usize::try_from(node.byte_size).unwrap_or(0),
                Some(&c) if tree.nodes()[c].type_name == "Array" => 4,
                Some(_) => children.map(|c| min_size(tree, c, depth + 1)).sum(),
            }
        }
    }
}

/// Reads an `Array` node: children are `size` then `data` (the element subtree).
fn read_array(
    tree: &TypeTree,
    array: usize,
    r: &mut Reader<'_>,
    limits: &ReadLimits,
    depth: usize,
) -> Result<Value> {
    let nodes = tree.nodes();
    let mut ac = tree.children(array);
    let _size = ac.next();
    let elem = ac
        .next()
        .ok_or_else(|| Error::malformed("Array without data node"))?;
    let elem_node = &nodes[elem];
    let elem_has_children = tree.children(elem).next().is_some();
    if is_byte_type(&elem_node.type_name) && !elem_has_children {
        let n = r.count(1)?;
        return Ok(Value::Bytes(r.bytes(n)?.to_vec()));
    }
    let min = min_size(tree, elem, 0);
    let n = r.count(min)?;
    check_len(n, limits)?;
    if min == 0 && n > ZERO_SIZE_ELEM_LIMIT {
        return Err(Error::limit(format!("{n} zero-sized array elements")));
    }
    let mut out = Vec::with_capacity(n.min(r.remaining()));
    for _ in 0..n {
        out.push(read_node(tree, elem, r, limits, depth + 1)?);
    }
    Ok(Value::Array(out))
}

#[cfg(any(test, feature = "synthetic"))]
pub(crate) mod test_write {
    //! Test-only serializer mirroring the reader, used to build synthetic objects.
    use super::*;

    /// Serializes `v` according to `tree` in little-endian.
    pub fn write_object(tree: &TypeTree, v: &Value) -> Vec<u8> {
        let mut out = Vec::new();
        write_node(tree, 0, v, &mut out);
        out
    }

    fn pad(out: &mut Vec<u8>) {
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
    }

    fn write_node(tree: &TypeTree, i: usize, v: &Value, out: &mut Vec<u8>) {
        let nodes = tree.nodes();
        let node = &nodes[i];
        let mut align = node.aligns();
        let first_child = tree.children(i).next();
        match node.type_name.as_str() {
            "SInt8" | "UInt8" | "bool" => out.push(v.as_i64().unwrap() as u8),
            "char" => out.push(v.as_i64().unwrap() as u8),
            "short" | "SInt16" | "UInt16" | "unsigned short" => {
                out.extend_from_slice(&(v.as_i64().unwrap() as u16).to_le_bytes())
            }
            "int" | "SInt32" | "UInt32" | "unsigned int" | "Type*" => {
                out.extend_from_slice(&(v.as_i64().unwrap() as u32).to_le_bytes())
            }
            "long long" | "SInt64" | "UInt64" | "unsigned long long" | "FileSize" => {
                out.extend_from_slice(&(v.as_i64().unwrap() as u64).to_le_bytes())
            }
            "float" => out.extend_from_slice(&v.as_f32().unwrap().to_le_bytes()),
            "double" => out.extend_from_slice(&(v.as_f32().unwrap() as f64).to_le_bytes()),
            "string" => {
                let s = v.as_str().unwrap();
                out.extend_from_slice(&(s.len() as i32).to_le_bytes());
                out.extend_from_slice(s.as_bytes());
                pad(out);
            }
            "TypelessData" => {
                let b = v.as_bytes().unwrap();
                out.extend_from_slice(&(b.len() as i32).to_le_bytes());
                out.extend_from_slice(b);
            }
            "map" => {
                let array = first_child.unwrap();
                align |= nodes[array].aligns();
                let mut ac = tree.children(array);
                ac.next();
                let pair = ac.next().unwrap();
                let mut pc = tree.children(pair);
                let (f, s) = (pc.next().unwrap(), pc.next().unwrap());
                let Value::Map(m) = v else {
                    panic!("expected map")
                };
                out.extend_from_slice(&(m.len() as i32).to_le_bytes());
                for (k, val) in m {
                    write_node(tree, f, k, out);
                    write_node(tree, s, val, out);
                }
            }
            "Array" => write_array(tree, i, v, out),
            _ => match first_child {
                Some(c) if nodes[c].type_name == "Array" => {
                    align |= nodes[c].aligns();
                    write_array(tree, c, v, out);
                }
                Some(_) => {
                    for c in tree.children(i) {
                        let fv = v
                            .get(&nodes[c].name)
                            .unwrap_or_else(|| panic!("missing field {}", nodes[c].name));
                        write_node(tree, c, fv, out);
                    }
                }
                None => {
                    if let Value::Bytes(b) = v {
                        out.extend_from_slice(b);
                    }
                }
            },
        }
        if align {
            pad(out);
        }
    }

    fn write_array(tree: &TypeTree, array: usize, v: &Value, out: &mut Vec<u8>) {
        let mut ac = tree.children(array);
        ac.next();
        let elem = ac.next().unwrap();
        match v {
            Value::Bytes(b) => {
                out.extend_from_slice(&(b.len() as i32).to_le_bytes());
                out.extend_from_slice(b);
            }
            Value::Array(a) => {
                out.extend_from_slice(&(a.len() as i32).to_le_bytes());
                for e in a {
                    write_node(tree, elem, e, out);
                }
            }
            _ => panic!("expected array"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_write::write_object;
    use super::*;
    use crate::reader::Endian;
    use crate::typetree::test_build::nodes;
    use crate::typetree::ALIGN_BYTES;

    fn tree(spec: &[crate::typetree::test_build::N<'_>]) -> TypeTree {
        TypeTree::from_nodes(nodes(spec)).unwrap()
    }

    #[test]
    fn reads_primitives_arrays_maps_with_alignment() {
        let t = tree(&[
            (0, "Thing", "Base", -1, 0),
            (1, "string", "m_Name", -1, ALIGN_BYTES),
            (2, "Array", "Array", -1, ALIGN_BYTES),
            (3, "int", "size", 4, 0),
            (3, "char", "data", 1, 0),
            (1, "bool", "m_Flag", 1, ALIGN_BYTES),
            (1, "vector", "m_Bytes", -1, 0),
            (2, "Array", "Array", -1, ALIGN_BYTES),
            (3, "int", "size", 4, 0),
            (3, "UInt8", "data", 1, 0),
            (1, "vector", "m_Floats", -1, 0),
            (2, "Array", "Array", -1, 0),
            (3, "int", "size", 4, 0),
            (3, "float", "data", 4, 0),
            (1, "map", "m_Map", -1, 0),
            (2, "Array", "Array", -1, 0),
            (3, "int", "size", 4, 0),
            (3, "pair", "data", -1, 0),
            (4, "string", "first", -1, 0),
            (5, "Array", "Array", -1, ALIGN_BYTES),
            (6, "int", "size", 4, 0),
            (6, "char", "data", 1, 0),
            (4, "SInt64", "second", 8, 0),
            (1, "UInt16", "m_Short", 2, 0),
            (1, "TypelessData", "m_Blob", -1, ALIGN_BYTES),
            (2, "int", "size", 4, 0),
            (2, "UInt8", "data", 1, 0),
            (1, "double", "m_D", 8, 0),
        ]);
        let v = Value::Object(Object {
            type_name: "Thing".into(),
            fields: vec![
                ("m_Name".into(), Value::String("abcde".into())),
                ("m_Flag".into(), Value::Bool(true)),
                ("m_Bytes".into(), Value::Bytes(vec![1, 2, 3])),
                (
                    "m_Floats".into(),
                    Value::Array(vec![Value::Float(1.5), Value::Float(-2.0)]),
                ),
                (
                    "m_Map".into(),
                    Value::Map(vec![(Value::String("k".into()), Value::Int(-7))]),
                ),
                ("m_Short".into(), Value::UInt(513)),
                ("m_Blob".into(), Value::Bytes(vec![9, 9])),
                ("m_D".into(), Value::Double(0.25)),
            ],
        });
        let bytes = write_object(&t, &v);
        // name: 4 + 5 + pad3 = 12; flag 1 + pad 3 = 16; bytes 4+3+pad1 = 24; floats 4+8 = 36;
        // map 4 + (4+1+pad3) + 8 = 56; short 2 -> 58; blob 4+2 -> 64 aligned; double -> 72.
        assert_eq!(bytes.len(), 72);
        let mut r = Reader::new(&bytes, Endian::Little);
        let got = read_object(&t, &mut r, &ReadLimits::default()).unwrap();
        assert_eq!(r.position(), bytes.len());
        assert_eq!(got, v);
        assert_eq!(got.path("m_Map").unwrap().as_pairs().unwrap().len(), 1);

        // Truncations must error, never panic.
        for cut in 0..bytes.len() {
            let mut r = Reader::new(&bytes[..cut], Endian::Little);
            assert!(
                read_object(&t, &mut r, &ReadLimits::default()).is_err(),
                "cut {cut}"
            );
        }
    }

    #[test]
    fn huge_counts_rejected() {
        let t = tree(&[
            (0, "vector", "Base", -1, 0),
            (1, "Array", "Array", -1, 0),
            (2, "int", "size", 4, 0),
            (2, "float", "data", 4, 0),
        ]);
        let mut data = 0x7FFF_FFFFi32.to_le_bytes().to_vec();
        data.extend_from_slice(&[0; 16]);
        let mut r = Reader::new(&data, Endian::Little);
        assert!(read_object(&t, &mut r, &ReadLimits::default()).is_err());
    }

    #[test]
    fn unknown_leaf_uses_byte_size() {
        let t = tree(&[
            (0, "Thing", "Base", -1, 0),
            (1, "<common:9999>", "x", 3, 0),
            (1, "UInt8", "y", 1, 0),
        ]);
        let data = [1, 2, 3, 4];
        let v = read_object(
            &t,
            &mut Reader::new(&data, Endian::Little),
            &ReadLimits::default(),
        )
        .unwrap();
        assert_eq!(v.get("y"), Some(&Value::UInt(4)));
    }
}
