//! The editor's state and its chrome: title bar with the workspaces, and status bar
//! (`docs/design/editor-mockups`, panels F1, F7 and D5).

mod dock;
mod edits;
mod inspector;
mod menu;
mod menu_icons;
mod pages;
mod physics;
mod scene;
mod settings;
mod shaders;
mod toggles;
mod updates;
mod upload;
mod uploaded;
mod view;
pub mod widgets;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Instant;

use avatar::bundle::BuildOptions;
use avatar::{MAX_PARAMETER_BITS, param_bits, perf};
use egui::{Align, CornerRadius, Frame, Layout, Margin, Rect, RichText, Sense, Stroke, Vec2, vec2};
use import::menu::MenuTree;
use renderer::gpu::Gpu;
use renderer::preview::{Folders, has_builtin_shaders};

use crate::dock::{Panel, Pin};
use crate::gizmo::Gizmo;
use crate::icons::{self, Icon};
use crate::painter::Painter;
use crate::project::{self, Loaded, Msg};
use crate::settings::Settings;
use crate::theme::{self, Palette, semibold, size};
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
    /// Ask for a PNG for an uploaded avatar.
    PickPicture,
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
    Tools,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    /// The open workspace's panels.
    Work,
    Settings,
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

/// Hierarchy and inspector state.
#[derive(Default)]
struct SceneState {
    selected: Option<usize>,
    /// Scroll the hierarchy to the selection.
    reveal: bool,
    open: HashSet<usize>,
    filter: String,
    /// Collapsed inspector components, by title.
    collapsed: HashSet<String>,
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
    /// An upload in progress, the dialog that starts one, and what the last one made.
    upload: Option<crate::upload::Upload>,
    upload_form: Option<upload::Form>,
    last_upload: Option<String>,
    /// A change to an uploaded avatar in progress, and its dialog.
    changing: Option<uploaded::Changing>,
    uploaded_form: Option<uploaded::Form>,
    /// The last bundle saved: path and summary, shown in the Upload panel.
    last_bundle: Option<(PathBuf, String)>,
    scene: SceneState,
    viewport: Viewport,
    log: Vec<(LogLevel, String)>,
    cmds: Vec<WindowCmd>,
    edits: Edits,
    /// Unsaved edits are in the way of this.
    leave: Option<Leave>,
    dock: dock::DockUi,
    /// State of the panels that show one section of the inspector.
    pins: HashMap<Pin, inspector::InspectorUi>,
    gizmo: Gizmo,
    inspect: inspector::InspectorUi,
    /// Values tried on the avatar, one per expression parameter, and the names they are for.
    toggles: Vec<f32>,
    toggle_names: Vec<String>,
    /// The form of a toggle being made.
    toggle_form: Option<avatar::Toggle>,
    /// Action menu state.
    menu: menu::MenuUi,
    /// The menu as being edited, from this session revision.
    draft: Option<(u64, MenuTree)>,
    physics_filter: String,
    /// From the command line: applied once the package has opened.
    start_page: Option<String>,
    start_select: Option<String>,
    start_menu: Option<String>,
    start_save: Option<PathBuf>,
    updater: crate::update::Updater,
    unity_shaders: crate::unity_shaders::Installer,
    /// Starts again once it has closed.
    restarts: bool,
    /// VRChat sign-in state (Settings page).
    account: crate::account::Account,
}

