//! Draws the open workspace: its groups of tabs, the handles between them and the drop targets
//! of a panel being dragged (mockups D1, D5 and D7 in `docs/design/editor-mockups/D-docking`).

use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Key, Order, Pos2, Rect, RichText, Sense,
    Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2,
};

use super::widgets::{self, elide, text_width};
use super::{Editor, inspector};
use crate::dock::{self, Node, Panel, Part, Pin, Place, SHARE, Side, Space};
use crate::icons;
use crate::painter::Painter;
use crate::project::Loaded;
use crate::theme::{Palette, semibold};

/// Height of a group's tab bar.
const BAR: f32 = 30.0;
/// This close to the workspace's edge a panel docks along the whole side.
const EDGE: f32 = 16.0;

/// The workspaces and what is being done to them.
pub struct DockUi {
    pub spaces: Vec<Space>,
    pub at: usize,
    drag: Option<Panel>,
    /// The one panel filling the workspace, for now.
    maximized: Option<Panel>,
    /// Panels asked for while the frame was laid out.
    open: Vec<Panel>,
}

/// A change to the layout, made once the frame is laid out.
enum Change {
    Show(Panel),
    Close(Panel),
    CloseOthers(Panel),
    Put(Panel, Place),
    Resize(Vec<usize>, usize, f32, f32),
    Maximize(Panel),
}

/// Offers a part of the inspector to the dock: as a panel being dragged out, or to open.
#[derive(Clone)]
struct Offer(Panel, bool);

pub(super) fn offer(ui: &Ui, pin: &Pin, drag: bool) {
    let o = Some(Offer(Panel::Pin(pin.clone()), drag));
    ui.data_mut(|d| d.insert_temp(egui::Id::unique("dock offer"), o));
}

impl DockUi {
    pub fn new(spaces: Vec<Space>) -> Self {
        DockUi {
            spaces,
            at: 0,
            drag: None,
            maximized: None,
            open: Vec::new(),
        }
    }

    /// Whether the open workspace runs the avatar's animators.
    pub fn playing(&self) -> bool {
        self.spaces.get(self.at).is_some_and(|s| s.play)
    }

    pub fn space(&mut self) -> &mut Space {
        self.at = self.at.min(self.spaces.len() - 1);
        &mut self.spaces[self.at]
    }

    /// Opens the workspace of this name, if there is one.
    pub fn go(&mut self, name: &str) {
        let named = |s: &Space| s.name.eq_ignore_ascii_case(name);
        if let Some(i) = self.spaces.iter().position(named) {
            self.at = i;
            self.maximized = None;
        }
    }

    /// Brings a panel up: here, in the first workspace that has it, or added here.
    pub fn reveal(&mut self, panel: Panel) {
        if self.space().root.show(&panel) {
            self.maximized = self.maximized.take().filter(|m| *m == panel);
            return;
        }
        let has = |s: &Space| s.root.find(&panel).is_some();
        if let Some(i) = self.spaces.iter().position(has) {
            self.at = i;
            self.maximized = None;
            self.space().root.show(&panel);
        } else {
            self.add(panel);
        }
    }

    /// Adds a panel to the open workspace where there is room for its kind.
    fn add(&mut self, panel: Panel) {
        self.maximized = None;
        let root = &mut self.space().root;
        if root.show(&panel) {
            return;
        }
        let pinned = |p: &Panel| matches!(p, Panel::Pin(_));
        let place = if pinned(&panel) {
            // Pins line up in a row below the view, and share groups once it is full.
            let pins = root.count(&|p| pinned(p));
            match (root.search(&pinned), root.find(&Panel::View)) {
                (Some((path, _)), _) if pins < 3 => Place::Beside(path, Side::Right),
                (Some((path, _)), _) => Place::Tab(path, usize::MAX),
                (None, Some((path, _))) => Place::Beside(path, Side::Bottom),
                (None, None) => Place::Beside(Vec::new(), Side::Bottom),
            }
        } else {
            match root.search(&|p| *p != Panel::View && !pinned(p)) {
                Some((path, _)) => Place::Tab(path, usize::MAX),
                None => Place::Beside(Vec::new(), Side::Right),
            }
        };
        root.insert(panel, &place);
    }

    /// Closes pins of things this avatar doesn't have.
    pub fn prune(&mut self, pr: &Loaded) {
        for s in &mut self.spaces {
            s.root.retain(&|p| match p {
                Panel::Pin(pin) => pin_name(pr, pin).is_some(),
                _ => true,
            });
        }
    }
}

