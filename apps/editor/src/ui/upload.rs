//! The Upload panel and the dialog that sends the avatar to VRChat (mockup F9).

use avatar::upload::{Request, Uploaded, WARNINGS};
use egui::{Align, Layout, RichText};

use super::inspector::row;
use super::pages::padded;
use super::widgets::{button, elide, primary, switch};
use super::{Editor, WindowCmd};
use crate::account::{Account, Own};
use crate::project::Loaded;
use crate::theme::{Palette, semibold};
use crate::upload::{Job, Msg};

/// VRChat's thumbnail size.
pub(super) const PICTURE: (u32, u32) = (1200, 900);

/// The upload dialog.
pub struct Form {
    request: Request,
    /// The avatar to update was picked (or made new) by hand.
    picked: bool,
    warnings: [bool; WARNINGS.len()],
    /// An update sends a new picture.
    picture: bool,
    rights: bool,
    /// Confirmed: starts as soon as the picture can be taken.
    go: bool,
}

impl Form {
    fn new(pr: &Loaded) -> Form {
        Form {
            request: Request {
                id: pr.session.blueprint().map(str::to_string),
                name: pr.name.clone(),
                ..Request::default()
            },
            picked: false,
            warnings: Default::default(),
            picture: false,
            rights: false,
            go: false,
        }
    }
}

pub(super) fn png((w, h): (u32, u32), rgba: &[u8]) -> Result<Vec<u8>, String> {
    let px = rgba.as_chunks::<4>().0;
    let rgb: Vec<u8> = px.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()
        .and_then(|mut w| w.write_image_data(&rgb))
        .map_err(|e| e.to_string())?;
    Ok(out)
}

pub(super) fn small(text: impl Into<String>, color: egui::Color32) -> RichText {
    RichText::new(text).size(12.0).color(color)
}

