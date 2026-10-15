//! Sync status chip (top-right) and the details panel.

use super::dialogs::Dialog;
use super::icons::{Icon, icon_label};
use super::theme;
use crate::app::AwezApp;
use crate::i18n::Strings;
use crate::sync::{Command, SyncState};
use egui::{Button, Color32, RichText, Ui};

pub fn state_label(t: &Strings, s: SyncState) -> (&'static str, Color32) {
    match s {
        SyncState::LocalOnly => (t.st_local_only, theme::MUTED),
        SyncState::SigningIn => (t.st_signing_in, theme::accent()),
        SyncState::Connected => (t.st_connected, theme::accent()),
        SyncState::Syncing => (t.st_syncing, theme::accent()),
        SyncState::Synced => (t.st_synced, theme::OK),
        SyncState::Offline => (t.st_offline, theme::MUTED),
        SyncState::Paused => (t.st_paused, theme::WARN),
        SyncState::Conflict => (t.st_conflict, theme::WARN),
        SyncState::AuthRequired => (t.st_auth_required, theme::BAD),
        SyncState::Error => (t.st_error, theme::BAD),
        SyncState::NeedsConfirmation => (t.st_needs_confirm, theme::WARN),
    }
}

impl AwezApp {
    pub(crate) fn sync_chip_ui(&mut self, ui: &mut Ui) {
        let t = self.t();
        let (state, pending) = {
            let s = self.status.lock().unwrap();
            (s.state, s.pending)
        };
        let (label, color) = state_label(t, state);
        let icon = match state {
            SyncState::LocalOnly => Icon::Computer,
            SyncState::Conflict
            | SyncState::NeedsConfirmation
            | SyncState::AuthRequired
            | SyncState::Error => Icon::Warning,
            _ => Icon::Cloud,
        };
        let mut text = label.to_string();
        if pending > 0
            && matches!(
                state,
                SyncState::Offline | SyncState::Error | SyncState::Paused
            )
        {
            text.push_str(&format!(" ({pending})"));
        }
        if matches!(state, SyncState::Syncing | SyncState::SigningIn) {
            text = format!("⟳ {text}");
        }
        let r = ui
            .add(
                Button::new(icon_label(icon, 18.0, &text, color, true))
                    .min_size(egui::vec2(0.0, 36.0))
                    .corner_radius(6.0),
            )
            .on_hover_text(t.sync);
        if r.clicked() {
            self.show_sync_panel = !self.show_sync_panel;
        }
    }

    pub(crate) fn sync_panel_window(&mut self, ctx: &egui::Context) {
        if !self.show_sync_panel {
            return;
        }
        let t = self.t();
        let st = self.status.lock().unwrap().clone();
        let mut open = true;
        egui::Window::new(format!("☁ {}", t.cloud_sync))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::RIGHT_TOP, [-10.0, 56.0])
            .default_width(380.0)
            .show(ctx, |ui| {
                let (label, color) = state_label(t, st.state);
                egui::Grid::new("sync_grid")
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        ui.label(t.status);
                        ui.label(RichText::new(label).color(color).strong());
                        ui.end_row();
                        ui.label(t.account);
                        ui.label(
                            st.account
                                .clone()
                                .filter(|a| !a.is_empty())
                                .unwrap_or_else(|| "—".into()),
                        );
                        ui.end_row();
                        ui.label(t.last_sync);
                        ui.label(
                            st.last_success
                                .as_deref()
                                .map(crate::utils::display_time)
                                .unwrap_or_else(|| t.never.into()),
                        );
                        ui.end_row();
                        ui.label(t.pending_files);
                        ui.label(st.pending.to_string());
                        ui.end_row();
                        ui.label(t.conflict_files);
                        ui.horizontal(|ui| {
                            ui.label(st.conflicts.len().to_string());
                            if ui.small_button(t.conflict_center).clicked() {
                                self.open_conflicts();
                            }
                        });
                        ui.end_row();
                        if let Some(e) = &st.last_error {
                            ui.label(t.recent_error);
                            ui.label(RichText::new(e).color(theme::BAD));
                            ui.end_row();
                        }
                    });
                ui.separator();
                if !st.oauth_configured {
                    ui.label(RichText::new(t.not_configured).color(theme::WARN));
                }
                if st.state == SyncState::SigningIn {
                    ui.label(t.sign_in_browser);
                }
                ui.horizontal_wrapped(|ui| self.sync_buttons(ui, st.state, st.oauth_configured));
                if !st.keyring_available {
                    ui.label(RichText::new(t.keyring_missing).small().color(theme::WARN));
                }
                if !st.log.is_empty() {
                    egui::CollapsingHeader::new(t.sync_log).show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(180.0)
                            .show(ui, |ui| {
                                for (at, level, msg) in st.log.iter().take(50) {
                                    let c = match level.as_str() {
                                        "error" => theme::BAD,
                                        "warn" => theme::WARN,
                                        _ => ui.visuals().text_color(),
                                    };
                                    ui.label(
                                        RichText::new(format!(
                                            "{}  {msg}",
                                            crate::utils::display_time(at)
                                        ))
                                        .small()
                                        .color(c),
                                    );
                                }
                            });
                    });
                }
                ui.add_space(4.0);
                ui.label(RichText::new(t.privacy_note).small().weak());
            });
        if !open {
            self.show_sync_panel = false;
        }
    }

    /// Sign in / Sync now / Pause / Sign out buttons (shared with Settings).
    pub(crate) fn sync_buttons(&mut self, ui: &mut Ui, state: SyncState, configured: bool) {
        let t = self.t();
        match state {
            SyncState::LocalOnly => {
                if ui
                    .add_enabled(
                        configured,
                        Button::new(RichText::new(format!("G  {}", t.sign_in)).strong()),
                    )
                    .clicked()
                {
                    self.send_sync(Command::SignIn);
                }
            }
            SyncState::SigningIn => {
                if ui.button(t.cancel_sign_in).clicked() {
                    self.send_sync(Command::CancelSignIn);
                }
            }
            _ => {
                let paused = self.settings.sync.paused;
                if ui
                    .add_enabled(
                        !paused && state != SyncState::Syncing,
                        Button::new(format!("⟳ {}", t.sync_now)),
                    )
                    .clicked()
                {
                    self.send_sync(Command::SyncNow);
                }
                let pause_label = if paused { t.resume } else { t.pause };
                if ui.button(pause_label).clicked() {
                    self.settings.sync.paused = !paused;
                    self.mark_settings_dirty();
                    self.send_sync(Command::SetPaused(!paused));
                }
                if state == SyncState::AuthRequired
                    || state == SyncState::Synced
                    || state == SyncState::Connected
                {
                    let label = if state == SyncState::AuthRequired {
                        t.sign_in
                    } else {
                        t.switch_account
                    };
                    if ui.button(label).clicked() {
                        self.send_sync(Command::SignIn);
                    }
                }
                if ui.button(t.sign_out).clicked() {
                    self.dialog = Some(Dialog::SignOut { revoke: false });
                }
            }
        }
    }
}
