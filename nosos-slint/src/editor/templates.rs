// SPDX-License-Identifier: MPL-2.0
use super::{EditSession, EditorController, Result, NO_WINDOW};

fn document(id: &str) -> Result<&'static [u8]> {
    match id {
        "en0" => Ok(include_bytes!("../../../assets/templates/en0.docx")),
        "en1" => Ok(include_bytes!("../../../assets/templates/en1.docx")),
        "en2" => Ok(include_bytes!("../../../assets/templates/en2.docx")),
        "en3" => Ok(include_bytes!("../../../assets/templates/en3.docx")),
        "en4" => Ok(include_bytes!("../../../assets/templates/en4.docx")),
        "en5" => Ok(include_bytes!("../../../assets/templates/en5.docx")),
        "ar0" => Ok(include_bytes!("../../../assets/templates/ar0.docx")),
        "ar1" => Ok(include_bytes!("../../../assets/templates/ar1.docx")),
        "ar2" => Ok(include_bytes!("../../../assets/templates/ar2.docx")),
        "ar3" => Ok(include_bytes!("../../../assets/templates/ar3.docx")),
        "ar4" => Ok(include_bytes!("../../../assets/templates/ar4.docx")),
        "ar5" => Ok(include_bytes!("../../../assets/templates/ar5.docx")),
        _ => Err("invalid selection"),
    }
}

impl EditorController {
    /// Keep the original package for lossless saves, with no source path.
    pub fn from_template(id: &str) -> Result<Self> {
        let mut edit = EditSession::open(document(id)?)?;
        edit.ensure_editable()?;
        edit.mark_unsaved();
        let mut editor = Self::new(edit, None)?;
        // It starts a new document, in the format the user chose for these.
        editor.fresh = true;
        // One of the twelve names above, not a file of the user.
        tracing::info!(
            template = id,
            rtl = editor.starts_rtl(),
            "New document created from a built-in template"
        );
        Ok(editor)
    }

    /// Whether the line with the caret goes from right to left.
    pub(super) fn starts_rtl(&self) -> bool {
        self.current()
            .and_then(|at| self.body_line(at))
            .is_some_and(|src| self.line(&src).line.rtl)
    }

    pub(super) fn open_template(&mut self, id: &str) -> Result<()> {
        if self.untouched() {
            let next = Self::from_template(id)?;
            self.go_on_with(next);
        } else {
            document(id)?;
            std::env::current_exe()
                .and_then(|exe| {
                    std::process::Command::new(exe)
                        .arg(format!("--template={id}"))
                        .spawn()
                })
                .map_err(|_| NO_WINDOW)?;
        }
        self.late.clear();
        self.recent.stop();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nosos_core::{write::write_docx, Block};

    #[test]
    fn builtins_are_editable_unsaved_copies() {
        for lang in ["ar", "en"] {
            for i in 0..6 {
                let id = format!("{lang}{i}");
                let editor = EditorController::from_template(&id).unwrap();
                assert!(editor.place().is_none() && editor.dirty());
                assert!(editor.view_only.is_none());
                let doc = editor.edit.document();
                assert!(doc.blocks.iter().any(|b| matches!(b, Block::Table(_))));
                assert!(
                    matches!(&doc.blocks[0], Block::Paragraph(p) if p.format.bidi == Some(lang=="ar"))
                );
                let saved = write_docx(doc).unwrap();
                EditSession::open(&saved)
                    .unwrap()
                    .ensure_editable()
                    .unwrap();
            }
        }
        assert!(document("../example").is_err());
    }
}