impl Editor {
    pub fn new(ctx: &egui::Context, gpu: Arc<Gpu>) -> Self {
        theme::install_fonts(ctx);
        let settings = Settings::load();
        let spaces = crate::dock::load(&settings.workspaces);
        let pins = crate::dock::Pins::load(&settings.pins);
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
            upload: None,
            upload_form: None,
            last_upload: None,
            changing: None,
            uploaded_form: None,
            last_bundle: None,
            scene: SceneState::default(),
            viewport: Viewport::default(),
            log: Vec::new(),
            cmds: Vec::new(),
            edits: Edits::default(),
            leave: None,
            dock: dock::DockUi::new(spaces, pins),
            pins: HashMap::new(),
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
            updater: crate::update::Updater::default(),
            unity_shaders: crate::unity_shaders::Installer::default(),
            restarts: false,
            account: crate::account::Account::default(),
        };
        crate::update::remove_replaced();
        crate::installed::correct_listed_version();
        if !e.settings.no_update_check {
            e.updater.check(ctx);
        }
        e.info(format!("Interface: Direct3D 12 on {}", e.gpu.adapter));
        // `unbound [package] [--page <name>] [--select <object>] [--menu <a/b/c>]
        // [--save-vrca <file>]`: opens a package straight away; the flags pick the page or
        // workspace, the selected object and the action menu control (a path of control names) once it has
        // loaded, and build its bundle into a file.
        let mut args = std::env::args_os().skip(1);
        let mut package = None;
        while let Some(a) = args.next() {
            match a.to_str() {
                Some("--page") => {
                    e.start_page = args.next().map(|v| v.to_string_lossy().into_owned());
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
            e.go(&page);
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
        if self.bundle.is_some() || self.upload.is_some() {
            return;
        }
        // The build compiles whatever the prebuild hasn't yet; both running would compile the
        // same shaders twice.
        self.prebuild = None;
        let job = crate::bundle::Job {
            project: pr.session.project().clone(),
            prefab: pr.session.prefab().to_string(),
            folders: pr.folders.clone(),
            options: BuildOptions {
                blueprint_id: pr.session.blueprint().map(str::to_string),
                optimize: self.settings.optimize,
                ..BuildOptions::default()
            },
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
        if self.loading.is_some() {
            return;
        }
        if self.bundle.is_some() || self.upload.is_some() {
            self.warn("Wait for the avatar to be built before opening another".into());
            return;
        }
        let Some(builtin) = self.settings.builtin_shaders() else {
            self.unity_shaders.waiting = Some((path, prefab));
            return;
        };
        let device = match self.preview_device() {
            Ok(d) => d,
            Err(e) => {
                self.log.push((LogLevel::Error, format!("3D preview: {e}")));
                return;
            }
        };
        // The new avatar's preview compiles first; this one's prebuild stops soon.
        self.prebuild = None;
        let ctx = self.ctx.clone();
        let rx = project::spawn(
            path.clone(),
            prefab,
            device,
            Folders {
                builtin_shaders: builtin,
                cache: self.settings.cache_dir(),
                tools: self.settings.tool_folders.clone(),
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
        self.page = Page::Work;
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
            Folder::BuiltinShaders if !has_builtin_shaders(&p) => {
                self.unity_shaders.problem = Some(format!(
                    "{} doesn't have them. Choose the folder that CGIncludes is in.",
                    p.display()
                ));
                return;
            }
            Folder::BuiltinShaders => {
                self.settings.builtin_shaders = Some(p);
                self.unity_shaders.problem = None;
            }
            Folder::Cache => self.settings.cache_dir = Some(p),
            Folder::Tools if self.settings.tool_folders.contains(&p) => return,
            Folder::Tools => self.settings.tool_folders.push(p),
        }
        self.settings.save();
    }

    /// Whether background work is still running (an avatar loading, a bundle build, a sign-in or
    /// a download of shaders), for the `UNBOUND_SHOT` capture to wait on. The shader prebuild
    /// doesn't count.
    pub fn busy(&self) -> bool {
        let live = self.project.as_ref().and_then(|p| p.live.status());
        self.loading.is_some()
            || self.bundle.is_some()
            || self.upload.is_some()
            || self.changing.is_some()
            || self.export.is_some()
            || live.is_some()
            || matches!(self.account, crate::account::Account::Working(_))
            || self.unity_shaders.is_running()
    }

    pub fn take_window_cmds(&mut self) -> Vec<WindowCmd> {
        std::mem::take(&mut self.cmds)
    }

    pub fn on_exit(&mut self) {
        self.settings.workspaces = crate::dock::save(&self.dock.spaces);
        self.settings.pins = self.dock.pins.save();
        self.settings.save();
        if self.restarts {
            self.start_again();
        }
    }

    /// Opens a page or a workspace by its name (`home`, `settings`, `scene`…).
    fn go(&mut self, name: &str) {
        self.page = match name {
            "home" => Page::Home,
            "settings" => Page::Settings,
            "update" => {
                self.updater.is_dialog_open = true;
                Page::Home
            }
            "uploaded" => {
                self.edit_uploaded();
                Page::Work
            }
            "physbones" => return self.go("physics"),
            _ => {
                self.dock.go(name);
                Page::Work
            }
        };
    }

    /// Brings up a panel, wherever it is docked.
    fn reveal(&mut self, panel: Panel) {
        self.dock.reveal(panel);
        self.page = Page::Work;
    }

    /// Keeps a changed layout, once the pointer lets go of it.
    fn keep_layout(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.pointer.any_released()) {
            let now = crate::dock::save(&self.dock.spaces);
            let pins = self.dock.pins.save();
            if now != self.settings.workspaces || pins != self.settings.pins {
                self.settings.workspaces = now;
                self.settings.pins = pins;
                self.settings.save();
            }
        }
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
                            let (av, menu) = (p.session.avatar(), p.shown().menu());
                            let warnings = av.warnings.iter().chain(&p.scene.warnings);
                            for w in warnings.chain(&menu.warnings) {
                                self.warn(w.clone());
                            }
                            for w in p.built.iter().flat_map(crate::live::left_out) {
                                self.warn(w);
                            }
                            for w in &p.problems {
                                self.warn(format!("A saved edit no longer fits: {w}"));
                            }
                            self.toggles.clear();
                            self.toggle_names.clear();
                            self.toggle_form = None;
                            self.upload_form = None;
                            self.uploaded_form = None;
                            self.last_upload = None;
                            self.last_bundle = None;
                            self.edits = Edits::default();
                            self.draft = None;
                            self.inspect = inspector::InspectorUi::default();
                            self.gizmo = Gizmo::default();
                            self.pins.clear();
                            self.dock.opened(&p);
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
                                self.go(&page);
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
                                        shader_dirs: p.folders.shaders(p.session.project()),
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
        self.poll_upload();
        self.poll_change();
        self.poll_export();
        self.account.poll();
        self.updater.poll();
        self.unity_shaders.poll();
        let ctx = ui.ctx().clone();
        self.begin_edits(&ctx);
        self.title_bar(ui, maximized);
        self.status_bar(ui);
        match self.page {
            Page::Home => self.home(ui),
            Page::Work => {
                let frame = egui::CentralPanel::default().frame(Frame::new());
                frame.show(ui, |ui| self.workspace(ui, painter));
            }
            Page::Settings => self.settings_page(ui),
        }
        self.keep_layout(&ctx);
        self.toggle_window(&ctx);
        self.upload_dialog(&ctx);
        self.uploaded_dialog(&ctx);
        self.update_dialog(&ctx);
        self.shaders_dialog(&ctx);
        self.leave_dialog(&ctx);
        self.commit_menu(&ctx);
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
            .exact_size(size::TITLE_BAR)
            .frame(Frame::new().fill(p.bg3).inner_margin(Margin {
                left: 6,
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
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if self.page_button(ui, &icons::HOME, Page::Home, "Home") {
                        self.page = Page::Home;
                    }
                    let (r, _) = ui.allocate_exact_size(vec2(20.0, 12.0), Sense::hover());
                    icons::MARK.paint(ui.painter(), r.expand2(vec2(0.0, 5.0)), p.fg);
                    let title = self.project.as_ref().map_or("Unbound".to_string(), |pr| {
                        let mark = if pr.session.dirty() { " •" } else { "" };
                        format!("{}{mark}", pr.name)
                    });
                    ui.label(
                        RichText::new(title)
                            .family(semibold())
                            .size(12.0)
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
                    ui.add_space(8.0);
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        self.workspace_tabs(ui);
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        self.caption_buttons(ui, maximized);
                        ui.add_space(6.0);
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if self.page_button(ui, &icons::SETTINGS, Page::Settings, "Settings") {
                            self.page = Page::Settings;
                        }
                        let upload = self.dock.space().root.find(&Panel::Upload).is_some();
                        if self.project.is_some()
                            && !(self.page == Page::Work && upload)
                            && full.width() > 1150.0
                            && widgets::primary(ui, &p, "Build & upload", true).clicked()
                        {
                            self.reveal(Panel::Upload);
                        }
                        self.update_button(ui);
                        self.history_buttons(ui);
                    });
                });
            });
    }

    /// An icon in the title bar that opens a page.
    fn page_button(&self, ui: &mut egui::Ui, icon: &Icon, page: Page, tip: &str) -> bool {
        let p = &self.pal;
        let (r, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
        let on = self.page == page;
        if on || resp.hovered() {
            let fill = if on { p.sel } else { p.bg4 };
            ui.painter()
                .rect_filled(r, CornerRadius::same(size::ROUNDING), fill);
        }
        let color = if on { p.white } else { p.mute };
        icon.paint(ui.painter(), r.shrink(4.0), color);
        resp.on_hover_text(tip).clicked()
    }

    fn caption_buttons(&mut self, ui: &mut egui::Ui, maximized: bool) {
        let p = self.pal;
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
            let (rect, resp) = ui.allocate_exact_size(vec2(42.0, size::TITLE_BAR), Sense::click());
            let hot = resp.hovered();
            if hot {
                let fill = if close {
                    egui::Color32::from_rgb(0xc4, 0x2b, 0x1c)
                } else {
                    p.bg4
                };
                // The bar's bottom line stays whole.
                let above_line = rect.with_max_y(rect.bottom() - 1.0);
                ui.painter()
                    .rect_filled(above_line, CornerRadius::ZERO, fill);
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

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let mut reveal = None;
        egui::Panel::bottom("status")
            .exact_size(size::STATUS_BAR)
            .frame(Frame::new().fill(p.bg3))
            .show_separator_line(false)
            .show(ui, |ui| {
                let full = ui.max_rect();
                ui.painter()
                    .hline(full.x_range(), full.top() + 0.5, Stroke::new(1.0, p.line));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    if let Some(l) = &self.loading {
                        ui.add_space(10.0);
                        ui.add(egui::Spinner::new().size(10.0).color(p.mute));
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(format!(
                                "{} · {:.0} s",
                                l.status,
                                l.started.elapsed().as_secs_f32()
                            ))
                            .size(11.0)
                            .color(p.mute),
                        );
                        return;
                    }
                    let Some(pr) = &self.project else {
                        ui.add_space(10.0);
                        ui.label(RichText::new("No avatar open").size(11.0).color(p.mute));
                        return;
                    };
                    let rank = perf::overall(&pr.stats);
                    let bad = rank >= perf::Rank::Poor;
                    if status_segment(ui, &p, None, "PC", rank.name(), bad).clicked() {
                        reveal = Some(Panel::Performance);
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
                        let r = status_segment(
                            ui,
                            &p,
                            Some((&icons::ERROR, p.bad)),
                            &format!("{errors} errors"),
                            "",
                            true,
                        );
                        if r.clicked() {
                            reveal = Some(Panel::Console);
                        }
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
                            reveal = Some(Panel::Console);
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
                        ui.add_space(10.0);
                        ui.label(RichText::new(&self.gpu.adapter).size(11.0).color(p.mute));
                        if let Some(pb) = &self.prebuild {
                            ui.add_space(16.0);
                            ui.label(
                                RichText::new(format!(
                                    "Preparing upload {} / {}",
                                    pb.started.max(1),
                                    pb.total
                                ))
                                .size(11.0)
                                .color(p.mute),
                            )
                            .on_hover_text(
                                "Compiles in the background so building the avatar takes seconds",
                            );
                        }
                    });
                });
            });
        if let Some(panel) = reveal {
            self.reveal(panel);
        }
    }
}
