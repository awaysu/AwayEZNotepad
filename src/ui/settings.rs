//! Settings window, laid out like AwayTerminal's: a category list on the
//! left (selected item has an accent bar), the pages on the right made of
//! titled group boxes, and 回到預設 / 確定 / 取消 at the bottom. Changes are
//! applied only on 確定 (取消 leaves everything as it was). The page area
//! has a fixed size so the window does not jump when switching categories.

use super::icons::{self, Icon};
use super::theme;
use crate::app::AwezApp;
use crate::config::{ColorScheme, DeleteProtection, Language, Settings, StartupOpen, ThemeChoice};
use egui::{Align2, FontId, RichText, Sense, Ui, vec2};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Look,
    Editor,
    Files,
    Cloud,
    Advanced,
}

impl Page {
    const ALL: [Page; 5] = [
        Page::Look,
        Page::Editor,
        Page::Files,
        Page::Cloud,
        Page::Advanced,
    ];

    fn icon(self) -> Icon {
        match self {
            Page::Look => Icon::Theme,
            Page::Editor => Icon::Edit,
            Page::Files => Icon::Folder,
            Page::Cloud => Icon::Cloud,
            Page::Advanced => Icon::Settings,
        }
    }

    fn label(self, t: &crate::i18n::Strings) -> &'static str {
        match self {
            Page::Look => t.nav_look,
            Page::Editor => t.editor,
            Page::Files => t.nav_files,
            Page::Cloud => t.cloud_sync,
            Page::Advanced => t.advanced,
        }
    }
}

pub struct SettingsDraft {
    pub s: Settings,
    pub page: Page,
    /// The "how to get a Client ID" guide window is open.
    pub oauth_help: bool,
}

const INTERVALS: [u32; 7] = [1, 2, 5, 10, 15, 30, 60];
const NAV_W: f32 = 150.0;
const PAGE_W: f32 = 500.0;
const NAV_FONT: f32 = 16.0;
/// Preferred page height; shrunk to fit small screens (see `page_height`).
const PAGE_H: f32 = 340.0;

/// 回到預設: appearance and editor fields only. Language, the Notepad
/// folder, sync and OAuth settings are left alone (as in AwayTerminal,
/// where the button only resets the look).
pub fn reset_defaults(s: &mut Settings) {
    let d = Settings::default();
    s.theme = d.theme;
    s.color_scheme = d.color_scheme;
    s.font_size = d.font_size;
    s.tree_font_size = d.tree_font_size;
    s.word_wrap = d.word_wrap;
    s.show_line_numbers = d.show_line_numbers;
    s.startup_open = d.startup_open;
    s.delete_protection = d.delete_protection;
    s.use_os_trash = d.use_os_trash;
}

/// Page height that keeps 確定 / 取消 on screen: the title bar, separator
/// and button row take about 110px, plus some margin.
fn page_height(screen_h: f32) -> f32 {
    (screen_h - 170.0).clamp(160.0, PAGE_H)
}

/// A titled group box (AwayTerminal's `<fieldset>` + `<legend>`).
fn group(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).strong().color(theme::accent()));
            ui.add_space(4.0);
            add(ui);
        });
    ui.add_space(8.0);
}

fn grid(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui)) {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([14.0, 8.0])
        .show(ui, add);
}

fn hint(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text.into()).small().weak());
}

/// One entry of the category list.
fn nav_item(ui: &mut Ui, page: Page, label: &str, selected: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(NAV_W - 8.0, 36.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        let bg = if selected {
            v.selection.bg_fill
        } else if resp.hovered() {
            v.widgets.hovered.weak_bg_fill
        } else {
            egui::Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, 3.0, bg);
        if selected {
            let bar = egui::Rect::from_min_size(rect.min, vec2(3.0, rect.height()));
            ui.painter().rect_filled(bar, 1.0, theme::accent());
        }
        let icon_rect =
            egui::Rect::from_center_size(rect.left_center() + vec2(20.0, 0.0), vec2(16.0, 16.0));
        icons::paint_icon(ui, page.icon(), icon_rect, true);
        let color = if selected {
            theme::accent()
        } else {
            v.text_color()
        };
        let pos = rect.left_center() + vec2(36.0, 0.0);
        // Selected item drawn twice with a 0.5px offset to read as bold.
        let passes: &[f32] = if selected { &[0.0, 0.5] } else { &[0.0] };
        for dx in passes {
            ui.painter().text(
                pos + vec2(*dx, 0.0),
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(NAV_FONT),
                color,
            );
        }
    }
    resp.clicked()
}

impl AwezApp {
    pub(crate) fn open_settings(&mut self) {
        self.settings_ui = Some(SettingsDraft {
            s: self.settings.clone(),
            page: Page::Look,
            oauth_help: false,
        });
    }

