// SPDX-License-Identifier: MPL-2.0
//! Command IDs are one-based. The bilingual command model in editor.slint
//! also supplies the names announced for the corresponding dialogs.
use crate::{EditorWindow, PaletteItem};
use slint::Model;

pub(crate) fn word_tool(ui: &EditorWindow, tool: &str) -> Option<PaletteItem> {
    let id = match tool {
        "save-block" => 201,
        "insert-block" => 202,
        "cover" => 203,
        "sort" => 204,
        "formula" => 205,
        "to-table" => 206,
        "to-text" => 207,
        "frame" => 208,
        "envelope" => 209,
        "labels" => 210,
        _ => return None,
    };
    ui.get_commands().row_data(id - 1)
}