impl Editor {
    pub(super) fn upload(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        padded(ui, |ui| {
            ui.label(
                RichText::new("Upload to VRChat")
                    .family(semibold())
                    .size(13.0)
                    .color(p.fg),
            );
            ui.add_space(8.0);
            ui.label(small("Builds the avatar with your edits and sends it to the account the VRChat app is signed in to. Or save the bundle (.vrca), or export a package to finish in Unity.", p.mute));
            ui.add_space(12.0);
            let wait = |ui: &mut egui::Ui, text: String| {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(12.0).color(p.mute));
                    ui.label(small(text, p.fg2));
                });
            };
            if let Some(u) = &self.upload {
                let s = u.started.elapsed().as_secs_f32();
                wait(ui, format!("{} · {s:.0} s", u.status));
                if u.done > 0.0 {
                    ui.add_space(6.0);
                    ui.add(
                        egui::ProgressBar::new(u.done)
                            .desired_height(6.0)
                            .fill(p.accent),
                    );
                }
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs(1));
            } else if let Some(b) = &self.bundle {
                let s = b.started.elapsed().as_secs_f32();
                wait(ui, format!("{} · {s:.0} s", b.status));
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs(1));
            } else {
                if let Some(u) = &self.last_upload {
                    ui.label(small(u, p.fg2));
                }
                if let Some((path, summary)) = &self.last_bundle {
                    let file = path
                        .file_name()
                        .map_or_else(String::new, |f| f.to_string_lossy().into_owned());
                    ui.label(small(format!("Saved {file}"), p.fg2))
                        .on_hover_text(path.display().to_string());
                    ui.label(small(summary, p.mute));
                }
            }
            if self.changing.is_some() {
                wait(ui, "Changing the uploaded avatar".into());
            }
            if self.export.is_some() {
                wait(ui, "Exporting the package".into());
            }
            let building = self.bundle.is_some() || self.upload.is_some();
            let sending = self.upload.is_some() || self.changing.is_some();
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if primary(ui, &p, "Upload…", !building && !sending).clicked() {
                    self.upload_form = self.project.as_deref().map(Form::new);
                    if !matches!(self.account, Account::SignedIn(_)) {
                        self.account.start(ui.ctx());
                    }
                }
                ui.add_enabled_ui(!building, |ui| {
                    if button(ui, &p, "Save .vrca only").clicked() {
                        self.cmds.push(WindowCmd::SaveBundle);
                    }
                });
                ui.add_enabled_ui(self.export.is_none(), |ui| {
                    if button(ui, &p, "Export .unitypackage").clicked() {
                        self.cmds.push(WindowCmd::ExportPackage);
                    }
                });
            });
            ui.add_enabled_ui(!sending, |ui| {
                let b = button(ui, &p, "Edit uploaded…");
                let hint = "Change an avatar's name, description, picture or who can use it, without a new build";
                if b.on_hover_text(hint).clicked() {
                    self.edit_uploaded();
                }
            });
        });
    }

    pub(super) fn upload_dialog(&mut self, ctx: &egui::Context) {
        let p = self.pal;
        let (Some(f), Some(pr)) = (&mut self.upload_form, self.project.as_deref_mut()) else {
            return;
        };
        if f.go {
            // Waits for a frame of the preview on its way.
            let image = if f.request.id.is_none() || f.picture {
                let Some(px) = self.viewport.picture(&mut pr.scene, PICTURE) else {
                    ctx.request_repaint();
                    return;
                };
                Some(png(PICTURE, &px))
            } else {
                None
            };
            let f = self.upload_form.take().expect("checked");
            match image.transpose() {
                Ok(image) => self.start_upload(Request { image, ..f.request }),
                Err(e) => self.error(format!("The thumbnail: {e}")),
            }
            return;
        }

        let (mut send, mut close, mut again) = (false, false, false);
        let modal = egui::Modal::new(egui::Id::unique("upload")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.label(
                RichText::new("Upload to VRChat")
                    .family(semibold())
                    .size(13.0)
                    .color(p.fg),
            );
            let ready = match &self.account {
                Account::SignedIn(who) => {
                    ui.label(small(format!("To the account of {}.", who.name), p.fg2));
                    if !f.picked {
                        // The package may carry its creator's ID; one reserved here is ours.
                        let mine = |id: &String| who.avatars.iter().any(|a| a.id == *id);
                        let ours = pr.session.uploaded_here();
                        f.request.id = f.request.id.take().filter(|id| ours || mine(id));
                        f.picked = true;
                    }
                    target(ui, &p, f, &who.avatars);
                    true
                }
                Account::Failed(e) => {
                    ui.label(small(e, p.bad));
                    again = button(ui, &p, "Try again").clicked();
                    false
                }
                _ => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(12.0).color(p.mute));
                        ui.label(small("Signing in…", p.fg2));
                    });
                    false
                }
            };
            if ready {
                details(ui, &p, f);
            }
            ui.add_space(4.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let named = f.request.id.is_some() || !f.request.name.trim().is_empty();
                let label = match (&f.request.id, f.request.public) {
                    (Some(_), _) => "Update the avatar",
                    (None, true) => "Upload publicly",
                    (None, false) => "Upload",
                };
                send = primary(ui, &p, label, ready && named && f.rights).clicked();
                close = button(ui, &p, "Cancel").clicked();
            });
        });
        if again {
            self.account.start(ctx);
        }
        if send {
            f.go = true;
            let on = WARNINGS.iter().zip(f.warnings).filter(|(_, on)| *on);
            f.request.warnings = on.map(|((tag, _), _)| tag.to_string()).collect();
            ctx.request_repaint();
        } else if close || modal.should_close() {
            self.upload_form = None;
        }
    }

    fn start_upload(&mut self, request: Request) {
        let Some(pr) = &self.project else { return };
        if self.bundle.is_some() || self.upload.is_some() {
            return;
        }
        // As in `save_bundle`.
        self.prebuild = None;
        let job = Job {
            project: pr.session.project().clone(),
            prefab: pr.session.prefab().to_string(),
            folders: pr.folders.clone(),
            request,
            optimize: self.settings.optimize,
        };
        self.last_upload = None;
        self.info(format!("Uploading {}", pr.name));
        self.upload = Some(crate::upload::spawn(job, self.ctx.clone()));
    }

    pub(super) fn poll_upload(&mut self) {
        while let Some(m) = self.upload.as_mut().and_then(|u| u.poll()) {
            match m {
                Msg::Status(..) => {}
                Msg::Reserved(id) => self.remember(&id),
                Msg::Done(r) => {
                    self.upload = None;
                    match r {
                        Ok(u) => self.uploaded(u),
                        Err(e) => {
                            self.last_upload = Some(format!("Failed: {e}"));
                            self.error(format!("The upload failed: {e}"));
                        }
                    }
                }
            }
        }
    }

    fn uploaded(&mut self, u: Uploaded) {
        self.remember(&u.id);
        for w in &u.warnings {
            self.warn(format!("Upload: left out {w}"));
        }
        let verb = if u.new { "Uploaded" } else { "Updated" };
        let done = format!("{verb} {} ({:.1} MB)", u.name, u.bytes as f64 / 1e6);
        self.info(format!("{done}: {}", u.id));
        self.last_upload = Some(done);
        if let Account::SignedIn(who) = &mut self.account
            && !who.avatars.iter().any(|a| a.id == u.id)
        {
            let new = Own {
                id: u.id,
                name: u.name,
                ..Own::default()
            };
            who.avatars.insert(0, new);
        }
    }

    /// Keeps the avatar's ID, so the next upload updates it.
    fn remember(&mut self, id: &str) {
        let Some(pr) = &mut self.project else { return };
        if let Err(e) = pr.session.set_blueprint(id) {
            self.error(format!("Couldn't remember the avatar's ID {id}: {e}"));
        }
    }
}

