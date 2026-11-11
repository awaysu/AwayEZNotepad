//! Modal dialogs.

use super::theme;
use crate::app::{After, AwezApp, BgMsg};
use crate::backup::{RestoreKind, RestorePreview};
use crate::config::{DeleteProtection, Language};
use crate::i18n;
use crate::legacy::{ImportKind, ImportPlan};
use crate::notes::RelPath;
use crate::sync::{Command, SyncState};
use egui::{Button, Id, Modal, RichText, Ui};

pub enum InputPurpose {
    NewNote(Option<RelPath>),
    NewFolder(Option<RelPath>),
    Rename(RelPath),
}

pub enum Dialog {
    Input {
        purpose: InputPurpose,
        title: String,
        prompt: String,
        value: String,
    },
    MoveTo {
        rel: RelPath,
        folders: Vec<RelPath>,
        /// None = root
        choice: Option<usize>,
    },
    ConfirmDelete {
        rel: RelPath,
        is_dir: bool,
        typed: String,
    },
    Unsaved {
        after: After,
    },
    DiskConflict,
    ConfirmLossyEdit,
    Message {
        title: String,
        body: String,
    },
    Restore {
        preview: RestorePreview,
        overwrite: bool,
    },
    Import {
        plan: ImportPlan,
        apply_settings: bool,
        sync_after: bool,
    },
    SignOut {
        revoke: bool,
    },
    MassDelete {
        count: usize,
        total: usize,
    },
}

fn buttons_row(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.add_space(8.0);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add);
}

