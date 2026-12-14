//! Builds a [`Value`] from JSON shaped like a TypeTree dump (UnityPy's `read_typetree()`:
//! objects keyed by field name, arrays as lists, maps as `[key, value]` pairs, byte arrays as
//! lists of numbers), driven by the type tree so every value gets its node's exact type.
//! Lets large objects (the Shader parsed form) be generated and compared as JSON.

use serde_json::Value as Json;
use unity_assets::typetree::TypeTree;
use unity_assets::value::{Object, Value};

/// Converts `json` to a value of `tree`'s root type.
pub fn value_from_json(tree: &TypeTree, json: &Json) -> Result<Value, String> {
    node(tree, 0, json, "")
}

fn int(json: &Json, path: &str) -> Result<i64, String> {
    match json {
        Json::Bool(b) => Ok(i64::from(*b)),
        Json::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().map(|u| u as i64))
            .ok_or_else(|| format!("{path}: not an integer: {n}")),
        _ => Err(format!("{path}: expected an integer, got {json}")),
    }
}

fn list<'a>(json: &'a Json, path: &str) -> Result<&'a Vec<Json>, String> {
    json.as_array()
        .ok_or_else(|| format!("{path}: expected a list, got {json}"))
}

fn bytes(json: &Json, path: &str) -> Result<Vec<u8>, String> {
    list(json, path)?
        .iter()
        .map(|b| int(b, path).map(|v| v as u8))
        .collect()
}

fn node(tree: &TypeTree, i: usize, json: &Json, path: &str) -> Result<Value, String> {
    let nodes = tree.nodes();
    let n = &nodes[i];
    let path = format!("{path}.{}", n.name);
    let first_child = tree.children(i).next();
    Ok(match n.type_name.as_str() {
        "SInt8" | "short" | "SInt16" | "int" | "SInt32" | "long long" | "SInt64" => {
            Value::Int(int(json, &path)?)
        }
        "UInt8" | "char" | "UInt16" | "unsigned short" | "UInt32" | "unsigned int" | "Type*"
        | "UInt64" | "unsigned long long" | "FileSize" => Value::UInt(int(json, &path)? as u64),
        "float" => Value::Float(
            json.as_f64()
                .ok_or_else(|| format!("{path}: expected a number"))? as f32,
        ),
        "double" => Value::Double(
            json.as_f64()
                .ok_or_else(|| format!("{path}: expected a number"))?,
        ),
        "bool" => Value::Bool(int(json, &path)? != 0),
        "string" => Value::String(
            json.as_str()
                .ok_or_else(|| format!("{path}: expected a string, got {json}"))?
                .to_string(),
        ),
        "TypelessData" => Value::Bytes(bytes(json, &path)?),
        "map" => {
            let array = first_child.ok_or("map without Array")?;
            let pair = tree.children(array).nth(1).ok_or("map without pair")?;
            let mut pc = tree.children(pair);
            let (k, v) = (
                pc.next().ok_or("pair without first")?,
                pc.next().ok_or("pair without second")?,
            );
            let mut out = Vec::new();
            for e in list(json, &path)? {
                let kv = list(e, &path)?;
                if kv.len() != 2 {
                    return Err(format!("{path}: map entry is not a pair"));
                }
                out.push((node(tree, k, &kv[0], &path)?, node(tree, v, &kv[1], &path)?));
            }
            Value::Map(out)
        }
        "Array" => array(tree, i, json, &path)?,
        _ => match first_child {
            Some(c) if nodes[c].type_name == "Array" => array(tree, c, json, &path)?,
            Some(_) => {
                let obj = json
                    .as_object()
                    .ok_or_else(|| format!("{path}: expected an object, got {json}"))?;
                let mut fields = Vec::new();
                for c in tree.children(i) {
                    let name = &nodes[c].name;
                    let v = obj
                        .get(name)
                        .ok_or_else(|| format!("{path}: missing field {name}"))?;
                    fields.push((name.clone(), node(tree, c, v, &path)?));
                }
                Value::Object(Object {
                    type_name: n.type_name.clone(),
                    fields,
                })
            }
            None if n.byte_size > 0 => Value::Bytes(bytes(json, &path)?),
            None => Value::Object(Object {
                type_name: n.type_name.clone(),
                fields: Vec::new(),
            }),
        },
    })
}

fn array(tree: &TypeTree, array: usize, json: &Json, path: &str) -> Result<Value, String> {
    let elem = tree.children(array).nth(1).ok_or("Array without data")?;
    if matches!(tree.nodes()[elem].type_name.as_str(), "UInt8" | "SInt8") {
        return Ok(Value::Bytes(bytes(json, path)?));
    }
    Ok(Value::Array(
        list(json, path)?
            .iter()
            .map(|e| node(tree, elem, e, path))
            .collect::<Result<_, _>>()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::typetrees::TypeTrees;

    fn fixture(name: &str) -> Vec<u8> {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/unity-ref/shaders")
            .join(name);
        std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    /// Unity's Shader objects, dumped to JSON, convert back to Unity's exact bytes. The dump
    /// elides `compressedBlob`; it is taken from the raw object.
    #[test]
    fn shader_json_round_trips_to_unity_bytes() {
        use unity_assets::reader::{Endian, Reader};
        use unity_assets::value::{ReadLimits, read_object};
        let trees = TypeTrees::unity_2022_3_22f1();
        let tree = trees.class(48).unwrap();
        for name in ["ref-unlit", "ref-inputs", "ref-stats"] {
            let raw = fixture(&format!("{name}.shader.raw"));
            let unity = read_object(
                tree,
                &mut Reader::new(&raw, Endian::Little),
                &ReadLimits::default(),
            )
            .unwrap();
            let blob = unity.get("compressedBlob").unwrap().as_bytes().unwrap();
            let mut json: Json =
                serde_json::from_slice(&fixture(&format!("{name}.shader.json"))).unwrap();
            json["compressedBlob"] = blob.iter().map(|&b| Json::from(b)).collect();
            let v = value_from_json(tree, &json).unwrap();
            let bytes = unity_assets::write::write_value(tree, &v).unwrap();
            assert!(
                bytes == raw,
                "{name}: {} bytes vs Unity's {}",
                bytes.len(),
                raw.len()
            );
        }
    }
}
