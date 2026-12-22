//! The editor's state and its chrome: title bar, page rail and status bar
//! (`docs/design/editor-mockups/A-final`, panels F1 and F7–F9).

mod edits;
mod inspector;
mod menu;
mod pages;
mod physics;
mod scene;
mod toggles;
mod view;
pub mod widgets;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Instant;

use avatar::{MAX_PARAMETER_BITS, param_bits, perf};
use egui::{Align, CornerRadius, Frame, Layout, Margin, Rect, RichText, Sense, Stroke, Vec2, vec2};
use import::menu::MenuTree;
use renderer::gpu::Gpu;
use renderer::preview::Folders;

use crate::gizmo::Gizmo;
use crate::icons::{self, Icon};
use crate::painter::Painter;
use crate::project::{self, Loaded, Msg};
use crate::settings::Settings;
use crate::theme::{self, Palette, semibold};
use crate::viewport::Viewport;
use edits::{Edits, Leave};
use widgets::status_segment;

/// Requests the window carries out after a frame.
pub enum WindowCmd {
    Drag,
    Minimize,
    ToggleMaximize,
    Close,
    OpenDialog,
    PickFolder(Folder),
    /// Ask where to save the opened avatar's bundle, then build it.
    SaveBundle,
    /// Ask where to export the package with its edits, then write it.
    ExportPackage,
}

/// Folders chosen in Settings.
#[derive(Clone, Copy)]
pub enum Folder {
    BuiltinShaders,
    Cache,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    Scene,
    Toggles,
    PhysBones,
    Animator,
    Build,
    Settings,
}

impl Page {
    fn icon(self) -> &'static Icon {
        match self {
            Page::Home => &icons::HOME,
            Page::Scene => &icons::SCENE,
            Page::Toggles => &icons::TOGGLES,
            Page::PhysBones => &icons::PHYSBONES,
            Page::Animator => &icons::ANIMATOR,
            Page::Build => &icons::BUILD,
            Page::Settings => &icons::SETTINGS,
        }
    }
    /// A page from its command-line name (`scene`, `toggles`, `build`…).
    fn parse(s: &str) -> Option<Page> {
        Some(match s {
            "home" => Page::Home,
            "scene" => Page::Scene,
            "toggles" => Page::Toggles,
            "physbones" => Page::PhysBones,
            "animator" => Page::Animator,
            "build" => Page::Build,
            "settings" => Page::Settings,
            _ => return None,
        })
    }

    fn label(self) -> &'static str {
        match self {
            Page::Home => "Home",
            Page::Scene => "Scene",
            Page::Toggles => "Toggles and menu",
            Page::PhysBones => "PhysBones",
            Page::Animator => "Animator",
            Page::Build => "Build and upload",
            Page::Settings => "Settings",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warning,
    Error,
}

struct Loading {
    rx: Receiver<Msg>,
    status: String,
    path: PathBuf,
    started: Instant,
}

