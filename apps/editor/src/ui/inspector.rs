//! The inspector: the selected object's transform, mesh, materials and components, editable; and
//! the same sections as panels of their own.

use std::collections::{BTreeSet, HashMap, HashSet};

use avatar::{Field, FieldKind, MaterialProperty, Op, PropertyKind, PropertyValue, Session};
use egui::{
    Align, Align2, CornerRadius, DragValue, FontId, Frame, Layout, Margin, Rect, RichText, Sense,
    Stroke, Ui, vec2,
};
use renderer::uniforms::{euler_deg, euler_from_quat};
use serde_json::{Value, json};

use super::widgets::{self, button, elide, kv, switch, thousands};
use super::{Editor, Edits, dock};
use crate::dock::Pin;
use crate::icons;
use crate::project::Loaded;
use crate::theme::{Palette, semibold, size};

/// Width of the row labels.
const LABEL: f32 = 104.0;

/// Values a reference can take, kept while their menu is open: listing them walks the avatar.
#[derive(Default)]
pub struct Picker {
    filter: String,
    /// What `options` were listed for: the menu and the session revision.
    key: Option<(egui::Id, u64)>,
    options: Vec<(String, Value)>,
}

impl Picker {
    /// A button showing `text` that opens a searchable list of what a reference to a `class`
    /// can be. Returns the one picked.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        id: impl egui::AsIdSalt,
        s: &Session,
        class: &str,
        text: &str,
        none: bool,
    ) -> Option<Value> {
        self.choose(ui, id, s.revision(), text, none, || {
            s.reference_options(class)
        })
    }

    /// The same for any list of labels and values.
    pub fn choose(
        &mut self,
        ui: &mut Ui,
        id: impl egui::AsIdSalt,
        revision: u64,
        text: &str,
        none: bool,
        options: impl FnOnce() -> Vec<(String, Value)>,
    ) -> Option<Value> {
        use egui::containers::menu::{MenuButton, MenuConfig};
        let mut picked = None;
        let id = ui.scope_id().with(id);
        ui.push_id(id, |ui| {
            let w = ui.available_width();
            let b = egui::Button::new(RichText::new(elide(text, (w / 7.0) as usize)).size(12.0))
                .min_size(vec2(w, size::CONTROL));
            let config =
                MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
            let (r, _) = MenuButton::from_button(b).config(config).ui(ui, |ui| {
                ui.set_width(340.0);
                if self.key != Some((id, revision)) {
                    self.key = Some((id, revision));
                    self.options = options();
                    self.filter.clear();
                }
                let find = ui.add(
                    egui::TextEdit::singleline(&mut self.filter)
                        .hint_text("Search…")
                        .desired_width(f32::INFINITY),
                );
                if !find.has_focus() && !find.lost_focus() {
                    find.request_focus();
                }
                let f = self.filter.to_lowercase();
                let hits: Vec<&(String, Value)> = self
                    .options
                    .iter()
                    .filter(|(l, _)| l.to_lowercase().contains(&f))
                    .collect();
                if none && ui.selectable_label(false, "None").clicked() {
                    picked = Some(Value::Null);
                    ui.close();
                }
                egui::ScrollArea::vertical().max_height(280.0).show_rows(
                    ui,
                    20.0,
                    hits.len(),
                    |ui, range| {
                        for (label, v) in &hits[range] {
                            // The end of a path tells more than its start.
                            let n = label.chars().count();
                            let short: String = if n > 50 {
                                let tail = label.chars().skip(n - 49);
                                std::iter::once('…').chain(tail).collect()
                            } else {
                                label.clone()
                            };
                            let r = ui.selectable_label(false, short);
                            if r.on_hover_text(label).clicked() {
                                picked = Some(v.clone());
                                ui.close();
                            }
                        }
                    },
                );
                if hits.is_empty() {
                    ui.label(RichText::new("Nothing fits").size(12.0));
                }
            });
            r.on_hover_text(text);
        });
        picked
    }
}

/// Inspector state, with what it shows of the selected object cached by session revision.
#[derive(Default)]
pub struct InspectorUi {
    key: Option<(u64, usize)>,
    /// Fields per component of the object.
    pub fields: Vec<(i64, Vec<Field>)>,
    /// Properties per material, and those its compiled shader reads.
    materials: HashMap<String, (Vec<MaterialProperty>, Option<BTreeSet<String>>)>,
    pub picker: Picker,
    shapes: String,
    properties: String,
    /// List material properties that are compiled into a locked shader as constants.
    baked: bool,
    /// The angles typed for a rotation: a quaternion alone doesn't say which.
    euler: Option<(usize, [f32; 4], [f32; 3])>,
}

impl InspectorUi {
    /// Reads the object again after an edit or a new selection.
    pub fn refresh(&mut self, s: &Session, n: usize) {
        let key = Some((s.revision(), n));
        if self.key == key {
            return;
        }
        self.key = key;
        self.materials.clear();
        self.fields = s
            .components()
            .iter()
            .filter(|c| c.node == n)
            .map(|c| (c.id, s.component_fields(c.id).unwrap_or_default()))
            .collect();
    }

