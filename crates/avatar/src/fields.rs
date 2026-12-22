//! Component fields as JSON: listing them for an inspector and turning JSON back into the YAML
//! Unity writes, both typed by the component's type tree.

use std::collections::HashMap;

use builder::typetrees::FieldDefault;
use import::yaml::Node;
use import::yaml_edit::{flag, float, text};
use serde_json::{Map, Value, json};
use unity_assets::typetree::TypeTree;

/// How a field is edited.
#[derive(Debug, Clone, PartialEq)]
pub enum FieldKind {
    Bool,
    Int,
    Float,
    Text,
    /// Named floats: a vector, quaternion or color.
    Vector(Vec<String>),
    /// A reference; the class it takes (`Transform`, `Texture2D`…).
    Reference(String),
    /// A list and what its items are.
    List(Box<FieldKind>),
    Struct,
}

/// A field of a component.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: String,
    pub kind: FieldKind,
    pub value: Value,
    /// Names of an enum field's values.
    pub options: &'static [(i64, &'static str)],
}

/// Turns a reference into JSON: (fileID, asset GUID).
pub type ReadRef<'a> = &'a dyn Fn(i64, Option<&str>) -> Value;
/// Turns JSON into a reference to an object of the class.
pub type WriteRef<'a> = &'a dyn Fn(&str, &Value) -> Result<Node, String>;

/// Fields every component has that aren't the component's own settings.
const HEADER: [&str; 8] = [
    "m_ObjectHideFlags",
    "m_CorrespondingSourceObject",
    "m_PrefabInstance",
    "m_PrefabAsset",
    "m_GameObject",
    "m_Enabled",
    "m_Script",
    "m_Name",
];

fn is_int(ty: &str) -> bool {
    matches!(
        ty,
        "SInt8"
            | "UInt8"
            | "char"
            | "short"
            | "SInt16"
            | "UInt16"
            | "unsigned short"
            | "int"
            | "SInt32"
            | "UInt32"
            | "unsigned int"
            | "SInt64"
            | "UInt64"
            | "long long"
            | "unsigned long long"
    )
}

/// The class a `PPtr<…>` field takes.
fn pointee(ty: &str) -> Option<&str> {
    Some(
        ty.strip_prefix("PPtr<")?
            .strip_suffix('>')?
            .trim_start_matches('$'),
    )
}

/// The element node of a list field.
fn element(tree: &TypeTree, i: usize) -> Option<usize> {
    let array = if tree.nodes()[i].type_name == "Array" {
        i
    } else {
        tree.children(i)
            .next()
            .filter(|&c| tree.nodes()[c].type_name == "Array")?
    };
    tree.children(array).nth(1)
}

/// `script`: a C# script's tree, where `UInt8` is a bool.
fn kind(tree: &TypeTree, i: usize, script: bool) -> FieldKind {
    let nodes = tree.nodes();
    let ty = nodes[i].type_name.as_str();
    if ty == "string" {
        return FieldKind::Text;
    }
    if let Some(c) = pointee(ty) {
        return FieldKind::Reference(c.to_string());
    }
    if ty == "bool" || (script && ty == "UInt8") {
        return FieldKind::Bool;
    }
    if is_int(ty) {
        return FieldKind::Int;
    }
    if matches!(ty, "float" | "double") {
        return FieldKind::Float;
    }
    if let Some(e) = element(tree, i) {
        return FieldKind::List(Box::new(kind(tree, e, script)));
    }
    let children: Vec<usize> = tree.children(i).collect();
    if (2..=4).contains(&children.len()) && children.iter().all(|&c| nodes[c].type_name == "float")
    {
        return FieldKind::Vector(children.iter().map(|&c| nodes[c].name.clone()).collect());
    }
    FieldKind::Struct
}

/// A component's class as this module needs it.
#[derive(Clone, Copy)]
pub struct Schema<'a> {
    pub tree: &'a TypeTree,
    /// Constructor values of a script's fields; `None` for Unity's own classes.
    pub defaults: Option<&'a HashMap<usize, FieldDefault>>,
}

