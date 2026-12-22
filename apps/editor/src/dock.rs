//! The docking layout: panels in tab groups, groups in nested splits, and named workspaces
//! kept in the settings. Drawing and dragging are in `ui/dock.rs`.

use serde_json::{Value, json};

/// Space between docked groups, in points: also the handle that resizes them.
pub const GAP: f32 = 4.0;
/// Groups are not dragged smaller than this.
const MIN: f32 = 90.0;
/// What a panel docked at a side takes of the space there.
pub const SHARE: f32 = 0.32;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Panel {
    View,
    Hierarchy,
    Inspector,
    Parameters,
    Menu,
    MenuControl,
    Physics,
    Layers,
    States,
    Console,
    Materials,
    Checks,
    Performance,
    Upload,
    Pin(Pin),
    /// Where a panel being moved was, until the move is done.
    Moved,
}

/// One part of the avatar with a panel of its own, by file ID or asset GUID, so it stays the
/// same through edits.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Pin {
    /// GameObject.
    Transform(i64),
    /// GameObject of a skinned mesh.
    Shapes(i64),
    Material(String),
    Component(i64),
}

impl Panel {
    /// Every panel that can be added from a menu.
    pub const ALL: [Panel; 14] = [
        Panel::View,
        Panel::Hierarchy,
        Panel::Inspector,
        Panel::Parameters,
        Panel::Menu,
        Panel::MenuControl,
        Panel::Physics,
        Panel::Layers,
        Panel::States,
        Panel::Console,
        Panel::Materials,
        Panel::Checks,
        Panel::Performance,
        Panel::Upload,
    ];

    pub fn pinned(&self) -> bool {
        matches!(self, Panel::Pin(_))
    }

    /// Name in the settings.
    fn key(&self) -> String {
        match self {
            Panel::View => "view",
            Panel::Hierarchy => "hierarchy",
            Panel::Inspector => "inspector",
            Panel::Parameters => "parameters",
            Panel::Menu => "menu",
            Panel::MenuControl => "menu-control",
            Panel::Physics => "physics",
            Panel::Layers => "layers",
            Panel::States => "states",
            Panel::Console => "console",
            Panel::Materials => "materials",
            Panel::Checks => "checks",
            Panel::Performance => "performance",
            Panel::Upload => "upload",
            Panel::Pin(Pin::Transform(id)) => return format!("transform:{id}"),
            Panel::Pin(Pin::Shapes(id)) => return format!("shapes:{id}"),
            Panel::Pin(Pin::Material(g)) => return format!("material:{g}"),
            Panel::Pin(Pin::Component(id)) => return format!("component:{id}"),
            Panel::Moved => "",
        }
        .into()
    }