    /// The shader reads change with the scene, not the session.
    pub fn forget(&mut self) {
        self.key = None;
    }
}

impl Editor {
    pub(super) fn inspector(&mut self, ui: &mut Ui) {
        let p = self.pal;
        let Editor {
            project,
            inspect: st,
            scene,
            edits,
            ..
        } = self;
        let Some(pr) = project.as_deref_mut() else {
            return;
        };
        let Some(n) = scene.selected else {
            Frame::new()
                .inner_margin(Margin::same(size::PAD))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("Select an object in the hierarchy or click it in the view.")
                            .color(p.mute),
                    );
                });
            return;
        };
        st.refresh(&pr.session, n);
        let mut toggle = false;
        egui::ScrollArea::vertical()
            .id_salt(n)
            .auto_shrink(false)
            .show(ui, |ui| {
                object_section(ui, &p, pr, n, edits, &mut toggle);
                transform_section(ui, &p, pr, n, st, &mut scene.collapsed, edits);
                mesh_section(ui, &p, pr, n, st, &mut scene.collapsed, edits);
                components(ui, &p, pr, n, st, &mut scene.collapsed, edits);
            });
        if toggle {
            let object = pr.session.address(n);
            self.new_toggle(vec![object]);
        }
    }

    /// One section in a panel of its own.
    pub(super) fn pinned(&mut self, ui: &mut Ui, pin: &Pin) {
        let p = &self.pal;
        let edits = &mut self.edits;
        let Some(pr) = self.project.as_deref_mut() else {
            return;
        };
        let st = self.pins.entry(pin.clone()).or_default();
        let node = |pr: &Loaded, id: i64| {
            let nodes = &pr.avatar().nodes;
            nodes.iter().position(|n| n.game_object_id == id)
        };
        let shown = match pin {
            Pin::Transform(id) => node(pr, *id).map(|n| {
                scrolled(ui, |ui| transform_body(ui, p, pr, n, st, edits));
            }),
            Pin::Shapes(id) => node(pr, *id)
                .and_then(|n| pr.avatar().renderers.iter().position(|r| r.node == n))
                .map(|ri| body(ui, |ui| shapes_body(ui, p, pr, ri, st, edits, true))),
            Pin::Material(g) => pr.avatar().materials.contains_key(g).then(|| {
                // No object: only the material is read again after an edit.
                st.refresh(&pr.session, usize::MAX);
                body(ui, |ui| material_body(ui, p, pr, g, st, edits, true));
            }),
            Pin::Component(id) => pr.session.component(*id).ok().map(|c| c.node).map(|n| {
                st.refresh(&pr.session, n);
                scrolled(ui, |ui| {
                    component_body(ui, p, &pr.session, *id, st, edits);
                });
            }),
        };
        if shown.is_none() {
            body(ui, |ui| {
                ui.label(RichText::new("The avatar no longer has this.").color(p.mute));
            });
        }
    }
}

fn scrolled(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let area = egui::ScrollArea::vertical().auto_shrink(false);
    area.show(ui, |ui| body(ui, add));
}

/// What of an object can have a panel of its own.
pub(super) fn pins(pr: &Loaded, n: usize) -> Vec<(String, Pin)> {
    let s = &pr.session;
    let av = s.avatar();
    let object = av.nodes[n].game_object_id;
    let mut out = vec![("Transform".to_string(), Pin::Transform(object))];
    let mesh = av.renderers.iter().position(|r| r.node == n);
    if let Some(ri) = mesh {
        if !s.blend_shapes(ri).is_empty() {
            out.push(("Blend shapes".into(), Pin::Shapes(object)));
        }
        for g in av.renderers[ri].materials.iter().flatten() {
            let pin = Pin::Material(g.clone());
            if let Some(m) = av.materials.get(g)
                && !out.iter().any(|(_, p)| *p == pin)
            {
                out.push((format!("Material · {}", m.material.name), pin));
            }
        }
    }
    let own = mesh.map(|ri| av.renderers[ri].component_id);
    let components = s.components().iter();
    let listed = components.filter(|c| c.node == n && Some(c.id) != own);
    out.extend(listed.map(|c| (title(&c.kind), Pin::Component(c.id))));
    out
}

