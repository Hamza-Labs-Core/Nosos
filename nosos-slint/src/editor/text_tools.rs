// SPDX-License-Identifier: MPL-2.0
//! The tools that clean up text, for what is selected, or else for the
//! paragraph with the caret.
use super::*;
use nosos_core::edit::{ParagraphAt, TextMatch, TextTool};

/// Pieces of text that were changed, each with its new range.
pub(super) type Changed = [(TextMatch, Range<usize>)];

/// Where a place in a paragraph is once these pieces were changed.
pub(super) fn moved(changed: &Changed, at: ParagraphAt, offset: usize) -> usize {
    let mut place = offset;
    for (old, new) in changed.iter().filter(|(old, _)| old.at == at) {
        if old.end <= offset {
            place = new.end + (offset - old.end);
        } else if old.start < offset {
            place = new.end;
        }
    }
    place
}

/// What is said after a tool was used, and when there was nothing to change.
fn told(tool: TextTool, any: bool, arabic: bool) -> &'static str {
    let (done, none) = match (tool, arabic) {
        (TextTool::AddTashkeel, true) => (
            "أُضيف التشكيل إلى كلمات شائعة. راجعه قبل اعتماده.",
            "لا توجد هنا كلمات شائعة ينقصها التشكيل.",
        ),
        (TextTool::AddTashkeel, false) => (
            "Vowel marks were added to common words. Check them before you rely on them.",
            "There are no common words without vowel marks here.",
        ),
        (TextTool::RemoveTashkeel, true) => ("أُزيل التشكيل.", "لا يوجد تشكيل هنا."),
        (TextTool::RemoveTashkeel, false) => (
            "Arabic vowel marks were removed.",
            "There are no Arabic vowel marks here.",
        ),
        (TextTool::RemoveTatweel, true) => ("أُزيلت الكشيدة.", "لا توجد كشيدة هنا."),
        (TextTool::RemoveTatweel, false) => (
            "Kashida (tatweel) was removed.",
            "There is no kashida (tatweel) here.",
        ),
        (TextTool::Spaces, true) => ("أُزيلت المسافات الزائدة.", "لا توجد مسافات زائدة هنا."),
        (TextTool::Spaces, false) => (
            "Extra spaces were removed.",
            "There are no extra spaces here.",
        ),
        (TextTool::Punctuation, true) => (
            "صُحّحت علامات الترقيم العربية.",
            "علامات الترقيم العربية هنا صحيحة.",
        ),
        (TextTool::Punctuation, false) => (
            "Arabic punctuation was fixed.",
            "The Arabic punctuation here needs no change.",
        ),
    };
    if any {
        done
    } else {
        none
    }
}

impl EditorController {
    pub(super) fn text_command(&mut self, ui: &EditorWindow, name: &str) -> Result<()> {
        let tool = TextTool::named(name).ok_or("unknown command")?;
        let done = self.use_text_tool(tool)?;
        self.hint = Some(told(tool, !done.is_empty(), ui.get_ui_rtl()));
        self.log_feature("text clean-up");
        Ok(())
    }

    /// Use a tool on the text in hand. What was selected stays selected.
    pub(super) fn use_text_tool(
        &mut self,
        tool: TextTool,
    ) -> Result<Vec<(TextMatch, Range<usize>)>> {
        let parts = self.text_in_hand()?;
        let done = self.edit.tidy_text(&parts, tool)?;
        tracing::debug!(
            ?tool,
            parts = parts.len(),
            changes = done.len(),
            "text tool"
        );
        self.follow_text(&done);
        Ok(done)
    }

    /// Change between capitals and small letters.
    pub(super) fn turn_case(&mut self, how: &str) -> Result<()> {
        use nosos_core::edit::ChangeCase;
        let mode = match how {
            "cycle" | "" => ChangeCase::Cycle,
            "sentence" => ChangeCase::Sentence,
            "lower" => ChangeCase::Lower,
            "upper" => ChangeCase::Upper,
            "words" => ChangeCase::Words,
            "toggle" => ChangeCase::Toggle,
            _ => return Err("unknown command"),
        };
        if self.multiple() {
            self.change_selected_case(mode)?;
        } else if self.has_cells() {
            self.in_chosen_cells(|cell, all| cell.change_case(all, None, mode).map(|_| ()))?;
        } else {
            let range = self.cursor.range;
            self.cursor.range = self.edit.change_case(range, self.cursor.cell, mode)?;
        }
        self.typing = None;
        Ok(())
    }

    /// The selected text, or the paragraph with the caret.
    fn text_in_hand(&self) -> Result<Vec<TextMatch>> {
        if let Some((block, cells)) = self.chosen_cells() {
            let rows = self.edit.table(block).ok_or("invalid selection")?;
            let mut parts = vec![];
            for (r, c) in cells {
                for (p, para) in rows[r][c].paragraphs.iter().enumerate() {
                    parts.push(TextMatch {
                        at: (block, Some((r, c, p))),
                        start: 0,
                        end: para.runs.iter().map(|run| run.text.len()).sum(),
                    });
                }
            }
            return Ok(parts);
        }
        if self.cursor.range.is_collapsed() && !self.multiple() {
            return Ok(vec![TextMatch {
                at: (self.cursor.range.focus.block, self.cursor.cell),
                start: 0,
                end: self.text()?.len(),
            }]);
        }
        let parts = self.pieces();
        Ok(parts
            .iter()
            .map(|piece| TextMatch {
                at: piece.at,
                start: piece.bytes.start,
                end: piece.bytes.end,
            })
            .collect())
    }

