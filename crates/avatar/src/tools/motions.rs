//! Modular Avatar's Merge Motion: blend trees and clips that always play on FX.

use std::collections::{BTreeSet, HashMap, HashSet};

use import::project::Project;
use import::yaml::Node;
use import::yaml_edit::{flag, float, local_ref, map_of, text};

use super::animators::{Animators, FX, Merge, Work};
use super::docs::{Docs, boolean, integer, items, reference, references_mut, string};
use super::modular::{MERGE_MOTION, Renames, body, components, join_paths, object};
use crate::assets::{self, template};
use crate::toggle::{CONTROLLER, CONTROLLER_BODY, MACHINE_BODY, STATE_BODY, layer};

const CLIP: i32 = 74;
const CONTROLLER_CLASS: i32 = 91;
const BLEND_TREE: i32 = 206;
const STATE: i32 = 1102;
const MACHINE: i32 = 1107;
/// `BlendTreeType` values.
const SIMPLE_1D: i64 = 0;
const DIRECT: i64 = 4;
/// A parameter that is always 1.
const ONE: &str = "__ModularAvatarInternal/One";

pub(super) fn merge(
    animators: &mut Animators,
    w: &mut Work<'_>,
    renames: &Renames,
    folder: &str,
) -> Result<(), String> {
    for (n, id) in components(w.scene, MERGE_MOTION) {
        let b = body(w.scene, id).clone();
        let name = w.scene.objects[n].name.clone();
        let Some(motion) = b.get("BlendTree").filter(|m| reference(Some(m)).is_some()) else {
            continue;
        };
        let base = match boolean(&b, "PathMode") {
            true => String::new(),
            false => {
                let root = object(w.scene, &b, "RelativePathRoot").unwrap_or(n);
                w.scene.objects[root].path.clone()
            }
        };
        let (controller, parameters) =
            controller(w.project, &name, motion).map_err(|e| format!("{name}: {e}"))?;
        let names: HashMap<String, String> = parameters
            .into_iter()
            .map(|p| (p.clone(), renames.at(w.scene, n, &p)))
            .collect();
        let (path, guid) = assets::free_path(w.project, folder, &name, "controller");
        let made = assets::native(&path, &guid, CONTROLLER, controller.to_bytes()?);
        w.project.assets.insert(guid.clone(), made);
        let merged = animators.merge(
            w,
            &Merge {
                layer: FX,
                controller: &guid,
                path: &|p| join_paths(&base, p),
                rename: &|p| names.get(p).cloned().unwrap_or_else(|| p.to_string()),
                match_write_defaults: false,
                replace: false,
                below: true,
            },
        );
        w.project.assets.remove(&guid);
        merged.map_err(|e| format!("{name}: Merge Motion: {e}"))?;
    }
    Ok(())
}

/// A controller that plays a motion all the time, and the motion's parameters.
fn controller(
    project: &Project,
    name: &str,
    motion: &Node,
) -> Result<(Docs, BTreeSet<String>), String> {
    let mut docs = Docs::default();
    let mut taking = Taking {
        project,
        docs: &mut docs,
        taken: HashSet::new(),
    };
    let motion = taking.take(motion)?;
    let parameters: BTreeSet<String> = docs
        .iter()
        .filter(|d| d.class_id == BLEND_TREE)
        .flat_map(|d| parameters(&d.body))
        .map(str::to_string)
        .collect();

    let always = map_of([
        ("serializedVersion", text(2)),
        ("m_Motion", motion),
        ("m_Threshold", text(0)),
        ("m_TimeScale", text(1)),
        ("m_CycleOffset", text(0)),
        ("m_DirectBlendParameter", text(ONE)),
        ("m_Mirror", text(0)),
    ]);
    let tree = map_of([
        ("m_Name", text(name)),
        ("m_Childs", Node::Seq(vec![always])),
        ("m_BlendParameter", text(ONE)),
        ("m_BlendParameterY", text(ONE)),
        ("m_UseAutomaticThresholds", text(0)),
        ("m_NormalizedBlendValues", text(0)),
        ("m_BlendType", text(DIRECT)),
    ]);
    let [tree_id, state_id, machine_id] =
        ["tree", "state", "machine"].map(|part| docs.free_id(&["merge motion", part]));
    docs.push(BLEND_TREE, tree_id, "BlendTree", tree);
    let mut state = template(STATE_BODY);
    state.set("m_Name", text(name));
    state.set("m_WriteDefaultValues", flag(true));
    state.set("m_Motion", local_ref(tree_id));
    docs.push(STATE, state_id, "AnimatorState", state);
    let mut machine = template(MACHINE_BODY);
    let child = map_of([
        ("serializedVersion", text(1)),
        ("m_State", local_ref(state_id)),
    ]);
    machine.set("m_Name", text(name));
    machine.set("m_ChildStates", Node::Seq(vec![child]));
    machine.set("m_DefaultState", local_ref(state_id));
    docs.push(MACHINE, machine_id, "AnimatorStateMachine", machine);
    let mut body = template(CONTROLLER_BODY);
    body.set("m_Name", text(name));
    let layers = vec![layer(name, machine_id, CONTROLLER)];
    body.set("m_AnimatorLayers", Node::Seq(layers));
    let zeros = parameters.iter().filter(|p| *p != ONE);
    let zeros = zeros.map(|p| number(p, 0.0));
    let declared = std::iter::once(number(ONE, 1.0)).chain(zeros).collect();
    body.set("m_AnimatorParameters", Node::Seq(declared));
    docs.push(CONTROLLER_CLASS, CONTROLLER, "AnimatorController", body);
    Ok((docs, parameters))
}

