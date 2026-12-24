//! What a newer release changes, and the button that installs it.

use egui::text::LayoutJob;
use egui::{Align, FontId, Layout, RichText, TextFormat};

use super::widgets::{button, primary};
use super::{Editor, WindowCmd};
use crate::theme::{Palette, semibold};
use crate::update::{State, Version, own_folder};

const CHANGES_HEIGHT: f32 = 360.0;

impl Editor {
    /// Says in the title bar that there is something new.
    pub(super) fn update_button(&mut self, ui: &mut egui::Ui) {
        let label = match &self.updater.state {
            State::Available(r) => format!("Update to {}", r.version),
            State::Installing(..) => "Updating…".to_string(),
            State::Installed(_) => "Restart to update".to_string(),
            State::Unknown | State::Checking(_) | State::Latest => return,
        };
        if button(ui, &self.pal, &label).clicked() {
            self.updater.is_dialog_open = true;
        }
    }

    pub(super) fn update_dialog(&mut self, ctx: &egui::Context) {
        let p = self.pal;
        let Some(release) = self
            .updater
            .release()
            .filter(|_| self.updater.is_dialog_open)
        else {
            return;
        };
        let is_busy = self.bundle.is_some() || self.upload.is_some() || self.export.is_some();
        let (mut install, mut restart, mut close) = (false, false, false);
        let modal = egui::Modal::new(egui::Id::unique("update")).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            let title = format!("Unbound {}", release.version);
            ui.label(heading(title, 13.0, &p));
            let current = format!("You have {}. New since then:", Version::current());
            ui.label(RichText::new(current).color(p.mute));
            let area = egui::ScrollArea::vertical().max_height(CHANGES_HEIGHT);
            area.auto_shrink([false, true]).show(ui, |ui| {
                for (version, notes) in &release.changes {
                    if release.changes.len() > 1 {
                        ui.add_space(4.0);
                        ui.label(heading(version.to_string(), 13.0, &p));
                    }
                    changes(ui, &p, notes);
                }
            });
            if let Some(problem) = &self.updater.problem {
                ui.label(RichText::new(format!("Updating failed: {problem}")).color(p.bad));
            }
            ui.add_space(4.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                match &self.updater.state {
                    State::Installing(..) => {
                        let size = release.bytes as f64 / 1e6;
                        ui.label(RichText::new(format!("Downloading {size:.0} MB…")).color(p.fg2));
                        ui.add(egui::Spinner::new().size(12.0).color(p.mute));
                    }
                    State::Installed(_) => {
                        let label = if is_busy {
                            "Restart (once the build is done)"
                        } else {
                            "Restart now"
                        };
                        restart = primary(ui, &p, label, !is_busy).clicked();
                    }
                    _ if own_folder().is_some() => {
                        install = primary(ui, &p, "Update", true).clicked();
                    }
                    _ => {}
                }
                close = button(ui, &p, "Later").clicked();
                ui.hyperlink_to("On GitHub", &release.page);
            });
        });
        if close || modal.should_close() {
            self.updater.is_dialog_open = false;
        }
        if install {
            self.updater.install(ctx);
        }
        if restart {
            self.updater.is_dialog_open = false;
            self.restarts = true;
            if self.may_close() {
                self.cmds.push(WindowCmd::Close);
            }
        }
    }

    /// Starts the release that was just installed, with the avatar that was open.
    pub(super) fn start_again(&self) {
        let Ok(program) = std::env::current_exe() else {
            return;
        };
        let mut command = std::process::Command::new(program);
        if let Some(project) = &self.project {
            command.arg(project.session.package());
        }
        // The window is gone by now, so there is nowhere to tell of a failure.
        let _ = command.spawn();
    }
}

fn heading(text: String, size: f32, p: &Palette) -> RichText {
    RichText::new(text)
        .family(semibold())
        .size(size)
        .color(p.fg)
}

/// Draws the Markdown that release notes use: headings, lists and bold text.
fn changes(ui: &mut egui::Ui, p: &Palette, notes: &str) {
    for line in notes.lines().map(str::trim_end).filter(|l| !l.is_empty()) {
        if let Some(text) = line.strip_prefix('#') {
            let text = text.trim_start_matches('#').trim();
            ui.label(heading(text.to_string(), 12.0, p));
            continue;
        }
        let item = line.trim_start().strip_prefix("- ");
        ui.horizontal_top(|ui| {
            if item.is_some() {
                ui.label(RichText::new("•").color(p.mute));
            }
            ui.add(egui::Label::new(with_bold(item.unwrap_or(line), p)).wrap());
        });
    }
}

fn with_bold(line: &str, p: &Palette) -> LayoutJob {
    let mut job = LayoutJob::default();
    for (i, part) in line.split("**").enumerate() {
        let (font, color) = if i % 2 == 1 {
            (FontId::new(12.0, semibold()), p.fg)
        } else {
            (FontId::proportional(12.0), p.fg2)
        };
        job.append(&part.replace('`', ""), 0.0, TextFormat::simple(font, color));
    }
    job
}
