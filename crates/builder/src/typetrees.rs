//! Type trees for one Unity version: built-in classes and MonoBehaviour scripts, loaded from
//! the JSON written by `tools/typetree-gen` (see docs/typetrees.md).

use std::collections::HashMap;

use unity_assets::typetree::{TypeTree, TypeTreeNode};

/// Generated data for Unity 2022.3.22f1 (VRChat's creator version).
pub const TYPETREES_2022_3_22F1: &str = include_str!("../data/typetrees-2022.3.22f1.json");

/// A MonoBehaviour script: identity plus its type tree.
#[derive(Debug, Clone)]
pub struct Script {
    /// Class name, e.g. `VRCAvatarDescriptor`.
    pub class_name: String,
    /// Namespace, e.g. `VRC.SDK3.Avatars.Components`.
    pub namespace: String,
    /// Assembly file name as Unity records it, e.g. `VRCSDK3A.dll`.
    pub assembly: String,
    /// Full MonoBehaviour type tree (native header fields + script fields).
    pub tree: TypeTree,
    /// What the script's constructor leaves in its fields (C# field initializers), by leaf
    /// node index of [`Self::tree`]. Unity constructs the object before reading its YAML, so a
    /// field missing from the YAML has this value rather than zero.
    pub defaults: HashMap<usize, FieldDefault>,
}

/// A constructor-set value of a leaf node ([`Script::defaults`]).
#[derive(Debug, Clone, PartialEq)]
pub enum FieldDefault {
    /// A number or bool (as 0/1), converted to the node's type.
    Number(f64),
    /// A string.
    Text(String),
}

/// Spreads one generator default (`[node, value]`) over the leaf nodes below `i`: numbers and
/// strings land on `i`, a list of numbers (Vector3, Color, ...) on its leaves in order, an
/// object on its children by name. Lists of elements are only ever empty and are skipped.
fn flatten_default(
    tree: &TypeTree,
    i: usize,
    v: &serde_json::Value,
    out: &mut HashMap<usize, FieldDefault>,
) -> Result<(), String> {
    let nodes = tree.nodes();
    let is_list = nodes[i].type_name == "Array"
        || tree
            .children(i)
            .next()
            .is_some_and(|c| nodes[c].type_name == "Array");
    match v {
        serde_json::Value::Number(n) => {
            out.insert(i, FieldDefault::Number(n.as_f64().ok_or("number")?));
        }
        serde_json::Value::String(t) => {
            out.insert(i, FieldDefault::Text(t.clone()));
        }
        serde_json::Value::Array(a) if is_list => {
            if !a.is_empty() {
                return Err(format!("non-empty list default for {}", nodes[i].name));
            }
        }
        serde_json::Value::Array(a) => {
            let leaves: Vec<usize> = (i + 1..tree.subtree_end(i))
                .filter(|&n| tree.children(n).next().is_none())
                .collect();
            if leaves.len() != a.len() {
                return Err(format!(
                    "{} values for {} with {} leaves",
                    a.len(),
                    nodes[i].name,
                    leaves.len()
                ));
            }
            for (&leaf, x) in leaves.iter().zip(a) {
                flatten_default(tree, leaf, x, out)?;
            }
        }
        serde_json::Value::Object(o) => {
            for c in tree.children(i) {
                if let Some(x) = o.get(&nodes[c].name) {
                    flatten_default(tree, c, x, out)?;
                }
            }
        }
        _ => return Err(format!("bad default for {}", nodes[i].name)),
    }
    Ok(())
}

/// All type trees for one Unity version.
#[derive(Debug, Clone)]
pub struct TypeTrees {
    /// Engine version string, e.g. `2022.3.22f1`.
    pub unity_version: String,
    classes: HashMap<i32, TypeTree>,
    scripts: Vec<Script>,
}

fn nodes_from_json(v: &serde_json::Value) -> Result<TypeTree, String> {
    let arr = v.as_array().ok_or("nodes is not an array")?;
    let mut nodes = Vec::with_capacity(arr.len());
    for (i, n) in arr.iter().enumerate() {
        let f = n.as_array().ok_or("node is not an array")?;
        let int = |k: usize| {
            f.get(k)
                .and_then(|x| x.as_i64())
                .ok_or(format!("node {i} field {k}"))
        };
        let s = |k: usize| {
            f.get(k)
                .and_then(|x| x.as_str())
                .ok_or(format!("node {i} field {k}"))
        };
        nodes.push(TypeTreeNode {
            level: int(0)? as u8,
            type_name: s(1)?.to_owned(),
            name: s(2)?.to_owned(),
            byte_size: int(3)? as i32,
            type_flags: int(4)? as i32,
            meta_flag: int(5)? as i32,
            version: int(6)? as i32,
            index: i as i32,
            ref_type_hash: 0,
        });
    }
    TypeTree::from_nodes(nodes).map_err(|e| e.to_string())
}

