// SPDX-License-Identifier: MPL-2.0
//! Lists as Word has them: with nine levels, indents, and marks that are part
//! of the page.
use super::*;
use crate::{write::infer_list_abstract_kind, ListLevel, ListStyle};

/// The space each level goes further in, and how far its mark stands out, in
/// points as in Word.
const STEP: f32 = 36.;
const HANGING: f32 = 18.;

/// A list of bullets, or else of numbers.
fn style(bullets: bool) -> ListStyle {
    let level = |i: usize| {
        let left = STEP * (i + 1) as f32;
        ListLevel {
            start: 1,
            format: if bullets { "bullet" } else { "decimal" }.into(),
            text: if bullets {
                ["•", "◦", "▪"][i % 3].into()
            } else {
                format!("%{}.", i + 1).into()
            },
            after_text: format!(
                r#"<w:lvlJc w:val="left"/><w:pPr><w:ind w:left="{}" w:hanging="{}"/></w:pPr>"#,
                left * 20.,
                HANGING * 20.
            )
            .into(),
            indent: [Some(left), None, Some(-HANGING)],
            ..Default::default()
        }
    };
    ListStyle {
        levels: std::array::from_fn(level),
        counter: "".into(),
        head: r#"<w:multiLevelType w:val="hybridMultilevel"/>"#.into(),
    }
}

/// What marks the items of the list a paragraph is in: `bullet`, `decimal` for
/// numbers and letters of all kinds, or nothing.
pub fn list_kind(doc: &Document, para: &Paragraph) -> &'static str {
    match &*para.format.list {
        "" | "0" => "",
        _ if infer_list_abstract_kind(para, &doc.lists) == 0 => "bullet",
        _ => "decimal",
    }
}