    pub(crate) fn settings_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.settings_ui.take() else {
            return;
        };
        let t = self.t();
        let mut open = true;
        let mut apply = false;
        let mut close = false;
        let page_h = page_height(ctx.content_rect().height());
        egui::Window::new(format!("⚙ {}", t.settings))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .constrain(true)
            .pivot(Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        vec2(NAV_W, page_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_min_size(vec2(NAV_W, page_h));
                            ui.spacing_mut().item_spacing.y = 2.0;
                            for page in Page::ALL {
                                if nav_item(ui, page, page.label(t), draft.page == page) {
                                    draft.page = page;
                                }
                            }
                        },
                    );
                    // A plain separator would grow to the whole screen height
                    // here (the row has no height limit): draw a fixed one.
                    let (line, _) = ui.allocate_exact_size(vec2(9.0, page_h), Sense::hover());
                    ui.painter().vline(
                        line.center().x,
                        line.y_range(),
                        ui.visuals().widgets.noninteractive.bg_stroke,
                    );
                    ui.allocate_ui_with_layout(
                        vec2(PAGE_W, page_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_min_size(vec2(PAGE_W, page_h));
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .max_height(page_h)
                                .show(ui, |ui| match draft.page {
                                    Page::Look => look_page(ui, t, &mut draft.s),
                                    Page::Editor => editor_page(ui, t, &mut draft.s),
                                    Page::Files => self.files_page(ui, &mut draft.s),
                                    Page::Cloud => self.cloud_page(ui, &mut draft.s),
                                    Page::Advanced => {
                                        self.advanced_page(ui, &mut draft.s, &mut draft.oauth_help)
                                    }
                                });
                        },
                    );
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button(t.reset_defaults).clicked() {
                        reset_defaults(&mut draft.s);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(t.cancel).clicked() {
                            close = true;
                        }
                        if ui.button(t.ok).clicked() {
                            apply = true;
                            close = true;
                        }
                    });
                });
            });
        if draft.oauth_help {
            oauth_help_window(ctx, t, &mut draft.oauth_help);
        }
        if apply {
            self.apply_settings(draft.s.clone());
        }
        if open && !close {
            self.settings_ui = Some(draft);
        }
    }

    fn apply_settings(&mut self, mut new: Settings) {
        new.normalize();
        // The Notepad folder must exist (or be creatable) before switching.
        let dir = new.notes_dir.trim();
        if dir != self.settings.notes_dir.trim()
            && !dir.is_empty()
            && let Err(e) = std::fs::create_dir_all(dir)
        {
            let msg = format!("{} {dir}: {e}", self.t().notes_dir_invalid);
            self.error(msg);
            new.notes_dir = self.settings.notes_dir.clone();
        }
        let old = std::mem::replace(&mut self.settings, new);
        // Keep things changed outside the dialog meanwhile.
        self.settings.last_opened = old.last_opened.clone();
        self.settings.search_history = old.search_history.clone();
        self.settings.sync.paused = old.sync.paused;
        if self.settings.theme != old.theme {
            theme::apply_theme(&self.ctx, self.settings.theme);
        }
        if self.settings.color_scheme != old.color_scheme {
            theme::setup_style(&self.ctx, self.settings.color_scheme);
        }
        self.save_settings();
        if self.settings.notes_dir.trim() != old.notes_dir.trim() {
            self.change_notes_dir();
            let m = self.t().notes_dir_changed.to_string();
            self.notify(m);
        } else {
            self.send_sync(crate::sync::Command::UpdateSettings(self.worker_settings()));
        }
    }

    fn default_notes_dir(&self) -> std::path::PathBuf {
        self.paths.data_root.join("Notes")
    }

    fn files_page(&mut self, ui: &mut Ui, s: &mut Settings) {
        let t = self.t();
        let default_dir = self.default_notes_dir();
        group(ui, t.grp_notes_dir, |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut s.notes_dir)
                    .hint_text(default_dir.display().to_string())
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                if ui.button(t.browse).clicked() {
                    let mut dlg = rfd::FileDialog::new();
                    let cur = if s.notes_dir.trim().is_empty() {
                        default_dir.clone()
                    } else {
                        s.notes_dir.trim().into()
                    };
                    if cur.is_dir() {
                        dlg = dlg.set_directory(&cur);
                    }
                    if let Some(dir) = dlg.pick_folder() {
                        s.notes_dir = dir.display().to_string();
                    }
                }
                if ui
                    .add_enabled(
                        !s.notes_dir.trim().is_empty(),
                        egui::Button::new(t.default_location),
                    )
                    .clicked()
                {
                    s.notes_dir.clear();
                }
                if ui.button(t.open_folder).clicked() {
                    let p = if s.notes_dir.trim().is_empty() {
                        default_dir.clone()
                    } else {
                        s.notes_dir.trim().into()
                    };
                    let _ = open::that_detached(p);
                }
            });
            hint(ui, format!("{}{}", t.default_is, default_dir.display()));
            hint(ui, t.notes_dir_hint);
        });
        group(ui, t.grp_delete, |ui| {
            ui.radio_value(
                &mut s.delete_protection,
                DeleteProtection::Confirm,
                t.dp_confirm,
            );
            ui.radio_value(
                &mut s.delete_protection,
                DeleteProtection::TypeName,
                t.dp_type,
            );
            ui.radio_value(&mut s.delete_protection, DeleteProtection::None, t.dp_none);
            ui.checkbox(&mut s.use_os_trash, t.use_os_trash);
        });
        group(ui, t.grp_data, |ui| {
            for p in [&self.paths.data_root, &self.paths.config_file] {
                if ui.link(p.display().to_string()).clicked() {
                    let _ = crate::utils::reveal_in_file_manager(p);
                }
            }
        });
    }

    fn cloud_page(&mut self, ui: &mut Ui, s: &mut Settings) {
        let t = self.t();
        let st = self.status.lock().unwrap().clone();
        let (label, color) = super::sync_status::state_label(t, st.state);
        group(ui, t.grp_account, |ui| {
            hint(ui, t.sync_disabled_hint);
            if !st.oauth_configured {
                ui.label(RichText::new(t.not_configured).color(theme::WARN));
            }
            grid(ui, "cloud_account", |ui| {
                ui.label(t.provider);
                ui.label(RichText::new("Google Drive").strong());
                ui.end_row();
                ui.label(format!("{}:", t.account));
                ui.horizontal_wrapped(|ui| {
                    if let Some(a) = st.account.clone().filter(|a| !a.is_empty()) {
                        ui.label(a);
                    }
                    self.sync_buttons(ui, st.state, st.oauth_configured);
                });
                ui.end_row();
                ui.label(t.status);
                ui.label(RichText::new(label).color(color));
                ui.end_row();
            });
            if !st.keyring_available {
                ui.label(RichText::new(t.keyring_missing).small().color(theme::WARN));
            }
        });
        group(ui, t.grp_sync_options, |ui| {
            grid(ui, "cloud_options", |ui| {
                ui.label(format!("{}:", t.auto_sync));
                ui.checkbox(&mut s.sync.auto_sync, t.enable);
                ui.end_row();
                ui.label(t.sync_interval);
                egui::ComboBox::from_id_salt("interval")
                    .selected_text(format!("{} {}", s.sync.interval_minutes, t.minutes))
                    .show_ui(ui, |ui| {
                        for m in INTERVALS {
                            ui.selectable_value(
                                &mut s.sync.interval_minutes,
                                m,
                                format!("{m} {}", t.minutes),
                            );
                        }
                    });
                ui.end_row();
                ui.label(t.conflict_policy);
                ui.label(t.keep_both_copies);
                ui.end_row();
            });
            ui.label(t.device_name);
            ui.add(
                egui::TextEdit::singleline(&mut s.sync.device_name)
                    .hint_text(crate::utils::default_device_name())
                    .desired_width(f32::INFINITY),
            );
        });
        hint(ui, t.privacy_note);
    }

    fn advanced_page(&mut self, ui: &mut Ui, s: &mut Settings, help: &mut bool) {
        let t = self.t();
        group(ui, t.grp_oauth, |ui| {
            if ui.button(format!("❓ {}", t.oauth_help)).clicked() {
                *help = true;
            }
            ui.add_space(2.0);
            ui.label(t.oauth_client);
            ui.add(
                egui::TextEdit::singleline(&mut s.google.client_id).desired_width(f32::INFINITY),
            );
            ui.label(t.oauth_secret);
            ui.add(
                egui::TextEdit::singleline(&mut s.google.client_secret)
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(4.0);
            hint(ui, t.scope_note);
        });
        group(ui, t.grp_other, |ui| {
            if ui.button(t.open_trash).clicked() {
                let p = self.paths.app_trash();
                let _ = std::fs::create_dir_all(&p);
                let _ = open::that_detached(p);
            }
        });
    }
}

