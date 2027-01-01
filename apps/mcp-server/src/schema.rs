//! The tools' definitions, as `tools/list` returns them.

use std::sync::OnceLock;

use avatar::tools::OptimizeFor;
use serde_json::{Value, json};

use crate::view;

const OBJECT: &str =
    "Path below the avatar root (\"Armature/Hips\"), a unique name, or #id. \"\" is the root.";
const MATERIAL: &str = "Project path of the material (from list_materials), or its GUID.";
const COMPONENT: &str = "Component id from inspect_object.";

fn string(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

fn boolean(description: &str) -> Value {
    json!({ "type": "boolean", "description": description })
}

fn integer(description: &str) -> Value {
    json!({ "type": "integer", "description": description })
}

fn number(description: &str) -> Value {
    json!({ "type": "number", "description": description })
}

fn map(description: &str) -> Value {
    json!({ "type": "object", "description": description })
}

fn strings(description: &str) -> Value {
    json!({ "type": "array", "items": { "type": "string" }, "description": description })
}

fn vector(description: &str) -> Value {
    json!({
        "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3,
        "description": description,
    })
}

fn tool(name: &str, description: &str, required: &[&str], properties: Value) -> Value {
    let read_only = ["list_", "inspect_", "get_", "render_", "avatar_"]
        .iter()
        .any(|p| name.starts_with(p));
    json!({
        "name": name,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        },
        "annotations": { "readOnlyHint": read_only, "openWorldHint": false },
    })
}

pub fn known(name: &str) -> bool {
    let tools = list().as_array().expect("a list");
    tools.iter().any(|t| t["name"] == name)
}

pub fn list() -> &'static Value {
    static LIST: OnceLock<Value> = OnceLock::new();
    LIST.get_or_init(|| {
        let mut all = project_tools();
        all.extend(reading_tools());
        all.extend(editing_tools());
        all.extend(menu_tools());
        Value::Array(all)
    })
}

fn project_tools() -> Vec<Value> {
    vec![
        tool(
            "open_project",
            "Opens an avatar from a .unitypackage, or makes one of a model file (.vrm, .fbx, .glb, .gltf, .pmx) with a descriptor, visemes, eye look and PhysBones, and replays the edits saved for it. Replaces the opened one; unsaved edits must be saved or discarded first.",
            &["path"],
            json!({
                "path": string("The .unitypackage or model file."),
                "prefab": string("Avatar prefab path, when the package has several. Default: the first."),
                "discard_unsaved": boolean("Open even though the current avatar has unsaved edits."),
            }),
        ),
        tool(
            "save_project",
            "Saves the edits beside the package (<package>.unbound.json). The package itself stays as it is.",
            &[],
            json!({}),
        ),
        tool(
            "export_package",
            "Writes the edited avatar as a new .unitypackage for Unity.",
            &["path"],
            json!({
                "path": string("The .unitypackage to write. Never the opened one."),
                "overwrite": boolean("Replace the file if it exists."),
            }),
        ),
        tool(
            "build_avatar",
            "Builds the avatar bundle VRChat loads (.vrca), with Modular Avatar and VRCFury components applied (render_avatar shows the avatar with them applied, too). The first build of an avatar can take many minutes.",
            &["path"],
            json!({
                "path": string("The .vrca to write."),
                "optimize": optimize(),
                "overwrite": boolean("Replace the file if it exists."),
            }),
        ),
        upload_tool(),
        change_tool(),
        tool(
            "undo",
            "Undoes the last edits.",
            &[],
            json!({ "steps": integer("How many. Default 1.") }),
        ),
        tool(
            "redo",
            "Redoes undone edits.",
            &[],
            json!({ "steps": integer("How many. Default 1.") }),
        ),
    ]
}

fn optimize() -> Value {
    json!({
        "enum": OptimizeFor::ALL,
        "description": "Changes the avatar where nobody can see it: joins meshes that always show together, leaves out blend shapes, shader features and textures it never uses, and packs textures and meshes smaller. \"rendering\": the least work to draw, each material gets a shader of its own, which can make the file bigger. \"size\": a smaller file, materials share shaders. The edited avatar stays as it is. Default: neither.",
    })
}

fn thumbnail_view() -> Value {
    json!({
        "type": "object",
        "description": "Renders the thumbnail from this view instead; the arguments of render_avatar.",
        "properties": {
            "focus": string("Object to frame."),
            "yaw": number("Degrees around the avatar."),
            "pitch": number("Degrees from above."),
            "zoom": number("Above 1 is closer."),
            "parameters": map("Expression parameter values to pose it with."),
        },
    })
}

/// A tool that writes to the user's VRChat account.
fn writes_to_vrchat(mut t: Value) -> Value {
    t["annotations"] = json!({
        "readOnlyHint": false, "destructiveHint": true, "openWorldHint": true,
    });
    t
}

