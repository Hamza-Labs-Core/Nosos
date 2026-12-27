// SPDX-License-Identifier: MPL-2.0
//! Translate local style properties to and from the bilingual sheet.
use super::styles::called;
use super::*;
use crate::StyleForm;
use nosos_core::edit::StyleDefinition;
use nosos_core::{StyleKind, Styles};
use slint::Model;

const BAD: &str = "invalid style settings";
const ALIGN: [&str; 8] = [
    "",
    "left",
    "center",
    "right",
    "both",
    "start",
    "end",
    "distribute",
];

fn flag(value: Option<bool>) -> i32 {
    match value {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    }
}
fn setting(index: i32) -> Option<bool> {
    (index > 0).then_some(index == 1)
}
fn number(value: Option<f32>) -> SharedString {
    value.map(|v| v.to_string()).unwrap_or_default().into()
}
fn points(text: &str) -> Result<Option<f32>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let ascii: String = text
        .chars()
        .map(|c| match c {
            '٠'..='٩' => (b'0' + (c as u32 - '٠' as u32) as u8) as char,
            '٫' | ',' => '.',
            '−' => '-',
            _ => c,
        })
        .collect();
    ascii.parse().map(Some).map_err(|_| BAD)
}

fn form(styles: &Styles, key: &str, d: &StyleDefinition, ar: bool) -> Result<StyleForm> {
    let none = if ar { "بلا" } else { "None" };
    let mut ids: [Vec<SharedString>; 2] = [vec!["".into()], vec!["".into()]];
    let mut labels: [Vec<SharedString>; 2] = [vec![none.into()], vec![none.into()]];
    for style in styles.list()? {
        if !style.id.is_empty() {
            let i = usize::from(style.kind == StyleKind::Character);
            ids[i].push(style.id.as_ref().into());
            labels[i].push(called(&style.name, ar).into());
        }
    }
    // A linked or default character style may not appear in the gallery.
    let mut index = |i: usize, id: &str| {
        if let Some(at) = ids[i].iter().position(|v| v.as_str() == id) {
            return at as i32;
        }
        ids[i].push(id.into());
        labels[i].push(styles.name(id).map_or(id, |name| name.as_ref()).into());
        ids[i].len() as i32 - 1
    };
    let base = index(usize::from(d.character), &d.based_on);
    let following = index(0, &d.next);
    let [p, c] = labels;
    let [pid, cid] = ids;
    Ok(StyleForm {
        key: key.into(),
        name: d.name.as_str().into(),
        kind: i32::from(d.character),
        base,
        following,
        paragraphs: model(p),
        characters: model(c),
        paragraph_ids: model(pid),
        character_ids: model(cid),
        outline: d.outline.map_or(0, |v| i32::from(v) + 1),
        alignment: ALIGN
            .iter()
            .position(|v| *v == d.align)
            .map_or(-1, |v| v as i32),
        direction: flag(d.bidi),
        latin: d.latin.as_str().into(),
        arabic: d.arabic.as_str().into(),
        size: number(d.size),
        cs_size: number(d.cs_size),
        ink: d
            .color
            .map(|[r, g, b]| format!("#{r:02X}{g:02X}{b:02X}"))
            .unwrap_or_default()
            .into(),
        bold: flag(d.bold),
        italic: flag(d.italic),
        underline: flag(d.underline),
        before: number(d.spacing[0]),
        after: number(d.spacing[1]),
        line: number(d.spacing[2]),
        start_indent: number(d.indent[0]),
        end_indent: number(d.indent[1]),
        first: number(d.indent[2]),
    })
}

fn read_form(f: StyleForm, mut d: StyleDefinition) -> Result<StyleDefinition> {
    d.character = f.kind == 1;
    d.name = f.name.trim().into();
    let ids = if d.character {
        &f.character_ids
    } else {
        &f.paragraph_ids
    };
    d.based_on = ids.row_data(f.base as usize).ok_or(BAD)?.to_string();
    if !d.character {
        d.next = ids.row_data(f.following as usize).ok_or(BAD)?.to_string();
        d.outline = (f.outline > 0).then(|| (f.outline - 1) as u8);
        if let Some(value) = ALIGN.get(f.alignment as usize) {
            d.align = (*value).into()
        }
        d.bidi = setting(f.direction);
        d.spacing = [points(&f.before)?, points(&f.after)?, points(&f.line)?];
        d.indent = [
            points(&f.start_indent)?,
            points(&f.end_indent)?,
            points(&f.first)?,
        ];
    }
    d.latin = f.latin.trim().into();
    d.arabic = f.arabic.trim().into();
    d.size = points(&f.size)?;
    d.cs_size = points(&f.cs_size)?;
    d.bold = setting(f.bold);
    d.italic = setting(f.italic);
    d.underline = setting(f.underline);
    let ink = f.ink.trim();
    d.color = if ink.is_empty() {
        None
    } else {
        let hex = ink.strip_prefix('#').unwrap_or(ink);
        if hex.len() != 6 || !hex.bytes().all(|v| v.is_ascii_hexdigit()) {
            return Err(BAD);
        }
        let [_, r, g, b] = u32::from_str_radix(hex, 16).map_err(|_| BAD)?.to_be_bytes();
        Some([r, g, b])
    };
    Ok(d)
}

impl EditorController {
    pub(super) fn manage_style(&mut self, ui: &EditorWindow, cmd: &str, arg: &str) -> Result<()> {
        self.edit.ensure_editable()?;
        let ar = ui.get_ui_rtl();
        let key = match cmd {
            "style-new" => String::new(),
            "style-save" => ui.get_style_form().key.to_string(),
            _ => arg.into(),
        };
        let mut d = self.edit.style_definition(&key)?;
        match cmd {
            "style-new" | "style-edit" => {
                ui.set_style_form(form(&self.edit.styles(), &key, &d, ar)?);
                ui.set_dialog("style-edit".into());
                return Ok(());
            }
            "style-update" => {
                let start = self.cursor.range.ordered().0;
                let p = match self.edit.document().blocks.get(start.block) {
                    Some(Block::Paragraph(p)) => p.as_ref(),
                    _ => self.paragraph()?,
                };
                d.match_selection(&p.format, &self.run()?);
            }
            _ => d = read_form(ui.get_style_form(), d)?,
        }
        if !self.signature_told && self.edit.document().is_signed() {
            self.signature_told = true;
            return Err(SIGN_FIRST);
        }
        self.keep_place(|e| e.edit.define_style(&key, &d))?;
        self.typing = None;
        self.hint = Some(match (ar, key.is_empty()) {
            (true, true) => "تم إنشاء النمط.",
            (true, false) => "تم تحديث النمط.",
            (false, true) => "Style created.",
            (false, false) => "Style updated.",
        });
        ui.set_dialog("".into());
        Ok(())
    }
}