fn look_page(ui: &mut Ui, t: &crate::i18n::Strings, s: &mut Settings) {
    group(ui, t.grp_language, |ui| {
        ui.horizontal(|ui| {
            ui.radio_value(&mut s.language, Language::Zh, "繁體中文");
            ui.radio_value(&mut s.language, Language::En, "English");
        });
    });
    group(ui, t.grp_appearance, |ui| {
        grid(ui, "look", |ui| {
            ui.label(t.theme);
            ui.horizontal(|ui| {
                ui.radio_value(&mut s.theme, ThemeChoice::System, t.theme_system);
                ui.radio_value(&mut s.theme, ThemeChoice::Light, t.theme_light);
                ui.radio_value(&mut s.theme, ThemeChoice::Dark, t.theme_dark);
            });
            ui.end_row();
            ui.label(t.color_scheme);
            ui.horizontal(|ui| {
                for (scheme, label) in [
                    (ColorScheme::Blue, t.scheme_blue),
                    (ColorScheme::Red, t.scheme_red),
                    (ColorScheme::Gray, t.scheme_gray),
                ] {
                    ui.radio_value(
                        &mut s.color_scheme,
                        scheme,
                        RichText::new(label).color(theme::palette_of(scheme).accent),
                    );
                }
            });
            ui.end_row();
        });
    });
}