fn object_section(
    ui: &mut Ui,
    p: &Palette,
    pr: &Loaded,
    n: usize,
    edits: &mut Edits,
    toggle: &mut bool,
) {
    let s = &pr.session;
    let av = s.avatar();
    let node = &av.nodes[n];
    section(ui, p, |ui| {
        ui.horizontal(|ui| {
            let mut active = node.active;
            if switch(ui, p, &mut active).on_hover_text("Active").changed() {
                edits.push(Op::SetActive {
                    object: s.address(n),
                    active,
                });
            }
            ui.label(
                RichText::new(elide(&node.name, 26))
                    .family(semibold())
                    .size(13.0)
                    .color(p.fg),
            )
            .on_hover_text(&node.name);
        });
        let hidden = if !av.active_in_hierarchy(n) && node.active {
            " · hidden by a parent"
        } else {
            ""
        };
        let count = s.components().iter().filter(|c| c.node == n).count();
        ui.label(
            RichText::new(format!(
                "{count} component{}{hidden}",
                if count == 1 { "" } else { "s" }
            ))
            .size(12.0)
            .color(p.mute),
        );
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if n != 0 && ui.button("Toggle…").clicked() {
                *toggle = true;
            }
            ui.menu_button("Add component", |ui| {
                for (kind, _) in avatar::ADDABLE {
                    if ui.button(title(kind)).clicked() {
                        edits.push(Op::AddComponent {
                            object: s.address(n),
                            kind: kind.into(),
                            fields: Default::default(),
                            id: None,
                        });
                    }
                }
            });
            if n != 0 {
                ui.menu_button("Delete…", |ui| {
                    let below = descendants(av, n);
                    let what = match below {
                        0 => "Delete this object".to_string(),
                        1 => "Delete it and its child".to_string(),
                        k => format!("Delete it and the {k} objects below"),
                    };
                    if ui.button(what).clicked() {
                        edits.push(Op::RemoveObject {
                            object: s.address(n),
                        });
                    }
                });
            }
        });
    });
}

fn descendants(av: &import::avatar::Avatar, n: usize) -> usize {
    let children = &av.nodes[n].children;
    children.iter().map(|&c| 1 + descendants(av, c)).sum()
}

fn transform_section(
    ui: &mut Ui,
    p: &Palette,
    pr: &Loaded,
    n: usize,
    st: &mut InspectorUi,
    collapsed: &mut HashSet<String>,
    edits: &mut Edits,
) {
    let pin = Pin::Transform(pr.avatar().nodes[n].game_object_id);
    if component(ui, p, collapsed, "Transform", "", Some(pin)) {
        body(ui, |ui| transform_body(ui, p, pr, n, st, edits));
    }
}

fn transform_body(
    ui: &mut Ui,
    p: &Palette,
    pr: &Loaded,
    n: usize,
    st: &mut InspectorUi,
    edits: &mut Edits,
) {
    let s = &pr.session;
    let node = &s.avatar().nodes[n];
    let mut op = |position, rotation, scale| {
        edits.live(Op::SetTransform {
            object: s.address(n),
            position,
            rotation,
            scale,
        });
    };
    let mut position = node.position;
    if drags(ui, p, "Position", &mut position, 0.002) {
        op(Some(position), None, None);
    }
    let mut angles = match st.euler {
        Some((m, q, e)) if m == n && q == node.rotation => e,
        _ => euler_from_quat(node.rotation),
    };
    if drags(ui, p, "Rotation", &mut angles, 0.5) {
        let q = euler_deg(angles);
        st.euler = Some((n, q, angles));
        op(None, Some(q), None);
    }
    let mut scale = node.scale;
    if drags(ui, p, "Scale", &mut scale, 0.005) {
        op(None, None, Some(scale));
    }
}

/// Three numbers in a row; whether one changed.
fn drags(ui: &mut Ui, p: &Palette, label: &str, v: &mut [f32; 3], speed: f64) -> bool {
    row(ui, p, label, "", |ui| {
        let w = (ui.available_width() - 8.0) / 3.0;
        ui.spacing_mut().item_spacing.x = 4.0;
        let mut changed = false;
        for x in v {
            changed |= ui
                .add_sized(
                    vec2(w, size::CONTROL),
                    DragValue::new(x)
                        .speed(speed)
                        .max_decimals(3)
                        .update_while_editing(false),
                )
                .changed();
        }
        changed
    })
}

fn mesh_section(
    ui: &mut Ui,
    p: &Palette,
    pr: &mut Loaded,
    n: usize,
    st: &mut InspectorUi,
    collapsed: &mut HashSet<String>,
    edits: &mut Edits,
) {
    let av = pr.session.avatar();
    let Some(ri) = av.renderers.iter().position(|r| r.node == n) else {
        return;
    };
    let r = av.renderers[ri].clone();
    let object = pr.session.address(n);
    let mesh = r.mesh.as_ref().and_then(|(g, _)| av.meshes.get(g)).cloned();
    let tris = mesh.as_ref().map_or(0, |m| m.indices.len() / 3);
    let facts = format!("{} tris", thousands(tris));
    let title = if r.skinned { "Skinned mesh" } else { "Mesh" };
    if component(ui, p, collapsed, title, &facts, None) {
        body(ui, |ui| {
            row(ui, p, "Enabled", "", |ui| {
                let mut enabled = r.enabled;
                if switch(ui, p, &mut enabled).changed() {
                    edits.push(Op::SetRendererEnabled {
                        object: object.clone(),
                        enabled,
                    });
                }
            });
            let name = mesh.as_ref().map_or("missing".into(), |m| m.name.clone());
            kv(ui, p, "Mesh", elide(&name, 28));
            if r.skinned {
                kv(ui, p, "Bones", r.bones.len().to_string());
            }
        });
    }
    let shapes = pr.session.blend_shapes(ri);
    if !shapes.is_empty() {
        let set = r.blend_shape_weights.iter().filter(|w| **w != 0.0).count();
        let facts = format!("{} · {set} set", shapes.len());
        if component(
            ui,
            p,
            collapsed,
            "Blend shapes",
            &facts,
            Some(Pin::Shapes(pr.avatar().nodes[n].game_object_id)),
        ) {
            body(ui, |ui| shapes_body(ui, p, pr, ri, st, edits, false));
        }
    }
    for (slot, g) in r.materials.iter().enumerate() {
        material_section(ui, p, pr, &object, slot, g.as_deref(), st, collapsed, edits);
    }
}

