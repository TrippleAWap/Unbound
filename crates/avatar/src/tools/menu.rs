//! Growing the avatar's menu past what one page holds.

use std::collections::HashMap;

use import::menu::{ControlType, MAX_CONTROLS, Menu, MenuControl, MenuTree, expressions_menu};
use import::project::Project;

pub(super) struct Menus {
    pub tree: MenuTree,
    /// Where the controls of each menu asset ended up; one asset may be added several times.
    copies: HashMap<String, Vec<usize>>,
}

/// Applies `f` to every parameter name of a control.
pub(super) fn rename_control(c: &mut MenuControl, f: &dyn Fn(&str) -> String) {
    for p in std::iter::once(&mut c.parameter).chain(&mut c.sub_parameters) {
        if !p.is_empty() {
            *p = f(p);
        }
    }
}

impl Menus {
    pub fn new(tree: MenuTree) -> Menus {
        let mut copies: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, m) in tree.menus.iter().enumerate() {
            if let Some(g) = &m.guid {
                copies.entry(g.clone()).or_default().push(i);
            }
        }
        Menus { tree, copies }
    }

    pub fn copies(&self, guid: &str) -> &[usize] {
        self.copies.get(guid).map_or(&[], Vec::as_slice)
    }

    pub fn add_menu(&mut self, name: &str) -> usize {
        self.tree.menus.push(Menu {
            guid: None,
            name: name.to_string(),
            controls: Vec::new(),
        });
        self.tree.menus.len() - 1
    }

    pub fn push(&mut self, menu: usize, control: MenuControl) {
        self.tree.menus[menu].controls.push(control);
    }

    /// Adds a copy of a menu asset and all it opens, with its parameters renamed; returns the
    /// copy's index.
    pub fn add_asset(
        &mut self,
        project: &Project,
        guid: &str,
        rename: &dyn Fn(&str) -> String,
    ) -> Result<usize, String> {
        let added = expressions_menu(project, guid)?;
        let base = self.tree.menus.len();
        for mut m in added.menus {
            for c in &mut m.controls {
                rename_control(c, rename);
                c.sub_menu = c.sub_menu.map(|s| s + base);
            }
            if let Some(g) = m.guid.take() {
                let at = self.tree.menus.len();
                self.copies.entry(g).or_default().push(at);
            }
            self.tree.menus.push(m);
        }
        Ok(base + added.root)
    }

    /// Adds the controls of a menu asset to `menu`.
    pub fn append_asset(
        &mut self,
        project: &Project,
        guid: &str,
        menu: usize,
        rename: &dyn Fn(&str) -> String,
    ) -> Result<(), String> {
        let copy = self.add_asset(project, guid, rename)?;
        let controls = std::mem::take(&mut self.tree.menus[copy].controls);
        self.tree.menus[menu].controls.extend(controls);
        // What is installed into this asset now belongs where its controls went.
        let copies = self.copies.get_mut(guid).expect("added above");
        *copies.last_mut().expect("added above") = menu;
        Ok(())
    }

    fn opened_by(&self, menu: usize, name: &str) -> Option<usize> {
        let controls = &self.tree.menus[menu].controls;
        let c = controls
            .iter()
            .find(|c| c.ty == ControlType::SubMenu && c.name == name)?;
        c.sub_menu
    }

    /// The sub-menu at `path` (names separated by `/`), made where missing.
    pub fn at_path(&mut self, path: &str) -> usize {
        let mut at = self.tree.root;
        for name in path.split('/').map(str::trim).filter(|p| !p.is_empty()) {
            at = self.opened_by(at, name).unwrap_or_else(|| {
                let new = self.add_menu(name);
                let mut c = MenuControl::new(ControlType::SubMenu, name);
                c.sub_menu = Some(new);
                self.push(at, c);
                new
            });
        }
        at
    }

    /// The menu and position of the control at `path`.
    pub fn control_at(&self, path: &str) -> Option<(usize, usize)> {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let mut parts = folder.split('/').filter(|p| !p.is_empty());
        let menu = parts.try_fold(self.tree.root, |at, name| self.opened_by(at, name))?;
        let controls = &self.tree.menus[menu].controls;
        let at = controls.iter().position(|c| c.name == name)?;
        Some((menu, at))
    }

    /// Moves what doesn't fit on a page to further pages.
    pub fn split_pages(&mut self) {
        let mut at = 0;
        while at < self.tree.menus.len() {
            if self.tree.menus[at].controls.len() > MAX_CONTROLS {
                let rest = self.tree.menus[at].controls.split_off(MAX_CONTROLS - 1);
                let name = self.tree.menus[at].name.clone();
                let next = self.add_menu(&name);
                self.tree.menus[next].controls = rest;
                let mut more = MenuControl::new(ControlType::SubMenu, "More");
                more.sub_menu = Some(next);
                self.push(at, more);
            }
            at += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_menus_continue_on_another_page() {
        let mut m = Menus::new(MenuTree::empty());
        for i in 0..20 {
            let at = m.at_path("Clothes/Tops");
            m.push(at, MenuControl::new(ControlType::Toggle, format!("{i}")));
        }
        assert_eq!(m.control_at("Clothes/Tops/12").map(|c| c.1), Some(12));
        m.split_pages();
        assert_eq!(m.tree.menus[m.tree.root].controls.len(), 1);
        let mut at = m.at_path("Clothes/Tops");
        let mut names = Vec::new();
        loop {
            let page = &m.tree.menus[at].controls;
            assert!(page.len() <= MAX_CONTROLS);
            let toggles = page.iter().filter(|c| c.ty == ControlType::Toggle);
            names.extend(toggles.map(|c| c.name.clone()));
            match m.opened_by(at, "More") {
                Some(next) => at = next,
                None => break,
            }
        }
        assert_eq!(names, (0..20).map(|i| i.to_string()).collect::<Vec<_>>());
    }
}