/// Scene page state.
#[derive(Default)]
struct SceneState {
    selected: Option<usize>,
    /// Scroll the hierarchy to the selection.
    reveal: bool,
    open: HashSet<usize>,
    filter: String,
    dock: Dock,
    /// Collapsed inspector components, by title.
    collapsed: HashSet<String>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Dock {
    #[default]
    Console,
    Materials,
}

pub struct Editor {
    /// For background threads' repaint requests.
    ctx: egui::Context,
    gpu: Arc<Gpu>,
    /// The 3D preview's device and the setting it was opened for (opened with the first
    /// avatar).
    device: Option<(renderer::backend::BackendKind, renderer::backend::Device)>,
    settings: Settings,
    pal: Palette,
    page: Page,
    project: Option<Box<Loaded>>,
    loading: Option<Loading>,
    /// The opened avatar's shaders building for upload in the background.
    prebuild: Option<crate::prebuild::Prebuild>,
    /// A `.vrca` build in progress.
    bundle: Option<crate::bundle::BundleBuild>,
    /// A package export in progress, and its file.
    export: Option<(Receiver<Result<(), String>>, PathBuf)>,
    /// The last bundle saved: path and summary, shown on the Build page.
    last_bundle: Option<(PathBuf, String)>,
    scene: SceneState,
    viewport: Viewport,
    log: Vec<(LogLevel, String)>,
    cmds: Vec<WindowCmd>,
    edits: Edits,
    /// Unsaved edits are in the way of this.
    leave: Option<Leave>,
    /// The Scene page runs the animators too.
    play: bool,
    gizmo: Gizmo,
    inspect: inspector::InspectorUi,
    /// Values tried on the avatar, one per expression parameter, and the names they are for.
    toggles: Vec<f32>,
    toggle_names: Vec<String>,
    /// The form of a toggle being made.
    toggle_form: Option<avatar::Toggle>,
    /// Action menu page state.
    menu: menu::MenuUi,
    /// The menu as being edited, from this session revision.
    draft: Option<(u64, MenuTree)>,
    physics_filter: String,
    /// From the command line: applied once the package has opened.
    start_page: Option<Page>,
    start_select: Option<String>,
    start_menu: Option<String>,
    start_save: Option<PathBuf>,
    /// VRChat sign-in state (Settings page).
    account: crate::account::Account,
}

impl Editor {
    pub fn new(ctx: &egui::Context, gpu: Arc<Gpu>) -> Self {
        theme::install_fonts(ctx);
        let settings = Settings::load();
        let pal = if settings.light {
            theme::LIGHT
        } else {
            theme::DARK
        };
        theme::apply(ctx, &pal, !settings.light);
        let mut e = Editor {
            ctx: ctx.clone(),
            gpu,
            device: None,
            settings,
            pal,
            page: Page::Home,
            project: None,
            loading: None,
            prebuild: None,
            bundle: None,
            export: None,
            last_bundle: None,
            scene: SceneState::default(),
            viewport: Viewport::default(),
            log: Vec::new(),
            cmds: Vec::new(),
            edits: Edits::default(),
            leave: None,
            play: false,
            gizmo: Gizmo::default(),
            inspect: inspector::InspectorUi::default(),
            toggles: Vec::new(),
            toggle_names: Vec::new(),
            toggle_form: None,
            menu: menu::MenuUi::default(),
            draft: None,
            physics_filter: String::new(),
            start_page: None,
            start_select: None,
            start_menu: None,
            start_save: None,
            account: crate::account::Account::default(),
        };
        e.info(format!("Interface: Direct3D 12 on {}", e.gpu.adapter));
        // `unbound [package] [--page <name>] [--select <object>] [--menu <a/b/c>]
        // [--save-vrca <file>]`: opens a package straight away; the flags pick the page, the
        // selected object and the action menu control (a path of control names) once it has
        // loaded, and build its bundle into a file.
        let mut args = std::env::args_os().skip(1);
        let mut package = None;
        while let Some(a) = args.next() {
            match a.to_str() {
                Some("--page") => {
                    e.start_page = args.next().and_then(|v| Page::parse(&v.to_string_lossy()));
                }
                Some("--select") => {
                    e.start_select = args.next().map(|v| v.to_string_lossy().into_owned());
                }
                Some("--menu") => {
                    e.start_menu = args.next().map(|v| v.to_string_lossy().into_owned());
                }
                Some("--save-vrca") => e.start_save = args.next().map(PathBuf::from),
                _ => package = Some(PathBuf::from(a)),
            }
        }
        if let Some(p) = package {
            e.open(p);
        } else if let Some(page) = e.start_page.take() {
            e.page = page;
        }
        e
    }

    pub fn palette(&self) -> &Palette {
        &self.pal
    }

    fn info(&mut self, s: String) {
        self.log.push((LogLevel::Info, s));
    }