    fn parse(key: &str) -> Option<Panel> {
        if let Some((kind, of)) = key.split_once(':') {
            return Some(Panel::Pin(match kind {
                "transform" => Pin::Transform(of.parse().ok()?),
                "shapes" => Pin::Shapes(of.parse().ok()?),
                "material" => Pin::Material(of.into()),
                "component" => Pin::Component(of.parse().ok()?),
                _ => return None,
            }));
        }
        Panel::ALL.into_iter().find(|p| p.key() == key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

/// Where a panel goes. Paths are child indices from the root.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// In a group, before the tab with this index.
    Tab(Vec<usize>, usize),
    /// A group of its own beside what is at the path.
    Beside(Vec<usize>, Side),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Tabs {
        panels: Vec<Panel>,
        on: usize,
    },
    /// Side by side when `row`, else stacked. Each child's share is relative to the others'.
    Split {
        row: bool,
        children: Vec<(f32, Node)>,
    },
}

/// A rectangle: left, top, width, height.
pub type Area = [f32; 4];

/// A group or a resize handle, laid out.
pub enum Part {
    Group(Vec<usize>, Area),
    /// Between child `.1` and the next of the split at `.0`; the split's length in points.
    Handle(Vec<usize>, usize, Area, f32),
}

impl Node {
    pub fn tabs(panels: &[Panel]) -> Node {
        Node::Tabs {
            panels: panels.to_vec(),
            on: 0,
        }
    }

    pub fn row<const N: usize>(children: [(f32, Node); N]) -> Node {
        Node::Split {
            row: true,
            children: children.into(),
        }
    }

    pub fn column<const N: usize>(children: [(f32, Node); N]) -> Node {
        Node::Split {
            row: false,
            children: children.into(),
        }
    }

    pub fn at(&mut self, path: &[usize]) -> Option<&mut Node> {
        let Some((&i, rest)) = path.split_first() else {
            return Some(self);
        };
        match self {
            Node::Split { children, .. } => children.get_mut(i)?.1.at(rest),
            Node::Tabs { .. } => None,
        }
    }

    /// The group holding `panel` and its tab index.
    pub fn find(&self, panel: &Panel) -> Option<(Vec<usize>, usize)> {
        self.search(&|p| p == panel)
    }

    /// The last panel, in layout order, that `test` accepts.
    pub fn search(&self, test: &dyn Fn(&Panel) -> bool) -> Option<(Vec<usize>, usize)> {
        match self {
            Node::Tabs { panels, .. } => panels.iter().rposition(test).map(|i| (Vec::new(), i)),
            Node::Split { children, .. } => {
                children.iter().enumerate().rev().find_map(|(i, (_, c))| {
                    let (mut path, tab) = c.search(test)?;
                    path.insert(0, i);
                    Some((path, tab))
                })
            }
        }
    }

    /// How many panels `test` accepts.
    pub fn count(&self, test: &dyn Fn(&Panel) -> bool) -> usize {
        match self {
            Node::Tabs { panels, .. } => panels.iter().filter(|p| test(p)).count(),
            Node::Split { children, .. } => children.iter().map(|(_, c)| c.count(test)).sum(),
        }
    }

    /// Brings an open panel to the front of its group.
    pub fn show(&mut self, panel: &Panel) -> bool {
        let Some((path, i)) = self.find(panel) else {
            return false;
        };
        if let Some(Node::Tabs { on, .. }) = self.at(&path) {
            *on = i;
        }
        true
    }

    /// Puts a panel somewhere, taking it from where it was.
    pub fn insert(&mut self, panel: Panel, place: &Place) {
        // The place was named before the panel left its old one: that stays until the end.
        if let Some((path, i)) = self.find(&panel)
            && let Some(Node::Tabs { panels, .. }) = self.at(&path)
        {
            panels[i] = Panel::Moved;
        }
        match place {
            Place::Tab(path, i) => {
                if let Some(Node::Tabs { panels, on }) = self.at(path) {
                    *on = (*i).min(panels.len());
                    panels.insert(*on, panel);
                }
            }
            Place::Beside(path, side) => {
                if let Some(n) = self.at(path) {
                    let old = std::mem::replace(n, Node::tabs(&[]));
                    let new = (SHARE, Node::tabs(&[panel]));
                    let old = (1.0 - SHARE, old);
                    let first = matches!(side, Side::Left | Side::Top);
                    *n = Node::Split {
                        row: matches!(side, Side::Left | Side::Right),
                        children: if first {
                            vec![new, old]
                        } else {
                            vec![old, new]
                        },
                    };
                }
            }
        }
        self.retain(&|p| *p != Panel::Moved);
    }

    /// Adds a panel where there is room for its kind, or shows it if it is open.
    pub fn add(&mut self, panel: Panel) {
        if self.show(&panel) {
            return;
        }
        let place = if panel.pinned() {
            // Pins line up in a row below the view, and share groups once it is full.
            let pins = self.count(&Panel::pinned);
            match (self.search(&Panel::pinned), self.find(&Panel::View)) {
                (Some((path, _)), _) if pins < 3 => Place::Beside(path, Side::Right),
                (Some((path, _)), _) => Place::Tab(path, usize::MAX),
                (None, Some((path, _))) => Place::Beside(path, Side::Bottom),
                (None, None) => Place::Beside(Vec::new(), Side::Bottom),
            }
        } else {
            match self.search(&|p| *p != Panel::View && !p.pinned()) {
                Some((path, _)) => Place::Tab(path, usize::MAX),
                None => Place::Beside(Vec::new(), Side::Right),
            }
        };
        self.insert(panel, &place);
    }

    /// The same groups in the same places, whatever their sizes.
    fn same_shape(&self, other: &Node) -> bool {
        match (self, other) {
            (Node::Tabs { panels: a, .. }, Node::Tabs { panels: b, .. }) => a == b,
            (
                Node::Split {
                    row: r,
                    children: a,
                },
                Node::Split {
                    row: s,
                    children: b,
                },
            ) => r == s && a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.1.same_shape(&b.1)),
            _ => false,
        }
    }

    fn pins(&self) -> Vec<Panel> {
        match self {
            Node::Tabs { panels, .. } => panels.iter().filter(|p| p.pinned()).cloned().collect(),
            Node::Split { children, .. } => children.iter().flat_map(|(_, c)| c.pins()).collect(),
        }
    }

    /// Closes the panels `keep` refuses, and what they leave empty.
    pub fn retain(&mut self, keep: &dyn Fn(&Panel) -> bool) {
        match self {
            Node::Tabs { panels, on } => {
                let kept: Vec<bool> = panels.iter().map(keep).collect();
                let before = kept.iter().take(*on).filter(|k| !**k).count();
                let mut kept = kept.into_iter();
                panels.retain(|_| kept.next() == Some(true));
                *on = (*on)
                    .saturating_sub(before)
                    .min(panels.len().saturating_sub(1));
            }
            Node::Split { row, children } => {
                for (_, c) in children.iter_mut() {
                    c.retain(keep);
                }
                children
                    .retain(|(_, c)| !matches!(c, Node::Tabs { panels, .. } if panels.is_empty()));
                // A split in the same direction joins this one.
                let mut flat = Vec::new();
                for (share, c) in children.drain(..) {
                    match c {
                        Node::Split { row: r, children } if r == *row => {
                            let sum: f32 = children.iter().map(|c| c.0).sum();
                            flat.extend(children.into_iter().map(|(s, c)| (share * s / sum, c)));
                        }
                        c => flat.push((share, c)),
                    }
                }
                *children = flat;
                if children.len() < 2 {
                    let only = children.pop().map(|c| c.1);
                    *self = only.unwrap_or(Node::tabs(&[]));
                }
            }
        }
    }

    pub fn layout(&self, area: Area) -> Vec<Part> {
        let mut out = Vec::new();
        self.lay(area, Vec::new(), &mut out);
        out
    }

    fn lay(&self, area: Area, path: Vec<usize>, out: &mut Vec<Part>) {
        let Node::Split { row, children } = self else {
            out.push(Part::Group(path, area));
            return;
        };
        let k = usize::from(!row);
        let length = area[k + 2] - GAP * (children.len() - 1) as f32;
        let sum: f32 = children.iter().map(|c| c.0).sum();
        let mut at = area[k];
        for (i, (share, c)) in children.iter().enumerate() {
            let mut part = area;
            part[k] = at;
            part[k + 2] = (length * share / sum).max(0.0);
            at += part[k + 2];
            let mut below = path.clone();
            below.push(i);
            c.lay(part, below, out);
            if i + 1 < children.len() {
                let mut handle = area;
                handle[k] = at;
                handle[k + 2] = GAP;
                out.push(Part::Handle(path.clone(), i, handle, length));
                at += GAP;
            }
        }
    }

    /// Moves the handle after child `i` of the split at `path` by `delta` points.
    pub fn resize(&mut self, path: &[usize], i: usize, delta: f32, length: f32) {
        let Some(Node::Split { children, .. }) = self.at(path) else {
            return;
        };
        let sum: f32 = children.iter().map(|c| c.0).sum();
        let pair = children[i].0 + children[i + 1].0;
        let least = (MIN / length.max(1.0) * sum).min(pair / 2.0);
        let first = children[i].0 + delta / length.max(1.0) * sum;
        children[i].0 = first.clamp(least, pair - least);
        children[i + 1].0 = pair - children[i].0;
    }

    fn save(&self) -> Value {
        match self {
            Node::Tabs { panels, on } => {
                json!({ "tabs": panels.iter().map(Panel::key).collect::<Vec<_>>(), "on": on })
            }
            Node::Split { row, children } => {
                let list: Vec<Value> = children.iter().map(|(s, c)| json!([s, c.save()])).collect();
                json!({ if *row { "row" } else { "column" }: list })
            }
        }
    }

    fn load(v: &Value) -> Option<Node> {
        if let Some(tabs) = v["tabs"].as_array() {
            let keys = tabs.iter().filter_map(Value::as_str);
            return Some(Node::Tabs {
                panels: keys.filter_map(Panel::parse).collect(),
                on: v["on"].as_u64()? as usize,
            });
        }
        let row = v["row"].is_array();
        let list = v[if row { "row" } else { "column" }].as_array()?;
        let children = list.iter().map(|c| {
            let share = c[0].as_f64().filter(|s| *s > 0.0)? as f32;
            Some((share, Node::load(&c[1])?))
        });
        Some(Node::Split {
            row,
            children: children.collect::<Option<_>>()?,
        })
    }
}

/// A named layout.
#[derive(Clone, Debug, PartialEq)]
pub struct Space {
    pub name: String,
    pub root: Node,
    /// The avatar's animators run in it.
    pub play: bool,
}

/// Avatars whose pins are remembered.
const AVATARS: usize = 12;

/// Pins show parts of one avatar: they leave the workspaces when another one opens, and come
/// back with theirs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pins {
    /// The avatar whose pins are in the workspaces.
    of: String,
    /// The workspaces with pins of the others, as they were, the latest first.
    away: Vec<(String, Vec<Space>)>,
}

