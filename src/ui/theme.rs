//! Light/dark visuals and the three colour schemes (light blue — the C#
//! look, light red, light grey). Fonts: see `fonts.rs`.

use crate::config::{ColorScheme, ThemeChoice};
use egui::Color32;
use std::sync::atomic::{AtomicU8, Ordering};

pub fn apply_theme(ctx: &egui::Context, choice: ThemeChoice) {
    let pref = match choice {
        ThemeChoice::System => egui::ThemePreference::System,
        ThemeChoice::Light => egui::ThemePreference::Light,
        ThemeChoice::Dark => egui::ThemePreference::Dark,
    };
    ctx.set_theme(pref);
}

/// Colours of one scheme.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    /// Labels, links, selected items.
    pub accent: Color32,
    /// Every icon (toolbar, tree, buttons).
    pub icon: Color32,
    /// List areas: tree, search box, results.
    pub list: Color32,
    /// Window / panel background.
    pub panel: Color32,
    /// Faint background (egui's `faint_bg_color`).
    pub faint: Color32,
    /// Read-only editor background (edit mode is white).
    pub read_only: Color32,
    pub button: Color32,
    pub hover: Color32,
    pub active: Color32,
    pub line: Color32,
    pub hover_line: Color32,
    pub selection: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// Light blue: the C# version (#1272C0 text, #EEF2F8 lists, lightened to #F4F7FB, #F7F9FC editor).
const BLUE: Palette = Palette {
    accent: rgb(0x12, 0x72, 0xC0),
    icon: rgb(0x4C, 0x9F, 0xE0),
    list: rgb(0xF4, 0xF7, 0xFB),
    panel: rgb(0xF7, 0xF9, 0xFC),
    faint: rgb(0xF7, 0xF9, 0xFC),
    read_only: rgb(0xE9, 0xEF, 0xF7),
    button: rgb(0xE4, 0xED, 0xF8),
    hover: rgb(0xD3, 0xE4, 0xF6),
    active: rgb(0xC3, 0xD9, 0xF2),
    line: rgb(0xD5, 0xDF, 0xEB),
    hover_line: rgb(0xA9, 0xC9, 0xEA),
    selection: rgb(0xCF, 0xE3, 0xF8),
};

const RED: Palette = Palette {
    accent: rgb(0xB8, 0x42, 0x4F),
    icon: rgb(0xE0, 0x7A, 0x86),
    list: rgb(0xFC, 0xF4, 0xF6),
    panel: rgb(0xFC, 0xF7, 0xF8),
    faint: rgb(0xFC, 0xF7, 0xF8),
    read_only: rgb(0xF7, 0xEB, 0xED),
    button: rgb(0xF8, 0xE4, 0xE7),
    hover: rgb(0xF4, 0xD3, 0xD8),
    active: rgb(0xEE, 0xC2, 0xC9),
    line: rgb(0xEB, 0xD5, 0xD9),
    hover_line: rgb(0xE3, 0xA9, 0xB2),
    selection: rgb(0xF8, 0xD0, 0xD6),
};

const GRAY: Palette = Palette {
    accent: rgb(0x4A, 0x55, 0x63),
    icon: rgb(0x8A, 0x94, 0x9F),
    list: rgb(0xF5, 0xF6, 0xF7),
    panel: rgb(0xF8, 0xF8, 0xF9),
    faint: rgb(0xF8, 0xF8, 0xF9),
    read_only: rgb(0xEF, 0xEF, 0xEF),
    button: rgb(0xE8, 0xE9, 0xEC),
    hover: rgb(0xDC, 0xDE, 0xE2),
    active: rgb(0xCF, 0xD2, 0xD7),
    line: rgb(0xDA, 0xDC, 0xE0),
    hover_line: rgb(0xB5, 0xBA, 0xC1),
    selection: rgb(0xDA, 0xDD, 0xE2),
};

