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
    /// before or after them.
    pub fn set_list(&mut self, first: usize, last: usize, kind: &str) -> Result<()> {
        self.ensure_editable()?;
        if first > last || last >= self.doc.blocks.len() {
            return Err("block index out of bounds");
        }
        let beside = |block: Option<usize>| match self.doc.blocks.get(block?)? {
            Block::Paragraph(p)
                if self.doc.lists.contains_key(&p.format.list)
                    && list_kind(&self.doc, p) == kind =>
            {
                Some((p.format.list.clone(), p.format.level))
            }
            _ => None,
        };
        let joined = beside(first.checked_sub(1)).or_else(|| beside(Some(last + 1)));
        let (list, level) = match (kind, joined) {
            ("", _) => ("".into(), 0),
            (_, Some(joined)) => joined,
            _ => {
                let mut names = (1..).map(|n| Arc::<str>::from(format!("list{n}")));
                let fresh = names.find(|name| !self.doc.lists.contains_key(name));
                let fresh = fresh.unwrap_or_default();
                let style = style(kind == "bullet");
                self.doc_mut().lists.insert(fresh.clone(), style);
                (fresh, 0)
            }
        };
        let indent = self
            .doc
            .lists
            .get(&list)
            .map(|s| s.levels[level.min(8)].indent);
        let (old_text_bytes, old_word_count) = (self.text_bytes, self.word_count);
        let old_blocks = self.doc.blocks[first..=last].to_vec();
        self.break_typing_coalesce();
        let mut lists = vec![list.clone()];
        for block in &mut self.doc_mut().blocks[first..=last] {
            let Block::Paragraph(para) = block else {
                continue;
            };
            let listed = !matches!(&*para.format.list, "" | "0");
            lists.push(para.format.list.clone());
            let marker = marker_len(para);
            cut_graphics(para, 0..marker, 0);
            para.runs.retain(|r| !r.format.generated_marker);
            para.format.list = list.clone();
            para.format.level = level;
            if let Some([left, _, hanging]) = indent {
                para.format.indent[0] = left.unwrap_or(0.);
                para.format.indent[2] = hanging.unwrap_or(0.);
            } else if listed {
                para.format.indent[0] = 0.;
                para.format.indent[2] = 0.;
            }
            if !list.is_empty() {
                let mut format = para.format.clone();
                format.generated_marker = true;
                format.graphics = None;
                let mark = Run {
                    text: String::new(),
                    format,
                    picture: None,
                };
                para.runs.insert(0, mark)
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