impl AwezApp {
    pub(crate) fn dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let t = self.t();
        let mut keep = true;
        let resp = Modal::new(Id::new("awez_modal")).show(ctx, |ui| {
            ui.set_min_width(360.0);
            ui.set_max_width(560.0);
            match &mut dialog {
                Dialog::Input {
                    purpose,
                    title,
                    prompt,
                    value,
                } => {
                    ui.heading(title.as_str());
                    ui.label(prompt.as_str());
                    let r = ui.add(egui::TextEdit::singleline(value).desired_width(f32::INFINITY));
                    if !r.has_focus() && ui.memory(|m| m.focused().is_none()) {
                        r.request_focus();
                    }
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let mut ok = enter;
                    buttons_row(ui, |ui| {
                        ok |= ui
                            .add(Button::new(t.ok).min_size(egui::vec2(80.0, 0.0)))
                            .clicked();
                        if ui.button(t.cancel).clicked() {
                            keep = false;
                        }
                    });
                    if ok && !value.trim().is_empty() {
                        keep = false;
                        let name = value.trim().to_string();
                        match purpose {
                            InputPurpose::NewNote(dir) => {
                                match self.mgr.create_note(dir.as_ref(), &name) {
                                    Ok(rel) => {
                                        self.after_fs_op();
                                        self.load_doc(&rel);
                                        self.begin_edit();
                                        let m = t.created.to_string();
                                        self.notify(m);
                                    }
                                    Err(e) => self.error(format!("{e:#}")),
                                }
                            }
                            InputPurpose::NewFolder(dir) => {
                                match self.mgr.create_folder(dir.as_ref(), &name) {
                                    Ok(_) => {
                                        self.after_fs_op();
                                        let m = t.created.to_string();
                                        self.notify(m);
                                    }
                                    Err(e) => self.error(format!("{e:#}")),
                                }
                            }
                            InputPurpose::Rename(rel) => {
                                if self
                                    .doc
                                    .as_ref()
                                    .is_some_and(|d| d.rel.is_within(rel) && d.dirty)
                                {
                                    self.save_doc(false);
                                }
                                let name = if self.mgr.abs(rel).is_file() {
                                    crate::notes::paths::restore_txt(rel.file_name(), &name)
                                } else {
                                    name.clone()
                                };
                                match self.mgr.rename(rel, &name) {
                                    Ok(new) => {
                                        let from = rel.clone();
                                        self.follow_move(&from, &new);
                                        self.after_fs_op();
                                        let m = t.renamed.to_string();
                                        self.notify(m);
                                    }
                                    Err(e) => self.error(format!("{e:#}")),
                                }
                            }
                        }
                    }
                }
                Dialog::MoveTo {
                    rel,
                    folders,
                    choice,
                } => {
                    ui.heading(t.move_btn);
                    ui.label(RichText::new(rel.to_string()).strong());
                    ui.label(t.target_folder);
                    egui::ScrollArea::vertical()
                        .max_height(260.0)
                        .show(ui, |ui| {
                            if ui
                                .selectable_label(choice.is_none(), format!("🗀 {}", t.root_folder))
                                .clicked()
                            {
                                *choice = None;
                            }
                            for (i, f) in folders.iter().enumerate() {
                                let indent = "    ".repeat(f.depth());
                                if ui
                                    .selectable_label(
                                        *choice == Some(i),
                                        format!("{indent}🗀 {}", f.file_name()),
                                    )
                                    .on_hover_text(f.to_string())
                                    .clicked()
                                {
                                    *choice = Some(i);
                                }
                            }
                        });
                    let mut go = false;
                    buttons_row(ui, |ui| {
                        go = ui
                            .add(Button::new(t.move_btn).min_size(egui::vec2(80.0, 0.0)))
                            .clicked();
                        if ui.button(t.cancel).clicked() {
                            keep = false;
                        }
                    });
                    if go {
                        let dest = choice.map(|i| folders[i].clone());
                        if self
                            .doc
                            .as_ref()
                            .is_some_and(|d| d.rel.is_within(rel) && d.dirty)
                        {
                            self.save_doc(false);
                        }
                        match self.mgr.move_into(rel, dest.as_ref()) {
                            Ok(new) => {
                                keep = false;
                                let from = rel.clone();
                                self.follow_move(&from, &new);
                                self.after_fs_op();
                                let m = t.moved.to_string();
                                self.notify(m);
                            }
                            Err(e) => {
                                keep = false;
                                self.error(format!("{e:#}"));
                            }
                        }
                    }
                }
                Dialog::ConfirmDelete { rel, is_dir, typed } => {
                    ui.heading(t.confirm_delete);
                    ui.label(if *is_dir {
                        t.delete_folder_q
                    } else {
                        t.delete_file_q
                    });
                    ui.label(RichText::new(rel.to_string()).strong());
                    if self.settings.use_os_trash {
                        ui.label(RichText::new(t.delete_to_trash_note).small().weak());
                    }
                    let need_type = self.settings.delete_protection == DeleteProtection::TypeName;
                    if need_type {
                        ui.label(t.type_name_to_confirm);
                        ui.text_edit_singleline(typed);
                    }
                    let allowed = !need_type || typed.trim() == rel.file_name();
                    let mut go = false;
                    buttons_row(ui, |ui| {
                        go = ui
                            .add_enabled(
                                allowed,
                                Button::new(RichText::new(t.delete).color(theme::BAD)),
                            )
                            .clicked();
                        if ui.button(t.cancel).clicked() {
                            keep = false;
                        }
                    });
                    if go {
                        keep = false;
                        let rel = rel.clone();
                        self.delete_item(&rel);
                    }
                }
                Dialog::Unsaved { after } => {
                    ui.heading(t.unsaved_title);
                    if let Some(d) = &self.doc {
                        ui.label(RichText::new(d.rel.to_string()).strong());
                    }
                    ui.label(t.unsaved_body);
                    let mut choice = 0;
                    buttons_row(ui, |ui| {
                        if ui.button(t.cancel).clicked() {
                            choice = 3;
                        }
                        if ui.button(t.discard_changes).clicked() {
                            choice = 2;
                        }
                        if ui
                            .add(Button::new(RichText::new(t.save_changes).strong()))
                            .clicked()
                        {
                            choice = 1;
                        }
                    });
                    match choice {
                        1 => {
                            keep = false;
                            if self.save_doc(false) {
                                self.run_after(after.clone());
                            }
                        }
                        2 => {
                            keep = false;
                            if let Some(d) = &mut self.doc {
                                d.dirty = false;
                                d.editing = false;
                            }
                            self.run_after(after.clone());
                        }
                        3 => keep = false,
                        _ => {}
                    }
                }
                Dialog::DiskConflict => {
                    ui.heading(t.unsaved_title);
                    ui.label(t.disk_conflict_q);
                    buttons_row(ui, |ui| {
                        if ui.button(t.cancel).clicked() {
                            keep = false;
                        }
                        if ui.button(t.reload).clicked() {
                            keep = false;
                            self.cancel_edit();
                        }
                        if ui.button(t.save_as_copy).clicked() {
                            keep = false;
                            self.save_doc_as_copy();
                        }
                        if ui
                            .button(RichText::new(t.overwrite).color(theme::BAD))
                            .clicked()
                        {
                            keep = false;
                            self.save_doc(true);
                        }
                    });
                }
                Dialog::ConfirmLossyEdit => {
                    ui.heading(t.edit);
                    ui.label(t.not_utf8_warning);
                    buttons_row(ui, |ui| {
                        if ui.button(t.edit_anyway).clicked() {
                            keep = false;
                            if let Some(d) = &mut self.doc {
                                d.lossy_confirmed = true;
                            }
                            self.begin_edit();
                        }
                        if ui.button(t.cancel).clicked() {
                            keep = false;
                        }
                    });
                }
                Dialog::Message { title, body } => {
                    ui.heading(title.as_str());
                    egui::ScrollArea::vertical()
                        .max_height(300.0)
                        .show(ui, |ui| {
                            ui.label(body.as_str());
                        });
                    buttons_row(ui, |ui| {
                        if ui
                            .add(Button::new(t.ok).min_size(egui::vec2(80.0, 0.0)))
                            .clicked()
                        {
                            keep = false;
                        }
                    });
                }
                Dialog::Restore { preview, overwrite } => {
                    ui.heading(t.restore_title);
                    ui.label(
                        RichText::new(preview.zip_path.display().to_string())
                            .small()
                            .weak(),
                    );
                    let groups = [
                        (t.restore_new, RestoreKind::New),
                        (t.restore_overwrite, RestoreKind::Overwrite),
                        (t.restore_identical, RestoreKind::Identical),
                    ];
                    for (label, kind) in groups {
                        let items: Vec<_> =
                            preview.items.iter().filter(|i| i.kind == kind).collect();
                        egui::CollapsingHeader::new(format!("{label}: {}", items.len()))
                            .id_salt(label)
                            .show(ui, |ui| {
                                egui::ScrollArea::vertical()
                                    .max_height(140.0)
                                    .id_salt(label)
                                    .show(ui, |ui| {
                                        for i in items {
                                            ui.label(format!(
                                                "{} ({})",
                                                i.rel,
                                                crate::utils::human_size(i.size)
                                            ));
                                        }
                                    });
                            });
                    }
                    if !preview.rejected.is_empty() {
                        egui::CollapsingHeader::new(
                            RichText::new(format!(
                                "{}: {}",
                                t.restore_rejected,
                                preview.rejected.len()
                            ))
                            .color(theme::WARN),
                        )
                        .show(ui, |ui| {
                            for r in &preview.rejected {
                                ui.label(r);
                            }
                        });
                    }
                    ui.checkbox(overwrite, t.restore_overwrite_opt);
                    ui.label(RichText::new(t.restore_safety).small());
                    buttons_row(ui, |ui| {
                        if ui
                            .add(Button::new(RichText::new(t.restore_go).strong()))
                            .clicked()
                        {
                            keep = false;
                            let p = preview.clone();
                            let ow = *overwrite;
                            let notes = self.paths.notes_dir.clone();
                            let backups = self.paths.backups_dir.clone();
                            self.busy = Some(format!("{}…", t.restore_title));
                            self.spawn_bg(move || {
                                BgMsg::RestoreDone(
                                    crate::backup::restore_backup(&p, &notes, &backups, ow)
                                        .map_err(|e| format!("{e:#}")),
                                )
                            });
                        }
                        if ui.button(t.cancel).clicked() {
                            keep = false;
                        }
                    });
                }
                Dialog::Import {
                    plan,
                    apply_settings,
                    sync_after,
                } => {
                    ui.heading(t.import_title);
                    ui.label(
                        RichText::new(plan.source_dir.display().to_string())
                            .small()
                            .weak(),
                    );
                    for (label, kind) in [
                        (t.import_new, ImportKind::New),
                        (t.import_renamed, ImportKind::Renamed),
                        (t.import_identical, ImportKind::Identical),
                    ] {
                        let items: Vec<_> = plan.items.iter().filter(|i| i.kind == kind).collect();
                        egui::CollapsingHeader::new(format!("{label}: {}", items.len()))
                            .id_salt(label)
                            .show(ui, |ui| {
                                egui::ScrollArea::vertical()
                                    .max_height(140.0)
                                    .id_salt(label)
                                    .show(ui, |ui| {
                                        for i in items {
                                            ui.label(i.dest.to_string());
                                        }
                                    });
                            });
                    }
                    if plan.settings.is_some() {
                        ui.checkbox(apply_settings, t.import_settings_opt);
                    }
                    let signed_in = !matches!(self.sync_state(), SyncState::LocalOnly);
                    if signed_in {
                        ui.checkbox(sync_after, t.import_sync_opt);
                    }
                    ui.label(RichText::new(t.import_source_safe).small());
                    buttons_row(ui, |ui| {
                        if ui
                            .add(Button::new(RichText::new(t.import_go).strong()))
                            .clicked()
                        {
                            keep = false;
                            if *apply_settings && let Some(s) = &plan.settings {
                                if let Some(f) = s.font_size {
                                    self.settings.font_size =
                                        f.clamp(crate::config::MIN_FONT, crate::config::MAX_FONT);
                                }
                                if let Some(en) = s.english {
                                    self.settings.language =
                                        if en { Language::En } else { Language::Zh };
                                }
                                for h in s.search_history.iter().rev() {
                                    self.settings.push_search_history(h);
                                }
                                self.mark_settings_dirty();
                            }
                            let p = plan.clone();
                            let notes = self.paths.notes_dir.clone();
                            let sync = *sync_after && signed_in;
                            self.busy = Some(format!("{}…", t.import_title));
                            self.spawn_bg(move || {
                                BgMsg::ImportDone(crate::legacy::apply(&p, &notes), sync)
                            });
                        }
                        if ui.button(t.cancel).clicked() {
                            keep = false;
                        }
                    });
                }
                Dialog::SignOut { revoke } => {
                    ui.heading(t.sign_out_title);
                    ui.label(t.sign_out_body);
                    ui.checkbox(revoke, t.revoke_access);
                    buttons_row(ui, |ui| {
                        if ui
                            .button(RichText::new(t.sign_out).color(theme::BAD))
                            .clicked()
                        {
                            keep = false;
                            self.send_sync(Command::SignOut { revoke: *revoke });
                        }
                        if ui.button(t.cancel).clicked() {
                            keep = false;
                        }
                    });
                }
                Dialog::MassDelete { count, total } => {
                    ui.heading(RichText::new(t.mass_delete_title).color(theme::WARN));
                    ui.label(i18n::fmt(
                        t.mass_delete_body,
                        &[("n", count.to_string()), ("t", total.to_string())],
                    ));
                    buttons_row(ui, |ui| {
                        if ui
                            .button(RichText::new(t.allow_delete).color(theme::BAD))
                            .clicked()
                        {
                            keep = false;
                            self.send_sync(Command::ApproveMassDelete);
                        }
                        if ui.button(t.keep_paused).clicked() {
                            keep = false;
                        }
                    });
                }
            }
        });
        if resp.should_close() {
            keep = false;
        }
        if keep && self.dialog.is_none() {
            self.dialog = Some(dialog);
        }
    }

    /// Ask once per occurrence when the engine refuses a deletion wave.
    pub(crate) fn mass_delete_prompt(&mut self, _ctx: &egui::Context) {
        let (state, mass) = {
            let s = self.status.lock().unwrap();
            (s.state, s.mass_delete)
        };
        match (state, mass) {
            (SyncState::NeedsConfirmation, Some((count, total))) => {
                if !self.mass_delete_prompted && self.dialog.is_none() {
                    self.mass_delete_prompted = true;
                    self.dialog = Some(Dialog::MassDelete { count, total });
                }
            }
            _ => self.mass_delete_prompted = false,
        }
    }
}
