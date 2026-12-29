//! The Settings page: groups of rows, each with a name, what it does and its control.

use std::path::Path;

use avatar::tools::OptimizeFor;
use egui::{Align, CornerRadius, Frame, Label, Layout, RichText, Stroke, UiBuilder, Vec2, vec2};
use renderer::backend::BackendKind;

use super::widgets::{button, switch};
use super::{Editor, Folder, Page, WindowCmd};
use crate::account::Account;
use crate::theme::{Palette, semibold, size};
use crate::update::{State, Version};

const COLUMN: f32 = 680.0;
const CONTROLS: f32 = 190.0;
const ROW_PADDING: Vec2 = vec2(14.0, 10.0);
const PATH_LENGTH: usize = 64;

impl Editor {
    pub(super) fn settings_page(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.bg1))
            .show(ui, |ui| {
                let area = egui::ScrollArea::vertical().auto_shrink(false);
                area.show(ui, |ui| {
                    let width = COLUMN.min(ui.available_width() - 40.0);
                    let side = (ui.available_width() - width) / 2.0;
                    ui.add_space(20.0);
                    let page = |ui: &mut egui::Ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        self.general_settings(ui, &p);
                        self.build_settings(ui, &p);
                        self.preview_settings(ui, &p);
                        self.folder_settings(ui, &p);
                        self.update_settings(ui, &p);
                    };
                    ui.horizontal_top(|ui| {
                        ui.add_space(side);
                        ui.vertical(page);
                    });
                });
            });
        if self.settings.builtin_shaders().is_none() && self.page == Page::Settings {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(1));
        }
    }

    fn general_settings(&mut self, ui: &mut egui::Ui, p: &Palette) {
        group(ui, p, "General", |ui| {
            let status = match &self.account {
                Account::SignedOut => "Uses the sign-in of the VRChat app on this PC.".to_string(),
                Account::Working(_) => "Signing in…".to_string(),
                Account::SignedIn(who) => format!("Signed in as {}.", who.name),
                Account::Failed(e) => e.clone(),
            };
            row(ui, p, "VRChat account", &status, |ui| match &self.account {
                Account::Working(_) => {
                    ui.add(egui::Spinner::new().size(12.0).color(p.mute));
                }
                Account::SignedIn(_) => {
                    if button(ui, p, "Sign out").clicked() {
                        self.account = Account::SignedOut;
                    }
                }
                Account::SignedOut | Account::Failed(_) => {
                    if button(ui, p, "Sign in").clicked() {
                        self.account.start(ui.ctx());
                    }
                }
            });
            let mut light = self.settings.light;
            if switch_row(ui, p, "Light theme", "", &mut light) {
                let ctx = ui.ctx().clone();
                self.set_light(&ctx, light);
                self.settings.save();
            }
        });
    }

    fn build_settings(&mut self, ui: &mut egui::Ui, p: &Palette) {
        group(ui, p, "Builds", |ui| {
            let help = "Makes the avatar you build faster to draw without a visible change. \
                Your project stays as it is. Rendering: the fastest, but the file can get bigger. \
                Size: a smaller file.";
            let mut goal = self.settings.optimize;
            row(ui, p, "Optimize", help, |ui| {
                let label = |goal: Option<OptimizeFor>| goal.map_or("Off", OptimizeFor::label);
                egui::ComboBox::from_id_salt("settings-optimize")
                    .selected_text(label(goal))
                    .show_ui(ui, |ui| {
                        let goals = OptimizeFor::ALL.map(Some);
                        for choice in [None].into_iter().chain(goals) {
                            ui.selectable_value(&mut goal, choice, label(choice));
                        }
                    });
            });
            if goal != self.settings.optimize {
                self.settings.optimize = goal;
                self.settings.save();
            }
            let help = "Folders of tools to run on builds, such as Poiyomi's or lilToon's \
                lock-in. They run as code on this PC, so add only what you trust.";
            row(ui, p, "Unity tools", help, |ui| {
                if button(ui, p, "Add folder…").clicked() {
                    self.cmds.push(WindowCmd::PickFolder(Folder::Tools));
                }
            });
            let mut removed = None;
            for (i, folder) in self.settings.tool_folders.iter().enumerate() {
                path_row(ui, p, None, Some(folder), |ui| {
                    if button(ui, p, "Remove").clicked() {
                        removed = Some(i);
                    }
                });
            }
            if let Some(i) = removed {
                self.settings.tool_folders.remove(i);
                self.settings.save();
            }
            let help = "Runs them two seconds after an edit. The first time can take minutes.";
            let in_preview = &mut self.settings.tools_in_preview;
            if switch_row(ui, p, "Unity tools in the preview", help, in_preview) {
                self.settings.save();
            }
        });
    }

    fn preview_settings(&mut self, ui: &mut egui::Ui, p: &Palette) {
        group(ui, p, "3D preview", |ui| {
            let active = (self.device.as_ref()).map(|(_, d)| format!(" Now: {}.", d.adapter()));
            let help = format!(
                "VRChat uses Direct3D 11. Applies to the next avatar opened.{}",
                active.unwrap_or_default()
            );
            let mut backend = self.settings.backend;
            row(ui, p, "Renderer", &help, |ui| {
                egui::ComboBox::from_id_salt("settings-backend")
                    .selected_text(backend.label())
                    .show_ui(ui, |ui| {
                        for kind in BackendKind::ALL {
                            ui.selectable_value(&mut backend, kind, kind.label());
                        }
                    });
            });
            if backend != self.settings.backend {
                self.settings.backend = backend;
                self.settings.save();
            }
            let help = "Leaves out shaders and shadows while the camera moves. Smoother on slow \
                graphics cards.";
            let simplify = &mut self.settings.simplify_moving;
            if switch_row(ui, p, "Simplify while moving", help, simplify) {
                self.settings.save();
            }
        });
    }

    fn folder_settings(&mut self, ui: &mut egui::Ui, p: &Palette) {
        group(ui, p, "Folders", |ui| {
            let shaders = self.settings.builtin_shaders();
            let title = "Unity's built-in shaders, 2022.3.22f1";
            path_row(ui, p, Some(title), shaders.as_deref(), |ui| {
                if button(ui, p, "Choose…").clicked() {
                    self.cmds
                        .push(WindowCmd::PickFolder(Folder::BuiltinShaders));
                }
                if shaders.is_none() {
                    self.download_shaders_button(ui);
                }
            });
            if let Some(problem) = &self.unity_shaders.problem {
                let text = |ui: &mut egui::Ui| {
                    ui.add(Label::new(RichText::new(problem).size(12.0).color(p.bad)).wrap());
                };
                split_row(ui, p, text, |_| {});
            }
            let cache = self.settings.cache_dir();
            path_row(ui, p, Some("Shader cache"), Some(&cache), |ui| {
                if button(ui, p, "Choose…").clicked() {
                    self.cmds.push(WindowCmd::PickFolder(Folder::Cache));
                }
            });
        });
    }

    fn update_settings(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let status = match (&self.updater.state, &self.updater.problem) {
            (State::Checking(_), _) => "Looking for a newer version…".to_string(),
            (State::Latest, _) => "This is the newest version.".to_string(),
            (State::Unknown, Some(problem)) => format!("Couldn't look for updates: {problem}"),
            (State::Unknown, None) => String::new(),
            _ => "There is a newer version.".to_string(),
        };
        group(ui, p, "Updates", |ui| {
            let title = format!("Unbound {}", Version::current());
            row(ui, p, &title, &status, |ui| {
                if self.updater.release().is_some() {
                    self.update_button(ui);
                } else if button(ui, p, "Check now").clicked() {
                    self.updater.check(ui.ctx());
                }
            });
            let help = "Asks GitHub for the newest release. Nothing installs until you say so.";
            let mut looks = !self.settings.no_update_check;
            if switch_row(ui, p, "Check at start", help, &mut looks) {
                self.settings.no_update_check = !looks;
                self.settings.save();
            }
        });
    }
}