pub fn palette_of(scheme: ColorScheme) -> Palette {
    match scheme {
        ColorScheme::Blue => BLUE,
        ColorScheme::Red => RED,
        ColorScheme::Gray => GRAY,
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

fn current_scheme() -> ColorScheme {
    match CURRENT.load(Ordering::Relaxed) {
        1 => ColorScheme::Red,
        2 => ColorScheme::Gray,
        _ => ColorScheme::Blue,
    }
}

pub fn palette() -> Palette {
    palette_of(current_scheme())
}

/// Accent colour of the active scheme (labels, selection, links).
pub fn accent() -> Color32 {
    palette().accent
}

/// Icon colour of the active scheme (one fixed colour for all icons).
pub fn icon() -> Color32 {
    palette().icon
}

/// Background of list areas; follows the dark theme when it is active.
pub fn list_bg(visuals: &egui::Visuals) -> Color32 {
    if visuals.dark_mode {
        visuals.extreme_bg_color
    } else {
        palette().list
    }
}

/// Editor background in read-only mode: a light tint of the colour scheme
/// (blue / pink / grey); follows the dark theme when active.
pub fn read_only_bg(visuals: &egui::Visuals) -> Color32 {
    if visuals.dark_mode {
        visuals.faint_bg_color
    } else {
        palette().read_only
    }
}

/// Apply spacing and the colour scheme to both light and dark styles.
pub fn setup_style(ctx: &egui::Context, scheme: ColorScheme) {
    CURRENT.store(scheme as u8, Ordering::Relaxed);
    let p = palette_of(scheme);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(8.0, 4.0);
        style.spacing.interact_size.y = 26.0;
        style.visuals.hyperlink_color = p.accent;
    });
    ctx.style_mut_of(egui::Theme::Light, |style| {
        let mut v = egui::Visuals::light();
        v.hyperlink_color = p.accent;
        v.panel_fill = p.panel;
        v.window_fill = Color32::WHITE;
        v.faint_bg_color = p.faint;
        v.extreme_bg_color = Color32::WHITE;
        v.selection.bg_fill = p.selection;
        v.selection.stroke = egui::Stroke::new(1.0, p.accent);
        v.widgets.noninteractive.bg_stroke.color = p.line;
        for (w, fill) in [
            (&mut v.widgets.inactive, p.button),
            (&mut v.widgets.hovered, p.hover),
            (&mut v.widgets.active, p.active),
            (&mut v.widgets.open, p.hover),
        ] {
            w.weak_bg_fill = fill;
            w.bg_fill = fill;
        }
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, p.hover_line);
        v.widgets.inactive.fg_stroke.color = p.accent;
        // egui rasterises without ClearType, so regular weights look heavier
        // than GDI text. A gamma above 1 thins the anti-aliased edges.
        v.text_options.color_transfer_function =
            egui::epaint::FontColorTransferFunction::Gamma(1.5);
        style.visuals = v;
    });
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        let mut v = egui::Visuals::dark();
        v.hyperlink_color = p.icon;
        v.selection.bg_fill = p.accent.gamma_multiply(0.55);
        style.visuals = v;
    });
    // No cursor blink: saves a repaint (and a GPU frame) every 0.5 s while the editor has focus.
    ctx.all_styles_mut(|style| style.visuals.text_cursor.blink = false);
}

pub const OK: Color32 = Color32::from_rgb(0x2E, 0x9E, 0x5B);
pub const WARN: Color32 = Color32::from_rgb(0xD9, 0x8C, 0x1F);
pub const BAD: Color32 = Color32::from_rgb(0xD0, 0x45, 0x45);
pub const MUTED: Color32 = Color32::from_rgb(0x88, 0x88, 0x88);

/// Highlight colour for search matches in the editor.
pub fn match_bg(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(0x6B, 0x55, 0x10)
    } else {
        Color32::from_rgb(0xFF, 0xE5, 0x8F)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemes_switch_palette_and_differ() {
        let ctx = egui::Context::default();
        for scheme in [ColorScheme::Red, ColorScheme::Gray, ColorScheme::Blue] {
            setup_style(&ctx, scheme);
            assert_eq!(accent(), palette_of(scheme).accent);
            assert_eq!(icon(), palette_of(scheme).icon);
            let light = ctx.style_of(egui::Theme::Light);
            assert_eq!(
                light.visuals.selection.bg_fill,
                palette_of(scheme).selection
            );
            assert_eq!(light.visuals.panel_fill, palette_of(scheme).panel);
        }
        assert_ne!(BLUE.icon, RED.icon);
        assert_ne!(RED.icon, GRAY.icon);
    }

    #[test]
    fn scheme_is_saved_in_config() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        let s = crate::config::Settings {
            color_scheme: ColorScheme::Red,
            ..Default::default()
        };
        s.save(&p).unwrap();
        assert!(
            std::fs::read_to_string(&p)
                .unwrap()
                .contains("color_scheme = \"red\"")
        );
        assert_eq!(
            crate::config::Settings::load(&p).color_scheme,
            ColorScheme::Red
        );
    }
}