/// What a pin shows and of what, or `None` when that is gone.
fn pin_name(pr: &Loaded, pin: &Pin) -> Option<String> {
    let av = pr.avatar();
    let node = |id: &i64| av.nodes.iter().find(|n| n.game_object_id == *id);
    Some(match pin {
        Pin::Transform(id) => format!("Transform · {}", node(id)?.name),
        Pin::Shapes(id) => format!("Blend shapes · {}", node(id)?.name),
        Pin::Material(g) => format!("Material · {}", av.materials.get(g)?.material.name),
        Pin::Component(id) => {
            let c = pr.session.component(*id).ok()?;
            format!("{} · {}", inspector::title(&c.kind), av.nodes[c.node].name)
        }
    })
}

fn name(pr: &Loaded, panel: &Panel) -> String {
    match panel {
        Panel::View => "3D view",
        Panel::Hierarchy => "Hierarchy",
        Panel::Inspector => "Inspector",
        Panel::Parameters => "Parameters",
        Panel::Menu => "Action menu",
        Panel::MenuControl => "Menu control",
        Panel::Physics => "PhysBones",
        Panel::Layers => "Playable layers",
        Panel::States => "Animator states",
        Panel::Console => "Console",
        Panel::Materials => "Materials",
        Panel::Checks => "Checks",
        Panel::Performance => "Performance",
        Panel::Upload => "Upload",
        Panel::Pin(p) => return pin_name(pr, p).unwrap_or("Removed".into()),
        Panel::Moved => "",
    }
    .into()
}

fn rect(a: dock::Area) -> Rect {
    Rect::from_min_size(pos2(a[0], a[1]), vec2(a[2], a[3]))
}

/// The part of `r` a panel docked at `side` takes.
fn strip(r: Rect, side: Side) -> Rect {
    let (w, h) = (r.width() * SHARE, r.height() * SHARE);
    match side {
        Side::Left => r.with_max_x(r.left() + w),
        Side::Right => r.with_min_x(r.right() - w),
        Side::Top => r.with_max_y(r.top() + h),
        Side::Bottom => r.with_min_y(r.bottom() - h),
    }
}

/// The nearest side of `r` and how far it is.
fn nearest(r: Rect, q: Pos2) -> (Side, f32) {
    [
        (Side::Left, q.x - r.left()),
        (Side::Right, r.right() - q.x),
        (Side::Top, q.y - r.top()),
        (Side::Bottom, r.bottom() - q.y),
    ]
    .into_iter()
    .min_by(|a, b| a.1.total_cmp(&b.1))
    .expect("four sides")
}

/// A group on screen: its path, area and tabs.
struct Group {
    path: Vec<usize>,
    area: Rect,
    tabs: Vec<Rect>,
}

/// Where a panel dropped at `q` goes, and the area to light up.
fn target(all: Rect, groups: &[Group], q: Pos2) -> Option<(Place, Rect)> {
    if !all.contains(q) {
        return None;
    }
    let g = groups
        .iter()
        .find(|g| g.area.expand(dock::GAP).contains(q))?;
    let on_bar = q.y < g.area.top() + BAR;
    // Tab bars along the edge stay easy to hit.
    let (side, far) = nearest(all, q);
    if far < if on_bar { EDGE / 4.0 } else { EDGE } {
        return Some((Place::Beside(Vec::new(), side), strip(all, side)));
    }
    if on_bar {
        let i = g.tabs.iter().take_while(|t| t.center().x < q.x).count();
        let x = match g.tabs.get(i) {
            Some(t) => t.left(),
            None => g.tabs.last().map_or(g.area.left(), |t| t.right()),
        };
        let mark = Rect::from_min_size(pos2(x - 1.0, g.area.top()), vec2(3.0, BAR));
        return Some((Place::Tab(g.path.clone(), i), mark));
    }
    // Sides count by proportion, so wide and tall groups split either way.
    let body = g.area.with_min_y(g.area.top() + BAR);
    let part = (q - body.min) / body.size();
    let unit = Rect::from_min_size(Pos2::ZERO, Vec2::splat(1.0));
    let (side, far) = nearest(unit, part.to_pos2());
    Some(if far < 0.3 {
        (Place::Beside(g.path.clone(), side), strip(g.area, side))
    } else {
        (Place::Tab(g.path.clone(), usize::MAX), body)
    })
}