    fn set_light(&mut self, ctx: &egui::Context, light: bool) {
        self.settings.light = light;
        self.pal = if light { theme::LIGHT } else { theme::DARK };
        theme::apply(ctx, &self.pal, !light);
        self.viewport.invalidate();
    }

    fn warn(&mut self, s: String) {
        self.log.push((LogLevel::Warning, s));
    }

    fn error(&mut self, s: String) {
        self.log.push((LogLevel::Error, s));
    }

    /// Starts opening an avatar package, once unsaved edits are dealt with.
    pub fn open(&mut self, path: PathBuf) {
        self.open_or_ask(path, None);
    }

    /// The file name suggested when saving the opened avatar's bundle.
    pub fn bundle_name(&self) -> Option<String> {
        self.project.as_ref().map(|p| p.name.clone())
    }

    /// Builds the opened avatar's bundle into `out`.
    pub fn save_bundle(&mut self, out: PathBuf) {
        let Some(pr) = &self.project else { return };
        if self.bundle.is_some() {
            return;
        }
        // The build compiles whatever the prebuild hasn't yet; both running would compile the
        // same shaders twice.
        self.prebuild = None;
        let job = crate::bundle::Job {
            project: pr.session.project().clone(),
            prefab: pr.session.prefab().to_string(),
            folders: pr.folders.clone(),
            out,
        };
        self.info(format!("Building {}", job.out.display()));
        self.bundle = Some(crate::bundle::spawn(job, self.ctx.clone()));
    }

    fn poll_bundle(&mut self) {
        let Some(b) = &mut self.bundle else { return };
        let Some(r) = b.poll() else { return };
        self.bundle = None;
        match r {
            Ok(built) => {
                for w in &built.warnings {
                    self.log
                        .push((LogLevel::Warning, format!("Bundle: left out {w}")));
                }
                let summary = format!(
                    "{:.1} MB, {} objects, {:.0} s",
                    built.bytes as f64 / 1e6,
                    built.objects,
                    built.time.as_secs_f32()
                );
                self.info(format!("Saved {} ({summary})", built.path.display()));
                self.last_bundle = Some((built.path, summary));
            }
            Err(e) => self
                .log
                .push((LogLevel::Error, format!("Bundle build failed: {e}"))),
        }
    }

    fn open_prefab(&mut self, path: PathBuf, prefab: Option<String>) {
        if self.loading.is_some() || self.bundle.is_some() {
            return;
        }
        let Some(builtin) = self.settings.builtin_shaders() else {
            self.log.push((
                LogLevel::Error,
                "Unity's built-in shaders folder is not set: choose it in Settings".into(),
            ));
            self.page = Page::Settings;
            return;
        };
        let device = match self.preview_device() {
            Ok(d) => d,
            Err(e) => {
                self.log.push((LogLevel::Error, format!("3D preview: {e}")));
                return;
            }
        };
        // The new avatar's preview compiles first; this one's prebuild stops after its current
        // shader.
        self.prebuild = None;
        let ctx = self.ctx.clone();
        let rx = project::spawn(
            path.clone(),
            prefab,
            device,
            Folders {
                builtin_shaders: builtin,
                cache: self.settings.cache_dir(),
            },
            ctx,
        );
        self.info(format!("Opening {}", path.display()));
        self.loading = Some(Loading {
            rx,
            status: "Starting".into(),
            path,
            started: Instant::now(),
        });
        self.page = Page::Scene;
    }

    /// The device the 3D preview draws with, opened for the backend setting on first use (and
    /// again after the setting changes).
    fn preview_device(&mut self) -> Result<renderer::backend::Device, String> {
        // `UNBOUND_BACKEND` overrides the setting (as for the renderer's examples).
        let want = match std::env::var_os("UNBOUND_BACKEND") {
            Some(_) => renderer::backend::BackendKind::from_env(),
            None => self.settings.backend,
        };
        if let Some((kind, d)) = &self.device
            && *kind == want
        {
            return Ok(d.clone());
        }
        let d = renderer::backend::Device::open(want, Some(&self.gpu))?;
        self.info(format!(
            "3D preview: {} on {}",
            d.kind().label(),
            d.adapter()
        ));
        self.device = Some((want, d.clone()));
        Ok(d)
    }

