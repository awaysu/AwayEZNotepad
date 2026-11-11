//! Toolbar / tree icons in the style of the C# version: the same emoji
//! (📂 🔄 ➕ ✏ 💾 ❌ ➖ ═ A▲ A▼ ↩ 📦 🌐 ℹ 📋 📁 📄 🔍), drawn as single-colour
//! line glyphs in one fixed light blue. WPF could not render colour emoji,
//! so the original showed them monochrome in its blue foreground colour; we
//! use the monochrome Noto Emoji font (OFL) to get the same look.

use super::theme;
use egui::text::{LayoutJob, TextFormat};
use egui::{Align2, Color32, FontFamily, FontId, Rect, Response, RichText, Sense, Ui, vec2};

/// Font family that contains only the monochrome Noto Emoji font.
pub const ICON_FAMILY: &str = "icons";

/// Bytes of the bundled monochrome emoji font (registered in `fonts.rs`).
pub const ICON_FONT: &[u8] = include_bytes!("../../assets/fonts/NotoEmoji.ttf");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    Explorer,
    Refresh,
    New,
    NewFolder,
    Edit,
    Save,
    Cancel,
    Dash,
    Wrap,
    Backup,
    Restore,
    Language,
    About,
    Todo,
    Folder,
    File,
    Search,
    Theme,
    Settings,
    Warning,
    Cloud,
    Computer,
    Copy,
}

impl Icon {
    pub fn glyph(self) -> &'static str {
        match self {
            Icon::Explorer => "📂",
            Icon::Refresh => "🔄",
            Icon::New => "➕",
            Icon::NewFolder | Icon::Folder => "📁",
            Icon::Edit => "✏",
            Icon::Save => "💾",
            Icon::Cancel => "❌",
            Icon::Dash => "➖",
            Icon::Wrap => "↩",
            Icon::Backup => "📦",
            Icon::Restore => "📥",
            Icon::Language => "🌐",
            Icon::About => "ℹ",
            Icon::Todo => "📋",
            Icon::File => "📄",
            Icon::Search => "🔍",
            Icon::Theme => "🌓",
            Icon::Settings => "⚙",
            Icon::Warning => "⚠",
            Icon::Cloud => "☁",
            Icon::Computer => "💻",
            Icon::Copy => "📑",
        }
    }

    pub const ALL: [Icon; 23] = [
        Icon::Explorer,
        Icon::Refresh,
        Icon::New,
        Icon::NewFolder,
        Icon::Edit,
        Icon::Save,
        Icon::Cancel,
        Icon::Dash,
        Icon::Wrap,
        Icon::Backup,
        Icon::Restore,
        Icon::Language,
        Icon::About,
        Icon::Todo,
        Icon::Folder,
        Icon::File,
        Icon::Search,
        Icon::Theme,
        Icon::Settings,
        Icon::Warning,
        Icon::Cloud,
        Icon::Computer,
        Icon::Copy,
    ];
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(ICON_FAMILY.into()))
}

/// Icon as text (fixed light blue unless `color` overrides).
pub fn icon_text(icon: Icon, size: f32) -> RichText {
    RichText::new(icon.glyph())
        .family(FontFamily::Name(ICON_FAMILY.into()))
        .size(size)
        .color(theme::icon())
}

/// "icon label" as one text job, for buttons and headers.
pub fn icon_label(
    icon: Icon,
    size: f32,
    label: &str,
    label_color: Color32,
    strong: bool,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.append(
        icon.glyph(),
        0.0,
        TextFormat::simple(icon_font(size), theme::icon()),
    );
    let mut f = TextFormat::simple(FontId::proportional(14.0), label_color);
    f.valign = egui::Align::Center;
    if strong {
        // Rendered slightly darker to read as bold (egui has no bold face).
        f.color = label_color;
    }
    job.append(label, 6.0, f);
    job
}

/// Paint an icon centred in `rect`.
pub fn paint_icon(ui: &Ui, icon: Icon, rect: Rect, enabled: bool) {
    let color = if enabled {
        theme::icon()
    } else {
        theme::icon().gamma_multiply(0.35)
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icon.glyph(),
        icon_font(rect.height()),
        color,
    );
}

/// What a toolbar button shows above its label.
#[derive(Clone, Copy)]
pub enum Glyph {
    Icon(Icon),
    /// Plain text glyph (the C# version used "A▲", "A▼", "═").
    Text(&'static str),
}

/// Height of a toolbar button (icon + label).
pub const TOOL_BUTTON_H: f32 = 38.0;

/// Toolbar button in the C# layout: icon on top, bold blue label below,
/// flat background that highlights light blue on hover.
pub fn tool_button(
    ui: &mut Ui,
    glyph: Glyph,
    label: &str,
    enabled: bool,
    selected: bool,
) -> Response {
    let label_font = FontId::proportional(12.0);
    let label_w = ui.fonts_mut(|f| {
        f.layout_no_wrap(label.to_string(), label_font.clone(), Color32::WHITE)
            .size()
            .x
    });
    let size = vec2((label_w + 8.0).max(42.0), TOOL_BUTTON_H);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        let bg = if selected {
            v.selection.bg_fill
        } else if enabled && resp.hovered() {
            v.widgets.hovered.weak_bg_fill
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, 4.0, bg);
        let fg = if enabled {
            theme::accent()
        } else {
            v.weak_text_color().gamma_multiply(0.7)
        };
        let icon_rect =
            Rect::from_center_size(rect.center_top() + vec2(0.0, 11.0), vec2(18.0, 18.0));
        match glyph {
            Glyph::Icon(i) => paint_icon(ui, i, icon_rect, enabled),
            Glyph::Text(t) => {
                let c = if enabled {
                    theme::icon()
                } else {
                    theme::icon().gamma_multiply(0.35)
                };
                ui.painter().text(
                    icon_rect.center(),
                    Align2::CENTER_CENTER,
                    t,
                    FontId::proportional(15.0),
                    c,
                );
            }
        }
        let label_pos = rect.center_bottom() - vec2(0.0, 2.0);
        // Bold look like the original: draw twice with a 0.5px offset.
        for dx in [0.0, 0.5] {
            ui.painter().text(
                label_pos + vec2(dx, 0.0),
                Align2::CENTER_BOTTOM,
                label,
                label_font.clone(),
                fg,
            );
        }
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;
    use read_fonts::{FontRef, TableProvider};

    #[test]
    fn icon_font_has_every_glyph() {
        let font = FontRef::new(ICON_FONT).unwrap();
        let cmap = font.cmap().unwrap();
        for icon in Icon::ALL {
            let c = icon.glyph().chars().next().unwrap();
            assert!(
                cmap.map_codepoint(c).is_some(),
                "{icon:?} {c} missing in NotoEmoji"
            );
        }
    }
}
