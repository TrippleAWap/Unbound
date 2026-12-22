//! The edits an avatar session applies, records in its recipe and accepts from the MCP server.
//!
//! Objects are named by [`crate::Session::find_object`]'s addresses (path, unique name or
//! `#fileID`), components by their file ID, assets by GUID or project path.

use import::controller::ExpressionParameter;
use import::menu::MenuTree;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A material property's value.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PropertyValue {
    Number(f32),
    /// A color (RGBA) or vector (XYZW).
    Vector([f32; 4]),
}

/// A blend shape a toggle animates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToggleShape {
    /// The skinned mesh's object.
    pub object: String,
    pub shape: String,
    #[serde(default)]
    pub off: f32,
    #[serde(default = "hundred")]
    pub on: f32,
}

fn hundred() -> f32 {
    100.0
}

fn yes() -> bool {
    true
}

/// A toggle to create: clips, an FX layer, a parameter and a menu control.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Toggle {
    /// Menu label, layer name and clip names.
    pub name: String,
    /// Objects active while the toggle is on.
    #[serde(default)]
    pub objects: Vec<String>,
    /// Objects active while it is off.
    #[serde(default)]
    pub hide: Vec<String>,
    #[serde(default)]
    pub shapes: Vec<ToggleShape>,
    /// Expression parameter; the toggle's name when `None`. An existing one is shared.
    #[serde(default)]
    pub parameter: Option<String>,
    /// Whether the avatar starts with the toggle on.
    #[serde(default)]
    pub default_on: bool,
    /// Kept between worlds.
    #[serde(default = "yes")]
    pub saved: bool,
    /// Seen by other players.
    #[serde(default = "yes")]
    pub synced: bool,
    /// GUID of the menu that gets the control; the root menu when `None`.
    #[serde(default)]
    pub menu: Option<String>,
}

/// One edit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    SetActive {
        object: String,
        active: bool,
    },
    /// Local transform; absent parts are kept. `rotation` is a quaternion (x, y, z, w).
    SetTransform {
        object: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        position: Option<[f32; 3]>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rotation: Option<[f32; 4]>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scale: Option<[f32; 3]>,
    },
    SetRendererEnabled {
        object: String,
        enabled: bool,
    },
    SetBlendShape {
        object: String,
        shape: String,
        weight: f32,
    },
    SetMaterialSlot {
        object: String,
        slot: usize,
        material: String,
    },
    SetMaterialProperty {
        material: String,
        property: String,
        value: PropertyValue,
    },
    SetMaterialTexture {
        material: String,
        property: String,
        /// `None` clears it.
        texture: Option<String>,
    },
    /// −1 takes the shader's queue.
    SetRenderQueue {
        material: String,
        queue: i32,
    },
    /// Any field of a component; `field` is a dotted path (`limitRotation.x`).
    SetField {
        component: i64,
        field: String,
        value: Value,
    },
    AddComponent {
        object: String,
        /// Class name, one of [`crate::ADDABLE`].
        kind: String,
        #[serde(default)]
        fields: Map<String, Value>,
        /// Its file ID, filled in when the edit is made: later edits name the component by it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<i64>,
    },
    RemoveComponent {
        component: i64,
    },
    /// Deletes an object with its children and components.
    RemoveObject {
        object: String,
    },
    /// Replaces the expression parameter list.
    SetParameters {
        parameters: Vec<ExpressionParameter>,
    },
    /// Replaces the expressions menu.
    SetMenus {
        menus: MenuTree,
    },
    AddToggle(Toggle),
}

impl Op {
    /// What a repeat of this edit replaces outright: two consecutive ops with the same target
    /// amount to the second one.
    pub(crate) fn target(&self) -> Option<String> {
        Some(match self {
            Op::SetActive { object, .. } => format!("active {object}"),
            Op::SetTransform {
                object,
                position,
                rotation,
                scale,
            } => format!(
                "transform {} {} {} {object}",
                position.is_some(),
                rotation.is_some(),
                scale.is_some()
            ),
            Op::SetRendererEnabled { object, .. } => format!("renderer {object}"),
            Op::SetBlendShape { object, shape, .. } => format!("shape {object}\n{shape}"),
            Op::SetMaterialSlot { object, slot, .. } => format!("slot {slot} {object}"),
            Op::SetMaterialProperty {
                material, property, ..
            } => format!("property {material}\n{property}"),
            Op::SetMaterialTexture {
                material, property, ..
            } => format!("texture {material}\n{property}"),
            Op::SetRenderQueue { material, .. } => format!("queue {material}"),
            Op::SetField {
                component, field, ..
            } => format!("field {component} {field}"),
            Op::SetParameters { .. } => "parameters".into(),
            Op::SetMenus { .. } => "menus".into(),
            Op::AddComponent { .. }
            | Op::RemoveComponent { .. }
            | Op::RemoveObject { .. }
            | Op::AddToggle(_) => return None,
        })
    }

    /// For the undo menu: "Undo {label}".
    pub fn label(&self) -> String {
        let last = |s: &str| s.rsplit('/').next().unwrap_or(s).to_string();
        match self {
            Op::SetActive { object, active } => {
                format!("{} {}", if *active { "show" } else { "hide" }, last(object))
            }
            Op::SetTransform { object, .. } => format!("move {}", last(object)),
            Op::SetRendererEnabled { object, .. } => format!("renderer of {}", last(object)),
            Op::SetBlendShape { shape, .. } => format!("blend shape {shape}"),
            Op::SetMaterialSlot { object, slot, .. } => {
                format!("material {slot} of {}", last(object))
            }
            Op::SetMaterialProperty { property, .. } | Op::SetMaterialTexture { property, .. } => {
                format!("material property {property}")
            }
            Op::SetRenderQueue { .. } => "render queue".into(),
            Op::SetField { field, .. } => format!("change {field}"),
            Op::AddComponent { kind, object, .. } => format!("add {kind} to {}", last(object)),
            Op::RemoveComponent { .. } => "remove component".into(),
            Op::RemoveObject { object } => format!("delete {}", last(object)),
            Op::SetParameters { .. } => "edit parameters".into(),
            Op::SetMenus { .. } => "edit menu".into(),
            Op::AddToggle(t) => format!("add toggle {}", t.name),
        }
    }
}