impl Editor {
    pub(super) fn workspace(&mut self, ui: &mut Ui, painter: &mut Painter) {
        let p = self.pal;
        let all = ui.max_rect();
        if self.project.is_none() {
            ui.painter()
                .rect_filled(all, CornerRadius::ZERO, p.viewport);
            self.loading_state(ui);
            return;
        }
        ui.painter().rect_filled(all, CornerRadius::ZERO, p.line);
        let mut root = std::mem::replace(&mut self.dock.space().root, Node::tabs(&[]));
        if let Some(m) = &self.dock.maximized
            && root.find(m).is_none()
        {
            self.dock.maximized = None;
        }
        let area = [all.left(), all.top(), all.width(), all.height()];
        let mut changes = Vec::new();
        let mut groups = Vec::new();
        for part in root.layout(area) {
            match part {
                Part::Handle(path, i, a, length) if self.dock.maximized.is_none() => {
                    let r = rect(a);
                    let id = egui::Id::unique(("dock handle", self.dock.at, &path, i));
                    let grab = ui.interact(r.expand(1.0), id, Sense::drag());
                    let row = r.height() > r.width();
                    if grab.hovered() || grab.dragged() {
                        ui.painter().rect_filled(r, CornerRadius::ZERO, p.accent);
                        ui.ctx().set_cursor_icon(if row {
                            CursorIcon::ResizeHorizontal
                        } else {
                            CursorIcon::ResizeVertical
                        });
                    }
                    // The handle follows the pointer, also back from where it had to stop.
                    let to = grab.interact_pointer_pos().filter(|_| grab.dragged());
                    let d = to.map_or(Vec2::ZERO, |q| q - r.center());
                    let d = if row { d.x } else { d.y };
                    if d.abs() >= 1.0 {
                        changes.push(Change::Resize(path, i, d, length));
                    }
                }
                Part::Handle(..) => {}
                Part::Group(path, a) => {
                    let Some(Node::Tabs { panels, on }) = root.at(&path) else {
                        continue;
                    };
                    let mut r = rect(a);
                    if let Some(m) = &self.dock.maximized {
                        if !panels.contains(m) {
                            continue;
                        }
                        r = all;
                    }
                    let (panels, on) = (panels.clone(), *on);
                    let tabs = self.tab_bar(ui, r, &path, &panels, on, &mut changes);
                    if let Some(panel) = panels.get(on) {
                        self.panel(ui, r.with_min_y(r.top() + BAR), panel, painter);
                    }
                    groups.push(Group {
                        path,
                        area: r,
                        tabs,
                    });
                }
            }
        }
        self.drop_panel(ui, all, &groups, &mut changes);

        let moved = changes.iter().any(|c| !matches!(c, Change::Show(_)));
        for c in changes {
            match c {
                Change::Show(p) => {
                    root.show(&p);
                }
                Change::Close(p) => root.retain(&|x| *x != p),
                Change::CloseOthers(p) => {
                    if let Some((path, _)) = root.find(&p)
                        && let Some(Node::Tabs { panels, on }) = root.at(&path)
                    {
                        panels.retain(|x| *x == p);
                        *on = 0;
                    }
                }
                Change::Put(p, place) => {
                    self.dock.maximized = None;
                    root.insert(p, &place);
                }
                Change::Resize(path, i, d, length) => root.resize(&path, i, d, length),
                Change::Maximize(p) => {
                    root.show(&p);
                    self.dock.maximized = match self.dock.maximized.take() {
                        Some(_) => None,
                        None => Some(p),
                    };
                }
            }
        }
        self.dock.space().root = root;
        for p in std::mem::take(&mut self.dock.open) {
            self.dock.add(p);
        }
        if moved {
            ui.ctx().request_repaint();
        }
    }

