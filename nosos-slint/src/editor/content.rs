// SPDX-License-Identifier: MPL-2.0
//! The dialog of the content controls. Nothing that is in them is logged.
use super::*;
use crate::ContentForm;
use nosos_core::scholar::{ContentControl, ContentKind};

const BAD: &str = "invalid content control";
/// In the order of the dialog.
const KINDS: [ContentKind; 5] = [
    ContentKind::Rich,
    ContentKind::Plain,
    ContentKind::Picture,
    ContentKind::Repeating,
    ContentKind::Other,
];

fn told(control: &ContentControl, arabic: bool) -> SharedString {
    let kind = match (control.kind, arabic) {
        (ContentKind::Rich, true) => "نص منسّق",
        (ContentKind::Rich, false) => "Rich text",
        (ContentKind::Plain, true) => "نص عادي",
        (ContentKind::Plain, false) => "Plain text",
        (ContentKind::Picture, true) => "صورة",
        (ContentKind::Picture, false) => "Picture",
        (ContentKind::Repeating, true) => "مقطع متكرر",
        (ContentKind::Repeating, false) => "Repeating section",
        (_, true) => "حقل نموذج",
        (_, false) => "Form field",
    };
    let name = [&control.title, &control.tag]
        .into_iter()
        .find(|s| !s.is_empty());
    name.map_or_else(|| kind.into(), |name| format!("{kind} · {name}").into())
}
fn form_of(control: &ContentControl, choice: usize) -> ContentForm {
    ContentForm {
        choice: choice as i32,
        kind: KINDS
            .iter()
            .position(|k| *k == control.kind)
            .unwrap_or(KINDS.len() - 1) as i32,
        title: control.title.as_str().into(),
        tag: control.tag.as_str().into(),
        text: control.text.as_str().into(),
        prompt: control.prompt,
        keep: control.keep,
        fixed: control.fixed,
        lines: control.lines,
        file: "".into(),
        items: control.items as i32,
        item: control.item as i32 + 1,
        held: model(
            (0..control.items)
                .map(|i| control.held.contains(&i))
                .collect(),
        ),
    }
}
fn control_of(form: &ContentForm) -> Result<ContentControl> {
    Ok(ContentControl {
        kind: *KINDS.get(form.kind as usize).ok_or(BAD)?,
        title: form.title.trim().into(),
        tag: form.tag.trim().into(),
        keep: form.keep,
        fixed: form.fixed,
        lines: form.lines,
        prompt: form.prompt,
        text: form.text.replace("\r\n", "\n"),
        ..Default::default()
    })
}
/// The picture of the file that is named, or nothing when none is.
fn picture(form: &ContentForm) -> Result<Option<Arc<[u8]>>> {
    let path = form.file.trim().trim_matches('"');
    if path.is_empty() {
        return Ok(None);
    }
    let path = Path::new(path);
    if !has_extension(path, &crate::photo::ENDINGS) {
        return Err(nosos_core::edit::NOT_A_PICTURE);
    }
    let photo = crate::photo::Source::File(path.to_owned()).prepare()?;
    Ok(Some(photo.data))
}

impl EditorController {
    /// Show the controls of the document, with this one chosen, or the one
    /// that has the caret, or else what a new one needs.
    fn list_contents(&self, ui: &EditorWindow, chosen: Option<usize>) -> Result<()> {
        let arabic = ui.get_ui_rtl();
        let caret = self.cursor.range.focus;
        let (controls, current) = self.edit.content_controls(Some(caret))?;
        let mut names: Vec<SharedString> = vec![if arabic {
            "عنصر تحكم جديد"
        } else {
            "New control"
        }
        .into()];
        names.extend(controls.iter().map(|c| told(c, arabic)));
        ui.set_content_names(model(names));
        let choice = chosen.unwrap_or_else(|| current.map_or(0, |i| i + 1));
        let shown = choice.checked_sub(1).and_then(|i| controls.get(i));
        ui.set_content_form(match shown {
            Some(control) => form_of(control, choice),
            None => form_of(&ContentControl::default(), 0),
        });
        Ok(())
    }

    pub(super) fn content_command(
        &mut self,
        ui: &EditorWindow,
        open: bool,
        action: &str,
    ) -> Result<()> {
        if self.in_margin() || self.restricted || self.view_only.is_some() {
            return Err(RESTRICTED);
        }
        if open {
            self.leave_picture();
            self.list_contents(ui, None)?;
            ui.set_dialog("content-control".into());
            return Ok(());
        }
        let form = ui.get_content_form();
        let index = (form.choice as usize).checked_sub(1);
        let item = (form.item as usize).saturating_sub(1);
        let mut keep = None;
        match (action, index) {
            ("select", _) => {
                return self.list_contents(ui, Some(form.choice as usize));
            }
            ("apply", None) => {
                if self.cursor.cell.is_some() {
                    return Err(RESTRICTED);
                }
                let image = picture(&form)?;
                self.edit.insert_content(
                    self.cursor.range,
                    &control_of(&form)?,
                    image.as_deref(),
                )?;
            }
            ("apply", Some(index)) => self.edit.change_content(index, &control_of(&form)?)?,
            ("picture", Some(index)) => {
                let image = picture(&form)?.ok_or(nosos_core::edit::NOT_A_PICTURE)?;
                self.edit.content_picture(index, &image)?;
            }
            ("item-add" | "item-copy", Some(index)) => {
                self.edit.add_item(index, item, action == "item-copy")?;
                keep = Some((index, item + 1));
            }
            ("item-remove", Some(index)) => {
                self.edit.remove_item(index, item)?;
                keep = Some((index, item.saturating_sub(1)));
            }
            ("unwrap", Some(index)) => self.edit.unwrap_content(index)?,
            _ => return Err(BAD),
        }
        // The text around the caret may be another one now.
        let caret = self.cursor.range.focus;
        let block = caret.block.min(self.edit.block_count() - 1);
        self.cursor.cell = None;
        self.caret_at(DocPos::new(block, 0));
        if block == caret.block && self.text().is_ok_and(|t| t.is_char_boundary(caret.offset)) {
            self.caret_at(caret);
        }
        if let Some((index, item)) = keep {
            self.list_contents(ui, Some(index + 1))?;
            let mut form = ui.get_content_form();
            form.item = item as i32 + 1;
            ui.set_content_form(form);
        } else {
            ui.set_dialog("".into());
        }
        Ok(())
    }
}