impl Pins {
    /// Swaps the pins for those of the avatar `to`, without the ones for which `exists` fails.
    pub fn switch(&mut self, to: &str, spaces: &mut [Space], exists: &dyn Fn(&Panel) -> bool) {
        if self.of != to && !self.of.is_empty() {
            let pinned = spaces.iter().filter(|s| !s.root.pins().is_empty());
            let left: Vec<Space> = pinned.cloned().collect();
            if !left.is_empty() {
                self.away.insert(0, (self.of.clone(), left));
                self.away.truncate(AVATARS);
            }
            for s in spaces.iter_mut() {
                s.root.retain(&|p| !p.pinned());
            }
        }
        self.of = to.into();
        if let Some(i) = self.away.iter().position(|(a, _)| a == to) {
            for old in self.away.remove(i).1 {
                let Some(s) = spaces.iter_mut().find(|s| s.name == old.name) else {
                    continue;
                };
                let mut bare = old.root.clone();
                bare.retain(&|p| !p.pinned());
                if bare.same_shape(&s.root) {
                    s.root = old.root;
                } else {
                    // The workspace changed meanwhile.
                    old.root.pins().into_iter().for_each(|p| s.root.add(p));
                }
            }
        }
        for s in spaces {
            s.root.retain(&|p| !p.pinned() || exists(p));
        }
    }