fn editor_page(ui: &mut Ui, t: &crate::i18n::Strings, s: &mut Settings) {
    group(ui, t.grp_display, |ui| {
        grid(ui, "editor", |ui| {
            ui.label(t.font_size);
            ui.add(
                egui::Slider::new(
                    &mut s.font_size,
                    crate::config::MIN_FONT..=crate::config::MAX_FONT,
                )
                .step_by(1.0),
            );
            ui.end_row();
            ui.label(t.tree_font_size);
            ui.add(
                egui::Slider::new(
                    &mut s.tree_font_size,
                    crate::config::MIN_TREE_FONT..=crate::config::MAX_TREE_FONT,
                )
                .step_by(1.0),
            );
            ui.end_row();
        });
        ui.checkbox(&mut s.word_wrap, t.wrap);
        ui.checkbox(&mut s.show_line_numbers, t.line_numbers);
    });
    group(ui, t.grp_startup, |ui| {
        ui.label(t.startup);
        ui.radio_value(&mut s.startup_open, StartupOpen::Todo, t.startup_todo);
        ui.radio_value(&mut s.startup_open, StartupOpen::LastNote, t.startup_last);
    });
}

/// Step-by-step guide to creating a Desktop OAuth client in Google Cloud.
fn oauth_help_window(ctx: &egui::Context, t: &crate::i18n::Strings, shown: &mut bool) {
    let mut close = false;
    let max_h = (ctx.content_rect().height() - 160.0).max(200.0);
    egui::Window::new(t.oauth_help_title)
        .open(shown)
        .collapsible(false)
        .resizable(false)
        .default_width(560.0)
        .pivot(Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .max_height(max_h)
                .show(ui, |ui| {
                    ui.set_width(540.0);
                    ui.add(egui::Label::new(t.oauth_help_body).selectable(true).wrap());
                });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(t.open_console).clicked() {
                    let _ =
                        open::that_detached("https://console.cloud.google.com/apis/credentials");
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(t.close).clicked() {
                        close = true;
                    }
                });
            });
        });
    if close {
        *shown = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_fits_small_screens() {
        assert_eq!(page_height(1080.0), PAGE_H);
        assert!(page_height(600.0) + 170.0 <= 600.0);
        assert_eq!(page_height(100.0), 160.0);
    }

    #[test]
    fn reset_defaults_keeps_folder_language_and_sync() {
        let mut s = Settings {
            language: Language::En,
            color_scheme: ColorScheme::Red,
            theme: ThemeChoice::Dark,
            word_wrap: !Settings::default().word_wrap,
            notes_dir: r"D:\MyNotes".into(),
            ..Default::default()
        };
        s.sync.interval_minutes = 30;
        s.google.client_id = "id".into();
        reset_defaults(&mut s);
        let d = Settings::default();
        assert_eq!(s.color_scheme, d.color_scheme);
        assert_eq!(s.theme, d.theme);
        assert_eq!(s.word_wrap, d.word_wrap);
        assert_eq!(s.language, Language::En);
        assert_eq!(s.notes_dir, r"D:\MyNotes");
        assert_eq!(s.sync.interval_minutes, 30);
        assert_eq!(s.google.client_id, "id");
    }

    #[test]
    fn custom_notes_dir_is_used_and_saved() {
        let dir = tempfile::tempdir().unwrap();
        let notes = dir.path().join("Notepad");
        let s = Settings {
            notes_dir: notes.display().to_string(),
            ..Default::default()
        };
        let cfg = dir.path().join("config.toml");
        s.save(&cfg).unwrap();
        let loaded = Settings::load(&cfg);
        assert_eq!(loaded.notes_dir, notes.display().to_string());
        let mut paths = crate::config::AppPaths::with_roots(cfg.clone(), dir.path().join("data"));
        paths.apply_settings(&loaded);
        assert_eq!(paths.notes_dir, notes);
        paths.apply_settings(&Settings::default());
        assert_eq!(paths.notes_dir, dir.path().join("data").join("Notes"));
    }
}