    /// Follows a panel being dragged, and takes what the inspector offered.
    fn drop_panel(&mut self, ui: &Ui, all: Rect, groups: &[Group], changes: &mut Vec<Change>) {
        let p = self.pal;
        let id = egui::Id::unique("dock offer");
        if let Some(Some(Offer(panel, drag))) = ui.data_mut(|d| d.remove_temp::<Option<Offer>>(id))
        {
            if drag {
                self.dock.drag = Some(panel);
            } else {
                self.dock.open.push(panel);
            }
        }
        let Some(panel) = self.dock.drag.clone() else {
            return;
        };
        let (at, down, stop) = ui.input(|i| {
            (
                i.pointer.latest_pos(),
                i.pointer.any_down(),
                i.key_pressed(Key::Escape),
            )
        });
        if stop {
            self.dock.drag = None;
            return;
        }
        let Some(q) = at else { return };
        let to = target(all, groups, q);
        if !down {
            self.dock.drag = None;
            if let Some((place, _)) = to {
                changes.push(Change::Put(panel, place));
            }
            return;
        }
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        let layer = egui::LayerId::new(Order::Tooltip, egui::Id::unique("dock drag"));
        let painter = ui.ctx().layer_painter(layer);
        if let Some((place, r)) = to {
            painter.rect(
                r,
                CornerRadius::same(4),
                p.accent.gamma_multiply(0.25),
                Stroke::new(2.0, p.accent),
                StrokeKind::Inside,
            );
            let over = groups.iter().find(|g| g.area.contains(q));
            if let Some(g) = over {
                compass(&painter, &p, g, &place);
            }
        }
        let font = FontId::new(12.0, semibold());
        let text = name(self.project.as_deref().expect("open"), &panel);
        let w = text_width(ui, &text, &font) + 24.0;
        let r = Rect::from_min_size(q + vec2(12.0, 10.0), vec2(w, 28.0));
        let line = Stroke::new(1.0, p.accent);
        painter.rect(r, CornerRadius::same(5), p.bg4, line, StrokeKind::Inside);
        painter.text(r.center(), Align2::CENTER_CENTER, text, font, p.fg);
    }