    pub fn save(&self) -> Value {
        let away = self.away.iter();
        let away: Vec<Value> = away
            .map(|(a, s)| json!({ "avatar": a, "workspaces": save(s) }))
            .collect();
        json!({ "of": self.of, "away": away })
    }

    pub fn load(v: &Value) -> Pins {
        let away = v["away"].as_array().into_iter().flatten();
        Pins {
            of: v["of"].as_str().unwrap_or_default().into(),
            away: away
                .filter_map(|a| Some((a["avatar"].as_str()?.into(), read(&a["workspaces"]))))
                .collect(),
        }
    }
}

/// The workspaces an editor starts with.
pub fn defaults() -> Vec<Space> {
    use Panel::*;
    let space = |name: &str, play, root| Space {
        name: name.into(),
        root,
        play,
    };
    let t = Node::tabs;
    vec![
        space(
            "Scene",
            false,
            Node::row([
                (0.17, t(&[Hierarchy])),
                (
                    0.59,
                    Node::column([(0.8, t(&[View])), (0.2, t(&[Console, Materials]))]),
                ),
                (0.24, t(&[Inspector])),
            ]),
        ),
        space(
            "Toggles",
            true,
            Node::row([
                (0.37, t(&[Parameters])),
                (0.4, Node::column([(0.52, t(&[View])), (0.48, t(&[Menu]))])),
                (0.23, t(&[MenuControl, Inspector])),
            ]),
        ),
        space(
            "Physics",
            false,
            Node::row([
                (0.2, t(&[Physics, Hierarchy])),
                (0.56, t(&[View])),
                (0.24, t(&[Inspector])),
            ]),
        ),
        space(
            "Animator",
            true,
            Node::row([
                (
                    0.5,
                    Node::column([(0.4, t(&[Layers])), (0.6, t(&[States]))]),
                ),
                (
                    0.5,
                    Node::column([(0.6, t(&[View])), (0.4, t(&[Parameters, Menu]))]),
                ),
            ]),
        ),
        space(
            "Build",
            false,
            Node::row([
                (0.26, t(&[Checks])),
                (0.5, t(&[Performance])),
                (0.24, t(&[Upload])),
            ]),
        ),
    ]
}

