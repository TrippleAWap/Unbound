//! The VRChat SDK's scripts as prefabs refer to them.

use builder::typetrees::TypeTrees;
use unity_assets::typehash::script_file_id;

use crate::yaml::Node;
use crate::yaml_edit::{asset_ref, local_ref, map_of, text};

/// GUIDs of the SDK's assemblies in every project (their `.meta` files ship with the SDK).
pub const SDK3A: &str = "67cc4cb7839cd3741b63733d5adf0442";
pub const SDK_BASE: &str = "4ecd63eff847044b68db9453ce219299";
pub const PHYSBONE: &str = "2a2c05204084d904aa4945ccff20d8e5";
pub const CONTACT: &str = "80f1b8067b0760e4bb45023bc2e9de66";
pub const CONSTRAINT: &str = "58e2f01a24261a14cb82e6d3399e8b16";

/// The reference to a script of the assembly `assembly`.
pub fn script_ref(trees: &TypeTrees, class: &str, assembly: &str) -> Result<Node, String> {
    let s = trees
        .script(class)
        .ok_or_else(|| format!("{class} is unknown"))?;
    Ok(asset_ref(
        i64::from(script_file_id(&s.namespace, &s.class_name)),
        assembly,
        3,
    ))
}

/// A script component with all its own fields left at their defaults.
pub fn component(
    trees: &TypeTrees,
    class: &str,
    assembly: &str,
    game_object: i64,
) -> Result<Node, String> {
    let mut body = map_of([
        ("m_ObjectHideFlags", text(0)),
        ("m_CorrespondingSourceObject", local_ref(0)),
        ("m_PrefabInstance", local_ref(0)),
        ("m_PrefabAsset", local_ref(0)),
        ("m_GameObject", local_ref(game_object)),
        ("m_Enabled", text(1)),
        ("m_EditorHideFlags", text(0)),
        ("m_Script", script_ref(trees, class, assembly)?),
        ("m_Name", text("")),
        ("m_EditorClassIdentifier", text("")),
    ]);
    // A PhysBone's default is the old integration (1.0); new ones should use the current one.
    if class == "VRCPhysBone" {
        body.set("version", text(1));
    }
    Ok(body)
}