fn change_tool() -> Value {
    writes_to_vrchat(tool(
        "edit_uploaded_avatar",
        "Changes the avatar on VRChat that this one was last uploaded as (or whose ID the prefab carries), without a new build: who can use it, its name, description or thumbnail. What isn't given stays.",
        &["confirm"],
        json!({
            "confirm": boolean("true only after the user agreed to this change. Without it nothing is sent, and you learn what would happen."),
            "public": boolean("true: anyone can use it. false: only the user."),
            "name": string("Its new name."),
            "description": string("Its new description."),
            "thumbnail": string("A PNG file for its new picture."),
            "thumbnail_view": thumbnail_view(),
        }),
    ))
}

fn upload_tool() -> Value {
    let warnings = avatar::upload::WARNINGS.map(|(tag, _)| tag);
    writes_to_vrchat(tool(
        "upload_avatar",
        "Builds the avatar and uploads it to the VRChat account the VRChat app is signed in to: over the avatar it was last uploaded as (or whose ID the prefab carries), else as a new one. An update changes the build only; name, visibility and warnings stay as they are on VRChat (edit_uploaded_avatar changes the first two). Takes many minutes.",
        &["confirm"],
        json!({
            "confirm": boolean("true only after the user agreed to this upload and that they have the rights to everything in it. Without it nothing is sent, and you learn what would happen."),
            "optimize": optimize(),
            "new": boolean("Make a new avatar even if there is one to update."),
            "name": string("New avatar: its name."),
            "description": string("New avatar: its description."),
            "public": boolean("New avatar: anyone can use it. Default false."),
            "content_warnings": { "type": "array", "items": { "enum": warnings }, "description": "New avatar: VRChat's content warnings that apply." },
            "thumbnail": string("A PNG file. Default: a new avatar gets a render from the front, an update keeps its picture."),
            "thumbnail_view": thumbnail_view(),
        }),
    ))
}

fn reading_tools() -> Vec<Value> {
    vec![
        tool(
            "get_project",
            "What is open: counts, parameter budget, whether there are unsaved edits.",
            &[],
            json!({}),
        ),
        tool(
            "list_objects",
            "The avatar's objects with their components, as a tree, or every match of `filter`.",
            &[],
            json!({
                "under": string("Object to list from. Default: the root."),
                "filter": string("List objects whose path or component kinds contain this instead (\"hair\", \"PhysBone\")."),
                "depth": integer("Levels to show. Default 2."),
                "limit": integer("Most lines. Default 200."),
            }),
        ),
        tool(
            "inspect_object",
            "One object: transform, components, and its mesh's materials and blend shapes.",
            &["object"],
            json!({ "object": string(OBJECT) }),
        ),
        tool(
            "inspect_component",
            "Every field of a component with its type and value.",
            &["component"],
            json!({ "component": string(COMPONENT) }),
        ),
        tool(
            "list_materials",
            "The avatar's materials with their shaders and where they are used.",
            &[],
            json!({}),
        ),
        tool(
            "inspect_material",
            "A material's shader properties. `baked` means the shader doesn't read that property (locked shaders have most compiled in), so editing it changes nothing; it is known after a render_avatar.",
            &["material"],
            json!({
                "material": string(MATERIAL),
                "filter": string("Only properties whose name or label contains this."),
                "limit": integer("Most properties. Default 80."),
            }),
        ),
        tool(
            "list_assets",
            "Files in the package whose path contains `filter` (textures and materials to assign, for example).",
            &["filter"],
            json!({
                "filter": string("Part of the path, such as \".png\" or \"hair\"."),
                "limit": integer("Most paths. Default 100."),
            }),
        ),
        tool(
            "get_parameters",
            "The expression parameters and the synced-bit budget.",
            &[],
            json!({}),
        ),
        tool(
            "get_menu",
            "The expressions menu: `menus` with their controls (menus and controls are numbered from 0) and which one is the root.",
            &[],
            json!({}),
        ),
        tool(
            "avatar_performance",
            "VRChat's PC performance rank and the stats behind it.",
            &[],
            json!({}),
        ),
        tool(
            "render_avatar",
            "Renders the avatar as a build makes it (edits, Modular Avatar and VRCFury applied), with its real shaders, and returns the picture. The first render compiles shaders and can take minutes.",
            &[],
            json!({
                "focus": string("Object to frame. Default: the whole avatar."),
                "yaw": number("Degrees around the avatar: 0 front, 180 back. Default 0."),
                "pitch": number("Degrees from above. Default 0."),
                "zoom": number("Above 1 is closer. Default 1."),
                "parameters": map("Runs the avatar's animators for 3 seconds with these expression parameter values, {\"Hat\": 1}: how it looks with toggles on; parameters its tools add work too. Without it: as it stands in the prefab."),
                "width": integer("Pixels, up to 2048. Default 768."),
                "height": integer("Pixels, up to 2048. Default 1024."),
                "unity_tools": boolean("Also runs the user's own Unity tools (the tool folders in Unbound's settings), as a build does. Slow; without it the picture leaves them out. Default false."),
            }),
        ),
    ]
}

