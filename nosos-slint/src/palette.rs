// SPDX-License-Identifier: MPL-2.0
//! Command IDs are one-based. The bilingual command model in editor.slint
//! also supplies the names announced for the corresponding dialogs.
use crate::{EditorWindow, PaletteItem};
use slint::Model;

pub(crate) fn word_tool(ui: &EditorWindow, tool: &str) -> Option<PaletteItem> {
    let id = match tool {
        "save-block" => 199,
        "insert-block" => 200,
        "cover" => 201,
        "sort" => 202,
        "formula" => 203,
        "to-table" => 204,
        "to-text" => 205,
        "frame" => 206,
        "envelope" => 207,
        "labels" => 208,
        _ => return None,
    };
    ui.get_commands().row_data(id - 1)
}
