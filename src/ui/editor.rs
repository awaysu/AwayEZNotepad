//! Central text editor: read-only / edit modes, line-number gutter, search
//! highlighting, word wrap, programmatic selection for search results.

use super::theme;
use crate::app::{AwezApp, External};
use egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use egui::{Align, Align2, Color32, FontId, Id, Margin, RichText, TextEdit, Ui};

pub const EDITOR_ID: &str = "awez_editor";

/// Byte offset of the `char_idx`-th character.
pub fn byte_index(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

/// 1-based (line, column) of a character offset.
pub fn line_col(s: &str, char_idx: usize) -> (usize, usize) {
    let mut line = 1;
    let mut col = 1;
    for (i, c) in s.chars().enumerate() {
        if i == char_idx {
            break;
        }
        if c == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

fn fold(c: char) -> char {
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

/// Byte ranges of all matches of `needle` in `text`.
fn match_ranges(text: &str, needle: &str, ignore_case: bool) -> Vec<(usize, usize)> {
    let n: Vec<char> = needle
        .chars()
        .map(|c| if ignore_case { fold(c) } else { c })
        .collect();
    if n.is_empty() {
        return Vec::new();
    }
    let chars: Vec<(usize, char)> = text
        .char_indices()
        .map(|(b, c)| (b, if ignore_case { fold(c) } else { c }))
        .collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + n.len() <= chars.len() {
        if chars[i..i + n.len()]
            .iter()
            .map(|x| x.1)
            .eq(n.iter().copied())
        {
            let start = chars[i].0;
            let end = chars.get(i + n.len()).map(|x| x.0).unwrap_or(text.len());
            out.push((start, end));
            i += n.len();
        } else {
            i += 1;
        }
        if out.len() > 5000 {
            break;
        }
    }
    out
}

fn layout_job(
    text: &str,
    font: &FontId,
    color: Color32,
    wrap_width: f32,
    highlight: Option<&(String, bool)>,
    match_bg: Color32,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;
    let plain = TextFormat::simple(font.clone(), color);
    let mut hl = TextFormat::simple(font.clone(), color);
    hl.background = match_bg;
    let ranges = match highlight {
        Some((needle, ic)) if !needle.is_empty() && text.len() < 4 * 1024 * 1024 => {
            match_ranges(text, needle, *ic)
        }
        _ => Vec::new(),
    };
    let mut pos = 0;
    for (s, e) in ranges {
        if s > pos {
            job.append(&text[pos..s], 0.0, plain.clone());
        }
        job.append(&text[s..e], 0.0, hl.clone());
        pos = e;
    }
    if pos < text.len() || text.is_empty() {
        job.append(&text[pos..], 0.0, plain);
    }
    job
}

impl AwezApp {
    pub(crate) fn editor_ui(&mut self, ui: &mut Ui) {
        let t = self.t();
        if self.doc.is_none() {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new(t.no_file).weak().size(16.0));
            });
            return;
        }

        // ---------------------------------------------------------- header
        {
            let d = self.doc.as_ref().unwrap();
            ui.horizontal(|ui| {
                ui.label(super::icons::icon_text(super::icons::Icon::File, 17.0));
                ui.label(RichText::new(d.rel.to_string()).strong());
                if d.dirty {
                    ui.label(RichText::new("●").color(theme::WARN))
                        .on_hover_text(t.unsaved_title);
                }
                let (badge, color) = if d.editing {
                    (t.editing, theme::OK)
                } else {
                    (t.read_only, theme::MUTED)
                };
                ui.label(RichText::new(badge).small().color(color));
                if d.lossy {
                    ui.label(RichText::new("≠ UTF-8").small().color(theme::WARN));
                }
                if d.large {
                    ui.label(
                        RichText::new(t.large_file_warning)
                            .small()
                            .color(theme::WARN),
                    );
                }
            });
        }

        // ---------------------------------------------------------- external change banner
        let external = self.doc.as_ref().unwrap().external;
        if external != External::None {
            egui::Frame::new()
                .fill(theme::WARN.gamma_multiply(0.18))
                .inner_margin(Margin::same(6))
                .corner_radius(4.0)
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| match external {
                        External::ChangedWhileDirty => {
                            ui.label(t.external_changed_dirty);
                            if ui.button(t.reload).clicked() {
                                self.cancel_edit();
                            }
                            // Keep editing; the next save asks before overwriting.
                            if ui.button(t.keep_mine).clicked()
                                && let Some(d) = &mut self.doc
                            {
                                d.external = External::None;
                            }
                            if ui.button(t.save_as_copy).clicked() {
                                self.save_doc_as_copy();
                            }
                        }
                        External::Deleted => {
                            ui.label(t.file_deleted_outside);
                            if ui.button(t.save).clicked() {
                                if let Some(d) = &mut self.doc {
                                    d.editing = true;
                                    d.dirty = true;
                                }
                                self.save_doc(true);
                            }
                            if ui.button(t.close).clicked() {
                                self.doc = None;
                            }
                        }
                        External::None => {}
                    });
                });
        }
        if self.doc.is_none() {
            return;
        }

        // ---------------------------------------------------------- pending insert
        if let Some(ins) = self.editor.insert.take()
            && let Some(d) = self.doc.as_mut()
            && d.editing
        {
            let at = byte_index(&d.text, self.editor.cursor_char);
            d.text.insert_str(at, ins);
            d.dirty = true;
            self.editor.pending_select = Some((self.editor.cursor_char + ins.chars().count(), 0));
            self.editor.focus = true;
        }

        // ---------------------------------------------------------- text area
        let font = FontId::monospace(self.settings.font_size);
        let wrap = self.settings.word_wrap;
        let show_numbers = self.settings.show_line_numbers;
        let highlight = self.search.highlight.clone();
        let dark = ui.visuals().dark_mode;
        let text_color = ui.visuals().text_color();
        let mbg = theme::match_bg(dark);
        let edit_bg = ui.visuals().extreme_bg_color;
        let ro_bg = theme::read_only_bg(ui.visuals());
        let ro_stroke = ui.visuals().widgets.inactive.bg_stroke;
        let ro_radius = ui.visuals().widgets.inactive.corner_radius;
        let ctx = ui.ctx().clone();
        let editor_id = Id::new(EDITOR_ID);

        let d = self.doc.as_mut().unwrap();
        let line_count = d.text.split('\n').count().max(1);
        let digits = line_count.to_string().len().max(2);
        let char_w = ctx
            .fonts_mut(|f| f.glyph_width(&FontId::monospace(self.settings.font_size * 0.85), '0'));
        let gutter = if show_numbers {
            (digits as f32 * char_w + 14.0).min(120.0)
        } else {
            4.0
        };

        // Selection before this frame's input: egui collapses the selection to a
        // caret on *any* button press, including the right click that opens the
        // context menu, which would leave "Copy" disabled.
        let prev_sel = super::edit_menu::selection(&ctx, editor_id);
        // Select + scroll to a search hit (or restore cursor after reload).
        // Handled inside the scroll area: a scroll request made after the
        // area has finished for this frame would be dropped.
        let pending = self.editor.pending_select.take().map(|(start, len)| {
            let total = d.text.chars().count();
            let start = start.min(total);
            (start, (start + len).min(total))
        });
        let mut out_state = None;
        egui::ScrollArea::both()
            .id_salt(("editor_scroll", d.rel.key()))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, wrap_width: f32| {
                    let ww = if wrap { wrap_width } else { f32::INFINITY };
                    let job =
                        layout_job(buf.as_str(), &font, text_color, ww, highlight.as_ref(), mbg);
                    ui.fonts_mut(|f| f.layout_job(job))
                };
                let rows =
                    (ui.available_height() / (self.settings.font_size * 1.25)).max(4.0) as usize;
                let margin = Margin {
                    left: gutter as i8,
                    right: 6,
                    top: 4,
                    bottom: 4,
                };
                let width = if wrap {
                    ui.available_width()
                } else {
                    f32::INFINITY
                };
                let output = if d.editing {
                    TextEdit::multiline(&mut d.text)
                        .id(editor_id)
                        .font(font.clone())
                        .lock_focus(true)
                        .desired_width(width)
                        .desired_rows(rows)
                        .margin(margin)
                        .background_color(edit_bg)
                        .layouter(&mut layouter)
                        .show(ui)
                } else {
                    let mut ro: &str = d.text.as_str();
                    TextEdit::multiline(&mut ro)
                        .id(editor_id)
                        .font(font.clone())
                        .desired_width(width)
                        .desired_rows(rows)
                        // egui paints read-only text edits transparent and
                        // ignores `background_color`; give it its own frame.
                        .frame(
                            egui::Frame::new()
                                .inner_margin(margin)
                                .fill(ro_bg)
                                .stroke(ro_stroke)
                                .corner_radius(ro_radius),
                        )
                        .layouter(&mut layouter)
                        .show(ui)
                };
                if d.editing && output.response.changed() {
                    d.dirty = true;
                }
                if let Some((start, end)) = pending {
                    let mut state = output.state.clone();
                    state.cursor.set_char_range(Some(CCursorRange::two(
                        CCursor::new(start),
                        CCursor::new(end),
                    )));
                    state.store(ui.ctx(), output.response.id);
                    // Put the line in the vertical middle of the editor.
                    let row = output
                        .galley
                        .pos_from_cursor(CCursor::new(start))
                        .translate(output.galley_pos.to_vec2());
                    ui.scroll_to_rect(row, Some(Align::Center));
                }

                // Line numbers in the left margin.
                if show_numbers {
                    let painter = ui.painter();
                    let clip = ui.clip_rect();
                    let num_font = FontId::monospace(self.settings.font_size * 0.85);
                    let color = theme::MUTED;
                    let x = output.galley_pos.x - 8.0;
                    let mut line = 1usize;
                    let mut new_line = true;
                    for row in &output.galley.rows {
                        let y = output.galley_pos.y + row.pos.y;
                        if new_line && y + row.rect().height() >= clip.top() && y <= clip.bottom() {
                            painter.text(
                                egui::pos2(x, y + 1.0),
                                Align2::RIGHT_TOP,
                                line.to_string(),
                                num_font.clone(),
                                color,
                            );
                        }
                        if row.ends_with_newline {
                            line += 1;
                            new_line = true;
                        } else {
                            new_line = false;
                        }
                        if y > clip.bottom() {
                            break;
                        }
                    }
                }
                out_state = Some(output);
            });

        let Some(output) = out_state else { return };
        // Right-click menu: cut / copy / paste / delete / select all.
        // Read the stored selection, not `output.cursor_range`: the latter is
        // only reported while the editor has focus, and the open context menu
        // takes focus away (which disabled "Copy" in read-only mode).
        let mut sel = super::edit_menu::selection(&ctx, output.response.id);
        let right_press = output.response.hovered() && ctx.input(|i| i.pointer.secondary_pressed());
        if (right_press || output.response.secondary_clicked())
            && sel.is_empty()
            && !prev_sel.is_empty()
        {
            // Restore the selection the right click just collapsed.
            let mut state = output.state.clone();
            state.cursor.set_char_range(Some(CCursorRange::two(
                CCursor::new(prev_sel.start),
                CCursor::new(prev_sel.end),
            )));
            state.store(&ctx, output.response.id);
            sel = prev_sel;
        }
        let editable = self.doc.as_ref().is_some_and(|d| d.editing);
        if let Some(action) =
            super::edit_menu::show(&output.response, t, editable, sel.start < sel.end)
        {
            let d = self.doc.as_mut().unwrap();
            let (new_sel, changed) =
                super::edit_menu::apply(&ctx, action, &mut d.text, sel, editable);
            if changed {
                d.dirty = true;
            }
            self.editor.pending_select = Some((new_sel.start, new_sel.end - new_sel.start));
        }
        // Cursor position for the status bar.
        if let Some(range) = output.cursor_range {
            let idx = range.primary.index.0;
            if idx != self.editor.cursor_char || self.editor.line == 0 {
                self.editor.cursor_char = idx;
                let (l, c) = line_col(&self.doc.as_ref().unwrap().text, idx);
                self.editor.line = l;
                self.editor.col = c;
            }
        } else if self.editor.line == 0 {
            self.editor.line = 1;
            self.editor.col = 1;
        }
        if let Some(r) = self.editor.restore_select.take() {
            let mut state = output.state.clone();
            state.cursor.set_char_range(Some(CCursorRange::two(
                CCursor::new(r.start),
                CCursor::new(r.end),
            )));
            state.store(&ctx, output.response.id);
            self.editor.focus = true;
        }
        if std::mem::take(&mut self.editor.focus) {
            output.response.request_focus();
        }
        if let Some((start, _)) = pending {
            output.response.request_focus();
            let (l, c) = line_col(&self.doc.as_ref().unwrap().text, start);
            self.editor.cursor_char = start;
            self.editor.line = l;
            self.editor.col = c;
            ctx.request_repaint();
        }
    }

    /// Currently selected text in the editor (single line only).
    pub(crate) fn editor_selection(&self) -> Option<String> {
        let d = self.doc.as_ref()?;
        let state = TextEdit::load_state(&self.ctx, Id::new(EDITOR_ID))?;
        let r = state.cursor.char_range()?.as_sorted_char_range();
        if r.start.0 == r.end.0 {
            return None;
        }
        let s: String = d
            .text
            .chars()
            .skip(r.start.0)
            .take(r.end.0 - r.start.0)
            .collect();
        (!s.contains('\n') && s.len() < 200).then_some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions() {
        let s = "ab\n中文x";
        assert_eq!(line_col(s, 0), (1, 1));
        assert_eq!(line_col(s, 3), (2, 1));
        assert_eq!(line_col(s, 5), (2, 3));
        assert_eq!(byte_index(s, 4), 6);
        assert_eq!(byte_index(s, 99), s.len());
    }

    #[test]
    fn highlight_ranges() {
        assert_eq!(match_ranges("Foo foo", "foo", true), vec![(0, 3), (4, 7)]);
        assert_eq!(match_ranges("Foo foo", "foo", false), vec![(4, 7)]);
        assert_eq!(match_ranges("中文中文", "文", false), vec![(3, 6), (9, 12)]);
    }
}