impl Schema<'_> {
    fn script(&self) -> bool {
        self.defaults.is_some()
    }

    fn json(&self, i: usize, yaml: Option<&Node>, refs: ReadRef) -> Value {
        let tree = self.tree;
        let nodes = tree.nodes();
        let scalar = yaml.and_then(Node::as_str);
        let default = || match self.defaults.and_then(|d| d.get(&i)) {
            Some(FieldDefault::Number(n)) => json!(n),
            Some(FieldDefault::Text(t)) => json!(t),
            None => json!(0),
        };
        match kind(tree, i, self.script()) {
            FieldKind::Bool => {
                let v = scalar.map_or_else(
                    || default() != json!(0) && default() != json!(0.0),
                    |s| s.trim() == "1" || s.eq_ignore_ascii_case("true"),
                );
                json!(v)
            }
            FieldKind::Int => scalar
                .and_then(|s| s.trim().parse::<i64>().ok())
                .map_or_else(
                    || json!(default().as_f64().unwrap_or(0.0) as i64),
                    |v| json!(v),
                ),
            FieldKind::Float => scalar
                .and_then(|s| s.trim().parse::<f64>().ok())
                .map_or_else(default, |v| json!(v)),
            FieldKind::Text => match scalar {
                Some(s) => json!(s),
                None => default().as_str().map_or(json!(""), |s| json!(s)),
            },
            FieldKind::Reference(_) => {
                let id = yaml
                    .and_then(|y| y.get("fileID"))
                    .and_then(Node::as_i64)
                    .unwrap_or(0);
                if id == 0 {
                    Value::Null
                } else {
                    refs(id, yaml.and_then(|y| y.get("guid")).and_then(Node::as_str))
                }
            }
            FieldKind::List(_) => {
                let e = element(tree, i).expect("a list");
                match yaml {
                    // Numbers packed as hex: shown as they are.
                    Some(Node::Scalar(s)) if !s.is_empty() => json!(s),
                    y => y
                        .map(Node::items)
                        .unwrap_or(&[])
                        .iter()
                        .map(|x| self.json(e, Some(x), refs))
                        .collect(),
                }
            }
            FieldKind::Vector(_) | FieldKind::Struct => Value::Object(
                tree.children(i)
                    .map(|c| {
                        let name = nodes[c].name.clone();
                        let v = self.json(c, yaml.and_then(|y| y.get(&name)), refs);
                        (name, v)
                    })
                    .collect::<Map<_, _>>(),
            ),
        }
    }

    /// The component's own settings, in declaration order.
    pub fn fields(&self, class: &str, body: &Node, refs: ReadRef) -> Vec<Field> {
        let nodes = self.tree.nodes();
        self.tree
            .children(0)
            .filter(|&i| !HEADER.contains(&nodes[i].name.as_str()))
            .map(|i| {
                let name = nodes[i].name.clone();
                Field {
                    kind: kind(self.tree, i, self.script()),
                    value: self.json(i, body.get(&name), refs),
                    options: options(class, &name),
                    name,
                }
            })
            .collect()
    }

    /// The YAML of `v` for the field at `i`; parts of a struct missing from `v` keep `old`'s.
    fn yaml(
        &self,
        i: usize,
        v: &Value,
        old: Option<&Node>,
        refs: WriteRef,
    ) -> Result<Node, String> {
        let tree = self.tree;
        let n = &tree.nodes()[i];
        let want = |what: &str| format!("{} takes {what}, not {v}", n.name);
        Ok(match kind(tree, i, self.script()) {
            FieldKind::Bool => flag(match v {
                Value::Bool(b) => *b,
                v if v.as_i64() == Some(0) => false,
                v if v.as_i64() == Some(1) => true,
                _ => return Err(want("true or false")),
            }),
            FieldKind::Int => {
                let x = v
                    .as_i64()
                    .or_else(|| v.as_f64().filter(|x| x.fract() == 0.0).map(|x| x as i64))
                    .ok_or_else(|| want("a whole number"))?;
                let (lo, hi) = match n.type_name.as_str() {
                    "SInt8" => (-128, 127),
                    "UInt8" | "char" => (0, 255),
                    "short" | "SInt16" => (-32768, 32767),
                    "UInt16" | "unsigned short" => (0, 65535),
                    "int" | "SInt32" => (i64::from(i32::MIN), i64::from(i32::MAX)),
                    "UInt32" | "unsigned int" => (0, i64::from(u32::MAX)),
                    "UInt64" | "unsigned long long" => (0, i64::MAX),
                    _ => (i64::MIN, i64::MAX),
                };
                if x < lo || x > hi {
                    return Err(format!("{}: {x} is out of range", n.name));
                }
                text(x)
            }
            FieldKind::Float => {
                let x = v.as_f64().ok_or_else(|| want("a number"))? as f32;
                if !x.is_finite() {
                    return Err(format!("{}: {v} is out of range", n.name));
                }
                float(x)
            }
            FieldKind::Text => text(v.as_str().ok_or_else(|| want("text"))?),
            FieldKind::Reference(class) => {
                refs(&class, v).map_err(|e| format!("{}: {e}", n.name))?
            }
            FieldKind::List(_) => {
                let e = element(tree, i).expect("a list");
                // Unity packs lists of whole numbers into hex.
                if is_int(&tree.nodes()[e].type_name) {
                    return Err(format!("{}: lists of numbers can't be edited yet", n.name));
                }
                let items = v.as_array().ok_or_else(|| want("a list"))?;
                Node::Seq(
                    items
                        .iter()
                        .enumerate()
                        .map(|(k, x)| self.yaml(e, x, old.and_then(|o| o.items().get(k)), refs))
                        .collect::<Result<_, _>>()?,
                )
            }
            k @ (FieldKind::Vector(_) | FieldKind::Struct) => {
                let children: Vec<usize> = tree.children(i).collect();
                let name = |c: usize| tree.nodes()[c].name.as_str();
                let given: Vec<(usize, &Value)> = match (v, k) {
                    (Value::Array(a), FieldKind::Vector(_)) if a.len() == children.len() => {
                        children.iter().copied().zip(a).collect()
                    }
                    (Value::Object(o), _) => o
                        .iter()
                        .map(|(key, x)| {
                            children
                                .iter()
                                .find(|&&c| name(c) == key)
                                .map(|&c| (c, x))
                                .ok_or_else(|| format!("{} has no field {key}", n.name))
                        })
                        .collect::<Result<_, _>>()?,
                    _ => return Err(want("an object with its fields")),
                };
                // In declaration order. Vectors are written whole; a struct's parts that were
                // never written stay out, so they keep the constructor's values.
                let vector = matches!(kind(tree, i, self.script()), FieldKind::Vector(_));
                let mut out = Vec::new();
                for &c in &children {
                    let was = old.and_then(|o| o.get(name(c)));
                    let new = match given.iter().find(|(g, _)| *g == c) {
                        Some((_, x)) => Some(self.yaml(c, x, was, refs)?),
                        None if was.is_some() => was.cloned(),
                        None if vector => {
                            let d = self.json(c, None, &|_, _| Value::Null);
                            Some(self.yaml(c, &d, None, refs)?)
                        }
                        None => None,
                    };
                    if let Some(x) = new {
                        out.push((name(c).to_string(), x));
                    }
                }
                Node::Map(out)
            }
        })
    }

    /// Sets the field at dotted `path` (list items by number) in a component's body.
    pub fn set(
        &self,
        body: &mut Node,
        path: &str,
        v: &Value,
        refs: WriteRef,
    ) -> Result<(), String> {
        let mut parts = path.split('.');
        let first = parts.next().unwrap_or_default();
        if HEADER.contains(&first) && first != "m_Enabled" {
            return Err(format!("{first} can't be changed"));
        }
        let child = |i: usize, name: &str| {
            self.tree
                .children(i)
                .find(|&c| self.tree.nodes()[c].name == name)
        };
        let mut i = child(0, first).ok_or_else(|| format!("no field {first}"))?;
        // Missing fields are appended; Unity reads them in any order.
        let mut at = body.entry(first);
        for part in parts {
            if let Some(e) = element(self.tree, i) {
                let k: usize = part.parse().map_err(|_| format!("{path}: {part}?"))?;
                let items = at.items_mut();
                let n = items.len();
                at = items
                    .get_mut(k)
                    .ok_or_else(|| format!("{path}: the list has {n} items"))?;
                i = e;
            } else {
                i = child(i, part).ok_or_else(|| format!("{path}: no field {part}"))?;
                at = at.entry(part);
            }
        }
        // A part of a vector that was never written would leave the vector incomplete.
        let old = at.clone();
        let old = (old != text("")).then_some(old);
        *at = self.yaml(i, v, old.as_ref(), refs)?;
        Ok(())
    }
}

