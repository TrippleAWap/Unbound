//! Colors, fonts and widget style, from the A-final mockups
//! (`docs/design/editor-mockups/A-final/base.css`).

use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle,
};

/// One theme's colors (the mockups' CSS variables).
#[derive(Clone, Copy)]
pub struct Palette {
    pub bg1: Color32,
    pub bg2: Color32,
    pub bg3: Color32,
    pub bg4: Color32,
    pub sel: Color32,
    pub line: Color32,
    pub line2: Color32,
    pub fg: Color32,
    pub fg2: Color32,
    pub mute: Color32,
    pub white: Color32,
    pub accent: Color32,
    pub accent_fg: Color32,
    pub warn: Color32,
    pub bad: Color32,
    pub viewport: Color32,
}

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub const DARK: Palette = Palette {
    bg1: hex(0x16181c),
    bg2: hex(0x1a1d22),
    bg3: hex(0x1e2127),
    bg4: hex(0x22262d),
    sel: hex(0x263043),
    line: hex(0x2c3038),
    line2: hex(0x3a404b),
    fg: hex(0xe6e8eb),
    fg2: hex(0xb4bac4),
    mute: hex(0x9aa1ac),
    white: hex(0xffffff),
    accent: hex(0x4c8dff),
    accent_fg: hex(0x0b1220),
    warn: hex(0xffb84d),
    bad: hex(0xff6b6b),
    viewport: hex(0x202329),
};

pub const LIGHT: Palette = Palette {
    bg1: hex(0xf3f4f6),
    bg2: hex(0xf7f8fa),
    bg3: hex(0xffffff),
    bg4: hex(0xeef0f3),
    sel: hex(0xdbe7ff),
    line: hex(0xdde0e6),
    line2: hex(0xc9cdd5),
    fg: hex(0x1b1e24),
    fg2: hex(0x3d434e),
    mute: hex(0x5f6672),
    white: hex(0x0b1220),
    accent: hex(0x2f6fe0),
    accent_fg: hex(0xffffff),
    warn: hex(0xa86400),
    bad: hex(0xc43b3b),
    viewport: hex(0xe3e6eb),
};

/// Heights and margins, in points.
pub mod size {
    pub const TITLE_BAR: f32 = 34.0;
    pub const STATUS_BAR: f32 = 22.0;
    /// The tabs above a panel.
    pub const TABS: f32 = 26.0;
    /// Buttons, fields and the like.
    pub const CONTROL: f32 = 20.0;
    /// A table row with controls in it, or a header.
    pub const ROW: f32 = 26.0;
    /// A line of a list or tree.
    pub const LINE: f32 = 20.0;
    pub const ROUNDING: u8 = 4;
    /// Around a panel's content.
    pub const PAD: i8 = 10;
}

/// Semibold UI text (Segoe UI Semibold when installed).
pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

/// Loads the platform UI fonts at run time (they are not ours to ship): Segoe UI, Segoe UI
/// Semibold and Cascadia Mono / Consolas. Falls back to egui's own fonts when missing.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let dir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("Fonts");
    let load = |names: &[&str]| {
        names
            .iter()
            .find_map(|n| std::fs::read(dir.join(n)).ok())
            .map(|b| Arc::new(FontData::from_owned(b)))
    };
    fn add(
        fonts: &mut FontDefinitions,
        key: &str,
        data: Option<Arc<FontData>>,
        family: FontFamily,
    ) {
        if let Some(d) = data {
            fonts.font_data.insert(key.into(), d);
            fonts
                .families
                .entry(family)
                .or_default()
                .insert(0, key.into());
        }
    }
    let regular = load(&["segoeui.ttf"]);
    add(&mut fonts, "ui", regular.clone(), FontFamily::Proportional);
    add(
        &mut fonts,
        "mono",
        load(&["CascadiaMono.ttf", "consola.ttf"]),
        FontFamily::Monospace,
    );
    let bold = load(&["seguisb.ttf"]).or(regular);
    // The semibold family falls back to the proportional fonts for missing glyphs.
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    fonts.families.insert(semibold(), fallback);
    add(&mut fonts, "ui-semibold", bold, semibold());
    ctx.set_fonts(fonts);
}

/// Applies a palette to egui's visuals and the mockups' type scale and spacing.
pub fn apply(ctx: &egui::Context, p: &Palette, dark: bool) {
    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, FontId::proportional(11.0)),
            (TextStyle::Body, FontId::proportional(12.0)),
            (TextStyle::Button, FontId::proportional(12.0)),
            (TextStyle::Heading, FontId::new(16.0, semibold())),
            (TextStyle::Monospace, FontId::monospace(11.0)),
        ]
        .into();
        s.spacing.item_spacing = egui::vec2(6.0, 4.0);
        s.spacing.button_padding = egui::vec2(8.0, 2.0);
        s.spacing.interact_size = egui::vec2(32.0, size::CONTROL);
        s.spacing.icon_width = 12.0;
        s.spacing.icon_width_inner = 6.0;
        s.spacing.slider_rail_height = 4.0;
        s.spacing.menu_margin = egui::Margin::same(4);
        s.spacing.scroll.floating = true;

        let v = &mut s.visuals;
        *v = if dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        v.override_text_color = Some(p.fg);
        v.panel_fill = p.bg1;
        v.window_fill = p.bg3;
        v.extreme_bg_color = p.bg1;
        v.faint_bg_color = p.bg2;
        v.window_stroke = Stroke::new(1.0, p.line);
        v.selection.bg_fill = p.sel;
        v.selection.stroke = Stroke::new(1.0, p.white);
        v.hyperlink_color = p.accent;
        v.warn_fg_color = p.warn;
        v.error_fg_color = p.bad;
        v.window_corner_radius = CornerRadius::same(6);
        v.menu_corner_radius = CornerRadius::same(size::ROUNDING);
        let r = CornerRadius::same(size::ROUNDING);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = p.bg2;
        w.noninteractive.weak_bg_fill = p.bg2;
        w.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
        w.noninteractive.fg_stroke = Stroke::new(1.0, p.fg2);
        w.noninteractive.corner_radius = r;
        for (st, bg, stroke) in [
            (&mut w.inactive, p.bg4, p.line),
            (&mut w.hovered, p.sel, p.line2),
            (&mut w.active, p.sel, p.accent),
            (&mut w.open, p.bg4, p.line),
        ] {
            st.bg_fill = bg;
            st.weak_bg_fill = bg;
            st.bg_stroke = Stroke::new(1.0, stroke);
            st.fg_stroke = Stroke::new(1.0, p.fg);
            st.corner_radius = r;
            st.expansion = 0.0;
        }
        w.inactive.fg_stroke = Stroke::new(1.0, p.fg2);
    });
}