    /// The caret and the selection stay beside the letters they were beside.
    pub(super) fn follow_text(&mut self, changed: &Changed) {
        if changed.is_empty() {
            return;
        }
        let ends = [self.cursor.start_cell(), self.cursor.cell];
        let range = &mut self.cursor.range;
        for (pos, cell) in [&mut range.anchor, &mut range.focus].into_iter().zip(ends) {
            pos.offset = moved(changed, (pos.block, cell), pos.offset);
        }
        if self.cursor.multi {
            let mut pieces = self.pieces.to_vec();
            for piece in &mut pieces {
                let place = |offset| moved(changed, piece.at, offset);
                piece.bytes = place(piece.bytes.start)..place(piece.bytes.end);
            }
            self.pieces = pieces.into();
        }
        self.cursor.forget();
        self.typing = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(paragraphs: &[&str]) -> (EditorWindow, EditorController) {
        thread_local!(static READY: () = i_slint_backend_testing::init_no_event_loop());
        READY.with(|_| ());
        let mut doc = EditSession::new_blank(false).document().clone();
        doc.blocks = paragraphs
            .iter()
            .map(|text| {
                Block::Paragraph(Box::new(Paragraph {
                    runs: vec![nosos_core::Run {
                        text: (*text).into(),
                        format: Default::default(),
                        picture: None,
                    }],
                    format: Default::default(),
                }))
            })
            .collect();
        let mut e = EditorController::new(EditSession::from_document(doc), None).unwrap();
        e.settings = None;
        (EditorWindow::new().unwrap(), e)
    }
    fn use_on(e: &mut EditorController, ui: &EditorWindow, name: &str) {
        e.transact(|e| e.command(ui, "text-tool", name)).unwrap();
    }
    fn select(e: &mut EditorController, from: (usize, usize), to: (usize, usize)) {
        e.cursor = Cursor::at(DocPos::new(to.0, to.1));
        e.cursor.range.anchor = DocPos::new(from.0, from.1);
    }

    #[test]
    fn places_follow_the_text() {
        let piece = |start, end| TextMatch {
            at: (0, None),
            start,
            end,
        };
        // "abcdef" becomes "aXYcf": "b" is longer now, and "de" is gone.
        let changed = [(piece(1, 2), 1..3), (piece(3, 5), 4..4)];
        let places: Vec<_> = (0..=6).map(|at| moved(&changed, (0, None), at)).collect();
        assert_eq!(places, [0, 1, 3, 4, 4, 4, 5]);
        assert_eq!(moved(&changed, (1, None), 6), 6);
    }

    #[test]
    fn a_tool_works_on_the_selection_or_on_the_paragraph() {
        for arabic in [false, true] {
            let (ui, mut e) = editor(&["في  البيت", "في  المكتب"]);
            ui.set_ui_rtl(arabic);
            // The caret stays before the same letter.
            e.cursor = Cursor::at(DocPos::new(0, 6));
            use_on(&mut e, &ui, "spaces");
            assert_eq!(e.edit.full_text(), "في البيت\nفي  المكتب");
            assert_eq!(e.cursor.range, DocRange::collapsed(DocPos::new(0, 5)));
            let said = e.hint.unwrap();
            assert_eq!(said.contains("المسافات"), arabic, "{said}");
            // Nothing to do is said too, and changes nothing.
            let revision = e.edit.revision();
            use_on(&mut e, &ui, "spaces");
            assert_ne!(e.hint, Some(said));
            assert_eq!(e.edit.revision(), revision);
            // All of a selection over two paragraphs, which stays selected.
            select(&mut e, (0, 0), (1, "في  المكتب".len()));
            use_on(&mut e, &ui, "tashkeel-add");
            assert_eq!(e.edit.full_text(), "فِي البيت\nفِي  المكتب");
            let end = DocPos::new(1, "فِي  المكتب".len());
            assert_eq!(e.cursor.range, DocRange::new(DocPos::new(0, 0), end));
            // The marks are part of the text, and one undo takes them out.
            use_on(&mut e, &ui, "tashkeel-remove");
            assert_eq!(e.edit.full_text(), "في البيت\nفي  المكتب");
            e.transact(|e| e.command(&ui, "undo", "")).unwrap();
            assert_eq!(e.edit.full_text(), "فِي البيت\nفِي  المكتب");
        }
    }

    #[test]
    fn a_tool_works_in_the_cells_of_a_table() {
        let (ui, mut e) = editor(&[""]);
        e.transact(|e| {
            e.edit.insert_table(0, 1, 2)?;
            e.edit.set_cell_text(1, 0, 0, "a  b")?;
            e.edit.set_cell_text(1, 0, 1, "c  d")?;
            e.cursor = Cursor::at(DocPos::new(1, 0));
            e.cursor.cell = Some((0, 0, 0));
            Ok(())
        })
        .unwrap();
        let cell = |e: &EditorController, c: usize| -> String {
            let cell = &e.edit.table(1).unwrap()[0][c];
            cell.paragraphs[0].runs.iter().map(|r| &*r.text).collect()
        };
        use_on(&mut e, &ui, "spaces");
        assert_eq!((cell(&e, 0), cell(&e, 1)), ("a b".into(), "c  d".into()));
        e.choose_table(1).unwrap();
        use_on(&mut e, &ui, "spaces");
        assert_eq!((cell(&e, 0), cell(&e, 1)), ("a b".into(), "c d".into()));
    }

    /// The names are fixed, and there is nothing else behind the command.
    #[test]
    fn an_unknown_tool_does_nothing() {
        let (ui, mut e) = editor(&["a  b"]);
        for name in ["", "run", "tashkeel"] {
            assert!(e.transact(|e| e.command(&ui, "text-tool", name)).is_err());
        }
        assert_eq!(e.edit.full_text(), "a  b");
    }
}
