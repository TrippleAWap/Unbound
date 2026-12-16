//! Home, Toggles, PhysBones, Animator, Build and Settings pages (mockups F7–F9).

use egui::{
    Align, Align2, CornerRadius, FontId, Frame, Layout, Margin, RichText, Sense, Stroke, vec2,
};

use super::menu::{self, Params};
use super::widgets::{button, panel_header, primary, switch, switch_at, thousands};
use super::{Editor, Folder, LogLevel, Page, WindowCmd, param_bits};
use crate::icons;
use crate::perf;
use crate::project::Loaded;
use crate::theme::{Palette, semibold};

impl Editor {
    pub(super) fn home(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        egui::Panel::right("start")
            .exact_size(300.0)
            .resizable(false)
            .frame(Frame::new().fill(p.bg2).inner_margin(Margin::same(16)))
            .show_separator_line(false)
            .show(ui, |ui| {
                let full = ui.max_rect().expand(16.0);
                ui.painter()
                    .vline(full.left() + 0.5, full.y_range(), Stroke::new(1.0, p.line));
                ui.label(RichText::new("Start from").family(semibold()).color(p.fg));
                ui.add_space(4.0);
                if card(
                    ui,
                    &p,
                    "A .unitypackage",
                    "Exported from Unity, or from Booth",
                    true,
                )
                .clicked()
                {
                    self.cmds.push(WindowCmd::OpenDialog);
                }
                card(ui, &p, "VRM, FBX, glTF or PMX", "Not supported yet", false);
                card(ui, &p, "A Unity project folder", "Not supported yet", false);
            });
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(p.bg1)
                    .inner_margin(Margin::symmetric(24, 20)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Avatars")
                            .family(semibold())
                            .size(20.0)
                            .color(p.fg),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if primary(ui, &p, "Open package…", self.loading.is_none()).clicked() {
                            self.cmds.push(WindowCmd::OpenDialog);
                        }
                    });
                });
                ui.add_space(16.0);
                // Drop zone.
                let (rect, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::click());
                let hovered_file = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
                let fill = if hovered_file {
                    p.sel
                } else if resp.hovered() {
                    p.bg3
                } else {
                    p.bg2
                };
                ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
                dashed_rect(ui, rect, if hovered_file { p.accent } else { p.line2 });
                icons::BUILD.paint(
                    ui.painter(),
                    egui::Rect::from_center_size(
                        rect.left_center() + vec2(32.0, 0.0),
                        egui::Vec2::splat(22.0),
                    ),
                    p.fg2,
                );
                ui.painter().text(
                    rect.left_center() + vec2(60.0, -9.0),
                    Align2::LEFT_CENTER,
                    "Drop an avatar package to open it",
                    FontId::new(13.0, semibold()),
                    p.fg,
                );
                ui.painter().text(
                    rect.left_center() + vec2(60.0, 10.0),
                    Align2::LEFT_CENTER,
                    ".unitypackage · shaders and materials are used as they are",
                    FontId::proportional(12.0),
                    p.mute,
                );
                ui.painter().text(
                    rect.right_center() - vec2(16.0, 0.0),
                    Align2::RIGHT_CENTER,
                    "Ctrl+O",
                    FontId::proportional(12.0),
                    p.mute,
                );
                if resp.clicked() {
                    self.cmds.push(WindowCmd::OpenDialog);
                }
                ui.add_space(20.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Recent").family(semibold()).color(p.fg));
                    ui.label(
                        RichText::new(format!("· {}", self.settings.recent.len())).color(p.mute),
                    );
                });
                ui.add_space(8.0);
                if self.settings.recent.is_empty() {
                    ui.label(RichText::new("Avatars you open show up here.").color(p.mute));
                }
                let mut open = None;
                let mut forget = None;
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        for (i, path) in self.settings.recent.iter().enumerate() {
                            let exists = path.exists();
                            let (rect, resp) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 52.0),
                                Sense::click(),
                            );
                            let fill = if resp.hovered() && exists {
                                p.bg3
                            } else {
                                p.bg2
                            };
                            ui.painter().rect(
                                rect,
                                CornerRadius::same(8),
                                fill,
                                Stroke::new(1.0, p.line),
                                egui::StrokeKind::Inside,
                            );
                            let name = path
                                .file_stem()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            let dir = path
                                .parent()
                                .map(|d| d.display().to_string())
                                .unwrap_or_default();
                            ui.painter().text(
                                rect.left_center() + vec2(14.0, -9.0),
                                Align2::LEFT_CENTER,
                                name,
                                FontId::new(13.0, semibold()),
                                p.fg,
                            );
                            ui.painter().text(
                                rect.left_center() + vec2(14.0, 10.0),
                                Align2::LEFT_CENTER,
                                dir,
                                FontId::proportional(12.0),
                                p.mute,
                            );
                            let right = if exists { "Open" } else { "Missing · remove" };
                            ui.painter().text(
                                rect.right_center() - vec2(14.0, 0.0),
                                Align2::RIGHT_CENTER,
                                right,
                                FontId::proportional(12.0),
                                if exists { p.fg2 } else { p.warn },
                            );
                            if resp.clicked() {
                                if exists {
                                    open = Some(path.clone());
                                } else {
                                    forget = Some(i);
                                }
                            }
                            ui.add_space(6.0);
                        }
                    });
                if let Some(i) = forget {
                    self.settings.recent.remove(i);
                    self.settings.save();
                }
                if let Some(path) = open {
                    self.open(path);
                }
            });
    }

    pub(super) fn toggles_page(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let Editor {
            project,
            toggles,
            menu: st,
            ..
        } = self;
        let Some(pr) = project.as_deref_mut() else {
            return;
        };
        let bits: u32 = pr.parameters.iter().map(param_bits).sum();
        egui::Panel::left("parameters")
            .exact_size(440.0)
            .resizable(false)
            .frame(Frame::new().fill(p.bg1))
            .show_separator_line(false)
            .show(ui, |ui| {
                let full = ui.max_rect();
                ui.painter()
                    .vline(full.right() - 0.5, full.y_range(), Stroke::new(1.0, p.line));
                ui.spacing_mut().item_spacing.y = 0.0;
                panel_header(ui, &p, "Expression parameters", &format!("{} parameters", pr.parameters.len()));
                Frame::new().inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
                    ui.label(RichText::new("These drive the avatar's toggles and menu. Values set here are the defaults the avatar starts with.").size(12.0).color(p.mute));
                });
                let w = ui.available_width();
                let cols = [w * 0.40, w * 0.13, w * 0.17, w * 0.13, w * 0.17];
                table_row(ui, &p, &cols, &["Name", "Type", "Value", "Saved", "Cost"], true);
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    for (i, x) in pr.parameters.iter().enumerate() {
                        let (rect, _) = ui.allocate_exact_size(vec2(w, 34.0), Sense::hover());
                        ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, p.line));
                        let y = rect.center().y;
                        let mut x0 = rect.left() + 12.0;
                        let name = egui::Rect::from_min_max(egui::pos2(x0, rect.top()), egui::pos2(x0 + cols[0] - 16.0, rect.bottom()));
                        ui.painter().with_clip_rect(name).text(egui::pos2(x0, y), Align2::LEFT_CENTER, &x.name, FontId::new(12.0, semibold()), p.fg);
                        x0 += cols[0];
                        let ty = match x.value_type { 0 => "Int", 1 => "Float", _ => "Bool" };
                        ui.painter().text(egui::pos2(x0, y), Align2::LEFT_CENTER, ty, FontId::proportional(12.0), p.fg2);
                        x0 += cols[1];
                        let v = toggles.get(i).copied().unwrap_or(x.default);
                        if x.value_type == 2 {
                            let r = egui::Rect::from_min_size(egui::pos2(x0, y - 10.0), vec2(34.0, 20.0));
                            let mut on = v != 0.0;
                            let resp = switch_at(ui, &p, r, egui::Id::unique(("param switch", i)), &mut on);
                            if resp.changed()
                                && let Some(t) = toggles.get_mut(i)
                            {
                                *t = if on { 1.0 } else { 0.0 };
                            }
                        } else {
                            let v = if x.value_type == 0 { format!("{}", v as i64) } else { format!("{v:.2}") };
                            ui.painter().text(egui::pos2(x0, y), Align2::LEFT_CENTER, v, FontId::monospace(11.0), p.fg2);
                        }
                        x0 += cols[2];
                        let saved = if x.saved { "Yes" } else { "No" };
                        ui.painter().text(egui::pos2(x0, y), Align2::LEFT_CENTER, saved, FontId::proportional(12.0), p.fg2);
                        x0 += cols[3];
                        let cost = match param_bits(x) {
                            0 => "local".to_string(),
                            1 => "1 bit".to_string(),
                            b => format!("{b} bits"),
                        };
                        ui.painter().text(egui::pos2(x0, y), Align2::LEFT_CENTER, cost, FontId::monospace(11.0), p.fg2);
                    }
                    if pr.parameters.is_empty() {
                        Frame::new().inner_margin(Margin::same(12)).show(ui, |ui| {
                            ui.label(RichText::new("This avatar has no expression parameters.").color(p.mute));
                        });
                    }
                });
            });
        let Loaded {
            project: assets,
            menu: tree,
            parameters,
            ..
        } = pr;
        let mut params = Params {
            defs: parameters,
            values: toggles,
        };
        egui::Panel::right("menu-inspector")
            .exact_size(300.0)
            .resizable(false)
            .frame(Frame::new().fill(p.bg2))
            .show_separator_line(false)
            .show(ui, |ui| {
                let full = ui.max_rect();
                ui.painter()
                    .vline(full.left() + 0.5, full.y_range(), Stroke::new(1.0, p.line));
                ui.spacing_mut().item_spacing.y = 0.0;
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    menu::inspector(ui, &p, assets, tree, st, &mut params);
                    Frame::new().inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        ui.label(RichText::new("PARAMETER MEMORY").size(11.0).family(semibold()).color(p.mute));
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Synced").color(p.fg2));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(format!("{bits} / 256 bits"))
                                        .family(egui::FontFamily::Monospace)
                                        .color(if bits > 256 { p.bad } else { p.fg }),
                                );
                            });
                        });
                        let (bar, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
                        ui.painter().rect_filled(bar, CornerRadius::same(2), p.line);
                        let frac = (bits as f32 / 256.0).min(1.0);
                        ui.painter().rect_filled(
                            egui::Rect::from_min_size(bar.min, vec2(bar.width() * frac, 4.0)),
                            CornerRadius::same(2),
                            if bits > 256 { p.bad } else { p.accent },
                        );
                        ui.label(
                            RichText::new(
                                "Synced bools cost 1 bit, ints and floats 8; local parameters are free.",
                            )
                            .size(12.0)
                            .color(p.mute),
                        );
                    });
                });
            });
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.viewport))
            .show(ui, |ui| {
                menu::preview(ui, &p, assets, tree, st, &mut params);
            });
    }

    pub(super) fn physbones_page(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        egui::CentralPanel::default().frame(Frame::new().fill(p.bg1).inner_margin(Margin::same(24))).show(ui, |ui| {
            ui.label(RichText::new("PhysBones").family(semibold()).size(20.0).color(p.fg));
            ui.add_space(8.0);
            ui.label(RichText::new("PhysBone components are not imported yet, so there is nothing to edit here. They arrive with the VRChat components work (PLAN Phase 5).").color(p.mute));
        });
    }

    pub(super) fn animator_page(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let Some(pr) = &self.project else { return };
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.bg1))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                panel_header(
                    ui,
                    &p,
                    "Playable layers",
                    &format!("{} layers", pr.layers.len()),
                );
                let w = ui.available_width();
                let cols = [w * 0.2, w * 0.5, w * 0.15, w * 0.15];
                table_row(
                    ui,
                    &p,
                    &cols,
                    &["Layer", "Controller", "Layers", "States"],
                    true,
                );
                for l in &pr.layers {
                    let cells = match &l.controller {
                        Some((name, layers, states)) => [
                            l.kind.to_string(),
                            name.clone(),
                            layers.to_string(),
                            states.to_string(),
                        ],
                        None => [
                            l.kind.to_string(),
                            "VRChat default".into(),
                            "".into(),
                            "".into(),
                        ],
                    };
                    let refs: Vec<&str> = cells.iter().map(String::as_str).collect();
                    table_row(ui, &p, &cols, &refs, false);
                }
                if pr.layers.is_empty() {
                    Frame::new().inner_margin(Margin::same(12)).show(ui, |ui| {
                        ui.label(
                            RichText::new("This avatar has no VRC Avatar Descriptor layers.")
                                .color(p.mute),
                        );
                    });
                }
            });
    }

    pub(super) fn build_page(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let Some(pr) = &self.project else { return };
        let stats = perf::stats(&pr.stats);
        let rank = perf::overall(&stats);
        // Checks: problems from the log on top, then what passed.
        egui::Panel::left("checks")
            .exact_size(340.0)
            .resizable(false)
            .frame(Frame::new().fill(p.bg2))
            .show_separator_line(false)
            .show(ui, |ui| {
                let full = ui.max_rect();
                ui.painter()
                    .vline(full.right() - 0.5, full.y_range(), Stroke::new(1.0, p.line));
                ui.spacing_mut().item_spacing.y = 0.0;
                let issues: Vec<&(LogLevel, String)> = self
                    .log
                    .iter()
                    .filter(|(l, _)| *l != LogLevel::Info)
                    .collect();
                let materials = pr.scene.material_summary();
                let passed = [
                    (
                        "Avatar descriptor",
                        if pr.descriptor.is_some() {
                            "found".to_string()
                        } else {
                            "missing".into()
                        },
                    ),
                    (
                        "Shaders compile for PC",
                        format!("{} materials", materials.len()),
                    ),
                    (
                        "Expression parameters",
                        format!("{} parameters", pr.parameters.len()),
                    ),
                ];
                panel_header(ui, &p, "Checks", &format!("{} issues", issues.len()));
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        Frame::new().inner_margin(Margin::same(12)).show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 8.0;
                            ui.label(
                                RichText::new(format!("ISSUES · {}", issues.len()))
                                    .size(11.0)
                                    .family(semibold())
                                    .color(p.mute),
                            );
                            for (level, msg) in &issues {
                                ui.horizontal_top(|ui| {
                                    let (r, _) = ui.allocate_exact_size(
                                        egui::Vec2::splat(14.0),
                                        Sense::hover(),
                                    );
                                    if *level == LogLevel::Error {
                                        icons::ERROR.paint(ui.painter(), r, p.bad);
                                    } else {
                                        icons::WARN.paint(ui.painter(), r, p.warn);
                                    }
                                    ui.add(
                                        egui::Label::new(RichText::new(msg).size(12.0).color(p.fg))
                                            .wrap(),
                                    );
                                });
                            }
                            if issues.is_empty() {
                                ui.label(RichText::new("None").size(12.0).color(p.mute));
                            }
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new("PASSED")
                                    .size(11.0)
                                    .family(semibold())
                                    .color(p.mute),
                            );
                            for (name, fact) in passed {
                                ui.horizontal(|ui| {
                                    let (r, _) = ui.allocate_exact_size(
                                        egui::Vec2::splat(14.0),
                                        Sense::hover(),
                                    );
                                    icons::CHECK.paint(ui.painter(), r, p.mute);
                                    ui.label(RichText::new(name).size(12.0).color(p.fg2));
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(RichText::new(fact).size(12.0).color(p.mute));
                                    });
                                });
                            }
                        });
                    });
            });
        egui::Panel::right("upload")
            .exact_size(300.0)
            .resizable(false)
            .frame(Frame::new().fill(p.bg2).inner_margin(Margin::same(16)))
            .show_separator_line(false)
            .show(ui, |ui| {
                let full = ui.max_rect().expand(16.0);
                ui.painter().vline(full.left() + 0.5, full.y_range(), Stroke::new(1.0, p.line));
                ui.label(RichText::new("Upload to VRChat").family(semibold()).size(14.0).color(p.fg));
                ui.add_space(8.0);
                ui.label(RichText::new("Uploading comes with PLAN Phase 7. You can save the avatar bundle (.vrca) now; its animator controllers are not in it yet, so the avatar's toggles and gestures won't work in VRChat.").size(12.0).color(p.mute));
                ui.add_space(12.0);
                if let Some(b) = &self.bundle {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(12.0).color(p.mute));
                        ui.label(
                            RichText::new(format!("{} · {:.0} s", b.status, b.started.elapsed().as_secs_f32()))
                                .size(12.0)
                                .color(p.fg2),
                        );
                    });
                } else if let Some((path, summary)) = &self.last_bundle {
                    let file = path.file_name().map_or_else(String::new, |f| f.to_string_lossy().into_owned());
                    ui.label(RichText::new(format!("Saved {file}")).size(12.0).color(p.fg2))
                        .on_hover_text(path.display().to_string());
                    ui.label(RichText::new(summary).size(12.0).color(p.mute));
                }
                let building = self.bundle.is_some();
                ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
                    ui.set_width(ui.available_width());
                    ui.add_enabled_ui(false, |ui| {
                        ui.set_width(ui.available_width());
                        primary(ui, &p, "Upload", false);
                    });
                    ui.add_space(6.0);
                    ui.add_enabled_ui(!building, |ui| {
                        ui.set_width(ui.available_width());
                        if button(ui, &p, "Save .vrca only").clicked() {
                            self.cmds.push(WindowCmd::SaveBundle);
                        }
                    });
                });
            });
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.bg1).inner_margin(Margin::symmetric(20, 16)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Performance").family(semibold()).size(14.0).color(p.fg));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(rank.name()).color(if rank >= perf::Rank::Poor { p.warn } else { p.fg }));
                        ui.label(RichText::new("PC rank").color(p.mute));
                    });
                });
                ui.add_space(10.0);
                Frame::new()
                    .fill(p.bg3)
                    .stroke(Stroke::new(1.0, p.line))
                    .corner_radius(CornerRadius::same(8))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let w = ui.available_width();
                        let cols = [w * 0.4, w * 0.2, w * 0.2, w * 0.2];
                        table_row(ui, &p, &cols, &["Stat", "Value", "Good limit", "Rank"], true);
                        for s in &stats {
                            let r = s.rank();
                            let cells = [s.name.to_string(), thousands(s.value), thousands(s.limits[1]), r.name().to_string()];
                            let refs: Vec<&str> = cells.iter().map(String::as_str).collect();
                            table_row(ui, &p, &cols, &refs, false);
                        }
                    });
                ui.add_space(8.0);
                ui.label(RichText::new("Overall rank is the worst row. Not counted yet: texture memory, bounds, PhysBones, contacts, constraints, particles, lights and audio.").size(12.0).color(p.mute));
            });
    }

    pub(super) fn settings_page(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let builtin = self.settings.builtin_shaders();
        let cache = self.settings.cache_dir();
        let mut light = self.settings.light;
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.bg1).inner_margin(Margin::symmetric(24, 20)))
            .show(ui, |ui| {
                ui.set_max_width(720.0);
                ui.spacing_mut().item_spacing.y = 10.0;
                ui.label(RichText::new("Settings").family(semibold()).size(20.0).color(p.fg));
                ui.add_space(6.0);
                {
                    use crate::account::Account;
                    let status = match &self.account {
                        Account::SignedOut => {
                            "Sign in with the session from the VRChat desktop app.".to_string()
                        }
                        Account::Working(_) => "Signing in…".to_string(),
                        Account::SignedIn(who) => format!(
                            "Signed in as {} · {} avatar{}",
                            who.name,
                            who.avatars,
                            if who.avatars == 1 { "" } else { "s" }
                        ),
                        Account::Failed(e) => e.clone(),
                    };
                    let signed_in = matches!(self.account, Account::SignedIn(_));
                    let working = matches!(self.account, Account::Working(_));
                    setting(ui, &p, "VRChat account", &status, |ui| {
                        if working {
                            ui.label(RichText::new("Signing in…").color(p.fg2));
                        } else if signed_in {
                            if button(ui, &p, "Sign out").clicked() {
                                self.account = Account::SignedOut;
                            }
                        } else if button(ui, &p, "Log in with VRChat").clicked() {
                            self.account.start(ui.ctx());
                        }
                    });
                }
                setting(ui, &p, "Unity built-in shaders", "Unity's \"Built-in shaders\" download for 2022.3.22f1 (its CGIncludes folder). Every material shader includes it; Unbound does not ship Unity files.", |ui| {
                    path_text(ui, &p, builtin.as_deref());
                    if button(ui, &p, "Choose…").clicked() {
                        self.cmds.push(WindowCmd::PickFolder(Folder::BuiltinShaders));
                    }
                });
                setting(ui, &p, "Shader cache", "Compiled shaders, so an avatar opens quickly the second time.", |ui| {
                    path_text(ui, &p, Some(&cache));
                    if button(ui, &p, "Choose…").clicked() {
                        self.cmds.push(WindowCmd::PickFolder(Folder::Cache));
                    }
                });
                setting(ui, &p, "Light theme", "", |ui| {
                    switch(ui, &p, &mut light);
                });
                let active = self
                    .device
                    .as_ref()
                    .map(|(_, d)| format!("{} on {}", d.kind().label(), d.adapter()));
                let mut backend = self.settings.backend;
                setting(ui, &p, "3D preview renderer", "Runs each material's real shader. Direct3D 11 is what VRChat uses, and copes far better when video memory runs short. Applies to the next avatar opened.", |ui| {
                    egui::ComboBox::from_id_salt("settings-backend")
                        .selected_text(backend.label())
                        .show_ui(ui, |ui| {
                            for k in renderer::backend::BackendKind::ALL {
                                ui.selectable_value(&mut backend, k, k.label());
                            }
                        });
                    if let Some(a) = &active {
                        ui.label(RichText::new(a).color(p.fg2));
                    }
                });
                if backend != self.settings.backend {
                    self.settings.backend = backend;
                    self.settings.save();
                }
                let mut simplify = self.settings.simplify_moving;
                setting(ui, &p, "Simplify while moving", "Draws textures only, without the avatar's shaders and shadows, while you orbit, pan or zoom. Smoother on slow GPUs; the full render returns when the camera stops.", |ui| {
                    switch(ui, &p, &mut simplify);
                });
                if simplify != self.settings.simplify_moving {
                    self.settings.simplify_moving = simplify;
                    self.settings.save();
                }
            });
        if light != self.settings.light {
            let ctx = ui.ctx().clone();
            self.set_light(&ctx, light);
            self.settings.save();
        }
        if builtin.is_none() && self.page == Page::Settings {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(1));
        }
    }
}

