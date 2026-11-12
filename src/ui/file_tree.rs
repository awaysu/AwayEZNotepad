//! Left panel: Todo button, then the notes tree in its own framed box.
//! Rows are separated by thin lines; the open note is marked with an accent
//! bar, accent text and a selection-coloured background.

use super::dialogs::{Dialog, InputPurpose};
use super::icons::{Icon, paint_icon};
use super::theme;
use crate::app::AwezApp;
use crate::config::DeleteProtection;
use crate::notes::paths::is_conflict_name;
use crate::notes::{RelPath, TreeNode, manager::list_folders};
use crate::sync::Command;
use egui::text::LayoutJob;
use egui::{Align2, FontId, Margin, Rect, Sense, Stroke, Ui, pos2, vec2};

pub enum TreeAction {
    Open(RelPath),
    Toggle(String),
    Rename(RelPath),
    Move(RelPath),
    Delete(RelPath, bool),
    Reveal(RelPath),
    NewNote(Option<RelPath>),
    NewFolder(Option<RelPath>),
}

const INDENT: f32 = 18.0;

/// Row height for a name size (34px at the default 17pt).
fn row_height(name_size: f32) -> f32 {
    (name_size * 2.0).max(26.0)
}

impl AwezApp {
    pub(crate) fn tree_panel_ui(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        self.todo_button(ui);
        ui.add_space(8.0);
        let mut actions = Vec::new();
        let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
        egui::Frame::new()
            .stroke(Stroke::new(1.0, stroke.color))
            .corner_radius(6.0)
            .fill(theme::list_bg(ui.visuals()))
            .inner_margin(Margin::symmetric(0, 4))
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                egui::ScrollArea::vertical()
                    .id_salt("tree_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let tree = std::mem::take(&mut self.tree);
                        for node in &tree {
                            self.tree_node_ui(ui, node, 0, &mut actions);
                        }
                        self.tree = tree;
                        // Right-click on empty space: create at the root.
                        let rest = ui.allocate_response(
                            vec2(ui.available_width(), ui.available_height().max(60.0)),
                            Sense::click(),
                        );
                        let t = self.t();
                        rest.context_menu(|ui| {
                            if ui.button(format!("➕ {}", t.new_note)).clicked() {
                                actions.push(TreeAction::NewNote(None));
                                ui.close();
                            }
                            if ui.button(format!("🗀 {}", t.new_folder)).clicked() {
                                actions.push(TreeAction::NewFolder(None));
                                ui.close();
                            }
                        });
                    });
            });
        for a in actions {
            self.apply_tree_action(a);
        }
    }

    /// One tree row: [arrow] icon name, with a separator line underneath.
    #[allow(clippy::too_many_arguments)]
    fn tree_row(
        &self,
        ui: &mut Ui,
        depth: usize,
        icon: Icon,
        name: &str,
        expanded: Option<bool>,
        selected: bool,
        warn: bool,
    ) -> egui::Response {
        let name_size = self.settings.tree_font_size;
        let row_h = row_height(name_size);
        let (rect, resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
        if !ui.is_rect_visible(rect) {
            return resp;
        }
        let v = ui.visuals();
        let painter = ui.painter();
        if selected {
            painter.rect_filled(rect, 0.0, v.selection.bg_fill);
        }
        painter.hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(
                1.0,
                v.widgets.noninteractive.bg_stroke.color.gamma_multiply(0.6),
            ),
        );
        if selected {
            painter.rect_filled(
                Rect::from_min_size(rect.min + vec2(0.0, 5.0), vec2(3.0, row_h - 10.0)),
                1.5,
                theme::accent(),
            );
        }
        let mut x = rect.left() + 8.0 + depth as f32 * INDENT;
        if let Some(open) = expanded {
            painter.text(
                pos2(x + 5.0, rect.center().y),
                Align2::CENTER_CENTER,
                if open { "⏷" } else { "⏵" },
                FontId::proportional((name_size * 0.7).max(10.0)),
                v.weak_text_color(),
            );
        }
        x += 14.0;
        let icon_size = (name_size + 2.0).max(14.0);
        paint_icon(
            ui,
            icon,
            Rect::from_center_size(
                pos2(x + icon_size / 2.0, rect.center().y),
                vec2(icon_size, icon_size),
            ),
            true,
        );
        x += icon_size + 5.0;
        let color = if selected && v.dark_mode {
            // Accent text would be hard to read on the dark selection fill.
            v.strong_text_color()
        } else if selected {
            theme::accent()
        } else if warn {
            theme::WARN
        } else if resp.hovered() {
            v.strong_text_color()
        } else {
            v.text_color()
        };
        let mut job =
            LayoutJob::simple_singleline(name.to_string(), super::fonts::bold(name_size), color);
        job.wrap.max_width = (rect.right() - x - 4.0).max(10.0);
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        job.wrap.overflow_character = Some('…');
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        let pos = pos2(x, rect.center().y - galley.size().y / 2.0);
        ui.painter().galley(pos, galley, color);
        resp
    }

    fn tree_node_ui(
        &self,
        ui: &mut Ui,
        node: &TreeNode,
        depth: usize,
        actions: &mut Vec<TreeAction>,
    ) {
        let t = self.t();
        let open_rel = self.doc.as_ref().map(|d| &d.rel);
        if node.is_dir {
            let key = node.rel.key();
            let expanded = self.open_folders.contains(&key);
            let r = self.tree_row(
                ui,
                depth,
                Icon::Folder,
                &node.name,
                Some(expanded),
                false,
                false,
            );
            if r.clicked() {
                actions.push(TreeAction::Toggle(key));
            }
            r.context_menu(|ui| {
                if ui.button(format!("➕ {}", t.new_note_here)).clicked() {
                    actions.push(TreeAction::NewNote(Some(node.rel.clone())));
                    ui.close();
                }
                if ui.button(format!("🗀 {}", t.new_folder_here)).clicked() {
                    actions.push(TreeAction::NewFolder(Some(node.rel.clone())));
                    ui.close();
                }
                ui.separator();
                Self::common_menu(ui, t, &node.rel, true, actions);
            });
            if expanded {
                if node.children.is_empty() {
                    let size = self.settings.tree_font_size;
                    let (rect, _) = ui.allocate_exact_size(
                        vec2(ui.available_width(), row_height(size) - 6.0),
                        Sense::hover(),
                    );
                    ui.painter().text(
                        pos2(
                            rect.left() + 46.0 + (depth + 1) as f32 * INDENT,
                            rect.center().y,
                        ),
                        Align2::LEFT_CENTER,
                        t.empty_folder,
                        FontId::proportional((size - 2.0).max(10.0)),
                        ui.visuals().weak_text_color(),
                    );
                }
                for c in &node.children {
                    self.tree_node_ui(ui, c, depth + 1, actions);
                }
            }
        } else {
            let selected = open_rel == Some(&node.rel);
            let conflict = is_conflict_name(&node.name);
            let icon = if conflict {
                Icon::Warning
            } else if node.rel.as_str() == crate::notes::TODO_FILE_NAME {
                Icon::Todo
            } else {
                Icon::File
            };
            let name = crate::notes::paths::display_name(&node.name);
            let r = self.tree_row(ui, depth, icon, name, None, selected, conflict);
            if r.clicked() {
                actions.push(TreeAction::Open(node.rel.clone()));
            }
            r.context_menu(|ui| {
                if ui.button(format!("📄 {}", t.open)).clicked() {
                    actions.push(TreeAction::Open(node.rel.clone()));
                    ui.close();
                }
                ui.separator();
                Self::common_menu(ui, t, &node.rel, false, actions);
            });
        }
    }

    /// Expand every folder above `rel` so the open note is visible.
    pub(crate) fn reveal_in_tree(&mut self, rel: &RelPath) {
        let mut cur = rel.parent();
        while let Some(p) = cur {
            self.open_folders.insert(p.key());
            cur = p.parent();
        }
    }

    fn common_menu(
        ui: &mut Ui,
        t: &crate::i18n::Strings,
        rel: &RelPath,
        is_dir: bool,
        actions: &mut Vec<TreeAction>,
    ) {
        if ui.button(format!("✏ {}", t.rename)).clicked() {
            actions.push(TreeAction::Rename(rel.clone()));
            ui.close();
        }
        if ui.button(format!("➡ {}", t.move_to)).clicked() {
            actions.push(TreeAction::Move(rel.clone()));
            ui.close();
        }
        if ui.button(format!("🗑 {}", t.delete)).clicked() {
            actions.push(TreeAction::Delete(rel.clone(), is_dir));
            ui.close();
        }
        ui.separator();
        if ui.button(format!("🗁 {}", t.show_in_folder)).clicked() {
            actions.push(TreeAction::Reveal(rel.clone()));
            ui.close();
        }
    }

    pub(crate) fn prompt_new_folder(&mut self, dir: Option<RelPath>) {
        let t = self.t();
        self.dialog = Some(Dialog::Input {
            purpose: InputPurpose::NewFolder(dir),
            title: t.new_folder.into(),
            prompt: t.name.into(),
            value: String::new(),
        });
    }

    fn apply_tree_action(&mut self, a: TreeAction) {
        let t = self.t();
        match a {
            TreeAction::Open(rel) => self.request_open(rel, None),
            TreeAction::Toggle(key) => {
                if !self.open_folders.remove(&key) {
                    self.open_folders.insert(key);
                }
            }
            TreeAction::NewNote(dir) => self.on_new_note_clicked(dir),
            TreeAction::NewFolder(dir) => self.prompt_new_folder(dir),
            TreeAction::Rename(rel) => {
                self.dialog = Some(Dialog::Input {
                    title: t.rename.into(),
                    prompt: t.new_name.into(),
                    // Notes are listed without `.txt`; edit the name the same way.
                    value: if self.mgr.abs(&rel).is_file() {
                        crate::notes::paths::display_name(rel.file_name()).to_string()
                    } else {
                        rel.file_name().to_string()
                    },
                    purpose: InputPurpose::Rename(rel),
                });
            }
            TreeAction::Move(rel) => {
                let folders: Vec<RelPath> = list_folders(&self.tree)
                    .into_iter()
                    .filter(|f| !f.is_within(&rel))
                    .collect();
                self.dialog = Some(Dialog::MoveTo {
                    rel,
                    folders,
                    choice: None,
                });
            }
            TreeAction::Delete(rel, is_dir) => match self.settings.delete_protection {
                DeleteProtection::None => self.delete_item(&rel),
                _ => {
                    self.dialog = Some(Dialog::ConfirmDelete {
                        rel,
                        is_dir,
                        typed: String::new(),
                    })
                }
            },
            TreeAction::Reveal(rel) => {
                let _ = crate::utils::reveal_in_file_manager(&self.mgr.abs(&rel));
            }
        }
    }

    pub(crate) fn delete_item(&mut self, rel: &RelPath) {
        match self.mgr.delete(rel, self.settings.use_os_trash) {
            Ok(()) => {
                if self.doc.as_ref().is_some_and(|d| d.rel.is_within(rel)) {
                    self.doc = None;
                }
                let m = self.t().deleted.to_string();
                self.notify(m);
                self.after_fs_op();
            }
            Err(e) => self.error(format!("{e:#}")),
        }
    }

    /// Re-point the open document after a rename/move of it or a parent.
    pub(crate) fn follow_move(&mut self, from: &RelPath, to: &RelPath) {
        if let Some(d) = &mut self.doc
            && let Some(new) = d.rel.rebase(from, to)
        {
            d.rel = new.clone();
            self.settings.last_opened = new.to_string();
            self.mark_settings_dirty();
            self.selected = Some(new);
        }
    }

    pub(crate) fn after_fs_op(&mut self) {
        self.refresh_tree();
        self.send_sync(Command::LocalChanged);
    }
}
