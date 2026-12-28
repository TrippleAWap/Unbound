//! Offers to download Unity's built-in shaders when an avatar needs them and they are missing.

use egui::{Align, Layout, RichText, Spinner};

use super::widgets::{button, primary};
use super::{Editor, Folder, WindowCmd};
use crate::theme::semibold;

impl Editor {
    pub(super) fn shaders_dialog(&mut self, ctx: &egui::Context) {
        if self.unity_shaders.waiting.is_none() {
            return;
        }
        if self.settings.builtin_shaders().is_some()
            && let Some((path, prefab)) = self.unity_shaders.waiting.take()
        {
            self.open_prefab(path, prefab);
            return;
        }
        let p = self.pal;
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("shaders")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.label(
                RichText::new("Unity's built-in shaders are missing")
                    .family(semibold())
                    .size(13.0)
                    .color(p.fg),
            );
            let why = "Unbound needs them to show and build avatars. It can download them from \
                Unity's site (0.5 MB), and then opens your avatar. You only do this once.";
            ui.label(RichText::new(why).color(p.fg2));
            if let Some(problem) = &self.unity_shaders.problem {
                ui.label(RichText::new(problem).color(p.bad));
            }
            ui.add_space(4.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.download_shaders_button(ui);
                if button(ui, &p, "Choose folder…").clicked() {
                    self.cmds
                        .push(WindowCmd::PickFolder(Folder::BuiltinShaders));
                }
                close = button(ui, &p, "Cancel").clicked();
            });
        });
        if close || modal.should_close() {
            self.unity_shaders.waiting = None;
            self.unity_shaders.problem = None;
        }
    }

    pub(super) fn download_shaders_button(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        if self.unity_shaders.is_running() {
            ui.label(RichText::new("Downloading…").color(p.fg2));
            ui.add(Spinner::new().size(12.0).color(p.mute));
        } else if primary(ui, &p, "Download", true).clicked() {
            self.unity_shaders.start(ui.ctx());
        }
    }
}