#[cfg(test)]
mod drag_tests {
    use super::EDITOR_ID;
    use crate::app::AwezApp;
    use crate::config::{AppPaths, Settings};
    use egui::{Event, Id, Modifiers, PointerButton, Pos2, TextEdit, Vec2};

    fn drag_select(editing: bool, right_click: bool) -> Option<(usize, usize)> {
        let dir = tempfile::tempdir().unwrap();
        let mut paths =
            AppPaths::with_roots(dir.path().join("config.toml"), dir.path().to_path_buf());
        let settings = Settings::default();
        paths.apply_settings(&settings);
        paths.ensure_dirs().unwrap();
        std::fs::write(
            paths.notes_dir.join("start.txt"),
            "Hello world, some text to select",
        )
        .unwrap();
        let mut h = egui_kittest::Harness::builder()
            .with_size(Vec2::new(1200.0, 700.0))
            .build_eframe(|cc| AwezApp::new(cc, paths, settings));
        h.run();
        if editing {
            h.state_mut().begin_edit();
            h.run();
        }
        let r = h
            .ctx
            .read_response(Id::new(EDITOR_ID))
            .expect("editor")
            .rect;
        let start = Pos2::new(r.min.x + 60.0, r.min.y + 14.0);
        h.input_mut().events.push(Event::PointerMoved(start));
        h.step();
        h.input_mut().events.push(Event::PointerButton {
            pos: start,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::default(),
        });
        h.step();
        for i in 1..=10 {
            h.input_mut().events.push(Event::PointerMoved(Pos2::new(
                start.x + i as f32 * 10.0,
                start.y,
            )));
            h.step();
        }
        let end = Pos2::new(start.x + 100.0, start.y);
        h.input_mut().events.push(Event::PointerButton {
            pos: end,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::default(),
        });
        h.step();
        h.step();
        if right_click {
            let mid = Pos2::new(start.x + 50.0, start.y);
            h.input_mut().events.push(Event::PointerMoved(mid));
            h.step();
            h.input_mut().events.push(Event::PointerButton {
                pos: mid,
                button: PointerButton::Secondary,
                pressed: true,
                modifiers: Modifiers::default(),
            });
            h.step();
            h.input_mut().events.push(Event::PointerButton {
                pos: mid,
                button: PointerButton::Secondary,
                pressed: false,
                modifiers: Modifiers::default(),
            });
            h.step();
            h.step();
        }
        let st = TextEdit::load_state(&h.ctx, Id::new(EDITOR_ID))?;
        st.cursor
            .char_range()
            .map(|r| (r.secondary.index.0, r.primary.index.0))
    }

