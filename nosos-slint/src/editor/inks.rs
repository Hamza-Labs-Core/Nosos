// SPDX-License-Identifier: MPL-2.0
//! The panel of colours: those of the document's theme, the common ones, the
//! ones chosen last, and any other.
use super::*;
use crate::{InkTile, InkTools, TypedInk};
use nosos_core::{Color, ThemeColor};

/// What was typed is no colour.
pub(super) const BAD_INK: &str = "invalid ink";
/// The colours chosen last that are kept: one row.
const RECENT: usize = 10;
/// Automatic text on white paper.
const AUTOMATIC: Color = [8; 3];

/// The common colours, in two rows of ten, with their names.
const COMMON: [(Color, &str, &str); 20] = [
    ([0x00, 0x00, 0x00], "Black", "أسود"),
    ([0x40, 0x40, 0x40], "Dark gray", "رمادي داكن"),
    ([0x7f, 0x7f, 0x7f], "Gray", "رمادي"),
    ([0xa6, 0xa6, 0xa6], "Medium gray", "رمادي متوسط"),
    ([0xd9, 0xd9, 0xd9], "Light gray", "رمادي فاتح"),
    ([0xff, 0xff, 0xff], "White", "أبيض"),
    ([0x7b, 0x3f, 0x00], "Brown", "بني"),
    ([0x00, 0x80, 0x80], "Teal", "أزرق مخضر"),
    ([0xe8, 0x3e, 0x8c], "Pink", "وردي"),
    ([0x70, 0x58, 0xe8], "Violet", "بنفسجي"),
    ([0xc0, 0x00, 0x00], "Dark red", "أحمر داكن"),
    ([0xff, 0x00, 0x00], "Red", "أحمر"),
    ([0xff, 0xc0, 0x00], "Orange", "برتقالي"),
    ([0xff, 0xff, 0x00], "Yellow", "أصفر"),
    ([0x92, 0xd0, 0x50], "Light green", "أخضر فاتح"),
    ([0x00, 0xb0, 0x50], "Green", "أخضر"),
    ([0x00, 0xb0, 0xf0], "Light blue", "أزرق فاتح"),
    ([0x00, 0x70, 0xc0], "Blue", "أزرق"),
    ([0x00, 0x20, 0x60], "Dark blue", "أزرق داكن"),
    ([0x70, 0x30, 0xa0], "Purple", "أرجواني"),
];

pub(super) fn digits([r, g, b]: Color) -> String {
    format!("{r:02x}{g:02x}{b:02x}")
}
/// The colour of six digits, or of three as on the web, with or without `#`.
pub(super) fn read(text: &str) -> Option<Color> {
    let text = text.trim();
    let text = text.strip_prefix('#').unwrap_or(text);
    if !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(text, 16).ok()?;
    match text.len() {
        6 => Some([(value >> 16) as u8, (value >> 8) as u8, value as u8]),
        3 => Some([8, 4, 0].map(|at| (value >> at & 15) as u8 * 17)),
        _ => None,
    }
}
fn shown([r, g, b]: Color) -> slint::Color {
    slint::Color::from_rgb_u8(r, g, b)
}

/// What a colour of the theme is called, as in Word.
fn theme_name(color: &ThemeColor, arabic: bool) -> String {
    let (en, ar) = match color.name {
        "background1" => ("Background 1", "الخلفية 1"),
        "text1" => ("Text 1", "النص 1"),
        "background2" => ("Background 2", "الخلفية 2"),
        "text2" => ("Text 2", "النص 2"),
        "accent1" => ("Accent 1", "التمييز 1"),
        "accent2" => ("Accent 2", "التمييز 2"),
        "accent3" => ("Accent 3", "التمييز 3"),
        "accent4" => ("Accent 4", "التمييز 4"),
        "accent5" => ("Accent 5", "التمييز 5"),
        _ => ("Accent 6", "التمييز 6"),
    };
    let part = color.lighter.unsigned_abs();
    match (color.lighter, arabic) {
        (0, false) => en.into(),
        (0, true) => ar.into(),
        (1.., false) => format!("{en}, {part}% lighter"),
        (_, false) => format!("{en}, {part}% darker"),
        (1.., true) => format!("{ar}، أفتح بنسبة {part}%"),
        (_, true) => format!("{ar}، أغمق بنسبة {part}%"),
    }
}

