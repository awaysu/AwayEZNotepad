//! Top toolbar (the C# icon bar, same icons and layout) and bottom status bar.

use super::icons::{Glyph, Icon, TOOL_BUTTON_H, tool_button};
use super::theme;
use crate::app::{AwezApp, BgMsg};
use crate::config::{ColorScheme, Language, ThemeChoice};
use egui::{Align, Layout, RichText, Ui};

impl AwezApp {
    pub(crate) fn toolbar_ui(&mut self, ui: &mut Ui) {
        // One row of buttons, never wrapped: on a narrow window the row
        // scrolls sideways (mouse wheel) instead. The sync chip keeps a fixed
        // slot on the right.
        const CHIP_W: f32 = 170.0;
        ui.horizontal_top(|ui| {
            let w = (ui.available_width() - CHIP_W).max(200.0);
            ui.allocate_ui_with_layout(
                egui::vec2(w, TOOL_BUTTON_H),
                Layout::left_to_right(Align::Min),
                |ui| {
                    egui::ScrollArea::horizontal()
                        .min_scrolled_height(TOOL_BUTTON_H)
                        .id_salt("toolbar_scroll")
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 1.0;
                                self.toolbar_buttons(ui)
                            });
                        });
                },
            );
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), TOOL_BUTTON_H),
                Layout::right_to_left(Align::Center),
                |ui| self.sync_chip_ui(ui),
            );
        });
    }

    fn toolbar_buttons(&mut self, ui: &mut Ui) {
        let t = self.t();
        let has_doc = self.doc.is_some();
        let editing = self.doc.as_ref().is_some_and(|d| d.editing);
        let tb = |ui: &mut Ui, g: Glyph, label: &str, enabled: bool, tip: &str| {
            let r = tool_button(ui, g, label, enabled, false);
            if tip.is_empty() {
                r
            } else {
                r.on_hover_text(tip)
            }
        };

        if tb(
            ui,
            Glyph::Icon(Icon::Explorer),
            t.explorer,
            true,
            t.explorer_tip,
        )
        .clicked()
        {
            let _ = open::that_detached(&self.paths.notes_dir);
        }
        if tb(ui, Glyph::Icon(Icon::Refresh), t.refresh, true, "F5").clicked() {
            self.refresh_tree();
            self.check_open_doc_on_disk();
        }
        if tb(ui, Glyph::Icon(Icon::New), t.new_note, true, "Ctrl+N").clicked() {
            self.on_new_note_clicked(None);
        }
        if tb(ui, Glyph::Icon(Icon::NewFolder), t.new_folder, true, "").clicked() {
            self.prompt_new_folder(None);
        }
        ui.separator();
        if tb(
            ui,
            Glyph::Icon(Icon::Edit),
            t.edit,
            has_doc && !editing,
            "Ctrl+E",
        )
        .clicked()
        {
            self.begin_edit();
        }
        if tb(ui, Glyph::Icon(Icon::Save), t.save, editing, "Ctrl+S").clicked() {
            self.save_doc(false);
        }
        if tb(ui, Glyph::Icon(Icon::Cancel), t.cancel, editing, "").clicked() {
            self.cancel_edit();
        }
        if tb(
            ui,
            Glyph::Icon(Icon::Dash),
            "----",
            editing,
            t.line_dash_tip,
        )
        .clicked()
        {
            self.editor.insert = Some("--------------------------------");
        }
        if tb(ui, Glyph::Text("═"), "====", editing, t.line_eq_tip).clicked() {
            self.editor.insert = Some("================================");
        }
        ui.separator();
        // Copy the editor's selection. The toolbar is drawn before the
        // editor, so the stored selection is still intact when this is clicked.
        let editor_id = egui::Id::new(super::editor::EDITOR_ID);
        let sel = super::edit_menu::selection(ui.ctx(), editor_id);
        if tb(
            ui,
            Glyph::Icon(Icon::Copy),
            t.copy,
            has_doc && sel.start < sel.end,
            t.copy_tip,
        )
        .clicked()
            && let Some(d) = &mut self.doc
        {
            super::edit_menu::apply(
                ui.ctx(),
                super::edit_menu::EditAction::Copy,
                &mut d.text,
                sel.clone(),
                false,
            );
            // The click takes focus from the editor, and egui collapses the
            // selection of an unfocused TextEdit; put both back.
            self.editor.restore_select = Some(sel);
            self.notify(t.copied);
        }
        if tb(ui, Glyph::Text("A▲"), t.zoom_in, true, "Ctrl +").clicked() {
            self.zoom(2.0);
        }
        if tb(ui, Glyph::Text("A▼"), t.zoom_out, true, "Ctrl -").clicked() {
            self.zoom(-2.0);
        }
        let wrap = tool_button(
            ui,
            Glyph::Icon(Icon::Wrap),
            t.wrap,
            true,
            self.settings.word_wrap,
        );
        if wrap.clicked() {
            self.settings.word_wrap = !self.settings.word_wrap;
            self.mark_settings_dirty();
        }
        ui.separator();
        // Same as the C# button: one click makes a backup.
        if tb(ui, Glyph::Icon(Icon::Backup), t.backup, true, t.backup_now).clicked() {
            self.start_backup();
        }
        let restore = tb(ui, Glyph::Icon(Icon::Restore), t.restore_short, true, "");
        egui::Popup::menu(&restore).show(|ui| {
            if ui.button(t.restore).clicked() {
                ui.close();
                self.pick_restore();
            }
            if ui.button(t.import_legacy).clicked() {
                ui.close();
                self.pick_legacy_import();
            }
            ui.separator();
            if ui.button(t.open_backups).clicked() {
                ui.close();
                let _ = open::that_detached(&self.paths.backups_dir);
            }
        });
        let n_conflicts = self.status.lock().unwrap().conflicts.len();
        if n_conflicts > 0
            && tb(
                ui,
                Glyph::Icon(Icon::Warning),
                &format!("{} ({n_conflicts})", t.conflicts),
                true,
                "",
            )
            .clicked()
        {
            self.open_conflicts();
        }
        if tb(ui, Glyph::Icon(Icon::Language), t.language_toggle, true, "").clicked() {
            self.settings.language = match self.settings.language {
                Language::Zh => Language::En,
                Language::En => Language::Zh,
            };
            self.mark_settings_dirty();
            // Sync messages follow the UI language.
            self.send_sync(crate::sync::Command::UpdateSettings(self.worker_settings()));
        }
        let theme_tip = match self.settings.theme {
            ThemeChoice::System => t.theme_system,
            ThemeChoice::Light => t.theme_light,
            ThemeChoice::Dark => t.theme_dark,
        };
        // Theme menu: colour scheme (light blue / light red / light grey)
        // and light / dark / system.
        let theme_btn = tb(ui, Glyph::Icon(Icon::Theme), t.theme, true, theme_tip);
        egui::Popup::menu(&theme_btn).show(|ui| {
            ui.label(RichText::new(t.color_scheme).strong());
            for (scheme, label) in [
                (ColorScheme::Blue, t.scheme_blue),
                (ColorScheme::Red, t.scheme_red),
                (ColorScheme::Gray, t.scheme_gray),
            ] {
                let swatch = RichText::new("■ ").color(theme::palette_of(scheme).icon);
                let mut job = egui::text::LayoutJob::default();
                swatch.append_to(
                    &mut job,
                    ui.style(),
                    egui::FontSelection::Default,
                    egui::Align::Center,
                );
                RichText::new(label).append_to(
                    &mut job,
                    ui.style(),
                    egui::FontSelection::Default,
                    egui::Align::Center,
                );
                if ui
                    .add(egui::Button::selectable(
                        self.settings.color_scheme == scheme,
                        job,
                    ))
                    .clicked()
                {
                    self.set_color_scheme(scheme);
                    ui.close();
                }
            }
            ui.separator();
            for (choice, label) in [
                (ThemeChoice::Light, t.theme_light),
                (ThemeChoice::Dark, t.theme_dark),
                (ThemeChoice::System, t.theme_system),
            ] {
                if ui
                    .selectable_label(self.settings.theme == choice, label)
                    .clicked()
                {
                    self.settings.theme = choice;
                    theme::apply_theme(&self.ctx, choice);
                    self.mark_settings_dirty();
                    ui.close();
                }
            }
        });
        if tb(ui, Glyph::Icon(Icon::Settings), t.settings, true, "").clicked() {
            self.open_settings();
        }
        if tb(ui, Glyph::Icon(Icon::About), t.about, true, "").clicked() {
            self.show_about = true;
        }
    }

    pub(crate) fn status_bar_ui(&mut self, ui: &mut Ui) {
        let t = self.t();
        ui.horizontal(|ui| {
            let now = ui.input(|i| i.time);
            if let Some(b) = &self.busy {
                ui.spinner();
                ui.label(b);
            } else if let Some((msg, at)) = &self.toast
                && now - at < 3.0
            {
                ui.label(RichText::new(msg).color(theme::accent()));
            } else {
                ui.label(RichText::new(t.ready).weak());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(format!("{:.0}px", self.settings.font_size)).weak());
                if let Some(d) = &self.doc {
                    ui.separator();
                    let mode = if d.editing { t.editing } else { t.read_only };
                    ui.label(RichText::new(mode).color(if d.editing {
                        theme::OK
                    } else {
                        theme::MUTED
                    }));
                    ui.separator();
                    ui.label(if d.lossy {
                        RichText::new("≠UTF-8").color(theme::WARN)
                    } else if d.had_bom {
                        RichText::new("UTF-8 BOM").weak()
                    } else {
                        RichText::new("UTF-8").weak()
                    });
                    ui.separator();
                    ui.label(format!("{} {}", d.text.chars().count(), t.chars));
                    ui.separator();
                    ui.label(format!(
                        "{} {}, {} {}",
                        t.line, self.editor.line, t.col, self.editor.col
                    ));
                }
            });
        });
    }

    pub(crate) fn start_backup(&mut self) {
        self.busy = Some(format!("{}…", self.t().backup));
        let notes = self.paths.notes_dir.clone();
        let backups = self.paths.backups_dir.clone();
        self.spawn_bg(move || {
            BgMsg::BackupDone(
                crate::backup::create_backup(&notes, &backups).map_err(|e| format!("{e:#}")),
            )
        });
    }

    pub(crate) fn pick_restore(&mut self) {
        let Some(zip) = rfd::FileDialog::new()
            .set_title(self.t().restore_title)
            .add_filter("ZIP", &["zip"])
            .set_directory(&self.paths.backups_dir)
            .pick_file()
        else {
            return;
        };
        self.busy = Some(format!("{}…", self.t().restore_title));
        let notes = self.paths.notes_dir.clone();
        self.spawn_bg(move || {
            BgMsg::RestorePreview(
                crate::backup::inspect_backup(&zip, &notes).map_err(|e| format!("{e:#}")),
            )
        });
    }

    pub(crate) fn pick_legacy_import(&mut self) {
        let Some(dir) = rfd::FileDialog::new()
            .set_title(self.t().import_pick)
            .pick_folder()
        else {
            return;
        };
        self.busy = Some(format!("{}…", self.t().import_title));
        let notes = self.paths.notes_dir.clone();
        self.spawn_bg(move || {
            BgMsg::ImportPlan(crate::legacy::scan(&dir, &notes).map_err(|e| format!("{e:#}")))
        });
    }

    pub(crate) fn set_color_scheme(&mut self, scheme: ColorScheme) {
        self.settings.color_scheme = scheme;
        theme::setup_style(&self.ctx, scheme);
        self.mark_settings_dirty();
    }
}
