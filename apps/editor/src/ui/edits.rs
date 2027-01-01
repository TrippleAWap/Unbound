//! Editing around the panels: the queue of edits, undo and redo, saving and exporting, and the
//! preview that follows.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{TryRecvError, channel};

use avatar::{Op, Session};
use egui::{Align, Key, Layout, Modifiers, RichText};

use super::inspector::InspectorUi;
use super::{Editor, Page, WindowCmd, widgets};
use crate::project::lower_priority;
use crate::theme::semibold;

/// Edits the widgets of a frame asked for, applied once it is laid out.
#[derive(Default)]
pub struct Edits(Vec<(Op, bool)>);

impl Edits {
    /// One undo step.
    pub fn push(&mut self, op: Op) {
        self.0.push((op, false));
    }

    /// Part of a gesture: repeats for the same target join one step until it ends.
    pub fn live(&mut self, op: Op) {
        self.0.push((op, true));
    }
}

/// What waits for an answer about unsaved edits.
pub enum Leave {
    Close,
    Open(PathBuf, Option<String>),
}

impl Editor {
    pub(super) fn open_or_ask(&mut self, path: PathBuf, prefab: Option<String>) {
        if self.dirty() {
            self.leave = Some(Leave::Open(path, prefab));
        } else {
            self.open_prefab(path, prefab);
        }
    }

    fn dirty(&self) -> bool {
        self.project.as_ref().is_some_and(|p| p.session.dirty())
    }

    /// Whether the window can close now; asks about unsaved edits when it can't.
    pub fn may_close(&mut self) -> bool {
        if let Some(u) = &mut self.upload
            && !std::mem::replace(&mut u.leaving, true)
        {
            self.warn("An upload is running; close again to stop it".into());
            self.reveal(crate::dock::Panel::Console);
            return false;
        }
        let clean = !self.dirty();
        if !clean {
            self.leave = Some(Leave::Close);
        }
        clean
    }

    /// Saves the edits beside the package.
    fn save(&mut self) -> bool {
        if self.project.is_none() {
            return true;
        }
        let mut file = None;
        self.change(|s| {
            let r = s.save_recipe();
            let (f, notes) = r.map_err(|e| format!("Saving the edits failed: {e}"))?;
            file = Some(f);
            Ok(notes)
        });
        if let Some(f) = &file {
            self.info(format!("Saved the edits to {}", f.display()));
        }
        file.is_some()
    }

    /// Picks up edits an MCP client (or another editor) saved.
    fn pick_up(&mut self) {
        let mut new = false;
        self.change(|s| {
            let r = s.sync_recipe();
            let r = r.map_err(|e| format!("Edits saved elsewhere can't be read: {e}"))?;
            new = r.is_some();
            Ok(r.unwrap_or_default())
        });
        if new {
            self.info("Picked up edits saved elsewhere".into());
        }
    }

    /// Writes the package with its edits to `out`, in the background.
    pub fn export_package(&mut self, out: PathBuf) {
        let Some(pr) = &self.project else { return };
        let (tx, rx) = channel();
        let project = pr.session.project().clone();
        let (package, file) = (pr.session.package().to_path_buf(), out.clone());
        let ctx = self.ctx.clone();
        std::thread::Builder::new()
            .name("export package".into())
            .spawn(move || {
                lower_priority();
                let _ = tx.send(avatar::export(&project, &package, &file));
                ctx.request_repaint();
            })
            .expect("spawn a thread");
        self.info(format!("Exporting {}", out.display()));
        self.export = Some((rx, out));
    }