fn number(name: &str, default: f32) -> Node {
    const FLOAT: i32 = 1;
    map_of([
        ("m_Name", text(name)),
        ("m_Type", text(FLOAT)),
        ("m_DefaultFloat", float(default)),
        ("m_DefaultInt", text(0)),
        ("m_DefaultBool", text(0)),
        ("m_Controller", local_ref(0)),
    ])
}

/// The parameters a blend tree itself reads.
fn parameters(tree: &Node) -> Vec<&str> {
    let kind = integer(tree, "m_BlendType");
    let mut out = Vec::new();
    if kind == DIRECT {
        let children = items(tree, "m_Childs").iter();
        out.extend(children.map(|c| string(c, "m_DirectBlendParameter")));
    } else {
        out.push(string(tree, "m_BlendParameter"));
        if kind != SIMPLE_1D {
            out.push(string(tree, "m_BlendParameterY"));
        }
    }
    out.retain(|p| !p.is_empty());
    out
}

/// Copies blend trees of other assets into a controller's, where they are looked for.
struct Taking<'a> {
    project: &'a Project,
    docs: &'a mut Docs,
    /// Assets copied, or being copied.
    taken: HashSet<String>,
}

impl Taking<'_> {
    /// The reference to use for a motion instead of `motion`.
    fn take(&mut self, motion: &Node) -> Result<Node, String> {
        let Some((id, Some(guid))) = reference(Some(motion)) else {
            return Ok(motion.clone());
        };
        let new_id = |id: i64| {
            let parts = ["taken motion", guid, &id.to_string()];
            assets::file_id(&parts, |_| false)
        };
        if self.taken.contains(guid) {
            return Ok(local_ref(new_id(id)));
        }
        let missing = "its motion isn't in the package";
        let Some(source) = self.project.documents(guid).map_err(|_| missing)? else {
            return Err(missing.into());
        };
        let is_tree = source
            .iter()
            .any(|d| d.file_id == id && d.class_id == BLEND_TREE);
        if !is_tree {
            return Ok(motion.clone());
        }
        self.taken.insert(guid.to_string());
        let own: HashSet<i64> = source.iter().map(|d| d.file_id).collect();
        for d in source {
            if ![BLEND_TREE, CLIP].contains(&d.class_id) {
                continue;
            }
            let mut body = d.body;
            let mut failed = None;
            references_mut(&mut body, &mut |r| {
                let new = match reference(Some(r)) {
                    Some((id, None)) if own.contains(&id) => Ok(local_ref(new_id(id))),
                    Some(_) if d.class_id == BLEND_TREE => self.take(r),
                    _ => return,
                };
                match new {
                    Ok(new) => *r = new,
                    Err(e) => failed = Some(e),
                }
            });
            if let Some(e) = failed {
                return Err(e);
            }
            self.docs
                .push(d.class_id, new_id(d.file_id), &d.type_name, body);
        }
        Ok(local_ref(new_id(id)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tree_reads_the_parameters_of_its_kind() {
        let tree = |kind: i64| {
            let child = map_of([("m_DirectBlendParameter", text("Direct"))]);
            map_of([
                ("m_BlendType", text(kind)),
                ("m_BlendParameter", text("X")),
                ("m_BlendParameterY", text("Y")),
                ("m_Childs", Node::Seq(vec![child])),
            ])
        };
        assert_eq!(parameters(&tree(SIMPLE_1D)), ["X"]);
        assert_eq!(parameters(&tree(2)), ["X", "Y"]);
        assert_eq!(parameters(&tree(DIRECT)), ["Direct"]);
    }
}
