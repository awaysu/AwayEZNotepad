//! egui front-end. Each submodule adds `impl AwezApp` blocks for one area
//! of the window; all state lives in [`crate::app::AwezApp`].

pub mod conflicts;
pub mod dialogs;
pub mod edit_menu;
pub mod editor;
pub mod file_tree;
pub mod fonts;
pub mod icons;
pub mod search;
pub mod settings;
pub mod sync_status;
pub mod theme;
pub mod todo;
pub mod toolbar;

use crate::app::AwezApp;

impl AwezApp {
    /// Non-modal windows: settings, about, sync details, conflicts.
    pub(crate) fn windows_ui(&mut self, ctx: &egui::Context) {
        self.settings_window(ctx);
        self.about_window(ctx);
        self.sync_panel_window(ctx);
        self.conflicts_window(ctx);
    }

    fn about_window(&mut self, ctx: &egui::Context) {
        if !self.show_about {
            return;
        }
        let t = self.t();
        let mut open = true;
        egui::Window::new(t.about)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.heading(
                        egui::RichText::new(format!("AwayEZNotepad v{}", crate::APP_VERSION))
                            .color(theme::accent())
                            .strong(),
                    );
                    ui.label("by Awaysu");
                });
                ui.add_space(6.0);
                ui.label(t.about_text);
                ui.add_space(6.0);
                ui.label(egui::RichText::new(t.privacy_note).small());
                ui.separator();
                self.update_check_ui(ui);
                ui.separator();
                egui::Grid::new("about_paths")
                    .num_columns(2)
                    .show(ui, |ui| {
                        let rows = [
                            (t.notes, self.paths.notes_dir.clone()),
                            (t.backup, self.paths.backups_dir.clone()),
                            (t.settings, self.paths.config_file.clone()),
                            (t.internal_data, self.paths.internal_dir.clone()),
                        ];
                        for (label, path) in rows {
                            ui.label(label);
                            if ui
                                .link(path.display().to_string())
                                .on_hover_text(t.show_in_folder)
                                .clicked()
                            {
                                let _ = crate::utils::reveal_in_file_manager(&path);
                            }
                            ui.end_row();
                        }
                    });
                if !self.font_desc.is_empty() {
                    ui.label(
                        egui::RichText::new(format!("{}{}", t.font_in_use, self.font_desc))
                            .small()
                            .weak(),
                    );
                }
                ui.separator();
                ui.label(
                    egui::RichText::new(format!(
                        "Rust {} · egui · {} {}",
                        option_env!("CARGO_PKG_RUST_VERSION").unwrap_or(""),
                        std::env::consts::OS,
                        std::env::consts::ARCH
                    ))
                    .small()
                    .weak(),
                );
            });
        if !open {
            self.show_about = false;
        }
    }

    /// "Check for updates" button and its result (About window).
    fn update_check_ui(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let running = matches!(self.update_check, Some(None));
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!running, egui::Button::new(t.check_update))
                .on_hover_text(t.check_update_tip)
                .clicked()
            {
                self.update_check = Some(None);
                self.spawn_bg(|| crate::app::BgMsg::UpdateChecked(crate::update::check()));
            }
            match &self.update_check {
                Some(None) => {
                    ui.spinner();
                    ui.label(t.checking_update);
                }
                Some(Some(Ok(i))) if !i.newer => {
                    ui.label(
                        egui::RichText::new(format!("{} (v{})", t.up_to_date, crate::APP_VERSION))
                            .color(theme::OK),
                    );
                }
                Some(Some(Ok(i))) => {
                    ui.label(
                        egui::RichText::new(format!("{}v{}", t.new_version, i.latest))
                            .color(theme::accent())
                            .strong(),
                    );
                    if ui.link(t.go_download).clicked() {
                        let _ = open::that_detached(&i.page_url);
                    }
                }
                Some(Some(Err(e))) => {
                    ui.label(
                        egui::RichText::new(format!("{}{e}", t.update_failed)).color(theme::BAD),
                    );
                }
                None => {}
            }
        });
        if let Some(Some(Ok(i))) = &self.update_check
            && i.newer
            && !i.notes.is_empty()
        {
            egui::ScrollArea::vertical()
                .id_salt("update_notes")
                .max_height(120.0)
                .show(ui, |ui| ui.label(egui::RichText::new(&i.notes).small()));
        }
    }
}