    /// A group's tabs and its + menu. Returns where the tabs are.
    fn tab_bar(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        path: &[usize],
        panels: &[Panel],
        on: usize,
        changes: &mut Vec<Change>,
    ) -> Vec<Rect> {
        let p = self.pal;
        let Some(pr) = self.project.as_deref() else {
            return Vec::new();
        };
        let bar = r.with_max_y(r.top() + BAR);
        ui.painter().rect_filled(bar, CornerRadius::ZERO, p.bg3);
        let line = Stroke::new(1.0, p.line);
        ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, line);
        let font = FontId::proportional(12.0);
        let names: Vec<String> = panels.iter().map(|x| elide(&name(pr, x), 34)).collect();
        let natural: Vec<f32> = names
            .iter()
            .map(|n| text_width(ui, n, &font) + 36.0)
            .collect();
        let squeeze = ((bar.width() - 28.0) / natural.iter().sum::<f32>()).min(1.0);
        let mut x = bar.left();
        let mut rects = Vec::new();
        for (i, (panel, text)) in panels.iter().zip(&names).enumerate() {
            let w = natural[i] * squeeze;
            let tab = Rect::from_min_size(pos2(x, bar.top()), vec2(w, BAR - 1.0));
            rects.push(tab);
            x += w;
            let id = egui::Id::unique(("dock tab", panel));
            let resp = ui.interact(tab, id, Sense::click_and_drag());
            let cross =
                Rect::from_center_size(pos2(tab.right() - 13.0, tab.center().y), Vec2::splat(16.0));
            let close = ui.interact(cross, id.with("close"), Sense::click());
            let hot = resp.hovered() || close.hovered();
            let paint = ui.painter_at(tab);
            if i == on {
                paint.rect_filled(tab.expand2(vec2(0.0, 1.0)), CornerRadius::ZERO, p.bg2);
                let top = tab.with_max_y(tab.top() + 2.0);
                paint.rect_filled(top, CornerRadius::ZERO, p.accent);
            }
            paint.vline(tab.right() - 0.5, tab.y_range(), line);
            let color = if i == on {
                p.white
            } else if hot {
                p.fg
            } else {
                p.mute
            };
            paint.with_clip_rect(tab.with_max_x(cross.left())).text(
                pos2(tab.left() + 11.0, tab.center().y),
                Align2::LEFT_CENTER,
                text,
                font.clone(),
                color,
            );
            if hot || i == on {
                let c = if close.hovered() { p.fg } else { p.mute };
                let mark = Rect::from_center_size(cross.center(), Vec2::splat(7.0));
                icons::CLOSE.paint(&paint, mark, c);
            }
            if resp.drag_started_by(egui::PointerButton::Primary) {
                self.dock.drag = Some(panel.clone());
            }
            if close.clicked() || resp.middle_clicked() {
                changes.push(Change::Close(panel.clone()));
            } else if resp.double_clicked() {
                changes.push(Change::Maximize(panel.clone()));
            } else if resp.clicked() {
                changes.push(Change::Show(panel.clone()));
            }
            resp.context_menu(|ui| {
                let full = self.dock.maximized.is_some();
                let fill = if full {
                    "Restore"
                } else {
                    "Fill the workspace"
                };
                if ui.button(fill).clicked() {
                    changes.push(Change::Maximize(panel.clone()));
                }
                if ui.button("Close").clicked() {
                    changes.push(Change::Close(panel.clone()));
                }
                if panels.len() > 1 && ui.button("Close the others here").clicked() {
                    changes.push(Change::CloseOthers(panel.clone()));
                }
            });
        }
        let plus = Rect::from_min_size(pos2(x + 2.0, bar.top() + 3.0), Vec2::splat(BAR - 6.0));
        let mut child = ui.new_child(UiBuilder::new().id_salt(("dock add", path)).max_rect(plus));
        let add = egui::Button::new(RichText::new("+").size(14.0).color(p.mute))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE)
            .min_size(plus.size());
        egui::containers::menu::MenuButton::from_button(add).ui(&mut child, |ui| {
            ui.set_min_width(170.0);
            for panel in Panel::ALL {
                if ui.button(name(pr, &panel)).clicked() {
                    let place = Place::Tab(path.to_vec(), usize::MAX);
                    changes.push(Change::Put(panel, place));
                }
            }
            ui.separator();
            ui.label(
                RichText::new("Drag a section out of the inspector\nto give it a panel.")
                    .size(11.0)
                    .color(p.mute),
            );
        });
        rects
    }

    /// Draws a panel's content.
    fn panel(&mut self, ui: &mut Ui, r: Rect, panel: &Panel, painter: &mut Painter) {
        let p = self.pal;
        let fill = if matches!(panel, Panel::View | Panel::Menu) {
            p.viewport
        } else {
            p.bg2
        };
        ui.painter().rect_filled(r, CornerRadius::ZERO, fill);
        let mut child = ui.new_child(UiBuilder::new().id_salt(("panel", panel)).max_rect(r));
        let ui = &mut child;
        ui.set_clip_rect(r.intersect(ui.clip_rect()));
        ui.spacing_mut().item_spacing.y = 0.0;
        match panel {
            Panel::View => self.view(ui, r, painter),
            Panel::Hierarchy => self.hierarchy(ui),
            Panel::Inspector => self.inspector(ui),
            Panel::Parameters => self.parameters(ui),
            Panel::Menu => self.menu_preview(ui),
            Panel::MenuControl => self.menu_control(ui),
            Panel::Physics => self.physics_list(ui),
            Panel::Layers => self.layers(ui),
            Panel::States => self.states(ui),
            Panel::Console => self.console(ui),
            Panel::Materials => self.materials(ui),
            Panel::Checks => self.checks(ui),
            Panel::Performance => self.performance(ui),
            Panel::Upload => self.upload(ui),
            Panel::Pin(pin) => self.pinned(ui, pin),
            Panel::Moved => {}
        }
    }

    /// The workspaces' tabs, in the title bar.
    pub(super) fn workspace_tabs(&mut self, ui: &mut Ui) {
        let p = self.pal;
        let font = FontId::proportional(12.0);
        let here = self.page == super::Page::Work;
        let (mut copy, mut delete, mut reset) = (None, None, None);
        for i in 0..self.dock.spaces.len() {
            let on = here && self.dock.at == i;
            let label = elide(&self.dock.spaces[i].name, 18);
            let w = text_width(ui, &label, &font) + 24.0;
            let (r, resp) = ui.allocate_exact_size(vec2(w, 40.0), Sense::click());
            if on {
                ui.painter().rect_filled(r, CornerRadius::ZERO, p.bg1);
                let top = r.with_max_y(r.top() + 2.0);
                ui.painter().rect_filled(top, CornerRadius::ZERO, p.accent);
            }
            let color = match (on, resp.hovered()) {
                (true, _) => p.white,
                (_, true) => p.fg,
                _ => p.mute,
            };
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                label,
                font.clone(),
                color,
            );
            if resp.clicked() {
                self.dock.at = i;
                self.dock.maximized = None;
                self.page = super::Page::Work;
            }
            let only = self.dock.spaces.len() == 1;
            let space = &mut self.dock.spaces[i];
            resp.on_hover_text("Workspace · right-click to rename, copy or reset")
                .context_menu(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut space.name).desired_width(150.0));
                    if ui.button("Duplicate").clicked() {
                        copy = Some(i);
                    }
                    if dock::defaults().iter().any(|d| d.name == space.name)
                        && ui.button("Reset layout").clicked()
                    {
                        reset = Some(i);
                    }
                    if !only && ui.button("Delete").clicked() {
                        delete = Some(i);
                    }
                });
        }
        let plus = widgets::flat(ui, &p, "+").on_hover_text("New workspace, from this one");
        if plus.clicked() {
            copy = Some(self.dock.at);
        }
        let d = &mut self.dock;
        if let Some(i) = copy {
            let mut s = d.spaces[i].clone();
            s.name = (1..)
                .map(|n| format!("Workspace {n}"))
                .find(|n| d.spaces.iter().all(|s| s.name != *n))
                .expect("a free name");
            d.spaces.push(s);
            d.at = d.spaces.len() - 1;
            self.page = super::Page::Work;
        } else if let Some(i) = reset {
            let name = d.spaces[i].name.clone();
            let fresh = dock::defaults().into_iter().find(|s| s.name == name);
            d.spaces[i] = fresh.expect("checked");
        } else if let Some(i) = delete {
            d.spaces.remove(i);
            d.at = d.at.saturating_sub(usize::from(i <= d.at));
        }
    }
}

