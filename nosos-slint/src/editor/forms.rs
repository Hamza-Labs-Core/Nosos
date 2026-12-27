// SPDX-License-Identifier: MPL-2.0
//! A dialog or a field whose values the user changed and did not confirm yet, when
//! the window is about to close.
use super::EditorController;
use crate::EditorWindow;
use slint::{ComponentHandle, SharedString};
use std::cell::RefCell;

/// The dialog that is open, when it has values, and these as one text.
pub(super) fn values(ui: &EditorWindow) -> Option<(SharedString, String)> {
    let dialog = ui.get_dialog();
    let values = match dialog.as_str() {
        "link-edit" => format!(
            "{:?}",
            (
                ui.get_link_text(),
                ui.get_link_address(),
                ui.get_link_place()
            )
        ),
        "properties" => format!("{:?}", ui.get_metadata()),
        "text-language" => format!("{:?}", ui.get_languages()),
        "page-setup" => format!("{:?}", ui.get_page_form()),
        "art" if ui.get_art_form().mode != "compress" => format!("{:?}", ui.get_art_form()),
        "paragraph" => format!("{:?}", ui.get_paragraph_form()),
        "picture-describe" | "author" => ui.get_destination().into(),
        _ => return None,
    };
    Some((dialog, values))
}

impl EditorController {
    /// A dialog with values came up. What is different later, the user changed.
    pub(super) fn note_form(&mut self, ui: &EditorWindow) {
        self.form = values(ui);
    }

    /// Before the window closes: what the user changed in a dialog or a field and
    /// did not confirm goes into the document, as its button or Enter does, so that
    /// the question about unsaved changes counts it. `false` when it can not be
    /// used: the dialog stays, and says why. What is as it was does nothing.
    /// The question then says that such values are in it.
    pub(crate) fn settle(editor: &RefCell<Self>, ui: &EditorWindow) -> bool {
        let settled = Self::bring_in(editor, ui);
        if let Ok(mut editor) = editor.try_borrow_mut() {
            editor.stuck = !settled;
        }
        settled
    }

    fn bring_in(editor: &RefCell<Self>, ui: &EditorWindow) -> bool {
        if !ui.get_unsaved_open() {
            let brought = editor
                .try_borrow_mut()
                .is_ok_and(|mut editor| std::mem::take(&mut editor.brought));
            ui.set_brought_in(brought);
        }
        crate::composing::finish(ui.window());
        let run = |command: &str, value: SharedString| {
            ui.invoke_command(command.into(), value);
            let done = editor.try_borrow().is_ok_and(|e| e.said.is_none());
            if done {
                ui.set_brought_in(true);
            }
            done
        };
        if let Some(form) = values(ui) {
            let Ok(opened) = editor.try_borrow().map(|e| e.form.clone()) else {
                return false;
            };
            if opened.as_ref().is_none_or(|opened| *opened == form) {
                return true;
            }
            // The name is not in the document but in the settings, for every
            // window. No question asks about it and nothing undoes it, so only
            // the user's own Save keeps it.
            if form.0 == "author" {
                if let Ok(mut editor) = editor.try_borrow_mut() {
                    editor.sync(ui, Some(crate::settings::AUTHOR_WAITS));
                }
                ui.invoke_focus_dialog();
                return false;
            }
            let done = match form.0.as_str() {
                "properties" => run("properties-save", "".into()),
                "text-language" => run("language-save", "".into()),
                "link-edit" => run("link-save", "".into()),
                "page-setup" => run("page-setup-save", "".into()),
                "art" => run("art-apply", "".into()),
                "paragraph" => run("paragraph-save", "".into()),
                _ => run("write", ui.get_destination()),
            };
            if ui.get_dialog().is_empty() {
                ui.invoke_focus_dialog();
            }
            return done;
        }
        let command = ui.get_unsent();
        // A field of a panel that is gone has nothing. The question about a link
        // leaves the fields beside it.
        let (place, dialog) = (ui.get_unsent_in(), ui.get_dialog());
        let is_there = place == dialog || (place.is_empty() && dialog == "link");
        let is_there = is_there && (command != "picture-centimeters" || ui.get_picture().shown);
        command.is_empty() || !is_there || run(&command, ui.get_unsent_value())
    }
}
