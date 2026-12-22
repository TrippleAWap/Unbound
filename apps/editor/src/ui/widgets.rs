//! Small building blocks styled like the mockups: panel headers, key/value rows, buttons,
//! status-bar segments.

use egui::{
    Align, Color32, CornerRadius, Layout, Rect, Response, RichText, Sense, Stroke, Ui, Vec2,
    WidgetText, vec2,
};

use crate::icons::Icon;
use crate::theme::{Palette, semibold, size};

/// A key/value row: key on the left in the secondary color, value right-aligned.
pub fn kv(ui: &mut Ui, p: &Palette, key: &str, value: impl Into<WidgetText>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(key).color(p.fg2));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(value);
        });
    });
}

/// A secondary button.
pub fn button(ui: &mut Ui, p: &Palette, text: &str) -> Response {
    ui.add(
        egui::Button::new(RichText::new(text).size(12.0).color(p.fg))
            .fill(p.bg4)
            .stroke(Stroke::new(1.0, p.line))
            .corner_radius(CornerRadius::same(size::ROUNDING))
            .min_size(vec2(0.0, size::CONTROL)),
    )
}

/// A button without a box.
pub fn flat(ui: &mut Ui, p: &Palette, text: &str) -> Response {
    ui.add(
        egui::Button::new(RichText::new(text).color(p.fg2))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE),
    )
}

/// The primary (accent) button.
pub fn primary(ui: &mut Ui, p: &Palette, text: &str, enabled: bool) -> Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(
            RichText::new(text)
                .size(12.0)
                .family(semibold())
                .color(p.accent_fg),
        )
        .fill(p.accent)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(size::ROUNDING))
        .min_size(vec2(0.0, size::CONTROL)),
    )
}

/// A status-bar segment: `label value`, separated by a line on the right.
pub fn status_segment(
    ui: &mut Ui,
    p: &Palette,
    icon: Option<(&Icon, Color32)>,
    label: &str,
    value: &str,
    attn: bool,
) -> Response {
    let font = egui::FontId::proportional(11.0);
    let label_w = text_width(ui, label, &font);
    let value_w = text_width(ui, value, &font);
    let icon_w = if icon.is_some() { 16.0 } else { 0.0 };
    let gap = if label.is_empty() || value.is_empty() {
        0.0
    } else {
        4.0
    };
    let w = 20.0 + icon_w + label_w + gap + value_w;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, ui.available_height()), Sense::click());
    let painter = ui.painter();
    let mut x = rect.left() + 10.0;
    if let Some((ic, c)) = icon {
        ic.paint(
            painter,
            Rect::from_center_size(egui::pos2(x + 6.0, rect.center().y), Vec2::splat(12.0)),
            c,
        );
        x += icon_w;
    }
    let y = rect.center().y;
    painter.text(
        egui::pos2(x, y),
        egui::Align2::LEFT_CENTER,
        label,
        font.clone(),
        if attn { p.fg } else { p.mute },
    );
    painter.text(
        egui::pos2(x + label_w + gap, y),
        egui::Align2::LEFT_CENTER,
        value,
        font,
        p.fg2,
    );
    painter.vline(rect.right() - 0.5, rect.y_range(), Stroke::new(1.0, p.line));
    resp
}

pub fn text_width(ui: &Ui, text: &str, font: &egui::FontId) -> f32 {
    ui.fonts_mut(|f| {
        f.layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE)
            .size()
            .x
    })
}

/// A switch drawn like the mockups' toggles (26 × 14).
pub fn switch(ui: &mut Ui, p: &Palette, on: &mut bool) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(26.0, 14.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        CornerRadius::same(7),
        if *on { p.accent } else { p.line2 },
    );
    let x = if *on {
        rect.right() - 7.0
    } else {
        rect.left() + 7.0
    };
    painter.circle_filled(
        egui::pos2(x, rect.center().y),
        5.0,
        if *on { Color32::WHITE } else { p.fg2 },
    );
    resp
}

/// A one-line text field that keeps what is typed to itself until it loses focus; returns the
/// new text then. Escape drops it.
pub fn text_field(ui: &mut Ui, id: impl egui::AsIdSalt, value: &str) -> Option<String> {
    let id = ui.scope_id().with(id);
    let typed = ui.data(|d| d.get_temp::<String>(id));
    let mut text = typed.unwrap_or_else(|| value.to_string());
    let field = egui::TextEdit::singleline(&mut text)
        .id(id)
        .desired_width(f32::INFINITY);
    let r = ui.add(field);
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text));
        return None;
    }
    ui.data_mut(|d| d.remove_temp::<String>(id));
    let dropped = ui.input(|i| i.key_pressed(egui::Key::Escape));
    (r.lost_focus() && !dropped && text != value).then_some(text)
}

/// `s` cut to `n` characters with an ellipsis.
pub fn elide(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n.saturating_sub(1)).chain(['…']).collect()
    }
}

/// Formats a count with thousands separators.
pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Short form for tree rows: 41,210 → "41.2k".
pub fn short_count(n: usize) -> String {
    if n >= 1000 {
        format!("{:.1}k", n as f32 / 1000.0)
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_counts() {
        assert_eq!(thousands(69998), "69,998");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_000_000), "1,000,000");
        assert_eq!(short_count(41210), "41.2k");
        assert_eq!(short_count(512), "512");
    }
}
