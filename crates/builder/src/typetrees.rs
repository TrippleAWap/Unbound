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
            scripts.push(Script {
                class_name: s["class"].as_str().ok_or("class")?.to_owned(),
                namespace: s["namespace"].as_str().ok_or("namespace")?.to_owned(),
                assembly: s["assembly"].as_str().ok_or("assembly")?.to_owned(),
                tree: nodes_from_json(&s["nodes"])?,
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
}