    pub fn set_folder(&mut self, target: Folder, p: PathBuf) {
        match target {
            Folder::BuiltinShaders => self.settings.builtin_shaders = Some(p),
            Folder::Cache => self.settings.cache_dir = Some(p),
        }
        self.settings.save();
    }

    /// Whether background work is still running (an avatar loading, a bundle build or a
    /// sign-in), for the `UNBOUND_SHOT` capture to wait on. The shader prebuild doesn't count.
    pub fn busy(&self) -> bool {
        let live = self.project.as_ref().and_then(|p| p.live.status());
        self.loading.is_some()
            || self.bundle.is_some()
            || self.export.is_some()
            || live.is_some()
            || matches!(self.account, crate::account::Account::Working(_))
    }

    pub fn take_window_cmds(&mut self) -> Vec<WindowCmd> {
        std::mem::take(&mut self.cmds)
    }

    pub fn on_exit(&mut self) {
        self.settings.save();
    }

    fn poll_loading(&mut self) {
        let Some(l) = &mut self.loading else { return };
        loop {
            match l.rx.try_recv() {
                Ok(Msg::Status(s)) => l.status = s,
                Ok(Msg::Done(r)) => {
                    let l = self.loading.take().expect("checked");
                    match r {
                        Ok(p) => {
                            self.settings.add_recent(p.session.package());
                            self.settings.save();
                            self.log.push((
                                LogLevel::Info,
                                format!(
                                    "Opened {} ({}) in {:.1} s",
                                    p.name,
                                    p.session.prefab(),
                                    p.load_time.as_secs_f32()
                                ),
                            ));
                            let edits = p.session.ops().len();
                            if edits > 0 {
                                self.info(format!("With {edits} saved edits"));
                            }
                            let (av, menu) = (p.session.avatar(), p.session.menu());
                            let warnings = av.warnings.iter().chain(&p.scene.warnings);
                            for w in warnings.chain(&menu.warnings) {
                                self.warn(w.clone());
                            }
                            for w in &p.problems {
                                self.warn(format!("A saved edit no longer fits: {w}"));
                            }
                            self.toggles.clear();
                            self.toggle_names.clear();
                            self.toggle_form = None;
                            self.edits = Edits::default();
                            self.draft = None;
                            self.inspect = inspector::InspectorUi::default();
                            self.gizmo = Gizmo::default();
                            self.play = false;
                            self.menu.reset(menu);
                            self.scene = SceneState::default();
                            self.scene.open.insert(0);
                            self.viewport = Viewport::default();
                            if let Some(name) = self.start_select.take() {
                                self.scene.selected = av.nodes.iter().position(|n| n.name == name);
                                self.scene.reveal = true;
                            }
                            if let Some(path) = self.start_menu.take() {
                                self.menu.open_path(menu, &path);
                            }
                            if let Some(page) = self.start_page.take() {
                                self.page = page;
                            }
                            if !p.shader_jobs.is_empty() || !p.texture_jobs.is_empty() {
                                self.prebuild = Some(crate::prebuild::spawn(
                                    crate::prebuild::Jobs {
                                        textures: p.texture_jobs.clone(),
                                        texture_cache: p
                                            .folders
                                            .cache
                                            .join(crate::bundle::TEXTURES),
                                        shaders: p.shader_jobs.clone(),
                                        shader_dirs: p.folders.shaders(),
                                    },
                                    self.ctx.clone(),
                                ));
                            }
                            self.project = Some(p);
                            if let Some(out) = self.start_save.take() {
                                self.save_bundle(out);
                            }
                        }
                        Err(e) => {
                            self.log
                                .push((LogLevel::Error, format!("{}: {e}", l.path.display())));
                        }
                    }
                    return;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.loading = None;
                    self.log
                        .push((LogLevel::Error, "The loader stopped unexpectedly".into()));
                    return;
                }
            }
        }
    }