fn card(ui: &mut egui::Ui, p: &Palette, title: &str, sub: &str, enabled: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        vec2(ui.available_width(), 52.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let fill = if enabled && resp.hovered() {
        p.bg4
    } else {
        p.bg3
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(8),
        fill,
        Stroke::new(1.0, p.line),
        egui::StrokeKind::Inside,
    );
    let fg = if enabled { p.fg } else { p.mute };
    ui.painter().text(
        rect.left_center() + vec2(12.0, -9.0),
        Align2::LEFT_CENTER,
        title,
        FontId::new(13.0, semibold()),
        fg,
    );
    ui.painter().text(
        rect.left_center() + vec2(12.0, 10.0),
        Align2::LEFT_CENTER,
        sub,
        FontId::proportional(12.0),
        p.mute,
    );
    ui.add_space(4.0);
    resp
}

fn table_row(ui: &mut egui::Ui, p: &Palette, cols: &[f32], cells: &[&str], header: bool) {
    let w: f32 = cols.iter().sum();
    let (rect, _) =
        ui.allocate_exact_size(vec2(w, if header { 32.0 } else { 34.0 }), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, p.line),
    );
    let mut x = rect.left() + 12.0;
    for (i, (c, cw)) in cells.iter().zip(cols).enumerate() {
        let (font, color) = if header {
            (FontId::new(12.0, semibold()), p.mute)
        } else if i == 0 {
            (FontId::proportional(12.0), p.fg)
        } else {
            (FontId::proportional(12.0), p.fg2)
        };
        ui.painter().text(
            egui::pos2(x, rect.center().y),
            Align2::LEFT_CENTER,
            *c,
            font,
            color,
        );
        x += cw;
    }
}

fn setting(
    ui: &mut egui::Ui,
    p: &Palette,
    title: &str,
    help: &str,
    add: impl FnOnce(&mut egui::Ui),
) {
    Frame::new()
        .fill(p.bg2)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.label(RichText::new(title).family(semibold()).color(p.fg));
            if !help.is_empty() {
                ui.label(RichText::new(help).size(12.0).color(p.mute));
            }
            ui.horizontal(add);
        });
}

fn path_text(ui: &mut egui::Ui, p: &Palette, path: Option<&std::path::Path>) {
    match path {
        Some(path) => ui.label(
            RichText::new(path.display().to_string())
                .family(egui::FontFamily::Monospace)
                .color(p.fg2),
        ),
        None => ui.label(RichText::new("Not set").color(p.warn)),
    };
}

/// A dashed outline (the drop zone).
fn dashed_rect(ui: &egui::Ui, r: egui::Rect, color: egui::Color32) {
    let r = r.shrink(0.5);
    let pts = [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
        r.left_top(),
    ];
    ui.painter().extend(egui::Shape::dashed_line(
        &pts,
        Stroke::new(1.0, color),
        5.0,
        4.0,
    ));
}