/// The blend shapes of a renderer, in a list as tall as the panel when it is to `fill` it.
fn shapes_body(
    ui: &mut Ui,
    p: &Palette,
    pr: &Loaded,
    ri: usize,
    st: &mut InspectorUi,
    edits: &mut Edits,
    fill: bool,
) {
    let r = &pr.avatar().renderers[ri];
    let object = pr.session.address(r.node);
    let shapes = pr.session.blend_shapes(ri);
    if shapes.len() > 8 {
        search(ui, &mut st.shapes);
    }
    let f = st.shapes.to_lowercase();
    let mut hits: Vec<usize> = (0..shapes.len())
        .filter(|&i| shapes.len() <= 8 || shapes[i].to_lowercase().contains(&f))
        .collect();
    // Without a search, those in use come first.
    if f.is_empty() {
        hits.sort_by_key(|&i| r.blend_shape_weights.get(i).is_none_or(|w| *w == 0.0));
    }
    let height = (hits.len() as f32 * 30.0).min(if fill { f32::INFINITY } else { 260.0 });
    egui::ScrollArea::vertical()
        .id_salt("shapes")
        .max_height(height)
        .show_rows(ui, 22.0, hits.len(), |ui, range| {
            for &i in &hits[range] {
                let mut w = r.blend_shape_weights.get(i).copied().unwrap_or(0.0);
                row(ui, p, &shapes[i], &shapes[i], |ui| {
                    ui.spacing_mut().slider_width = ui.available_width() - 76.0;
                    let slider = egui::Slider::new(&mut w, 0.0..=100.0)
                        .clamping(egui::SliderClamping::Never)
                        .max_decimals(1)
                        .update_while_editing(false);
                    if ui.add(slider).changed() {
                        edits.live(Op::SetBlendShape {
                            object: object.clone(),
                            shape: shapes[i].clone(),
                            weight: w,
                        });
                    }
                });
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn material_section(
    ui: &mut Ui,
    p: &Palette,
    pr: &mut Loaded,
    object: &str,
    slot: usize,
    guid: Option<&str>,
    st: &mut InspectorUi,
    collapsed: &mut HashSet<String>,
    edits: &mut Edits,
) {
    let material = guid.and_then(|g| pr.avatar().materials.get(g)).cloned();
    let name = material
        .as_ref()
        .map_or("none".to_string(), |m| m.material.name.clone());
    let open = ui
        .push_id(("material", slot), |ui| {
            component(
                ui,
                p,
                collapsed,
                &format!("Material {slot} · {name}"),
                "",
                guid.map(|g| Pin::Material(g.into())),
            )
        })
        .inner;
    if !open {
        return;
    }
    body(ui, |ui| {
        row(ui, p, "Material", "", |ui| {
            let id = ("material slot", slot);
            let picked = (st.picker).show(ui, id, &pr.session, "Material", &name, false);
            if let Some(path) = picked.as_ref().and_then(|v| v["asset"].as_str()) {
                edits.push(Op::SetMaterialSlot {
                    object: object.to_string(),
                    slot,
                    material: path.to_string(),
                });
            }
        });
        if let Some(guid) = guid.filter(|_| material.is_some()) {
            ui.push_id(("material", slot), |ui| {
                material_body(ui, p, pr, guid, st, edits, false);
            });
        }
    });
}

/// A material's shader, queue and properties.
fn material_body(
    ui: &mut Ui,
    p: &Palette,
    pr: &mut Loaded,
    guid: &str,
    st: &mut InspectorUi,
    edits: &mut Edits,
    fill: bool,
) {
    let Some(m) = pr.avatar().materials.get(guid).cloned() else {
        return;
    };
    let shader = m
        .shader
        .as_ref()
        .map_or("none".into(), |s| asset_name(&pr.session, s));
    kv(ui, p, "Shader", elide(&shader, 26));
    row(ui, p, "Render queue", "−1: the shader's own", |ui| {
        let mut queue = m.material.custom_render_queue;
        let r = ui.add(
            DragValue::new(&mut queue)
                .range(-1..=5000)
                .update_while_editing(false),
        );
        if r.changed() {
            edits.live(Op::SetRenderQueue {
                material: guid.to_string(),
                queue,
            });
        }
    });
    if !st.materials.contains_key(guid) {
        let list = pr.session.material_properties(guid).unwrap_or_default();
        let reads = pr.scene.material_reads(guid);
        st.materials.insert(guid.to_string(), (list, reads));
    }
    let (list, reads) = &st.materials[guid];
    let works = |x: &MaterialProperty| reads.as_ref().is_none_or(|r| r.contains(&x.name));
    search(ui, &mut st.properties);
    let baked = list.iter().filter(|x| !x.hidden && !works(x)).count();
    if baked > 0 {
        ui.checkbox(
                &mut st.baked,
                RichText::new(format!("Show {baked} the shader doesn't read"))
                    .size(12.0)
                    .color(p.mute),
            )
            .on_hover_text(
                "A locked shader has most properties compiled in, so changing them does nothing until it is unlocked and locked again in Unity",
            );
    }
    let f = st.properties.to_lowercase();
    let hits: Vec<&MaterialProperty> = list
        .iter()
        .filter(|x| !x.hidden && (st.baked || works(x)))
        .filter(|x| {
            f.is_empty()
                || x.label.to_lowercase().contains(&f)
                || x.name.to_lowercase().contains(&f)
        })
        .collect();
    if hits.is_empty() {
        ui.label(
            RichText::new("No property matches")
                .size(12.0)
                .color(p.mute),
        );
    }
    let height = (hits.len() as f32 * 30.0).min(if fill { f32::INFINITY } else { 360.0 });
    egui::ScrollArea::vertical()
        .id_salt("properties")
        .max_height(height)
        .show_rows(ui, 22.0, hits.len(), |ui, range| {
            for x in &hits[range] {
                let label = if x.label.is_empty() {
                    &x.name
                } else {
                    &x.label
                };
                row(ui, p, label, &x.name, |ui| {
                    property(ui, &pr.session, guid, x, &mut st.picker, edits);
                });
            }
        });
}

fn property(
    ui: &mut Ui,
    s: &Session,
    guid: &str,
    x: &MaterialProperty,
    picker: &mut Picker,
    edits: &mut Edits,
) {
    let mut set = |value| {
        edits.live(Op::SetMaterialProperty {
            material: guid.to_string(),
            property: x.name.clone(),
            value,
        });
    };
    match x.kind {
        PropertyKind::Texture(_) => {
            let text = x
                .texture
                .as_ref()
                .map_or("None".to_string(), |g| asset_name(s, g));
            if let Some(v) = picker.show(ui, &x.name, s, "Texture2D", &text, true) {
                edits.push(Op::SetMaterialTexture {
                    material: guid.to_string(),
                    property: x.name.clone(),
                    texture: v["asset"].as_str().map(str::to_string),
                });
            }
        }
        PropertyKind::Color => {
            let mut c = x.value;
            if color(ui, &mut c) {
                set(PropertyValue::Vector(c));
            }
        }
        PropertyKind::Vector => {
            let mut v = x.value;
            let w = (ui.available_width() - 12.0) / 4.0;
            ui.spacing_mut().item_spacing.x = 4.0;
            let mut changed = false;
            for c in &mut v {
                let d = DragValue::new(c)
                    .speed(0.01)
                    .max_decimals(3)
                    .update_while_editing(false);
                changed |= ui.add_sized(vec2(w, size::CONTROL), d).changed();
            }
            if changed {
                set(PropertyValue::Vector(v));
            }
        }
        PropertyKind::Range(lo, hi) => {
            let mut v = x.value[0];
            ui.spacing_mut().slider_width = ui.available_width() - 76.0;
            let slider = egui::Slider::new(&mut v, lo.min(hi)..=hi.max(lo))
                .max_decimals(3)
                .update_while_editing(false);
            if ui.add(slider).changed() {
                set(PropertyValue::Number(v));
            }
        }
        PropertyKind::Float | PropertyKind::Int | PropertyKind::Integer => {
            let mut v = x.value[0];
            let whole = x.kind != PropertyKind::Float;
            let d = DragValue::new(&mut v)
                .speed(if whole {
                    0.1
                } else {
                    speed(f64::from(x.value[0]))
                })
                .max_decimals(if whole { 0 } else { 4 })
                .update_while_editing(false);
            if ui.add(d).changed() {
                set(PropertyValue::Number(v));
            }
        }
    }
}

/// A color button (values as authored, HDR ones over 1) with the intensity of HDR colors.
fn color(ui: &mut Ui, c: &mut [f32; 4]) -> bool {
    let mut intensity = c[..3].iter().copied().fold(1.0f32, f32::max);
    let byte = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    let old = [
        byte(c[0] / intensity),
        byte(c[1] / intensity),
        byte(c[2] / intensity),
        byte(c[3]),
    ];
    let mut new = old;
    let mut changed = false;
    if ui.color_edit_button_srgba_unmultiplied(&mut new).changed() && new != old {
        for k in 0..3 {
            c[k] = f32::from(new[k]) / 255.0 * intensity;
        }
        c[3] = f32::from(new[3]) / 255.0;
        changed = true;
    }
    if intensity > 1.0 {
        let was = intensity;
        let d = DragValue::new(&mut intensity)
            .range(1.0..=100.0)
            .speed(0.02)
            .prefix("× ")
            .update_while_editing(false);
        if ui.add(d).on_hover_text("HDR intensity").changed() {
            for x in &mut c[..3] {
                *x *= intensity / was;
            }
            changed = true;
        }
    }
    let hex = format!("{:02X}{:02X}{:02X}", new[0], new[1], new[2]);
    ui.label(
        RichText::new(hex)
            .family(egui::FontFamily::Monospace)
            .size(12.0),
    );
    changed
}

fn components(
    ui: &mut Ui,
    p: &Palette,
    pr: &Loaded,
    n: usize,
    st: &mut InspectorUi,
    collapsed: &mut HashSet<String>,
    edits: &mut Edits,
) {
    let s = &pr.session;
    // The mesh renderer has its own section.
    let ids: Vec<i64> = s
        .components()
        .iter()
        .filter(|c| c.node == n && !s.avatar().renderers.iter().any(|r| r.component_id == c.id))
        .map(|c| c.id)
        .collect();
    for id in ids {
        component_section(ui, p, s, id, st, collapsed, edits);
    }
}

/// One component with all its fields.
pub(super) fn component_section(
    ui: &mut Ui,
    p: &Palette,
    s: &Session,
    id: i64,
    st: &mut InspectorUi,
    collapsed: &mut HashSet<String>,
    edits: &mut Edits,
) {
    let Ok(c) = s.component(id) else { return };
    let off = if c.enabled { "" } else { "off" };
    let open = ui
        .push_id(id, |ui| {
            component(
                ui,
                p,
                collapsed,
                &title(&c.kind),
                off,
                Some(Pin::Component(id)),
            )
        })
        .inner;
    if open {
        ui.push_id(id, |ui| {
            body(ui, |ui| component_body(ui, p, s, id, st, edits));
        });
    }
}

fn component_body(
    ui: &mut Ui,
    p: &Palette,
    s: &Session,
    id: i64,
    st: &mut InspectorUi,
    edits: &mut Edits,
) {
    let Ok(c) = s.component(id) else { return };
    let InspectorUi { fields, picker, .. } = st;
    let Some((_, fields)) = fields.iter().find(|(i, _)| *i == id) else {
        return;
    };
    // The avatar root's own components can't go, and uploading sets the blueprint ID.
    let fixed = matches!(
        c.kind.as_str(),
        "Animator" | "VRCAvatarDescriptor" | "PipelineManager"
    );
    if !fixed {
        row(ui, p, "Enabled", "", |ui| {
            let mut on = c.enabled;
            if switch(ui, p, &mut on).changed() {
                edits.push(set_field(id, "m_Enabled", json!(on)));
            }
        });
    }
    ui.add_enabled_ui(c.kind != "PipelineManager", |ui| {
        // Which sections Unity's own inspector shows open.
        for f in fields.iter().filter(|f| !f.name.starts_with("foldout_")) {
            let v = &f.value;
            field(
                ui,
                p,
                s,
                id,
                &f.name,
                &pretty(&f.name),
                Some(&f.kind),
                v,
                f.options,
                picker,
                edits,
            );
        }
    });
    if !fixed && button(ui, p, "Remove component").clicked() {
        edits.push(Op::RemoveComponent { component: id });
    }
}

fn set_field(component: i64, field: &str, value: Value) -> Op {
    Op::SetField {
        component,
        field: field.to_string(),
        value,
    }
}

/// Rows for a field at dotted `path`. `kind` is unknown inside structs, where the value tells.
#[allow(clippy::too_many_arguments)]
fn field(
    ui: &mut Ui,
    p: &Palette,
    s: &Session,
    id: i64,
    path: &str,
    label: &str,
    kind: Option<&FieldKind>,
    value: &Value,
    options: &[(i64, &str)],
    picker: &mut Picker,
    edits: &mut Edits,
) {
    match (kind, value) {
        (Some(FieldKind::Reference(class)), v) => {
            row(ui, p, label, path, |ui| {
                if let Some(v) = picker.show(ui, path, s, class, &reference_text(v), true) {
                    edits.push(set_field(id, path, v));
                }
            });
        }
        (Some(FieldKind::Vector(parts)), Value::Object(o)) => {
            row(ui, p, label, path, |ui| {
                let get = |k: &String| o.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let mut v: Vec<f32> = parts.iter().map(get).collect();
                if parts.first().is_some_and(|k| k == "r") && v.len() == 4 {
                    let mut c = [v[0], v[1], v[2], v[3]];
                    if color(ui, &mut c) {
                        edits.live(set_field(id, path, json!(c)));
                    }
                    return;
                }
                // Rotations are quaternions; angles are what one can type.
                if v.len() == 4 && parts[3] == "w" {
                    let mut e = euler_from_quat([v[0], v[1], v[2], v[3]]);
                    if numbers(ui, &mut e, 0.5) {
                        edits.live(set_field(id, path, json!(euler_deg(e))));
                    }
                    return;
                }
                if numbers(ui, &mut v, 0.005) {
                    edits.live(set_field(id, path, json!(v)));
                }
            });
        }
        (Some(FieldKind::List(item)), Value::Array(items)) => {
            list(ui, p, s, id, path, label, item, items, picker, edits);
        }
        (_, Value::Bool(on)) => {
            row(ui, p, label, path, |ui| {
                let mut on = *on;
                if switch(ui, p, &mut on).changed() {
                    edits.push(set_field(id, path, json!(on)));
                }
            });
        }
        (_, Value::Number(x)) if !options.is_empty() => {
            row(ui, p, label, path, |ui| {
                let was = x.as_i64().unwrap_or(0);
                let mut now = was;
                let name = |v: i64| options.iter().find(|o| o.0 == v).map_or("?", |o| o.1);
                egui::ComboBox::from_id_salt(path)
                    .selected_text(name(was))
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for (v, name) in options {
                            ui.selectable_value(&mut now, *v, *name);
                        }
                    });
                if now != was {
                    edits.push(set_field(id, path, json!(now)));
                }
            });
        }
        (_, Value::Number(x)) => {
            row(ui, p, label, path, |ui| {
                let was = x.as_f64().unwrap_or(0.0);
                let whole = matches!(kind, Some(FieldKind::Int)) || (kind.is_none() && x.is_i64());
                let mut now = was;
                let d = DragValue::new(&mut now)
                    .speed(if whole { 0.1 } else { speed(was) })
                    .max_decimals(if whole { 0 } else { 4 })
                    .update_while_editing(false);
                if ui.add(d).changed() {
                    let v = if whole {
                        json!(now.round() as i64)
                    } else {
                        json!(now)
                    };
                    edits.live(set_field(id, path, v));
                }
            });
        }
        (_, Value::String(t)) => {
            row(ui, p, label, path, |ui| {
                if let Some(t) = widgets::text_field(ui, (id, path), t) {
                    edits.push(set_field(id, path, json!(t)));
                }
            });
        }
        // A reference inside a struct: its class isn't known here.
        (_, Value::Object(o)) if o.contains_key("asset") || o.contains_key("object") => {
            kv(ui, p, label, elide(&reference_text(value), 22));
        }
        (_, Value::Object(o)) => {
            egui::CollapsingHeader::new(RichText::new(label).size(12.0).color(p.fg2))
                .id_salt(path)
                .show(ui, |ui| {
                    for (k, v) in o {
                        let path = format!("{path}.{k}");
                        field(ui, p, s, id, &path, &pretty(k), None, v, &[], picker, edits);
                    }
                });
        }
        (_, Value::Array(a)) => kv(ui, p, label, format!("{} items", a.len())),
        (_, Value::Null) => kv(ui, p, label, "None"),
    }
}

#[allow(clippy::too_many_arguments)]
fn list(
    ui: &mut Ui,
    p: &Palette,
    s: &Session,
    id: i64,
    path: &str,
    label: &str,
    item: &FieldKind,
    items: &[Value],
    picker: &mut Picker,
    edits: &mut Edits,
) {
    let header = format!("{label} · {}", items.len());
    egui::CollapsingHeader::new(RichText::new(header).size(12.0).color(p.fg2))
        .id_salt(path)
        .default_open(matches!(item, FieldKind::Reference(_)) && items.len() <= 8)
        .show(ui, |ui| {
            for (i, v) in items.iter().enumerate() {
                if let FieldKind::Reference(class) = item {
                    ui.horizontal(|ui| {
                        if ui.small_button("×").on_hover_text("Remove").clicked() {
                            let mut rest = items.to_vec();
                            rest.remove(i);
                            edits.push(set_field(id, path, Value::Array(rest)));
                        }
                        let text = reference_text(v);
                        if let Some(v) = picker.show(ui, (path, i), s, class, &text, false) {
                            edits.push(set_field(id, &format!("{path}.{i}"), v));
                        }
                    });
                } else {
                    let path = format!("{path}.{i}");
                    let label = format!("{i}");
                    field(
                        ui,
                        p,
                        s,
                        id,
                        &path,
                        &label,
                        Some(item),
                        v,
                        &[],
                        picker,
                        edits,
                    );
                }
            }
            if let FieldKind::Reference(class) = item
                && let Some(v) = picker.show(ui, (path, "add"), s, class, "+ Add…", false)
            {
                let mut all = items.to_vec();
                all.push(v);
                edits.push(set_field(id, path, Value::Array(all)));
            }
        });
}

fn numbers(ui: &mut Ui, v: &mut [f32], speed: f64) -> bool {
    let n = v.len() as f32;
    ui.spacing_mut().item_spacing.x = 4.0;
    let w = (ui.available_width() - 4.0 * (n - 1.0)) / n;
    let mut changed = false;
    for x in v {
        let d = DragValue::new(x)
            .speed(speed)
            .max_decimals(3)
            .update_while_editing(false);
        changed |= ui.add_sized(vec2(w, size::CONTROL), d).changed();
    }
    changed
}

/// Drag speed that suits a value's size.
fn speed(v: f64) -> f64 {
    (v.abs() * 0.01).max(0.002)
}

/// What a reference names, for its button.
pub(super) fn reference_text(v: &Value) -> String {
    if v["missing"] == json!(true) {
        return "Missing".into();
    }
    let path = v["asset"].as_str().or(v["object"].as_str());
    let last = |p: &str| p.rsplit('/').next().unwrap_or(p).to_string();
    match path {
        Some("") => "Avatar root".into(),
        Some(p) => last(p),
        None => "None".into(),
    }
}

/// `VRCPhysBoneCollider` → `Phys bone collider`.
pub(super) fn title(kind: &str) -> String {
    pretty(kind.strip_prefix("VRC").unwrap_or(kind))
}

/// `m_maxAngleX` → `Max angle x`.
fn pretty(name: &str) -> String {
    let name = name.strip_prefix("m_").unwrap_or(name);
    let mut out = String::new();
    let mut last_lower = false;
    for (i, c) in name.trim_start_matches('_').chars().enumerate() {
        if i == 0 {
            out.extend(c.to_uppercase());
        } else if c.is_uppercase() && last_lower {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
        last_lower = c.is_lowercase() || c.is_ascii_digit();
    }
    out
}

/// A package asset's file name, by GUID.
pub(super) fn asset_name(s: &Session, guid: &str) -> String {
    s.project()
        .assets
        .get(guid)
        .map(|a| a.path.rsplit('/').next().unwrap_or(&a.path).to_string())
        .unwrap_or_else(|| "built-in".into())
}

fn search(ui: &mut Ui, text: &mut String) {
    ui.add(
        egui::TextEdit::singleline(text)
            .hint_text("Search…")
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(6, 3)),
    );
}

/// A label on the left (its tooltip is `hover`), a widget filling the rest of the row.
pub(super) fn row<R>(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    hover: &str,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    ui.horizontal(|ui| {
        let w = LABEL.min(ui.available_width() * 0.45);
        let (r, resp) = ui.allocate_exact_size(vec2(w, size::CONTROL), Sense::hover());
        if !hover.is_empty() {
            resp.on_hover_text(hover);
        }
        ui.painter()
            .with_clip_rect(r.intersect(ui.clip_rect()))
            .text(
                r.left_center(),
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(12.0),
                p.fg2,
            );
        add(ui)
    })
    .inner
}

fn section(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui)) {
    let r = Frame::new()
        .inner_margin(Margin::same(size::PAD))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            add(ui);
        });
    let rect = r.response.rect;
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, p.line),
    );
}