impl TypeTrees {
    /// Parses the generator's JSON.
    pub fn from_json(json: &str) -> Result<Self, String> {
        let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let unity_version = v["unity_version"]
            .as_str()
            .ok_or("unity_version")?
            .to_owned();
        let mut classes = HashMap::new();
        for (id, c) in v["classes"].as_object().ok_or("classes")? {
            let id: i32 = id.parse().map_err(|_| format!("class id {id}"))?;
            classes.insert(id, nodes_from_json(&c["nodes"])?);
        }
        let mut scripts = Vec::new();
        for s in v["scripts"].as_array().ok_or("scripts")? {
            let tree = nodes_from_json(&s["nodes"])?;
            // In generator order: a field's own class initializers come before the enclosing
            // field's, which run later in C# and win.
            let mut defaults = HashMap::new();
            for d in s["defaults"].as_array().map_or(&[][..], Vec::as_slice) {
                let i = d[0].as_u64().ok_or("default node")? as usize;
                if i >= tree.nodes().len() {
                    return Err(format!("default node {i} out of range"));
                }
                flatten_default(&tree, i, &d[1], &mut defaults)?;
            }
            scripts.push(Script {
                class_name: s["class"].as_str().ok_or("class")?.to_owned(),
                namespace: s["namespace"].as_str().ok_or("namespace")?.to_owned(),
                assembly: s["assembly"].as_str().ok_or("assembly")?.to_owned(),
                tree,
                defaults,
            });
        }
        Ok(Self {
            unity_version,
            classes,
            scripts,
        })
    }

    /// The bundled 2022.3.22f1 trees.
    pub fn unity_2022_3_22f1() -> Self {
        Self::from_json(TYPETREES_2022_3_22F1).expect("bundled type trees are valid")
    }

    /// Built-in class tree by ClassID.
    pub fn class(&self, class_id: i32) -> Option<&TypeTree> {
        self.classes.get(&class_id)
    }

    /// All scripts with type trees.
    pub fn scripts(&self) -> &[Script] {
        &self.scripts
    }

    /// Script by class name.
    pub fn script(&self, class_name: &str) -> Option<&Script> {
        self.scripts.iter().find(|s| s.class_name == class_name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_trees_load() {
        let t = TypeTrees::unity_2022_3_22f1();
        assert_eq!(t.unity_version, "2022.3.22f1");
        for id in [1, 4, 21, 23, 33, 43, 95, 114, 115, 142] {
            assert!(t.class(id).is_some(), "class {id}");
        }
        let d = t.script("VRCAvatarDescriptor").unwrap();
        assert_eq!(d.assembly, "VRCSDK3A.dll");
        let top: Vec<&str> = d
            .tree
            .children(0)
            .map(|i| d.tree.nodes()[i].name.as_str())
            .collect();
        assert_eq!(
            &top[..6],
            [
                "m_GameObject",
                "m_Enabled",
                "m_Script",
                "m_Name",
                "Name",
                "ViewPosition"
            ]
        );
    }

    /// Constructor values of a script's field `path` (dot-separated from the root), by leaf.
    fn defaults_at(s: &Script, path: &str) -> Vec<Option<FieldDefault>> {
        let mut i = 0;
        for seg in path.split('.') {
            i = s
                .tree
                .children(i)
                .find(|&c| s.tree.nodes()[c].name == seg)
                .unwrap_or_else(|| panic!("no {seg} in {path}"));
        }
        let leaves: Vec<usize> = (i..s.tree.subtree_end(i))
            .filter(|&n| s.tree.children(n).next().is_none())
            .collect();
        leaves.iter().map(|n| s.defaults.get(n).cloned()).collect()
    }

    #[test]
    fn sdk_field_initializers_are_bundled() {
        use FieldDefault::Number as N;
        let t = TypeTrees::unity_2022_3_22f1();
        let one = |x: f64| vec![Some(N(x))];
        // `public Vector3 size = Vector3.one;` (ContactBase)
        let r = t.script("VRCContactReceiver").unwrap();
        assert_eq!(defaults_at(r, "size"), vec![Some(N(1.0)); 3]);
        // Floats are written shortest-form, as the f32 they are.
        assert_eq!(defaults_at(r, "minVelocity"), one(0.05));
        // `= true` on a bool, and no initializer: zero.
        let c = t.script("VRCPhysBoneCollider").unwrap();
        assert_eq!(defaults_at(c, "globalCollisionAllowSelf"), one(1.0));
        assert_eq!(
            defaults_at(c, "_globalCollisionSerializationVersion"),
            vec![None]
        );
        // `= new PermissionFilter(value: true)`: a struct built by a constructor chain.
        let p = t.script("VRCPhysBone").unwrap();
        assert_eq!(
            defaults_at(p, "collisionFilter"),
            vec![Some(N(1.0)), Some(N(1.0)), Some(N(-1.0))]
        );
        // `= ColliderConfig.Create()`: a static factory filling a struct local.
        let d = t.script("VRCAvatarDescriptor").unwrap();
        assert_eq!(defaults_at(d, "collider_head.isMirrored"), one(1.0));
        assert_eq!(
            defaults_at(d, "collider_head.rotation"),
            vec![Some(N(0.0)), Some(N(0.0)), Some(N(0.0)), Some(N(1.0))]
        );
    }
}