    #[test]
    fn drag_selects_in_read_only() {
        let sel = drag_select(false, false);
        eprintln!("read-only selection: {sel:?}");
        assert!(
            matches!(sel, Some((a, b)) if a != b),
            "no selection in read-only: {sel:?}"
        );
    }

    #[test]
    fn selection_survives_right_click_read_only() {
        let sel = drag_select(false, true);
        eprintln!("read-only after right click: {sel:?}");
        assert!(
            matches!(sel, Some((a, b)) if a != b),
            "selection lost on right click (read-only): {sel:?}"
        );
    }

    #[test]
    fn selection_survives_right_click_edit_mode() {
        let sel = drag_select(true, true);
        eprintln!("edit after right click: {sel:?}");
        assert!(
            matches!(sel, Some((a, b)) if a != b),
            "selection lost on right click (edit): {sel:?}"
        );
    }

    #[test]
    fn drag_selects_in_edit_mode() {
        let sel = drag_select(true, false);
        eprintln!("edit selection: {sel:?}");
        assert!(
            matches!(sel, Some((a, b)) if a != b),
            "no selection in edit mode: {sel:?}"
        );
    }
}

#[cfg(test)]
mod copy_flow_tests {
    use super::EDITOR_ID;
    use crate::app::AwezApp;
    use crate::config::{AppPaths, Settings};
    use egui::{Event, Id, Modifiers, PointerButton, Pos2, TextEdit, Vec2};
    use egui_kittest::kittest::{NodeT, Queryable};