fn group(ui: &mut egui::Ui, p: &Palette, title: &str, rows: impl FnOnce(&mut egui::Ui)) {
    ui.label(
        RichText::new(title)
            .family(semibold())
            .size(13.0)
            .color(p.fg),
    );
    ui.add_space(6.0);
    Frame::new()
        .fill(p.bg2)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(CornerRadius::same(size::ROUNDING + 2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            rows(ui);
        });
    ui.add_space(20.0);
}

fn switch_row(ui: &mut egui::Ui, p: &Palette, title: &str, help: &str, on: &mut bool) -> bool {
    let before = *on;
    row(ui, p, title, help, |ui| {
        switch(ui, p, on);
    });
    *on != before
}

fn row(
    ui: &mut egui::Ui,
    p: &Palette,
    title: &str,
    help: &str,
    control: impl FnOnce(&mut egui::Ui),
) {
    let texts = |ui: &mut egui::Ui| {
        ui.label(RichText::new(title).color(p.fg));
        if !help.is_empty() {
            ui.add(Label::new(RichText::new(help).size(12.0).color(p.mute)).wrap());
        }
    };
    split_row(ui, p, texts, control);
}

/// `title` is missing for the paths of a list.
fn path_row(
    ui: &mut egui::Ui,
    p: &Palette,
    title: Option<&str>,
    path: Option<&Path>,
    control: impl FnOnce(&mut egui::Ui),
) {
    let texts = |ui: &mut egui::Ui| {
        if let Some(title) = title {
            ui.label(RichText::new(title).color(p.fg));
        }
        let Some(path) = path else {
            ui.label(RichText::new("Missing").size(12.0).color(p.warn));
            return;
        };
        let short = RichText::new(shortened(path, PATH_LENGTH)).size(12.0);
        ui.label(short.color(p.mute))
            .on_hover_text(path.display().to_string());
    };
    split_row(ui, p, texts, control);
}

