// SPDX-License-Identifier: MPL-2.0
//! The bilingual command model in editor.slint also supplies the names
//! announced for the corresponding dialogs. Rows are found by name, so
//! commands added before them do not matter.
use crate::{EditorWindow, PaletteItem};
use slint::Model;

pub(crate) fn word_tool(ui: &EditorWindow, tool: &str) -> Option<PaletteItem> {
    let name = match tool {
        "save-block" => "Save selection as building block…",
        "insert-block" => "Insert building block…",
        "cover" => "Cover page…",
        "sort" => "Sort paragraphs or rows…",
        "formula" => "Table formula…",
        "to-table" => "Text to table…",
        "to-text" => "Table to text…",
        "frame" => "Drop cap and text frame…",
        "envelope" => "Envelopes…",
        "labels" => "Label sheets…",
        _ => return None,
    };
    ui.get_commands().iter().find(|item| item.en == name)
}