    fn press(h: &mut egui_kittest::Harness<'_, AwezApp>, pos: Pos2, b: PointerButton, down: bool) {
        h.input_mut().events.push(Event::PointerButton {
            pos,
            button: b,
            pressed: down,
            modifiers: Modifiers::default(),
        });
        h.step();
    }

    fn sel(h: &egui_kittest::Harness<'_, AwezApp>) -> Option<(usize, usize)> {
        TextEdit::load_state(&h.ctx, Id::new(EDITOR_ID))?
            .cursor
            .char_range()
            .map(|r| (r.secondary.index.0, r.primary.index.0))
    }

    fn flow(editing: bool) {
        let dir = tempfile::tempdir().unwrap();
        let mut paths =
            AppPaths::with_roots(dir.path().join("config.toml"), dir.path().to_path_buf());
        let settings = Settings::default();
        paths.apply_settings(&settings);
        paths.ensure_dirs().unwrap();
        std::fs::write(
            paths.notes_dir.join("start.txt"),
            "Hello world, some text to select",
        )
        .unwrap();
        let mut h = egui_kittest::Harness::builder()
            .with_size(Vec2::new(1200.0, 700.0))
            .build_eframe(|cc| AwezApp::new(cc, paths, settings));
        h.run();
        if editing {
            h.state_mut().begin_edit();
            h.run();
        }
        let r = h.ctx.read_response(Id::new(EDITOR_ID)).unwrap().rect;
        let start = Pos2::new(r.min.x + 60.0, r.min.y + 14.0);
        h.input_mut().events.push(Event::PointerMoved(start));
        h.step();
        press(&mut h, start, PointerButton::Primary, true);
        for i in 1..=10 {
            h.input_mut().events.push(Event::PointerMoved(Pos2::new(
                start.x + i as f32 * 10.0,
                start.y,
            )));
            h.step();
        }
        press(
            &mut h,
            Pos2::new(start.x + 100.0, start.y),
            PointerButton::Primary,
            false,
        );
        h.step();
        let before = sel(&h);
        eprintln!("after drag: {before:?}");
        let mid = Pos2::new(start.x + 50.0, start.y);
        press(&mut h, mid, PointerButton::Secondary, true);
        press(&mut h, mid, PointerButton::Secondary, false);
        for i in 0..6 {
            h.step();
            eprintln!(
                "menu open frame {i}: {:?} focus={:?}",
                sel(&h),
                h.ctx.memory(|m| m.focused())
            );
        }
        assert_eq!(
            sel(&h).map(|(a, b)| (a.min(b), a.max(b))),
            before.map(|(a, b)| (a.min(b), a.max(b))),
            "selection lost while menu open"
        );
        let copy = h.get_by_label("複製 Ctrl+C");
        eprintln!("copy disabled: {}", copy.accesskit_node().is_disabled());
        assert!(!copy.accesskit_node().is_disabled(), "copy disabled");
        copy.click();
        let mut copied = None;
        for _ in 0..4 {
            h.step();
            for c in &h.output().platform_output.commands {
                if let egui::OutputCommand::CopyText(t) = c {
                    copied = Some(t.clone());
                }
            }
        }
        eprintln!("copied: {copied:?}");
        assert!(copied.is_some_and(|t| !t.is_empty()), "nothing copied");
    }

