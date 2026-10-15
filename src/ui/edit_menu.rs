//! Right-click edit menu for text fields: 剪下 / 複製 / 貼上 / 刪除 / 全選.

use crate::i18n::Strings;
use egui::text::{CCursor, CCursorRange};
use egui::{Button, Response, Ui};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditAction {
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
}

/// Show the context menu on `resp`; returns the chosen action.
/// Cut / Paste / Delete are disabled for read-only text.
pub fn show(
    resp: &Response,
    t: &Strings,
    editable: bool,
    has_selection: bool,
) -> Option<EditAction> {
    let mut chosen = None;
    resp.context_menu(|ui: &mut Ui| {
        ui.set_min_width(180.0);
        let mut item = |ui: &mut Ui, label: &str, shortcut: &str, enabled: bool, a: EditAction| {
            let b = Button::new(label).shortcut_text(shortcut);
            if ui.add_enabled(enabled, b).clicked() {
                chosen = Some(a);
                ui.close();
            }
        };
        item(
            ui,
            t.cut,
            "Ctrl+X",
            editable && has_selection,
            EditAction::Cut,
        );
        item(ui, t.copy, "Ctrl+C", has_selection, EditAction::Copy);
        item(ui, t.paste, "Ctrl+V", editable, EditAction::Paste);
        item(
            ui,
            t.delete,
            "Del",
            editable && has_selection,
            EditAction::Delete,
        );
        ui.separator();
        item(ui, t.select_all, "Ctrl+A", true, EditAction::SelectAll);
    });
    chosen
}

fn byte_at(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

fn clipboard_text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

/// Apply `action` to `text` with the current selection `sel` (char range).
/// Returns the new selection (char range) and whether the text changed.
pub fn apply(
    ctx: &egui::Context,
    action: EditAction,
    text: &mut String,
    sel: std::ops::Range<usize>,
    editable: bool,
) -> (std::ops::Range<usize>, bool) {
    let total = text.chars().count();
    let sel = sel.start.min(total)..sel.end.min(total);
    let (b0, b1) = (byte_at(text, sel.start), byte_at(text, sel.end));
    match action {
        EditAction::Copy => {
            if b0 < b1 {
                ctx.copy_text(text[b0..b1].to_string());
            }
            (sel, false)
        }
        EditAction::Cut if editable && b0 < b1 => {
            ctx.copy_text(text[b0..b1].to_string());
            text.replace_range(b0..b1, "");
            (sel.start..sel.start, true)
        }
        EditAction::Delete if editable && b0 < b1 => {
            text.replace_range(b0..b1, "");
            (sel.start..sel.start, true)
        }
        EditAction::Paste if editable => match clipboard_text() {
            Some(clip) if !clip.is_empty() => {
                text.replace_range(b0..b1, &clip);
                let end = sel.start + clip.chars().count();
                (end..end, true)
            }
            _ => (sel, false),
        },
        EditAction::SelectAll => (0..total, false),
        _ => (sel, false),
    }
}

/// Store a selection into a TextEdit's state.
pub fn set_selection(ctx: &egui::Context, id: egui::Id, sel: std::ops::Range<usize>) {
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    state.cursor.set_char_range(Some(CCursorRange::two(
        CCursor::new(sel.start),
        CCursor::new(sel.end),
    )));
    egui::TextEdit::store_state(ctx, id, state);
}

/// Current selection of a TextEdit (char range), empty at the cursor if none.
pub fn selection(ctx: &egui::Context, id: egui::Id) -> std::ops::Range<usize> {
    egui::TextEdit::load_state(ctx, id)
        .and_then(|s| s.cursor.char_range())
        .map(|r| {
            let r = r.as_sorted_char_range();
            r.start.0..r.end.0
        })
        .unwrap_or(0..0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_delete_select_all() {
        let ctx = egui::Context::default();
        let mut s = String::from("中文abc");
        let (sel, changed) = apply(&ctx, EditAction::Cut, &mut s, 1..3, true);
        assert!(changed);
        assert_eq!(s, "中bc");
        assert_eq!(sel, 1..1);
        let (sel, _) = apply(&ctx, EditAction::SelectAll, &mut s, 0..0, true);
        assert_eq!(sel, 0..3);
        let (_, changed) = apply(&ctx, EditAction::Delete, &mut s, 0..1, true);
        assert!(changed);
        assert_eq!(s, "bc");
        // Read-only text is never modified.
        let (_, changed) = apply(&ctx, EditAction::Delete, &mut s, 0..2, false);
        assert!(!changed);
        assert_eq!(s, "bc");
    }

    #[test]
    fn selection_is_read_from_stored_state_without_focus() {
        let ctx = egui::Context::default();
        let id = egui::Id::new("t");
        assert_eq!(selection(&ctx, id), 0..0);
        set_selection(&ctx, id, 2..5);
        // Nothing has focus here (as when the context menu is open).
        assert_eq!(selection(&ctx, id), 2..5);
        let mut s = String::from("唯讀的內容可以複製");
        let (sel, changed) = apply(&ctx, EditAction::Copy, &mut s, 2..5, false);
        assert_eq!((sel, changed), (2..5, false));
    }
}