    fn poll_prebuild(&mut self) {
        use crate::prebuild::Msg;
        let Some(pb) = &mut self.prebuild else { return };
        let Some(msgs) = pb.poll() else {
            self.prebuild = None;
            return;
        };
        let total = pb.total;
        for m in msgs {
            match m {
                Msg::Started(_) => {}
                Msg::Failed(e) => self
                    .log
                    .push((LogLevel::Warning, format!("Won't build for upload: {e}"))),
                Msg::Done(t) => self.info(format!(
                    "Textures and shaders ready for upload: {total} in {:.0} s",
                    t.as_secs_f32()
                )),
            }
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, painter: &mut Painter, maximized: bool) {
        self.poll_loading();
        self.poll_prebuild();
        self.poll_bundle();
        self.poll_export();
        self.account.poll();
        let ctx = ui.ctx().clone();
        self.begin_edits(&ctx);
        self.title_bar(ui, maximized);
        self.status_bar(ui);
        self.rail(ui);
        match self.page {
            Page::Home => self.home(ui),
            Page::Scene => self.scene_page(ui, painter),
            Page::Toggles => self.toggles_page(ui, painter),
            Page::PhysBones => self.physbones_page(ui, painter),
            Page::Animator => self.animator_page(ui),
            Page::Build => self.build_page(ui),
            Page::Settings => self.settings_page(ui),
        }
        self.toggle_window(&ctx);
        self.leave_dialog(&ctx);
        self.apply_edits();
        if self.loading.is_some() {
            // Keeps the spinner turning.
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(50));
        }
    }