/// Texts on the left and a control on the right, with a line above all rows but the first.
fn split_row(
    ui: &mut egui::Ui,
    p: &Palette,
    texts: impl FnOnce(&mut egui::Ui),
    control: impl FnOnce(&mut egui::Ui),
) {
    let area = ui.available_rect_before_wrap();
    if ui.min_rect().height() > 0.0 {
        ui.painter()
            .hline(area.x_range(), area.top(), Stroke::new(1.0, p.line));
    }
    let mut inside = area.shrink2(ROW_PADDING);
    let mut left = inside;
    left.set_right(inside.right() - CONTROLS);
    let builder = UiBuilder::new().max_rect(left);
    let used = ui.scope_builder(builder, |ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.set_min_height(size::CONTROL);
        ui.with_layout(Layout::top_down(Align::Min), texts);
    });
    inside.set_bottom(used.response.rect.bottom());
    let builder = UiBuilder::new()
        .max_rect(inside)
        .layout(Layout::right_to_left(Align::Center));
    let right = ui.scope_builder(builder, control).response.rect;
    // Without a control the right side ends in the middle of the texts.
    ui.advance_cursor_after_rect(inside.union(right));
    ui.add_space(ROW_PADDING.y);
}

/// The path with folders in its middle left out until it has at most `length` characters, as far
/// as its ends allow.
fn shortened(path: &Path, length: usize) -> String {
    let full = path.display().to_string();
    let parts: Vec<&str> = full.split('\\').collect();
    let [drive, first, rest @ ..] = &parts[..] else {
        return full;
    };
    if full.chars().count() <= length {
        return full;
    }
    let shorter = (1..rest.len()).map(|skipped| {
        let end = rest[skipped..].join("\\");
        format!("{drive}\\{first}\\…\\{end}")
    });
    let mut last = full.clone();
    for path in shorter {
        last = path;
        if last.chars().count() <= length {
            break;
        }
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_without_a_control_is_as_tall_as_its_texts() {
        let height = |control: fn(&mut egui::Ui)| {
            let ctx = egui::Context::default();
            crate::theme::install_fonts(&ctx);
            let mut height = 0.0;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let top = ui.cursor().top();
                let texts = |ui: &mut egui::Ui| {
                    ui.label("one\ntwo\nthree");
                };
                split_row(ui, &crate::theme::DARK, texts, control);
                height = ui.cursor().top() - top;
            });
            output.textures_delta.clear();
            height
        };
        let with_button = height(|ui| {
            let _ = ui.button("Choose…");
        });
        assert_eq!(height(|_| {}), with_button);
    }

    #[test]
    fn long_paths_keep_their_ends() {
        let short = |path: &str| shortened(Path::new(path), 24);
        assert_eq!(short(r"C:\Users\me\cache"), r"C:\Users\me\cache");
        assert_eq!(
            short(r"C:\Users\me\one\two\three\shaders"),
            r"C:\Users\…\three\shaders"
        );
        let name = "a-name-that-is-longer-than-that";
        assert_eq!(
            short(&format!(r"C:\Users\me\{name}")),
            format!(r"C:\Users\…\{name}")
        );
    }
}
