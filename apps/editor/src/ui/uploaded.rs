//! The dialog that changes an avatar already on VRChat, without a new build.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use avatar::upload::{Changes, change_live, read_png};
use egui::{Align, Layout, RichText};
use serde_json::Value;

use super::inspector::row;
use super::upload::{PICTURE, png, small};
use super::widgets::{button, elide, primary, switch};
use super::{Editor, WindowCmd};
use crate::account::{Account, Own};
use crate::theme::{Palette, semibold};

#[derive(Default, PartialEq)]
enum Picture {
    #[default]
    Keep,
    View,
    File(PathBuf),
}

#[derive(Default)]
pub struct Form {
    /// The avatar as it is on VRChat, and as it should be.
    was: Option<Own>,
    now: Own,
    picture: Picture,
    /// The opened avatar was looked for among the user's.
    picked: bool,
    /// Confirmed: starts as soon as the picture can be taken.
    go: bool,
}

/// A change being made.
pub type Changing = Receiver<Result<Value, String>>;

impl Form {
    fn pick(&mut self, a: &Own) {
        self.was = Some(a.clone());
        self.now = a.clone();
    }

    /// What differs from VRChat, without the picture.
    fn changes(&self) -> Changes {
        let Some(was) = &self.was else {
            return Changes::default();
        };
        let now = &self.now;
        let text = |was: &str, now: &str| (was != now).then(|| now.to_string());
        Changes {
            name: text(&was.name, &now.name),
            description: text(&was.description, &now.description),
            public: (was.public != now.public).then_some(now.public),
            image: None,
        }
    }

    fn can_save(&self) -> bool {
        let c = self.changes();
        let any = c.name.is_some() || c.description.is_some() || c.public.is_some();
        self.was.is_some()
            && !self.now.name.trim().is_empty()
            && (any || self.picture != Picture::Keep)
    }
}

impl Editor {
    /// Opens the dialog. Signs in again, so it starts from what VRChat has now.
    pub(super) fn edit_uploaded(&mut self) {
        self.uploaded_form = Some(Form::default());
        self.account.start(&self.ctx);
    }

    /// The PNG chosen for the picture.
    pub fn set_picture(&mut self, file: PathBuf) {
        if let Some(f) = &mut self.uploaded_form {
            f.picture = Picture::File(file);
        }
    }

    pub(super) fn uploaded_dialog(&mut self, ctx: &egui::Context) {
        let p = self.pal;
        let (Some(f), Some(pr)) = (&mut self.uploaded_form, self.project.as_deref_mut()) else {
            return;
        };
        if f.go {
            let image = match &f.picture {
                Picture::Keep => Ok(None),
                Picture::File(path) => read_png(path).map(Some),
                Picture::View => {
                    // Waits for a frame of the preview on its way.
                    let Some(px) = self.viewport.picture(&mut pr.scene, PICTURE) else {
                        ctx.request_repaint();
                        return;
                    };
                    png(PICTURE, &px).map(Some)
                }
            };
            match image {
                Ok(image) => {
                    let changes = Changes {
                        image,
                        ..f.changes()
                    };
                    let id = f.now.id.clone();
                    self.uploaded_form = None;
                    self.start_change(id, changes);
                }
                Err(e) => {
                    f.go = false;
                    self.error(format!("The picture: {e}"));
                }
            }
            return;
        }

        let (mut save, mut close, mut again, mut browse) = (false, false, false, false);
        let modal = egui::Modal::new(egui::Id::unique("uploaded")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.label(
                RichText::new("Edit an uploaded avatar")
                    .family(semibold())
                    .size(13.0)
                    .color(p.fg),
            );
            match &self.account {
                Account::SignedIn(who) => {
                    ui.label(small(format!("On the account of {}.", who.name), p.fg2));
                    if !f.picked {
                        let id = pr.session.blueprint();
                        if let Some(a) = who.avatars.iter().find(|a| Some(a.id.as_str()) == id) {
                            f.pick(a);
                        }
                        f.picked = true;
                    }
                    which(ui, &p, f, &who.avatars);
                    if f.was.is_some() {
                        browse = fields(ui, &p, f);
                    }
                }
                Account::Failed(e) => {
                    ui.label(small(e, p.bad));
                    again = button(ui, &p, "Try again").clicked();
                }
                _ => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(12.0).color(p.mute));
                        ui.label(small("Signing in…", p.fg2));
                    });
                }
            }
            ui.add_space(4.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = match f.changes().public {
                    Some(true) => "Save and make public",
                    Some(false) => "Save and make private",
                    None => "Save",
                };
                let ready = matches!(self.account, Account::SignedIn(_)) && f.can_save();
                save = primary(ui, &p, label, ready).clicked();
                close = button(ui, &p, "Cancel").clicked();
            });
        });
        if again {
            self.account.start(ctx);
        }
        if browse {
            self.cmds.push(WindowCmd::PickPicture);
        }
        if save {
            f.go = true;
            ctx.request_repaint();
        } else if close || modal.should_close() {
            self.uploaded_form = None;
        }
    }

    fn start_change(&mut self, id: String, changes: Changes) {
        let (tx, rx) = channel();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(change_live(&id, &changes));
            ctx.request_repaint();
        });
        self.last_upload = None;
        self.changing = Some(rx);
    }

    pub(super) fn poll_change(&mut self) {
        let Some(rx) = &self.changing else { return };
        let r = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("it stopped unexpectedly".into()),
        };
        self.changing = None;
        match r {
            Ok(a) => {
                let now = Own::from_record(&a);
                let seen = if now.public { "public" } else { "private" };
                let done = format!("Changed {}, which is {seen}", now.name);
                self.info(format!("{done}: {}", now.id));
                self.last_upload = Some(done);
                if let Account::SignedIn(who) = &mut self.account
                    && let Some(a) = who.avatars.iter_mut().find(|a| a.id == now.id)
                {
                    *a = now;
                }
            }
            Err(e) => {
                self.last_upload = Some(format!("Failed: {e}"));
                self.error(format!("Changing the uploaded avatar failed: {e}"));
            }
        }
    }
}

