// SPDX-License-Identifier: MPL-2.0
//! What the system hears when it wants to end the app: at a shutdown, when the
//! user signs out, for an installer, and with Quit from the Dock.
use super::{rtf_loss::DIALOG, EditorController};
use crate::EditorWindow;
use maktab_kit::session::{self, Unsaved};
use std::{cell::RefCell, rc::Rc};

impl EditorController {
    /// None of these close the window the usual way. With unsaved work it asks
    /// as its close button does, and the session waits for the answer.
    pub fn hear_the_end(editor: &Rc<RefCell<Self>>, ui: &EditorWindow) {
        let (keeps, asked, leaves) = (
            Rc::downgrade(editor),
            Rc::downgrade(editor),
            Rc::downgrade(editor),
        );
        session::install(
            ui,
            move |ui, left| {
                let editor = keeps.upgrade();
                editor.is_none_or(|editor| Self::keep_now(&editor, ui, left))
            },
            move |ui| {
                let editor = asked.upgrade();
                editor.map_or(Unsaved::NOTHING, |editor| Self::unsaved(&editor, ui))
            },
            move |ui| {
                let editor = leaves.upgrade();
                editor.is_some_and(|editor| Self::is_closing(&editor, ui))
            },
        );
    }

    /// What closing the window now would lose or cut off. `keep_now` comes right
    /// before it, and has brought in what was typed and not applied.
    pub fn unsaved(editor: &RefCell<Self>, ui: &EditorWindow) -> Unsaved {
        let Ok(held) = editor.try_borrow() else {
            return Unsaved::of(true, false);
        };
        // It has asked already, before it agreed to the update.
        if held.is_update_installing(ui) {
            return Unsaved::NOTHING;
        }
        Unsaved::of(
            held.dirty() || held.stuck,
            crate::print::busy(ui) || held.naming || held.is_saving_to_close(ui),
        )
    }

    /// The question is open, or its save or a print job is not done.
    pub fn is_closing(editor: &RefCell<Self>, ui: &EditorWindow) -> bool {
        ui.get_unsaved_open()
            || crate::print::busy(ui)
            || editor
                .try_borrow()
                .is_ok_and(|held| held.is_saving_to_close(ui))
    }

    /// The answer was to save, and the document has no name yet. Where the system
    /// has no window for that, a dialog asks for the path. Or the file would not
    /// keep everything, and a dialog asks about that.
    fn is_saving_to_close(&self, ui: &EditorWindow) -> bool {
        self.closing && (self.naming || ["save", DIALOG].contains(&ui.get_dialog().as_str()))
    }
}