fn editing_tools() -> Vec<Value> {
    let addable = avatar::ADDABLE.map(|(k, _)| k);
    vec![
        tool(
            "set_object",
            "Changes an object's active state, transform or mesh renderer switch.",
            &["object"],
            json!({
                "object": string(OBJECT),
                "active": boolean("GameObject active."),
                "position": vector("Local position."),
                "rotation": vector("Local rotation in degrees (Unity's Euler angles)."),
                "scale": vector("Local scale."),
                "renderer_enabled": boolean("Its mesh renderer's enabled switch."),
            }),
        ),
        tool(
            "set_blend_shapes",
            "Sets blend shape weights of a mesh.",
            &["object", "weights"],
            json!({
                "object": string(OBJECT),
                "weights": map("Shape name to weight, 0 to 100."),
            }),
        ),
        tool(
            "set_material",
            "Changes a material's shader properties, textures or render queue. Affects everything that uses the material.",
            &["material"],
            json!({
                "material": string(MATERIAL),
                "properties": map("Property name to a number, or [r, g, b, a] / [x, y, z, w]."),
                "textures": map("Texture property name to a texture's path or GUID, or null to clear it."),
                "render_queue": integer("0 to 5000; -1 takes the shader's."),
            }),
        ),
        tool(
            "assign_material",
            "Puts another material into a mesh's material slot.",
            &["object", "slot", "material"],
            json!({
                "object": string(OBJECT),
                "slot": integer("Slot, from 0."),
                "material": string(MATERIAL),
            }),
        ),
        tool(
            "set_component",
            "Changes fields of a component (a PhysBone's pull, a contact's radius…).",
            &["component", "fields"],
            json!({
                "component": string(COMPONENT),
                "fields": map("Field name to value, as inspect_component shows them; `a.b` reaches into structs. A reference takes an object or asset path, {\"component\": id}, or null."),
            }),
        ),
        tool(
            "add_component",
            "Adds a VRChat component to an object.",
            &["object", "kind"],
            json!({
                "object": string(OBJECT),
                "kind": { "enum": addable },
                "fields": map("Starting field values; the rest get VRChat's defaults."),
            }),
        ),
        tool(
            "remove_component",
            "Removes a component.",
            &["component"],
            json!({ "component": string(COMPONENT) }),
        ),
        tool(
            "remove_object",
            "Deletes an object with its children. Animations and components that pointed at it lose their target.",
            &["object"],
            json!({ "object": string(OBJECT) }),
        ),
    ]
}

fn menu_tools() -> Vec<Value> {
    let shape = json!({
        "type": "object",
        "properties": {
            "object": string("The mesh's object."),
            "shape": string("Blend shape."),
            "off": number("Weight while off; default 0."),
            "on": number("Weight while on; default 100."),
        },
        "required": ["object", "shape"],
    });
    let parameter = json!({
        "type": "object",
        "properties": {
            "name": string("Name"),
            "type": { "enum": view::TYPES },
            "default": number("Default value"),
            "saved": boolean("Kept between worlds"),
            "synced": boolean("Synced to other players (costs bits)"),
        },
        "required": ["name"],
    });
    let control = json!({
        "type": "object",
        "description": "The control; omit to delete the one at `position`.",
        "properties": {
            "name": string("Label"),
            "type": { "enum": ["button", "toggle", "sub_menu", "two_axis_puppet", "four_axis_puppet", "radial_puppet"] },
            "parameter": string("Expression parameter it sets (puppets: optional)."),
            "value": number("Value it sets; default 1."),
            "sub_menu": integer("sub_menu only: index of the menu it opens, from get_menu."),
            "sub_parameters": strings("Puppets: the float parameters they drive. Radial 1, two-axis 2 (horizontal, vertical), four-axis 4 (up, right, down, left)."),
            "icon": string("Texture path or GUID."),
        },
        "required": ["name", "type"],
    });
    vec![
        tool(
            "add_toggle",
            "Makes a working in-game toggle: animation clips, an FX layer, an expression parameter and a menu control.",
            &["name"],
            json!({
                "name": string("Menu label."),
                "objects": strings("Objects shown while it is on."),
                "hide": strings("Objects hidden while it is on."),
                "shapes": { "type": "array", "items": shape, "description": "Blend shapes it changes." },
                "parameter": string("Expression parameter. Default: the name. An existing one is shared."),
                "default_on": boolean("Starts on. Default false."),
                "saved": boolean("Kept between worlds. Default true."),
                "synced": boolean("Other players see it. Default true."),
                "menu": string("GUID of the menu that gets it (from get_menu). Default: the root menu."),
            }),
        ),
        tool(
            "edit_parameters",
            "Adds, changes and removes expression parameters.",
            &[],
            json!({
                "set": { "type": "array", "items": parameter, "description": "Parameters to add, or to change by name (fields left out are kept)." },
                "remove": strings("Names to remove."),
            }),
        ),
        tool(
            "set_menu_control",
            "Adds, replaces or deletes one control of a menu.",
            &["menu"],
            json!({
                "menu": integer("Menu index from get_menu."),
                "position": integer("Control index to replace or delete. Omit to add at the end."),
                "control": control,
            }),
        ),
        tool(
            "add_menu",
            "Creates an empty menu and a sub-menu control that opens it.",
            &["parent", "name"],
            json!({
                "parent": integer("Index of the menu that gets the control."),
                "name": string("Name of the menu and the control."),
            }),
        ),
    ]
}
