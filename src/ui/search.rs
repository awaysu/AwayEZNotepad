//! Right panel: keyword box with history, case option, search current file
//! or all files (background, cancellable), clickable results.

use super::icons::{Icon, icon_label, icon_text};
use super::theme;
use crate::app::AwezApp;
use crate::i18n;
use crate::notes::search::{SearchEvent, SearchScope, spawn_search};
use egui::text::{LayoutJob, TextFormat};
use egui::{Button, FontId, RichText, Sense, Ui};
use std::collections::HashMap;

impl AwezApp {
    pub(crate) fn search_panel_ui(&mut self, ui: &mut Ui) {
        let t = self.t();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(t.search_keyword)
                    .color(theme::accent())
                    .strong(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(Button::new("»").small().frame(false))
                    .on_hover_text(t.hide_search)
                    .clicked()
                {
                    self.settings.show_search_panel = false;
                    self.mark_settings_dirty();
                }
            });
        });
        let mut run: Option<bool> = None; // Some(true) = current file
        ui.horizontal(|ui| {
            // Leave room for the ▼ button so the panel never grows by itself.
            let w = (ui.available_width() - 48.0).max(60.0);
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.search.query)
                    .desired_width(w)
                    .hint_text("Ctrl+F")
                    .background_color(theme::list_bg(ui.visuals())),
            );
            if std::mem::take(&mut self.search.focus) {
                resp.request_focus();
            }
            let sel = super::edit_menu::selection(ui.ctx(), resp.id);
            if let Some(action) = super::edit_menu::show(&resp, t, true, sel.start < sel.end) {
                let (new_sel, _) =
                    super::edit_menu::apply(ui.ctx(), action, &mut self.search.query, sel, true);
                super::edit_menu::set_selection(ui.ctx(), resp.id, new_sel);
                resp.request_focus();
            }
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                run = Some(self.doc.is_some() && !ui.input(|i| i.modifiers.shift));
            }
            ui.menu_button("▼", |ui| {
                ui.set_min_width(200.0);
                if self.settings.search_history.is_empty() {
                    ui.label(RichText::new(t.no_results).weak());
                }
                let mut pick = None;
                for h in &self.settings.search_history {
                    if ui.button(h).clicked() {
                        pick = Some(h.clone());
                        ui.close();
                    }
                }
                if let Some(p) = pick {
                    self.search.query = p;
                }
                if !self.settings.search_history.is_empty() {
                    ui.separator();
                    if ui.button(t.clear_history).clicked() {
                        self.settings.search_history.clear();
                        self.mark_settings_dirty();
                        ui.close();
                    }
                }
            })
            .response
            .on_hover_text(t.history);
        });
        if ui
            .checkbox(&mut self.settings.search_ignore_case, t.ignore_case)
            .changed()
        {
            self.mark_settings_dirty();
        }
        let running = self.search.running.is_some();
        let full = egui::vec2(ui.available_width(), 32.0);
        if ui
            .add_enabled(
                !running && self.doc.is_some(),
                Button::new(icon_label(
                    Icon::Search,
                    17.0,
                    t.search_file,
                    theme::accent(),
                    true,
                ))
                .min_size(full),
            )
            .on_hover_text("Ctrl+F, Enter")
            .clicked()
        {
            run = Some(true);
        }
        if ui
            .add_enabled(
                !running,
                Button::new(icon_label(
                    Icon::Search,
                    17.0,
                    t.search_all,
                    theme::accent(),
                    true,
                ))
                .min_size(full),
            )
            .on_hover_text("Shift+Enter")
            .clicked()
        {
            run = Some(false);
        }
        if running {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t.searching);
                if ui.button(t.stop).clicked()
                    && let Some(h) = &self.search.running
                {
                    h.cancel();
                }
            });
        } else if !self.search.message.is_empty() {
            ui.label(RichText::new(&self.search.message).weak());
        }
        if let Some(current) = run {
            self.start_search(current);
        }
        ui.separator();
        self.results_ui(ui);
    }

    /// Narrow strip shown while the search panel is hidden.
    pub(crate) fn search_collapsed_ui(&mut self, ui: &mut Ui) {
        let t = self.t();
        ui.add_space(6.0);
        ui.vertical_centered(|ui| {
            let r = ui
                .add(Button::new(icon_text(Icon::Search, 20.0)).frame(false))
                .on_hover_text(format!("{} (Ctrl+F)", t.show_search));
            let r2 = ui
                .add(Button::new("«").small().frame(false))
                .on_hover_text(t.show_search);
            if r.clicked() || r2.clicked() {
                self.settings.show_search_panel = true;
                self.mark_settings_dirty();
            }
        });
    }

    fn results_ui(&mut self, ui: &mut Ui) {
        let row_h = 22.0;
        let n = self.search.results.len();
        let accent = theme::accent();
        let text_color = ui.visuals().text_color();
        let weak = ui.visuals().weak_text_color();
        let mbg = theme::match_bg(ui.visuals().dark_mode);
        let mut clicked = None;
        // List box look of the C# version: light-blue area with a border.
        let area = ui.available_rect_before_wrap();
        ui.painter().rect(
            area,
            4.0,
            theme::list_bg(ui.visuals()),
            egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color),
            egui::StrokeKind::Inside,
        );
        egui::ScrollArea::vertical()
            .id_salt("search_results")
            .auto_shrink([false, false])
            .show_rows(ui, row_h, n, |ui, range| {
                for i in range {
                    let h = &self.search.results[i];
                    let mut job = LayoutJob::default();
                    let f = FontId::proportional(13.0);
                    job.append(
                        h.rel.file_name(),
                        0.0,
                        TextFormat::simple(f.clone(), accent),
                    );
                    job.append(
                        &format!("  {}:{}  ", h.line, h.col),
                        0.0,
                        TextFormat::simple(FontId::monospace(12.0), weak),
                    );
                    // Snippet around the match, with the match highlighted.
                    let chars: Vec<char> = h.line_text.chars().collect();
                    let s = (h.col - 1).min(chars.len());
                    let e = (s + h.match_chars).min(chars.len());
                    let pre_start = s.saturating_sub(24);
                    let pre: String = chars[pre_start..s].iter().collect();
                    let mid: String = chars[s..e].iter().collect();
                    let post: String = chars[e..].iter().take(80).collect();
                    let mono = FontId::monospace(12.0);
                    job.append(
                        &format!(
                            "{}{}",
                            if pre_start > 0 { "…" } else { "" },
                            pre.trim_start()
                        ),
                        0.0,
                        TextFormat::simple(mono.clone(), text_color),
                    );
                    let mut hl = TextFormat::simple(mono.clone(), text_color);
                    hl.background = mbg;
                    job.append(&mid, 0.0, hl);
                    job.append(&post, 0.0, TextFormat::simple(mono, text_color));
                    // Single-line, left-aligned, truncated row with hover highlight.
                    job.wrap.max_width = ui.available_width() - 8.0;
                    job.wrap.max_rows = 1;
                    job.wrap.break_anywhere = true;
                    job.wrap.overflow_character = Some('…');
                    let (rect, resp) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), row_h),
                        Sense::click(),
                    );
                    if resp.hovered() {
                        ui.painter().rect_filled(
                            rect,
                            3.0,
                            ui.visuals().widgets.hovered.weak_bg_fill,
                        );
                    }
                    let galley = ui.fonts_mut(|f| f.layout_job(job));
                    let pos =
                        egui::pos2(rect.left() + 4.0, rect.center().y - galley.size().y / 2.0);
                    ui.painter().galley(pos, galley, text_color);
                    let resp = resp.on_hover_text(format!("{} — {}:{}", h.rel, h.line, h.col));
                    // Single or double click: open the note at that line.
                    if resp.clicked() || resp.double_clicked() {
                        clicked = Some(i);
                    }
                }
            });
        if let Some(i) = clicked {
            let h = self.search.results[i].clone();
            self.search.highlight =
                Some((self.search.query.clone(), self.settings.search_ignore_case));
            self.request_open(h.rel, Some((h.char_offset, h.match_chars)));
        }
    }

    pub(crate) fn start_search(&mut self, current_file: bool) {
        let keyword = self.search.query.clone();
        if keyword.is_empty() {
            return;
        }
        if let Some(h) = self.search.running.take() {
            h.cancel();
        }
        self.settings.push_search_history(&keyword);
        self.mark_settings_dirty();
        self.search.results.clear();
        self.search.message.clear();
        self.search.next_id += 1;
        let ignore_case = self.settings.search_ignore_case;
        self.search.highlight = Some((keyword.clone(), ignore_case));
        // Unsaved editor content always wins over the file on disk.
        let scope = if current_file {
            let Some(d) = &self.doc else { return };
            SearchScope::Current {
                rel: d.rel.clone(),
                content: d.text.clone(),
            }
        } else {
            let mut overrides = HashMap::new();
            if let Some(d) = &self.doc
                && d.dirty
            {
                overrides.insert(d.rel.clone(), d.text.clone());
            }
            SearchScope::All {
                root: self.paths.notes_dir.clone(),
                overrides,
            }
        };
        let ctx = self.ctx.clone();
        self.search.running = Some(spawn_search(
            self.search.next_id,
            scope,
            keyword,
            ignore_case,
            self.search_tx.clone(),
            move || ctx.request_repaint(),
        ));
    }

    pub(crate) fn on_search_event(&mut self, ev: SearchEvent) {
        let t = self.t();
        match ev {
            SearchEvent::Hits(id, hits) if id == self.search.next_id => {
                self.search.results.extend(hits)
            }
            SearchEvent::Done {
                id,
                total,
                cancelled,
                truncated,
                ..
            } if id == self.search.next_id => {
                self.search.running = None;
                let n = [("n", total.to_string())];
                self.search.message = if cancelled {
                    i18n::fmt(t.search_cancelled, &n)
                } else if truncated {
                    i18n::fmt(t.search_truncated, &n)
                } else {
                    i18n::fmt(t.search_done, &n)
                };
                let m = self.search.message.clone();
                self.notify(m);
            }
            _ => {}
        }
    }

    pub(crate) fn prefill_search_from_selection(&mut self) {
        if let Some(s) = self.editor_selection() {
            self.search.query = s;
        }
    }
}