    pub(super) fn poll_export(&mut self) {
        let Some((rx, out)) = &self.export else {
            return;
        };
        let r = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("it stopped unexpectedly".into()),
        };
        let out = out.display().to_string();
        self.export = None;
        match r {
            Ok(()) => self.info(format!("Exported {out}")),
            Err(e) => self.error(format!("Exporting {out} failed: {e}")),
        }
    }

    /// Whether the avatar's animators run.
    pub(super) fn playing(&self) -> bool {
        self.page == Page::Work && self.dock.playing()
    }

    /// Start of a frame: shortcuts, undo steps and the preview.
    pub(super) fn begin_edits(&mut self, ctx: &egui::Context) {
        // A press starts a new undo step, and letting go ends the last one.
        let (down, pressed) = ctx.input(|i| (i.pointer.any_down(), i.pointer.any_pressed()));
        if (pressed || !down)
            && let Some(pr) = &mut self.project
        {
            pr.session.seal();
        }
        if !down && self.project.as_ref().is_some_and(|p| p.watch.take()) {
            self.pick_up();
        }
        if self.leave.is_none()
            && self.toggle_form.is_none()
            && self.upload_form.is_none()
            && self.uploaded_form.is_none()
        {
            self.shortcuts(ctx);
        }
        self.follow(!down);
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let pressed = |m, k| ctx.input_mut(|i| i.consume_key(m, k));
        if pressed(Modifiers::COMMAND, Key::O) {
            self.cmds.push(WindowCmd::OpenDialog);
        }
        if self.project.is_none() {
            return;
        }
        if pressed(Modifiers::COMMAND, Key::S) {
            self.save();
        }
        // In a text field they are the field's.
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let shift = Modifiers::COMMAND | Modifiers::SHIFT;
        if pressed(shift, Key::Z) || pressed(Modifiers::COMMAND, Key::Y) {
            self.redo();
        } else if pressed(Modifiers::COMMAND, Key::Z) {
            self.undo();
        }
    }

    /// Brings the preview, and the values kept per parameter, in step with the edits.
    fn follow(&mut self, idle: bool) {
        let play = self.playing();
        let (Some(pr), Some((_, device))) = (self.project.as_deref_mut(), &self.device) else {
            return;
        };
        pr.list_tried();
        let list = &pr.tried;
        if !list.iter().map(|x| &x.name).eq(&self.toggle_names) {
            let names = std::mem::take(&mut self.toggle_names);
            let old: HashMap<String, f32> = names.into_iter().zip(self.toggles.drain(..)).collect();
            for x in list {
                let v = old.get(&x.name).copied().unwrap_or(x.default);
                self.toggles.push(v);
                self.toggle_names.push(x.name.clone());
            }
        }
        if idle {
            pr.recount();
        }
        pr.run_tools = self.settings.tools_in_preview;
        let did = pr.follow(device, play, &self.toggles, idle, &self.ctx);
        if did.redraw {
            self.viewport.invalidate();
        }
        if did.rebuilt {
            self.inspect.forget();
            self.pins.values_mut().for_each(InspectorUi::forget);
        }
        for w in did.warnings {
            // A new scene repeats what it can't draw.
            if !self.log.iter().any(|(_, l)| *l == w) {
                self.warn(w);
            }
        }
        if let Some(e) = did.error {
            self.error(e);
        }
    }

    /// Applies the frame's edits.
    pub(super) fn apply_edits(&mut self) {
        let edits = std::mem::take(&mut self.edits.0);
        if edits.is_empty() {
            return;
        }
        for (op, live) in edits {
            self.change(|s| if live { s.apply_live(op) } else { s.apply(op) });
        }
        self.ctx.request_repaint();
    }

    /// Runs an edit, undo or redo, keeping the selection on the same objects.
    fn change(&mut self, f: impl FnOnce(&mut Session) -> Result<Vec<String>, String>) {
        let Some(pr) = &mut self.project else { return };
        let ids = |s: &Session| -> Vec<i64> {
            let nodes = s.avatar().nodes.iter();
            nodes.map(|n| n.game_object_id).collect()
        };
        let before = ids(&pr.session);
        let r = f(&mut pr.session);
        let after = ids(&pr.session);
        if before != after {
            let now = |n: usize| after.iter().position(|id| *id == before[n]);
            self.scene.selected = self.scene.selected.and_then(now);
            self.scene.open = self.scene.open.iter().filter_map(|&n| now(n)).collect();
        }
        match r {
            Ok(notes) => notes.into_iter().for_each(|n| self.warn(n)),
            Err(e) => self.error(e),
        }
    }

    fn undo(&mut self) {
        self.change(|s| {
            s.undo();
            Ok(Vec::new())
        });
    }

    fn redo(&mut self) {
        self.change(|s| {
            s.redo();
            Ok(Vec::new())
        });
    }

    /// Save, redo and undo, right to left.
    pub(super) fn history_buttons(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let Some(pr) = &self.project else { return };
        let s = &pr.session;
        let (undo, redo) = (s.undo_label(), s.redo_label());
        let tip = |verb: &str, what: Option<&str>, keys: &str| {
            let what = what.map(|w| format!(" {w}")).unwrap_or_default();
            format!("{verb}{what} · {keys}")
        };
        let save = tip("Keep the edits beside the package", None, "Ctrl+S");
        let mut clicked = |label: &str, on: bool, help: String| {
            ui.add_enabled_ui(on, |ui| widgets::flat(ui, &p, label))
                .inner
                .on_hover_text(help)
                .clicked()
        };
        let save = clicked("Save", s.dirty(), save);
        let redo = clicked("Redo", redo.is_some(), tip("Redo", redo, "Ctrl+Y"));
        let undo = clicked("Undo", undo.is_some(), tip("Undo", undo, "Ctrl+Z"));
        if save {
            self.save();
        } else if redo {
            self.redo();
        } else if undo {
            self.undo();
        }
    }

    /// Asks about unsaved edits before closing or opening something else.
    pub(super) fn leave_dialog(&mut self, ctx: &egui::Context) {
        if self.leave.is_none() {
            return;
        }
        let p = self.pal;
        let (mut save, mut discard, mut cancel) = (false, false, false);
        let modal = egui::Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.label(
                RichText::new("Save your edits?")
                    .family(semibold())
                    .size(13.0)
                    .color(p.fg),
            );
            ui.label(
                RichText::new(
                    "They are kept in a file beside the package, which itself stays as it is.",
                )
                .color(p.fg2),
            );
            ui.add_space(4.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                save = widgets::primary(ui, &p, "Save", true).clicked();
                discard = widgets::button(ui, &p, "Don't save").clicked();
                cancel = widgets::button(ui, &p, "Cancel").clicked();
            });
        });
        if save || discard {
            let leave = self.leave.take().expect("checked");
            if save && !self.save() {
                return;
            }
            match leave {
                Leave::Close => self.cmds.push(WindowCmd::Close),
                Leave::Open(path, prefab) => self.open_prefab(path, prefab),
            }
        } else if cancel || modal.should_close() {
            self.leave = None;
            self.restarts = false;
        }
    }
}