/// A component header ([`size::ROW`]); returns whether it is expanded. With a `pin` it can be dragged
/// out to a panel.
fn component(
    ui: &mut Ui,
    p: &Palette,
    collapsed: &mut HashSet<String>,
    title: &str,
    right: &str,
    pin: Option<Pin>,
) -> bool {
    let sense = if pin.is_some() {
        Sense::click_and_drag()
    } else {
        Sense::click()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), size::ROW), sense);
    if let Some(pin) = &pin {
        if resp.drag_started_by(egui::PointerButton::Primary) {
            dock::offer(ui, pin, true);
        }
        resp.context_menu(|ui| {
            if ui.button("Open as a panel").clicked() {
                dock::offer(ui, pin, false);
            }
        });
    }
    let fill = if resp.hovered() { p.bg4 } else { p.bg3 };
    let open = !collapsed.contains(title);
    ui.painter().rect_filled(rect, CornerRadius::ZERO, fill);
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, p.line),
    );
    let chev = Rect::from_center_size(
        egui::pos2(rect.left() + 14.0, rect.center().y),
        egui::Vec2::splat(10.0),
    );
    (if open {
        &icons::CHEVRON_DOWN
    } else {
        &icons::CHEVRON_RIGHT
    })
    .paint(ui.painter(), chev, p.mute);
    ui.painter().text(
        egui::pos2(rect.left() + 25.0, rect.center().y),
        Align2::LEFT_CENTER,
        elide(title, 34),
        FontId::new(12.0, semibold()),
        p.fg,
    );
    ui.painter().text(
        rect.right_center() - vec2(f32::from(size::PAD), 0.0),
        Align2::RIGHT_CENTER,
        right,
        FontId::proportional(12.0),
        p.mute,
    );
    if resp.clicked() {
        if open {
            collapsed.insert(title.to_string());
        } else {
            collapsed.remove(title);
        }
    }
    open
}

fn body(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::new()
        .inner_margin(Margin {
            left: size::PAD,
            right: size::PAD,
            top: 7,
            bottom: 9,
        })
        .show(ui, |ui| {
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 5.0;
                add(ui);
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_read_like_words() {
        assert_eq!(title("VRCPhysBoneCollider"), "Phys bone collider");
        assert_eq!(pretty("m_maxAngleX"), "Max angle x");
        assert_eq!(pretty("radius"), "Radius");
    }

    #[test]
    fn references_show_their_name() {
        assert_eq!(
            reference_text(&json!({ "object": "Armature/Hips" })),
            "Hips"
        );
        assert_eq!(reference_text(&json!({ "object": "" })), "Avatar root");
        assert_eq!(reference_text(&json!({ "asset": "A/b.mat" })), "b.mat");
        assert_eq!(reference_text(&Value::Null), "None");
    }
}