    /// Drag-select, then click the toolbar's 複製 button.
    fn toolbar_flow(editing: bool) {
        let dir = tempfile::tempdir().unwrap();
        let mut paths =
            AppPaths::with_roots(dir.path().join("config.toml"), dir.path().to_path_buf());
        let settings = Settings::default();
        paths.apply_settings(&settings);
        paths.ensure_dirs().unwrap();
        std::fs::write(
            paths.notes_dir.join("start.txt"),
            "Hello world, some text to select",
        )
        .unwrap();
        let mut h = egui_kittest::Harness::builder()
            .with_size(Vec2::new(1200.0, 700.0))
            .build_eframe(|cc| AwezApp::new(cc, paths, settings));
        h.run();
        if editing {
            h.state_mut().begin_edit();
            h.run();
        }
        // Nothing selected yet: the button is disabled.
        assert!(
            h.get_by_label_contains("複製")
                .accesskit_node()
                .is_disabled()
        );
        let r = h.ctx.read_response(Id::new(EDITOR_ID)).unwrap().rect;
        let start = Pos2::new(r.min.x + 60.0, r.min.y + 14.0);
        h.input_mut().events.push(Event::PointerMoved(start));
        h.step();
        press(&mut h, start, PointerButton::Primary, true);
        for i in 1..=10 {
            h.input_mut().events.push(Event::PointerMoved(Pos2::new(
                start.x + i as f32 * 10.0,
                start.y,
            )));
            h.step();
        }
        press(
            &mut h,
            Pos2::new(start.x + 100.0, start.y),
            PointerButton::Primary,
            false,
        );
        h.step();
        let before = sel(&h);
        let btn = h.get_by_label_contains("複製");
        assert!(!btn.accesskit_node().is_disabled(), "toolbar copy disabled");
        btn.click();
        let mut copied = None;
        for _ in 0..4 {
            h.step();
            for c in &h.output().platform_output.commands {
                if let egui::OutputCommand::CopyText(t) = c {
                    copied = Some(t.clone());
                }
            }
        }
        eprintln!("toolbar copied: {copied:?}, sel after: {:?}", sel(&h));
        assert_eq!(copied.as_deref(), Some("lo world,"));
        assert_eq!(sel(&h), before, "selection lost after toolbar copy");
    }