type Options = &'static [(i64, &'static str)];

/// Names of the values of the SDK's enum fields.
fn options(class: &str, field: &str) -> Options {
    const PERMISSION: Options = &[(0, "False"), (1, "True"), (2, "Other")];
    match (class, field) {
        ("VRCPhysBone", "version") => &[(0, "1.0"), (1, "1.1")],
        ("VRCPhysBone", "integrationType") => &[(0, "Simplified"), (1, "Advanced")],
        ("VRCPhysBone", "multiChildType") => &[(0, "Ignore"), (1, "First"), (2, "Average")],
        ("VRCPhysBone", "immobileType") => &[(0, "All Motion"), (1, "World (Experimental)")],
        ("VRCPhysBone", "allowCollision" | "allowGrabbing" | "allowPosing") => PERMISSION,
        ("VRCPhysBone", "limitType") => &[(0, "None"), (1, "Angle"), (2, "Hinge"), (3, "Polar")],
        ("VRCPhysBoneCollider", "shapeType") => &[(0, "Sphere"), (1, "Capsule"), (2, "Plane")],
        ("VRCContactReceiver" | "VRCContactSender", "shapeType") => {
            &[(0, "Sphere"), (1, "Capsule")]
        }
        ("VRCContactReceiver", "receiverType") => {
            &[(0, "Constant"), (1, "On Enter"), (2, "Proximity")]
        }
        _ => &[],
    }
}
