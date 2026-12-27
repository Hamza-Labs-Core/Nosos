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
pub(crate) fn style(bullets: bool) -> ListStyle {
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

/// One undoable operation on a paragraph range.
#[derive(Clone, Copy)]
pub enum ListEdit<'a> {
    Toggle(&'a str),
    /// Consume a literal prefix and install its numbering in one undo step.
    Typed(&'a str),
    Indent,
    Outdent,
    Style(&'a str),
    Bullet(&'a str),
    Restart(usize),
    MarkerScale(u16),
    MarkerAlignment(crate::MarkerAlignment),
    Continue,
    Headings,
}

fn gallery(edit: ListEdit<'_>) -> Result<ListStyle> {
    let mut definition = style(false);
    for (i, level) in definition.levels.iter_mut().enumerate() {
        match edit {
            ListEdit::Headings | ListEdit::Style("outline") => {
                level.text = (1..=i + 1)
                    .map(|n| format!("%{n}."))
                    .collect::<String>()
                    .into();
                if matches!(edit, ListEdit::Headings) && i < 6 {
                    level.before_text = format!(r#"<w:pStyle w:val="Heading{}"/>"#, i + 1).into();
                }
            }
            ListEdit::Style(
                kind @ ("decimal" | "lowerLetter" | "upperLetter" | "lowerRoman" | "upperRoman"
                | "arabicAlpha" | "arabicAbjad" | "hindiNumbers"),
            ) => {
                level.format = kind.into();
                if kind == "lowerLetter" {
                    level.text = format!("(%{})", i + 1).into();
                }
            }
            ListEdit::Bullet(mark)
                if !mark.trim().is_empty()
                    && mark.chars().count() <= 8
                    && !mark
                        .chars()
                        .any(|c| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}')) =>
            {
                level.format = "bullet".into();
                level.text = mark.into();
            }
            _ => return Err("invalid selection"),
        }
    }
    Ok(definition)
}

impl EditSession {
    /// Make the paragraphs from `first` to `last` items of a `bullet` or
    /// `decimal` list, or of none. They go on with a list of that kind right
    /// before or after them. An item of a list keeps its level, and text
    /// without a list becomes one of the first level.
    pub fn set_list(&mut self, first: usize, last: usize, kind: &str) -> Result<()> {
        self.edit_list(first, last, ListEdit::Toggle(kind))
    }

    // Never mutate an imported definition. A new sequence gets a new numId
    // and abstract definition, while Continue reuses an existing numId.
    pub(super) fn new_list(&mut self, definition: ListStyle) -> Arc<str> {
        let fresh = (1..)
            .map(|n| Arc::<str>::from(format!("list{n}")))
            .find(|name| !self.doc.lists.contains_key(name))
            .unwrap_or_default();
        self.doc_mut().lists.insert(fresh.clone(), definition);
        fresh
    }

    /// Format a range as one undo step. Restart and Continue operate on
    /// the contiguous sequence starting at the first selected item.
    pub fn edit_list(
        &mut self,
        mut first: usize,
        mut last: usize,
        edit: ListEdit<'_>,
    ) -> Result<()> {
        self.ensure_editable()?;
        if first > last || last >= self.doc.blocks.len() {
            return Err("block index out of bounds");
        }
        // Format the level throughout this numbering instance. Keep unrelated
        // paragraphs and nested levels in the same counter sequence.
        let mut marker_list = None;
        let range = &self.doc.blocks[first..=last];
        let list = match edit {
            ListEdit::Typed(prefix) => {
                let Block::Paragraph(p) = &range[0] else {
                    return Err("invalid selection");
                };
                let rtl = p.format.bidi.unwrap_or(p.format.rtl);
                let kind = match prefix {
                    "- " | "* " => "bullet",
                    "a. " => "lowerLetter",
                    "i. " => "lowerRoman",
                    "١. " | "١) " => "hindiNumbers",
                    "1. " | "1) " if rtl => "hindiNumbers",
                    "1. " | "1) " => "decimal",
                    _ => return Err("invalid selection"),
                };
                if first != last
                    || !list_kind(&self.doc, p).is_empty()
                    || !self
                        .paragraph_text(first)
                        .is_some_and(|text| text.starts_with(prefix))
                {
                    return Err("invalid selection");
                }
                let mut definition = style(kind == "bullet");
                if kind != "bullet" {
                    for (i, level) in definition.levels.iter_mut().enumerate() {
                        level.format = kind.into();
                        if prefix.ends_with(") ") {
                            level.text = format!("%{})", i + 1).into();
                        }
                    }
                }
                self.new_list(definition)
            }
            ListEdit::Toggle("") => Arc::default(),
            ListEdit::Toggle(kind) => {
                let headings = range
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
                beside(first.checked_sub(1))
                    .or_else(|| beside(Some(last + 1)))
                    .unwrap_or_else(|| self.new_list(style(kind == "bullet")))
            }
            ListEdit::Indent | ListEdit::Outdent => {
                if !range.iter().any(|b| {
                    matches!(b, Block::Paragraph(p)
                    if !list_kind(&self.doc,p).is_empty() && match edit {
                        ListEdit::Indent => p.format.level < 8,
                        _ => p.format.level > 0,
                    })
                }) {
                    return Ok(());
                }
                Arc::default()
            }
            ListEdit::MarkerScale(_) | ListEdit::MarkerAlignment(_) => {
                let Block::Paragraph(p) = &range[0] else {
                    return Err("invalid selection");
                };
                let id = p.format.list.clone();
                let mut definition = self
                    .doc
                    .lists
                    .get(&id)
                    .cloned()
                    .ok_or("invalid selection")?;
                let level = &mut definition.levels[p.format.level.min(8)];
                match edit {
                    ListEdit::MarkerScale(value) => level.text_scale = Some(value.clamp(1, 600)),
                    ListEdit::MarkerAlignment(value) => level.alignment = value,
                    _ => unreachable!(),
                }
                let owns = |b: &Block| matches!(b,Block::Paragraph(q) if q.format.list==id);
                first = self.doc.blocks.iter().position(owns).unwrap_or(first);
                last = self.doc.blocks.iter().rposition(owns).unwrap_or(last);
                marker_list = Some(id);
                definition.counter = Arc::default();
                self.new_list(definition)
            }
            ListEdit::Restart(_) | ListEdit::Continue => {
                let Block::Paragraph(p) = &range[0] else {
                    return Err("invalid selection");
                };
                let old = &p.format.list;
                let depth = p.format.level.min(8);
                let kind = list_kind(&self.doc, p);
                if !kind.is_empty() {
                    last = first + self.doc.blocks[first..].iter().take_while(|b|
                        matches!(b, Block::Paragraph(q) if q.format.list == *old && q.format.level >= depth)
                    ).count() - 1;
                }
                if let ListEdit::Restart(start) = edit {
                    if kind != "decimal" || start > 1_000_000 {
                        return Err("invalid selection");
                    }
                    let mut definition = self
                        .doc
                        .lists
                        .get(old)
                        .cloned()
                        .unwrap_or_else(|| style(false));
                    // A restarted child has a separate counter. Seed its
                    // parent placeholders with the values visible here.
                    if depth > 0 {
                        let key = definition.count_key(old);
                        let mut counts = [0; 9];
                        let mut count = |p: &Paragraph| {
                            if let Some(style) = self.doc.lists.get(&p.format.list) {
                                if style.count_key(&p.format.list) == key {
                                    style.next_label(&mut counts, p.format.level);
                                }
                            }
                        };
                        for block in &self.doc.blocks[..first] {
                            match block {
                                Block::Paragraph(p) => count(p),
                                Block::Table(rows) => {
                                    for cell in rows.iter().flatten() {
                                        for p in &cell.paragraphs {
                                            count(p);
                                        }
                                    }
                                }
                                Block::Break => {}
                            }
                        }
                        for (level, value) in definition.levels.iter_mut().zip(counts).take(depth) {
                            if value > 0 {
                                level.start = value - 1;
                            }
                        }
                    }
                    definition.counter = Arc::default();
                    definition.head = style(false).head;
                    definition.levels[depth].start = start;
                    self.new_list(definition)
                } else {
                    self.doc.blocks[..first]
                        .iter()
                        .rev()
                        .find_map(|b| match b {
                            Block::Paragraph(q)
                                if q.format.list != *old
                                    && list_kind(&self.doc, q) == "decimal"
                                    && self.doc.lists.contains_key(&q.format.list) =>
                            {
                                Some(q.format.list.clone())
                            }
                            _ => None,
                        })
                        .ok_or("invalid selection")?
                }
            }
            _ => {
                if matches!(edit, ListEdit::Headings)
                    && !range
                        .iter()
                        .any(|b| matches!(b, Block::Paragraph(p) if p.format.heading > 0))
                {
                    return Err("invalid selection");
                }
                self.new_list(gallery(edit)?)
            }
        };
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
            if marker_list
                .as_ref()
                .is_some_and(|id| para.format.list != *id)
            {
                continue;
            }
            if let ListEdit::Typed(prefix) = edit {
                cut_graphics(para, 0..prefix.len(), 0, false);
                delete_in_paragraph(para, 0, prefix.len(), Vec::new());
                if prefix.starts_with('١') {
                    para.format.bidi = Some(true);
                    para.format.rtl = true;
                }
            }
            let listed = !matches!(&*para.format.list, "" | "0");
            let list = match edit {
                ListEdit::Indent | ListEdit::Outdent => {
                    if !listed {
                        continue;
                    }
                    para.format.level = if matches!(edit, ListEdit::Indent) {
                        (para.format.level.min(8) + 1).min(8)
                    } else {
                        para.format.level.saturating_sub(1)
                    };
                    para.format.list.clone()
                }
                ListEdit::Headings if para.format.heading == 0 => continue,
                _ => list.clone(),
            };
            lists.push(para.format.list.clone());
            let marker = marker_len(para);
            cut_graphics(para, 0..marker, 0, false);
            para.runs.retain(|r| !r.format.generated_marker);
            para.format.list = list.clone();
            if matches!(edit, ListEdit::Headings) {
                para.format.level = usize::from(para.format.heading - 1).min(8);
            } else if !listed || list.is_empty() {
                para.format.level = 0
            }
            let indent = styles
                .get(&list)
                .map(|s| s.levels[para.format.level.min(8)].indent);
            // Keep direct paragraph indents when only the label changes.
            if let Some([left, _, hanging]) = indent.filter(|_| marker_list.is_none()) {
                // A single-level imported definition can lack indents for
                // its deeper levels. Write direct indents for those items.
                let moved = matches!(edit, ListEdit::Indent | ListEdit::Outdent);
                let fallback = if moved {
                    STEP * (para.format.level.min(8) + 1) as f32
                } else {
                    0.
                };
                para.format.indent[0] = left.unwrap_or(fallback);
                para.format.indent[2] = hanging.unwrap_or(if moved { -HANGING } else { 0. });
            } else if listed && marker_list.is_none() {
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
        lists.sort_unstable();
        lists.dedup();
        let markers = relabel_list_markers(self.doc_mut(), &lists, first..last + 1);
        for block in &mut self.doc_mut().blocks[first..=last] {
            if let Block::Paragraph(para) = block {
                if marker_list.is_some() && para.format.list != list {
                    continue;
                }
                if matches!(edit, ListEdit::Headings) && para.format.heading == 0 {
                    continue;
                }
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

    fn reopen(s: &EditSession) -> EditSession {
        EditSession::open(&write_docx(s.document()).unwrap()).unwrap()
    }

    #[test]
    fn nested_clauses_move_together_and_stop_at_word_limits() {
        let mut s = three("decimal");
        s.edit_list(0, 2, ListEdit::Style("outline")).unwrap();
        s.edit_list(1, 2, ListEdit::Indent).unwrap();
        assert_eq!(s.paragraph_text(2).unwrap(), "1.2.  c");
        assert!(s.undo());
        assert_eq!(s.paragraph_text(2).unwrap(), "3.  c");
        assert!(s.redo());
        for _ in 0..10 {
            s.edit_list(2, 2, ListEdit::Indent).unwrap();
        }
        let mut s = reopen(&s);
        assert_eq!(paragraphs(s.document())[2].format.level, 8);
        s.edit_list(1, 2, ListEdit::Outdent).unwrap();
        assert_eq!(paragraphs(s.document())[2].format.level, 7);
        assert_eq!(paragraphs(s.document())[1].format.level, 0);
    }

    #[test]
    fn restart_and_continue_split_and_rejoin_an_imported_sequence() {
        let mut s = reopen(&three("decimal"));
        s.edit_list(1, 1, ListEdit::Restart(7)).unwrap();
        assert_eq!(s.paragraph_text(2).unwrap(), "8.  c");
        assert!(s.undo());
        assert_eq!(s.paragraph_text(2).unwrap(), "3.  c");
        assert!(s.redo());
        let mut s = reopen(&s);
        assert_eq!(s.paragraph_text(1).unwrap(), "7.  b");
        s.edit_list(1, 1, ListEdit::Continue).unwrap();
        assert_eq!(reopen(&s).paragraph_text(2).unwrap(), "3.  c");
    }

    #[test]
    fn child_restart_keeps_parent_number() {
        let mut s = three("decimal");
        s.edit_list(0, 2, ListEdit::Style("outline")).unwrap();
        s.edit_list(2, 2, ListEdit::Indent).unwrap();
        s.edit_list(2, 2, ListEdit::Restart(5)).unwrap();
        assert_eq!(reopen(&s).paragraph_text(2).unwrap(), "2.5.  c");
    }

    #[test]
    fn heading_levels_skip_body_text_and_keep_word_style_links() {
        let mut doc = three("").document().clone();
        change(&mut doc, 0, |f| f.heading = 1);
        change(&mut doc, 2, |f| f.heading = 2);
        let mut s = EditSession::from_document(doc);
        s.edit_list(0, 2, ListEdit::Headings).unwrap();
        let s = reopen(&s);
        let items = paragraphs(s.document());
        assert_eq!(s.paragraph_text(1).unwrap(), "b");
        assert_eq!(s.paragraph_text(2).unwrap(), "1.1.  c");
        let style = &s.document().lists[&items[2].format.list];
        assert!(style.levels[1].before_text.contains("Heading2"));
    }

    #[test]
    fn typed_prefix_is_one_step_and_saves_as_numbering() {
        for (prefix, label) in [
            ("- ", "•"),
            ("* ", "•"),
            ("1. ", "1."),
            ("1) ", "1)"),
            ("a. ", "a."),
            ("i. ", "i."),
            ("١. ", "١."),
            ("١) ", "١)"),
        ] {
            let mut s = EditSession::new_blank(false);
            let literal = format!("{prefix}body");
            s.insert_text(DocPos::default(), &literal, None, false)
                .unwrap();
            s.edit_list(0, 0, ListEdit::Typed(prefix)).unwrap();
            let saved = reopen(&s);
            let item = paragraphs(saved.document())[0];
            assert!(!list_kind(saved.document(), item).is_empty());
            if prefix.starts_with('١') {
                assert_eq!(item.format.bidi, Some(true));
            }
            let text = saved.paragraph_text(0).unwrap();
            assert!(
                text.starts_with(label) && text.ends_with("body"),
                "{text:?}"
            );
            assert!(s.undo());
            assert_eq!(s.full_text(), literal);
            assert!(s.undo());
            assert_eq!(s.full_text(), "");
        }
    }

    #[test]
    fn gallery_survives_two_saves_in_rtl_text() {
        // DOCX stores paragraph direction in w:bidi. The w:rtl flag
        // controls individual runs and can differ within a paragraph.
        let assert_rtl = |s: &EditSession| {
            let items = paragraphs(s.document());
            assert_eq!(items.len(), 3);
            for item in items {
                assert_eq!(item.format.bidi, Some(true));
            }
        };
        for (kind, label) in [
            ("decimal", "3."),
            ("lowerLetter", "(c)"),
            ("upperLetter", "C."),
            ("lowerRoman", "iii."),
            ("upperRoman", "III."),
            ("arabicAlpha", "ت."),
            ("arabicAbjad", "ج."),
            ("hindiNumbers", "٣."),
        ] {
            let mut s = EditSession::new_blank(true);
            s.replace_selection(DocRange::collapsed(DocPos::new(0, 0)), "ا\nب\nج", None)
                .unwrap();
            s.edit_list(0, 2, ListEdit::Style(kind)).unwrap();
            let mut s = reopen(&s);
            assert_rtl(&s);
            assert!(s.paragraph_text(2).unwrap().starts_with(label), "{kind}");
            s.edit_list(1, 1, ListEdit::Bullet("&")).unwrap();
            let s = reopen(&s);
            assert_rtl(&s);
            assert!(s.paragraph_text(1).unwrap().starts_with('&'));
            assert!(s.paragraph_text(0).unwrap().ends_with('ا'));
        }
    }
}
