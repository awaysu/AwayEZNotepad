//! The Todo button (opens `start.txt`, like the C# "📋 代辦事項" button).

use super::icons::{Icon, icon_label};
use super::theme;
use crate::app::AwezApp;
use egui::{Button, Ui};

impl AwezApp {
    pub(crate) fn todo_button(&mut self, ui: &mut Ui) {
        let t = self.t();
        let button = Button::new(icon_label(Icon::Todo, 18.0, t.todo, theme::accent(), true))
            .corner_radius(6.0);
        let r = ui
            .add_sized([ui.available_width(), 36.0], button)
            .on_hover_text("Ctrl+T");
        if r.clicked() {
            self.open_todo();
        }
    }
}
