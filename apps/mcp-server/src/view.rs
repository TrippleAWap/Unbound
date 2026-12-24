//! What the inspection tools show of a session, as JSON.

use avatar::{FieldKind, MAX_PARAMETER_BITS, Session, param_bits};
use import::controller::ExpressionParameter;
use renderer::uniforms::euler_from_quat;
use serde_json::{Map, Value, json};

/// File IDs don't fit the doubles JavaScript clients read numbers into: they travel as text.
pub fn ids_to_text(v: &mut Value) {
    each_id(v, &|v| {
        if let Some(n) = v.as_i64() {
            *v = json!(n.to_string());
        }
    });
}

/// The reverse of [`ids_to_text`], for arguments.
pub fn ids_to_numbers(v: &mut Value) {
    each_id(v, &|v| {
        if let Some(n) = v.as_str().and_then(|s| s.parse::<i64>().ok()) {
            *v = json!(n);
        }
    });
}

fn each_id(v: &mut Value, f: &dyn Fn(&mut Value)) {
    match v {
        Value::Object(o) => {
            for (k, v) in o {
                if k == "component" {
                    f(v);
                } else {
                    each_id(v, f);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|v| each_id(v, f)),
        _ => {}
    }
}

pub fn asset_path(s: &Session, guid: &str) -> String {
    let a = s.project().assets.get(guid);
    a.map_or_else(|| guid.to_string(), |a| a.path.clone())
}

/// What the tools call a material: its path, and its file ID when others share the file.
fn material_path(s: &Session, key: &str) -> String {
    let (guid, id) = import::avatar::split_material_key(key);
    let path = asset_path(s, guid);
    id.map_or(path.clone(), |id| format!("{path}:{id}"))
}

pub fn summary(s: &Session) -> Value {
    let av = s.avatar();
    let bits: u32 = s.parameters().iter().map(param_bits).sum();
    let mut counts: std::collections::BTreeMap<&str, usize> = Default::default();
    for c in s.components() {
        *counts.entry(c.kind.as_str()).or_default() += 1;
    }
    json!({
        "package": s.package().display().to_string(),
        "prefab": s.prefab(),
        "avatars_in_package": avatar::avatar_prefabs(s.project()),
        "objects": av.nodes.len(),
        "materials": av.materials.len(),
        "components": counts,
        "expression_parameters": s.parameters().len(),
        "parameter_bits": format!("{bits} of {MAX_PARAMETER_BITS}"),
        "uploads_to": s.blueprint(),
        "edits": s.ops().len(),
        "unsaved_changes": s.dirty(),
        "import_warnings": av.warnings,
    })
}

/// Objects below `root`, one per line, indented; `depth` levels deep.
pub fn tree(s: &Session, root: usize, depth: usize, limit: usize) -> String {
    let av = s.avatar();
    let mut out = String::new();
    let mut stack = vec![(root, 0usize)];
    let mut shown = 0;
    while let Some((n, d)) = stack.pop() {
        if shown == limit {
            out.push_str("… more; narrow with `under`, `filter` or `depth`\n");
            break;
        }
        shown += 1;
        let node = &av.nodes[n];
        let hidden = if d < depth || node.children.is_empty() {
            String::new()
        } else {
            format!("  (+{} children)", node.children.len())
        };
        out.push_str(&format!(
            "{}{}{}{hidden}\n",
            "  ".repeat(d),
            node.name,
            tags(s, n)
        ));
        if d < depth {
            stack.extend(node.children.iter().rev().map(|&c| (c, d + 1)));
        }
    }
    out
}

/// Objects whose path contains `filter`, by address.
pub fn matches(s: &Session, filter: &str, limit: usize) -> String {
    let filter = filter.to_lowercase();
    let av = s.avatar();
    let hits: Vec<usize> = (0..av.nodes.len())
        .filter(|&n| {
            av.path(n).to_lowercase().contains(&filter)
                || (s.components().iter())
                    .any(|c| c.node == n && c.kind.to_lowercase().contains(&filter))
        })
        .collect();
    let mut out = String::new();
    for &n in hits.iter().take(limit) {
        out.push_str(&format!("{}{}\n", s.address(n), tags(s, n)));
    }
    if hits.len() > limit {
        out.push_str(&format!("… {} more\n", hits.len() - limit));
    }
    if hits.is_empty() {
        out.push_str("no object matches\n");
    }
    out
}

/// What is on an object, in brackets.
fn tags(s: &Session, n: usize) -> String {
    let node = &s.avatar().nodes[n];
    let mut t: Vec<String> = Vec::new();
    if !node.active {
        t.push("inactive".into());
    }
    t.extend(
        s.components()
            .iter()
            .filter(|c| c.node == n)
            .map(|c| c.kind.clone()),
    );
    if t.is_empty() {
        String::new()
    } else {
        format!("  [{}]", t.join(", "))
    }
}

pub fn object(s: &Session, n: usize) -> Value {
    let av = s.avatar();
    let node = &av.nodes[n];
    let mut out = json!({
        "object": s.address(n),
        "name": node.name,
        "active": node.active,
        "visible": av.active_in_hierarchy(n),
        "position": node.position,
        "rotation": euler_from_quat(node.rotation),
        "scale": node.scale,
        "children": node.children.iter().map(|&c| s.address(c)).collect::<Vec<_>>(),
        "components": s.components().iter().filter(|c| c.node == n).map(|c| json!({
            "component": c.id.to_string(), "kind": c.kind, "enabled": c.enabled,
        })).collect::<Vec<_>>(),
    });
    if let Some(ri) = av.renderers.iter().position(|r| r.node == n) {
        let r = &av.renderers[ri];
        let shapes = s.blend_shapes(ri);
        let set: Map<String, Value> = shapes
            .iter()
            .zip(&r.blend_shape_weights)
            .filter(|(_, w)| **w != 0.0)
            .map(|(n, w)| (n.clone(), json!(w)))
            .collect();
        let mesh = r.mesh.as_ref().and_then(|(g, _)| av.meshes.get(g));
        let materials = r.materials.iter().map(|g| match g {
            Some(g) => json!(material_path(s, g)),
            None => Value::Null,
        });
        out["renderer"] = json!({
            "enabled": r.enabled,
            "mesh": mesh.map(|m| m.name.clone()),
            "triangles": mesh.map_or(0, |m| m.indices.len() / 3),
            "materials": materials.collect::<Vec<_>>(),
            "blend_shapes_set": set,
            "blend_shapes": shapes,
        });
    }
    out
}

pub fn component(s: &Session, id: i64) -> Result<Value, String> {
    let c = s.component(id)?;
    let fields: Map<String, Value> = s
        .component_fields(id)?
        .into_iter()
        .map(|f| {
            let kind = match &f.kind {
                FieldKind::Bool => "bool".into(),
                FieldKind::Int => "int".into(),
                FieldKind::Float => "float".into(),
                FieldKind::Text => "text".into(),
                FieldKind::Vector(parts) => format!("vector ({})", parts.join(", ")),
                FieldKind::Reference(class) => format!("reference to a {class}"),
                FieldKind::List(_) => "list".into(),
                FieldKind::Struct => "struct".into(),
            };
            let mut v = json!({ "type": kind, "value": f.value });
            if !f.options.is_empty() {
                let options: Vec<String> = f
                    .options
                    .iter()
                    .map(|(v, n)| format!("{v} = {n}"))
                    .collect();
                v["options"] = json!(options);
            }
            (f.name, v)
        })
        .collect();
    let mut out = json!({
        "component": c.id, "kind": c.kind, "object": s.address(c.node), "enabled": c.enabled,
        "fields": fields,
    });
    ids_to_text(&mut out);
    Ok(out)
}

pub fn materials(s: &Session) -> Value {
    let av = s.avatar();
    let list = av.materials.iter().map(|(g, m)| {
        let users: Vec<String> = av
            .renderers
            .iter()
            .flat_map(|r| {
                let slots = r.materials.iter().enumerate();
                slots
                    .filter(|(_, x)| x.as_deref() == Some(g))
                    .map(|(slot, _)| format!("{} slot {slot}", s.address(r.node)))
                    .collect::<Vec<_>>()
            })
            .collect();
        json!({
            "material": material_path(s, g),
            "shader": m.shader.as_deref().map(|g| asset_path(s, g)),
            "used_by": users,
        })
    });
    Value::Array(list.collect())
}

/// Paths of the package's files containing `filter`.
pub fn assets(s: &Session, filter: &str, limit: usize) -> String {
    let filter = filter.to_lowercase();
    let mut paths: Vec<&str> = s
        .project()
        .assets
        .values()
        .filter(|x| x.data.is_some() && x.path.to_lowercase().contains(&filter))
        .map(|x| x.path.as_str())
        .collect();
    paths.sort_unstable();
    let more = paths.len().saturating_sub(limit);
    paths.truncate(limit);
    let mut out = paths.join("\n");
    if more > 0 {
        out.push_str(&format!("\n… {more} more"));
    }
    out
}

/// `value_type`s by name.
pub const TYPES: [&str; 3] = ["int", "float", "bool"];

pub fn parameters(list: &[ExpressionParameter]) -> Value {
    let bits: u32 = list.iter().map(param_bits).sum();
    json!({
        "synced_bits": bits,
        "limit": MAX_PARAMETER_BITS,
        "parameters": list.iter().map(|p| json!({
            "name": p.name,
            "type": TYPES.get(p.value_type as usize).unwrap_or(&"unknown"),
            "default": p.default,
            "saved": p.saved,
            "synced": p.synced,
        })).collect::<Vec<_>>(),
    })
}

pub fn performance(s: &Session) -> Value {
    let stats = avatar::perf::stats(s);
    json!({
        "pc_rank": avatar::perf::overall(&stats).name(),
        "note": "The rank is the worst stat's. Texture memory is not counted here (render_avatar reports it).",
        "stats": stats.iter().map(|x| json!({
            "stat": x.name, "value": x.value, "rank": x.rank().name(),
            "limits_excellent_good_medium_poor": x.limits,
        })).collect::<Vec<_>>(),
    })
}