/// The five places in a group, with the one a drop goes to lit.
fn compass(painter: &egui::Painter, p: &Palette, g: &Group, place: &Place) {
    if g.area.width() < 130.0 || g.area.height() < 160.0 {
        return;
    }
    let c = g.area.center() + vec2(0.0, BAR / 2.0);
    let places = [
        (vec2(0.0, 0.0), None),
        (vec2(-1.0, 0.0), Some(Side::Left)),
        (vec2(1.0, 0.0), Some(Side::Right)),
        (vec2(0.0, -1.0), Some(Side::Top)),
        (vec2(0.0, 1.0), Some(Side::Bottom)),
    ];
    for (d, side) in places {
        let r = Rect::from_center_size(c + d * 38.0, Vec2::splat(32.0));
        let hot = match (place, side) {
            (Place::Tab(path, usize::MAX), None) => *path == g.path,
            (Place::Beside(path, s), Some(side)) => *path == g.path && *s == side,
            _ => false,
        };
        let fill = if hot { p.accent } else { p.bg3 };
        let line = Stroke::new(1.0, p.line2);
        painter.rect(r, CornerRadius::same(6), fill, line, StrokeKind::Inside);
        let ink = if hot { Color32::WHITE } else { p.fg2 };
        let inner = r.shrink(8.0);
        painter.rect_stroke(inner, 1.0, Stroke::new(1.5, ink), StrokeKind::Inside);
        let part = side.map_or(inner, |s| match s {
            Side::Left => inner.with_max_x(inner.center().x),
            Side::Right => inner.with_min_x(inner.center().x),
            Side::Top => inner.with_max_y(inner.center().y),
            Side::Bottom => inner.with_min_y(inner.center().y),
        });
        painter.rect_filled(part, 1.0, ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_go_where_the_pointer_is() {
        let all = Rect::from_min_size(pos2(0.0, 40.0), vec2(1000.0, 800.0));
        let g = |i: usize, x: f32| {
            let area = Rect::from_min_size(pos2(x, 40.0), vec2(498.0, 800.0));
            Group {
                path: vec![i],
                area,
                tabs: vec![Rect::from_min_size(area.min, vec2(100.0, BAR))],
            }
        };
        let groups = [g(0, 0.0), g(1, 502.0)];
        let at = |x, y| target(all, &groups, pos2(x, y)).map(|t| t.0);
        assert_eq!(at(250.0, 450.0), Some(Place::Tab(vec![0], usize::MAX)));
        assert_eq!(at(80.0, 450.0), Some(Place::Beside(vec![0], Side::Left)));
        assert_eq!(at(750.0, 800.0), Some(Place::Beside(vec![1], Side::Bottom)));
        assert_eq!(at(995.0, 450.0), Some(Place::Beside(vec![], Side::Right)));
        assert_eq!(at(520.0, 60.0), Some(Place::Tab(vec![1], 0)));
        assert_eq!(at(520.0, 41.0), Some(Place::Beside(vec![], Side::Top)));
        assert_eq!(at(700.0, 60.0), Some(Place::Tab(vec![1], 1)));
        assert_eq!(at(500.0, 20.0), None);
    }
}