/// Which avatar it goes to.
fn target(ui: &mut egui::Ui, p: &Palette, f: &mut Form, avatars: &[Own]) {
    const NEW: &str = "A new avatar";
    row(ui, p, "Avatar", "The one that gets this build", |ui| {
        let id = &mut f.request.id;
        let shown = match id {
            None => NEW,
            Some(id) => avatars
                .iter()
                .find(|a| a.id == *id)
                .map_or(id.as_str(), |a| &a.name),
        };
        egui::ComboBox::from_id_salt("upload-target")
            .selected_text(elide(shown, 36))
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                ui.selectable_value(id, None, NEW);
                for a in avatars {
                    ui.selectable_value(id, Some(a.id.clone()), elide(&a.name, 40))
                        .on_hover_text(&a.id);
                }
            });
    });
}

fn details(ui: &mut egui::Ui, p: &Palette, f: &mut Form) {
    let r = &mut f.request;
    if r.id.is_none() {
        row(ui, p, "Name", "", |ui| {
            ui.add(egui::TextEdit::singleline(&mut r.name).desired_width(f32::INFINITY))
        });
        row(ui, p, "Description", "", |ui| {
            ui.add(egui::TextEdit::singleline(&mut r.description).desired_width(f32::INFINITY))
        });
        row(ui, p, "Public", "Anyone can use it", |ui| {
            switch(ui, p, &mut r.public)
        });
        ui.label(small("Content warnings", p.fg2));
        for ((_, label), on) in WARNINGS.iter().zip(&mut f.warnings) {
            ui.checkbox(on, small(*label, p.fg2));
        }
        ui.label(small("Its picture is what the 3D view shows now.", p.mute));
    } else {
        ui.label(small(
            "Replaces its build. Its name, visibility and content warnings stay as they are on VRChat; \"Edit uploaded…\" changes the first two.",
            p.mute,
        ));
        row(
            ui,
            p,
            "New picture",
            "From what the 3D view shows now",
            |ui| switch(ui, p, &mut f.picture),
        );
    }
    ui.checkbox(
        &mut f.rights,
        small("I have the rights to upload everything in it", p.fg),
    );
}