pub fn save(spaces: &[Space]) -> Value {
    spaces
        .iter()
        .map(|s| json!({ "name": s.name, "play": s.play, "layout": s.root.save() }))
        .collect()
}

/// Reads saved workspaces; the defaults when there are none (or a file from elsewhere).
pub fn load(v: &Value) -> Vec<Space> {
    let spaces = read(v);
    if spaces.is_empty() {
        defaults()
    } else {
        spaces
    }
}

fn read(v: &Value) -> Vec<Space> {
    let read = |s: &Value| {
        let mut root = Node::load(&s["layout"])?;
        // A panel shows once, and unknown ones may have left a group empty.
        let seen = std::cell::RefCell::new(std::collections::HashSet::new());
        root.retain(&|p| seen.borrow_mut().insert(p.clone()));
        Some(Space {
            name: s["name"].as_str()?.into(),
            root,
            play: s["play"].as_bool().unwrap_or(false),
        })
    };
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(read)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Panel::*;

    fn scene() -> Node {
        defaults().remove(0).root
    }

    fn panels(n: &Node) -> Vec<Panel> {
        match n {
            Node::Tabs { panels, .. } => panels.clone(),
            Node::Split { children, .. } => children.iter().flat_map(|c| panels(&c.1)).collect(),
        }
    }

    #[test]
    fn panels_move_without_getting_lost() {
        let all = panels(&scene());
        // Every panel to every place, including beside and onto itself.
        for p in &all {
            for part in scene().layout([0.0, 0.0, 1400.0, 800.0]) {
                let Part::Group(path, _) = part else { continue };
                let mut places = vec![Place::Tab(path.clone(), 0), Place::Tab(path.clone(), 1)];
                for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
                    places.push(Place::Beside(path.clone(), side));
                    places.push(Place::Beside(vec![], side));
                }
                for place in places {
                    let mut n = scene();
                    n.insert(p.clone(), &place);
                    let mut now = panels(&n);
                    assert_eq!(now.len(), all.len(), "{p:?} to {place:?}: {n:?}");
                    now.retain(|x| !all.contains(x));
                    assert!(now.is_empty());
                    assert!(n.show(p));
                }
            }
        }
    }

    #[test]
    fn dropping_beside_joins_the_row() {
        let mut n = scene();
        n.insert(Menu, &Place::Beside(vec![2], Side::Left));
        let Node::Split {
            row: true,
            children,
        } = &n
        else {
            panic!("{n:?}")
        };
        assert_eq!(children.len(), 4);
        assert_eq!(children[2].1, Node::tabs(&[Menu]));
        let sum: f32 = children.iter().map(|c| c.0).sum();
        assert!((sum - 1.0).abs() < 1e-5);
    }

    #[test]
    fn closing_everything_leaves_an_empty_group() {
        let mut n = scene();
        n.retain(&|_| false);
        assert_eq!(n, Node::tabs(&[]));
        n.insert(View, &Place::Tab(vec![], 0));
        assert_eq!(n, Node::tabs(&[View]));
    }

    #[test]
    fn closing_keeps_the_tab_in_front() {
        let mut n = Node::Tabs {
            panels: vec![View, Menu, Console],
            on: 2,
        };
        n.retain(&|p| *p != View);
        assert!(matches!(n, Node::Tabs { on: 1, .. }));
    }

    #[test]
    fn parts_fill_the_area() {
        let area = [10.0, 20.0, 1400.0, 800.0];
        let sum: f32 = scene()
            .layout(area)
            .iter()
            .map(|p| match p {
                Part::Group(_, a) | Part::Handle(_, _, a, _) => a[2] * a[3],
            })
            .sum();
        assert!((sum - 1400.0 * 800.0).abs() < 1.0, "{sum}");
    }

    #[test]
    fn handles_stop_before_a_group_vanishes() {
        let mut n = scene();
        n.resize(&[], 0, -5000.0, 1000.0);
        let Node::Split { children, .. } = &n else {
            unreachable!()
        };
        assert!((children[0].0 - 0.09).abs() < 1e-4, "{children:?}");
    }

    #[test]
    fn pins_come_back_with_their_avatar() {
        let mut spaces = defaults();
        let mut pins = super::Pins::default();
        let all = |_: &Panel| true;
        let pin = |n| Pin(super::Pin::Component(n));
        pins.switch("a", &mut spaces, &all);
        spaces[0].root.add(pin(1));
        spaces[0].root.add(pin(2));
        spaces[0].root.resize(&[1], 0, 60.0, 800.0);
        spaces[2].root.add(pin(3));
        let of_a = spaces.clone();

        pins.switch("b", &mut spaces, &all);
        assert!(spaces.iter().all(|s| s.root.pins().is_empty()));
        spaces[0].root.add(pin(9));
        // Sizes set for the other avatar don't get in the way; a new panel does.
        spaces[2].root.add(Console);
        let mut pins = super::Pins::load(&pins.save());

        pins.switch("a", &mut spaces, &|p| *p != pin(2));
        let mut want = of_a.clone();
        want[0].root.retain(&|p| *p != pin(2));
        assert_eq!(spaces[0], want[0]);
        assert_eq!(spaces[2].root.pins(), [pin(3)]);
        assert!(spaces[2].root.find(&Console).is_some());

        pins.switch("b", &mut spaces, &all);
        assert_eq!(spaces[0].root.pins(), [pin(9)]);
        // Opening the same one again changes nothing.
        let before = (pins.clone(), spaces.clone());
        pins.switch("b", &mut spaces, &all);
        assert_eq!((pins, spaces), before);
    }

    #[test]
    fn workspaces_are_kept() {
        let mut spaces = defaults();
        let pin = Pin(super::Pin::Material("abc".into()));
        spaces[0]
            .root
            .insert(pin, &Place::Beside(vec![], Side::Bottom));
        assert_eq!(load(&save(&spaces)), spaces);
        assert_eq!(load(&json!("nonsense")), defaults());
        assert_eq!(
            load(&json!([{ "name": "X", "layout": { "row": [] } }]))[0].root,
            Node::tabs(&[])
        );
    }
}