    #[test]
    fn toolbar_copy_read_only() {
        toolbar_flow(false);
    }

    #[test]
    fn toolbar_copy_edit_mode() {
        toolbar_flow(true);
    }

    #[test]
    fn copy_via_menu_read_only() {
        flow(false);
    }

    #[test]
    fn copy_via_menu_edit_mode() {
        flow(true);
    }
}

#[cfg(test)]
mod wheel_zoom_tests {
    use crate::app::AwezApp;
    use crate::config::{AppPaths, Settings};
    use egui::{Event, Modifiers, MouseWheelUnit, Pos2, Vec2};

    fn wheel(h: &mut egui_kittest::Harness<'_, AwezApp>, dy: f32, ctrl: bool) {
        let modifiers = if ctrl {
            Modifiers::COMMAND
        } else {
            Modifiers::NONE
        };
        h.input_mut().events.push(Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: Vec2::new(0.0, dy),
            phase: egui::TouchPhase::Move,
            modifiers,
        });
        h.step();
    }

    #[test]
    fn ctrl_wheel_changes_font_size() {
        let dir = tempfile::tempdir().unwrap();
        let mut paths =
            AppPaths::with_roots(dir.path().join("config.toml"), dir.path().to_path_buf());
        let settings = Settings::default();
        paths.apply_settings(&settings);
        paths.ensure_dirs().unwrap();
        std::fs::write(paths.notes_dir.join("start.txt"), "Hello").unwrap();
        let mut h = egui_kittest::Harness::builder()
            .with_size(Vec2::new(1000.0, 500.0))
            .build_eframe(|cc| AwezApp::new(cc, paths, settings));
        h.run();
        h.input_mut()
            .events
            .push(Event::PointerMoved(Pos2::new(500.0, 250.0)));
        h.step();
        let base = h.state().settings.font_size;
        wheel(&mut h, 1.0, true);
        wheel(&mut h, 1.0, true);
        assert_eq!(h.state().settings.font_size, base + 2.0);
        wheel(&mut h, -1.0, true);
        assert_eq!(h.state().settings.font_size, base + 1.0);
        // Without Ctrl the wheel only scrolls.
        wheel(&mut h, 1.0, false);
        assert_eq!(h.state().settings.font_size, base + 1.0);
    }
}