    fn title_bar(&mut self, ui: &mut egui::Ui, maximized: bool) {
        let p = self.pal;
        egui::Panel::top("title")
            .exact_size(40.0)
            .frame(Frame::new().fill(p.bg3).inner_margin(Margin {
                left: 12,
                right: 0,
                top: 0,
                bottom: 0,
            }))
            .show_separator_line(false)
            .show(ui, |ui| {
                let full = ui.max_rect();
                // The empty title bar moves the window (and double-click maximizes).
                let bar = ui.interact(
                    full,
                    egui::Id::unique("title bar drag"),
                    Sense::click_and_drag(),
                );
                if bar.drag_started_by(egui::PointerButton::Primary) {
                    self.cmds.push(WindowCmd::Drag);
                }
                if bar.double_clicked() {
                    self.cmds.push(WindowCmd::ToggleMaximize);
                }
                ui.painter().hline(
                    full.x_range(),
                    full.bottom() - 0.5,
                    Stroke::new(1.0, p.line),
                );
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (r, _) = ui.allocate_exact_size(vec2(24.0, 14.0), Sense::hover());
                    icons::MARK.paint(ui.painter(), r.expand2(vec2(0.0, 5.0)), p.fg);
                    let title = self.project.as_ref().map_or("Unbound".to_string(), |pr| {
                        let mark = if pr.session.dirty() { " •" } else { "" };
                        format!("{}{mark}", pr.name)
                    });
                    ui.label(
                        RichText::new(title)
                            .family(semibold())
                            .size(13.0)
                            .color(p.fg),
                    );
                    let mut switch_to = None;
                    if let Some(pr) = &self.project {
                        let short = |s: &str| {
                            s.rsplit('/')
                                .next()
                                .unwrap_or(s)
                                .trim_end_matches(".prefab")
                                .to_string()
                        };
                        if pr.prefabs.len() > 1 {
                            // Packages with several avatars: pick which one to show.
                            egui::ComboBox::from_id_salt("prefab")
                                .selected_text(
                                    RichText::new(short(pr.session.prefab()))
                                        .size(12.0)
                                        .color(p.mute),
                                )
                                .show_ui(ui, |ui| {
                                    for f in &pr.prefabs {
                                        if ui
                                            .selectable_label(f == pr.session.prefab(), short(f))
                                            .clicked()
                                            && f != pr.session.prefab()
                                        {
                                            switch_to = Some((
                                                pr.session.package().to_path_buf(),
                                                f.clone(),
                                            ));
                                        }
                                    }
                                });
                        } else {
                            ui.label(
                                RichText::new(short(pr.session.prefab()))
                                    .size(12.0)
                                    .color(p.mute),
                            );
                        }
                    }
                    if let Some((path, prefab)) = switch_to {
                        self.open_or_ask(path, Some(prefab));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        self.caption_buttons(ui, maximized);
                        ui.add_space(10.0);
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if self.project.is_some()
                            && self.page != Page::Build
                            && widgets::primary(ui, &p, "Build & upload", true).clicked()
                        {
                            self.page = Page::Build;
                        }
                        self.history_buttons(ui);
                    });
                });
            });
    }

    fn caption_buttons(&mut self, ui: &mut egui::Ui, maximized: bool) {
        let p = self.pal;
        let h = ui.available_height().max(40.0);
        let buttons: [(&Icon, WindowCmd, bool); 3] = [
            (&icons::CLOSE, WindowCmd::Close, true),
            (
                if maximized {
                    &icons::RESTORE
                } else {
                    &icons::MAXIMIZE
                },
                WindowCmd::ToggleMaximize,
                false,
            ),
            (&icons::MINIMIZE, WindowCmd::Minimize, false),
        ];
        for (icon, cmd, close) in buttons {
            let (rect, resp) = ui.allocate_exact_size(vec2(46.0, h), Sense::click());
            let hot = resp.hovered();
            if hot {
                let fill = if close {
                    egui::Color32::from_rgb(0xc4, 0x2b, 0x1c)
                } else {
                    p.bg4
                };
                ui.painter().rect_filled(rect, CornerRadius::ZERO, fill);
            }
            let color = if hot && close {
                egui::Color32::WHITE
            } else {
                p.fg2
            };
            icon.paint(
                ui.painter(),
                Rect::from_center_size(rect.center(), Vec2::splat(10.0)),
                color,
            );
            if resp.clicked() && (!close || self.may_close()) {
                self.cmds.push(cmd);
            }
        }
    }

    fn rail(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let has_project = self.project.is_some();
        egui::Panel::left("rail")
            .exact_size(52.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(p.bg3)
                    .inner_margin(Margin::symmetric(8, 8)),
            )
            .show_separator_line(false)
            .show(ui, |ui| {
                let full = ui.max_rect().expand2(vec2(8.0, 8.0));
                ui.painter()
                    .vline(full.right() - 0.5, full.y_range(), Stroke::new(1.0, p.line));
                ui.spacing_mut().item_spacing.y = 4.0;
                let item = |ui: &mut egui::Ui, page: Page, current: Page, enabled: bool| -> bool {
                    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
                    let on = page == current;
                    let resp = resp.on_hover_text(if enabled {
                        page.label().to_string()
                    } else {
                        format!("{} (open an avatar first)", page.label())
                    });
                    let painter = ui.painter();
                    if on {
                        painter.rect_filled(rect, CornerRadius::same(8), p.sel);
                        painter.rect_filled(
                            Rect::from_min_size(rect.min, vec2(2.0, rect.height()))
                                .shrink2(vec2(0.0, 6.0)),
                            CornerRadius::same(1),
                            p.accent,
                        );
                    } else if resp.hovered() && enabled {
                        painter.rect_filled(rect, CornerRadius::same(8), p.bg4);
                    }
                    let color = if on {
                        p.white
                    } else if enabled {
                        p.mute
                    } else {
                        p.mute.gamma_multiply(0.35)
                    };
                    page.icon().paint(
                        painter,
                        Rect::from_center_size(rect.center(), Vec2::splat(18.0)),
                        color,
                    );
                    enabled && resp.clicked()
                };
                ui.vertical_centered(|ui| {
                    let current = self.page;
                    for page in [
                        Page::Home,
                        Page::Scene,
                        Page::Toggles,
                        Page::PhysBones,
                        Page::Animator,
                        Page::Build,
                    ] {
                        let enabled = page == Page::Home
                            || has_project
                            || (page == Page::Scene && self.loading.is_some());
                        if item(ui, page, current, enabled) {
                            self.page = page;
                        }
                    }
                    ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
                        if item(ui, Page::Settings, current, true) {
                            self.page = Page::Settings;
                        }
                    });
                });
            });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        egui::Panel::bottom("status")
            .exact_size(28.0)
            .frame(Frame::new().fill(p.bg3))
            .show_separator_line(false)
            .show(ui, |ui| {
                let full = ui.max_rect();
                ui.painter()
                    .hline(full.x_range(), full.top() + 0.5, Stroke::new(1.0, p.line));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    if let Some(l) = &self.loading {
                        ui.add_space(12.0);
                        ui.add(egui::Spinner::new().size(12.0).color(p.mute));
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(format!(
                                "{} · {:.0} s",
                                l.status,
                                l.started.elapsed().as_secs_f32()
                            ))
                            .size(12.0)
                            .color(p.mute),
                        );
                        return;
                    }
                    let Some(pr) = &self.project else {
                        ui.add_space(12.0);
                        ui.label(RichText::new("No avatar open").size(12.0).color(p.mute));
                        return;
                    };
                    let rank = perf::overall(&pr.stats);
                    let bad = rank >= perf::Rank::Poor;
                    if status_segment(ui, &p, None, "PC", rank.name(), bad).clicked() {
                        self.page = Page::Build;
                    }
                    let tris = widgets::thousands(pr.stat(perf::TRIANGLES));
                    status_segment(ui, &p, None, &tris, "tris", false);
                    status_segment(
                        ui,
                        &p,
                        None,
                        &pr.stat(perf::MATERIAL_SLOTS).to_string(),
                        "material slots",
                        false,
                    );
                    let warnings = self
                        .log
                        .iter()
                        .filter(|(l, _)| *l == LogLevel::Warning)
                        .count();
                    let errors = self
                        .log
                        .iter()
                        .filter(|(l, _)| *l == LogLevel::Error)
                        .count();
                    if errors > 0 {
                        status_segment(
                            ui,
                            &p,
                            Some((&icons::ERROR, p.bad)),
                            &format!("{errors} errors"),
                            "",
                            true,
                        );
                    }
                    if warnings > 0 {
                        let r = status_segment(
                            ui,
                            &p,
                            Some((&icons::WARN, p.warn)),
                            &format!("{warnings} warnings"),
                            "",
                            true,
                        );
                        if r.clicked() {
                            self.page = Page::Scene;
                            self.scene.dock = Dock::Console;
                        }
                    }
                    let parameters = pr.session.parameters();
                    let bits: u32 = parameters.iter().map(param_bits).sum();
                    if !parameters.is_empty() {
                        status_segment(
                            ui,
                            &p,
                            None,
                            &format!("{bits} / {MAX_PARAMETER_BITS}"),
                            "parameter bits",
                            bits > MAX_PARAMETER_BITS,
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(12.0);
                        ui.label(RichText::new(&self.gpu.adapter).size(12.0).color(p.mute));
                        if let Some(pb) = &self.prebuild {
                            ui.add_space(16.0);
                            ui.label(
                                RichText::new(format!(
                                    "Preparing upload {} / {}",
                                    pb.current + 1,
                                    pb.total
                                ))
                                .size(12.0)
                                .color(p.mute),
                            )
                            .on_hover_text(
                                "Compiles in the background so building the avatar takes seconds",
                            );
                        }
                    });
                });
            });
    }
}
