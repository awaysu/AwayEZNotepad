//! Conflict center: compare the conflict copy with the original and keep
//! one side, both, or a manual merge. Nothing is deleted until the user
//! picks; discarded versions go to the recycle bin.

use super::theme;
use crate::app::{AwezApp, BgMsg};
use crate::notes::RelPath;
use crate::sync::Command;
use crate::sync::conflict::{ConflictCopy, DiffTag, diff_lines, merge_template};
use egui::RichText;

#[derive(Default)]
pub struct ConflictsUi {
    pub copies: Vec<ConflictCopy>,
    pub loading: bool,
    pub selected: Option<usize>,
    /// (original text, copy text) of the selected item
    pub texts: Option<(String, String)>,
    pub merge: Option<String>,
}

enum Resolve {
    KeepMine,
    KeepOther,
    KeepBoth,
    SaveMerge(String),
}

impl AwezApp {
    pub(crate) fn open_conflicts(&mut self) {
        self.conflicts_ui = Some(ConflictsUi {
            loading: true,
            ..Default::default()
        });
        let root = self.paths.notes_dir.clone();
        self.spawn_bg(move || {
            BgMsg::ConflictCopies(crate::sync::conflict::scan_conflict_copies(&root))
        });
    }

    pub(crate) fn conflicts_window(&mut self, ctx: &egui::Context) {
        let Some(mut cu) = self.conflicts_ui.take() else {
            return;
        };
        let t = self.t();
        let records = self.status.lock().unwrap().conflicts.clone();
        let mut open = true;
        let mut action: Option<(usize, Resolve)> = None;
        let mut dismiss: Option<i64> = None;
        egui::Window::new(format!("⚠ {}", t.conflict_center))
            .open(&mut open)
            .default_size([820.0, 520.0])
            .show(ctx, |ui| {
                if cu.loading {
                    ui.spinner();
                    return;
                }
                let notices: Vec<_> = records.iter().filter(|r| r.copy_path.is_none()).collect();
                if cu.copies.is_empty() && notices.is_empty() {
                    ui.label(t.no_conflicts);
                    return;
                }
                if !notices.is_empty() {
                    egui::CollapsingHeader::new(format!("{} ({})", t.notices, notices.len()))
                        .default_open(true)
                        .show(ui, |ui| {
                            for r in notices {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(RichText::new(&r.path).strong());
                                    ui.label(r.detail.clone().unwrap_or_default());
                                    ui.label(
                                        RichText::new(crate::utils::display_time(&r.created_at))
                                            .small()
                                            .weak(),
                                    );
                                    if ui.small_button(t.dismiss).clicked() {
                                        dismiss = Some(r.id);
                                    }
                                });
                            }
                        });
                    ui.separator();
                }
                ui.columns(2, |cols| {
                    let ui = &mut cols[0];
                    egui::ScrollArea::vertical()
                        .id_salt("conf_list")
                        .show(ui, |ui| {
                            for (i, c) in cu.copies.iter().enumerate() {
                                let label = format!("⚠ {}", c.copy);
                                if ui.selectable_label(cu.selected == Some(i), label).clicked() {
                                    cu.selected = Some(i);
                                    cu.merge = None;
                                    let orig = c
                                        .original
                                        .as_ref()
                                        .and_then(|o| self.mgr.read(o).ok())
                                        .map(|f| f.text)
                                        .unwrap_or_default();
                                    let copy =
                                        self.mgr.read(&c.copy).map(|f| f.text).unwrap_or_default();
                                    cu.texts = Some((orig, copy));
                                }
                            }
                        });
                    let ui = &mut cols[1];
                    if let (Some(i), Some((orig, copy))) = (cu.selected, cu.texts.as_ref()) {
                        let c = &cu.copies[i];
                        match &c.original {
                            Some(o) => ui.label(format!("{}: {o}", t.this_device)),
                            None => ui.label(RichText::new(t.original_missing).color(theme::WARN)),
                        };
                        ui.label(format!("{}: {}", t.other_version, c.copy));
                        if let Some(m) = &mut cu.merge {
                            egui::ScrollArea::vertical()
                                .id_salt("merge")
                                .max_height(320.0)
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::TextEdit::multiline(m)
                                            .code_editor()
                                            .desired_width(f32::INFINITY),
                                    );
                                });
                            let mut cancel_merge = false;
                            ui.horizontal(|ui| {
                                if ui.button(t.save_merge).clicked() {
                                    action = Some((i, Resolve::SaveMerge(m.clone())));
                                }
                                if ui.button(t.cancel).clicked() {
                                    cancel_merge = true;
                                }
                            });
                            if cancel_merge {
                                cu.merge = None;
                            }
                        } else {
                            egui::ScrollArea::both()
                                .id_salt("diff")
                                .max_height(320.0)
                                .show(ui, |ui| {
                                    for (tag, line) in diff_lines(orig, copy) {
                                        let (prefix, color) = match tag {
                                            DiffTag::Same => ("  ", ui.visuals().weak_text_color()),
                                            DiffTag::Removed => ("- ", theme::BAD),
                                            DiffTag::Added => ("+ ", theme::OK),
                                        };
                                        ui.label(
                                            RichText::new(format!("{prefix}{line}"))
                                                .monospace()
                                                .color(color),
                                        );
                                    }
                                });
                            ui.label(
                                RichText::new(format!(
                                    "- {}   + {}",
                                    t.this_device, t.other_version
                                ))
                                .small()
                                .weak(),
                            );
                            ui.horizontal_wrapped(|ui| {
                                if ui.button(t.use_mine).clicked() {
                                    action = Some((i, Resolve::KeepMine));
                                }
                                if ui.button(t.use_other).clicked() {
                                    action = Some((i, Resolve::KeepOther));
                                }
                                if ui.button(t.keep_both).clicked() {
                                    action = Some((i, Resolve::KeepBoth));
                                }
                                if c.original.is_some() && ui.button(t.manual_merge).clicked() {
                                    cu.merge = Some(merge_template(
                                        orig,
                                        copy,
                                        t.this_device,
                                        t.other_version,
                                    ));
                                }
                            });
                        }
                    }
                });
            });
        if let Some(id) = dismiss {
            self.send_sync(Command::ResolveConflict(id));
        }
        if let Some((i, how)) = action {
            let c = cu.copies[i].clone();
            if self.resolve_conflict(&c, how) {
                cu.copies.remove(i);
                cu.selected = None;
                cu.texts = None;
                cu.merge = None;
            }
        }
        if open {
            self.conflicts_ui = Some(cu);
        }
    }

    fn resolve_conflict(&mut self, c: &ConflictCopy, how: Resolve) -> bool {
        // Never fight with unsaved edits of the same note.
        if let (Some(o), Some(d)) = (&c.original, &self.doc)
            && (&d.rel == o || d.rel == c.copy)
            && d.dirty
        {
            let m = self.t().unsaved_body.to_string();
            self.error(m);
            return false;
        }
        let trash = self.settings.use_os_trash;
        let result: anyhow::Result<()> = (|| {
            match how {
                Resolve::KeepMine => self.mgr.delete(&c.copy, trash)?,
                Resolve::KeepOther => match &c.original {
                    Some(o) => {
                        let tf = self.mgr.read(&c.copy)?;
                        let orig = self.mgr.read(o)?;
                        // Keep the replaced version recoverable too.
                        self.mgr.save(o, &tf.text, orig.had_bom)?;
                        self.mgr.delete(&c.copy, trash)?;
                    }
                    None => {
                        let name = crate::sync::conflict::original_name(c.copy.file_name())
                            .unwrap_or_else(|| c.copy.file_name().to_string());
                        self.mgr.rename(&c.copy, &name)?;
                    }
                },
                Resolve::KeepBoth => {}
                Resolve::SaveMerge(text) => {
                    let o = c
                        .original
                        .clone()
                        .ok_or_else(|| anyhow::anyhow!("original missing"))?;
                    let had_bom = self.mgr.read(&o).map(|f| f.had_bom).unwrap_or(false);
                    self.mgr.save(&o, &text, had_bom)?;
                    self.mgr.delete(&c.copy, trash)?;
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.error(format!("{e:#}"));
            return false;
        }
        // Close matching conflict records.
        let records = self.status.lock().unwrap().conflicts.clone();
        for r in records {
            let matches_copy = r.copy_path.as_deref() == Some(c.copy.as_str());
            let matches_orig = c
                .original
                .as_ref()
                .is_some_and(|o: &RelPath| r.path == o.as_str());
            if matches_copy || (matches_orig && r.copy_path.is_none()) {
                self.send_sync(Command::ResolveConflict(r.id));
            }
        }
        if self.doc.as_ref().is_some_and(|d| d.rel == c.copy) {
            self.doc = None;
        }
        self.check_open_doc_on_disk();
        self.after_fs_op();
        true
    }
}