#[cfg(test)]
mod jump_tests {
    use super::EDITOR_ID;
    use crate::app::AwezApp;
    use crate::config::{AppPaths, Settings};
    use crate::notes::RelPath;
    use egui::{Id, Vec2};
    use egui_kittest::kittest::{NodeT, Queryable};

    /// Opening a search hit far down a note scrolls its line to the
    /// vertical middle of the editor and puts the cursor on it.
    #[test]
    fn search_hit_line_is_centered() {
        let dir = tempfile::tempdir().unwrap();
        let mut paths =
            AppPaths::with_roots(dir.path().join("config.toml"), dir.path().to_path_buf());
        let settings = Settings::default();
        paths.apply_settings(&settings);
        paths.ensure_dirs().unwrap();
        std::fs::write(paths.notes_dir.join("start.txt"), "todo").unwrap();
        let text: String = (1..=300)
            .map(|i| {
                if i == 200 {
                    "TARGET line\n".to_string()
                } else {
                    format!("line {i}\n")
                }
            })
            .collect();
        let offset = text[..text.find("TARGET").unwrap()].chars().count();
        std::fs::write(paths.notes_dir.join("long.txt"), &text).unwrap();
        let mut h = egui_kittest::Harness::builder()
            .with_size(Vec2::new(1200.0, 700.0))
            .build_eframe(|cc| AwezApp::new(cc, paths, settings));
        h.run();
        let rel = RelPath::parse("long.txt").unwrap();
        h.state_mut().request_open(rel, Some((offset, 6)));
        h.run();
        assert_eq!(h.state().editor.line, 200);
        let view = h
            .ctx
            .read_response(Id::new(EDITOR_ID))
            .unwrap()
            .interact_rect;
        let row = h
            .query_all_by_role(egui::accesskit::Role::TextRun)
            .find(|n| {
                n.accesskit_node()
                    .value()
                    .is_some_and(|v| v.starts_with("TARGET"))
            })
            .expect("target row laid out")
            .rect();
        assert!(
            (row.center().y - view.center().y).abs() < 30.0,
            "row {row:?} not centered in {view:?}"
        );
    }
}