/// What the panel asks about colours.
pub(super) fn attach(ui: &EditorWindow) {
    let window = ui.as_weak();
    ui.global::<crate::Fields>().on_is_away(move || {
        let window = window.upgrade();
        window.is_some_and(|ui| crate::composing::is_away(ui.window()))
    });
    let tools = ui.global::<InkTools>();
    tools.on_digits(|c| digits([c.red(), c.green(), c.blue()]).to_uppercase().into());
    tools.on_read(|text| {
        let color = read(&text);
        TypedInk {
            ok: color.is_some(),
            ink: color.map(shown).unwrap_or_default(),
        }
    });
}

impl EditorController {
    pub(super) fn ink_command(&mut self, ui: &EditorWindow, cmd: &str, arg: &str) -> Result<()> {
        let mut patch = RunFormatPatch::default();
        match cmd {
            "colors" => {
                self.edit.ensure_editable()?;
                self.show_inks(ui);
                ui.set_dialog("colors".into());
                return Ok(());
            }
            "ink-auto" => patch.color = Some(None),
            "ink-theme" => {
                let at = arg.parse::<usize>().map_err(|_| BAD_INK)?;
                let colors = &self.body().document().theme_colors;
                patch.theme_color = Some(*colors.get(at).ok_or(BAD_INK)?);
            }
            _ => patch.color = Some(Some(read(arg).ok_or(BAD_INK)?)),
        }
        let own = patch.color.flatten();
        self.restyle(patch, Default::default())?;
        if ui.get_dialog() == "colors" {
            ui.set_dialog("".into());
            let own = own.filter(|own| COMMON.iter().all(|(common, ..)| common != own));
            if let (Some(own), Some(folder)) = (own, self.settings.as_deref()) {
                let mut recent = crate::settings::inks(folder);
                recent.retain(|ink| *ink != own);
                recent.insert(0, own);
                recent.truncate(RECENT);
                crate::settings::keep_inks(folder, &recent);
            }
        }
        Ok(())
    }

    /// Fill the panel, with the colour of the text chosen in it.
    pub(super) fn show_inks(&self, ui: &EditorWindow) {
        let arabic = ui.get_ui_rtl();
        let format = self.run().unwrap_or_default();
        let theme = &self.body().document().theme_colors;
        let named = format.color_in_theme();
        // Pieces of the text that differ have no colour in common.
        let [.., mixed] = self.differences(0);
        // The same colour can be there twice: one of them is the one in use.
        let current = theme
            .iter()
            .position(|t| !mixed && named.is_some() && format.color == Some(t.color));
        let mut tiles: Vec<InkTile> = theme
            .iter()
            .enumerate()
            .map(|(i, color)| InkTile {
                ink: shown(color.color),
                name: theme_name(color, arabic).into(),
                command: "ink-theme".into(),
                value: i.to_string().into(),
                now: current == Some(i),
            })
            .collect();
        let rows = tiles.len() / 10;
        let own = format.color.filter(|_| !mixed && named.is_none());
        let mut plain = |color: Color, name: String| {
            tiles.push(InkTile {
                ink: shown(color),
                name: name.into(),
                command: "ink".into(),
                value: digits(color).into(),
                now: own == Some(color),
            })
        };
        for (color, en, ar) in COMMON {
            plain(color, if arabic { ar } else { en }.into());
        }
        let folder = self.settings.as_deref();
        for color in folder.map(crate::settings::inks).unwrap_or_default() {
            plain(color, format!("#{}", digits(color).to_uppercase()));
        }
        // Enter takes what the text has: a tile, -1 for automatic, or -2 for
        // nothing, when it has several colours or one that has no tile.
        let chosen = match tiles.iter().position(|tile| tile.now) {
            Some(at) => at as i32,
            None if format.color.is_none() && !mixed => -1,
            None => -2,
        };
        ui.set_ink_theme_rows(rows as i32);
        ui.set_ink_rows(tiles.len().div_ceil(10) as i32);
        ui.set_ink_tiles(model(tiles));
        ui.set_ink_chosen(chosen);
    }

    pub(super) fn ink(format: &Format) -> slint::Color {
        shown(format.color.unwrap_or(AUTOMATIC))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_is_read_as_on_the_web() {
        assert_eq!(read("2F5496"), Some([0x2f, 0x54, 0x96]));
        assert_eq!(read(" #2f5496 "), Some([0x2f, 0x54, 0x96]));
        assert_eq!(read("#fa0"), Some([0xff, 0xaa, 0]));
        for text in ["", "#", "red", "12345", "1234567", "+12345"] {
            assert_eq!(read(text), None, "{text}");
        }
    }
}