impl EditSession {
    /// Make the paragraphs from `first` to `last` items of a `bullet` or
    /// `decimal` list, or of none. They go on with a list of that kind right
    /// before or after them. An item of a list keeps its level, and text
    /// without a list becomes one of the first level.
    pub fn set_list(&mut self, first: usize, last: usize, kind: &str) -> Result<()> {
        self.ensure_editable()?;
        if first > last || last >= self.doc.blocks.len() {
            return Err("block index out of bounds");
        }
        // The numbers of headings are for headings.
        let headings = self.doc.blocks[first..=last]
            .iter()
            .all(|b| matches!(b, Block::Paragraph(p) if p.format.heading > 0));
        let beside = |block: Option<usize>| match self.doc.blocks.get(block?)? {
            Block::Paragraph(p)
                if (headings || p.format.heading == 0)
                    && self.doc.lists.contains_key(&p.format.list)
                    && list_kind(&self.doc, p) == kind =>
            {
                Some(p.format.list.clone())
            }
            _ => None,
        };
        let joined = beside(first.checked_sub(1)).or_else(|| beside(Some(last + 1)));
        let list = match (kind, joined) {
            ("", _) => "".into(),
            (_, Some(joined)) => joined,
            _ => {
                let mut names = (1..).map(|n| Arc::<str>::from(format!("list{n}")));
                let fresh = names.find(|name| !self.doc.lists.contains_key(name));
                let fresh = fresh.unwrap_or_default();
                let style = style(kind == "bullet");
                self.doc_mut().lists.insert(fresh.clone(), style);
                fresh
            }
        };
        let indents = self.doc.lists.get(&list);
        let indents = indents.map(|s| std::array::from_fn::<_, 9, _>(|i| s.levels[i].indent));
        let (old_text_bytes, old_word_count) = (self.text_bytes, self.word_count);
        let old_blocks = self.doc.blocks[first..=last].to_vec();
        self.break_typing_coalesce();
        let mut lists = vec![list.clone()];
        let Document {
            blocks,
            lists: styles,
            ..
        } = self.doc_mut();
        for block in &mut blocks[first..=last] {
            let Block::Paragraph(para) = block else {
                continue;
            };
            let listed = !matches!(&*para.format.list, "" | "0");
            lists.push(para.format.list.clone());
            let marker = marker_len(para);
            cut_graphics(para, 0..marker, 0, false);
            para.runs.retain(|r| !r.format.generated_marker);
            para.format.list = list.clone();
            if !listed || list.is_empty() {
                para.format.level = 0
            }
            let indent = indents.map(|all| all[para.format.level.min(8)]);
            if let Some([left, _, hanging]) = indent {
                para.format.indent[0] = left.unwrap_or(0.);
                para.format.indent[2] = hanging.unwrap_or(0.);
            } else if listed {
                para.format.indent[0] = 0.;
                para.format.indent[2] = 0.;
            }
            if !list.is_empty() {
                let level = styles.get(&list);
                let level = level.map(|s| &s.levels[para.format.level.min(8)]);
                let mark = Run {
                    text: String::new(),
                    format: mark::mark_format(&para.format, level),
                    picture: None,
                };
                para.runs.insert(0, mark);
                if !listed && mark::has_text(&para.runs) {
                    mark::dress(para, styles, None)
                }
            }
        }
        let markers = relabel_list_markers(self.doc_mut(), &lists, first..last + 1);
        for block in &mut self.doc_mut().blocks[first..=last] {
            if let Block::Paragraph(para) = block {
                let marker = marker_len(para);
                shift_graphics(para, 0, marker)
            }
        }
        self.text_bytes = document_text_bytes(&self.doc);
        self.word_count = document_word_count(&self.doc);
        self.record_change(
            UndoPayload::Blocks {
                start: first,
                old_blocks,
                new_len: last + 1 - first,
                old_sections: None,
                old_text_bytes,
                old_word_count,
                markers,
            },
            true,
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::write::write_docx;

    fn paragraphs(doc: &Document) -> Vec<&Paragraph> {
        let found = doc.blocks.iter().filter_map(|b| match b {
            Block::Paragraph(p) => Some(&**p),
            _ => None,
        });
        found.collect()
    }
    fn change(doc: &mut Document, block: usize, change: impl FnOnce(&mut Format)) {
        let Block::Paragraph(p) = &mut doc.blocks[block] else {
            panic!()
        };
        change(&mut p.format)
    }
    fn three(kind: &str) -> EditSession {
        let mut session = EditSession::new_blank(false);
        let start = DocRange::collapsed(DocPos::new(0, 0));
        session.replace_selection(start, "a\nb\nc", None).unwrap();
        session.set_list(0, 2, kind).unwrap();
        session
    }

    #[test]
    fn a_new_list_leaves_the_numbers_of_headings_alone() {
        let mut session = three("decimal");
        session.set_list(1, 1, "").unwrap();
        let mut doc = session.document().clone();
        change(&mut doc, 0, |f| f.heading = 1);
        change(&mut doc, 2, |f| f.heading = 1);
        let mut session = EditSession::from_document(doc.clone());
        session.set_list(1, 1, "decimal").unwrap();
        let now = paragraphs(session.document());
        assert!(now[1].runs[0].text.starts_with("1."));
        assert!(now[2].runs[0].text.starts_with("2."));
        assert_eq!(now[0].format.list, now[2].format.list);
        assert_ne!(now[1].format.list, now[2].format.list);
        // Another heading goes on with them.
        change(&mut doc, 1, |f| f.heading = 1);
        let mut session = EditSession::from_document(doc);
        session.set_list(1, 1, "decimal").unwrap();
        let now = paragraphs(session.document());
        assert!(now[2].runs[0].text.starts_with("3."));
    }

    #[test]
    fn another_kind_of_list_keeps_the_levels() {
        let mut doc = three("bullet").document().clone();
        for level in 0..3 {
            change(&mut doc, level, |f| f.level = level);
        }
        // In a new document, and in a file that is opened, changed and saved.
        let file = write_docx(&doc).unwrap();
        for mut session in [
            EditSession::from_document(doc),
            EditSession::open(&file).unwrap(),
        ] {
            session.set_list(0, 2, "decimal").unwrap();
            let again = EditSession::open(&write_docx(session.document()).unwrap()).unwrap();
            for doc in [session.document(), again.document()] {
                assert_eq!(paragraphs(doc).len(), 3);
                for (i, p) in paragraphs(doc).iter().enumerate() {
                    assert_eq!(list_kind(doc, p), "decimal");
                    assert_eq!(p.format.level, i);
                    assert_eq!(p.format.indent, [36. * (i + 1) as f32, 0., -18.]);
                }
            }
            // Text without a list has no level.
            session.set_list(0, 2, "").unwrap();
            for p in paragraphs(session.document()) {
                assert_eq!((p.format.level, p.format.indent), (0, [0.; 3]));
            }
        }
    }

    /// The number of an item can be stale until a join counts again, as in a
    /// cell on its own. The place it gives is the one with the new number.
    #[test]
    fn a_join_gives_the_place_after_the_number_of_now() {
        for old in ["10.  ", "1.  ", "viii.  "] {
            let mut session = three("decimal");
            session.set_list(1, 1, "").unwrap();
            let mut doc = session.document().clone();
            let Block::Paragraph(p) = &mut doc.blocks[0] else {
                panic!()
            };
            p.runs[0].text = old.into();
            let mut session = EditSession::from_document(doc);
            let at = session.merge_with_previous(1).unwrap();
            assert_eq!(session.paragraph_text(0).unwrap(), "1.  ab");
            assert_eq!(at, DocPos::new(0, "1.  a".len()), "{old:?}");
        }
    }
}