fn which(ui: &mut egui::Ui, p: &Palette, f: &mut Form, avatars: &[Own]) {
    if avatars.is_empty() {
        ui.label(small("No uploaded avatars were found on it.", p.mute));
        return;
    }
    row(ui, p, "Avatar", "", |ui| {
        let shown = f.was.as_ref().map_or("Choose one", |a| &a.name);
        egui::ComboBox::from_id_salt("uploaded-avatar")
            .selected_text(elide(shown, 36))
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for a in avatars {
                    let on = f.was.as_ref().is_some_and(|w| w.id == a.id);
                    let r = ui.selectable_label(on, elide(&a.name, 40));
                    if r.on_hover_text(&a.id).clicked() && !on {
                        f.pick(a);
                    }
                }
            });
    });
}

/// Returns whether to ask for a PNG.
fn fields(ui: &mut egui::Ui, p: &Palette, f: &mut Form) -> bool {
    let a = &mut f.now;
    row(ui, p, "Name", "", |ui| {
        ui.add(egui::TextEdit::singleline(&mut a.name).desired_width(f32::INFINITY))
    });
    row(ui, p, "Description", "", |ui| {
        ui.add(
            egui::TextEdit::multiline(&mut a.description)
                .desired_rows(2)
                .desired_width(f32::INFINITY),
        )
    });
    row(ui, p, "Public", "Anyone can use it", |ui| {
        switch(ui, p, &mut a.public)
    });
    let mut browse = false;
    row(ui, p, "Picture", "", |ui| {
        ui.selectable_value(&mut f.picture, Picture::Keep, "Keep");
        ui.selectable_value(&mut f.picture, Picture::View, "3D view")
            .on_hover_text("What the 3D view shows now");
        let file = match &f.picture {
            Picture::File(path) => path.file_name().map(|n| n.to_string_lossy().into_owned()),
            _ => None,
        };
        let label = file.as_deref().map_or("PNG file…".into(), |n| elide(n, 24));
        browse = ui.selectable_label(file.is_some(), label).clicked();
    });
    ui.label(small(
        "Its build stays as it is. To send your edits, upload it.",
        p.mute,
    ));
    browse
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_differs_is_sent() {
        let mut f = Form::default();
        assert!(!f.can_save());
        f.pick(&Own {
            id: "avtr_1".into(),
            name: "Bot".into(),
            description: "Beeps".into(),
            public: false,
        });
        assert!(!f.can_save());
        f.picture = Picture::View;
        assert!(f.can_save());
        f.picture = Picture::Keep;

        f.now.public = true;
        let c = f.changes();
        assert_eq!((c.name, c.description, c.public), (None, None, Some(true)));
        assert!(f.can_save());

        f.now.description.clear();
        assert_eq!(f.changes().description.as_deref(), Some(""));
        f.now.name = " ".into();
        assert!(!f.can_save());
    }
}