#[cfg(test)]
mod screenshot {
    use crate::app::AwezApp;
    use crate::config::{AppPaths, Settings};

    /// Renders the window in each colour scheme to `target/screenshot-*.png` for a visual check.
    /// Run with `cargo test --lib screenshot -- --ignored`.
    #[test]
    #[ignore]
    fn render_window() {
        use crate::config::ColorScheme;
        for (scheme, name) in [
            (ColorScheme::Blue, "blue"),
            (ColorScheme::Red, "red"),
            (ColorScheme::Gray, "gray"),
            (ColorScheme::Blue, "about"),
        ] {
            render(scheme, name);
        }
    }

    fn render(scheme: crate::config::ColorScheme, name: &str) {
        let dir = tempfile::tempdir().unwrap();
        let mut paths =
            AppPaths::with_roots(dir.path().join("config.toml"), dir.path().to_path_buf());
        let settings = Settings {
            theme: crate::config::ThemeChoice::Light,
            color_scheme: scheme,
            ..Settings::default()
        };
        paths.apply_settings(&settings);
        paths.ensure_dirs().unwrap();
        std::fs::write(paths.notes_dir.join("start.txt"), "Hello world\n第二行\n").unwrap();
        std::fs::write(paths.notes_dir.join("會議記錄.txt"), "x").unwrap();
        std::fs::write(paths.notes_dir.join("readme.md"), "x").unwrap();
        std::fs::create_dir(paths.notes_dir.join("專案")).unwrap();
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::Vec2::new(1000.0, 560.0))
            .build_eframe(|cc| AwezApp::new(cc, paths, settings));
        h.ctx.set_theme(egui::Theme::Light);
        if name == "about" {
            h.state_mut().show_about = true;
            h.state_mut().update_check = Some(Some(Ok(crate::update::UpdateInfo {
                latest: "2.0.5".into(),
                newer: true,
                page_url: crate::update::DOWNLOAD_PAGE.into(),
                notes: "v2.0.5 (2026-11-12)
- 範例更新說明"
                    .into(),
            })));
        }
        h.run();
        if name != "about" {
            // Show a selected row in the note list.
            let rel = crate::notes::RelPath::parse("會議記錄.txt").unwrap();
            h.state_mut().request_open(rel, None);
            h.run();
        }
        let img = h.render().unwrap();
        img.save(format!(
            "{}/target/screenshot-{name}.png",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
    }
}
